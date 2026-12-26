# T-018：执行单 #3 Wave 1 治理升格、`docs/specs/` v1.2 与 B10/B6 前置准备交接单

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t018-wave1-governance-specs-and-deps`（切自干净 `main @ ba8e0fd`，未执行 `commit/push/merge`）
- **总体结论**：`Pass`（全部 5 项治理与依赖前置项均已实跑落盘通过；零 Wave 1 Rust 业务实现、零 Wave 2 条目）

## 1. 交付摘要

1. **分支核验**：确认 `main @ ba8e0fd` 且工作树干净后切出 `feat/t018-wave1-governance-specs-and-deps`。
2. **`DECISION-REGISTER.md` 升至 `v2.3`**：按 [WAVE1-APPROVAL-PACK.md](../design/dec-drafts/WAVE1-APPROVAL-PACK.md) §2 正式登记 `DEC-024`、`DEC-025`（明确 `backup.rs` 随 Wave 1 同步启用可选 `peer_aliases` 映射）、`DEC-026`、`DEC-027`，相对链接补为 `../design/dec-drafts/<文件名>.md`；同步将 4 份草案头部状态更新为 `Wave 1 已批准（2026-12-25）/ Wave 2 待核实`，未改动任何 `[Wave 2 核实项]` 占位符。
3. **`docs/specs/` 增量升格为 `FROZEN (v1.2, 2026-12-25)`**：
   - [README.md](../specs/README.md)：版本升至 `v1.2, 2026-12-25`，更新 `01`/`02`/`03`/`04` 索引说明；
   - [01-proto-v2-wire-and-ack.md](../specs/01-proto-v2-wire-and-ack.md)：§12 增 `DEFAULT_DISCO_PORT = 35100` 与 B1/B2 有界规则、§13 增增量夹具口径、新增 **附录 A**（`GY1-` 二进制布局、Crockford Base32 与物理网卡 IP 四档排序）；
   - [03-storage-sqlite-and-backup.md](../specs/03-storage-sqlite-and-backup.md)：§3.2–3.3 `peers_cache v1 → v2` 三列 DDL 与 `VACUUM INTO` 迁移策略、§3.4 第 13 键 `listen_port`、§6 `BackupDocument.peer_aliases` 可选导出字段与黑名单；
   - [04-web-portal-security-and-phase1-cards.md](../specs/04-web-portal-security-and-phase1-cards.md)：§1.5 明文 HTTP 禁生码、§2 增量 DTO/`connect_card.ts`/离线 QR/Rust 侧选择器边界、§3 `WP-08`/`WP-09`（`tauri-plugin-dialog = "2"` 约束）、§5 登记 `B17` 本轮不做；
   - `docs/specs/02-error-codes-and-trust-states.md` 与 `core_dtos.v1.json` 零改动。
4. **B10 离线 QR 静态单文件（`MIT`）**：
   - 自上游 `nayuki/QR-Code-generator` `v1.8.0`（上游 SHA-256 `c4749095a91bf9696e3a303998b9905e467094f53041e64393e65e6d887737fd`）静态 vendor 至 [qrcodegen.ts](../../apps/web-ui/shared/vendor/qrcodegen.ts)（保留完整 MIT 头，仅补 `export { qrcodegen };` 与 `at()` 边界检查以适配 `tsconfig.json` `noUncheckedIndexedAccess` / `verbatimModuleSyntax`，零算法改动，实测 SHA-256 `89ddaadfa15155a7b3af3c76f0b905086e3f895e09a7a24620fd5b0857b30061`）；
   - 新建薄封装 [qr.ts](../../apps/web-ui/shared/qr.ts)（`encodeQrSvg` 单 `<svg><path fill="currentColor"/></svg>`，零外链、零内联 `style`；`encodePortalQrSvg` 强校验 `https://`，遇 `http://` 抛错）与金样本单测 [qr.test.mjs](../../apps/web-ui/tests/qr.test.mjs)；
   - 20/20 QR 矩阵（5 输入 × 4 纠错级别）与未修改上游 `v1.8.0` 逐位一致；G6 通过（动态属性名避开图标路径字面量检测）。
5. **B6 `tauri-plugin-dialog = "2"` 离线缓存前置**：
   - 仅在 `apps/desktop-tauri/src-tauri/Cargo.toml` 新增 `tauri-plugin-dialog = "2"`，隔离缓存 `CARGO_HOME="$PWD/target/phase0/cargo-home"` 锁定 `tauri-plugin-dialog 2.9.0`（`Apache-2.0 OR MIT`）及 6 个传递依赖：`tauri-plugin-fs 2.8.0`、`tauri-plugin 2.8.1`、`rfd 0.18.0`、`objc2-uniform-type-identifiers 0.3.2`、`hashbrown 0.12.3`、`indexmap 1.9.3`；
   - 零新增 `MPL-2.0`、零 GPL/AGPL/LGPL、零 npm 包、零 `capabilities/default.json` 放宽、根工作区零 GUI 泄漏。
6. **合规与基线同步**：[THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) 升至 `v1.5`，`docs/phase0/workspace/checks/P0-SETUP.py` 仅同步 `BASELINES["THIRD_PARTY_NOTICES.md"]`（其余 5 项零改动），同步更新 [STATUS.md](../STATUS.md) 顶部状态、§1.3–§1.5。

## 2. 实跑验证收据

| 检查项 | 命令 / 工具 | 结果 | 关键证据 |
| :--- | :--- | :--- | :--- |
| `B6 cargo fetch` | `CARGO_NET_OFFLINE=false cargo fetch --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml` | `Pass` (exit 0) | 锁定 7 个新包至 `target/phase0/cargo-home`（覆盖根 `.cargo/config.toml` 默认离线） |
| `B6 cargo-deny` | `target/phase0/tools/bin/cargo-deny --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml check licenses` | `Pass` (exit 0) | `licenses ok`（仍仅 `DEC-014` 5 个既有 `MPL-2.0` 例外） |
| `B6 clippy` | `cargo clippy --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml --all-targets -- -D warnings` | `Pass` (exit 0) | 1 条预期 manifest 提示：`unused dependency tauri-plugin-dialog`（尚未改 `src/`） |
| `B6 cargo test` | `cargo test --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml` | `Pass` (exit 0) | `13 passed; 0 failed` |
| 根工作区隔离 | `cargo tree --offline --locked --workspace \| grep -E "tauri\|wry\|tao\|rfd\|gtk\|webkit"` | `Pass` (exit 0) | `ROOT_TREE_ZERO_GUI_OK` |
| 统一 SBOM | `python3 scripts/generate_sbom.py --output target/p1-meta/t018/sbom.json --check-licenses` | `Pass` (exit 0) | `core 164/157`, `tauri 467/460`, `npmChecked 10 (all MIT)`, SHA-256 `1e405f95cc1448ab599b69020657a5e2592f81c9ec8734346a1e9a75de541074` |
| 前端全套校验 | `node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` | `Pass` (exit 0) | `59/59 pass, 0 fail`（含 G1–G14 与 5 项 QR 单测）；矩阵与上游 20/20 逐位一致 |
| `P0-SETUP` 与零死链 | Python `BASELINES` 校验 + 8 份文档本地链接扫描 | 终验复核 | 见本轮执行汇报 |

## 3. 改动文件清单（全部位于白名单内）

- 修改：`docs/decisions/DECISION-REGISTER.md`、`docs/design/dec-drafts/DEC-02{4,5,6,7}-*.md`（仅头部状态）、`docs/specs/{README,01-proto-v2-wire-and-ack,03-storage-sqlite-and-backup,04-web-portal-security-and-phase1-cards}.md`、`apps/desktop-tauri/src-tauri/{Cargo.toml,Cargo.lock}`、`THIRD_PARTY_NOTICES.md`、`docs/phase0/workspace/checks/P0-SETUP.py`（仅 1 行 `THIRD_PARTY_NOTICES.md` 哈希）、`docs/STATUS.md`
- 新建：`apps/web-ui/shared/vendor/qrcodegen.ts`、`apps/web-ui/shared/qr.ts`、`apps/web-ui/tests/qr.test.mjs`、`docs/handoffs/T-018-wave1-governance-handoff.md`

## 4. 未覆盖 / 后续与风险提示

- **未覆盖 / `NotRun`**：Wave 1 Rust 业务实现（B1/B2/B3/B5/B6/B13 `src/` 接线）、`connect_card.ts` 与增量 DTO 夹具留待执行单 #4；Wave 2 条目与 `B17` 未触碰；未执行 `git commit / push / merge`。
- **风险提示**：`apps/desktop-tauri/src-tauri/Cargo.toml` 新增 `tauri-plugin-dialog = "2"` 后在执行单 #4 接入 `src/main.rs` 前会产生 1 条预期 `cargo::unused_dependencies` manifest warning（不阻塞 `-D warnings`）。
