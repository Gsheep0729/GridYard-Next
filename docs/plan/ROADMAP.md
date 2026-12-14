# GridYard-Next 研发路线与计划总导航（Roadmap）

- **文档版本**：v1.0
- **生成日期**：2026-12-14
- **实时进度看板**：请始终以 [docs/STATUS.md](../STATUS.md) 为当前唯一进度与单写入者权威快照。

---

## 一、全生命周期阶段划分与门禁

```text
  [Phase 0: 实网摸底 + 宿主/微原型定型门]   <── 当前所在阶段
                  │
                  ▼ (Phase 0 全部签收 Pass + 用户开工批复)
  [Batch 2: 规格冻结 (docs/specs/ 解锁)]
                  │
                  ▼
  [Phase 1: 核心闭环 MVP 实现 + E2E Oracle 黑盒验收]
                  │
                  ▼ (Phase 1 稳定验收)
  [Phase 2: 校园治理扩展、富交互与三端签发安装包]
                  │
                  ▼ (按校园实测反馈可选评估)
  [Phase 3: 可选增强（增量历史同步等）]
```

### 阶段 0：Phase 0 前置定型门（当前阶段）
- **详细执行清单**：[phase0-verification-and-survey.md](../phase0/phase0-verification-and-survey.md)
- **退出硬门条件**：
  1. `P0-SETUP`：离线构建与基础工具链冒烟 `Pass`。
  2. `P0-M1` / `P0-M2a,b,c` / `P0-M3a` / `P0-M3b`：四项高风险技术微原型（RPK+`yamux`、三端 `fs_atomic`、`axum` HTTPS 流式上传、原生 3 GB 块压缩续传）在目标平台实测 `Pass`。
  3. `P0-B1` / `P0-B2` / `P0-B3`：Linux、Windows、macOS 桌面宿主体验门全部 `Pass`（若 Linux Tauri 失败，完整执行 `P0-B-ALT` Electron 等效复验并全数 `Pass`）。
  4. `P0-B4` / `P0-B5`：真实手机/桌面浏览器 HTTPS 指纹+PIN 门、`cargo-deny`/npm 许可基线门 `Pass`。
  5. `P0-A`：校园 6 场景实网拓扑摸底表完成采样并形成策略参数建议。

### 阶段 1 前置冻结：Batch 2 规格定稿（Phase 0 通过后解锁）
- **入口目录**：[docs/specs/README.md](../specs/README.md)（Phase 0 期间锁定）
- **交付物**：
  - 线协议 v2 帧编码与 `TransferDoneAck` 状态机冻结规范
  - 全仓错误码映射表（含 `DiskPublishUnsupportedFs` 等 fail-closed 错误）
  - SQLite WAL Schema 与 `trust_pins.json` 迁移规则
  - 拆分清晰的 Phase 1 并行实现工作卡（按 crate 边界隔离）

### 阶段 2 实施：Phase 1 核心闭环（MVP）
- **严格实施依赖序**：
  1. **基础原语层**：`gridyard-proto`（无 IO 状态机与帧）→ `gridyard-fs-atomic`（三端唯一 `unsafe` 隔离区）→ `gridyard-storage`（SQLite WAL + `trust_pins.json`）。
  2. **网络与门户层**：`gridyard-net`（五级连通引擎 + RPK + `yamux`/可选 `quinn` + 3 GB 流水线）→ `gridyard-web-portal`（`B1 选项 A` HTTPS/PIN 门户）。
  3. **编排与服务端**：`gridyard-core`（Tokio Actor 组合根）→ `gridyard-server`（独立校内协调与目录二进制）。
  4. **界面与宿主**：`apps/web-ui`（共享 TS 前端）→ `apps/desktop-tauri`（或经 `Pivot` 确定的宿主）。
  5. **独立黑盒验收**：[tests/e2e-oracle/README.md](../../tests/e2e-oracle/README.md) 的 10 项破坏性故障注入用例（由独立验收代理维护执行）。

### 阶段 3 实施：Phase 2 校园网治理与工程发布
- 独立服务端房间/课题组分区目录、白名单与带宽限流配额、TCP/WSS 443 适配。
- 富交互扩展（图片/剪贴板/群聊，按实际需求触发并保持 v2 前向兼容）。
- Linux（AppImage/deb/AUR）、Windows（MSI/NSIS + WebView2 引导）、macOS（Universal DMG + 公证）签名与 SBOM 随包生成。

### 阶段 4 备选：Phase 3 按需扩展
- 仅在校园实测确有需求时审慎评估（如已配对设备增量历史同步），若增加多余同步复杂度可直接裁定永久不实施。

---

## 二、全仓文档按角色速查表

| 读者角色 | 建议阅读顺序 |
| :--- | :--- |
| **所有新接入会话（必读）** | 1. [AGENTS.md](../../AGENTS.md) → 2. [docs/STATUS.md](../STATUS.md) → 3. `docs/handoffs/` 最新一条交接 |
| **架构评审 / 需求与选型追溯** | 1. [DECISION-REGISTER.md](../decisions/DECISION-REGISTER.md) → 2. [01-requirements-baseline-and-delta.md](../decisions/01-requirements-baseline-and-delta.md) → 3. [02-tech-stack-and-ap-traversal-decision-log.md](../decisions/02-tech-stack-and-ap-traversal-decision-log.md) → 4. [ADR-001-architecture.md](../adr/ADR-001-architecture.md) |
| **Phase 0 原型与验证代理** | 1. [phase0-verification-and-survey.md](../phase0/phase0-verification-and-survey.md) → 2. [B1-B6-closure-matrix.md](../reviews/B1-B6-closure-matrix.md) → 3. `docs/phase0/workspace/` |
| **独立验收（Oracle）代理** | 1. [tests/e2e-oracle/README.md](../../tests/e2e-oracle/README.md) → 2. [B1-B6-closure-matrix.md](../reviews/B1-B6-closure-matrix.md) → 3. 冻结后的 `docs/specs/` |
| **开源许可与法务核对** | [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) + [LICENSE-MIT](../../LICENSE-MIT) / [LICENSE-APACHE](../../LICENSE-APACHE) |
