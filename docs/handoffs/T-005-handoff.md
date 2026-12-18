# T-005 交接报告（修补 `M3A-HTTP-TE-CL-001` 与 Phase 0 软件缺陷清零）

- **任务卡**：[T-005-m3a-te-cl-fix-and-phase0-final-green.md](../tasks/archive/T-005-m3a-te-cl-fix-and-phase0-final-green.md)（只读未改，已归档）
- **分支 / 基线**：`feat/t005-m3a-te-cl-fix-and-phase0-final-green`（基准 `main` @ `5c309ef5c86d65dabb4d5d45c90ef72e8b361178`，**未执行 commit / push / merge**）
- **执行模式**：主控单一执行代理串行推进（**未派发子智能体**；零 `serial.lock` 并发）
- **日期**：`2026-12-19`
- **总体结论**：**`Pass`（Phase 0 全部可自动化 Linux 软件与微原型门禁 100% 绿灯，0 已知软件缺陷）**；`verify_phase0_prototypes.py --json` 达成 **`Pass / exit 0`**（`11/11`、`consistencyErrorItems=[]`、`rawStateCounts={Pass:10, Blocked:1}`、`linuxPrototypeStateCounts={Pass:11}`）。仅余外部硬件/校园实网门禁待补齐（`P0-A`、`P0-B1` 4 项、`P0-B2`/`P0-B3` Win+macOS、`P0-B4` iOS Safari、`P0-M2` Win+macOS）。

## 1. 新 `m3a-https` 二进制与 `M3A-HTTP-TE-CL-001` 修复详情

- **无陈旧遮蔽核验**：`target/phase0/targets/` 仅含 `m4`/`m5`/`m6`/`m8`，无 `m9-m3a`。
- **二进制 SHA-256**：
  - 旧 SHA-256（`T-004`）：`6c642345731989e999359a63d77eb6bd648ceea9d4261d3c78a97621e29b15f8`
  - 新 SHA-256（`T-005`）：**`9e62d7749132248eb0bed9b206b2b0fd5532976a00ec43684b9e018a263be359`**（`target/phase0/b4-m3a-build/release/p0-m3a-server` 与 `target/phase0/m3a-build-dev/release/p0-m3a-server` 完全一致）
- **修复要点（`docs/phase0/workspace/prototypes/m3a-https/src/server.rs`，零新增依赖，零 `unsafe`/`unwrap`/`expect`/`panic`）**：
  1. `boundary()` 顶层全路由拒绝 `Transfer-Encoding` 并返回 `400 Bad Request` + `Cache-Control: no-store` + `x-content-type-options: nosniff` + `Connection: close`。**关键实测发现**：`hyper 1.13.1` 会在同时携带 `Transfer-Encoding` 与 `Content-Length` 时剥离 `Content-Length`，首轮真实 TCP 单测检出 `POST /upload TE+CL` 绕过 `(has_te && has_cl)` 返回 `411`；因 `/upload` 严格要求 `Content-Length`，故收紧为 `(has_te && has_cl) || has_te` 彻底封死绕过。
  2. `POST /pin` 与 `POST /compat` 改用手动 `axum::body::Body` + `read_bounded_body(..., 1024, 3s)`（无新增依赖）：超时返 `408 Request Timeout`、超限（含预检 `Content-Length > 1024`）返 `413 Payload Too Large`、流错返 `400`，均附 `Connection: close` 且不消费 PIN/不计失败；`compat` 保持先验 loopback/bearer（`403`）与 `application/json`（`415`）再读体。`/upload` 3 GB 流式低 RSS 路径未改。
  3. 同文件新增 2 项真实 `TcpListener` + `axum::serve` 回归测试（覆盖 `GET /health`、`POST /pin`、`POST /upload` 的 `TE+CL`/`TE` 即拒，`413`、`403` 鉴权前置、`415` 与 `3 s` `408` 超时）。

| `P0-M9` 探测项 | 修复前（`t004-runs/m9`, `6c642345...`） | 修复后（`t005-runs/m9`, `9e62d774...`） |
| :--- | :--- | :--- |
| `te_cl_get_health` | `200 OK`（`0.722 ms`，`Fail`） | **`400 Bad Request`（`0.707 ms`，`Pass`）** |
| `te_cl_smuggle_pin`（不完整 chunk） | 挂起超时 `5005.862 ms`（`Fail`） | **`400 Bad Request`（`0.711 ms`，`Pass`）** |
| `te_cl_complete_chunk_pin` | `200 OK`（`1.725 ms`，消费 PIN，`Fail`） | **`400 Bad Request`（`1.011 ms`，未消费 PIN，`Pass`）** |
| `P0-M9` 总判定 | `Fail / exit 20`（`securityFindings=1`） | **`Pass / exit 0`（6/6，`securityFindings=0`）** |

## 2. `verify_phase0_prototypes.py` 与简报刷新说明

- **一致性误报修复**：`summarize_subitems_from_mapping` / `summarize_subitems_from_list` 分离 `failed_subitems` 与 `invalid_subitems`，仅当父项 `state == "Pass"` 且子项为 `Fail`（或存在非法枚举 / `metrics.failures` 非空冲突）时记入 `consistencyErrorItems`；实测对旧 `t004-runs/m9`（父子同为 `Fail`）输出 `exitCode=20`、`consistencyErrorItems=[]`、`rawStateCounts.Fail=1`。
- **路径兼容补充（避免覆盖历史证据）**：任务卡工作线 D 要求 `P0-M9`/`P0-M10` 输出至 `target/phase0/t005-runs/{m9,m10}` 且随后 `verify_phase0_prototypes.py --json` 须达 `exit 0`；为保留 `docs/handoffs/T-004-handoff.md` 引用的 `t004-runs/m9` 原始 `Fail` 收据，同步将 `SPECS` 中 `M9`/`M10` 更新为优先读 `t005-runs/`、缺省回退 `t004-runs/`（与 `M4–M6` 一致），并在 `--self-test` 增补双向与回退断言（共 `9/9`）。
- **预就绪简报**：[batch2-pre-readiness-brief.md](batch2-pre-readiness-brief.md) 已刷新至终版（`101` 行 ≤180：`10` Cargo 原型 / `11` 本地包 / 外部 `449`、`M9 Pass` + 新 SHA、矩阵 `exit 0`，并附 §6 `docs/specs/` 4 文件待解锁草案大纲与 Phase 1 CI 前置清单；未触碰锁定的 `docs/specs/`）。

## 3. 全部实际执行命令与退出码

| 命令 / 检查 | 退出码 | 状态 / 关键结果 |
| :--- | :---: | :--- |
| `sha256sum`（6 份核心基线文档，开工与收尾双验） | `0` | 6/6 与 `docs/STATUS.md` §3 完全一致 |
| `python3 -m py_compile .../verify_phase0_prototypes.py` | `0` | `Pass` |
| `RUSTFLAGS="-D warnings" cargo test --manifest-path .../m3a-https/Cargo.toml --locked --offline` | `0` | 首跑检出 `hyper` 剥 CL（exit `101`），收紧后 `2/2` `Pass`、零警告 |
| `run_gate.py --item P0-M3a --attempt 3` | `0` | `Pass`（`tlsHolCheck=Pass` `0.042499s`，3 GB RSS `+400 KiB`，强断清理 `1.175716 ms`，`tasks=0`） |
| `run_gate.py --item P0-B4 --attempt 3` | `10` | `Blocked`（Chrome/Firefox + `androidChrome=Pass`，仅 `iosSafari=NotRun`，`serverDrain=Pass`） |
| `P0-M9-web-hardening.py --output-dir target/phase0/t005-runs/m9` | `0` | `Pass`（6/6，`securityFindings=[]`，`abrupt_upload_cleanup=0.342 ms`，`allCleanStops=true`） |
| `P0-M10-cross-proto-drill.py --output-dir target/phase0/t005-runs/m10` | `0` | `Pass`（5/5，`2047.837 ms`，`lingeringPids=[]`，`m3a` 停机 `1.428 ms`/`tasks=0`） |
| `verify_phase0_prototypes.py --self-test` | `0` | `Pass`（9/9 用例，含父子一致 `Fail`、冲突 `Pass+Fail`、列表双向/非法枚举与 `t005→t004` 回退） |
| `verify_phase0_prototypes.py --root "$PWD" --json` | `0` | `Pass`（`11/11`，`fallbackCount=0`，`consistencyErrorItems=[]`，`Pass:10 / Blocked:1`） |
| `run_gate.py --item P0-B5 --attempt 3` | `0` | `Pass`（`10/10`，`uniqueExternalCargoCrates=449`，`uniqueLocalCargoPackages=11`，`unapproved=0`） |
| `P0-SETUP.py --safety-only --output-dir ...-P0-SETUP-safety-t005` | `0` | `Pass`（18/18，`allSafetyFailures=[]`） |
| 5 个 `field-kit` 工具 `--self-test` / `--dry-run` | `0` | 5/5 `Pass`（`phase0_readiness_dashboard.py` 实盘仍诚实判 `BLOCKED`） |

## 4. 最新正式目录、归档与仓库卫生

- **本轮新增正式目录（待总架构师查收后 `git add -f`）**：
  - `docs/phase0/results/20261218T194235769013Z-P0-M3a-attempt-3-e9d428c7ed0d/`（`P0-M3a Pass`）
  - `docs/phase0/results/20261218T194359903390Z-P0-B4-attempt-3-f9a2a007ded5/`（`P0-B4 Blocked`）
  - `docs/phase0/results/20261218T194543164241Z-P0-B5-attempt-3-bc9a62d61a24/`（`P0-B5 Pass`；SBOM SHA-256 `ecaa12ea6e4e9fc2bd8b63ed29758069edbb6d9da3ee1205a7c131ae4e71dd8b`）
- **已归档至 `target/phase0/archive/`（旧追踪目录将在 `git status` 显示为删除，待查收时与新目录一并提交）**：
  - `20261218T170454817973Z-P0-M3a-attempt-3-a6f9c0115705`
  - `20261218T182427161050Z-P0-B4-attempt-3-12a0ee337e0d`
  - `20261218T192322159481Z-P0-B5-attempt-3-4a7888455b30`
  - `20261218T194554Z-P0-SETUP-safety-t005`
- **白名单与禁区核验**：`crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、`docs/decisions/`、`docs/phase0/field-kit/`、`m3a-https/{Cargo.toml,Cargo.lock,panel.*,manual-verification.json}`、6 份核心基线文档零改动；仅 `docs/phase0/results/` 中旧版其他历史未追踪目录未擅删。

## 5. 诚实未覆盖项

1. 外部实机/校园实网门禁仍 `Blocked`：`P0-A`（校园 6 场景）、`P0-B1` 余 4 项（`L-IME-02`/`L-TRAY-02`/Dolphin/`L-PKG-01`）、`P0-B2`/`P0-B3`（Win+macOS）、`P0-B4`（`iosSafari=NotRun`）、`P0-M2`（Win+macOS）。
2. 只读脚本 `P0-M10-cross-proto-drill.py` 的 `notCovered` 字段仍包含 `M3A-HTTP-TE-CL-001` 的历史说明文字（实际缺陷已由 `P0-M9` 复验清零，未越权改写只读脚本）。
3. 离线工具链仍缺 `clippy`/`rustfmt`；`rusqlite` bundled 许可预审、`docs/specs/` 解锁及 Phase 1 编码待外部硬件门禁与总架构师批复后启动。
4. 本轮按授权未修改 `docs/phase0/results/` 中的早期未追踪 `attempt-1`/历史尝试目录，仅归档了被本轮替换的 3 个追踪正式目录与 `--safety-only` 目录。
