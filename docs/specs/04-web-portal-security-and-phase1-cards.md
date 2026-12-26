# 04 — Web 门户安全、前端/IPC 边界与 Phase 1 分级派单卡（Web Portal, Frontend & Work Packages）

- **文档状态**：**`FROZEN (v1.5, 2026-12-26)`** —— `gridyard-web-portal` 的安全契约、`apps/web-ui` 与 `apps/desktop-tauri` 的前端/IPC 边界，以及 Phase 1 各工作包的阶段归属与开工门禁（v1.3 合入 `DEC-024`–`DEC-027` Wave 2：§1.8 门户按需启停、§2 Wave 2 增量 DTO/`TAGS` 36 & 44/`GYR1-`/B15 纯 Rust 通知与降级/B16 纯 Tauri IPC 只定位不执行与六码映射、门户 G2/G5/枚举泄漏清零与 `WP-08`/`WP-09` 约束；`02` 裁决 A 零改，`B17` 本轮不做不变）。
- **v1.5 增量**：§2.2 冻结协调服设置与状态事件，§3–5 明确 T-028 解锁范围。
- **v1.4 增量**：§2 冻结中继聊天、群发回执与单文件转发和复制的 IPC 边界。
- **依据来源**：`AGENTS.md` §2.1、§2.4、§2.5、§3；`docs/decisions/DECISION-REGISTER.md` v2.6（`DEC-002`/`003`/`006`/`009`/`014`/`015`/`016`/`017`/`019`/`021`/`022`/`024`–`029`、`OPEN-02`/`OPEN-03`）；`docs/adr/ADR-001-architecture.md` v1.5（§2.1、§4 模块 3 与 5–9）；`docs/handoffs/batch2-decision-sheet.md` §8（`B2-D20`–`D26`）；`docs/design/03-screens-and-security-ux-spec.md` §5、§7；`docs/phase0/phase0-verification-and-survey.md` v1.3 §2.4–2.5；升格对象 `docs/handoffs/spec-drafts/04-web-portal-security-and-phase1-cards.draft.md`；`P0-M3a`/`M9`/`M10` 实测收据。
- **变更控制**：安全参数、路由矩阵、前端栈与派单阶段归属的变更，必须先在 `DECISION-REGISTER.md` 登记并取得用户确认。
- **关联规格**：门户错误码见 `02` §2.2；`secrets.json` 与 `fs-atomic` 调用契约见 `03`。

---

## 1. `gridyard-web-portal` 安全基线（`DEC-006` / `DEC-019`）

### 1.1 终点诚实声明

本地桌面端自身即 Web 互传的应用层终点：Phase 1 仅支持“浏览器 ↔ 本地桌面端”直传，不借桌面端转接远端而虚称跨跳 E2E。桌面管理面板与手机页面顶部均标注“本地桌面端即本次 Web 互传终点”。**一期不支持浏览器断点续传**。

### 1.2 默认自签 HTTPS 与分级指纹核验

- **证书**：内嵌 `rcgen` 生成自签 X.509，`rustls` 纯 Rust 终止 TLS（零 OpenSSL），保证 `window.isSecureContext === true`。私钥按安装实例持久化于 `<app_data_dir>/web-portal/tls-key.pem`（`0600`）；SAN 含本机**全部 LAN IP（IPv4/IPv6）**与 `<host>.local`；IP 变化须重签并重新核对指纹（私钥不变）。
- **指纹**：证书 DER 的 SHA-256，64 位小写 hex，桌面端与门户页均按 `4 行 × 4 组 × 4 字符` 完整展示，零截断。
- **分级核验**（`DEC-019`）：
  - **「已核验」**：用户在浏览器证书详情中读到的 SHA-256 指纹，其**前 16 + 后 16 hex（共 32 字符，128 bit）**与桌面端展示一致。门户页提供核验输入（从桌面端抄录前 16 与后 16 位），与服务端注入页面的本证书指纹比对；一致则会话徽章标「已核验」。
  - **核验不一致**：门户页显示 `CertificateFingerprintMismatch`，中断流程并禁用 PIN 输入与上传（`WEB-TLS-02`）。
  - **未核验**：允许继续，但诚实标「加密·未核验」，**绝不显示“安全”**。门户页不得声称可替代浏览器证书详情中的人工核对。
  - 桌面端始终展示完整 64-hex，并以分组高亮首 16 与末 16 位。
- **iOS 优先引导**：iOS Safari 若允许信任自签证书，优先引导「加密·未核验 HTTPS」，优于明文 HTTP；无法查看自签证书指纹的浏览器，其首次可信引导记 `Blocked`，严禁虚报防 MITM。
- **严禁事项**：严禁教用户“永久关闭浏览器证书校验”或使用 `--ignore-certificate-errors`；严禁把“能点进去且 PIN 正确”等价为“已认证防中间人”。

### 1.3 一次性 6 位 PIN、令牌与会话生命周期

- **PIN**：6 位十进制 ASCII，`SystemRandom` 拒绝采样（`u32 < 4_294_000_000` 后 `% 1_000_000`，格式 `%06d`，消除模偏差）；验证成功立即消费旧 PIN 并换发新 PIN（新 PIN ≠ 旧 PIN）。
- **Token（`B2-D20`）**：**`256-bit`**（32 B CSPRNG，hex 64 字符），**逐会话令牌表**，每会话独立 Token。
- **5 次错误锁定**：连续错 PIN 达 `PIN_MAX_FAILURES = 5` → `423 Locked`、`locked_until = now + PIN_LOCK_DURATION_MS (60_000)`、`generation + 1`、令牌轮换；先内存失效旧令牌，再经 `replace_owned_state_file()` 落盘 `secrets.json`（`0600`）；刷新页面或清存储均不可绕过。
- **会话时限（`B2-D21` 修订定稿）**：`SESSION_IDLE_TIMEOUT_MS = 900_000`（15 min 逐会话**滑动**闲置；仅应用层已认证请求/WS 帧刷新，进行中 `/upload` 不计闲置，协议层 ping/pong 不刷新）+ `SESSION_ABSOLUTE_TIMEOUT_MS = 43_200_000`（12 h 绝对上限，仅在请求开始时检查，进行中上传允许完成）；超时或吊销后请求返回 `401` + `PortalSessionExpired`。
- **一键吊销**：桌面端“一键吊销全部 Web 会话” = `generation + 1` + 令牌轮换 + `WS_CLOSE_GRACE_MS = 100` 内关闭全部 WS + `TaskTracker` 显式汇合；桌面端显式展示 PIN 锁事件并提供一键换 PIN/端口。

### 1.4 HTTP/WS 边界校验与分级 `Sec-Fetch-Site` 矩阵

- **路由表（冻结）**：

| 路由 | 方法 | 类别 | 凭据 | 约束 |
| :--- | :--- | :--- | :--- | :--- |
| `/` | GET | 只读导航 | 无 | 门户页，服务端注入完整 64-hex 指纹 |
| `/panel.js` | GET | 静态 | 无 | 门户脚本 |
| `/health` | GET | 只读 | 无 | 健康检查，不含敏感信息 |
| `/pin` | POST | 带凭据 | PIN 请求体 | 体 ≤ `1024 B`、读体超时 `3 s` |
| `/authorized` | GET | 带凭据 | Bearer | 令牌有效性检查（`204` / `403`） |
| `/upload` | POST | 带凭据 | Bearer | `Content-Length` 必带且 `1..=4_000_000_000` |
| `/ws` | GET（Upgrade） | 带凭据 | 子协议令牌 | WebSocket |
| `/compat` | POST | 带凭据 | Bearer | **仅挂载于 HTTPS 路由**，另须 loopback、JSON 与确认串 |

- **通用边界**：`Host` 单值精确匹配（拒绝伪造与重复头）；`Origin` 单值精确匹配，`POST` 与 `/ws` 必带；全路由拒绝任何 `Transfer-Encoding`（§1.6）；响应统一附 `Cache-Control: no-store` 与 `x-content-type-options: nosniff`。后续新增路由必须归入“带凭据”或“只读导航/静态”两类之一。
- **`Sec-Fetch-Site` 矩阵（`B2-D22`）**：

| 请求类别 | 路由 | `same-origin` | `none` | `same-site` | `cross-site` | 头缺失 |
| :--- | :--- | :---: | :---: | :---: | :---: | :--- |
| 带凭据 | `POST /pin`、`POST /compat`、`POST /upload`、`GET /ws` | 放行 | `403` | `403` | `403` | 回落 `Origin` 必带校验 |
| 只读导航/静态 | `GET /`、`GET /health`、`GET /panel.js` | 放行 | 放行 | `403` | `403` | 回落 `Origin` 校验（存在则须匹配） |

  - `403` 响应一律附 `no-store` + `nosniff`；HTTP 兼容档同样适用本矩阵，头缺失时必须通过 `Origin` 必带校验。
- **WebSocket**：子协议 `gridyard-portal.v1`（服务端回选）+ `gridyard-portal-token.v1.<token>`（令牌承载，浏览器无法为 WS 设自定义头）；保留 `max_message_size(4096)`；`generation` 变更即 100 ms 内关闭旧连接；日志必须脱敏 `Sec-WebSocket-Protocol`（`B2-D23`）。
- **TLS 握手限流**：`Semaphore(16)` + 单次握手 `5 s` 超时，防队头阻塞（`P0-M3a` `tlsHolCheck = Pass`，`0.042499 s`）。
- **原子发布**：门户落盘必须统一调用 `gridyard-fs-atomic`（`name (n)` 避让与 `DiskPublishUnsupportedFs` fail-closed），严禁原型式 `hard_link + remove` 直调。

### 1.5 HTTP 兼容档（`WEB-HTTP-01`，默认关闭）

- **默认关闭**：出厂绝不监听明文 HTTP；`POST /compat` 仅在 HTTPS 路由挂载，并校验 loopback 对端 + Bearer + `application/json` + 精确确认串 `I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT`。
- **不可绕过的红字 `alertdialog`**：点击开关时开关保持关闭并弹窗；点遮罩不关闭也不确认；初始焦点强制落在 `保持 HTTPS 安全模式`；`Esc` 等同保持 HTTPS；危险按钮禁绑默认 `Enter`；实底 `--gy-surface-solid`（禁毛玻璃）。红字披露三条风险：非 Secure Context（`crypto.subtle` 不可用）、明文局域网传输无加密、存在 MITM 与窃听风险。未勾选风险复选框前，`确认开启明文 HTTP` 保持 `disabled`。
- **限时与警示（`DEC-006` 修订）**：单次开启最长 `COMPAT_HTTP_MAX_MS = 600_000`（10 min）自动关闭；关闭时 `2 s` 内有界停监听并拒绝新明文连接；开启期间桌面与手机端顶部常驻不可自动消失的红/琥珀警示条，附 `立即关闭并切回 HTTPS`。
- **禁沿用 PIN**：HTTP 档使用独立的一次性 PIN 与独立令牌域，不得沿用 HTTPS 档当前 PIN/Token；到点或手动关闭即作废 HTTP 档全部 PIN/令牌。HTTP 兼容档开启状态不落库（`03` §3.4）。
- **明文 HTTP 兼容档严禁生成二维码（`DEC-026` B10）**：明文 HTTP 兼容档只能手动输入地址，严禁生成二维码；`apps/web-ui/shared/qr.ts` 的 `encodePortalQrSvg(url)` 强制校验 `https://` 前缀，遇 `http://` 直接抛错拒绝。

### 1.6 `M3A-HTTP-TE-CL-001` 修复契约

- **根因**：`hyper 1.13.1` 在请求同时携带 `Transfer-Encoding` 与 `Content-Length` 时会剥离 `Content-Length`，仅判 `(has_te && has_cl)` 会被 `POST /upload TE+CL` 绕过返回 `411`。
- **强制边界**：
  1. 全路由拒绝任何含 `Transfer-Encoding` 的请求（`(has_te && has_cl) || has_te`）→ `400 Bad Request` + `no-store` + `nosniff` + `Connection: close`，零消费 PIN；
  2. 非上传端点（`POST /pin`、`POST /compat`）手动 `read_bounded_body(…, 1024, 3 s)`：`Content-Length > 1024` 预检或流超限 → `413`；读体超时 → `408`；流错 → `400`；均附 `Connection: close`；
  3. `POST /compat` 先验 loopback + Bearer（`403`）与 `application/json`（`415`），再读请求体；
  4. `/upload` 强制要求 `Content-Length`（`1..=4_000_000_000`），流式直写 `.part`。

| 探测项 | 修复后实测（`T-005`） | 门禁阈值 |
| :--- | :--- | :--- |
| `te_cl_get_health` / `te_cl_smuggle_pin` / `te_cl_complete_chunk_pin` | `400`（`0.707` / `0.711` / `1.011 ms`，未消费 PIN） | 拒收 `400` |
| 3 GB 全量流式上传 RSS 增量 | `+400 KiB`（`5852 → 6252 KiB`） | ≤ 64 MiB |
| 1.5 GB 断连 `.part` 清理 | `1.175716 ms` | ≤ 500 ms |
| 并发错 PIN / 停机 | `6/6 Pass`（`4×401 / 6×423 / 0×500`；停机 `1.428 ms`、`tasks = 0`） | 0 缺陷 / 0 孤儿 |

### 1.7 上传流水线与资源上限

- `axum` 流式 `BodyStream` 直写 `.part`（`create_new(true)` 独占创建），主进程 RSS 增量 ≤ `64 MiB`；单上传槽 `upload_slot = 1`（并发 → `429` + `UploadBusy429`）。
- 每个网络 chunk 写入前复核令牌未因**显式吊销或 PIN 锁定**失效（一旦吊销或锁定即中止上传并 `≤ 500 ms` 清理 `.part`）；15 min 滑动闲置与 12 h 绝对上限**仅在请求开始时拒绝新请求，不中断已开始的进行中 `/upload`**（与 §1.3 同口径，`DEC-022` / `F2`）。断连、取消或失败由 `Part::drop` 同步关闭句柄并 `unlink`，`≤ 500 ms` 清理 `.part`。
- 完成后 `sync_all` → `gridyard-fs-atomic` 无覆盖发布 → 返回 `{ bytes, sha256, file }`。

### 1.8 门户按需启停与生命周期（`DEC-026` B7，Wave 2）

- **默认关闭**：`app_preferences.web_portal_enabled` 默认 `false`；桌面启动仅当 `web_portal_enabled == true`、`receive_dir` 已配置且未设 `GY_DISABLE_PORTAL` 时初始监听。
- **动作与事件**：`WebPortalAction` 增量 `Start { port: Option<u16> }`（`{"start":{}}` / `{"start":{"port":P}}`，`1024..=65535`，越界返 `ProtocolViolation`）与 `Stop`（`"stop"`）。`Start` 同端口幂等回 `web_portal_started { urls, fingerprint_hex, port }`，异端口委托 `change_port`；`Stop` 幂等回 `web_portal_stopped`（`{"type":"web_portal_stopped"}`），并写回 `web_portal_enabled=false`（保留端口）。
- **停止收敛**：`Actor::shutdown` 在 `services.shutdown.cancel()` 后立即调用 `self.auth.revoke_all()` 使令牌与 `generation` 失效；组合根以 `500 ms` `timeout` 限定停机收敛，确保 `.part` 在 `≤ 500 ms` 内清理且监听端口释放；超时如实报错不假报已停。桌面壳 `AppState` 门户句柄槽实时读取最新句柄，动态启停后 `portal_snapshot` 准确。
- **环境变量优先级**：`GY_DISABLE_PORTAL=1/true`（忽略大小写）最高优先，强制不初始监听且拒绝 `Start` 回 `PermissionDenied("web_portal_disabled_by_env")`（不写回偏好）；`GY_PORTAL_PORT`（`1024..=65535`）仅作开发调试覆盖，不隐式开启门户、不自动改写持久化 `web_portal_port`。明文 HTTP 兼容档永不落库、`10 min` 自动关闭、禁生成二维码不变。

## 2. 前端与 IPC 边界（`DEC-021`）

- **技术栈定稿（`B2-D24`/`D26`）**：桌面端 `React 19 + zod (v4) + tokens.css`（**不引 Tailwind**）+ `esbuild`（不用 Vite）；手机门户**零框架严格 TS + `zod/mini` + `esbuild`**。
- **`ipc_schemas.ts` 与 `error_catalog.ts`**：退役自研 `ipc_schemas.ts`（其 25 项测试转为 `zod` 契约 fixture）；**保留 `error_catalog.ts`**，以 `crates/gridyard-proto/tests/fixtures/error_codes.v1.json` 与 Rust 枚举双向校验。
- **TypeScript 纪律**：全量 `"strict": true` 与 `noUncheckedIndexedAccess: true`；禁用 `any` 与无校验类型断言；**IPC `u64` 一律用十进制字符串**。
- **边界校验**：所有 Tauri Command 入参与 `axum` HTTP/WebSocket 载荷在边界层全量经 `Zod` Schema 校验；**大文件字节流绝不经过 JS/IPC 内存**。
- **核壳解耦**：前端只提交用户意图（Command）并渲染脱敏状态快照（Event）；路径安全检查、接收授权、覆盖避让、票据校验与会话终态裁决一律留在 Rust 后端。
- **`Zod` ⇄ `serde`（`B2-D25`）**：各自手写，以 `docs/specs/` 冻结的 JSON 样例向量为共用夹具做双向契约测试；消息类型超过 40 再评估 `ts-rs`。
- **设计 Token**：`shared/tokens.generated.ts` 走**源码树相对路径**导入，`tokens.css` 构建期拼接，`sync_design_tokens.py --check` 入 CI 门禁，禁止手工副本。
- **其余**：`@tanstack/react-virtual` 可选（先分页 200 条）；UI 放松 hover `color`/`background-color` 过渡；Linux 禁 DMABUF 默认强制 `solid`；60 s 锁以 `lockedUntil` 为准。
- **Wave 1 增量 DTO 边界（`DEC-024`/`DEC-025`，`core_dtos.v1.json` 零修改、零新错误码）**：增量命令 `rescan_peers`、`inquire_peer { address }`、`list_known_peers`、`set_peer_alias { peer_id, alias }`；增量事件 `discovery_state_changed`、`inquiry_failed`、`known_peers_snapshot`（硬上限 `500`，`visual_state` 唯一取自 `trust_pins.json`，`presence` 封闭 3 值 `"online" | "recently_seen" | "unknown"`）、`peer_alias_updated`；增量可选字段 `peer_discovered.source` 与 `HostEnvDto.lan_candidates`（物理网卡四档排序，见 `01` 附录 A.4）。
- **连接名片与离线 QR 边界（`DEC-024` B5 / `DEC-026` B10）**：`apps/web-ui/shared/connect_card.ts` 实现 `encodeCard` / `decodeCard`（字节布局见 `01` 附录 A，经 Zod 严格校验映射为既有 `DtoTarget`）；`apps/web-ui/shared/vendor/qrcodegen.ts` 静态 vendor 上游 `nayuki/QR-Code-generator v1.8.0`（`MIT`，零 npm 运行时依赖、零外链、禁从零手写 Reed-Solomon）；薄封装 `apps/web-ui/shared/qr.ts` 导出 `encodeQrSvg(text, { ecc = "M", quietZone = 4 })`（单 `<svg><path fill="currentColor"/></svg>`，零内联 `style`）与 `encodePortalQrSvg(url)`（强校验 `https://` 前缀，遇 `http://` 抛错）。
- **宿主原生选择器边界（`DEC-027` B6）**：仅在独立桌面壳 `apps/desktop-tauri/src-tauri` 通过 `tauri-plugin-dialog = "2"` 以纯 Rust 侧封装 `pick_files` / `pick_directory`；零新增 npm 包、`capabilities/default.json` 维持零放宽（严禁开放 `dialog:*`）；仅返回本地路径字符串（字节不经 JS/IPC，返回路径须过前后端双层校验）。
- **Wave 2 增量 DTO 边界（`DEC-024`/`DEC-025`/`DEC-026`，合批 `CoreCommand::TAGS = 36`、`CoreEvent::TAGS = 44`，`core_dtos.v1*.json` 零修改）**：
  - 全部 Wave 2 样本入新增夹具 `crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave2.json`（`schema: "gridyard.core_dto.v1_3_wave2"`）；`u64` 与时间戳一律用十进制字符串，`file_index`/`limit`/端口用 JSON 整数。
  - `B14`：`refresh_presence`（Zod `z.strictObject({ type: z.literal("refresh_presence") })`），应答复用 `peer_discovered`（`source="presence"`）与 `known_peers_snapshot`；设置页读写第 14 键 `presence_auto_refresh`。
  - `B4`：`load_peer_timeline { peer_id, before_ms?, before_kind?, before_id?, limit ≤ 100 }` → `peer_timeline_page`（`DtoTimelineItem` 封闭 `chat`/`transfer`）；`list_recent_conversations { limit ≤ 50 }` → `recent_conversations_snapshot`（`unread_count` u64 十进制字符串，内存水位口径）；`mark_conversation_read { peer_id }`（无回执事件，不发对端已读）。
  - `B11`：`get_preferences` → `preferences_snapshot { values }`（Wave 2 为 14 键，v1.5 为 17 键）；`set_preference { key, value }` → `preference_updated { key, value }`（非法键/类型/值显式 `ProtocolViolation` 不回退默认）。
  - `B18`：`list_received_files { query?, category, source, peer_id?, sort, before_sort_key?, before_item_id?, limit ≤ 100 }` → `received_files_page`（`DtoReceivedFile` 含 `item_id`/`session_id`/`file_index`/`file_name`/`rel_path`/`source_kind`/`peer_id`/`source_label`/`category`/`size_bytes`/`saved_at_ms`/`exists_on_disk`，**严禁返回绝对路径**）。`category` 7 值：`all`/`document`/`image`/`audio_video`/`archive`/`folder`/`other`；扩展名按 `final_name` 优先小写判定：`pdf/doc/docx/txt/md/xls/xlsx/ppt/pptx/csv` → `document`、`jpg/jpeg/png/gif/webp/bmp/svg/heic` → `image`、`mp4/mkv/mov/avi/mp3/flac/wav/ogg/m4a` → `audio_video`、`zip/7z/rar/tar/gz/bz2/xz/zst` → `archive`、空目录（`size_bytes==0` 且无扩展名）→ `folder`、其余 → `other`。`source` 3 值：`all`（禁 `peer_id`）/`peer`（必带 64-hex `peer_id`）/`web_portal`。`sort` 3 值：`time_desc`/`size_desc`/`name_asc`（tie-break `item_id ASC`）。`remove_received_records { item_ids ≤ 100 }` / `clear_missing_received_records` → `received_records_removed { removed_item_ids, skipped_item_ids }`（仅删 SQLite `transfer_items` 行、磁盘零删除）。
  - `B7`/`B9`：新事件 `web_portal_stopped`、`relay_invite_issued { role: "sender"|"receiver", invite_code }`（本机窗口私有事件，仅存组件本地 state，禁入日志/Toast）；`apps/web-ui/shared/relay_invite.ts` 实现 `GYR1-` 编解码（上限 `1024 B`、无填充 base64url）并直映射既有 `join_relay` 六字段。
- **`B15` 宿主系统通知边界（`DEC-027` Wave 2）**：仅在 `apps/desktop-tauri/src-tauri` 引入 `tauri-plugin-notification = "2"` 与精确钉死 `notify-rust = "=4.18.2"`（共享单一 `zbus 5.x`，避免 `zbus 6.x` 并存），纯 Rust 调用，零新增 npm 包、`capabilities/default.json` 零放宽（禁 `notification:*`）。主窗隐藏/最小化时对 `TransferOffered`/`ChatReceived` 按 `notification_privacy` 两档脱敏触发（前台去重）；投递失败/无守护进程静默降级为托盘 tooltip/菜单待处理计数，不写会话终态错误码。
- **`B16` 宿主定位目录边界（`DEC-027` Wave 2，裁决 A 六码映射落点）**：纯 Tauri IPC（不进 `CoreCommand`/`CoreEvent`/`core_dtos.v1*.json`）：`reveal_saved_item`（`#[tauri::command(rename_all = "snake_case")]`，入参 `{ session_id: 32-hex, item_index: u32 }`）与 `open_receive_dir`（无入参），返回 `Result<(), HostCommandError>`（`{ code, detail }`，`detail ≤ 256 B` 脱敏无绝对路径）。前端禁传 `path`/`finalPath`，`schemas.ts` 增 `revealSavedItemArgsSchema` 与 `hostCommandErrorSchema`。仅在 `apps/desktop-tauri/src-tauri` 引入 `tauri-plugin-opener = "2"`，零新增 npm 包、`capabilities/default.json` 零放宽（禁 `opener:default`/`allow-open-url`/`allow-open-path`）；纯 Rust API 同步阻塞须由宿主外包 `spawn_blocking`；后端取当前生效 `receive_dir` + `transfer_items`（仅 `recv`/`web_recv` 且 `item_state='saved'`），按 `rel_path` 父目录拼单段 `final_name` 并双 `canonicalize`/`strip_prefix` 组件级包含防逃逸；文件定位仅调 `reveal_item_in_dir`，`open_receive_dir` 仅对已验 `is_dir()` 目录调 `open_path(..., None)`。六码映射（`02` v1.1 保持零修改）：入参/非 `saved` → `ProtocolViolation`；历史库不可用 → `HistoryStoreCorrupt`；未设目录/目录缺失不可读 → `PermissionDenied`；文件缺失/穿越/符号链接逃逸/`recv2` 前缀混淆/`send` 外发项 → `UnsafePath`；平台不支持 → `UnsupportedPlatform`；D-Bus/子进程失败超时 → `IoError`。

### 2.1 T-027 增量（v1.4）

- **DEC-016 方案 A**。命令 `set_relay_chat_policy { peer_id, session_id, allow: bool }` 只针对当前受信的中继连接。`peer_id` 为 64 位小写 hex，此处 `session_id` 是该连接的正数 `conn_gen`（u64 十进制字符串），与文件传输 ID 分开。建立中继连接时及授权变化后发送 `relay_chat_policy_changed { peer_id, session_id, state }`。本端未开为 `forbid`，仅本端开为 `awaiting_peer`，双方开为 `allowed`。旧事件不得复活授权。断连或重连清空意愿并保稿，禁止自动补发。开启需先内联说明仅本次连接有效，获准后标题与输入框常驻琥珀「经中继」及一键关闭。
- **DEC-028a**。纯 Tauri 命令 `resolve_saved_item_for_forward` 和 `copy_saved_item_path`，均仅接收 `{ session_id: 32-hex, item_index: u32 }`，返回 `Result<String, HostCommandError>`。Rust 在执行时按记录和当前生效 `receive_dir` 重查，仅允许 `direction IN ('recv','web_recv')`、`item_state='saved'`、`terminal_state='PeerSaved'`、`exists_on_disk=true` 的普通文件。文件系统操作进 `spawn_blocking`，沿用 B16 双 `canonicalize`、组件级 `strip_prefix` 和宿主六码。仅交付一条核验后的绝对路径，分别加入群发待发列表或立即复制。禁止前端拼路径、落日志、执行、删除、放宽权限或经 IPC 传文件字节。失效项置灰并解释原因。
  - **文件与目录的区分**。B18 列表先按接收记录区分类型，再按文件名分类。原生接收的空目录（`recv`、零字节、无 `blake3_root`）沿用 `folder`，保留 B16 定位。带摘要的零字节文件和网页接收文件无扩展名时归 `other`。文件名含点或大小为零都不足以单独决定能否转发。磁盘类型与记录不符时禁用操作，批量清理仅处理确认缺失的记录。
- **DEC-028b**。`broadcast_files { targets, sources, batch_id? }` 不带批次时兼容旧调用，带批次时用本机生成的非零 32 位小写 hex 标识。每次启动报告 `broadcast_start_report { batch_id, results }`，每个目标一条 `{ peer_id, started: bool, session_id, code }`。已启动对应真实 32-hex 传输 ID 和 `code=null`，未启动对应 `session_id=null` 和既有错误码。启动不代表对端已保存。按批次和设备关联，重试沿用本批 ID 与源文件，只传明确未启动的子集，阻止重复点击与重复启动。无回执不得假定未启动。
- **夹具**。只新增 `core_dtos.v1_4_t027.json`（见 `01` §13），`commands`、`events`、`invalid` 延续 Wave 2 结构。合计 `CoreCommand::TAGS = 37`、`CoreEvent::TAGS = 46`。两条宿主命令单独校验，不计入 Core。既有四份夹具、53 个错误码及门户下载边界不变。

### 2.2 T-028 增量（v1.5，DEC-029）

- `ConfigureCoordServer` 对应 `configure_coord_server { enabled: bool, addr: string, partition: string, auth_token?: string }`。按 03 §3.4 校验，启动须地址和分区齐全。可选口令 1..256 UTF-8 字节，留空省略，提交后清空，不回显，不写入任何持久化、快照或日志。三键组合由本命令统一提交，不经单键写入绕过校验。
- `CoordServerStatusChanged` 对应 `coord_server_status_changed { enabled: bool, addr: string, partition: string, state: "disabled" | "connecting" | "connected" | "error", error: string | null }`。错误仅允许脱敏固定原因，初始化/读取偏好时可恢复当前状态。偏好快照兼容旧版缺少这三键。桌面设置默认关闭，明示“访问口令仅本次运行有效，重启后需重新填写”。目录来源显示「同分区目录」，T3 层级显示「校内中继」，复用 §2.1 会话聊天开关与「经中继」提示。
- 新增 `core_dtos.v1_5_t028.json`（`gridyard.core_dto.v1_5_t028`，沿用 commands、events、invalid），合计 38 个命令、47 个事件标签，既有五份夹具及 53 码不变。

## 3. Phase 1 分级派单卡（`WP-01`–`WP-09`，按 `DEC-017` 重排）

| 卡号 | 目标模块 / 独占路径 | 阶段 | 任务卡 | `unsafe` 策略 | 前置依赖 | 交付核心范围 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `WP-01` | `crates/gridyard-proto` | `Phase 1-α` | `T-010` | `#![forbid(unsafe_code)]` | 本套冻结规格 | `10 B` 帧头、`31 B` 流头、`MsgType` 表、`Hello` 协商、`Len` 先检、两级哈希、`zstd` 回退与防炸弹、错误码枚举、四阶段 ACK 状态机、`DEC-016` 守卫、共享夹具与负向测试 |
| `WP-02` | `crates/gridyard-fs-atomic` | `Phase 1-α` | `T-010` | **唯一受审 FFI** | 本套冻结规格 | 三端无覆盖原语、`name (n)` 避让、`DiskPublishUnsupportedFs`、兼容发布模式、`replace_owned_state_file()`、单实例锁 FFI |
| `WP-03` | `crates/gridyard-storage` | `Phase 1-α` | `T-010` | `#![forbid(unsafe_code)]` | `WP-02` | `rusqlite` bundled WAL FIFO Actor、迁移与三元组隔离、`trust_pins.json` 隔离、封闭键集与零秘密备份、单实例锁持有 |
| `WP-04` | `crates/gridyard-net` | `Phase 1-α` | `T-011` | `#![forbid(unsafe_code)]` | `WP-01` + `WP-03` | `rustls` RPK + `yamux`、**仅 `T0` + `T2` + `T4`**（无 `quinn`、无 `T1`、T3 TCP 由后续 T-028 解锁）、Tier 2 票据与盲转发、独立块续传、R3 诊断、零公网 |
| `WP-05` | `crates/gridyard-web-portal` | `Phase 1-α`（Linux） | `T-011` | `#![forbid(unsafe_code)]` | `WP-02` + `WP-03` | `axum` + `rcgen` + `rustls`、分级指纹、PIN/令牌/会话时限、路由矩阵、`M3A-HTTP-TE-CL-001`、流式上传、`/compat` |
| `WP-06` | `crates/gridyard-core` | `Phase 1-α` | `T-011` | `#![forbid(unsafe_code)]` | `WP-01`–`WP-05` | Tokio Actor 组合根、12 选 10 隔离调度、`TaskTracker` 四阶段停机、脱敏 Event 快照、SAS 配对流程 |
| `WP-07` | `crates/gridyard-server` | `Phase 1.5` | TCP 接线 T-028，部署视 `P0-A` | `#![forbid(unsafe_code)]` | `WP-01` + `WP-04` | 无头 `TCP 443` + 可选 `WSS 443` 校内协调服、分区目录、双角色票据、零落盘密文透传 |
| `WP-08` | `apps/web-ui` | `Phase 1-β` | 后续卡 | TS `strict` + 禁 `any` | `WP-06` DTO + npm 离线缓存 | 桌面 `React 19 + zod v4` 与门户零框架页面、5 入口 IA、B18 文件管理、B7 门户启停、B9 整串邀请与 `relay_invite.ts`、B11 17 键设置、B14 存在性刷新、四重 IME 守卫、错误码查表器、`connect_card.ts` 与离线 QR（`shared/vendor/qrcodegen.ts` + `shared/qr.ts`） |
| `WP-09` | `apps/desktop-tauri` | `Phase 1-β`（Linux + Windows 先 GA） | 后续卡 | Tauri 2 宿主 | `WP-06` + `WP-08` + `P0-B2` | Win WebView2 / Linux WebKitGTK + `linux-ksni`、拖拽、托盘与待处理计数、红字 HTTP 弹窗、安装包；仅在本独立 workspace 引入 `tauri-plugin-dialog = "2"`、`tauri-plugin-notification = "2"`（配 `notify-rust = "=4.18.2"` 共享单一 `zbus 5.x`）与 `tauri-plugin-opener = "2"`（纯 Rust 封装，零新增 npm 包，`capabilities/default.json` 零放宽禁 `dialog:*`/`notification:*`/`opener:default`/`allow-open-url`/`allow-open-path`，施工前闭环 `target/phase0/cargo-home` 离线缓存 + `cargo-deny` + SBOM）；macOS 归 `1.x` |

- 核壳彻底解耦：`crates/gridyard-*` **严禁**依赖 `tauri`/`wry`/GUI crate；每张卡单一写入者独占目录；`tests/e2e-oracle/` 对所有实现卡只读禁改。
- `WP-05` 在 `Phase 1-α` 交付服务端契约与流式端点，以 HTTP/WS 层断言验证；手机门户前端页面随 `WP-08` 落地（§5）。

```mermaid
flowchart LR
    WP01["WP-01 proto (α)"] --> WP04["WP-04 net (α, T0+T2+T4)"]
    WP02["WP-02 fs-atomic (α)"] --> WP03["WP-03 storage (α)"]
    WP02 --> WP05["WP-05 web-portal (α, Linux)"]
    WP03 --> WP04
    WP03 --> WP05
    WP01 --> WP07["WP-07 server (Phase 1.5)"]
    WP04 --> WP07
    WP04 --> WP06["WP-06 core (α)"]
    WP05 --> WP06
    WP06 --> WP08["WP-08 web-ui (β)"]
    WP06 --> WP09["WP-09 desktop-tauri (β)"]
    WP08 --> WP09
```

## 4. 开工门禁清单（按 `DEC-017` 分级）

| 阶段 | 开工条件 | 对应工作包 |
| :--- | :--- | :--- |
| `Phase 1-α` | ① `clippy`/`rustfmt`/`rusqlite`/`libsqlite3-sys` 离线就绪；② `docs/specs/` 冻结（本套 v1.1）；③ Workspace lint（`unwrap_used`/`expect_used`/`panic` 仅测试豁免）与单一 `CARGO_TARGET_DIR` 就绪；④ 独立 Oracle 与规格对齐 | `WP-01`–`WP-06` |
| `Phase 1-β` | ① `P0-B2` 通过；② npm 离线缓存就绪；③ `tsc 7.0.2` 与 `zod v4`/`@types/react` 兼容性核验 | `WP-08`、`WP-09` |
| `GA` | ① `P0-A`（专测宿舍→教学楼 L3）；② `P0-B1` 余项（`L-IME-02`、`L-TRAY-02`、`L-DND-01`、`L-PKG-01`）；③ `P0-B4 iOS`（允许以 `Blocked` + 未核验 HTTPS / 10 min HTTP 兜底文档化闭环）；④ 默认参数锁定（`OPEN-03`）；⑤ 聊天中继每会话开关就绪 | 全量发行 |
| `1.x` | macOS（`P0-B3`）；T3 校园部署（TCP 客户端已由 T-028 解锁） | `WP-07`、macOS 宿主 |
| `Phase 2` | `T1`/`quinn`、`mdns-sd`、`keyring`、`spake2` 各自离线缓存与许可审查 | 扩展包 |

- 不再以“Phase 0 全门 100%”作为开工前提；若任一宿主硬门在 β 阶段失败触发 `Pivot`，须对 Electron 跑完 `P0-B-ALT` 全套复验（`OPEN-02` 阈值）。

## 5. 阶段归属与解锁条件表

| 事项 | 阶段归属 | 解锁条件 |
| :--- | :--- | :--- |
| 手机门户前端页面（零框架严格 TS + `zod/mini` + `esbuild`）与桌面 `React 19` 前端 | `Phase 1-β`（`WP-08`） | npm 离线缓存就绪 + `tsc 7.0.2` 兼容性核验 |
| `tsc 7.0.2` 与 `zod v4` / `@types/react` 兼容性实测 | `Phase 1-β` 前 | npm 离线缓存就绪 |
| `gridyard-server` WSS 443 部署、分区配额与限流默认值校准 | `Phase 1.5`（`WP-07`） | `P0-A` 实网校准且 `OPEN-03` 闭环 |
| 桌面宿主 `Pivot` Electron 逃生阈值核验 | `Phase 1-β` 实机 | `OPEN-02` 三条硬阈值任一命中即 `Pivot` |
| iOS Safari HTTPS 指纹与 PIN 核验 | GA | `P0-B4 iosSafari` 真机报告（或按 `Blocked` 文档化闭环） |
| `B7`/`B9`/`B14`/`B4`/`B11`/`B18`/`B15`/`B16`（Wave 2 全栈能力） | `Phase 1-β`（Wave 2） | `DEC-024`–`027` Wave 2 批准登记 + `docs/specs/` 升 `v1.3` + B15/B16 离线缓存/`zbus 5.x`/许可/SBOM 闭环 |
| 门户默认端口、Tier 端口与回退端口范围一并锁定 | GA | 参数锁定门禁（随 `OPEN-03`） |
| `B17`（门户「桌面 → 手机」下载） | 独立后续 DEC（本轮不做） | 须独立登记 DEC、修订 `04` §1.4/§5，并完成独立下载路由、按文件作用域令牌、流式响应、体积上限与红队安全评审（`DEC-026` §3 ④） |
