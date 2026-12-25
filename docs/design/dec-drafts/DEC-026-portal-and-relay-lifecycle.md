# DEC-026（提案）：门户启停、中继宿主授权与离线 QR 合规（批次 C）

## 1. 提案元信息

- **编号**：`DEC-026`（批次 C：门户启停与中继宿主授权）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 代码与规格核实已完成（2026-12-25，细则落定于 §3）`
- **所属波次**：**分波次实施**（对齐 `附录 C.1` 与 `C.2 #4`）
  - **Wave 1（纯前端配套）**：`B10`（离线二维码：MIT 静态单文件 QR 编码器 + `THIRD_PARTY_NOTICES.md` 登记 + 明文 HTTP 禁生码）
  - **Wave 2**：`B7`（手机门户按需启停与偏好落库）、`B9`（临时中继宿主会话级显式授权与整串邀请）
  - **本轮不做**：`B17`（门户「桌面 → 手机」下载，留待独立后续 DEC）
- **覆盖范围**：`B10`（Wave 1）；`B7`、`B9`（Wave 2）；`B17`（本轮明确不做）
- **影响范围**：`apps/web-ui/shared/`（`vendor/qrcodegen.ts` / `qr.ts` / `schemas.ts`）、`THIRD_PARTY_NOTICES.md`（Wave 1）；`crates/gridyard-core`（`dto.rs` / `runtime.rs`）、`crates/gridyard-web-portal`、`crates/gridyard-net/src/relay.rs`、`apps/desktop-tauri/src-tauri/src/main.rs`（Wave 2）；及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 1 §1.1（F3/F6/F7）、模块 3（`B7`/`B9`/`B10`/`B17`）及 **附录 C（`C.1`/`C.2 #4`）**；Wave 1（`B10`）选型与登记项已核实落定；Wave 2（`B7`/`B9`）的 DTO、回执事件、偏好键与默认值、环境变量优先级、中继授权动态切换、整串邀请编码、配额数值、错误码映射与规格修订章节均已对照当前代码与 `docs/specs/` 核实落定（见 §3 ①②、§4 与 §5）。

> **拟登记至 `DECISION-REGISTER.md` 摘要行（供批准后复制；复制到 `docs/decisions/DECISION-REGISTER.md` 时将权威细则文档路径补为 `../design/dec-drafts/DEC-026-portal-and-relay-lifecycle.md`）**
>
> | 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
> | :--- | :--- | :--- | :--- | :--- |
> | **DEC-026** | **门户按需启停、中继宿主会话级授权、MIT 静态 QR 与 B17 界限（批次 C）** | **Wave 1（纯前端配套）**：**B10** 静态 vendor **Project Nayuki `QR-Code-generator` `v1.8.0` `qrcodegen.ts`（`MIT`）** 至 `apps/web-ui/shared/vendor/qrcodegen.ts`，薄封装 `shared/qr.ts`（零运行时外链、零 npm 运行时依赖、登记 `THIRD_PARTY_NOTICES.md`、**明文 HTTP 兼容档严禁生成二维码**、零新错误码）。**Wave 2**：**B7** `WebPortalAction` 增 `start`/`stop` 落地 `web_portal_enabled=false` 默认关闭并持久化启停/端口（`stop` `≤ 500 ms` 清理 `.part`，HTTP 兼容档不落库且 `10 min` 自动关）；**B9** 临时中继宿主改为「设置 → 高级 → 临时中继」会话级显式授权（默认关、不跨重启恢复）并接入整串邀请/加入（`DEC-016` 禁聊不变）。**本轮不做**：**B17** 门户“桌面→手机”下载留待独立后续 DEC | 消除手写 RS 风险并合规化扫码（F7），收口 Wave 2 常驻暴露面（F6）与必败按钮（F3），锁定 B17 边界 | [DEC-026-portal-and-relay-lifecycle.md](DEC-026-portal-and-relay-lifecycle.md) |

---

## 2. 决策背景与用户痛点

依据 `GRIDYARD_NEXT_REFORM_DECISION.md` 模块 1 §1.1 静态读码发现：

1. **手机门户默认常开且设置失忆（F6）**：`apps/desktop-tauri/src-tauri/src/main.rs:365-376, 401-408` 除 `GY_DISABLE_PORTAL=1` 外总是启动门户，端口仅取环境变量（默认 `8443`），完全忽略 `app_preferences.web_portal_enabled` / `web_portal_port`（`crates/gridyard-storage/src/prefs.rs:24-27`），且 `WebPortalAction`（`dto.rs:57`）缺少 `start` / `stop` 动作，导致与规格默认关闭口径冲突、端口修改重启失效。
2. **AP 隔离临时中继按钮必败（F3）**：`main.rs:397` 硬编码 `relay_host_enabled: false`，`crates/gridyard-net/src/relay.rs:72-75` 在该值为假时恒返 `PermissionDenied(relay_host_not_authorized)`；UI 却无条件展示“开启宿主”且未接入 `issue_relay_invites`，`join_relay` 仍停留在字段级表单。
3. **手机扫码缺失与下载范围混淆（F7）**：桌面端缺少离线二维码，手机每次须手输 `https://<ip>:<port>`；同时需求中关于“桌面→手机”下载的预期与现有门户仅上传路由（`crates/gridyard-web-portal/src/routes.rs:68-80`）存在口径差，需明确切分避免本轮越界扩面。

---

## 3. 明确决策内容

### ① B7（Wave 2）：手机门户按需启停与偏好落库

- **DTO 增量（已核实）**：
  - `WebPortalAction` 位于 `crates/gridyard-core/src/dto.rs:91-118`（背景节 `dto.rs:57` 为旧行号引用，现行为 `dto.rs:94`），外层 `#[serde(rename_all = "snake_case")]`、无 `deny_unknown_fields`（`dto.rs:92-93`）。既有 **6 个变体完整清单**（线格式见冻结夹具 `crates/gridyard-core/tests/fixtures/core_dtos.v1.json:273-321`）：
    1. `RevokeSessions` → `"revoke_sessions"`（`dto.rs:96`）
    2. `RotatePin` → `"rotate_pin"`（`dto.rs:98`）
    3. `ChangePort { port: u16 }` → `{"change_port":{"port":…}}`，端口校验 `1024..=65535`（`dto.rs:100-103`、`944-955`）
    4. `EnableCompatHttp { confirmation: String }` → `{"enable_compat_http":{"confirmation":…}}`（`dto.rs:105-108`；确认串精确匹配由门户裁决，`dto.rs:964`）
    5. `DisableCompatHttp` → `"disable_compat_http"`（`dto.rs:110`）
    6. `RefreshCertificate { lan_addrs: Vec<String>, host_local_name: Option<String> }` → `{"refresh_certificate":{"lan_addrs":[…],"host_local_name":…}}`（`dto.rs:112-117`）
  - **增量变体精确契约**（沿用同一 snake_case 外部标签编码，与 `ChangePort` 一致不加内部 `deny_unknown_fields`，前端 Zod 做严格校验）：
    - `Start { #[serde(default, skip_serializing_if = "Option::is_none")] port: Option<u16> }` → JSON `{"type":"web_portal","action":{"start":{}}}`（`port` 省略时为 `None`；`Some(8443)` 序列化为 `{"start":{"port":8443}}`）。`None` 取持久化 `web_portal_port`（默认 `8443`）；`Some(p)` 要求 `1024 <= p <= 65535` 并作为本次启动端口覆盖写回偏好。
    - `Stop` → 单元串 `"stop"`，完整命令 JSON `{"type":"web_portal","action":"stop"}`。
    - `validate_portal_action`（`dto.rs:944-969`）同步扩展：`Start { port: Some(p) }` 越出 `1024..=65535` 返回 `ErrorCode::ProtocolViolation`（detail `"web portal port"`，同 `ChangePort`）；`Start { port: None }` 与 `Stop` 返回 `Ok(())`。
  - **状态回执事件（精确契约与断点修复）**：
    - `start`（及 `ChangePort`）成功：沿用既有 `CoreEvent::WebPortalStarted`（`type: "web_portal_started"`），字段 `{ urls: Vec<String>, fingerprint_hex: String (64 位小写 hex), port: u16 }`（`dto.rs:623-631`；`PortalEvent::Started | ControlApplied` 映射见 `runtime.rs:589-596`；`CoreEvent` 外层 `#[serde(tag = "type", rename_all = "snake_case")]`，`dto.rs:375-376`）。
    - `stop` 成功：**增量新增** `CoreEvent::WebPortalStopped`（`type: "web_portal_stopped"`，无字段变体，序列化为 `{"type":"web_portal_stopped"}`）并加入 `CoreEvent::TAGS`（`dto.rs:762` 附近）。断点依据：门户停机虽发 `PortalEvent::Stopped`（`crates/gridyard-web-portal/src/node.rs:1716`），组合根当前映射为 `Ok(())` 直接丢弃（`runtime.rs:673`），前端拿不到停机回执。
- **默认关闭与偏好持久化（已核实）**：
  - **规格依据**：`docs/specs/03-storage-sqlite-and-backup.md` §3.4（`132-150` 行）：`web_portal_enabled` 为 boolean、默认 **`false`**、备份不导出（`146` 行）；`web_portal_port` 为整数 **`1024..=65535`**、默认 **`8443`**、备份不导出（`147` 行）。代码依据：`crates/gridyard-storage/src/prefs.rs:25-27`（`DEFAULT_WEB_PORTAL_PORT = 8443`、`MIN_WEB_PORTAL_PORT = 1024`）、`116-118`、`203-204`（`default_value()` 即 `false` 与 `8443`）、`316-318`（`u16` 反序列化，>65535 拒收）、`356-358`（`< 1024` 拒收）、`534-542`（1023/65536/字符串负向测试）。
  - 现状断点：`CoreRuntime.portal` 为 `Option<Portal>`（`runtime.rs:154`），只在 `start_inner` 按 `config.web_portal: Option<WebPortalSettings>` 一次性 `start_portal` 构建（`runtime.rs:275-307`）；`handle_portal_command(&self)`（`runtime.rs:461`，分派于 `dispatch.rs:215`）在门户为 `None` 时一律报 `ProtocolViolation("web portal is disabled")`（`runtime.rs:469-471`）。
  - 落地方案：`handle_portal_command` 改为 `&mut self`（调用点 `dispatch.rs:215` 持有 `&mut self`）。`Start`：若 `receive_dir` 未配置 → `ProtocolViolation`（对齐 `runtime.rs:181-185`）；若已在运行且端口相同 → 幂等返回当前 `WebPortalStarted`（不重复拉起），端口不同则委托 `change_port(port)`；若未运行则按 `runtime.rs:285-294` 同款 `PortalConfig`（`compat_listen_port` 规则 `port == 8080 ? 0 : 8080`）调 `gridyard_web_portal::start_portal`（导出见 `lib.rs:100`），挂入 `self.portal` 并接入 `run` 循环的 `Portal` 事件流（启动已广播首条 `PortalEvent::Started`，`node.rs:899`），成功后写回 `PreferenceValue::WebPortalEnabled(true)`（且当端口由用户显式 `Start { port: Some(port) }` 指定时同时写回 `WebPortalPort(port)`；若端口仅来自 `GY_PORTAL_PORT` 开发覆盖则不写回 `WebPortalPort`，见下环境变量规则）并发布 `WebPortalStarted`；`ChangePort { port }` 运行态换绑成功（`portal.change_port` 返回 `Ok(PortalInfo)`）后写回 `WebPortalPort(port)`，停止态收到 `ChangePort` 仅写回持久化 `WebPortalPort(port)`（不隐式拉起监听，下次 `Start` 生效）。`Stop`：若 `self.portal.take()` 有实例则调用 `portal.shutdown().await`（底层 `PortalHandle::shutdown` → `PortalCommand::Shutdown`，`crates/gridyard-web-portal/src/handle.rs:179-182,323-324`；`Portal` 自有 `shutdown` 见 `node.rs:773-775`），成功或本就未运行（幂等）均写回 `WebPortalEnabled(false)`（保留 `web_portal_port` 值）并发布 `WebPortalStopped`。
  - **桌面壳句柄槽同步（必须配套修复）**：`AppState.portal` 当前是启动时固定的 `Option<PortalHandle>`（`main.rs:444,462`；`apps/desktop-tauri/src-tauri/src/ipc.rs:46`），`portal_snapshot` 在 `None` 时直接回 `running: false`（`ipc.rs:163-177`），旧句柄在门户重启后也会 `stopped`（`ipc.rs:178` 直接报错）。须将门户句柄槽改为可更新（如 `Arc<tokio::sync::RwLock<Option<PortalHandle>>>`），由 `core-event` 转发任务（`main.rs:531-547`）在收到 `web_portal_started` / `web_portal_stopped` 时同步更新（或由组合根/句柄提供者实时查询），确保动态启停后 `portal_snapshot` 准确。
  - **桌面启动读取偏好**：启动打开 `Storage` 后按 `saved_listen_port` 同款容错模式（参照 `runtime.rs:199-213`：历史库可用且非只读时 `get_preference`，失败/缺失回退默认）读取 `WebPortalEnabled`（缺省 `false`）与 `WebPortalPort`（缺省 `8443`）；仅当 `web_portal_enabled == true` 且 `receive_dir.is_some()` 时以持久化端口构造初始门户（或首帧前自启），否则 `web_portal` 初始为 `None` 不监听。`main.rs:396-420` 移除“非 `disable_portal` 即恒给 `Some(WebPortalSettings)`”的逻辑，持久化读取在 `CoreRuntime` 内完成（新增专用启动方法如 `start_with_persisted_preferences`，不改动 `CoreConfig` 既有字段以免破坏测试结构体字面量，`runtime.rs:1404`）。
  - **环境变量精确口径**（代码现状：`main.rs:366-370` `GY_PORTAL_PORT` 过滤 `>=1024` 后非法/越界静默回退 `8443`；`main.rs:381-383` `GY_DISABLE_PORTAL` 在 `"1"` 或忽略大小写 `"true"` 时为真）：
    - `GY_PORTAL_PORT`：降级为**开发调试端口覆盖**——显式设置且能解析为 `u16` 且位于 `1024..=65535` 时，作为本次会话有效目标端口（初始启动读取端口与手动 `start` 未携带 `port` 参数时，均优先于持久化 `web_portal_port` 取该值；`start` 显式携带 `Some(port)` 时显式参数优先）；它**不隐式开启门户**（`web_portal_enabled=false` 时仍不监听），也**不自动改写持久化 `web_portal_port`**（仅用户显式 `ChangePort` 或 `Start { port: Some }` 才写回端口偏好；启动成功写回 `web_portal_enabled=true` 时若端口来自 `GY_PORTAL_PORT` 覆盖而非用户指定，持久化 `web_portal_port` 仍保留原值）。非法或 `<1024` 的 `GY_PORTAL_PORT` 忽略并回落持久化端口（缺省 `8443`）；UI 在开发覆盖生效时明示「开发环境变量覆盖」。
    - `GY_DISABLE_PORTAL`：**保留为进程级强制禁用开关**（`"1"` / `"true"`，忽略大小写）：优先级**高于** `web_portal_enabled` 持久化值与 `GY_PORTAL_PORT`，为真时强制不拉起初始监听且拒绝后续 `Start`（返回既有 `ErrorCode::PermissionDenied`，detail `"web_portal_disabled_by_env"`，见 §4 第 2 条错误码表）；不写回 `web_portal_enabled=false`（环境解除后尊重原持久化值）。同步修订 `docs/guides/dev-setup.md:172-174`（当前仍写默认启用门户，与规格 `03` §3.4 冲突）。
- **停止与安全收敛**：执行 `stop` 时立即撤销全部活跃会话、中止进行中 `/upload` 并在 **`≤ 500 ms` 清理 `.part`**（对齐 `DEC-022` F2），同时释放监听端口；不放松 `Host`/`Origin`/分级 `Sec-Fetch-Site`、6 位 PIN（错 5 次锁 `60 s`）、`256-bit` Token、15 min 滑动 / 12 h 绝对会话上限（`DEC-006`/`DEC-019`）。已核实的现有底座与须补齐点：
  - `Actor::shutdown`（`crates/gridyard-web-portal/src/node.rs:1665-1717`）已执行 `services.shutdown.cancel()` → 停 `compat`/`https` 监听释放端口 → `ws_sessions.wait_idle(None, WS_CLOSE_GRACE_MS)`（`WS_CLOSE_GRACE_MS = 100 ms`，`config.rs:23`）→ `services.uploads.wait_idle(PART_CLEANUP_MS)`（`PART_CLEANUP_MS = 500 ms`，`config.rs:47`，调用点 `node.rs:1691`）；`.part` 清理由 `upload.rs:101` `impl Drop for Part` 同步关闭句柄并 `remove_file` unlink 保证（`upload.rs:15-16,72-84`）。
  - **两处必须补齐**：① `Actor::shutdown` 当前未先调用 `self.auth.revoke_all()`（手动吊销路径见 `node.rs:1330`），施工须在 `services.shutdown.cancel()` 后立即执行 `self.auth.revoke_all()` 使令牌与 `generation` 立即失效、触发在途上传逐块复核中止；② `Actor::shutdown` 尾部 `drain_tasks` 预算为 `HTTPS_STOP_BUDGET_MS = 2000 ms`（`config.rs:31`、`node.rs:1695`），总停机可超 `500 ms`——组合根 `Stop` 必须用 `tokio::time::timeout(Duration::from_millis(500), portal.shutdown())` 限定 `.part` 清理与停机收敛预算，并在测试中分别断言 `.part` 文件 `≤ 500 ms` 消失与 HTTPS 端口释放；超时须如实返回错误/告警，严禁假报已停止。
- **明文 HTTP 兼容档红线**：继续严格禁止落库（`prefs.rs:6`），保持单次 `10 min` 自动关闭、双端红字确认且禁沿用 PIN。

### ② B9（Wave 2）：临时中继宿主会话级显式授权与整串邀请

- **显式授权语义**：用户在「设置 → 高级 → 临时中继」显式开启宿主时，桌面端以 `relay_host_enabled=true` 授权启动临时中继宿主；**默认关闭，且为会话级授权——每次应用重启不自动恢复开启**（不写 `app_preferences` 任何键，启动配置 `main.rs:407` `relay_host_enabled: false` 恒保持 `false`），绝不静默常驻暴露。
- **入口命令 / 事件与动态切换机制（已核实代码断点 + 精确落地方案）**：
  - **既有入口命令与 DTO**（`dto.rs:204-207`，`CoreCommand` 外层 `#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields")]`，`dto.rs:121-123`；标签见 `TAGS` `dto.rs:324-325` 及夹具 `core_dtos.v1.json:223-228`）：
    - `CoreCommand::StartRelayHost` → `{"type":"start_relay_host"}`（无参数单元变体，`validate()` 直接 `Ok(())`，`dto.rs:864-865`）。组合根分派于 `dispatch.rs:296-305`：向 `NetCommand::StartRelayHost { reply }` 转发并 `await_net_reply`（`dispatch.rs:660-667`，错误经 `net_error` 原样保留 `ErrorCode`）。
    - `CoreCommand::StopRelayHost` → `{"type":"stop_relay_host"}`（无参数，`dispatch.rs:306-311` 向 `NetCommand::StopRelayHost` 发送即返回，**无 oneshot 回执等待**）。
  - **既有回执/状态事件**：`CoreEvent::RelayHostChanged { listening: bool, address: Option<String>, expires_at_ms: Option<u64> (u64 十进制字符串, 可省略) }`（`type: "relay_host_changed"`，`dto.rs:600-612`；`TAGS` `dto.rs:761`；序列化夹具样例见 `core_dtos.v1.json:578-593`，`listening:false` 时 JSON 为 `{"type":"relay_host_changed","listening":false,"address":null}`，`expires_at_ms` 因 `skip_serializing_if = "Option::is_none"` 省略）。映射代码在 `dispatch.rs:876-883`（`NetEvent::RelayHostChanged { info }` → `listening = info.is_some()`、`address = info.addr.to_string()`、`expires_at_ms = info.expires_at_ms`）。
  - **查码发现的三个既有断点（B9 施工必须一并闭环，不得靠 UI 假状态掩盖）**：
    1. `NetEvent::RelayHostChanged` 在 `gridyard-net` 内**从未被发射**（`api.rs:530` 仅定义；全仓 `emit(NetEvent` 检索见 `node.rs:742,785,1656` 等，无 `RelayHostChanged`）；且 `dispatch.rs:876` 的转换代码仅在收到该 `NetEvent` 时才触发。因此 `StartRelayHost` 成功后前端默认收不到 `relay_host_changed`。
    2. `relay_host_enabled` 在 `NetConfig` 为不可变字段（`config.rs:124`），启动时由 `CoreConfig.relay_host_enabled` 拷入 `Arc<NodeCtx>.config`（`runtime.rs:226`、`node.rs:126-127`）；`NodeCtx` 目前仅把 `compat_publish_mode` 做成 `Arc<AtomicBool>` 运行时开关（`node.rs:144`），`relay_host_enabled` **没有**运行时动态开关——若只复用启动期 `false`，即便 UI 调 `start_relay_host`，`RelayHost::start` 仍在 `relay.rs:72-77` 因 `!ctx.config.relay_host_enabled` 返回 `PermissionDenied(relay_host_not_authorized)`，F3 必败依旧。
    3. `StartRelayHost` 监听地址：宿主监听复用 `crate::node::bind_listener(&ctx.config)`（`relay.rs:78` → `node.rs:489-522`），按 `config.listen.candidate_ports()`（`preferred_port..=preferred_port+8`，`config.rs:102-107`）绑定；若主 TCP 监听已占用 `preferred_port` 则顺延 `+1`（实际绑定端口以回执 `info.addr.port()` 为准，不保证等于 `tcp_port`）。且 `preferred_port` 来自 `GY_LISTEN_PORT`/`listen_port` 偏好，非专用中继端口配置。
  - **精确落地契约（最小增量、不改既有命令线格式）**：
    - **运行期授权开关**：在 `NodeCtx`（`node.rs:126-145`）仿照 `compat_publish_mode: Arc<AtomicBool>`（`node.rs:144`）新增字段 `pub(crate) relay_host_authorized: Arc<AtomicBool>`，在 `NetNode::start` 构建 `NodeCtx` 处初始化为 `Arc::new(AtomicBool::new(config.relay_host_enabled))`（生产桌面 `CoreConfig.relay_host_enabled = false` 故初值为 `false`；既有注入 `true` 的测试 `runtime.rs:2433` 兼容保留）。`RelayHost::start`（`relay.rs:71-77`）守卫改为检查 `!ctx.relay_host_authorized.load(Ordering::SeqCst)` 时返回既有 `ErrorCode::PermissionDenied`（detail `"relay_host_not_authorized"`）。内部直接调用 `RelayHost::start` 且未置授权位的路径仍 fail-closed 拒绝；只有显式命令分支有权置位。
    - **授权与拉起原子语义**：`NetCommand::StartRelayHost` 处理分支（`node.rs:1433-1452`）在确认当前无存活宿主后（已有存活宿主则幂等返回现有 `info`，不改授权位），先记录 `prev = relay_host_authorized.swap(true, Ordering::SeqCst)`，再同步调用 `RelayHost::start`；若 `start` 返回 `Err` 则 `store(prev)` 回滚授权位（fail-closed，不留无监听空授权）并返回原错误。`StopRelayHost` 处理分支（`node.rs:1482-1486`）在 `self.relay_host.take()` 后执行 `host.stop().await`（`relay.rs:165-170` 内部 `cancel.cancel()` + `task.await` 显式汇合），随后 `relay_host_authorized.store(false, Ordering::SeqCst)`，使下次开启必须重新走 `start_relay_host` 显式授权。`NetCommand::StopRelayHost`（`api.rs:340`）增量携带 `reply: oneshot::Sender<Result<(), NetError>>` 回执（内部协议枚举非 JSON 线协议，无兼容负担），`dispatch.rs:306-311` 改为发送并 `await_net_reply` 等待停机完成再回命令成功，避免「命令已回、端口仍占」竞态。**重启恢复**：进程重启 `Arc<AtomicBool>` 重新按 `CoreConfig.relay_host_enabled`（生产 `false`）初始化，天然不跨重启恢复。
    - **回执事件保证（单一发射点、复用既有映射）**：在 `NodeActor` 完成 `StartRelayHost`（拿到 `RelayHostInfo` 或幂等命中现有宿主）并向调用方 `reply.send(Ok(info.clone()))` 之后，调用 `ctx.emit(NetEvent::RelayHostChanged { info: Some(info) }).await`（`node.rs:193`）；在 `StopRelayHost` 完成 `host.stop().await` 且 `reply.send(...)` 之后，调用 `ctx.emit(NetEvent::RelayHostChanged { info: None }).await`（`api.rs:530-532`）。组合根 `dispatch.rs:876-883` 既有 `NetEvent::RelayHostChanged` → `CoreEvent::RelayHostChanged` 映射无需改动即产出正确事件（`await_net_reply` 的 `select!` 在等 reply 时亦持续排空 `net_events`，`dispatch.rs:660-671`，无通道死锁）。`CoreEvent` 回执形态：开启/幂等开启为 `{"type":"relay_host_changed","listening":true,"address":"<IP:port>","expires_at_ms":"<建站参考毫秒>"}`，停止为 `{"type":"relay_host_changed","listening":false,"address":null}`。注意 `RelayHostInfo.expires_at_ms` 仅是建站参考时刻，宿主本身持续运行至 `StopRelayHost`/停机（`api.rs:189-192`、`relay.rs:93-94`），UI 不得把 `expires_at_ms` 展示成宿主寿命倒计时。
- **整串邀请交互与完整 DTO（已核实）**：
  - **命令 DTO（既存不变，夹具 `core_dtos.v1.json:234-268`）**：
    - `issue_relay_invites`：`CoreCommand::IssueRelayInvites { sender: DtoTarget, receiver: DtoTarget }`（`dto.rs:208-214`）。`DtoTarget`（`dto.rs:64-74`）字段为 `{ peer_id: String /* 64 hex */, addresses: Vec<String> /* IP 字面量 */, tcp_port: u16 }`。`validate`（`dto.rs:904-907`、`999-1013`）校验 `peer_id` hex64、`tcp_port != 0`、`addresses` 均为 IP 字面量。组合根生成随机 16 B `pairing_id`（`dispatch.rs:313-321`）发 `NetCommand::IssueRelayInvites`（`api.rs:343-351`），`await_net_reply` 回执 `(RelayInvite, RelayInvite)`（**当前结果被丢弃，不直接发给命令调用方**，`dispatch.rs:328`）；两邀请实际由宿主经既有直连控制流 `SendRelayInvite` 分别投递给 `sender`/`receiver`（`node.rs:1703-1713`），前提是宿主对两端均为 `Tier0Direct` 直连且 `trust == TrustedMatch`（`node.rs:1683-1695`），投递整体超时 `3 s`（`node.rs:1718`）。
    - `relay_invited`：**既有事件** `CoreEvent::RelayInvited { from: String, relay_addr: String, expires_at_ms: u64 /* 十进制字符串 */ }`（`type: "relay_invited"`，`dto.rs:614-622`；`TAGS` `dto.rs:762`；映射自 `NetEvent::RelayInvited { from, invite }`，`dispatch.rs:885-892`；网络触发点 `session.rs:1517-1518`，仅在连接 `trusted()` 时投递）。夹具样例（`core_dtos.v1.json:595-602`）：`{"type":"relay_invited","from":"<64hex>","relay_addr":"192.168.1.10:35200","expires_at_ms":"1766200060000"}`。**关键事实**：既有 `relay_invited` **不含** `pairing_id`、`ticket_id`、`role`、`mac_hex`——受邀端点侧只收到脱敏摘要，真正的完整票据只存在于对端 `session.rs` 收到的线协议 `RelayInvite` 内。因此若用户要「复制/粘贴整串邀请码」，完整邀请码必须由**宿主签发侧**产出（宿主能拿到完整 `RelayInvite`），或由受邀端在收到 `relay_invited` 时后端代为导出；本轮按用户「在加入端整串粘贴」漏斗，锁定**由宿主签发侧生成两张角色邀请码**。
    - `join_relay`：`CoreCommand::JoinRelay { relay_addr: String, pairing_id: String, ticket_id: String, role: String, expires_at_ms: u64 /* 十进制字符串 */, mac_hex: String }`（`dto.rs:215-230`）。校验与回执：`validate`（`dto.rs:908-931`）要求 `relay_addr` 可解析为 `SocketAddr`（`ProtocolViolation`）、`pairing_id` 为合法 32-hex `SessionId`（`ProtocolViolation`，`1023-1029`）、`ticket_id` 非空且 `≤ 128 B`（`TicketMalformed`）、`role ∈ {"sender","receiver"}`（`TicketRoleMismatch`）、`mac_hex` 为 hex64（`TicketMalformed`）。`dispatch.rs:331-367` 重组为线协议 `RelayInvite { relay_addr, ticket: RelayTicket { session_id: SessionId, ticket_id, role: RelayRole, expires_at_ms, mac_hex: Hex64 } }`（`crates/gridyard-proto/src/control/relay.rs:29-51`）发 `NetCommand::JoinViaRelay`（`api.rs:355-357`），成功后 `pairing.record_connection(info)`。底层 `relay::join`（`relay.rs:630-646`）还会复核 `expires_at_ms > now`（否则 `TicketExpired`）、`relay_addr` 为 LAN/回环 IP 字面量且端口非 0（否则 `TicketMalformed("relay_address_not_ip_literal")` 或 `NoReachablePath("relay_address_out_of_scope")`），建链总预算 `min(t2_setup_budget, 10 s)` 超时回 `NoReachablePath("relay_join_timeout")`（`relay.rs:693`）。线协议字段契约见 `docs/specs/01-proto-v2-wire-and-ack.md` §6（`141` 行）：`RelayTicket { session_id(hex32) ticket_id(string) role expires_at_ms(u64s) mac_hex(hex64) }`。
  - **增量整串邀请 DTO（闭合「宿主拿到完整票据 → 前端可复制/生码 → 加入端整串粘贴」链路，零既有字段改动）**：
    - 线协议 `RelayInvite` 本身 `{ relay_addr, ticket: { session_id, ticket_id, role, expires_at_ms(u64s), mac_hex } }` 已是完整凭据；为不改动已冻结 `join_relay` 字段（保留 `core_dtos.v1.json` 及旧解析器兼容），**整串文本格式**定为规范 JSON 紧凑编码 + 前缀（纯 ASCII，供二维码与剪贴板）：
      `GYR1-` + `base64url_nopad( UTF8( serde_json(RelayInviteWire) ) )`（base64url 字符集 `A-Za-z0-9-_`、**无填充 `=`**，解码后 JSON 使用固定键序紧凑序列化、无空白）。`RelayInviteWire` 为扁平结构 `#[serde(deny_unknown_fields)]`：
      `{"relay_addr":"IP:port","session_id":"<32hex>","ticket_id":"<ticket_id>","role":"sender","expires_at_ms":"<u64 十进制字符串>","mac_hex":"<64hex>"}`（示例 `role` 可为 `"sender"` 或 `"receiver"`；用扁平 `session_id` 而非嵌套 `ticket.session_id` 是为了使六字段与 `join_relay` 除 `pairing_id↔session_id` 外逐一同名直映射）。字段约束：`relay_addr` `≤ 64 B` 且 `parse::<SocketAddr>()` 成功、IP 为 LAN/回环（对齐 `relay.rs:639-646` 与 `dto.rs` 的 `is_lan_or_loopback` 口径）且端口非 `0`；`session_id` 恰 `32` 位小写 hex 且非全零（`SessionId::from_hex` + `!is_zero`）；`ticket_id` 恰为 `32` 位小写 hex（宿主 `random_hex32()` 签发，且 `mac_input` 在 `relay.rs:226-227` 以 `SessionId::from_hex(&ticket.ticket_id)` 强校验 16 字节 hex，非 32-hex 必在 `join` 前报 `TicketMalformed("relay_ticket_id_format")`）；`role` 封闭 `"sender" | "receiver"`；`expires_at_ms` 为纯十进制字符串解析 `u64`（不带引号数字在 `validate` 边界拒收，保持 `DEC-021` `u64` 十进制字符串规则）；`mac_hex` 恰 `64` 位小写 hex。选型理由：`01` 附录 A `GY1-` 名片用 Crockford Base32（`01` §A.1），为与名片前缀明确区分采用 `GYR1-`（Relay 1）；实测长度估算：紧凑 JSON 约 `195..=235 B` → Base64url 约 `260..=314` 字符 + `5` 前缀 ≈ **`265..=319` 字符**（QR Version 14-M Byte 模式容量 `362 B`、Version 15-M 为 `412 B`，319 字符 ASCII 样例可被 Version 14/15-M 直接容纳；`encodeQrSvg` 默认 `ecc="M"`；合入时以金样本单测断言最大样例可编码，不降低纠错等级）。
    - **前端编解码助手（纯 TS，零新依赖）**：放 `apps/web-ui/shared/relay_invite.ts`，用标准 `TextEncoder`/`TextDecoder` 与有界纯函数 base64url 编解码（禁 `atob` 直接处理 Unicode 而不走 UTF-8 字节，零新 npm 依赖），导出 `encodeRelayInvite(input: RelayInvitePayload): string`（先过 Zod schema 校验再编码）与 `decodeRelayInvite(text: string): RelayInvitePayload`（先 `trim()` 外层空白后严检前缀 `GYR1-`、无填充 base64url 正则、解码字节长度上限 `1024 B`、JSON 解析、未知字段拒绝、字段约束与 `is_lan_or_loopback` 检查；失败统一抛不带原始串的固定 `RelayInviteFormatError`）。解码后**直接映射为既有 `join_relay` 命令字段**（`relay_addr`、`pairing_id = session_id`、`ticket_id`、`role`、`expires_at_ms`、`mac_hex`）——因此 `CoreCommand::JoinRelay` **零新增变体、零字段变更**。
    - **补齐宿主侧「拿到完整邀请」的增量事件**：`issue_relay_invites` 的 `(RelayInvite, RelayInvite)` 回执当前在 `dispatch.rs:328` 被丢弃、`relay_invited` 又缺票据字段，故新增本机桌面窗口私有增量事件（`core-event` 仅经 `app.emit("core-event", &event)` 发往本机 Tauri Webview，见 `main.rs:547`，不上网络）：
      **`CoreEvent::RelayInviteIssued { role: String /* "sender" | "receiver" */, invite_code: String /* GYR1-… 完整整串 */ }`**，`type` 标签 **`"relay_invite_issued"`**，登记入 `CoreEvent::TAGS`。组合根在 `IssueRelayInvites` 的 `await_net_reply` 拿到 `Ok((sender_inv, receiver_inv))` 后，用同一规则 Rust 辅助函数把 `RelayInvite { relay_addr, ticket }` 映射为扁平 `session_id` 等六字段编码成两条 `GYR1-` 串，分别 `publish_event` 两条 `relay_invite_issued`（`role` 各为 `"sender"`、`"receiver"`）。前端「临时中继」面板把两条分别标注「发送端邀请」与「接收端邀请」，供对应设备复制或 `encodeQrSvg` 生码；**严禁把 `invite_code` 原文写进 `console`、日志或错误 Toast**。受邀端若收到 `relay_invited`，UI 仅提示「已收到中继邀请通知（请向中继宿主获取整串邀请码粘贴加入）」，不伪造假票据。
    - **UI 表单收敛**：保留「粘贴整串邀请码」单一文本域 + 前端 `decodeRelayInvite` 本地解析，解析通过后调用既有 `core_command` 提交 `{"type":"join_relay", ...}`（提交前再次经后端 `CoreCommand::validate()` 兜底）；从界面移除面向用户的 `pairing_id` / `expires_at_ms` / `mac_hex` 字段级输入。
- **不变量保持与配额具体数值（已核实）**：
  - 宿主运行寿命：**票据 `ttl` 不等于宿主寿命**。`relay.rs:93-95` 注释及代码明确：票据有效期自**每次签发起**按 `now + ttl` 各自计算（`relay.rs:339-342`）；宿主显式授权开启后持续运行至 `StopRelayHost` 或节点停机（停机时 `cancel.cancel()` → `drop(self.listener)` → 清理 `pending` → `token.cancel()` 取消全部活跃连接，随后 `RelayHost::stop` 显式 `task.await` join，`relay.rs:165-170,302-312`）。`StopRelayHost` 只移除 `NodeActor.relay_host`（`node.rs:1482-1486`），`IssueRelayInvites` 未运行时报 `NoReachablePath("relay_host_not_running")`（`node.rs:1698-1701`）。
  - **配额 / TTL / 容量精确数值表**（常量定义 `crates/gridyard-net/src/config.rs:19-35`，生产默认值 `EngineParams::default` `config.rs:66-80`，运行时封顶与强制点 `crates/gridyard-net/src/relay.rs`）：

    | 参数 | 常量 / 字段 | 精确数值与运行时封顶 | 代码依据 |
    | :--- | :--- | :--- | :--- |
    | 票据有效期 TTL | `RELAY_TICKET_TTL` / `params.relay_ticket_ttl` | **`60 s`**；取 `min(relay_ticket_ttl, 60 s)`；`0` 视为非法配置启动拒绝 | `config.rs:31,61,78`；`relay.rs:95-96,341-342` |
    | 同时转发连接对上限 | `RELAY_MAX_PAIRS` / `params.relay_max_pairs` | **`8` 对**；取 `min(relay_max_pairs, 8)`；`0` 拒绝；`Semaphore` 令牌数 `max_pairs * 2`（即最多 **`16` 条腿/连接**），槽位 `pending.len() + active.len() >= max_pairs` 或 `slots.len() >= max_pairs` 满时拒新 | `config.rs:33,63,79`；`relay.rs:97,120,128,329,498-512` |
    | 累计已签发未过期票据记录上限 | `MAX_ISSUED_TICKETS` | **`8192` 条**（`issued.len() + 2 > 8192` 即拒签发新的一对） | `relay.rs:47,329` |
    | 待配对空闲超时 | `RELAY_PENDING_IDLE` / `params.relay_pending_idle` | **`30 s`**；运行取 `min(relay_pending_idle, 30 s)`，超时作废该对剩余票据、释放 `slots`（墓碑保留至票据 TTL，绝不复活） | `config.rs:25,55,75`；`relay.rs:272-279` |
    | 过期/墓碑清扫周期 | `RELAY_SWEEP_PERIOD` / `params.relay_sweep_period` | **`200 ms`**；运行取 `min(relay_sweep_period, 200 ms)`；同时回收无存活票据且不在 `pending`/`active` 中的 `slots` | `config.rs:27,57,76`；`relay.rs:245-251,280-298` |
    | 每条腿转发缓冲上限 | `RELAY_FORWARD_BUFFER_BYTES` / `params.relay_forward_buffer_bytes` | **`64 KiB = 65,536 B`**；运行取 `min(params.relay_forward_buffer_bytes, 64 KiB)` | `config.rs:29,59,77`；`relay.rs:475-480` |
    | 转发礼貌速率上限 | `FORWARD_BYTES_PER_SECOND` | **`32 MiB/s = 33,554,432 B/s`（每条腿内部礼貌限速，与探测 `≤32 pkt/s` 独立）** | `relay.rs:49-50,625` |
    | 宿主命令通道容量 | `QUEUE` | **`32`**（有界 `mpsc`） | `relay.rs:46,118` |
    | `RelayJoin` 读前导超时 | `params.probe_per_attempt_timeout` 上限 | **`min(probe_per_attempt_timeout, 3 s)`**（默认即 `3 s`） | `relay.rs:389-400` |
    | `RelayReady` 双向写出超时 | `ready` future 预算 | **`3 s`**（超时即丢弃该配对，不进入转发） | `relay.rs:587-594` |
    | 配对票据投递（宿主→两端点）超时 | `deliver` future 预算 | **`3 s`**（取消优先） | `node.rs:1715-1719` |
    | 票据 HMAC 与结构 | `MAC_DOMAIN` / `RelayTicket` | HMAC-SHA256（32 B，`mac_hex` 64 hex），域分离 `b"GridYard/RelayTicket/v1\0"`，宿主密钥每次启动 CSPRNG 32 B 生成、只存内存；`session_id` 非全零（否则 `TicketMalformed("relay_pairing_id_zero")`），同一 `session_id` 重复签发或活跃中拒发 `TicketReplayed("relay_pairing_already_issued")`；票据一次性消费、重放拒 `TicketReplayed` | `relay.rs:48,104-107,231,314-328,419-440` |
    | 邀请线帧载荷上限 | `MAX_RELAY_CONTROL_PAYLOAD` / `MsgType::RelayInvite` | 载荷 `≤ 4096 B`，`MsgType::RelayInvite = 0x0603` | `crates/gridyard-proto/src/msg_type.rs:13,73`；`docs/specs/01` §4（`103` 行）、§6（`141` 行） |

  - 配额超限统一错误码：`capacity()` 返回 **`ErrorCode::TicketRejected`（detail `"relay_capacity"`）**（`relay.rs:58-60,330`）。
  - `DEC-016` 端点侧拒聊完全不变：α/β 中继路径 `ChatMsg`/`ChatAck` 一律拒绝并回/报 **`ChatRelayForbidden`**（`docs/specs/02-error-codes-and-trust-states.md:38`；`docs/specs/01-proto-v2-wire-and-ack.md:272-283` §12，`chat_relay_policy` 默认 `Forbid` 且 α/β 恒发 `Forbid`；`AGENTS.md` 效力高于任何草案，禁止借 B9 放开聊天）。
  - **邀请凭据脱敏红线**：`ticket_id`、`mac_hex`、`pairing_id`（`session_id`）、`GYR1-` 整串及原始 `RelayInvite` JSON **严禁写入日志（含 `tracing`）、`CoreError.detail`、错误报告（R3）或 Toast 文本**；`Error`/`Toast` 只展示规范错误码与固定文案（如「中继票据无效或已过期，请重新获取邀请」），前端捕获 `decodeRelayInvite` 异常时仅提示「邀请码格式无效」而不回显原始输入串；宿主状态事件 `relay_host_changed` 与 `relay_invited` 维持现有脱敏字段不变。

### ③ B10（Wave 1 纯前端配套）：离线二维码（MIT 静态单文件实现 + 明文 HTTP 禁生码）

- **上游选型（已核定，对齐 `附录 C.2 #4`）**：选用 **Project Nayuki `QR-Code-generator`（`nayuki/QR-Code-generator`）TypeScript 单文件版 `qrcodegen.ts`**，钉死版本 **`v1.8.0`**（`MIT` 许可，Copyright © Project Nayuki，上游路径 `typescript-javascript/qrcodegen.ts`，零运行时依赖，内置完整 Reed-Solomon 纠错、8 种掩码评分及 Numeric/Alphanumeric/Byte 编码；**严禁从零手写 Reed-Solomon 纠错算法**）。
- **落位与 SVG 接口**：
  - 原样静态 vendor 至 `apps/web-ui/shared/vendor/qrcodegen.ts`（完整保留上游版权与 MIT 声明头，合入时在 `THIRD_PARTY_NOTICES.md` 记录该文件实测 SHA-256）；
  - 本地薄封装 `apps/web-ui/shared/qr.ts` 导出纯函数：`encodeQrSvg(text: string, options?: { ecc?: "L" | "M" | "Q" | "H"; quietZone?: number }): { svg: string; modules: number; version: number }`（默认 `ecc = "M"`、`quietZone = 4`，输出单 `<svg viewBox="0 0 N N" role="img"><path ... fill="currentColor"/></svg>`，零外链、零内联 `style`），以及 `encodePortalQrSvg(url: string)`（**强校验仅接受 `https://` 前缀，遇 `http://` 明文兼容档直接拒绝抛错**）。
- **合规登记（对齐 `THIRD_PARTY_NOTICES.md` v1.4 §1）**：零运行时外链、零新增 npm 运行时依赖；合入时在 `THIRD_PARTY_NOTICES.md` §1 补登：`qrcodegen.ts`（`nayuki/QR-Code-generator v1.8.0`，`MIT`，Copyright © Project Nayuki，静态 vendor 于 `apps/web-ui/shared/vendor/qrcodegen.ts`，零 npm 依赖，附文件 SHA-256；符合 `DEC-009` 允许 `MIT`、严禁静态/vendored GPL/AGPL/LGPL 红线）。
- **使用范围与安全红线**：仅生成本地 SVG，用于 **HTTPS 门户地址**与 **`GY1-` 连接名片**（以及 Wave 2 按 B9 的中继整串邀请）；**明文 HTTP 兼容档严禁生成二维码**，必须由用户手动输入地址，避免将临时明文降级兜底美化或固化为常态。

### ④ B17（本轮不做）：门户「桌面 → 手机」下载明确本轮不做

- **明确排除**：`B17`（桌面→手机文件下载）**本轮不做**，严禁在本轮体验重塑与批次 C 实现中顺手加入。
- **后续门槛**：列为独立后续提案；未来启动必须单独登记 DEC、修订 `docs/specs/04-web-portal-security-and-phase1-cards.md`（§1.4 / §5），并完成独立下载路由、按文件范围令牌、流式响应、大小上限、审计与红队安全评审。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，保留 `core_dtos.v1.json` 既有字段、语义与测试不改；`WebPortalAction` 增量 `start`/`stop` 与相关回执以增量夹具及 Zod schema 校验。
2. **既有 53 个错误码零删改，B7/B9 亦零新增错误码（已核实决策落定）**：不删改 `docs/specs/02-error-codes-and-trust-states.md` §2.2（`25-81` 行）的 53 个规范码，`crates/gridyard-proto/tests/fixtures/error_codes.v1.json`（`codes` 长度 53）与 `error_catalog.ts` 保持不动。**Wave 1（`B10`）零新增错误码；Wave 2（`B7`/`B9`）同样零新增错误码**，全部复用既有规范码与 `detail` 细分（不占用新增码位，无需递增错误码表）：

   | 场景 | 规范 `ErrorCode` | `detail`（内部定位用，UI 不展示给最终用户或仅脱敏文案）与依据 |
   | :--- | :--- | :--- |
   | 门户未启动却执行管理动作 / 无 `receive_dir` 禁止启动 / 越界端口 `<1024` 或 `>65535`（含 `Start.port`） | `ProtocolViolation` | `"web portal is disabled"` / `"web portal requires a configured receive directory"` / `"web portal port"`（`runtime.rs:183-185,465,469-471`；`dto.rs:946-954`） |
   | `GY_DISABLE_PORTAL` 强制禁用下请求 `start` | `PermissionDenied` | `"web_portal_disabled_by_env"`（`PermissionDenied` 已在 53 码表内，`02` §2.2 `59` 行；复用安全/权限语义，不新增码） |
   | 门户 HTTPS/端口绑定失败或端口占用（`TcpListener::bind` 失败） | `IoError` | 门户内部 `"https listener bind failed"`（`server.rs:85-87` 经 `PortalError::io` 映射为 `ErrorCode::IoError`），跨 `Core` 边界 `portal_error` 保留码 `IoError`、detail 统一收敛为 `"web portal operation failed"`（`runtime.rs:1348-1352`）。**注意**：现有代码端口占用返回的是 `IoError` 而非 `Collision` 或新码，UI 收到 `IoError` 时结合当前 `port` 与“端口被占用或无法监听，请更换端口”场景提示文案，并由前端发起重试；严禁为显示“端口 8443 被占用”而伪造 `detail` 字符串匹配（`portal_error` 已把 detail 统一抹掉，前端只能按命令上下文提示） |
   | `stop` 时门户停机超时或内部失败 / 停机后旧 `PortalHandle` 调用 | `IoError` | `PortalError::stopped()` 即 `IoError("portal is not running")`（`crates/gridyard-web-portal/src/error.rs:40-48`）；停机预算 `2 s` 内未停稳返回 `IoError`（`server.rs:224-225`） |
   | 门户 `stop` 后幂等重复 `stop` / `start` 已在运行 | 不报错（`Ok(())` + 幂等事件） | 幂等语义保证 UI 重试与离线点击安全，不制造伪错误码 |
   | 中继未授权启动宿主（若内部路径在未置授权位时直接调 `RelayHost::start`） | `PermissionDenied` | `"relay_host_not_authorized"`（`relay.rs:72-76`；规范码表 `02` §2.2 `59` 行已有 `PermissionDenied`）。`start_relay_host` 显式命令成功路径已按 §3② 自动置会话授权位，因此正常 UI 流程不会命中此错，只有绕过命令的内部/测试调用会触发 fail-closed |
   | 中继配对满 / 容量超限（`max_pairs` 或 `MAX_ISSUED_TICKETS`） | `TicketRejected` | `"relay_capacity"`（`relay.rs:58-60,329-330`；`TicketRejected` 为 53 码之一，`02` §2.2 `44` 行） |
   | 票据结构/长度/MAC 格式非法（`ticket_id` 空或 >128 B、`mac_hex` 非 64 hex、`RelayJoin` 解码失败） | `TicketMalformed` | `"ticket id length"` / `"mac_hex"`（`dto.rs:919-928`）；线票据解析失败 `TicketMalformed`（`relay.rs:402-403`；`02` §2.2 `41` 行） |
   | 票据 HMAC 不匹配 / 非签发票据 / 绑定不符 | `TicketInvalid` | `"relay_ticket_mac"` / `"relay_ticket_not_issued"` / `"relay_ticket_binding"`（`relay.rs:421-435`；`02` §2.2 `42` 行） |
   | 角色不符（`join_relay.role` 非 `sender`/`receiver`、票据角色与 `claimed_role` 不符、重复角色） | `TicketRoleMismatch` | `"role"` / `"relay_ticket_role"` / `"relay_duplicate_role"`（`dto.rs:924-926`；`relay.rs:423-425,465-467`；`02` §2.2 `43` 行） |
   | 票据过期（签发超 `60 s` TTL 或加入时已过期） | `TicketExpired` | `"relay_ticket_expired"`（`relay.rs:426-427,636-637`；`02` §2.2 `45` 行） |
   | 同一 `session_id` 重复签发或票据重放/已消费 | `TicketReplayed` | `"relay_pairing_already_issued"` / `"relay_ticket_consumed"`（`relay.rs:324-327,436-437`；`02` §2.2 `46` 行） |
   | 宿主未运行却 `issue_relay_invites`、端点未连接、非 `Tier0Direct` 直连投递、投递超时、`join_relay` 无可用路径/超时 | `NoReachablePath` | `"relay_host_not_running"` / `"relay_endpoint_not_connected"` / `"relay_invites_require_direct_control"` / `"relay_invite_delivery_timeout"` / `"relay_join_timeout"`（`node.rs:1684-1701,1718`；`relay.rs:641-647,693`；`02` §2.2 `81` 行） |
   | 对端未达 `TrustedMatch` 却签发邀请 | `TrustRequired` | `"Untrusted"`（`node.rs:1688-1690`；`02` §2.2 `65` 行） |
   | 中继路径聊天（`DEC-016` 不变） | `ChatRelayForbidden` | `dto.rs:189,591-592`；`02` §2.2 `38` 行 |
   | 其他 DTO 字段/地址/控制串非法（如 `InquirePeer`、通用参数违约） | `ProtocolViolation` | `dto.rs:873-883,916` |

   同步要求：`apps/web-ui/shared/error_catalog.ts` **不新增码**（53 码表双向 parity 测试维持原断言不变），仅在门户/中继 UI 交互层按命令上下文映射友好提示；`relay_invite.ts` 整串解码失败（前缀/base64/JSON/字段非法或超界）在本地直接返回固定「邀请码格式无效」提示（不含原串），**不入网、不构造 `join_relay`**；若映射进 `CoreError` 仅用既有 `ProtocolViolation`（detail 固定 `"invalid relay invite code"`，不回显原串）。

   **补充核实：`mac_input` 对 `ticket_id` 的真实格式约束（影响整串邀请与 `join_relay` 校验）**：`relay.rs:225-241` 的 `mac_input` 用 `SessionId::from_hex(&ticket.ticket_id)` 解码 `ticket_id`——即 **`ticket_id` 在线上必须为恰好 32 位 hex**（宿主签发用 `random_hex32()`，`relay.rs:333`），且 `session_id` 非全零、`expires_at_ms != 0`（否则 `TicketMalformed("relay_ticket_shape")`），`role` 编码 `sender=1 / receiver=2`（`235-238` 行），MAC 输入为 `MAC_DOMAIN`（`b"GridYard/RelayTicket/v1\0"`，含结尾 NUL 共 **24 B**）+ `session_id(16 B)` + `ticket_id(16 B)` + `role(1 B)` + `expires_at_ms(8 B BE)` = **65 B**（代码 `with_capacity(MAC_DOMAIN.len()+41)` 中 `41 = 16+16+1+8` 精确吻合，`relay.rs:231-239`）。但当前 `dto.rs:918` 对 `JoinRelay.ticket_id` 只校验 `len ∈ 1..=128`，非 32-hex 字符串会漏到 `relay::join` 的 `mac_input`（`relay.rs:634` 先于地址解析调用 `mac_input`）才报 `TicketMalformed("relay_ticket_id_format")`。锁定：`GYR1-` 邀请码解码器对 `ticket_id` **直接要求恰好 32 位小写 hex**，解码失败即拒（比 `dto.rs:918` 更严属纯前端预检收紧，后端既有 `validate` 不改动、保持向后兼容）。
3. **不放松任何 fail-closed**：
   - 门户 `start`/`stop` 仅管理监听生命周期，不弱化 TLS 自签私钥持久化、分级指纹核验（16+16 hex=已核验 / 未核验诚实标注 + 完整 64-hex）、`PIN` 锁定与 Token 校验；
   - 明文 HTTP 兼容档绝不落库、绝不生成二维码、绝不沿用 PIN；
   - 中继宿主默认关闭且不跨重启持久化；中继仅转发 E2E 密文，端点侧拒聊（`DEC-016`）与邀请凭据脱敏不变；
   - 严禁未经评审夹带 `B17` 下载路由导致本地文件暴露面扩张。
4. **工程不变量不变**：除既有唯一受审 FFI crate `gridyard-fs-atomic`（维持 `#![deny(unsafe_op_in_unsafe_fn)]` 且 OS FFI 仅限其内）外，其余业务 crate 维持 `#![forbid(unsafe_code)]`，禁用 `unwrap`/`expect`/`panic`，维持 Tokio Actor + 有界 `mpsc` 通道、`TaskTracker` 停机排空与核壳解耦；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR**：
  - **Wave 1（`B10` / `B17` 边界）精确章节**：`docs/specs/04-web-portal-security-and-phase1-cards.md`（§1.5 明文 HTTP 禁生码、§2 `shared/vendor/qrcodegen.ts` + `shared/qr.ts` 边界、§5 标注 `B17` 不在本轮）及 `THIRD_PARTY_NOTICES.md` §1
  - **Wave 2（`B7`/`B9`）精确修订章节与 v1.3 版本计划（已对照 `docs/specs/` v1.2 核实；当前冻结版本状态：`README.md:3` 与 `01`/`03`/`04` 头部为 `FROZEN (v1.2, 2026-12-25)`，`02` 头部仍为 `FROZEN (v1.1, 2026-12-20)`）**：
    1. **`docs/specs/README.md`（§1 冻结文档索引 + §4 变更控制，头部状态行 `3` 行）**：整体版本号由 **`v1.2` 递增至 `v1.3`**（遵循 §4 变更控制 `28-30` 行：先在 `DECISION-REGISTER.md` 登记并获用户确认，再修订并递增版本；同步更新受影响文档头部版本、SHA 一致性引用与共享 JSON 夹具）。Wave 2 批准登记时 `DECISION-REGISTER.md` 的 `DEC-026` 行由「Wave 1 已批 / Wave 2 待核实」更新为「Wave 1 已批，Wave 2 已核实获批（2026-12-25 核实契约）」后再动 `docs/specs/`。
    2. **`docs/specs/03-storage-sqlite-and-backup.md`（修订至 v1.3）**：
       - **§3.4 `app_preferences` 封闭键集**（`132-150` 行，`146-148` 键表行）：保持 `web_portal_enabled` 默认 `false`、`web_portal_port` 默认 `8443` 范围 `1024..=65535` 不变；在表下补充落库与运行规则说明（封闭键集随 DEC-024 B14 同步由 13 键扩为 **14 键**（新增 `presence_auto_refresh`），本 DEC 不额外加其他键）：① 桌面启动读取 `web_portal_enabled`/`web_portal_port` 决定是否初始监听及初始端口；② `WebPortalAction::Start` 成功写回 `web_portal_enabled=true`（若带 `Some(port)` 覆盖则同步写回 `web_portal_port`），`ChangePort` 成功写回 `web_portal_port`（若门户停止态收到 `ChangePort`：定义明确语义——`ChangePort` 仅修改持久化 `web_portal_port` 并在下次 `start` 生效，或要求运行态调用；本提案锁定：**`ChangePort` 在运行态换绑成功并持久化，停止态仅更新持久化端口并返回成功、由 `start` 生效，不隐式拉起监听**）；`Stop` 成功写回 `web_portal_enabled=false`（保留 `web_portal_port`）；③ 明文 HTTP 兼容档开启状态仍绝不落库（`150` 行规则不变）；④ `web_portal_enabled`/`web_portal_port` 仍 `备份导出 = 否`。
       - **§11 阶段归属与解锁条件表**（`254-263` 行）：补一行「门户按需启停与持久化端口接线（`DEC-026` B7）｜`Phase 1-β`（Wave 2）｜桌面读 `web_portal_enabled` 默认关闭、`stop` 撤销会话并在 `≤ 500 ms` 清理 `.part` 的集成测试通过」。注：背景提及的 `03` §11 实为阶段表而非 DTO/中继规范节，已核实其内容并落在此行。
    3. **`docs/specs/04-web-portal-security-and-phase1-cards.md`（修订至 v1.3，头部版本行 `3` 行同步）**：
       - **新增 §1.8「门户按需启停与生命周期（`DEC-026` B7）」**（放在 §1.7 上传流水线之后、`## 2` 之前，`88-94` 行之间）：写明 `web_portal_enabled=false` 默认不监听；`WebPortalAction` 在既有 6 变体外增量 `start`（`{"start":{}}` 或 `{"start":{"port":P}}`，`1024..=65535`）与 `"stop"` 的精确 JSON、幂等规则、端口合法性校验错误码（`ProtocolViolation`）；`start` 复用/返回 `web_portal_started { urls, fingerprint_hex, port }`；`stop` 撤销全部会话（`auth.revoke_all()` + generation 失效）并在 **`≤ 500 ms`** 清理 `.part`（对齐 `04` §1.7 `91` 行与 `DEC-022` F2），释放 HTTPS/兼容档监听，发增量事件 `web_portal_stopped`（`{"type":"web_portal_stopped"}`）；`GY_PORTAL_PORT`（仅开发调试端口覆盖 `1024..=65535`、非法回落持久化端口且不隐式开启）与 `GY_DISABLE_PORTAL`（`1`/`true` 进程级强制禁用，优先于持久化 `web_portal_enabled`，拒绝 `Start` 回 `PermissionDenied`）优先级表；明确 `AppState` 门户句柄槽随启停事件更新。
       - **§2 前端与 IPC 边界**（`94-106` 行，接 `104` 行 Wave 1 增量 DTO 段之后新增 Wave 2 段）：声明 Wave 2 增量 DTO 边界——命令 `web_portal` 的新动作 `start`/`stop`；新增事件 `web_portal_stopped`；中继增量事件 `relay_invite_issued { role: "sender"|"receiver", invite_code: string }` 与 `GYR1-` 整串编码格式、`relay_invite.ts` 解码映射到既有 `join_relay` 六字段（`relay_addr/pairing_id/ticket_id/role/expires_at_ms/mac_hex`）；`core_dtos.v1.json` 与 `core_dtos.v1_2_ext.json`、`core_dtos.v1_3_wave1.json` 零修改，新增扩展夹具（命名沿用 `DEC-023`/`DEC-025` 惯例：`crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave2.json`，`schema: "gridyard.core_dto.v1_3_wave2"`）；`CoreCommand::TAGS` 长度不变（仍为 `27`，因复用 `web_portal`/`start_relay_host`/`stop_relay_host`/`issue_relay_invites`/`join_relay` 既有命令标签），`CoreEvent::TAGS` 由 `36` 增至 **`38`**（仅本 DEC 新增 `web_portal_stopped` 与 `relay_invite_issued` 两个事件标签；`relay_host_changed`、`relay_invited`、`web_portal_started` 均为既有标签，`relay_host_changed` 在 36 之内）；**四份 Wave 2 草案合批后最终计数为 `CoreCommand::TAGS=36`、`CoreEvent::TAGS=44`**（含 DEC-024 `refresh_presence` 与 DEC-025 8 命令/6 事件；`dto.rs:1184-1185` 断言按合批值 `36`/`44` 更新，具体以审批包 §3.1 为准）；前端 `schemas.ts`（Zod v4）、`state.ts` reducer、`contract_parity.test.mjs` 同步。
       - **§3 WP-08 / WP-09 交付范围**（`119-120` 行）：补 B7/B9 UI 与壳接线归 `Phase 1-β`（Wave 2）。
       - **§5 阶段归属与解锁条件表**（`153-163` 行）：补 `B7` 门户启停与偏好落库、`B9` 中继宿主会话级授权与整串邀请均为 `Phase 1-β`（Wave 2），前置为 `DEC-026` Wave 2 批准登记 + `docs/specs/` 升级 `v1.3`；`B17` 行（`162` 行）维持不动。
    4. **`docs/specs/01-proto-v2-wire-and-ack.md`（修订至 v1.3，仅补语义澄清，不改线协议字段/码位）**：
       - **§12 Tier 0–4 与 `DEC-016` 守卫**（`272-285` 行）：在 `DEC-016` 守卫段落后补「`DEC-026` B9 临时 Peer Relay 宿主授权语义」小节：宿主默认关闭；`start_relay_host` 命令即会话级显式授权（运行时 `relay_host_authorized: AtomicBool` 动态置位，重启恢复 `false`、不落 `app_preferences`）；宿主寿命持续至 `stop_relay_host` 或节点停机，`relay_ticket_ttl`（`60 s`）仅为票据有效期非宿主寿命；既有配额常量数值固化表（`RELAY_MAX_PAIRS = 8`、`MAX_ISSUED_TICKETS = 8192`、`RELAY_PENDING_IDLE = 30 s`、`RELAY_SWEEP_PERIOD = 200 ms`、`RELAY_FORWARD_BUFFER_BYTES = 64 KiB`、每腿限速 `32 MiB/s`）；`GYR1-` 整串邀请文本格式（纯本机/剪贴板/QR 承载，**不新增 `MsgType`、不改 `0x0603 RelayInvite` 线帧字段**）。
       - 明确分工：DTO 字段与夹具契约统一归 `04` §1.8 / §2 承载，`01` 只改 `§12` 授权与配额语义，`01` 头部版本行（`3` 行）随整批同步标注 `FROZEN (v1.3, …)`。`02` **不修订、不升版**（保持 `v1.1`、53 码零变更）。
    5. **测试与代码内文档同步**：`crates/gridyard-core/src/dto.rs` 顶部测试注释（`1113` 行提及「21 个基础标签 / 26 条」仅统计 `core_dtos.v1.json`，**不改 `core_dtos.v1.json` 即无需改该计数**，Wave 2 增量样本放新扩展夹具并由 `core_dtos.v1_3_wave2.json` 专项测试断言，同 `t019_wave1.rs:168-203` 模式）。
  - 核对 `docs/decisions/DECISION-REGISTER.md`（Wave 2 批准登记后再更新，登记前不擅自修改，遵守 `AGENTS.md` §3.6 先登记后实施）
- **契约夹具与前端校验**：
  - 增量 DTO 夹具：新增 `crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave2.json`（保留 `core_dtos.v1.json`、`core_dtos.v1_2_ext.json`、`core_dtos.v1_3_wave1.json` 三份既有夹具与测试断言零修改，避免触发 `dto.rs:1112-1114` 的 `samples.len()==26` 与 `every_variant_has_at_least_one_fixture_sample` 的 `TAGS` 计数断言——Wave 2 合批新增标签须加入 `dto.rs:1144-1151` 的 `V1_2_INCREMENTAL`（命令）与 `:1152-1160` 的 `V1_2_EVENT_INCREMENTAL`（事件）增量豁免白名单（`listed(...)` 断言循环在 `:1172-1183`；或改为同时检索扩展夹具），并按四份草案合批锁定值把 `listed(CoreCommand::TAGS)`/`listed(CoreEvent::TAGS)` 断言由 `27`/`36` 同步改为 **`36`/`44`**（仅 DEC-026 自身贡献 2 个新事件，单看本稿为 38，合批后以审批包 §3.1 的 36/44 为准））。新夹具建议样本：
    - `commands`：`web_portal_start_default` = `{"type":"web_portal","action":{"start":{}}}`；`web_portal_start_port` = `{"type":"web_portal","action":{"start":{"port":9443}}}`；`web_portal_stop` = `{"type":"web_portal","action":"stop"}`（`issue_relay_invites`/`join_relay`/`start_relay_host`/`stop_relay_host` 沿用 `v1` 既有样本零改）。
    - `events`：`web_portal_stopped` = `{"type":"web_portal_stopped"}`；`relay_invite_issued_sender` / `relay_invite_issued_receiver` = `{"type":"relay_invite_issued","role":"sender|receiver","invite_code":"GYR1-<合法 base64url>"}`（附 Rust 生成金标准整串向量，固定输入 JSON → 固定 `GYR1-` 字符串）。
    - `invalid`（`stage` 区分 `"serde"` / `"validate"`，`dto.rs` 现有 `invalid` 含 `stage` 字段）：`{"type":"web_portal","action":{"start":{"port":1023}}}` 与 `{"type":"web_portal","action":{"start":{"port":65536}}}`（`stage:"validate"` 回 `ProtocolViolation`）；`{"type":"web_portal","action":{"start":{"port":"8443"}}}`（`stage:"serde"` 拒）；`{"type":"relay_invite_issued","role":"admin","invite_code":"GYR1-x"}`（Zod/`role` 校验拒，`role` 在 Rust 侧若仅 `String` 则补 `validate` 限制 `"sender"|"receiver"` 或 Zod 枚举约束并保持一致——本提案锁定 **Rust `RelayInviteIssued.role` 用封闭字符串校验或改用枚举**：为避免改 `CoreEvent` serde 复杂度，将字段定 `role: RelayInviteRoleDto` 会引入新类型序列化 `"sender"/"receiver"` 字符串（`#[serde(rename_all="lowercase")]`），等价于 `RelayRole` 序列化结果 `"sender"|"receiver"`，推荐直接复用/定义 `#[derive(Serialize, Deserialize)] #[serde(rename_all = "lowercase")] pub enum RelayInviteRoleDto { Sender, Receiver }` 置于 `dto.rs` 使 serde 阶段即拒非法角色）。
  - `apps/web-ui/shared/schemas.ts`（Zod v4）、新增 `apps/web-ui/shared/relay_invite.ts`、`contract_parity.test.mjs`（仿 `176-330` 行 `v1_2_ext`/`v1_3_wave1` parity 测试块新增 `v1_3_wave2` 块，正反双向校验并附 Rust 解码结果相等断言）、`state.ts` reducer（`web_portal_started` 置运行态、`web_portal_stopped` 清运行态与 PIN/会话展示、`relay_host_changed` 幂等更新监听态、`relay_invite_issued` 暂存于组件本地 state 而非持久化 store/历史日志）、`error_catalog.ts`（零改动，仅核对 parity 测试仍 53 码）
  - 静态单文件 QR 编码器金样本单测（覆盖最长 HTTPS 门户 URL 与最长 `GY1-` 名片，并断言明文 HTTP 档拒绝/不触发二维码渲染）；条件允许时以 iOS + Android 实机相机验证（无实机标 `Blocked`）
- **Rust 单测与集成测试**：
  - 门户启动默认关闭（读取偏好 `false`）；`start` → 监听 → `stop` 后端口释放、活跃会话全撤销、在途上传 `≤ 500 ms` 清理 `.part`
  - 门户端口修改重启保留；明文 HTTP 兼容档不落库且 `10 min` 自动关闭
  - 中继宿主默认拒绝未授权启动；会话级显式开启后可用，重启恢复关闭；日志/Toast 不含邀请凭据；端点侧仍拒聊
- **合规 / 离线缓存清单**：
  - `THIRD_PARTY_NOTICES.md` 登记 MIT 静态单文件 QR 编码器（上游来源、版权声明、许可全文摘要）
  - 本提案不引入新 Rust crate 或 npm 运行时包，无需新增 `deny.toml` 豁免。

---

## 6. 弃选方案与理由

| 弃选方案 | 拒绝理由 |
| :--- | :--- |
| 保持手机门户启动即默认常开 | 扩大软件默认局域网监听暴露面，违背最小权限原则与规格 `03` §3.4 默认关闭口径 |
| 将 `relay_host_enabled=true` 持久化并在重启后自动恢复 | 使设备长期隐性承担局域网中继带宽与暴露风险，违背“临时中继、显式按需授权”语义 |
| 从零纯手写自研 QR（Reed-Solomon + 掩码选择）编码器 | 复杂边界（高版本/纠错/掩码评分）下容易出现特定手机相机扫不出的隐蔽缺陷；改用经审计的 MIT 静态单文件实现并登记 `THIRD_PARTY_NOTICES.md` 更稳妥 |
| 给明文 HTTP 兼容档生成二维码方便扫码 | 将临时明文兜底“美化/常态化”，削弱用户对高危降级的感知与摩擦；坚持仅 HTTPS 档与名片生码 |
| 在本轮体验重塑中顺手加入 `B17`（桌面→手机下载） | 需全新下载路由、按文件作用域令牌、流式响应、体积上限及红队评审（复杂度 L），未经独立 DEC 与安全评审严禁夹带 |
| 按 `DEC-016` 之前设想在中继下“临时允许聊天” | 违背 `DEC-016`（α/β 维持端点侧拒聊，GA 前才切换为默认关闭的每会话独立开关），不在本轮提前开放 |
