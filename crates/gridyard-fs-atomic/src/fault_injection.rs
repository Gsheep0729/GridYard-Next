// SPDX-License-Identifier: MIT OR Apache-2.0
//! 故障注入入口（`03` §7 末）：**仅**在 `cfg(test)` 或 `audit-guard` feature 下存在，生产构建零注入代码。
//!
//! 注入是线程局部、作用域内有效的：[`with_fault_plan`] 在闭包执行期间让**当前线程**的平台原语调用
//! 返回指定错误，闭包返回（含 panic 展开）后自动复原，线程之间互不串扰。注入点仅三处 OS 调用——
//! 无覆盖改名原语、硬链回退中的 `link`、硬链建立后的暂存源 `unlink`；其余路径（`sync_all`、
//! `create_new`、`fs::hard_link` 之外的读写等）始终真实执行，因此可以用来在真实文件系统上
//! 走通「改名不支持 → 硬链回退」等分支。
//!
//! 错误码一律使用平台自己的常量（Linux/macOS 的 `libc::E*`、Windows 的 `WIN32_ERROR`）。

use std::cell::Cell;
use std::io;

/// 可注入故障的 OS 原语。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    /// 内核无覆盖改名原语（`renameat2` / `renamex_np` / `MoveFileExW`）。
    Rename,
    /// 硬链回退中的 `link`。
    HardLink,
    /// 硬链建立后对暂存源的 `unlink`。
    Unlink,
    /// 自有状态文件替换（仅用于兼容日志清除回归）。
    OwnedStateReplace,
}

/// 注入的错误形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Injected {
    /// 以 `io::Error::from_raw_os_error(code)` 返回：Linux/macOS 为 `errno`，Windows 为 `WIN32_ERROR`。
    Os(i32),
    /// 以 `io::ErrorKind::Unsupported` 返回。
    Unsupported,
}

/// 一份故障计划：各原语调用时应当伪造的错误（`None` = 真实执行）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaultPlan {
    /// 无覆盖改名原语。
    pub rename: Option<Injected>,
    /// 硬链回退中的 `link`。
    pub hard_link: Option<Injected>,
    /// 硬链建立后的暂存源 `unlink`。
    pub unlink: Option<Injected>,
    /// 自有状态文件替换。
    pub owned_state_replace: Option<Injected>,
}

impl FaultPlan {
    /// 无故障（全部真实执行）。
    pub const fn none() -> Self {
        Self {
            rename: None,
            hard_link: None,
            unlink: None,
            owned_state_replace: None,
        }
    }

    /// 仅让无覆盖改名原语返回指定的 OS 错误码。
    pub const fn rename_os(code: i32) -> Self {
        Self {
            rename: Some(Injected::Os(code)),
            hard_link: None,
            unlink: None,
            owned_state_replace: None,
        }
    }
}

thread_local! {
    static ACTIVE: Cell<Option<FaultPlan>> = const { Cell::new(None) };
}

/// 离开作用域时恢复先前的故障计划（panic 展开时同样生效）。
struct Restore(Option<FaultPlan>);

impl Drop for Restore {
    fn drop(&mut self) {
        ACTIVE.with(|slot| slot.set(self.0));
    }
}

/// 在 `body` 执行期间于**当前线程**启用 `fault_plan`，返回 `body` 的结果。
pub fn with_fault_plan<T>(fault_plan: FaultPlan, body: impl FnOnce() -> T) -> T {
    let previous = ACTIVE.with(|slot| slot.replace(Some(fault_plan)));
    let _restore = Restore(previous);
    body()
}

/// 当前线程对该原语是否配置了注入；有则返回应伪造的错误（并跳过真实的 OS 调用）。
pub(crate) fn next_failure(primitive: Primitive) -> Option<io::Error> {
    let fault_plan = ACTIVE.with(|slot| slot.get())?;
    let injected = match primitive {
        Primitive::Rename => fault_plan.rename,
        Primitive::HardLink => fault_plan.hard_link,
        Primitive::Unlink => fault_plan.unlink,
        Primitive::OwnedStateReplace => fault_plan.owned_state_replace,
    }?;
    Some(match injected {
        Injected::Os(code) => io::Error::from_raw_os_error(code),
        Injected::Unsupported => io::Error::new(
            io::ErrorKind::Unsupported,
            "injected: primitive unsupported",
        ),
    })
}
