// SPDX-License-Identifier: MIT OR Apache-2.0
//! 统一后台任务所有权树：所有网络 / 传输 / 中继 / 阻塞任务登记同一 [`TaskOwner`]。
//!
//! 相比裸 `TaskTracker` 丢弃 `JoinHandle`，本模块额外保留每个异步任务的 `AbortHandle`，
//! 从而能在有界停机预算耗尽时**确定性 abort** 后再次显式 join：
//!
//! 1. 先 `close()` + 预算内 `wait()`——正常取消的协作式任务应在此窗口内自行收敛；
//! 2. 超预算则 abort 全部可 abort 的异步任务（阻塞任务不可抢占，只能等待），再用同一预算
//!    `wait()` 一次；
//! 3. 只要发生过 abort 或仍有任务未 join，都返回明确的 [`NetError`]，**绝不**把 abort / 超时
//!    写成成功，也绝不 drop 任务或启动后台 reaper 冒充「0 汇合」。
//!
//! `spawn_blocking` 的任务同样登记进 tracker（`TaskTracker::spawn_blocking`）：它不可抢占，
//! 但即使等待它的异步任务被 abort，其自身仍被 tracker 计数并会在 drain 时被显式等待——因此
//! 不会留下未归属的阻塞孤儿。

use std::sync::Mutex as StdMutex;
use std::time::Duration;

use tokio::task::{AbortHandle, JoinHandle};
use tokio_util::task::TaskTracker;

use crate::error::NetError;

/// 一颗统一任务所有权树。经 `Arc` 在 [`crate::node::NodeCtx`] 内共享。
pub(crate) struct TaskOwner {
    /// 统一的登记与 join 账本。
    tracker: TaskTracker,
    /// 每个异步任务的 abort 句柄；阻塞任务没有（不可 abort）。
    aborts: StdMutex<Vec<AbortHandle>>,
}

impl TaskOwner {
    /// 新建一颗空的所有权树。
    pub(crate) fn new() -> Self {
        Self {
            tracker: TaskTracker::new(),
            aborts: StdMutex::new(Vec::new()),
        }
    }

    /// 登记并启动一个异步任务；返回其 `JoinHandle`（调用方可以 `await`，也可丢弃——abort 句柄
    /// 已由本树保留）。
    pub(crate) fn spawn<F>(&self, task: F) -> JoinHandle<F::Output>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = self.tracker.spawn(task);
        self.push_abort(handle.abort_handle());
        handle
    }

    /// 登记并启动一个阻塞任务（不可 abort，但纳入显式 join 账本）。
    pub(crate) fn spawn_blocking<F, T>(&self, task: F) -> JoinHandle<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        self.tracker.spawn_blocking(task)
    }

    /// 在阻塞池中执行一段同步文件 I/O 并等待其结果；任务登记进 tracker，超预算时仍会被等待。
    pub(crate) async fn blocking<F, T>(&self, task: F) -> Result<T, NetError>
    where
        F: FnOnce() -> Result<T, NetError> + Send + 'static,
        T: Send + 'static,
    {
        match self.tracker.spawn_blocking(task).await {
            Ok(inner) => inner,
            Err(_) => Err(NetError::io("blocking_task_failed")),
        }
    }

    /// 当前登记的任务数（含阻塞任务）。
    #[cfg(any(test, feature = "audit-guard"))]
    pub(crate) fn len(&self) -> usize {
        self.tracker.len()
    }

    fn push_abort(&self, abort: AbortHandle) {
        match self.aborts.lock() {
            Ok(mut guard) => {
                // 先剔除已完成的句柄，避免长生命周期节点在此向量上无界累积。
                guard.retain(|handle| !handle.is_finished());
                guard.push(abort);
            }
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                guard.retain(|handle| !handle.is_finished());
                guard.push(abort);
            }
        }
    }

    fn take_aborts(&self) -> Vec<AbortHandle> {
        match self.aborts.lock() {
            Ok(mut guard) => guard.drain(..).collect(),
            Err(poisoned) => poisoned.into_inner().drain(..).collect(),
        }
    }

    /// 有界汇合：使用单个单调绝对期限。预算内正常收敛返回 `Ok`；超预算则 abort 后在剩余
    /// 窗口内再次等待，并如实返回错误（abort 触发或仍有不可中断阻塞任务均**不**写成成功）。
    #[cfg(test)]
    pub(crate) async fn drain(&self, budget: Duration) -> Result<(), NetError> {
        self.drain_until(tokio::time::Instant::now() + budget).await
    }

    /// 沿用调用方传入的单一单调绝对期限执行有界汇合。
    pub(crate) async fn drain_until(&self, deadline: tokio::time::Instant) -> Result<(), NetError> {
        self.tracker.close();
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let grace = abort_join_grace(remaining);
        let cooperative_deadline = deadline.checked_sub(grace).unwrap_or(deadline);
        if cooperative_deadline > tokio::time::Instant::now() {
            if tokio::time::timeout_at(cooperative_deadline, self.tracker.wait())
                .await
                .is_ok()
            {
                self.take_aborts();
                return Ok(());
            }
        } else if self.tracker.is_empty() {
            self.take_aborts();
            return Ok(());
        }
        // 超预算：确定性 abort 全部可 abort 的异步任务，并在同一 deadline 的剩余窗口内显式 join。
        for abort in self.take_aborts() {
            abort.abort();
        }
        let abort_remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if !abort_remaining.is_zero()
            && tokio::time::timeout(abort_remaining, self.tracker.wait())
                .await
                .is_ok()
        {
            // abort 后成功收敛属于强制拆除，仍是非正常停机——绝不伪装成功。
            return Err(NetError::io("network_drain_exceeded_budget"));
        }
        if self.tracker.is_empty() {
            return Err(NetError::io("network_drain_exceeded_budget"));
        }
        // 仍有不可抢占的阻塞任务未 join：不 drop、不伪造 0 join，返回明确错误。
        Err(NetError::io("blocking_tasks_not_joined"))
    }
}

/// 在单一停机预算内为 abort 后的显式 join 预留小窗口，避免先耗尽全部预算再无限等待。
pub(crate) fn abort_join_grace(remaining: Duration) -> Duration {
    if remaining.is_zero() {
        return Duration::ZERO;
    }
    let fifth = remaining / 5;
    fifth
        .clamp(Duration::from_millis(5), Duration::from_millis(50))
        .min(remaining)
}
