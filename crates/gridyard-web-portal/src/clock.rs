// SPDX-License-Identifier: MIT OR Apache-2.0
//! 门户时钟：Unix 纪元毫秒（规格 `04` §1.3 / §1.5 的全部时限口径）。
//!
//! 生产构建只有真实时钟：`now_ms = 启动时的 Unix 毫秒 + 单调流逝`（回拨不影响已签发的时限）。
//! `test-util` feature（默认关闭）额外暴露 [`Clock::advance_ms`]：集成测试据此验证 `60 s` 锁定、
//! `15 min` / `12 h` 会话时限与 `10 min` 兼容档到期，**绝不修改生产常量**。注入字段与分支全部
//! 位于 `#[cfg(feature = "test-util")]` 之后，生产构建零注入代码。

#[cfg(feature = "test-util")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(feature = "test-util")]
use tokio::sync::Notify;

/// 注入时钟下等待的上限步长：推进后等待者至多再过一个步长即被唤醒。
#[cfg(feature = "test-util")]
const INJECTED_POLL_STEP: Duration = Duration::from_millis(5);

/// 门户时钟。
#[derive(Debug)]
pub struct Clock {
    base_unix_ms: u64,
    started: Instant,
    /// 仅 `test-util`：累计注入的毫秒数。
    #[cfg(feature = "test-util")]
    injected_ms: AtomicU64,
    /// 仅 `test-util`：时钟推进时唤醒全部等待者。
    #[cfg(feature = "test-util")]
    wake: Notify,
}

impl Clock {
    /// 以当前真实时间启动。
    #[must_use]
    pub fn new() -> Self {
        let base_unix_ms = system_unix_ms();
        Self {
            base_unix_ms,
            started: Instant::now(),
            #[cfg(feature = "test-util")]
            injected_ms: AtomicU64::new(0),
            #[cfg(feature = "test-util")]
            wake: Notify::new(),
        }
    }

    /// 当前 Unix 纪元毫秒（含 `test-util` 注入量）。
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        let elapsed = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        #[cfg(feature = "test-util")]
        let injected = self.injected_ms.load(Ordering::Acquire);
        #[cfg(not(feature = "test-util"))]
        let injected = 0_u64;
        self.base_unix_ms
            .saturating_add(elapsed)
            .saturating_add(injected)
    }

    /// 等待到时钟到达 `deadline_unix_ms`（已到达则立即返回）；取消安全。
    pub async fn wait_until(&self, deadline_unix_ms: u64) {
        loop {
            let remaining = deadline_unix_ms.saturating_sub(self.now_ms());
            if remaining == 0 {
                return;
            }
            #[cfg(feature = "test-util")]
            {
                // 注入模式下时钟可能瞬间前移：以短步长轮询并响应推进通知。
                let step =
                    remaining.min(u64::try_from(INJECTED_POLL_STEP.as_millis()).unwrap_or(1));
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(step)) => {}
                    _ = self.wake.notified() => {}
                }
            }
            #[cfg(not(feature = "test-util"))]
            {
                tokio::time::sleep(Duration::from_millis(remaining)).await;
            }
        }
    }

    /// 仅测试可用：把时钟推进 `delta_ms` 并唤醒全部等待者。
    #[cfg(feature = "test-util")]
    pub fn advance_ms(&self, delta_ms: u64) {
        let _ = self
            .injected_ms
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                current.checked_add(delta_ms)
            });
        self.wake.notify_waiters();
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

/// 当前 Unix 纪元毫秒（系统时钟早于纪元时记 `0`）。
#[must_use]
pub fn system_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn now_is_monotonic_and_near_system_time() {
        let before = system_unix_ms();
        let clock = Clock::new();
        let after = system_unix_ms();
        let now = clock.now_ms();
        assert!(now >= before && now <= after.saturating_add(5));
        std::thread::sleep(Duration::from_millis(5));
        assert!(clock.now_ms() >= now + 5);
    }

    #[cfg(feature = "test-util")]
    #[test]
    fn advance_moves_now_forward() {
        let clock = Clock::new();
        let start = clock.now_ms();
        clock.advance_ms(3_600_000);
        assert!(clock.now_ms() >= start + 3_600_000);
        assert!(clock.now_ms() <= start + 3_600_000 + 1_000);
    }

    #[tokio::test]
    async fn wait_until_returns_immediately_for_past_deadline() {
        let clock = Clock::new();
        let done = tokio::time::timeout(Duration::from_millis(200), clock.wait_until(0)).await;
        assert!(done.is_ok());
    }

    #[cfg(feature = "test-util")]
    #[tokio::test]
    async fn wait_until_wakes_on_injected_advance() {
        let clock = std::sync::Arc::new(Clock::new());
        let waiter = {
            let clock = std::sync::Arc::clone(&clock);
            tokio::spawn(async move { clock.wait_until(clock.now_ms() + 43_200_000).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!waiter.is_finished());
        clock.advance_ms(43_200_001);
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("waiter must wake after injected advance")
            .expect("waiter task must not panic");
    }
}
