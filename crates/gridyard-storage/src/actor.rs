// SPDX-License-Identifier: MIT OR Apache-2.0
//! Actor 链路：Tokio 侧的发送端与停机开关（历史库 Actor 与信任库 Actor 共用）。
//!
//! 每条链路只常驻一个 `mpsc::Sender`，请求只在入队期间短暂持有其克隆，绝不跨「等待回执」持有。
//! 停机时 [`ActorLink::close`] 先置 `closing`，再把**停机哨兵**排到队列尾部并释放常驻发送端：
//! Actor 依序处理哨兵之前的全部命令（FIFO 排空），见到哨兵即退出，并对哨兵之后仍在队列里的
//! 迟到请求明确回执「未被受理」。任何越过 `closing` 检查的请求，要么拿到真实回执，要么得到明确的
//! 未受理错误，绝不出现静默丢失。
//!
//! 排空的完成不依赖「全部克隆都已释放」：即使停机是在 Tokio 运行时线程上同步调用、在途请求因
//! 运行时被阻塞而无法继续推进，Actor 也能退出。互斥锁只在克隆/取走发送端的同步临界区内持有，
//! 绝不跨 `.await`。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::park_timeout;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

/// 停机哨兵等待队列腾出空位的上限（`DEC-022` / `m6`：`10 s`，覆盖单次 `busy_timeout = 5 s`
/// 且避免 Actor 卡死时双 Actor 合计等待 60 s）。超时则退回「常驻发送端已释放、其余克隆释放后通道关闭」。
const SENTINEL_ENQUEUE_TIMEOUT: Duration = Duration::from_secs(10);
/// 等待空位时的首次停驻时长（指数退避，上限 `20 ms`）。
const SENTINEL_ENQUEUE_INITIAL_DELAY: Duration = Duration::from_millis(1);
/// 等待空位时的最大停驻时长。
const SENTINEL_ENQUEUE_MAX_DELAY: Duration = Duration::from_millis(20);

/// 一条 Actor 链路的 Tokio 侧句柄。
pub(crate) struct ActorLink<C> {
    sender: Mutex<Option<mpsc::Sender<C>>>,
    closing: AtomicBool,
    /// 停机哨兵的构造函数。
    shutdown: fn() -> C,
}

impl<C> ActorLink<C> {
    /// 以一个有界通道的发送端建立链路；`shutdown` 构造该命令类型的停机哨兵。
    pub(crate) fn new(sender: mpsc::Sender<C>, shutdown: fn() -> C) -> Self {
        Self {
            sender: Mutex::new(Some(sender)),
            closing: AtomicBool::new(false),
            shutdown,
        }
    }

    /// 一条从未连通、且已处于停机状态的链路（Actor 不存在时使用）。
    pub(crate) fn closed(shutdown: fn() -> C) -> Self {
        Self {
            sender: Mutex::new(None),
            closing: AtomicBool::new(true),
            shutdown,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<mpsc::Sender<C>>> {
        // 锁只保护「克隆 / 取走」两步极短临界区；若此前有线程在其中异常终止，状态仍然自洽，
        // 直接接管内部值而不 panic。
        self.sender.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 取发送端克隆；已进入停机则返回 `None`（命令不会被受理）。调用方只在入队期间持有克隆。
    pub(crate) fn sender(&self) -> Option<mpsc::Sender<C>> {
        if self.is_closing() {
            return None;
        }
        self.lock().clone()
    }

    /// 是否已进入停机。
    pub(crate) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }

    /// 进入停机：此后新请求不被受理；停机哨兵排到队列尾部，Actor 排空哨兵之前的命令后退出。
    pub(crate) fn close(&self) {
        self.closing.store(true, Ordering::Release);
        let sender = self.lock().take();
        let Some(sender) = sender else {
            return;
        };
        let deadline = Instant::now() + SENTINEL_ENQUEUE_TIMEOUT;
        let mut delay = SENTINEL_ENQUEUE_INITIAL_DELAY;
        loop {
            match sender.try_send((self.shutdown)()) {
                // 哨兵已入队，或 Actor 已不在（通道已关闭）。
                Ok(()) | Err(TrySendError::Closed(_)) => break,
                Err(TrySendError::Full(_)) => {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    park_timeout(delay.min(deadline - now));
                    delay = (delay * 2).min(SENTINEL_ENQUEUE_MAX_DELAY);
                }
            }
        }
        // 唯一的常驻发送端在此释放：队列里只剩哨兵之前已入队的命令与哨兵本身。
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENTINEL: u8 = 0xFF;

    #[test]
    fn close_enqueues_the_sentinel_after_queued_commands_and_releases_the_channel() {
        let (tx, rx) = mpsc::channel::<u8>(4);
        let link = ActorLink::new(tx, || SENTINEL);
        assert!(link.sender().is_some());
        link.sender().unwrap().try_send(7).unwrap();
        link.sender().unwrap().try_send(8).unwrap();
        link.close();
        assert!(link.is_closing());
        assert!(link.sender().is_none());
        let mut rx = rx;
        // 哨兵之前的命令依序在前，哨兵殿后，随后通道关闭
        assert_eq!(rx.try_recv(), Ok(7));
        assert_eq!(rx.try_recv(), Ok(8));
        assert_eq!(rx.try_recv(), Ok(SENTINEL));
        assert_eq!(rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected));
        // 重复 close 幂等
        link.close();
        let closed = ActorLink::<u8>::closed(|| SENTINEL);
        assert!(closed.sender().is_none());
        assert!(closed.is_closing());
    }

    #[test]
    fn close_waits_for_a_queue_slot_even_while_a_request_still_holds_a_sender_clone() {
        // 容量 2 全部占满，且仍有一个请求持有发送端克隆（正在等待回执）
        let (tx, rx) = mpsc::channel::<u8>(2);
        let link = ActorLink::new(tx, || SENTINEL);
        let inflight = link.sender().unwrap();
        inflight.try_send(1).unwrap();
        inflight.try_send(2).unwrap();
        assert!(matches!(inflight.try_send(3), Err(TrySendError::Full(3))));
        // 排空线程扮演 Actor：取走一条命令腾出空位
        let mut rx = rx;
        let drainer = std::thread::spawn(move || {
            assert_eq!(rx.blocking_recv(), Some(1));
            let mut seen = Vec::new();
            while let Some(command) = rx.blocking_recv() {
                seen.push(command);
            }
            (seen, rx.is_empty())
        });
        link.close();
        // close 已返回：即便队列曾满、且此刻仍有请求持有克隆，停机哨兵也已入队
        assert!(link.sender().is_none());
        drop(inflight);
        let (seen, empty) = drainer.join().unwrap();
        assert_eq!(seen, [2, SENTINEL]);
        assert!(empty);
    }
}
