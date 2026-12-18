<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# P0-M2：跨平台文件无覆盖发布原型

本原型按 `docs/phase0/phase0-verification-and-survey.md:91-93` 验证 P0-M2a/b/c，不包含产品协议、会话、数据库或 UI，也不接入公共 workspace。原创双许可见仓库 `LICENSE-MIT` / `LICENSE-APACHE`。Cargo 闭包仍严格只有两个本地包（根二进制与 `fs-atomic`）；没有新增 crate、registry 或 npm 依赖，见 `Cargo.lock` 和 `DEPENDENCIES.json`。

## 实现和固定负载

- `full` 不可缩减，顺序为 M2a 100 轮、M2b 100 轮、M2c 100 轮；每轮 M2c 在哨兵已存在/原名空白两种情况下各执行一次，共 200 次 fail-closed。
- 每个 M2a/b 轮次由 8 个内部原生线程和一个独立 OS 子进程共 9 个写入者竞争；外进程先于内部线程 spawn。九方准备并关闭各自 65,536 字节源文件，先发 READY，父进程收齐后一次性打开共同 `release.gate`；该闩只同步起跑，不参与原子发布或路径归属。所有内部线程显式 join，子进程显式 wait；逐轮校验字节、SHA-256、独立文件/链接元数据、摘要唯一性、目标名集合和源临时文件清理。
- `fs-atomic/src/lib.rs` 是唯一受审 OS FFI 区，保留 `#![deny(unsafe_op_in_unsafe_fn)]`。Linux 使用 `renameat2(RENAME_NOREPLACE)`；仅 EINVAL 才回退 `hard_link + unlink`，其余错误不改走覆写 rename。Linux 事件 JSON、abstract Unix socket 端点、`/proc/thread-self` TID 及现有 trace 字段保持原样。
- Windows 使用 `MoveFileExW(src, dst, 0)`，不传 `MOVEFILE_REPLACE_EXISTING`；仅 `ERROR_SHARING_VIOLATION` 做最多 5 次重试（总调用最多 6 次，4/8/16/32/64 ms 退避）。目标已存在映射 Collision；不支持/跨卷错误 fail-closed。macOS 使用 `renamex_np(..., RENAME_EXCL)`，每次发布前调用 `F_FULLFSYNC`；仅 rename 的 EINVAL/ENOTSUP 回退 `link + unlink`，两种发布原语都不支持时返回 `DiskPublishUnsupportedFs`。所有平台都没有覆写 rename 降级。
- Linux 的控制传输继续使用 abstract Unix socket；Windows/macOS 使用仅绑定 `127.0.0.1` 的临时 TCP 回环端口。线程身份由 `fs-atomic` 的最小平台 FFI 提供；目录/文件权限和硬链接元数据按 Unix/Windows cfg 处理。
- 非 Linux summary 标记 `scope=real-device-candidate`，且 `threePlatformGate=Blocked`。仅 Windows/macOS 实机 full 能生成平台 JSON；Linux 交叉编译/模拟不是运行证据。

## Windows 实机：PowerShell 一键构建、full、收据

在获准的 Windows 10/11 真机上，将仓库检出到当前目录，打开 PowerShell 并从仓库根目录运行。需预先具备 Rust 工具链和本机目标标准库；此流程不联网安装依赖/目标。以下目录和文件必须是本轮全新路径，不覆盖已有负载或报告。

```powershell
$ErrorActionPreference = 'Stop'
$root = (Get-Location).Path
$env:CARGO_HOME = Join-Path $root 'target/phase0/cargo-home'
New-Item -ItemType Directory -Force -Path $env:CARGO_HOME | Out-Null
$manifest = Join-Path $root 'docs/phase0/workspace/prototypes/m2-fs-atomic/Cargo.toml'
$target = Join-Path $root 'target/phase0/m2-build-windows'
$work = Join-Path $root 'target/phase0/m2-full-windows'
$report = Join-Path $root 'target/phase0/windows.json'
if ((Test-Path $work) -or (Test-Path $report)) { throw 'work/report path already exists; choose a new unique suffix' }
cargo build --offline --locked --release --manifest-path $manifest --target-dir $target
if ($LASTEXITCODE -ne 0) { throw "cargo build failed: $LASTEXITCODE" }
$exe = Join-Path $target 'release/p0-m2-fs-atomic.exe'
& $exe full --work-dir $work --report $report
if ($LASTEXITCODE -ne 0) { throw "P0-M2 full failed: $LASTEXITCODE" }
Write-Host "Windows report: $report"
```

## macOS 实机：Terminal 一键构建、full、收据

在获准的 macOS 真机上（记录设备型号/架构，Apple Silicon 与 Intel 分别实测），从仓库根目录在 Terminal 运行。需预先具备本机 Rust 工具链/标准库；不联网安装依赖/目标。以下路径必须全新；每个架构使用不同路径和报告名。

```sh
set -eu
root="$(pwd -P)"
export CARGO_HOME="$root/target/phase0/cargo-home"
mkdir -p "$CARGO_HOME"
manifest="$root/docs/phase0/workspace/prototypes/m2-fs-atomic/Cargo.toml"
target="$root/target/phase0/m2-build-macos"
work="$root/target/phase0/m2-full-macos"
report="$root/target/phase0/macos.json"
test ! -e "$work" && test ! -e "$report"
cargo build --offline --locked --release --manifest-path "$manifest" --target-dir "$target"
"$target/release/p0-m2-fs-atomic" full --work-dir "$work" --report "$report"
printf 'macOS report: %s\n' "$report"
```

以上命令必须在相应真实设备本机执行。交叉编译、容器、虚拟机或把 Linux 产物复制过去均不能作为实机报告。把 `windows.json`、`macos.json` 原文件复制/回传到 Linux 仓库的 `target/phase0/m2-platform-reports/`（新目录，恰好放这两个文件），保留原始文件，不手工编辑字段。Linux 强验收脚本仍会从新 target 独立构建并实际运行本机 100/100/200 full；平台报告只补 Windows/macOS 实机声明，不在 Linux 上重演它们的磁盘竞态。

## 平台报告 JSON schema v1

每个平台由 `--report` 写一个 UTF-8 JSON 对象（不是 JSONL）。顶层字段固定如下：

```json
{
  "schema": 1,
  "item": "P0-M2",
  "platform": "windows",
  "mode": "full",
  "scope": "real-device-candidate",
  "summary": {
    "event": "summary",
    "schema": 1,
    "item": "P0-M2",
    "mode": "full",
    "scope": "real-device-candidate",
    "platform": "windows",
    "state": "Pass",
    "threePlatformGate": "Blocked",
    "m2aRounds": 100,
    "m2bRounds": 100,
    "retainedWritersPerRace": 9,
    "m2cAttempts": 200,
    "diskPublishUnsupportedFs": 200,
    "m2aTrace": {
      "renameAttempts": 5400,
      "kernelNoReplaceCalls": 5400,
      "einval": 0,
      "hardLinkFallbackAttempts": 0,
      "kernelHardLinkCalls": 0,
      "unlinkCalls": 0,
      "injectedEinval": 0,
      "injectedHardLinkDenials": 0
    },
    "m2bTrace": {
      "renameAttempts": 4500,
      "kernelNoReplaceCalls": 4500,
      "einval": 0,
      "hardLinkFallbackAttempts": 0,
      "kernelHardLinkCalls": 0,
      "unlinkCalls": 0,
      "injectedEinval": 0,
      "injectedHardLinkDenials": 0
    },
    "workDir": "<device-local target/phase0 path>"
  },
  "workDir": "<same device-local path>",
  "evidence": {
    "events": {
      "counts": {"config": 1, "worker-command": 200, "ready": 1800, "release": 200, "worker-wait": 200, "worker-output": 200, "artifact": 1800, "round": 200, "negative": 200, "summary": 1},
      "sequenceSha256": "<64 lowercase hex>",
      "jsonlSha256": "<64 lowercase hex>",
      "jsonlBytes": 0,
      "rawJsonl": "<complete 4802-line JSONL string>"
    },
    "files": [{"path": "P0-M2a-000/done-0.wire", "bytes": 0, "sha256": "<64 lowercase hex>", "regularExclusive": true}]
  },
  "provenance": {
    "deviceId": "operator supplied non-empty device identity",
    "command": "full --work-dir <new> --report <new>",
    "startedAtUnixNs": 0,
    "endedAtUnixNs": 0,
    "cryptographicBinding": "unavailable-no-trusted-key"
  },
  "audit": {
    "m2aRounds": 100,
    "m2bRounds": 100,
    "m2cAttempts": 200,
    "originalNameWinners": {"P0-M2a": 0, "P0-M2b": 100},
    "retainedWriterArtifacts": 1800,
    "byteExactArtifacts": 1800,
    "distinctDigestArtifacts": 1800,
    "remainingSources": 0,
    "traceLegal": true,
    "sourceCleanup": true,
    "unsupportedFilesystem": "not exercised on real unsupported filesystem"
  },
  "operatorStatement": "Captured on the named real device; Linux cross compilation is not evidence."
}
```

macOS 报告只将 `platform` 从 `windows` 改为 `macos`。实现会把本轮所有 JSONL 事件写入工作目录下独占普通文件 `evidence/events.jsonl`，报告同时包含事件序列 SHA-256、JSONL SHA-256/字节数、完整工作目录普通文件路径/字节数/SHA-256 清单、设备标识、命令描述和纳秒时间范围；检查器重新读取 `events.jsonl` 并核对 4802 行事件序列、summary、trace、文件清单、目录/文件 symlink 边界和时间关系。JSON 缺失或字段/断言不匹配是 Fail；缺一个或两个平台报告是 Blocked（exit 10）；真实 Linux full 任何失败优先 Fail（exit 20）。当前没有既有可信操作员公钥，报告明确标记 `cryptographicBinding=unavailable-no-trusted-key` 并声明 self-asserted；检查器无法从密码学上区分真机报告与伪造 JSON，不把自述升级为密码学证明。只有 Linux 本机 full 与两个平台报告全部合法时，三端总门才可 Pass。

## 检查器接口与诚实边界

由工作流统一调用 `docs/phase0/workspace/checks/P0-M2.py --root <repo> --output-dir <已存在results目录> [--platform-reports <target/phase0/m2-platform-reports>]`。正式强验收会在新 `target/phase0` 子目录构建并全量审计 Linux 100+100+200，不能用 diagnostic 代替。工作流负责正式收据目录；不要把临时报告、构建或负载放在 `docs/phase0/results/`。

`notCovered` 必须指出：Windows/macOS 报告由真机操作员提供，本机没有逐字节重走其磁盘；报告会携带完整原始 JSONL 与 evidence manifest，但当前没有既有可信操作员公钥，`cryptographicBinding=unavailable-no-trusted-key`，因此报告仍是 self-asserted，Linux 检查器无法从密码学上区分真机报告与伪造 JSON。`M2c` 仍是手册允许的 EINVAL+禁硬链注入，没有在真实双原语均不支持的 Windows/macOS 文件系统实测。即便三端报告合法，这些未覆盖条件也不被伪称为真实不支持文件系统通过。
