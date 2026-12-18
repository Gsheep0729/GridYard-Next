# 任务卡 T-005：修补 `M3A-HTTP-TE-CL-001` 与原型矩阵全绿收口（Phase 0 软件缺陷清零）

- **任务编号**：`T-005`（支持单执行 Agent 或主控 + 同模型 `Model: "inherit"` 子智能体推进）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t005-m3a-te-cl-fix-and-phase0-final-green`
- **对应交接路径**：`docs/handoffs/T-005-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（执行总架构师对 `T-004` 的 3 项裁决，清零 Phase 0 全部已知软件缺陷与工具观察项）**：
  1. **工作线 A（修补 `m3a-https` 的 `M3A-HTTP-TE-CL-001` 真实缺陷）**：在 `docs/phase0/workspace/prototypes/m3a-https/src/server.rs` 边界层显式拒绝 `Transfer-Encoding` + `Content-Length` 组合请求（RFC 9112 §6.3，`400 Bad Request`），在非 `/upload` 路由拒绝 `Transfer-Encoding`（`400`），并为非 `/upload` 请求（尤其 `POST /pin` / `POST /compat`）加上有界 `5 s` 请求体读超时（`408 Request Timeout`），绝不影响 `/upload` 的 3 GB 流式低 RSS 行为，零新增依赖。
  2. **工作线 B（修补 `verify_phase0_prototypes.py` 一致性误报 + `--self-test` 强化）**：修正 `verify_phase0_prototypes.py:242-269` 逻辑——当父项与子项诚实同为 `Fail` 时，**不得**误报入 `consistencyErrorItems`；仅当父项为 `Pass` 而子项非 `Pass`（或存在非法状态枚举/内部 `failures` 冲突）时才记录一致性错误。在 `--self-test` 中新增该双向对比断言。
  3. **工作线 C（刷新 `batch2-pre-readiness-brief.md` 最终基线）**：同步更新为 **`10` 个 Cargo 原型 / `11` 个本地包 / `M9 Pass`（0 已知软件缺陷）**，并附一页精简的《`docs/specs/` 待解锁草案大纲与 Phase 1 前置工具清单》（仅列目录骨架、`clippy`/`rustfmt` 离线补齐及 `rusqlite` bundled 许可预审计划；**严禁触碰锁定的 `docs/specs/`**）。
  4. **工作线 D（全量复验，让 `verify_phase0_prototypes.py --json` 达成 `exit 0` 零失败）**：重建 `target/phase0/b4-m3a-build/release/p0-m3a-server`（确认无陈旧 `target/phase0/targets/m9-m3a` 遮蔽！），按序串行重跑 `P0-M3a`、`P0-B4`、`P0-M9`、`P0-M10`、`verify_phase0_prototypes.py`、`P0-B5`、`P0-SETUP --safety-only` 与 5 个 `field-kit` 自检。
- **对全局的作用**：完成后，Phase 0 **全部可自动化的 Linux 软件与微原型门禁（`M1–M10` + `SETUP` + `B5`）达成 100% 零缺陷绿灯**（仅余物理外部设备/校园实网：`P0-A`、`P0-B1` 4 项、`P0-B2/B3` Win+macOS、`P0-B4` iOS、`P0-M2` Win+macOS）。

---

## 2. 分支、隔离环境与红线约束

1. **分支隔离**：从 `main` 创建并切换 `feat/t005-m3a-te-cl-fix-and-phase0-final-green`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **多智能体模型铁律（若启用子智能体）**：所有派发的子智能体必须使用与主控完全相同的模型（**`Model: "inherit"`**，严禁降级为更小模型），且**严禁子智能体并发调用 `run_gate.py` / `P0-SETUP.py`**（`serial.lock` 互斥）。
3. **隔离工具链与零新增依赖**：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
   - **严禁联网、严禁修改 `m3a-https/Cargo.toml` 或 `m3a-https/Cargo.lock`**；保持 `#![forbid(unsafe_code)]` 与 `RUSTFLAGS="-D warnings"` 零警告、零 `unwrap`/`expect`/`panic`。
4. **Phase 0 绝对停止门**：严禁触碰 `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、6 份核心基线文档、`docs/tasks/`、`docs/decisions/`、`field-kit/`、旧仓。

---

## 3. 精简必读指针

1. `AGENTS.md`（v1.5）、`docs/STATUS.md`、本任务卡
2. `docs/tasks/archive/T-004-conn-engine-web-hardening-and-batch2-prep.md` §8（总架构师综合决策）
3. `docs/phase0/workspace/prototypes/m3a-https/src/server.rs`（`boundary()` / `pin()` / `compat()` / `router()`）
4. `docs/phase0/workspace/checks/verify_phase0_prototypes.py`（L226–L350 附近一致性逻辑）
5. `docs/handoffs/batch2-pre-readiness-brief.md`

---

## 4. 允许修改白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/prototypes/m3a-https/src/server.rs`（仅修复 `M3A-HTTP-TE-CL-001` 与可选同文件 `#[cfg(test)]` 单测；禁止改 `Cargo.toml`/`Cargo.lock`/`panel.*`/`manual-verification.json`）
  - `docs/phase0/workspace/checks/verify_phase0_prototypes.py`（仅修复一致 `Fail` 误报 `consistencyErrorItems` 并补 `--self-test` 用例）
  - `docs/handoffs/batch2-pre-readiness-brief.md`（刷新 `10`/`11`/`M9 Pass` + 附 `docs/specs/` 待解锁草案大纲与 Phase 1 依赖清单，保持 ≤180 行）
  - `docs/handoffs/T-005-handoff.md`（本轮新建，≤100 行）
  - `docs/STATUS.md`（仅顶部时间/写入者、§1.2/§1.3、`§2` 本轮实际重跑的 `P0-M3a`、`P0-B4`、`P0-B5` 行；不得改 §3 SHA 表）
- **绝对只读禁区**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、6 份核心基线文档（含根 `THIRD_PARTY_NOTICES.md`）、`docs/decisions/`、`docs/handoffs/T-004-handoff.md`、`docs/phase0/workspace/tools/*`、`docs/phase0/workspace/checks/{P0-SETUP,P0-A,P0-B1,P0-B2,P0-B3,P0-B4,P0-B5,P0-M1,P0-M2,P0-M3a,P0-M3b,P0-M4-proto,P0-M5-relay,P0-M6-trust-storage,P0-M7-weaknet,P0-M8-conn-engine,P0-M9-web-hardening,P0-M10-cross-proto-drill}.py`、`m1..m8`/`b1`/`p0-a`/`deny.toml`/`field-kit/`/`m3a-https/manual-verification.json`、旧仓。

---

## 5. 四条工作线分步实施清单

### 工作线 A：修复 `m3a-https/src/server.rs`（`M3A-HTTP-TE-CL-001`）

1. 在 `boundary()`（约 L137）顶部增加 RFC 9112 §6.3 严格校验：
   - 若请求同时含 `transfer-encoding` 与 `content-length`（任意路由，含 `GET /health` 与 `POST /upload`），立即返回 `400 Bad Request`（并带 `no-store`/`nosniff` 响应头）。
   - 若请求含 `transfer-encoding` 且路径非 `/upload`（例如 `POST /pin`、`POST /compat`、`GET /health`），立即返回 `400 Bad Request`。
2. 为非 `/upload` 路由请求（尤其是读取 body 的 `POST /pin` 与 `POST /compat`）增加有界 **`5 s`（或 `3 s`）读超时**：
   - 将 `pin` 与 `compat` 改用手动 `axum::body::Body` + `tokio::time::timeout(Duration::from_secs(3), axum::body::to_bytes(body, 1024))`（超时返回 `408 Request Timeout`，超限返回 `413 Payload Too Large` 或 `400 Bad Request`，不消费 PIN/不崩溃；注：`compat` 保持先检 loopback/bearer 或超时后校验，绝不减弱权限边界！），保留原有 `constant_eq`、5 次锁定 60s、`generation` 递增、拒绝非 6 位 ASCII 数字行为。
   - **保留 `/upload` 原有流式读取路径不变**（确保 3 GB 满载上传 RSS 增量仍远低于 64 MiB）。
3. 核查无陈旧 `target/phase0/targets/m9-m3a/release/p0-m3a-server` 遮蔽 `b4-m3a-build`（若存在则先移除或改名移入 `target/phase0/archive/`），执行 `P0-B4` 或离线构建刷新 `target/phase0/b4-m3a-build/release/p0-m3a-server` 并记录**新二进制 SHA-256**（必须不同于旧 SHA `6c642345...`）。

### 工作线 B：修复 `verify_phase0_prototypes.py` 一致性误报

1. 检查 `summarize_subitems_from_mapping` / `summarize_subitems_from_list` 与 `extract_details`：
   - 分离 `failed_subitems` 与 `invalid_subitems`；
   - 仅当 **父项 `state == "Pass"` 且存在 `Fail` 子项**、或**存在非法状态枚举 / `metrics.failures` 非空冲突**时，才计入 `consistencyErrorItems`；当父项与子项均诚实报告 `Fail` 时，`consistencyErrorItems` 为空（但 `exitCode` 仍为 `20`、`rawStateCounts.Fail` 仍正确计 `1`）。
2. 在 `--self-test` 增加 2 个断言用例：① 父 `Fail` + 子 `Fail` → `consistencyErrorItems == []` 且 `exitCode == 20`；② 父 `Pass` + 子 `Fail` → `consistencyErrorItems` 非空且 `exitCode == 20`。

### 工作线 C：刷新 `batch2-pre-readiness-brief.md`

1. 更新为最终数字：`P0-B5` `10` Cargo 原型 / `11` 本地包 / 外部 `449`、`P0-M9` `Pass`（注明 `M3A-HTTP-TE-CL-001` 已在 `T-005` 闭环及新二进制 SHA）、`verify_phase0_prototypes.py --json` 实测 `exit 0`。
2. 在文末追加精简小节（≤25 行）《`docs/specs/` 待解锁草案大纲与 Phase 1 CI 前置清单》：
   - 草案 4 份 specs 文件建议边界（`01-proto-v2-wire-and-ack.md`、`02-error-codes-and-trust-states.md`、`03-storage-sqlite-and-backup.md`、`04-web-portal-security-and-phase1-cards.md`）；
   - Phase 1 前置补齐：`clippy` + `rustfmt` 离线组件安装、`rusqlite` bundled + SQLite C 源码许可审查与 `deny.toml` 核验、`m6` 改用 `ring::constant_time::verify_slices_are_equal`。

### 工作线 D：全量串行回归（按序执行，全部须匹配预期）

1. `python3 -m py_compile docs/phase0/workspace/checks/verify_phase0_prototypes.py`（exit `0`）
2. `RUSTFLAGS="-D warnings" cargo test --manifest-path docs/phase0/workspace/prototypes/m3a-https/Cargo.toml --locked --offline`（若有新增单测，exit `0`）
3. 依次串行运行（记录真实退出码与关键指标）：
   - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-M3a --attempt 3`（`Pass / exit 0`；旧 `P0-M3a` 目录移入 `target/phase0/archive/`）
   - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-B4 --attempt 3`（`Blocked / exit 10`，**同步重建 `target/phase0/b4-m3a-build/release/p0-m3a-server`**，确认桌面 Chrome/Firefox + `androidChrome` 全 `Pass`、仅 `iosSafari=NotRun`；旧 `P0-B4` 目录移入 `target/phase0/archive/`）
   - `python3 -I docs/phase0/workspace/checks/P0-M9-web-hardening.py --root "$PWD" --output-dir target/phase0/t005-runs/m9`（**须 `Pass / exit 0`，6/6 全过**，且 `binarySha256 != 6c642345...` 与 `te_cl_*` 全部返 `400`、`smuggle_pin` 毫秒级拒收而非 5s 挂起！）
   - `python3 -I docs/phase0/workspace/checks/P0-M10-cross-proto-drill.py --root "$PWD" --output-dir target/phase0/t005-runs/m10`（`Pass / exit 0`，5/5 全过）
   - `python3 -I docs/phase0/workspace/checks/verify_phase0_prototypes.py --self-test`（exit `0`）与 `--root "$PWD" --json`（**须 `exit 0`**：`Fail: 0`，`consistencyErrorItems == []`！）
   - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-B5 --attempt 3`（`Pass / exit 0`，`10/10`、`unapproved=0`；旧 `P0-B5` 移入 `target/phase0/archive/`）
   - `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir "$PWD/docs/phase0/results/<ts>-P0-SETUP-safety-t005"`（18/18 `Pass / exit 0`，跑完移入 `target/phase0/archive/`）
   - 5 个 `field-kit` 工具 `--self-test` / `--dry-run`（全 exit `0`）

---

## 6. 量化验收标准与诚实五态

- **`P0-M9`（`Pass / exit 0`）**：6/6 全过，`te_cl_get_health` / `te_cl_smuggle_pin` / `te_cl_complete_chunk_pin` 全部立即返 `400`（无 5s 挂起、未消费 PIN），`binarySha256` 为重建后的新二进制。
- **`P0-M3a`（`Pass / exit 0`）**：3 GB 流式上传 RSS 增量 ≤64 MiB、断连清理 ≤500 ms、`tlsHolCheck=Pass`、`tasks=0` 无退化。
- **`P0-B4`（`Blocked / exit 10`）**：Chrome/Firefox + `androidChrome` 全 `Pass`，仅 `iosSafari=NotRun`（未丢失既有真机报告）。
- **`P0-M10` 与 `verify_phase0_prototypes.py`（均 `Pass / exit 0`）**：`consistencyErrorItems == []`，`rawStateCounts={Pass:10, Blocked:1}`（仅 `M2` 缺 Win/macOS）。
- **`P0-B5`（`Pass / exit 0`）**：`10/10` Cargo 原型，`uniqueExternalCargoCrates == 449`，`unapproved == 0`。
- **`P0-SETUP --safety-only`（`Pass / exit 0`）**：18/18 项全过，6 基线 SHA-256 零变动，零残留后台进程。
- **仓库卫生**：`docs/phase0/results/` 本轮仅保留 `P0-M3a`、`P0-B4`、`P0-B5` 各 1 份最新正式目录（旧目录与 `--safety-only` 归档至 `target/phase0/archive/`）。

---

## 7. 交接契约

1. 撰写 `docs/handoffs/T-005-handoff.md`（≤100 行）：分支名、新 `m3a-https` 二进制 SHA-256、`M3A-HTTP-TE-CL-001` 修复详情与前后对比、全部命令退出码、若使用子智能体则列明各自 `Model: "inherit"` 配置、最新 `P0-M3a`/`P0-B4`/`P0-B5` 正式目录路径与诚实未覆盖项。
2. 更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）、§1.2/§1.3 及 `§2` `P0-M3a`/`P0-B4`/`P0-B5` 行（严禁改 §3 SHA 表）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师查收。

---

## 8. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-005-handoff.md](../../handoffs/T-005-handoff.md)）。
- **核心核验**：
  - **`M3A-HTTP-TE-CL-001` 彻底根除**：执行代理在真实 TCP 单测中敏锐捕获 **`hyper 1.13.1` 含 TE 时剥离 CL** 的边界行为，并将 `boundary()` 收紧为全路由拒绝 `Transfer-Encoding`（`400` + `no-store`/`nosniff`/`Connection: close`），同时在 `POST /pin` 与 `POST /compat` 落实 `3 s` 读体超时（`408`）与 `1024 B` 预检上限（`413`），`/upload` 3 GB 流式低 RSS（`+400 KiB`）零退化。新 `p0-m3a-server` SHA-256 = `9e62d7749132248eb0bed9b206b2b0fd5532976a00ec43684b9e018a263be359`。
  - **矩阵全绿与零缺陷收口**：`verify_phase0_prototypes.py --json` 达成 **`exit 0`**（`11/11`、`consistencyErrorItems=[]`、`rawStateCounts={Pass:10, Blocked:1}`、`linuxPrototypeStateCounts={Pass:11}`）；`P0-M3a`/`P0-M9`（6/6）/`P0-M10`（5/5）/`P0-B5`（10/10，外部 `449` 零新增、本地 `11`、`unapproved=0`）/`P0-SETUP --safety-only`（18/18）/5 个 `field-kit` 全部 `Pass`；`P0-B4` 保持 `Blocked / exit 10`（仅余 `iosSafari=NotRun`）。
  - **卫生核验**：6 份核心基线 SHA-256 零变动、零残留后台进程、旧 3 个追踪目录已归档且新 3 个最终摘要 JSON 已入库。备注：`P0-M10-cross-proto-drill.py` 的 `notCovered` 仍留旧文字注释（不影响功能，待后续顺手清理）。
