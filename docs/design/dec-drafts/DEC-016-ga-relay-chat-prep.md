# DEC-016 GA 预备草案：经中继每会话显式聊天开关

> **状态**：**`DRAFT — 待产品负责人裁决`**（2026-12-25，执行单 #9 / `T-024` 编制）。
> **硬边界**：本草案**不修改**任何协议、冻结规格、`error_code.rs`、运行时代码或 `DECISION-REGISTER.md`；当前 α/β/1.0 候选代码仍严格执行端点侧 `ChatRelayForbidden`。

## 1. 背景与当前基线

- **现行锁定口径**（`docs/decisions/DECISION-REGISTER.md` `DEC-016`，2026-12-19 修订）：因临时中继仅见 E2E 密文，聊天策略在**端点侧**执行。当前实现已就绪：
  - `crates/gridyard-proto/src/chat_guard.rs`：`RelayChatGuard` 仅当 `path == PathClass::Relay` 且 `effective_policy == ChatRelayPolicy::Allow` 时放行，否则三处守卫（发端、流头、帧级）均返回 `ChatRelayForbidden`。
  - `crates/gridyard-net/src/session.rs` 与 `crates/gridyard-net/tests/chat_relay_policy.rs`：默认及 α/β 恒发 `ChatRelayPolicy::Forbid`；即便双方均宣告 `Allow`，现行有效策略仍锁定 `Forbid`。
  - `crates/gridyard-core/tests/t023_full_journey.rs` 与 `apps/web-ui/tests/components.test.mjs`：已覆盖经中继禁聊、保留草稿与主恢复引导「发送文件」。
- **GA 前待决条件**：是否将「经中继聊天」由全局禁聊切换为「**每会话独立开关、默认关闭、开启后常驻『经中继』徽章**」。

## 2. 方案 A（推荐如须 GA 前开放）：最小增量落地每会话显式开关

仅涉及增量控制面与 UI，**不改线协议帧头、不新增错误码、不弱化 E2E 密文与 `trust_pins.json` 校验**：

1. **协议与状态机（`gridyard-proto` / `gridyard-net`）**
   - 沿用既有 `ChatRelayPolicy::{Forbid, Allow}` 枚举与 `ChatRelayPolicy::effective(local, peer)` 双端合意逻辑（任一方未显式开启即保持 `Forbid`）。
   - **会话级状态（内存态，不默认持久化）**：新建中继会话默认 `local_chat_policy = Forbid`；仅当用户在当前会话内显式确认开启且对端同会话亦为 `Allow` 时，会话守卫切换为 `Allow`。断连或重连后自动复位为 `Forbid`，杜绝静默跨会话授权。
   - **速率与体积边界**：中继聊天继续受既有控制流限速与单条消息上限约束；中继节点始终仅转发 E2E 密文，零明文可见、零落盘。
2. **Core DTO 增量（须先修订 `docs/specs/` 与新夹具）**
   - 新增增量命令 `SetRelayChatPolicy { peer_id, session_id, allow: bool }`（严禁改动 `core_dtos.v1.json` 既有字段），返回既有 `CoreEvent` 扩展字段或新增状态通知事件告知双方当前生效态（`forbid` / `awaiting_peer` / `allowed`）。
   - 日志继续走 `logging.rs` 脱敏管线，不记录聊天正文、`GYR1-` 邀请或 `ticket_id`。
3. **UI 与文案契约（零「安全」二字，遵循 `DESLOP_REVIEW.md`）**
   - 经中继会话默认展示既有禁聊横幅并保留草稿；旁增次级入口「本会话临时允许聊天」（默认关闭，点击内联展开说明「聊天内容同样经临时中继转发，仅本次连接有效，断开即恢复关闭」）。
   - 开启并获对端同意后，输入框与会话标题栏**常驻琥珀色「经中继」徽章**；任一方随时可一键关闭并立即复位为 `Forbid`。
4. **验收门禁**：补双端单向开启（仍拒返 `ChatRelayForbidden`）、双向开启（可聊且常驻徽章）、断连重连复位（自动回 `Forbid`）与中继节点零明文可见测试。

## 3. 方案 B：维持 1.0 禁聊，延后至 1.x

- **做法**：GA / 1.0 保持当前端点侧 `Forbid` 行为不变；在发布说明中诚实写明「经中继临时连接仅支持传文件，不支持聊天；直连恢复后可照常聊天」。
- **影响**：零代码与零规格变更风险，加快 `P0-A` 校园实网与 Win/macOS GA 验收；代价是在校园 AP 隔离常驻中继场景下保留「文件通而聊天断」的体验断层。

## 4. 风险与依赖对比

| 维度 | 方案 A（GA 前落地） | 方案 B（1.0 维持禁聊，延至 1.x） |
| :--- | :--- | :--- |
| 体验连续性 | 解决 AP 隔离场景聊天断层 | 保留断层（有草稿保留与引导） |
| 规格/代码改动 | 需修订 `DEC-016`、`docs/specs/`、新 DTO 夹具及双端测试 | 零改动 |
| 隐私与误操作风险 | 靠双端显式开启 + 断连复位 + 常驻「经中继」徽章收敛 | 最小（默认全面禁止） |
| GA 排期影响 | 中（约 1 张独立开发卡 + 复测） | 零 |

## 5. 待产品负责人拍板

- [ ] **选择方案 A**（授权另签独立任务卡修订 `docs/specs/` 后实施每会话显式开关）
- [ ] **选择方案 B**（1.0 维持经中继禁聊，`DEC-016` GA 条款顺延至 1.x 并登记 `DECISION-REGISTER.md`）
