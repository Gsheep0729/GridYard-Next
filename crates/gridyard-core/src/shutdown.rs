// SPDX-License-Identifier: MIT OR Apache-2.0
//! 四阶段有序停机编排与收据（规格 `03` §9）。
//!
//! ```text
//! stop_accept < net_drain < storage_fifo_drain < exit_ready   （时间戳严格单调）
//! ```

use std::future::Future;
use std::pin::Pin;
use std::task::Poll;
use std::time::{Duration, Instant};

use gridyard_net::NetError;
use gridyard_proto::error_code::ErrorCode;

use crate::runtime::CoreRuntime;
use crate::{CoreError, CoreRequest};

const NETWORK_DRAIN_BUDGET: Duration = Duration::from_secs(2);

/// 四阶段停机收据：单调完成时间戳、实际阶段耗时、Storage FIFO 写入回执与孤儿任务数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShutdownReport {
    /// 阶段 1：拒绝新 Core 命令、停止 Web 门户并发出网络停接入信号后的逻辑单调毫秒时间戳。
    pub stop_accept_ms: u64,
    /// 阶段 2：网络与传输任务显式汇合完成时的逻辑单调毫秒时间戳。
    pub net_drain_ms: u64,
    /// 阶段 3：Storage FIFO 排空并显式汇合完成时的逻辑单调毫秒时间戳。
    pub storage_drain_ms: u64,
    /// 阶段 4：全部运行时句柄释放、可退出时的逻辑单调毫秒时间戳。
    pub exit_ready_ms: u64,
    /// 阶段 1 从 shutdown 开始至停止接入信号的实际耗时。
    pub stop_accept_duration: Duration,
    /// 阶段 2 网络停止与显式汇合的实际耗时（必须 ≤ `2000 ms` 才成功）。
    pub net_drain_duration: Duration,
    /// 阶段 3 Storage FIFO 排空与显式汇合的实际耗时。
    pub storage_fifo_drain_duration: Duration,
    /// 阶段 4 释放停机句柄与单实例锁的实际耗时。
    pub exit_release_duration: Duration,
    /// Storage History Actor 从本轮打开起受理并处理的写命令数。
    pub history_accepted: u64,
    /// 上述写命令中成功提交的数量。
    pub history_committed: u64,
    /// 上述写命令中提交失败的数量。
    pub history_failed: u64,
    /// Storage 停机时 `wal_checkpoint(TRUNCATE)` 的结果；只读或不可用库可能为 `None`。
    pub history_wal_checkpoint_completed: Option<bool>,
    /// 成功停机后仍存活的后台任务数；仅所有显式汇合成功后返回收据。
    pub orphan_tasks: usize,
}

impl ShutdownReport {
    /// 四个时间戳是否严格单调递增（`Oracle #10` 判定口径）。
    #[must_use]
    pub const fn is_strictly_monotonic(&self) -> bool {
        self.stop_accept_ms < self.net_drain_ms
            && self.net_drain_ms < self.storage_drain_ms
            && self.storage_drain_ms < self.exit_ready_ms
    }

    /// 阶段 2 的实际网络汇合耗时（毫秒，向下取整；不足 `1 ms` 时为 `0`）。
    #[must_use]
    pub const fn net_drain_elapsed_ms(&self) -> u64 {
        self.net_drain_duration.as_millis() as u64
    }
}

struct ShutdownClock {
    started: Instant,
    last_ms: u64,
}

impl ShutdownClock {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            last_ms: 0,
        }
    }

    fn mark(&mut self) -> u64 {
        let elapsed_ms = self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        self.last_ms = elapsed_ms.max(self.last_ms.saturating_add(1));
        self.last_ms
    }
}

impl CoreRuntime {
    /// 执行四阶段停机：停止新接入 → 有界网络汇合 → `spawn_blocking` Storage FIFO 排空 → 释放句柄。
    ///
    /// 网络阶段调用 [`gridyard_net::NetNode::shutdown_with_budget`]（剩余预算 ≤
    /// [`NETWORK_DRAIN_BUDGET`]）：该有界 API 在预算内自行 abort 后显式 join，绝不 drop
    /// `JoinHandle`；本函数只 await 一次，不再对已超预算的 future 二次无界 `await`。超预算/未汇合
    /// 时把 [`NetError`] 映射为明确 [`CoreError`] 并返回错误，不把未汇合写成成功。无论网络/门户
    /// 成败都继续 Storage 排空与释放单实例锁。成功返回的收据只在所有后台任务都已汇合
    /// （`orphan_tasks == 0`）时产生。
    pub async fn shutdown(mut self) -> Result<ShutdownReport, CoreError> {
        let shutdown_started = Instant::now();
        let mut clock = ShutdownClock::new();
        let mut first_error = None;

        // 阶段 1a：关闭 Core 命令入口，并对已排队但尚未处理的请求逐个返回明确失败。
        self.commands.close();
        while let Ok(request) = self.commands.try_recv() {
            reject_queued_command(request);
        }

        // 阶段 1b：先发 Net 的 CancellationToken，再发 Portal 停机命令；两者都不能先等待
        // 完整 drain。首 poll 后保留原 future，阶段 2 并行显式汇合，不 drop join 责任。
        // Net 走有界 `shutdown_with_budget`（剩余预算），其自身在预算内 abort + 显式 join，
        // 绝不 drop `JoinHandle`；这里只创建保留 future，不在此对超预算情形做二次无界等待。
        let network_started = Instant::now();
        let mut network_shutdown = self.net.as_mut().map(|net| {
            let remaining = NETWORK_DRAIN_BUDGET.saturating_sub(network_started.elapsed());
            Box::pin(net.shutdown_with_budget(remaining))
        });
        let mut portal_shutdown = self
            .portal
            .as_ref()
            .map(|portal| Box::pin(portal.shutdown()));
        let (network_completed, portal_completed) = signal_both(
            network_shutdown.as_mut().map(|future| future.as_mut()),
            portal_shutdown.as_mut().map(|future| future.as_mut()),
        )
        .await;
        if network_shutdown.is_none() {
            first_error = Some(CoreError::new(
                ErrorCode::IoError,
                "network node was unavailable during shutdown",
            ));
        }
        let stop_accept_ms = clock.mark();
        let stop_accept_duration = shutdown_started.elapsed();

        // 阶段 2：网络预算不包含等待 Portal 排空的串行延迟；两者错误都保留、两者都显式 await。
        let portal_drain = async {
            if let Some(result) = portal_completed {
                result.is_err()
            } else if let Some(shutdown) = portal_shutdown.as_mut() {
                shutdown.as_mut().await.is_err()
            } else {
                false
            }
        };
        let ((network_failure, net_drain_duration), portal_failed) = tokio::join!(
            drain_network(
                network_completed,
                network_shutdown.as_mut().map(|future| future.as_mut()),
                network_started,
            ),
            portal_drain,
        );
        if let Some(error) = network_failure {
            first_error.get_or_insert(error);
        }
        if portal_failed {
            first_error.get_or_insert_with(|| {
                CoreError::new(
                    ErrorCode::IoError,
                    "web portal shutdown did not complete cleanly",
                )
            });
        }
        drop(network_shutdown);
        drop(portal_shutdown);
        let net_drain_ms = clock.mark();

        // 阶段 3：只在 blocking pool 上显式执行 Storage::shutdown；保留对象到阶段 4 才释放锁。
        let storage_started = Instant::now();
        let mut storage_to_release = None;
        let mut history_accepted = 0;
        let mut history_committed = 0;
        let mut history_failed = 0;
        let mut history_wal_checkpoint_completed = None;
        match self.storage.take() {
            Some(storage) => {
                match tokio::task::spawn_blocking(move || {
                    let report = storage.shutdown();
                    (storage, report)
                })
                .await
                {
                    Ok((storage, report)) => {
                        history_accepted = report.accepted;
                        history_committed = report.committed;
                        history_failed = report.failed;
                        history_wal_checkpoint_completed = report.wal_checkpoint_completed;
                        if (report.history_actor_panicked
                            || report.trust_actor_panicked
                            || report.history_close_failed
                            || report.wal_checkpoint_completed == Some(false))
                            && first_error.is_none()
                        {
                            first_error = Some(CoreError::new(
                                ErrorCode::IoError,
                                "storage actors did not exit cleanly",
                            ));
                        }
                        storage_to_release = Some(storage);
                    }
                    Err(_) => {
                        if first_error.is_none() {
                            first_error = Some(CoreError::new(
                                ErrorCode::IoError,
                                "storage shutdown task failed",
                            ));
                        }
                    }
                }
            }
            None => {
                if first_error.is_none() {
                    first_error = Some(CoreError::new(
                        ErrorCode::IoError,
                        "storage was unavailable during shutdown",
                    ));
                }
            }
        }
        let storage_fifo_drain_duration = storage_started.elapsed();
        let storage_drain_ms = clock.mark();

        // 在丢弃 `self` 之前读取组合根内部 NetNode 的真实任务账本：测试构建下启用 net 的
        // `audit-guard`（见 `Cargo.toml` dev-dependencies），可直接用 `NetNode::live_task_count()`
        // 取到阶段 2 汇合后的存活任务数，使收据 `orphan_tasks` 成为实测而非恒为 0 的字面量。
        // 生产构建（未启用 audit-guard、访问器不可见）退回 0——它是由「各组件 shutdown 只有在
        // 全部 join 成功时才返回 `Ok`、否则 `first_error` 令本函数返回 `Err`」保证的后置条件。
        #[cfg(test)]
        let orphan_tasks = self.net.as_ref().map_or(0, |net| net.live_task_count());
        #[cfg(not(test))]
        let orphan_tasks = 0;

        // 阶段 4：丢弃已停机 Portal/Net 与 Core 通道/状态，再释放持有 OS 单实例锁的 Storage。
        let exit_started = Instant::now();
        drop(self);
        drop(storage_to_release);
        let exit_release_duration = exit_started.elapsed();
        let exit_ready_ms = clock.mark();

        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(ShutdownReport {
            stop_accept_ms,
            net_drain_ms,
            storage_drain_ms,
            exit_ready_ms,
            stop_accept_duration,
            net_drain_duration,
            storage_fifo_drain_duration,
            exit_release_duration,
            history_accepted,
            history_committed,
            history_failed,
            history_wal_checkpoint_completed,
            // `orphan_tasks` 见上：测试构建下直接读取内部 NetNode 的 `live_task_count()`（阶段 2 已
            // 汇合），生产构建下为「汇合成功才产出收据」保证的 0。两者都只能在所有显式汇合成功
            // （`first_error` 为 `None`）时进入本分支；net 的 `shutdown_with_budget` 只有在
            // `TaskOwner::drain` 完全 join（账本归零）时才返回 `Ok`，Portal 亦在 drain_tasks 失败时
            // 返回 `Err`，故此处存活后台任务数恒为 0。
            orphan_tasks,
        })
    }
}

/// 在剩余预算内显式汇合 Net 的有界停机 future，并把结果归类为明确的 [`CoreError`]。
///
/// `completed` 是阶段 1b 首 poll 已就绪的结果（`Some`）；否则对保留的 `future` **只 await 一次**。
/// 传入的 `future` 必须来自 [`gridyard_net::NetNode::shutdown_with_budget`]：它自身会在预算内
/// abort 后显式 join（绝不 drop `JoinHandle`）。因此本函数不会、也不得对已超预算的 future 再做
/// 二次无界 `await`——超预算/未汇合由 Net 以 [`NetError`]（`network_drain_exceeded_budget` /
/// `blocking_tasks_not_joined`）如实返回，这里原样映射为 [`CoreError`]。
async fn drain_network<F>(
    completed: Option<Result<(), NetError>>,
    future: Option<Pin<&mut F>>,
    started: Instant,
) -> (Option<CoreError>, Duration)
where
    F: Future<Output = Result<(), NetError>>,
{
    let mut failure = None;
    match completed {
        // 阶段 1b 首 poll 已就绪：直接采用，绝不再次 poll 已完成的 future。
        Some(Ok(())) => {}
        Some(Err(error)) => failure = Some(network_shutdown_error(&error)),
        // 首 poll 仍 Pending：对保留的 future 只 await 一次；Net 的有界 API 保证在预算内收敛或
        // 返回明确错误，无需第二次无界等待。
        None => {
            if let Some(mut shutdown) = future {
                match shutdown.as_mut().await {
                    Ok(()) => {}
                    Err(error) => failure = Some(network_shutdown_error(&error)),
                }
            }
        }
    }
    (failure, started.elapsed())
}

/// 把 Net 有界停机错误映射为 Core 错误：保留规范码与脱敏说明
/// （如 `network_drain_exceeded_budget` / `blocking_tasks_not_joined`），不伪造成功。
fn network_shutdown_error(error: &NetError) -> CoreError {
    CoreError::new(error.code.clone(), error.detail.clone())
}

async fn signal_both<N: Future, P: Future>(
    network: Option<Pin<&mut N>>,
    portal: Option<Pin<&mut P>>,
) -> (Option<N::Output>, Option<P::Output>) {
    async fn poll_once<F: Future>(mut future: Pin<&mut F>) -> Option<F::Output> {
        std::future::poll_fn(|context| {
            Poll::Ready(match future.as_mut().poll(context) {
                Poll::Ready(result) => Some(result),
                Poll::Pending => None,
            })
        })
        .await
    }
    let network_completed = match network {
        Some(future) => poll_once(future).await,
        None => None,
    };
    let portal_completed = match portal {
        Some(future) => poll_once(future).await,
        None => None,
    };
    (network_completed, portal_completed)
}

fn reject_queued_command(request: CoreRequest) {
    request.reply(Err(CoreError::new(
        ErrorCode::IoError,
        "core is shutting down",
    )));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[tokio::test]
    async fn both_stop_signals_precede_a_blocked_portal_drain() {
        let network_stopped = AtomicBool::new(false);
        let portal_stopped = AtomicBool::new(false);
        let (release, wait_release) = tokio::sync::oneshot::channel();
        let network = async {
            network_stopped.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
        };
        let portal = async {
            assert!(
                network_stopped.load(Ordering::SeqCst),
                "Net must stop before Portal drain"
            );
            portal_stopped.store(true, Ordering::SeqCst);
            wait_release.await.expect("release simulated portal drain");
        };
        tokio::pin!(network, portal);
        let completed = signal_both(Some(network.as_mut()), Some(portal.as_mut())).await;
        assert_eq!(completed, (None, None));
        assert!(network_stopped.load(Ordering::SeqCst));
        assert!(portal_stopped.load(Ordering::SeqCst));
        release.send(()).unwrap();
        portal.await;
    }

    /// 正常：Net 有界停机在预算内返回 `Ok`，Core 侧不产生错误、耗时远小于 `2 s` 预算。
    #[tokio::test]
    async fn drain_network_ok_within_budget_reports_no_error() {
        let started = Instant::now();
        let mut shutdown = std::pin::pin!(async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Ok::<(), NetError>(())
        });
        let (failure, elapsed) = drain_network(None, Some(shutdown.as_mut()), started).await;
        assert!(
            failure.is_none(),
            "clean net drain must not surface an error"
        );
        assert!(
            elapsed >= Duration::from_millis(5) && elapsed < Duration::from_secs(2),
            "future awaited exactly once and bounded by the budget, elapsed = {elapsed:?}"
        );
    }

    /// 超预算：Net 返回 `network_drain_exceeded_budget`，Core 必须映射为明确错误、绝不写成功。
    #[tokio::test]
    async fn drain_network_over_budget_maps_to_explicit_core_error() {
        let started = Instant::now();
        let mut shutdown = std::pin::pin!(async {
            Err::<(), NetError>(NetError::io("network_drain_exceeded_budget"))
        });
        let (failure, elapsed) = drain_network(None, Some(shutdown.as_mut()), started).await;
        let error = failure.expect("over-budget must not be reported as success");
        assert_eq!(error.detail, "network_drain_exceeded_budget");
        assert!(
            elapsed < Duration::from_secs(2),
            "over-budget future is awaited only once and returns, elapsed = {elapsed:?}"
        );
    }

    /// blocking 任务边界：不可抢占阻塞任务未 join 时 Net 返回 `blocking_tasks_not_joined`，
    /// Core 必须如实传播该错误，不能 drop 或伪造 0 汇合。
    #[tokio::test]
    async fn drain_network_blocking_not_joined_maps_to_explicit_core_error() {
        let started = Instant::now();
        let mut shutdown = std::pin::pin!(async {
            Err::<(), NetError>(NetError::io("blocking_tasks_not_joined"))
        });
        let (failure, elapsed) = drain_network(None, Some(shutdown.as_mut()), started).await;
        let error = failure.expect("blocking orphan must not be reported as success");
        assert_eq!(error.detail, "blocking_tasks_not_joined");
        assert!(
            elapsed < Duration::from_secs(2),
            "blocking boundary error must surface promptly, elapsed = {elapsed:?}"
        );
    }

    /// 首 poll 已就绪（`completed = Some(Err)`）时也必须映射错误，不再二次 drain。
    #[tokio::test]
    async fn drain_network_uses_completed_result_without_reawaiting() {
        let started = Instant::now();
        let completed = Some(Err(NetError::io("network_drain_exceeded_budget")));
        let (failure, elapsed) =
            drain_network::<std::future::Ready<Result<(), NetError>>>(completed, None, started)
                .await;
        let error = failure.expect("completed error must be surfaced");
        assert_eq!(error.detail, "network_drain_exceeded_budget");
        assert!(elapsed < Duration::from_secs(2));
    }

    /// 首 poll 已就绪（`completed = Some(Ok(()))`）时绝不能再次 poll 同一个 future；
    /// 用一个「一旦被 poll 就 panic」的 future 作为守卫，证明不会二次 await 已完成的句柄。
    #[tokio::test]
    async fn drain_network_does_not_repoll_a_completed_ok_future() {
        struct PanicOnPoll;
        impl Future for PanicOnPoll {
            type Output = Result<(), NetError>;
            fn poll(self: Pin<&mut Self>, _cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
                panic!("a completed network future must not be polled again");
            }
        }
        let started = Instant::now();
        let mut shutdown = std::pin::pin!(PanicOnPoll);
        let (failure, elapsed) = drain_network(
            Some(Ok::<(), NetError>(())),
            Some(shutdown.as_mut()),
            started,
        )
        .await;
        assert!(failure.is_none(), "completed Ok must not surface an error");
        assert!(elapsed < Duration::from_secs(2));
    }
}
