# Batch 2 冻结规格区（`docs/specs/`）

> **状态**：**`FROZEN (v1.5, 2026-12-26)`** —— 按 `DEC-017` 分级解锁，本目录自 `Phase 1-α` 起为首批核心 crate 的**唯一实现依据**与独立黑盒验收 Oracle 的对齐基准（v1.3 合入 `DEC-024`–`DEC-027` Wave 2 增量：`B14` 存在性询问与第 14 键 `presence_auto_refresh`、`B4` 会话历史分页回填/最近会话/内存未读水位、`B11` 14 键统一偏好读写、`B18` 已收文件索引与只删索引行、`B12` 完整联动、`B7` 门户按需启停与 `stop` ≤500 ms 清理、`B9` 中继宿主会话级授权与 `GYR1-` 整串邀请、`B15` 纯 Rust 系统通知与托盘计数、`B16` 纯 Tauri IPC 只定位不执行与门户 G2/G5/枚举泄漏清零；`02` 保持 `FROZEN (v1.1, 2026-12-20)` 53 码零变更，`core_dtos.v1*.json` 零修改）。
> **v1.5 增量**：T-028 按 DEC-029 冻结可选 TCP 校内协调服、分区邀请、17 键偏好及 `core_dtos.v1_5_t028.json`。五份旧夹具与 02 字节不变。
> **v1.4 增量**：T-027 冻结 DEC-016 方案 A、DEC-020 目录隔离与 DEC-028。新增夹具 `core_dtos.v1_4_t027.json`，四份旧夹具与 `02` 不动。

## 1. 冻结文档索引

| 文档 | 范围 | 主要消费者 |
| :--- | :--- | :--- |
| [01-proto-v2-wire-and-ack.md](01-proto-v2-wire-and-ack.md) | 协议 v2 `10 B` 帧头、`31 B` `GYS2` 流头与两级 `generation`、完整 `MsgType` 码表、`Hello` 协商与 JSON 契约、数据帧/块/两级哈希/`zstd`、防复活四条不变量、四阶段 ACK 状态机、部分失败保留与群发隔离、续传与半成品生命周期、Tier 0–4 与 `DEC-016` 端点守卫、`DEFAULT_DISCO_PORT = 35100` 与 B1/B2/B14 有界发现、B9 中继宿主会话级授权/配额/`GYR1-` 整串邀请、共享 JSON 夹具（含 T-027 中继协商及 `core_dtos.v1_4_t027.json`）与金标准向量、附录 A（`GY1-` 连接名片与物理网卡 IP 四档排序） | `gridyard-proto`、`gridyard-net`、`gridyard-core`、`gridyard-server` |
| [02-error-codes-and-trust-states.md](02-error-codes-and-trust-states.md) | 全仓 53 个规范错误码、`error_catalog.ts` 映射、分层定名、四态信任状态机、`DEC-019` 6 位 SAS 配对、`DiskPublishUnsupportedFs` fail-closed 契约、R3 诊断 JSON Schema、错误码与诊断夹具（Wave 1 / Wave 2 均零变更，裁决 A 保持 v1.1） | 全部 crate、`apps/web-ui` |
| [03-storage-sqlite-and-backup.md](03-storage-sqlite-and-backup.md) | `rusqlite` bundled 与 PRAGMA、FIFO 单写 Actor（含 B4/B18 只读查询）、应用数据目录布局、核心表 DDL 与迁移（`LATEST_SCHEMA_VERSION = 2`，B4/B18 复用既有三表只删 `transfer_items` 不删父会话不碰磁盘）、封闭键集 `app_preferences`（**17 键**，含三个不导出的协调服键及 `listen_port` 与 `presence_auto_refresh`，B11 严格校验显式 `ProtocolViolation`、`notification_privacy` 两档脱敏矩阵、B7 `web_portal_*` 落库）、损坏库三元组隔离、`trust_pins.json` 隔离、业务备份白名单（6 键 + 可选 `peer_aliases`）、`gridyard-fs-atomic` 契约（`DEC-020`）、按目录隔离的单实例锁、四阶段停机 | `gridyard-storage`、`gridyard-fs-atomic`、`gridyard-core`、`gridyard-web-portal` |
| [04-web-portal-security-and-phase1-cards.md](04-web-portal-security-and-phase1-cards.md) | `gridyard-web-portal` 安全基线（`DEC-006`/`DEC-019`）、分级 `Sec-Fetch-Site` 矩阵、HTTP 兼容档（禁生码）、`M3A-HTTP-TE-CL-001`、§1.8 门户按需启停（B7）、前端/IPC 边界（`DEC-021`、Wave 1/Wave 2 与 T-027、T-028 增量 DTO，`TAGS` 38/47，单文件转发和复制、`GYR1-`/`relay_invite.ts`、B15 纯 Rust 通知、B16 纯 Tauri IPC 定位目录与六码映射）、`WP-01`–`WP-09` 分级派单卡（含 `tauri-plugin-{dialog,notification,opener}` 约束）、分级开工门禁与 `B17` 边界 | `gridyard-web-portal`、`apps/web-ui`、`apps/desktop-tauri`、总架构师派单 |

- 四份文档相互引用的常量（块长、上限、错误码、时限）同值；冲突时以 `AGENTS.md` → `DECISION-REGISTER.md` → `ADR-001` → 本目录的顺序取高者，并立即登记修正。
- 每份文档末尾的「阶段归属与解锁条件表」集中列出归后续阶段的事项及其解锁条件；这些条目不是未决项，在解锁前不得擅自实施。

## 2. 相对旧 README 的变更

- 旧 README 预告的 `SPEC-01-protocol-v2.md`、`SPEC-02-phase1-work-packages.md`、`SPEC-03-e2e-oracle-spec.md` 不再使用。现冻结为四份 `01..04`：旧 `SPEC-01` 升格为 `01` 与 `02`；旧 `SPEC-02`（分卡实施计划）并入 `04` §3–§4 并按 `DEC-017` 重排阶段归属。
- 旧 `SPEC-03`（Oracle 细化手册）不在本目录产出：[../../tests/e2e-oracle/README.md](../../tests/e2e-oracle/README.md) 归**独立验收代理维护**，以本套冻结规格为对齐基准，严禁实现代理修改或削弱其断言。
- 旧 README 的“Phase 0 全部门控 `Pass` 方可解锁”前提已由 `DEC-017` 分级解锁取代。

## 3. 历史预稿与收据

- [../handoffs/spec-drafts/](../handoffs/spec-drafts/) 为**只读历史预稿**，其全部未决项已在本次升格中收口；预稿不再维护，不得作为实现依据。
- `docs/phase0/workspace/prototypes/` 的原型收据只沿用语义结论；`m1`/`m3b`/`m4`/`m8` 基于已被终稿推翻的帧/流头布局或块长，字节级行为以 `01` §13 金标准向量与重跑 Oracle 为准。

## 4. 变更控制

1. 任何需求口径、线协议字段、错误码、存储结构、安全参数或派单阶段的变更，必须**先在 [../decisions/DECISION-REGISTER.md](../decisions/DECISION-REGISTER.md) 登记并取得用户确认**，再修订对应规格并递增版本（`v1.1`、`v2.0` …）。
2. 执行代理严禁为“凑绿”修改本目录；`tests/e2e-oracle/README.md` 由独立验收代理在规格变更后同步，禁止削弱既有安全断言。
3. 修订时须同步更新受影响的其他冻结文档与共享 JSON 夹具（`crates/gridyard-proto/tests/fixtures/`），保持常量同值。
