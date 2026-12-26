# T-019 Wave 1 后端 MVP 闭环与增量契约交接单（执行单 #4）

- **日期**：2026-12-25
- **分支**：`feat/t019-wave1-mvp-backend-and-contracts`（切自干净 `main @ 5581425`，未执行 `commit/push/merge`）
- **依据**：`docs/specs/` v1.2 与 `DEC-024..027`
- **总体结论**：`Pass`（待总控验收后统一提交、合并与推送）

## 1. 交付摘要（6 项）

| 项 | 范围与核心改动 | 状态 |
| :--- | :--- | :--- |
| **B1** 发现与重扫 | `gridyard-net`：`DEFAULT_DISCO_PORT = 35100`、`DiscoverySource`（`broadcast\|inquiry\|presence`）、`NetCommand::RescanPeers`（2 脉冲/`200 ms`、共享 `32 pkt/s` 滑窗预算）；`gridyard-core`：`CoreCommand::RescanPeers`、`CoreEvent::DiscoveryStateChanged { listening, port_is_default }`、可选 `PeerDiscovered.source`；桌面壳 `main.rs` 启用 `0.0.0.0:35100`（`GY_DISCO_PORT` 覆盖，失败回退临时端口并如实上报 `port_is_default = false`） | `Pass` |
| **B2** 单播询问 | `gridyard-net`：`NetCommand::InquirePeer`（仅私网/回环 IP 字面量、禁 DNS/公网、复用 `Hello(is_reply=false)`、`<=2` 包/`3 s` 超时、校 `peer_id == peer_id_from_pubkey`、复用 `32 pkt/s`）；`gridyard-core`：`CoreCommand::InquirePeer`（非法地址同步返 `ProtocolViolation`）与 `CoreEvent::InquiryFailed`（封闭 4 值，零新错误码） | `Pass` |
| **B13** 稳定监听端口 | `gridyard-storage/src/prefs.rs`：封闭键集增第 13 键 `listen_port`（`1024..=65535`，默认 `None`，不纳入业务备份）；`gridyard-core/src/runtime.rs`：保留 `CoreRuntime::start` 零隐式偏好写入，新增 `CoreRuntime::start_with_persisted_listen_port` 供桌面壳 `main.rs` 优先绑定持久化端口、冲突按 `LISTEN_FALLBACK_PORTS = 8` 或 OS `0` 回退并写回 | `Pass` |
| **B3** `peers_cache v2` / 别名 / IP 排序 | `gridyard-storage`：`schema.rs` 升至 `LATEST_SCHEMA_VERSION = 2`（`V2_DDL` 三列 + 迁移前 `VACUUM INTO` 快照）；`backup.rs` 增可选 `peer_aliases`（严格校验，绝不触碰 `trust_pins.json`）；`gridyard-core`：仅已配对路径经 FIFO 单写 Actor `upsert`（未认证发现候选绝不落库）、`ListKnownPeers` → `KnownPeersSnapshot`（上限 `500`、历史库降级仍返信任库主键集）、`SetPeerAlias` → `PeerAliasUpdated`（UTF-8 `<= 64 B` 无控制字符）；`host.rs`：Linux/Win/macOS 四档 IP 排序（排除公网、`100.64.0.0/10`、`198.18.0.0/15`）并扩展 `HostEnvDto.lan_candidates`（保留 `GY_LAN_ADDRS`） | `Pass` |
| **B6** 原生选择器 | `apps/desktop-tauri/src-tauri/src/main.rs` 接入 `.plugin(tauri_plugin_dialog::init())`（消除既有 `unused_dependencies` 提示）；`ipc.rs` 实现异步 `pick_files` / `pick_directory` 并严格净化路径（字节绝不经 JS/IPC，零放宽 `capabilities/default.json`） | `Pass` |
| **B5** 名片与增量契约 | 新增 `apps/web-ui/shared/connect_card.ts`（Crockford Base32、`46..=141 B` 大端序、IEEE CRC-32、私网/链路本地/ULA、`<=4` 地址）与 `connect_card.test.mjs`（60 组往返、负例全拒、230 字符 `GY1-` 与 `qr.ts` Alphanumeric v9 EC-M 联测）；新增 `crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave1.json` 与 `t019_wave1.rs`；同步 `schemas.ts`（Zod v4）、`contract_parity.test.mjs`、`desktop/state.ts` 最小 reducer | `Pass` |

## 2. 关键收敛说明

- `crates/gridyard-net/src/lib.rs` 已回滚为 0 字节 diff；`gridyard-core` 在 `src/dto.rs` 内提供等价 `pub(crate) fn is_lan_or_loopback`，确保全部修改文件 100% 落于执行单 §3 字面白名单。
- `crates/gridyard-core/tests/core_e2e.rs:2307`（原 `history_accepted = 31` vs `26`）通过在 `runtime.rs` 移除 `handle_net_event` 的额外 `sync_paired_peer_from_live` 钩子、并拆分 `start` / `start_with_persisted_listen_port` 根治，未触碰 `core_e2e.rs`。

## 3. 确定性离线验证收据（Linux/x86_64）

| 验证组 | 命令范围与关键结果 | 退出码 | 日志 |
| :--- | :--- | :--- | :--- |
| 根核心 7 crate | `cargo fmt --all -- --check`；4 组 `cargo clippy ... -D warnings` 0 警告；`cargo test --workspace --offline` **`73 suites / 583 passed / 0 failed / 0 ignored`**（含 `t019_wave1` 4/4、`core_e2e` 4/4）；`cargo deny --offline --locked check licenses` → `licenses ok`；`cargo tree` → `ROOT_TREE_ZERO_GUI_OK` | `0` | `target/p1/t019-final-root-test.log`、`target/p1/t019-final-root-deny.log` |
| 桌面壳 (`apps/desktop-tauri/src-tauri`) | `cargo fmt -- --check`；`cargo clippy --offline --locked --all-targets -- -D warnings` 0 警告（`unused_dependencies` 已消除）；`cargo test --offline --locked` **`15 passed / 0 failed / 0 ignored`**；`cargo deny --offline --locked check licenses` → `licenses ok` | `0` | `target/p1-tauri/t019-final-desktop-test.log`、`target/p1-tauri/t019-final-desktop-deny.log` |
| 前端 (`apps/web-ui`) | `node scripts/typecheck.mjs`；`node scripts/build.mjs --check-portal`（embedded portal byte-for-byte match）；`node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` **`66 passed / 0 failed`**（含 `connect_card` 60 组往返、QR v9 联测、`core_dtos.v1_3_wave1.json` 双向 parity、`hostEnvSchema.lan_candidates`、G1–G14 静态/文案卫生） | `0` | `target/p1/t019-final-webui-test.log` |
| `P0-SETUP` 基线哈希 | `BASELINES_COUNT: 6, MISMATCHES: {}` | `0` | 命令 stdout |

## 4. 文件白名单与红线审计

- **修改（21）**：`crates/gridyard-net/src/{api,config,disco,node}.rs`、`crates/gridyard-storage/src/{backup,history,lib,prefs,schema}.rs`、`crates/gridyard-storage/tests/{history_schema,preferences_backup}.rs`、`crates/gridyard-core/src/{dto,lib,runtime}.rs`、`crates/gridyard-core/src/runtime/dispatch.rs`、`apps/desktop-tauri/src-tauri/src/{host,ipc,main}.rs`、`apps/web-ui/desktop/state.ts`、`apps/web-ui/shared/schemas.ts`、`apps/web-ui/tests/contract_parity.test.mjs`。
- **新建（4 + 本交接单）**：`apps/web-ui/shared/connect_card.ts`、`apps/web-ui/tests/connect_card.test.mjs`、`crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave1.json`、`crates/gridyard-core/tests/t019_wave1.rs`、`docs/handoffs/T-019-wave1-mvp-backend-handoff.md`。
- **同步文档（仅顶部写入者与 §1.3）**：`docs/STATUS.md`（§2/§3 零改动）。
- **红线核验**：零 `Cargo.toml`/`Cargo.lock`/`deny.toml`/`package*.json`/`capabilities/default.json`/旧 fixture（`v1`/`v1_2_ext`）/`views.tsx`/`components.tsx`/`main.tsx`/`styles.css`/`bridge.ts`/`portal/`/`docs/{decisions,adr,specs,design,phase0,reviews,tasks}/`/`tests/e2e-oracle/`/`THIRD_PARTY_NOTICES.md` 改动；零 Wave 2/B17 提前实现。

## 5. 未覆盖项（`NotRun`）

- 5 入口 IA 界面、`views.tsx`/`styles.css` 与 `connect_card`/常用设备/单播询问 UI 接线（按边界留待执行单 #5）。
- Windows / macOS 实机构建与运行、`host.rs` 真机 `ipconfig`/`ifconfig` 网卡环境及校园实网发现/单播验证（`NotRun`）。
- 桌面端 `tauri-plugin-dialog` 图形化文件选择器人工点击演练（`NotRun`，已由单元路径净化与编译/插件初始化覆盖）。
