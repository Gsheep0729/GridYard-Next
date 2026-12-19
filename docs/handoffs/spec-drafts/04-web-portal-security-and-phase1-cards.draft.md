# SPEC-04 预稿：Web 门户安全基线、Phase 1 派单卡与开工门禁

> **状态：DRAFT — PENDING PHASE 0 EXIT GATE（未解锁 docs/specs/；仅作 Phase 0 出门后审核升格预稿）**

- **依据来源**：`DEC-006`/`009`/`014`/`015`/`016`、`docs/reviews/B1-B6-closure-matrix.md`（`B1`/`R1`）、`docs/design/03-screens-and-security-ux-spec.md`（§5）、`docs/handoffs/{T-005,T-006,T-007}-handoff.md`、`docs/handoffs/batch2-pre-readiness-brief.md`、`docs/phase0/workspace/prototypes/m3a-https/src/{lib,server}.rs`、`docs/phase0/workspace/prototypes/b5-license-baseline/deny.toml`。
- **目标归属**：Phase 0 门禁全过并获书面批复后，升格为 `docs/specs/SPEC-02-phase1-work-packages.md` 与 `gridyard-web-portal` 实现契约。

---

## 1. `gridyard-web-portal` 安全基线（`DEC-006` / B1 选项 A + `R1`）

- **终点诚实声明**：本地桌面端自身即 Web 互传终点（浏览器 ↔ 桌面端直传，不借桌面端转接远端而虚称跨跳 E2E）；Phase 1 Web 门户**明确不支持浏览器断点续传**。
- **默认自签 HTTPS 与 64-hex 指纹核验**：
  - 内嵌 `rcgen` 生成绑定本机 LAN IP SAN 的自签 X.509 证书（纯 Rust `rustls`，零 OpenSSL），保证 `window.isSecureContext === true`。
  - 桌面端弹窗展示二维码与 **完整 DER SHA-256（64 位小写 hex，`4×4` 分组，零截断）**；用户输入 PIN 或上传前须在浏览器证书详情核对一致（`WEB-TLS-01/02`）。不能查看自签证书指纹的手机浏览器，其首次可信引导记为 **`Blocked`**（严禁虚报防 MITM）。
- **一次性 6 位 PIN 与令牌生命周期**：
  - `SystemRandom` 拒绝采样生成 6 位十进制 ASCII PIN（`m3a/src/lib.rs:116-126`，`< 4_294_000_000` 消除模偏差）；验证成功立即消费旧 PIN 并换发新 PIN。
  - 令牌长度注记：`ADR-001` §4 写为“128 位作用域 Session Token”，`m3a` 实装 `random_hex()` 为 `32 B`（256 位 hex）；正式版标 **`TBD`（建议 `≥256` 位 CSPRNG）**。
  - **5 错锁 60 秒**：连续 5 次错 PIN 触发 `423 Locked`（`Instant::now() + 60s` 单调时钟）；先内存失效旧令牌与递增 `generation`（踢出旧 WS），再落盘 `secrets.json`（`0600`）；刷新页面/清存储均不可绕过（`pin_input.ts` 镜像服务端锁态）。
  - **闲置过期与一键吊销**：`ADR-001` §4 要求 **15 分钟闲置自动过期** 与桌面端一键吊销全部 Web 会话（`m3a` 原型暂未实现闲置定时器，列为 Phase 1 必补 **`TBD`**）。
- **HTTP/WS 边界校验**：
  - 单值精确匹配 `Host`（拒绝伪造/双头）与 `Origin`（`POST` 与 `/ws` 必带）；响应统一附 `Cache-Control: no-store` 与 `x-content-type-options: nosniff`。
  - **`Sec-Fetch-Site` 校验**：当前 `m3a-https/src/server.rs` 尚未校验该头，列为 Phase 1 建议增强（**`TBD`**：仅放行 `same-origin`/`none`，兼容旧浏览器缺失场景）。
  - WebSocket 升级：校验子协议 + token（`m3a` 为 `p0` + `p0-token.<token>`、`max_message_size(4096)`；生产子协议名 **`TBD`**），`generation` 变更即 `100 ms` 内关闭旧连接。
  - TLS 握手限流：`Semaphore(16)` + 单次握手 `5 s` 超时防队头阻塞（`P0-M3a` `tlsHolCheck=Pass`，`0.042499 s`）。
  - **原子发布升级**：`m3a/src/server.rs:333` 仅用 `hard_link + remove`；Phase 1 `gridyard-web-portal` **必须**统一调用 `gridyard-fs-atomic`（支持 `name (n)` 避让与 `DiskPublishUnsupportedFs` fail-closed）。

---

## 2. `P0-M3a` / `T-005` `M3A-HTTP-TE-CL-001` 修复契约与实测基线

- **根因（`T-005` 实测）**：`hyper 1.13.1` 在请求同时携带 `Transfer-Encoding` 与 `Content-Length` 时会剥离 `Content-Length`，导致仅判 `(has_te && has_cl)` 被 `POST /upload TE+CL` 绕过返回 `411`。
- **强制边界契约（`m3a-https/src/server.rs:137-200`）**：
  1. `boundary()` 顶层**全路由**拒绝任何含 `Transfer-Encoding` 的请求（`(has_te && has_cl) || has_te`），立即返回 `400 Bad Request` + `no-store` + `nosniff` + `Connection: close`（零消费 PIN）。
  2. 非上传端点（`POST /pin`、`POST /compat`）改用手动 `read_bounded_body(..., 1024, 3s)`：`Content-Length > 1024` 预检或流超限返 `413`，读体超时 **`3 s`** 返 `408`，流错返 `400`，均附 `Connection: close`。
  3. `POST /compat` 先验 loopback + bearer（`403`）与 `application/json`（`415`），再读请求体。
  4. `/upload` 强制要求 `Content-Length`（`1..=4_000_000_000`），流式直写 `.part`，取消/断连由 `Part::drop` 同步关句柄并 `unlink`。

| 指标 / 探测项 | 修复前（`T-004` `6c642345...`） | 修复后（`T-005` `9e62d774...`） | 门禁阈值 |
| :--- | :--- | :--- | :--- |
| `te_cl_get_health` | `200`（`0.722 ms`，`Fail`） | **`400`（`0.707 ms`，`Pass`）** | 拒收 `400` |
| `te_cl_smuggle_pin`（不完整 chunk） | 挂起 `5005.862 ms`（`Fail`） | **`400`（`0.711 ms`，`Pass`）** | 快拒 `400` |
| `te_cl_complete_chunk_pin` | `200`（消费 PIN，`Fail`） | **`400`（`1.011 ms`，未消费，`Pass`）** | 拒收不消费 |
| `3 GB` 全量流式上传 RSS 增量 | `—` | **`+400 KiB`**（`5852→6252 KiB`，`6.237 s`） | `≤64 MiB` |
| `1.5 GB` 断连 `.part` 清理 | `—` | **`1.175716 ms`**（`P0-M9`: `0.342 ms`，`openAfter=[]`） | `≤500 ms` |
| `P0-M9` 并发错 PIN / 停机 | `5/6 Pass` | **`6/6 Pass`**（`4×401/6×423/0×500`；`M10` 停机 `1.428 ms` / `tasks=0`） | `0` 缺陷 / `0` 孤儿 |

---

## 3. 红字 HTTP 兼容门默认关闭契约（`WEB-HTTP-01`）

- **默认关闭**：出厂绝不监听明文 HTTP；`POST /compat` **仅**挂载于 HTTPS 路由（`m3a/src/server.rs:413`），且校验 loopback + bearer + 精确确认串 `I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT`。
- **UI 不可绕过 `alertdialog`（`03` §5.5、`modal_sheet.ts`）**：
  - 使用实底 `--gy-surface-solid`（禁毛玻璃）；点击开关先保持关闭并弹窗；
  - 初始焦点强制落在安全按钮 **`保持 HTTPS 安全模式`**；禁点遮罩关闭；`Esc` 等同保持 HTTPS；危险按钮禁绑默认 `Enter`；
  - 强制红字披露：非 Secure Context（`crypto.subtle` 不可用）、明文局域网传输无加密、存在 MITM/窃听风险；未勾选风险复选框前`确认开启明文 HTTP`保持 `disabled`。
  - 开启后桌面与手机端顶部常驻不可自动消失红/琥珀警示条（附`立即关闭并切回 HTTPS`）；关闭时 `2 s` 有界停监听并拒绝新明文连接。

---

## 4. Phase 1 按 crate 并行派单卡切分草案（`DEC-015` 单写入者边界）

> 核壳彻底解耦：`crates/gridyard-{proto,net,storage,web-portal,core,server}` **严禁**依赖 `tauri`/`wry`/GUI crate。每张卡单一写入者独占目录，`tests/e2e-oracle/` 对所有实现卡只读禁改。

| 卡号草案 | 目标模块 / 独占路径 | `unsafe` 策略 | 前置依赖 | 交付核心范围与自测重点 |
| :--- | :--- | :--- | :--- | :--- |
| **WP-01** | `crates/gridyard-proto` | `#![forbid(unsafe_code)]` | `SPEC-01` 冻结 | 帧编解码、不可变 `StreamHeader`、单调 `generation`、4 阶段 ACK、`EmptyDirOffer`、`DEC-016` 纯状态机 |
| **WP-02** | `crates/gridyard-fs-atomic` | **唯一允许受审 FFI**（`#![deny(unsafe_op_in_unsafe_fn)]`） | `P0-M2` 三端过 | 三端原生无覆盖原语、`name (n)` 避让、64 次上限、`DiskPublishUnsupportedFs` fail-closed |
| **WP-03** | `crates/gridyard-storage` | `#![forbid(unsafe_code)]` | `WP-02` + `rusqlite` 审 | `rusqlite` bundled WAL FIFO Actor、`.corrupt.<ts_ms>.<seq>`、隔离 `trust_pins.json`（`ring` 常量时间）、`keyring`、零秘密备份 |
| **WP-04** | `crates/gridyard-net` | `#![forbid(unsafe_code)]` | `WP-01` + `WP-03` + `P0-A` | `rustls` RPK + `yamux` + 可选 `quinn`、Tier 0–4 引擎、有界打洞、`m3b` 独立块 `zstd` 续传、`R3` 诊断、零公网 |
| **WP-05** | `crates/gridyard-web-portal` | `#![forbid(unsafe_code)]` | `WP-02` + `WP-03` | `axum` + `rcgen` + `rustls`、全路由禁 `TE`、`3s`/`1024B` 上限、15 分钟闲置过期、`Sec-Fetch-Site`、`fs-atomic` 发布、`/compat` |
| **WP-06** | `crates/gridyard-core` | `#![forbid(unsafe_code)]` | `WP-01..05` | Tokio Actor 组合根、12 选 10 隔离调度、`TaskTracker` 4 阶段停机、脱敏 Event 快照、无 UI 边界 |
| **WP-07** | `crates/gridyard-server` | `#![forbid(unsafe_code)]` | `WP-01` + `WP-04` | 无头 TCP/WSS 443 校内协调服、分区目录、双角色 HMAC 票据、零落盘密文透传 |
| **WP-08** | `apps/web-ui` | TS `strict` + 禁 `any` | `WP-06` DTO + `T-007` 组件库 | `Zod` 全边界校验、迁入 `ui-design-system-lab/src/components/` 8 模块 + `docs/design/tokens.{css,generated.ts}`（`sync_design_tokens.py` 确定性同源）、6 视图 + 四重 IME 守卫 |
| **WP-09** | `apps/desktop-tauri` | Tauri 2 宿主（`Pivot` 则换 Electron） | `WP-06` + `WP-08` + `P0-B1..3` | Win WebView2 / macOS WKWebView / Linux WebKitGTK + `linux-ksni`、拖拽、托盘、红字 HTTP 弹窗、安装包 |

```mermaid
flowchart LR
    WP01["WP-01 proto"] --> WP04["WP-04 net"]
    WP02["WP-02 fs-atomic"] --> WP03["WP-03 storage"]
    WP02 --> WP05["WP-05 web-portal"]
    WP03 --> WP04
    WP03 --> WP05
    WP01 --> WP07["WP-07 server"]
    WP04 --> WP07
    WP04 --> WP06["WP-06 core"]
    WP05 --> WP06
    WP06 --> WP08["WP-08 web-ui"]
    WP06 --> WP09["WP-09 desktop-tauri"]
    WP08 --> WP09
```

---

## 5. Phase 1 开工前置门禁清单（全部关闭后方可解冻）

1. **Workspace Lint 与离线工具链**：在 `/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/` 离线补齐 `clippy` 与 `rustfmt`（当前缺失，`cargo clippy` 返回 exit `101`）；CI 强制 `[workspace.lints.clippy]` 拒绝 `unwrap_used`、`expect_used`、`panic`（测试豁免）。
2. **`rusqlite` bundled 与依赖合规**：离线缓存 `rusqlite` + `libsqlite3-sys`，完成 SQLite C 源码公有领域核验并更新 `deny.toml` 与 `THIRD_PARTY_NOTICES.md`；维持 `cargo-deny`（`unknown-registry = "deny"`、`unknown-git = "deny"`）、`DEC-014` 5 个未修改 MPL-2.0 crate 约束（现 `P0-B5`：`10` 原型 / `11` 本地 / `449` 外部 / `unapproved=0`）、npm 许可清单与三端发行 SBOM。
3. **独立黑盒验收隔离**：`tests/e2e-oracle/`（10 项破坏性故障注入）仅归独立验收代理维护，实现代理只读禁改。
4. **6 项外部实机 / 校园实网硬件门禁（全部未过绝不开工）**：
   - `P0-A`：校园实网 `NET-01..06` 实采入库（`campus-p0a-bundle.tar.gz`）；
   - `P0-B1`（余 4 项）：`L-IME-02`、`L-TRAY-02`、`L-DND-01`（Dolphin）、`L-PKG-01`（`.rpm`/AppImage/干净机）；
   - `P0-B2`：Windows 10/11 真机报告（`windows-field-bundle.zip`）；
   - `P0-B3`：macOS Apple Silicon + Intel 真机报告（`macos-field-bundle.tar.gz`）；
   - `P0-B4`（余 1 项）：`iosSafari` 真机 HTTPS 完整指纹 + PIN 核验；
   - `P0-M2`（三端总门）：Windows NTFS / macOS APFS 原子抢建实机报告并重跑 `P0-M2.py`。
   - 外加：用户书面开工批复；若任一宿主硬门失败触发 `Pivot`，须对 Electron 跑完 `P0-B-ALT` 全套复验。

---

## 6. `TBD / 待冻结` 清单
1. Web Session Token 长度统一（`ADR-001` `128-bit` vs `m3a` `256-bit`）、生产 WS 子协议名、15 分钟闲置过期计时器与 `Sec-Fetch-Site` 精确拒收矩阵。
2. `docs/design/tokens.generated.ts` 已由 `sync_design_tokens.py` 生成（440 行、`:root` 311 / 暗色 81）；Phase 1 接入 `apps/web-ui` 的打包/别名导入方式待 `WP-08` 框架定型后拍板。
3. `WP-08` 前端框架二选一（`ADR-001` 列 `React 19 / Vue 3`）及 `Zod` Schema 与 Rust `serde` DTO 的单一源生成策略。
4. `WP-07` `gridyard-server` 分区目录鉴权、房间配额与限流默认值（待 `P0-A` 实网校准）。
