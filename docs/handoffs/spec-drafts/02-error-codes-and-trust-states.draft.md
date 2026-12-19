# SPEC-02 预稿：全局错误码表、四态信任状态机与 R3 诊断 Schema

> **状态：DRAFT — PENDING PHASE 0 EXIT GATE（未解锁 docs/specs/；仅作 Phase 0 出门后审核升格预稿）**

- **依据来源**：`docs/design/03-screens-and-security-ux-spec.md`（§3.5、§4、§5.4–5.5、§6、§8.2–8.3）、`docs/reviews/B1-B6-closure-matrix.md`（`B3`/`B6`/`R1`/`R2`/`R3`）、`docs/phase0/phase0-verification-and-survey.md`（§1.3）、`docs/phase0/workspace/prototypes/{m2-fs-atomic,m3a-https,m4-proto-v2-state-machine,m5-peer-relay-e2e,m6-trust-pins-and-storage-resilience,m8-five-tier-conn-engine}/src/`、`docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/`。
- **目标归属**：Phase 0 全部门禁签收后收口进 `docs/specs/SPEC-01-protocol-v2.md` 与 `gridyard-core` / `apps/web-ui` 统一错误契约。

---

## 1. 错误分级与 UI 诚实底线

- **三类强制区分**（`03-screens-and-security-ux-spec.md` §8.3）：
  1. **可重试**：提供明确“重试”或“从头重新发送”主动作；
  2. **需人工介入**：给出唯一合规下一步动作（如更换本地接收目录、带外核验指纹）；
  3. **策略硬阻断**：诚实说明策略依据，**严禁**伪造“跳过”“强行继续”“应用锁降级”按钮。
- **零信息泄露**：禁止向 UI 打印 Rust `Debug` 输出、堆栈回溯、内部函数名、环境变量、秘密 PIN/Token 或本机私有绝对路径。
- **零公网假设**：禁止出现“请检查是否连接互联网”“联系云端客服”“已自动上传错误报告”。

---

## 2. 全仓统一错误码表（六层映射）

| 层级 | 错误码（原型 / UX 现状） | 触发条件 / HTTP 状态 | UX 文案摘要（对齐 `03` 规范） | 恢复动作 / 重试策略 | 关联组件模块（`ui-design-system-lab/src/components/`） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **协议** | `BadMagic` / `BadFrameHeader` | 魔数或帧头校验失败（`m4`/`m8`） | 协议头无效，连接已断开 | 关流丢弃半帧；可重试建连 | `transfer_reducer.ts` |
| **协议** | `UnsupportedVersion` | 版本 `!= 2`（`m4`） | 对端协议版本不兼容 | 不自动重试；提示升级版本 | `conn_tier_badge.ts` |
| **协议** | `InvalidMsgType` / `UnknownFrameKind` | 未知帧类型字节（`m4`/`m8`） | 收到不支持的消息类型 | 关流拒收；不重试 | `transfer_reducer.ts` |
| **协议** | `PayloadTooLarge` / `FrameTooLarge` | 超载荷上限（`4 MiB` / `256 KiB`） | 数据帧超过安全上限，已拒绝 | 关流；不重试 | `transfer_reducer.ts` |
| **协议** | `NonMonotonicGeneration` | `next_gen <= highest_gen`（`m4`） | 会话代次异常，已拦截重放 | 丢弃；防复活，禁重试旧代次 | `transfer_reducer.ts` |
| **协议** | `StaleGeneration` | 迟到帧代次不匹配或为 `0` | （静默丢弃，仅记脱敏调试日志） | 零 UI 闪烁，不复活 | `transfer_reducer.ts` |
| **协议** | `TerminalSession` | 终态会话收到迟到帧/流头 | （静默丢弃，保持既有终态） | 禁止复活会话 | `transfer_reducer.ts` |
| **协议** | `InvalidTransition` | 非法状态转移（如 `Receiving` 直收 `TransferDoneAck`） | 会话状态异常，传输已中止 | 关流清理 `.part`；可重发 | `transfer_reducer.ts` |
| **协议** | `ChatRelayForbidden`（`m4`/`m5`/`m8`） / `ChatRelayDisallowed`（UX） | 中继路径发聊天帧（`DEC-016`） | “当前为中继路径，按开发期安全策略在线聊天仅限直连” | 保留草稿、禁自动重试；切直连可发 | `conn_tier_badge.ts`（`isChatAllowedForTier`） |
| **协议** | `NonLoopbackForbidden` | `m8` 测试护栏拒非回环地址 | 内部测试护栏（非生产错误码） | **TBD**：仅限测试构建 | — |
| **协议** | `IoError` / `CodecError` | 底层读写或编解码失败（`m4`） | 传输读写或格式解析失败 | 原生按 `.part` 续传；Web 清理 | `transfer_reducer.ts` |
| **传输** | `TicketMalformed` / `TicketInvalid` | 中继票据 JSON 异常或 HMAC 失败（`m5`） | 中继票据无效，连接已关闭 | 重新申请票据建连（有界） | `conn_tier_badge.ts` |
| **传输** | `TicketRoleMismatch` / `TicketRejected` | 票据角色不符（`m5`）/ 泛拒（`m8`） | “中继会话票据不匹配，连接已安全关闭。” | 重新发起连接 | `conn_tier_badge.ts` |
| **传输** | `TicketExpired` / `TicketReplayed` | 票据过期或 `ticket_id` 重放（`m5`） | 中继票据已过期或被使用 | 丢弃重连，不复用旧票据 | `conn_tier_badge.ts` |
| **传输** | `manifest_mismatch`（含 `same_mtime_content`） | 源 `size`/`mtime_ns`/`blake3_root` 变更 | “发送端源文件在中断后已变化（内容摘要不匹配），已拒绝续传并清理旧缓存。” | 按钮转**`从头重新发送`** | `transfer_reducer.ts` |
| **传输** | `corrupted_meta` / `expired` | `.part.meta` 损坏或超 `24h` TTL | “本地续传记录已损坏，已安全清理残留临时文件并从头传输。” | 自动从偏移 `0` 重启 | `transfer_reducer.ts` |
| **传输** | `DigestMismatch` | 块或整文件 `blake3` 不一致 | “文件校验未通过，未写入正式目录，临时文件已清理。” | `≤500 ms` 删 `.part`；可重发 | `transfer_reducer.ts` |
| **存储** | `Collision`（单次）/ 超 `64` 次避让 | 目标已存在（`m2`）/ 避让上限耗尽 | 单次自动另存 `name (n)`；超 64 次提示目录同名过多 | 单次自动递增；超限人工换目录 | `transfer_reducer.ts` |
| **存储** | `DiskPublishUnsupportedFs` | 无覆盖改名与硬链均不支持（`m2`） | “当前接收目录不支持安全的无覆盖原子写入，已阻止保存以防覆盖原有文件。” | **硬阻断**：仅`更换本地接收目录`/`取消未完成项` | `transfer_reducer.ts` |
| **存储** | `UnsupportedPlatform` | 非 Linux/Win/macOS 目标（`m2`） | 当前平台暂不支持安全原子发布 | 不重试；硬阻断 | — |
| **存储** | `PublishedButSourceRetained` | 硬链已发布但源 `unlink` 失败（`m2`） | 文件已保存，但临时源未能清理 | **保留目标**，严禁回滚删除 | — |
| **信任** | `TrustPinsCorrupted`（`m6`） / `StoreCorruptOrUnreadable`（UX） | `trust_pins.json` 截断/脏 JSON/版本错 | “本地信任库损坏或无法安全写入，已停用所有自动信任与业务传输（历史记录仍可只读查看）。” | **致命 fail-closed**；L3 持久红横幅 | `trust_state_view.ts` |
| **信任** | `TrustRequired:Untrusted\|Pending\|Revoked` | 未处于 `Trusted`（`m6`） | 按状态提示发起配对/完成指纹核对/重新配对 | 零投递、零弹窗、零落库 | `trust_state_view.ts` |
| **信任** | `TrustMismatch`（`m6`） / `MismatchLocked`（UX） | 公钥与钉扎不符（`m6`） | “对方设备公钥指纹与已信任记录不符，已锁定全部传输与自动重连。” | 双指纹 `[≠]` 对比 + 带外核验 | `trust_state_view.ts` + `fingerprint_grid.ts` |
| **信任** | `TrustMismatchPersistFailed`（`m6`） / `MismatchPersistFailed`（UX） | 错配锁定落盘失败（`m6`） | 同 `StoreCorruptOrUnreadable` | 内存保持锁定，传播错误，禁放行 | `trust_state_view.ts` |
| **Web** | `BadRequestTeHeader`（`400`） | 全路由含 `Transfer-Encoding`（`m3a`） | 请求头不合规，已关闭连接 | 不消费 PIN；`Connection: close` | `pin_input.ts` |
| **Web** | `PinInvalidOrWrong`（`400`/`401`） | 非 6 位 ASCII 数字或 PIN 错 | “PIN 不正确，还可以尝试 N 次” | `aria-live="polite"`；不泄露秘密 | `pin_input.ts` |
| **Web** | `PinLocked60s`（`423`） | 连续错 5 次锁 60s 并轮换令牌 | “PIN 连续错误 5 次，已锁定 60 秒并作废当前令牌（HH:MM:SS 解锁）。” | 镜像服务端锁态，防刷新绕过 | `pin_input.ts`（`PIN_LOCK_DURATION_MS=60_000`） |
| **Web** | `HostOriginForbidden403`（`403`） | 非法/双 `Host`/`Origin`、缺令牌或无 ACK | “请求来源未通过本地安全校验，已拒绝访问。” | 禁重试绕过；用桌面端正确链接 | `modal_sheet.ts` |
| **Web** | `BodyTimeout408` / `BodyTooLarge413` / `LengthRequired411` / `UnsupportedMedia415` | 非流式体 `>3s` / `>1024B` / `/upload` 缺 CL / `/compat` 非 JSON | 请求超时、过大或格式不支持 | `Connection: close`；不计 PIN 错 | — |
| **Web** | `UploadBusy429`（`429`） | `upload_slot` 并发槽已满（`m3a`） | 当前已有上传进行中，请稍后重试 | 用户手动稍后重试 | `toast_queue.ts` |
| **诊断** | `NoReachablePath`（`Tier 4`） | 所有授权路径均未建连（`m8`/UX） | “当前授权探测范围内未观察到可达路径，详情见 R3 诊断卡片。” | 打开 R3 诊断卡片 | `conn_tier_badge.ts` |

> **注**：`ui-component-kit` 现有 8 模块已于 Wave 2 在 `ui-design-system-lab/src/components/` 通过 `node --test` `43/43`，但统一错误码→文案查表器尚未独立封装（标 **`TBD`**）。

---

## 3. `TrustAuthError` 严格四态与防降级不变量

### 3.1 后端四态 ↔ `m6` 状态 ↔ UI 视图映射（严禁折叠）

| `ADR-001` §1.2 四态 | `m6` `TrustStore` 字段 | UI 视觉态（`03` §4.1） | 允许操作 | 严禁操作（fail-closed） |
| :--- | :--- | :--- | :--- | :--- |
| `NotPaired` | 无记录 / `TrustState::Untrusted` | `Untrusted`（空心灰盾） | 发起配对、查看/复制 64-hex 指纹 | 免确认接收、业务收发、自动续连 |
| `NotPaired`（配对中） | `TrustState::Pending` | `Pending`（沙漏强调蓝盾） | 核对 64-hex 指纹、勾选未预勾复选框后点`确认信任` | 自动放行、跳过勾选直接信任 |
| `TrustedMatch` | `TrustState::Trusted` + `mismatch_locked=false` | `Trusted`（实心勾盾） | 文件收发（仍须接收确认）、直连聊天、`吊销信任` | 公钥静默变更 |
| 显式吊销（独立于 `NotPaired`） | `TrustState::Revoked` | `Revoked`（斜线暗灰盾） | 查看吊销记录、`重新配对（重核指纹）` | 自动重连、任何业务传输 |
| `TrustedMismatch` | `Trusted` + `mismatch_locked=true` | `MismatchLocked`（红叹号盾） | 双指纹 4×4 `[≠]` 对比、`保持锁定`、带外核验二次确认→`Revoked` | **严禁直通 `Trusted`**、忽略风险继续 |
| `StoreCorruptOrUnreadable` | 加载解析/版本失败或 `MismatchPersistFailed` | 顶部持久 L3 红横幅 | 只读 SQLite 历史、排查指引、显式备份重建 | 严禁视作空表初始化覆盖或放行传输 |

```mermaid
stateDiagram-v2
    [*] --> Untrusted: "NotPaired"
    Untrusted --> Pending: "发起或收到配对请求"
    Pending --> Trusted: "核对 64-hex 指纹 + 手动勾选确认"
    Pending --> Untrusted: "拒绝或超时"
    Trusted --> Revoked: "用户显式吊销信任"
    Trusted --> MismatchLocked: "SPKI 不符 (TrustedMismatch)"
    Trusted --> MismatchPersistFailed: "SPKI 不符且磁盘写入失败 (内存仍锁)"
    MismatchPersistFailed --> MismatchLocked: "存储恢复后重落盘锁定"
    MismatchLocked --> Revoked: "带外 64-hex 核验 + 二次确认 (禁直通 Trusted)"
    Revoked --> Pending: "用户重新发起配对"
    StoreCorruptOrUnreadable --> StoreCorruptOrUnreadable: "fail-closed 阻断全部业务"
```

- **常量时间比对与 `P0-M6` 零越权实测**：
  - `m6/src/trust.rs:70,284` 使用 `constant_time_eq` 比对 SPKI hex（Phase 1 须替换为 `ring::constant_time::verify_slices_are_equal`）。
  - `T-003` §8 #5 固化：`MismatchPersistFailed` 时内存已置 `entry.mismatch_locked = true`（`trust.rs:285`），后续即使呈交原正确 SPKI 仍返 `TrustMismatch`（`0o555` 只读目录单测通过，`leftoverTempFiles=0`）。
  - `P0-M6` 实测：`Untrusted` / `Pending` / `Revoked` / `MismatchLocked` 四态下 `delivered=0`、`notifications=0`、`historyWrites=0`；人工确认转 `Trusted` 后 `2/2/2`。
- **完整 64-hex 指纹核验（`R1`）**：`fingerprint_grid.ts` 强制 `FINGERPRINT_HEX_LENGTH=64`、`4×4` 组（16 组 × 4 小写 hex），零省略号、零 `overflow: hidden` 裁切；差异组加危险底色 + 下划线 + `[≠]` 角标；未手动勾选核对框前`确认信任`禁用。

---

## 4. `DiskPublishUnsupportedFs` fail-closed 契约（`DEC-007` / `B3` / `R2`）

- 当底层文件系统既不支持原生无覆盖原子改名（Linux `renameat2(..., RENAME_NOREPLACE)` / macOS `renamex_np(..., RENAME_EXCL)` / Windows `MoveFileExW(src, dst, 0)`）也不支持硬链回退（仅限允许的 `EINVAL`/`ENOTSUP`/`EOPNOTSUPP` 分支）时，**必须立即 fail-closed 返回 `DiskPublishUnsupportedFs`**。
- **两条绝对禁令**：严禁调用覆写型 `std::fs::rename()`；严禁退化为进程内协作式应用锁。
- **UI 响应**：删除未发布的 `.part`，原目录哨兵零改动；渲染持久危险卡片，**仅提供** `更换本地接收目录` 与 `取消未完成项`。

---

## 5. `R3` 网络诊断结构化 JSON Schema（事实与未知双分）

- 严格遵守 `B6` / `R3`：超时**不能**唯一归因于 AP 隔离；可见路由无公网跳**不能**证明物理留域。
- **字段对齐注记**：`m8/src/scenarios.rs:686-690` 当前输出 `claimedRootCause: null`、`observedFacts`、`unknowns`、`guidance`；目标 Schema 将 `unknowns` 语义显式命名为 `unknownItems` 并加 `guessesAllowed: false` 与 `redacted: true`——最终字段名（`unknowns` vs `unknownItems`）标 **`TBD`**。

```json
{
  "$schema": "draft-2020-12",
  "title": "GridYardR3DiagnosticReport",
  "type": "object",
  "additionalProperties": false,
  "required": ["schemaVersion", "sampledAtUtc", "selectedTier", "connectionEstablished", "claimedRootCause", "guessesAllowed", "redacted", "observedFacts", "unknownItems", "guidance"],
  "properties": {
    "schemaVersion": { "const": 1 },
    "sampledAtUtc": { "type": "string" },
    "selectedTier": { "enum": ["Tier0Direct", "Tier1HolePunch", "Tier2PeerRelay", "Tier3ServerRelay", "Tier4Unreachable"] },
    "connectionEstablished": { "type": "boolean" },
    "claimedRootCause": { "type": "null" },
    "guessesAllowed": { "const": false },
    "redacted": { "const": true },
    "rateBudget": {
      "type": "object",
      "properties": { "maxPktPerSec": { "const": 32 }, "perAttemptTimeoutMs": { "maximum": 3000 } }
    },
    "observedFacts": {
      "type": "array",
      "items": {
        "type": "object",
        "required": ["tier", "target", "protocol", "outcome", "elapsedMs", "detail"],
        "properties": {
          "tier": { "type": "string" },
          "target": { "type": "string" },
          "protocol": { "type": "string" },
          "outcome": { "type": "string" },
          "elapsedMs": { "type": "number", "minimum": 0 },
          "detail": { "type": "string" }
        }
      }
    },
    "unknownItems": { "type": "array", "items": { "type": "string" } },
    "guidance": { "type": "array", "items": { "type": "string" } }
  }
}
```

- **脱敏约束**：导出摘要仅含聚合计数、布尔状态、错误码、前缀分类与时间戳；自动剔除私钥、PIN、Session Token 与用户主目录绝对路径。
- **`O1..O5` 禁止臆测边界**（`phase0-verification-and-survey.md` §1.3）：`O1` 只述“本次发现未收到应答、手动单播建连成功”；`O2` 只述“本次可见路由未观察到外部公网跳点”（静默跳/隧道/回程未知）；`O3` 不直断 AP 隔离；`O5` 只述“当前授权探测范围内未观察到可达路径”。

---

## 6. `TBD / 待冻结` 清单
1. 统一 `ChatRelayForbidden`（原型）与 `ChatRelayDisallowed`（UX）、`TrustPinsCorrupted`（原型）与 `StoreCorruptOrUnreadable`（UX）、`TrustMismatch` 与 `MismatchLocked` 的权威枚举名及可选数字 wire code。
2. 统一 R3 诊断字段名：`unknowns`（`m8`）vs `unknownItems`（目标 Schema），补齐 `retentionStatus: "lan" | "unknown"` 枚举。
3. 在 `apps/web-ui` 封装集中式错误码 → `03` 文案/按钮/ARIA 播报查表器（并确保与 `Zod` Schema 双向同步）。
