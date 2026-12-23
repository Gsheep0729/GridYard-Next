// SPDX-License-Identifier: MIT OR Apache-2.0
//! 仅测试可用的注入入口（`test-util` feature，**默认关闭**；生产构建零注入代码）。
//!
//! - 时钟推进：验证 `60 s` 锁定、`15 min` / `12 h` 会话时限、`10 min` 兼容档到期，绝不修改生产常量。
//! - 内存计数：被吊销会话数、进行中上传、在线 `WS`、代次与失败次数。
//!
//! 严禁进入默认 feature；集成测试经 `[dev-dependencies] gridyard-web-portal = { path = ".", features = ["test-util"] }` 启用。

use std::sync::Arc;

use tokio::sync::mpsc;

use crate::auth::SessionDomain;
use crate::clock::Clock;
use crate::error::PortalError;
use crate::node::{AuthRequest, GenerationWatch, Services, UploadSlot, WsSessions, ask};

/// 门户内存计数快照（仅测试可用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortalMetrics {
    /// `HTTPS` 域有效会话数。
    pub secure_sessions: usize,
    /// 兼容档域有效会话数。
    pub compat_sessions: usize,
    /// 累计被吊销 / 作废 / 过期的会话数。
    pub revoked_total: u64,
    /// 进行中的上传数。
    pub in_flight_uploads: usize,
    /// `HTTPS` 域在线 `WS` 连接数。
    pub live_ws_secure: usize,
    /// 兼容档域在线 `WS` 连接数。
    pub live_ws_compat: usize,
    /// `HTTPS` 域当前 `generation`。
    pub secure_generation: u64,
    /// 兼容档域当前 `generation`。
    pub compat_generation: u64,
    /// `HTTPS` 域连续错 `PIN` 次数。
    pub failed_attempts: u32,
    /// `HTTPS` 域锁定截止时刻（未锁定为 `None`）。
    pub locked_until_ms: Option<u64>,
    /// 兼容档是否开启。
    pub compat_enabled: bool,
    /// `TaskTracker` 仍登记的任务 / 凭证数（停机后应为 `0`）。
    pub tracked_tasks: usize,
}

/// 测试控制面（仅测试可用）。
#[derive(Debug, Clone)]
pub struct TestControl {
    clock: Arc<Clock>,
    requests: mpsc::Sender<AuthRequest>,
    uploads: Arc<UploadSlot>,
    generation: Arc<GenerationWatch>,
    ws_sessions: Arc<WsSessions>,
    actor_tasks: tokio_util::task::TaskTracker,
    network_tasks: tokio_util::task::TaskTracker,
}

impl TestControl {
    pub(crate) fn new(services: &Services, actor_tasks: tokio_util::task::TaskTracker) -> Self {
        Self {
            clock: Arc::clone(&services.clock),
            requests: services.requests.clone(),
            uploads: Arc::clone(&services.uploads),
            generation: Arc::clone(&services.generation),
            ws_sessions: Arc::clone(&services.ws_sessions),
            actor_tasks,
            network_tasks: services.tracker.clone(),
        }
    }

    /// 把门户时钟推进 `delta_ms` 毫秒，并唤醒全部时限等待者。
    pub fn advance_clock_ms(&self, delta_ms: u64) {
        self.clock.advance_ms(delta_ms);
    }

    /// 门户时钟当前值（Unix 纪元毫秒，含注入量）。
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    /// 某域当前 `generation`。
    #[must_use]
    pub fn generation(&self, domain: TestDomain) -> u64 {
        self.generation.current(match domain {
            TestDomain::Secure => SessionDomain::Secure,
            TestDomain::Compat => SessionDomain::Compat,
        })
    }

    /// 进行中的上传数。
    #[must_use]
    pub fn in_flight_uploads(&self) -> usize {
        self.uploads.in_flight()
    }

    /// (`HTTPS`, 兼容档) 在线 `WS` 连接数。
    #[must_use]
    pub fn live_ws(&self) -> (usize, usize) {
        let counts = self.ws_sessions.counts();
        (counts.secure, counts.compat)
    }

    /// 停机后仍可读取的全部登记任务数（Actor + 网络），不依赖已关闭的命令通道。
    #[must_use]
    pub fn tracked_tasks(&self) -> usize {
        self.actor_tasks.len() + self.network_tasks.len()
    }

    /// 显式等候 Actor 与其网络任务全部停止（外层测试设置有界超时）。
    pub async fn wait_stopped(&self) {
        self.actor_tasks.wait().await;
        self.network_tasks.wait().await;
    }

    /// 读取 Actor 侧内存计数。
    pub async fn metrics(&self) -> Result<PortalMetrics, PortalError> {
        let mut metrics = ask(&self.requests, |reply| AuthRequest::Metrics { reply }).await?;
        metrics.tracked_tasks += self.actor_tasks.len();
        Ok(metrics)
    }
}

/// 测试用：令牌域。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestDomain {
    /// `HTTPS` 门户。
    Secure,
    /// 明文兼容档。
    Compat,
}
