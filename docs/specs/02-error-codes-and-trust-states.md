# 02 — 全仓统一错误码、四态信任状态机与 R3 诊断 Schema（Error Codes & Trust States）

- **文档状态**：**`FROZEN (v1.1, 2026-12-20)`** —— 全仓错误码的单一权威目录；`gridyard-proto` 错误码枚举、`gridyard-storage` / `gridyard-fs-atomic` 错误映射与保留的 `error_catalog.ts` 的共同基准（v1.1 同步 `DEC-022` 与 `M2`/`M5`/`M6`/`M11` 勘误）。
- **依据来源**：`AGENTS.md` §1.2–2.5；`docs/decisions/DECISION-REGISTER.md` v2.1（`DEC-006`/`007`/`008`/`016`/`018`/`019`/`020`/`021`/`022`）；`docs/adr/ADR-001-architecture.md` v1.4（§1.2、§3.1、§4 模块 3–5、§5.2）；`docs/handoffs/batch2-decision-sheet.md` §8（`B2-D09`–`D15`、`D20`–`D23`）；`docs/design/03-screens-and-security-ux-spec.md` §4、§6、§8；`docs/reviews/B1-B6-closure-matrix.md`（`B3`/`B6`/`R1`–`R3`，其中 R1 硬前置注记已由 `DEC-019` 取代）；升格对象 `docs/handoffs/spec-drafts/02-error-codes-and-trust-states.draft.md`；`P0-M2`/`M3a`/`M6`/`M8` 实测收据与 `error_catalog.ts`（`node --test 82/82`，只读）。
- **变更控制**：新增、改名或改义任何错误码、信任态或 Schema 字段，必须先在 `DECISION-REGISTER.md` 登记并取得用户确认；执行代理严禁为“凑绿”增删错误码。
- **协议关联**：线协议字段、帧/流头与状态机见 `01`；存储、信任库落盘与 `fs-atomic` 契约见 `03`；门户鉴权见 `04`。

---

## 1. 错误分级与 UI 诚实底线

- **三类强制区分**（UX 规范 §8.3）：**可重试**（提供明确“重试”或“从头重新发送”主动作）；**需人工介入**（给出唯一合规下一步，如更换本地接收目录、带外核验指纹）；**策略硬阻断**（诚实说明策略依据，**严禁**伪造“跳过”“强行继续”“应用锁降级”按钮）。
- **零信息泄露**：禁止向 UI 输出 Rust `Debug` 字符串、堆栈回溯、内部函数名、环境变量、秘密 PIN/Token 或私有绝对路径；`IoError`/`CodecError` 携带的底层错误文本只进脱敏日志。
- **零公网假设**：严禁出现“请检查是否连接互联网”“联系云端客服”“已自动上传错误报告”等文案。

## 2. 全仓统一错误码表

### 2.1 编码规则（`B2-D09`）

- 线上 `error_code` 为稳定 ASCII **`PascalCase` 字符串**，匹配 `^[A-Z][A-Za-z0-9]*$`，长度 **`1..=64 B`**；**不分配数字 wire code**。
- Rust 侧为单一穷尽枚举 `ErrorCode`，**必须含 `Unknown(String)` 兜底**：解析未知字符串得 `Unknown(s)`（要求 `1 ≤ s.len() ≤ 64` 且纯 ASCII，超限输入直接按 `ProtocolViolation` 丢弃）；序列化原样回写该字符串。
- `code()` 与 `parse()` 互为逆运算（`Unknown` 除外）；`Display` 只输出规范码。
- 层级标识（与 `error_catalog.ts` 的 `ErrorCategory` 同值）：`protocol` / `transport` / `storage-publish` / `trust-pairing` / `portal-auth` / `connectivity`。

### 2.2 错误码表（53 个规范码）

| 错误码 | 层级 | 触发条件 | UX 文案摘要 | 恢复动作 | 用户可见 |
| :--- | :--- | :--- | :--- | :--- | :---: |
| `BadFrameHeader` | `protocol` | 流头魔数/长度/结构非法或头部截断 | 协议头无效，连接已断开 | 关闭连接；可重新建连 | 是 |
| `UnsupportedVersion` | `protocol` | 帧头/流头 `Ver` 或 `Hello` 主版本不兼容 | 对端协议版本不兼容 | 升级到一致版本后重试 | 是 |
| `InvalidMsgType` | `protocol` | `MsgType` 码位未分配或 `StreamKind` 未知 | 收到不支持的消息类型，连接已关闭 | 关流；不重试 | 是 |
| `ProtocolViolation` | `protocol` | 字段级违约：`Flags` 保留位非零、`chunk_size` 越界或非 4096 倍数、`offset` 非对齐、`Len` 与子头不符、解压失败或超 `uncompressed_len`、非 `Hello` 帧结构非法、帧类型与流类型不符 | 对端数据不符合协议约定，已安全拒绝 | 关闭受影响流；可重发 | 是 |
| `PayloadTooLarge` | `protocol` | `Len` 超过该帧类型上限 | 数据帧超过安全上限，已拒绝 | 关流；不自动重试 | 是 |
| `NonMonotonicGeneration` | `protocol` | 打开代次为 0 或不大于已见最高代次 | 会话代次异常，已拦截重放 | 仅允许更高代次或全新会话 | 是 |
| `StaleGeneration` | `protocol` | 迟到或零代次的帧与流头 | （静默丢弃） | 无；仅脱敏调试日志 | 否 |
| `TerminalSession` | `protocol` | 终态会话收到迟到帧或流头 | （静默丢弃） | 无；禁止复活 | 否 |
| `InvalidTransition` | `protocol` | 非法状态转移（如 `Receiving` 直收 `TransferDoneAck`） | 会话状态异常，传输已中止 | 关流并清理 `.part`；可重发 | 是 |
| `ChatRelayForbidden` | `protocol` | 中继路径出现聊天（`DEC-016`，端点侧三处守卫） | “当前为中继路径，按开发期安全策略在线聊天仅限直连” | 保留草稿、禁自动重试；切直连后可发 | 是 |
| `IoError` | `protocol` | 底层读写失败 | 传输读写失败，连接已中断 | 原生保留 `.part` 可续传；Web 清理；可重试 | 是 |
| `CodecError` | `protocol` | 控制帧 JSON 解析或序列化失败（非 `Hello`） | 数据格式解析失败，传输已中止 | 关流；可重试 | 是 |
| `TicketMalformed` | `transport` | 中继票据结构非法 | 中继票据无效，连接已关闭 | 重新申请票据建连（有界） | 是 |
| `TicketInvalid` | `transport` | 票据 HMAC 校验失败 | 中继票据无效，连接已关闭 | 同上 | 是 |
| `TicketRoleMismatch` | `transport` | 票据角色与声明不符或非 `sender`/`receiver` | 中继会话票据不匹配，连接已安全关闭 | 重新发起连接 | 是 |
| `TicketRejected` | `transport` | 中继泛拒（帧类型、角色、模式或票据非法，重放） | 中继会话票据不匹配，连接已安全关闭 | 重新发起连接 | 是 |
| `TicketExpired` | `transport` | 票据已过期 | 中继票据已过期，连接已安全关闭 | 丢弃重连，不复用旧票据 | 是 |
| `TicketReplayed` | `transport` | `ticket_id` 重放 | 中继票据已被使用，连接已安全关闭 | 丢弃重连，不复用旧票据 | 是 |
| `ManifestMismatch` | `transport` | 源文件 `(size, mtime_ns)` 或 `blake3_root` 变更，或 `.part.meta` 绑定五元组与清单不一致 | “发送端源文件在中断后已变化（内容摘要不匹配），已拒绝续传并清理旧缓存。” | 按钮转为 `从头重新发送` | 是 |
| `CorruptedMeta` | `transport` | `.part.meta` 损坏或无法解析 | “本地续传记录已损坏，已安全清理残留临时文件并从头传输。” | 自动从偏移 0 重启 | 是 |
| `ResumeExpired` | `transport` | 续传缓存超过 `86400 s` TTL | “本地续传记录已超过保留期限，已安全清理残留临时文件并从头传输。” | 自动从偏移 0 重启 | 是 |
| `InvalidPrefix` | `transport` | 续传偏移或前缀摘要与 `.part` 实际内容不一致 | “本地续传数据与续传记录不一致，已安全清理残留临时文件并从头传输。” | 自动从偏移 0 重启 | 是 |
| `DigestMismatch` | `transport` | 块或整文件 `blake3` 校验不一致 | “文件校验未通过，未写入正式目录，临时文件已清理。” | ≤ 500 ms 删 `.part`；重新发送该文件 | 是 |
| `UnsafePath` | `transport` | `rel_path` 含 `..`、绝对路径、平台保留名或归一化后逃逸根目录 | “文件名或路径不安全，已拒收该条目。” | 发送端改名后重发 | 是 |
| `PeerDisconnected` | `transport` | 对端连接中断 | “对端连接已中断，传输未完成。” | 原生可重试续传 | 是 |
| `Collision` | `storage-publish` | `name (n)` 避让 64 次后仍冲突 | “目标目录中已存在过多同名文件，未能自动生成新文件名。” | 更换接收目录或整理同名文件 | 是 |
| `DiskPublishUnsupportedFs` | `storage-publish` | 目标文件系统既不支持无覆盖原子改名也不支持硬链 | “当前接收目录不支持安全的无覆盖原子写入，已阻止保存以防覆盖原有文件。” | 硬阻断：仅 `更换本地接收目录` / `取消未完成项` | 是 |
| `UnsupportedPlatform` | `storage-publish` | 非 Linux/Windows/macOS 目标 | “当前平台暂不支持安全原子发布。” | 不重试；硬阻断 | 是 |
| `PublishedButSourceRetained` | `storage-publish` | 硬链已发布但源 `unlink` 失败 | “文件已保存，但临时源未能清理。” | 保留目标，严禁回滚删除 | 是 |
| `DiskFull` | `storage-publish` | 接收磁盘空间不足 | “接收磁盘空间不足，未能保存文件。” | 更换接收目录或腾出空间后重试 | 是 |
| `PermissionDenied` | `storage-publish` | 接收目录无写入权限 | “接收目录没有写入权限，未能保存文件。” | 更换接收目录 | 是 |
| `CompatPublishIncomplete` | `storage-publish` | 兼容发布模式复制中途崩溃，重启后经意图日志发现最终文件名下遗留半成品 | “文件未能完整写入（非原子兼容模式），同名文件已保留，请人工检查后重试。” | 人工检查后重试；系统绝不自动删除用户侧文件 | 是 |
| `OwnedStatePathRejected` | `storage-publish` | `replace_owned_state_file()` 目标不在应用数据目录，或文件名不在白名单 | （内部不变量与审计） | 拒绝写入并记审计日志 | 否 |
| `AnotherInstanceRunning` | `storage-publish` | OS 级进程单实例锁已被占用 | “GridYard 已在运行，请勿重复启动。” | 激活已有实例后退出 | 是 |
| `HistoryStoreCorrupt` | `storage-publish` | SQLite 历史库损坏、不可读或迁移失败，已三元组隔离并重建 | “本地历史记录已损坏并已隔离备份，历史列表已重置；已信任设备与文件传输不受影响。” | 可从隔离备份人工恢复 | 是 |
| `TrustPinsCorrupted` | `trust-pairing` | `trust_pins.json` 截断、JSON 损坏、版本不符或超过 `1 MiB` | “本地信任库损坏或无法安全写入，已停用所有自动信任与业务传输（历史记录仍可只读查看）。” | 致命 fail-closed；持久 L3 红横幅；`备份并修复信任库` | 是 |
| `TrustRequired` | `trust-pairing` | 对端未处于 `TrustedMatch`（`detail`：`Untrusted` / `Pending` / `Revoked`） | 按 `detail`：“尚未配对” / “信任确认尚未完成” / “信任已被吊销”，已阻止传输 | 发起配对 / 核对后确认信任 / 重新配对 | 是 |
| `TrustMismatch` | `trust-pairing` | 呈交公钥与钉扎不符 | “对方设备公钥指纹与已信任记录不符，已锁定全部传输与自动重连。” | 双指纹 `[≠]` 对比 + 带外核验 | 是 |
| `TrustMismatchPersistFailed` | `trust-pairing` | 错配锁定落盘失败（内存保持锁定） | 同 `TrustPinsCorrupted` 文案 | 内存保持锁定、传播错误、禁放行 | 是 |
| `SasMismatch` | `trust-pairing` | 6 位 SAS 比对失败，配对会话立即断开 | “配对码不一致，连接已断开，请确认对方设备后重试。” | 核对后重新发起配对 | 是 |
| `PairingCooldownLocked` | `trust-pairing` | 连续 3 次 SAS 失败进入冷却 | “配对失败次数过多，已暂时锁定，请稍后重试。” | 等待冷却结束 | 是 |
| `BadRequestTeHeader` | `portal-auth` | 任一路由携带 `Transfer-Encoding`（HTTP 400） | 请求头不合规，连接已关闭 | 无；`Connection: close` 且不消费 PIN | 是 |
| `PinInvalidOrWrong` | `portal-auth` | 非 6 位 ASCII 数字（400）或 PIN 错误（401） | “PIN 不正确，还可以尝试 N 次” | 重新输入 | 是 |
| `PinLocked60s` | `portal-auth` | 连续 5 次错 PIN（423），锁定 60 s 并轮换令牌 | “PIN 连续错误 5 次，已锁定 60 秒并作废当前令牌（HH:MM:SS 解锁）。” | 等待解锁后在桌面端查看新 PIN | 是 |
| `HostOriginForbidden403` | `portal-auth` | 非法或重复 `Host`/`Origin`、`POST` 与 `/ws` 缺 `Origin`、`Sec-Fetch-Site` 不在放行矩阵、缺令牌或无 ACK（403） | “请求来源未通过本地安全校验，已拒绝访问。” | 使用桌面端显示的正确局域网链接 | 是 |
| `BodyTimeout408` | `portal-auth` | 非流式请求体 3 s 内未读完（408） | 请求超时，连接已关闭 | 重试 | 是 |
| `BodyTooLarge413` | `portal-auth` | 非上传请求体超过 1024 B（413） | 请求内容超过大小限制，已拒绝 | 无 | 是 |
| `LengthRequired411` | `portal-auth` | `/upload` 的 `Content-Length` 缺失或越界（411） | “上传请求缺少有效的长度信息，已拒绝。” | 重新选择文件 | 是 |
| `UnsupportedMedia415` | `portal-auth` | `/compat` 非 `application/json`（415） | 请求内容格式不受支持，已拒绝 | 无 | 是 |
| `UploadBusy429` | `portal-auth` | 上传并发槽已满（429） | “当前已有上传进行中，请稍后重试。” | 稍后重试 | 是 |
| `PortalSessionExpired` | `portal-auth` | 会话 15 min 滑动过期、达 12 h 绝对上限或已被吊销（401） | “连接已过期或已被撤销，请重新输入 PIN。” | 重新输入 PIN | 是 |
| `CertificateFingerprintMismatch` | `portal-auth` | 门户页核验输入（抄自桌面端的前 16 + 后 16 hex）与本证书指纹不一致 | “证书指纹与桌面端显示不一致，连接可能被冒充，已停止。” | 立即关闭页面、勿输入 PIN（`WEB-TLS-02`） | 是 |
| `NoReachablePath` | `connectivity` | 授权探测范围内全部路径均未建连（`Tier 4`） | “当前授权探测范围内未观察到可达路径，详情见 R3 诊断卡片。” | 打开 R3 诊断卡片 | 是 |

### 2.3 `error_catalog.ts` 现名到冻结结果的映射

| `error_catalog.ts` 现主码 | 冻结结果 |
| :--- | :--- |
| `BadMagic` | 降为 `BadFrameHeader` 的别名（已无帧魔数） |
| `UnknownFrameKind` | 降为 `InvalidMsgType` 的别名 |
| `FrameTooLarge` | 降为 `PayloadTooLarge` 的别名 |
| `manifest_mismatch` | 规范码 `ManifestMismatch`；别名 `manifest_mismatch`、`SourceChanged`、`same_mtime_content` |
| `corrupted_meta` | 规范码 `CorruptedMeta`；别名 `corrupted_meta` |
| `expired` | 规范码 `ResumeExpired`；别名 `expired` |
| `invalid_prefix` | 规范码 `InvalidPrefix`；别名 `invalid_prefix` |
| `TrustRequired:Untrusted` / `TrustRequired:Pending` / `TrustRequired:Revoked` / `TrustRequired:Unknown` | 规范码 `TrustRequired` + `detail` 字段；带冒号拼写仅为展示限定符，不是 wire 码 |
| `NonLoopbackForbidden` | 移出生产目录，归测试/审计护栏域（§2.5） |
| 其余 39 个主码 | 原名保留为规范码（含 `TrustRequired`、`DigestMismatch`、`DiskFull`、`PermissionDenied`、`PeerDisconnected` 与 9 个门户码） |

- 新增 10 个规范码：`ProtocolViolation`、`UnsafePath`、`SasMismatch`、`PairingCooldownLocked`、`CompatPublishIncomplete`、`OwnedStatePathRejected`、`AnotherInstanceRunning`、`HistoryStoreCorrupt`、`PortalSessionExpired`、`CertificateFingerprintMismatch`（依据 `01` §2/§6、`DEC-019`、`DEC-020` 与 `04`）。

### 2.4 分层定名（`B2-D11` / `B2-D12`，严禁折叠）

| 命名层 | 名称 | 性质 |
| :--- | :--- | :--- |
| 后端授权四态（`ADR-001` §1.2 不变量） | `NotPaired` / `TrustedMatch` / `TrustedMismatch` / `StoreCorruptOrUnreadable` | 状态名，不可改名、不可合并 |
| UI 视觉态 | `Untrusted` / `Pending` / `Trusted` / `Revoked` / `MismatchLocked`（另有存储级致命红横幅） | 仅前端呈现 |
| 错误码（wire / IPC） | `TrustPinsCorrupted` / `TrustRequired` / `TrustMismatch` / `TrustMismatchPersistFailed` / `SasMismatch` / `PairingCooldownLocked` | §2.2 规范码 |

- `StoreCorruptOrUnreadable` 是**状态名**而非错误码：进入该状态的原因码是 `TrustPinsCorrupted` 或 `TrustMismatchPersistFailed`（`TrustMismatchPersistFailed` 本身为规范 wire/IPC 错误码，`M5` 澄清）。
- `MismatchLocked`、`MismatchPersistFailed`、`TrustedMismatch`、`StoreCorruptOrUnreadable` 仅作 UX 别名或状态名，**不得**作为 `error_code` 发送。
- `ChatRelayForbidden` 为 canonical；`ChatRelayDisallowed` 仅为 UX 别名（`B2-D10`）。

### 2.5 测试/审计护栏域（`B2-D14`）

- `NonLoopbackForbidden` **不进生产错误码枚举、不进 wire、不进 IPC**；只允许存在于 `#[cfg(test)]` 或审计专用 feature（`audit-guard`）之后。
- 生产环境对“非回环对端”的正确表达是 Tier 0 放行真实 LAN/IPv6 对端；出口审计以 `nonLoopbackCount` 指标（`tests/e2e-oracle` #7）与 `NoReachablePath` 表达。

## 3. 信任状态机与 SAS 配对

### 3.1 四态与条目态映射

| 后端四态 | `trust_pins.json` 条目态 | UI 视觉态 | 允许操作 | 严禁（fail-closed） |
| :--- | :--- | :--- | :--- | :--- |
| `NotPaired` | 无记录，或 `state = Untrusted` | `Untrusted` | 发起配对、查看/复制完整 64-hex 指纹 | 免确认接收、业务收发、自动续连 |
| `NotPaired` | `state = Pending` | `Pending` | 核对 SAS 或 64-hex 指纹后确认信任、拒绝 | 自动放行、跳过核对 |
| `TrustedMatch` | `state = Trusted` 且 `mismatch_locked = false` | `Trusted` | 文件收发（仍须接收确认）、直连聊天、吊销信任 | 公钥静默变更 |
| `NotPaired` | `state = Revoked`（带吊销记录） | `Revoked` | 查看吊销记录、重新配对 | 自动重连、任何业务传输 |
| `TrustedMismatch` | `mismatch_locked = true`（含落盘失败） | `MismatchLocked` | 双指纹 `[≠]` 对比、保持锁定、带外核验后二次确认转 `Revoked` | **直通 `Trusted`**、忽略风险继续 |
| `StoreCorruptOrUnreadable` | 加载/解析/版本失败（`TrustPinsCorrupted`） | 持久 L3 红横幅 | 只读历史、排查指引、显式备份重建 | 视作空表初始化覆盖、放行传输 |

### 3.2 转移表

| # | 从 | 事件 | 到 | 约束 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | `NotPaired`/`Untrusted` | 发起或收到 `PairReq` | `Pending` | 记录对方公钥，未写信任 |
| 2 | `Pending` | SAS 或 64-hex 比对一致且用户确认 | `TrustedMatch` | 写 `state = Trusted`、`mismatch_locked = false` |
| 3 | `Pending` | 比对不一致或超时 | `NotPaired` | `SasMismatch`：立即断开配对会话与连接 |
| 4 | `TrustedMatch` | 用户显式吊销 | `NotPaired`/`Revoked` | 保留吊销记录，须重新核验才能再次信任 |
| 5 | `TrustedMatch` | 呈交公钥与钉扎不符 | `TrustedMismatch` | 先置内存 `mismatch_locked = true`，再落盘 |
| 6 | `TrustedMismatch` | 落盘失败 | `TrustedMismatch`（内存锁定） | 返回 `TrustMismatchPersistFailed`；此后即使呈交原正确公钥仍返回 `TrustMismatch` |
| 7 | `TrustedMismatch` | 带外核验 + 二次确认 | `Revoked` | **禁止 `TrustedMismatch → TrustedMatch` 直通**；须重新走 `Pending` |
| 8 | `NotPaired`/`Revoked` | 重新发起配对 | `Pending` | 须重新核验完整指纹 |
| 9 | `StoreCorruptOrUnreadable` | 任何业务请求 | `StoreCorruptOrUnreadable` | 阻断全部自动信任与业务传输；仅显式“备份并修复”可退出 |

- **零越权**（`P0-M6` 实测口径）：`Untrusted`/`Pending`/`Revoked`/`MismatchLocked` 四态下 `delivered = 0`、`notifications = 0`、`historyWrites = 0`。
- **常量时间比对**：钉扎公钥与呈交公钥均由 hex 解码为 32 B 原始密钥后，用钉死版本 `ring = "=0.17.14"` 的 `ring::constant_time::verify_slices_are_equal`（底层 BoringSSL `CRYPTO_memcmp`，`DEC-022` 局部豁免 `deprecated`）比对；解码失败按不匹配处理（fail-closed）。

### 3.3 `DEC-019` 6 位 SAS 配对

- **派生**：`exporter = TLS 1.3 Exporter(label = "EXPORTER-GridYard-SAS", context = 空, length = 32)`；`input = exporter ‖ min(pk_local, pk_peer) ‖ max(pk_local, pk_peer)`（两把 32 B Ed25519 公钥按字节字典序排序）；`h = BLAKE3(input)`；`SAS = 十进制 6 位(u64::from_be_bytes(h[0..8]) % 1_000_000)`（64 位取模偏差可忽略）。
- **流程**：双方屏幕各显示 6 位 SAS，由用户带外比对；两端均确认一致后各自回 `PairRsp(accepted = true)` 并写入 `trust_pins.json`。
- **单次失败即断会话**：任一端判定不一致 → `PairRsp(accepted = false, error_code = SasMismatch)`，**立即断开该配对会话与连接**，本机失败计数 +1。
- **连续错 3 次冷却锁定**：计数达 3 → `PairingCooldownLocked`，冷却 `PAIRING_COOLDOWN_MS = 60_000`（单调时钟），期间拒绝一切配对请求；任一成功配对将计数清零。计数域为**本机全局**（跨对端），防更换身份绕过。
- **样例向量**：`exporter = 32×0x11`、`pk_a = 32×0x01`、`pk_b = 32×0x02` → `h = b873acdf8360333559d2585c60d216891d2c38cf5fc87c34ec854a8766405c6f`，`u64` 前缀 `13291157001282270005`，`SAS = 270005`。

### 3.4 完整 64-hex 指纹核验（`R1`）

- 设备详情、配对弹窗、错配对比页与 Web 门户引导页**必须完整显示全部 64 个小写 hex**：`4 行 × 4 组 × 4 字符`，零省略号、零 `overflow: hidden` 裁切。
- `MismatchLocked` 双指纹差异组同时使用危险底色 + 下划线 + `[≠]` 角标（不以颜色为唯一载体）。
- 未手动勾选“我已逐行核对”复选框前，`确认信任` 保持 `disabled`；解除 `MismatchLocked` 的二次确认按钮禁绑默认 `Enter`。

## 4. `DiskPublishUnsupportedFs` fail-closed 契约（`DEC-007` / `B3` / `R2`）

- 当目标文件系统既不支持原生无覆盖原子改名（Linux `renameat2(RENAME_NOREPLACE)` / macOS `renamex_np(RENAME_EXCL)` / Windows `MoveFileExW(src, dst, 0)`），也不支持硬链回退（按平台对齐 `03` §7.1：Linux 仅 `EINVAL`，macOS `EINVAL`/`ENOTSUP`/`EOPNOTSUPP`，Windows 无硬链回退）时，**必须立即 fail-closed 返回 `DiskPublishUnsupportedFs`**。
- **两条绝对禁令**：严禁调用覆写型 `std::fs::rename()` 发布用户文件；严禁退化为进程内协作式应用锁。`replace_owned_state_file()` 是唯一允许“替换”的 API，且只作用于应用自有状态文件（`03` §7）。
- **UI 响应**：删除未发布的 `.part`，原目录哨兵零改动；渲染持久危险卡片，**仅提供** `更换本地接收目录` 与 `取消未完成项`，不出现任何“强行覆盖”“跳过检查”“使用应用锁继续”选项。
- 用户显式开启兼容发布模式后仍 fail-closed 的唯一情形是目标目录不可写或不可创建新文件名（分别映射 `PermissionDenied` / `DiskFull`），不得静默降级为覆盖。

## 5. R3 网络诊断结构化 JSON Schema（事实与未知双分，`B2-D13`）

- 超时**不能**唯一归因于 AP 隔离；可见路由无公网跳**不能**证明物理留域。`claimedRootCause` 恒为 `null`，`guessesAllowed` 恒为 `false`。
- `O1`–`O5` 表述边界：只述“本次发现未收到应答、手动单播建连成功”“本次可见路由未观察到外部公网跳点”“两终端直连超时、双方均可达第三节点”“该校内主机 443 端口双向可达”“当前授权探测范围内未观察到可达路径”；根因一律进入 `unknownItems`。

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "GridYardR3DiagnosticReport",
  "type": "object",
  "additionalProperties": false,
  "required": ["schemaVersion", "sampledAtUtc", "selectedTier", "connectionEstablished", "retentionStatus",
               "claimedRootCause", "guessesAllowed", "redacted", "observedFacts", "unknownItems", "guidance"],
  "properties": {
    "schemaVersion": { "const": 1 },
    "sampledAtUtc": { "type": "string", "format": "date-time" },
    "selectedTier": { "enum": ["Tier0Direct", "Tier1HolePunch", "Tier2PeerRelay", "Tier3ServerRelay", "Tier4Unreachable"] },
    "connectionEstablished": { "type": "boolean" },
    "retentionStatus": { "enum": ["lan", "unknown"] },
    "claimedRootCause": { "type": "null" },
    "guessesAllowed": { "const": false },
    "redacted": { "const": true },
    "rateBudget": {
      "type": "object", "additionalProperties": false, "required": ["maxPktPerSec", "perAttemptTimeoutMs"],
      "properties": { "maxPktPerSec": { "const": 32 }, "perAttemptTimeoutMs": { "type": "integer", "minimum": 0, "maximum": 3000 } }
    },
    "observedFacts": {
      "type": "array",
      "items": {
        "type": "object", "additionalProperties": false,
        "required": ["tier", "target", "protocol", "outcome", "elapsedMs", "detail"],
        "properties": {
          "tier": { "type": "string" }, "target": { "type": "string" }, "protocol": { "type": "string" },
          "outcome": { "type": "string" }, "elapsedMs": { "type": "number", "minimum": 0 }, "detail": { "type": "string" }
        }
      }
    },
    "unknownItems": { "type": "array", "items": { "type": "string" } },
    "guidance": { "type": "array", "items": { "type": "string" } }
  }
}
```

- **脱敏约束**：导出仅含聚合计数、布尔状态、错误码、前缀分类与时间戳；`target` 只允许形如 `peer:<前 8 位 hex>` 的前缀分类；自动剔除私钥、PIN、Session Token 与用户主目录绝对路径。
- `m8` 原型输出的 `unknowns` 键属历史产物，`gridyard-net` R3 导出层必须映射为 `unknownItems`；`retentionStatus` 仅 `lan` / `unknown` 两值，未证实即 `unknown`，不设第三值。

## 6. 共享 JSON 契约夹具

- **目录**：`crates/gridyard-proto/tests/fixtures/`；顶层结构统一为 `{ "schemaVersion": 1, "frozen": "FROZEN (v1.1, 2026-12-20)", ... }`。

| 文件名 | 结构 | 双向校验断言 |
| :--- | :--- | :--- |
| `error_codes.v1.json` | `maxCodeBytes`(64)、`codePattern`、`layers`[6]、`safeActions`[14]、`codes`[53]（每项：`code` `layer` `producer` `wire`(bool) `userVisible` `retryability` `safeAction` `handling` `aliases`[]）、`testOnlyCodes`[1]（`NonLoopbackForbidden`，`domain = test-audit-guard`）、`stateNames`[4]、`uiVisualStates`[5] | (1) Rust `ErrorCode::ALL` 与 `codes[].code` 集合相等；(2) 每个码匹配 `codePattern` 且 `≤ 64 B`；(3) 每个别名恰好解析到一个规范码，且不与任何规范码同名；(4) `error_catalog.ts` 的 51 个现主码按精确划分覆盖：39 规范码 + 7 别名 + 4 `TrustRequired:<detail>` 展示限定符 + 1 测试专用码 `NonLoopbackForbidden`（`M2` 修正）；(5) `Unknown(String)` 不在 `codes` 内；(6) 生产构建中 `NonLoopbackForbidden` 不出现在任何枚举与 wire 载荷 |
| `r3_diagnostic.v1.json` | `valid`[≥1]（完整报告样例）与 `invalid`[≥5]（`unknowns` 键、`claimedRootCause` 非 `null`、`retentionStatus: "campus"`、多余顶层键、`guessesAllowed: true`） | Rust serde 严格模型：`valid` 全部解析成功且再序列化等价；`invalid` 全部被拒 |

- `producer` 取值：`gridyard-proto`（`protocol` 层）、`gridyard-net`（`transport`/`connectivity` 层）、`gridyard-fs-atomic` 与 `gridyard-storage`（`storage-publish` 层）、`gridyard-storage`（信任库）与 `gridyard-core`（SAS 流程）共同产出 `trust-pairing` 层、`gridyard-web-portal`（`portal-auth` 层）。
- 与 `error_catalog.ts` 的对应：`retryability`/`safeAction`/`handling`/`userVisible` 与该目录现有字段同值；目录中全部 `canonicalStatus: "pending-batch2"` 在 WP-08 迁入 `apps/web-ui` 时统一翻转为 `frozen`。

## 7. 阶段归属与解锁条件表

| 事项 | 阶段归属 | 解锁条件 |
| :--- | :--- | :--- |
| `error_catalog.ts` 迁入 `apps/web-ui` 并翻转 `canonicalStatus`、集中式错误码→文案/按钮/ARIA 查表器 | `Phase 1-β`（WP-08） | npm 离线缓存就绪 + `tsc 7.0.2` 与 `zod v4` 兼容性核验 |
| `docs/design/03-screens-and-security-ux-spec.md` 中 UX 别名拼写同步（`ChatRelayDisallowed`、`MismatchLocked`、`MismatchPersistFailed`、`StoreCorruptOrUnreadable`、`manifest_mismatch`、`corrupted_meta`） | 总架构师（只读禁区） | `T-010` 验收时同步 |
| 中继聊天文案中的“按开发期安全策略”措辞 | GA | `DEC-016` 每会话开关落地后随开关更新文案 |
| `PAIRING_COOLDOWN_MS` 默认值校准 | GA | 参数锁定门禁（随 `DEC-017` GA 条目） |
