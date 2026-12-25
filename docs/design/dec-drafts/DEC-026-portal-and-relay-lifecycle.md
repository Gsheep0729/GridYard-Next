# DEC-026（提案）：门户启停、中继宿主授权与离线 QR 合规（批次 C）

## 1. 提案元信息

- **编号**：`DEC-026`（批次 C：门户启停与中继宿主授权）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 待核实`
- **所属波次**：**分波次实施**（对齐 `附录 C.1` 与 `C.2 #4`）
  - **Wave 1（纯前端配套）**：`B10`（离线二维码：MIT 静态单文件 QR 编码器 + `THIRD_PARTY_NOTICES.md` 登记 + 明文 HTTP 禁生码）
  - **Wave 2**：`B7`（手机门户按需启停与偏好落库）、`B9`（临时中继宿主会话级显式授权与整串邀请）
  - **本轮不做**：`B17`（门户「桌面 → 手机」下载，留待独立后续 DEC）
- **覆盖范围**：`B10`（Wave 1）；`B7`、`B9`（Wave 2）；`B17`（本轮明确不做）
- **影响范围**：`apps/web-ui/shared/`（`vendor/qrcodegen.ts` / `qr.ts` / `schemas.ts`）、`THIRD_PARTY_NOTICES.md`（Wave 1）；`crates/gridyard-core`（`dto.rs` / `runtime.rs`）、`crates/gridyard-web-portal`、`crates/gridyard-net/src/relay.rs`、`apps/desktop-tauri/src-tauri/src/main.rs`（Wave 2）；及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 1 §1.1（F3/F6/F7）、模块 3（`B7`/`B9`/`B10`/`B17`）及 **附录 C（`C.1`/`C.2 #4`）**；Wave 1（`B10`）选型与登记项已核实落定，Wave 2（`B7`/`B9`）保留显式 `Wave 2 核实项`。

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

- **DTO 增量**：`WebPortalAction`（`crates/gridyard-core/src/dto.rs:57`，既有变体完整清单 `[Wave 2 核实项：待实现前核实 docs/specs/]`）增量新增 `start` 与 `stop` 动作（具体携带端口覆盖字段与状态回执事件 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **默认关闭与偏好持久化**：
  - `CoreRuntime` 按需拉起与优雅停止 `Portal` 实例；
  - 桌面启动改为读取 `app_preferences.web_portal_enabled`（默认 `false`）与 `web_portal_port`（规格默认端口及合法非特权范围 `[Wave 2 核实项：待实现前核实 docs/specs/]`）；
  - 开关与端口变更写回偏好；`GY_PORTAL_PORT` 降级为仅开发调试覆盖（`GY_DISABLE_PORTAL` 保留或调整口径 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **停止与安全收敛**：执行 `stop` 时立即撤销全部活跃会话、中止进行中 `/upload` 并在 **`≤ 500 ms` 清理 `.part`**（对齐 `DEC-022` F2），同时释放监听端口；不放松 `Host`/`Origin`/分级 `Sec-Fetch-Site`、6 位 PIN（错 5 次锁 `60 s`）、`256-bit` Token、15 min 滑动 / 12 h 绝对会话上限（`DEC-006`/`DEC-019`）。
- **明文 HTTP 兼容档红线**：继续严格禁止落库（`prefs.rs:6`），保持单次 `10 min` 自动关闭、双端红字确认且禁沿用 PIN。

### ② B9（Wave 2）：临时中继宿主会话级显式授权与整串邀请

- **显式授权语义**：用户在「设置 → 高级 → 临时中继」显式开启宿主时，桌面端以 `relay_host_enabled=true` 启动临时中继宿主（授权入口命令/事件及运行时动态切换机制 `[Wave 2 核实项：待实现前核实 docs/specs/]`）；**默认关闭，且为会话级授权——每次应用重启不自动恢复开启**，绝不静默常驻暴露。
- **整串邀请交互**：UI 接入既有 `issue_relay_invites`、`relay_invited` 与 `join_relay`（完整 DTO 字段定义 `[Wave 2 核实项：待实现前核实 docs/specs/]`），支持生成可复制、可生成离线二维码的整串邀请码，并在加入端整串粘贴识别，移除面向用户暴露 `pairing_id` / `expires_at_ms` / `mac_hex` 的字段级表单。
- **不变量保持**：`crates/gridyard-net/src/relay.rs` 既有配额、TTL、容量上限（具体数值 `[Wave 2 核实项：待实现前核实 docs/specs/]`）与 `DEC-016` 端点侧拒聊（α/β 维持禁止）完全不变；邀请凭据严禁写入日志、错误报告或 Toast 文本。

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
2. **既有 53 个错误码零删改**：不删改既有错误码；**Wave 1（`B10`）零新增错误码**；Wave 2（`B7`/`B9`）若门户启停/端口占用或授权切换需新增错误码，留作 `[Wave 2 核实项：待实现前核实 docs/specs/]`。
3. **不放松任何 fail-closed**：
   - 门户 `start`/`stop` 仅管理监听生命周期，不弱化 TLS 自签私钥持久化、分级指纹核验（16+16 hex=已核验 / 未核验诚实标注 + 完整 64-hex）、`PIN` 锁定与 Token 校验；
   - 明文 HTTP 兼容档绝不落库、绝不生成二维码、绝不沿用 PIN；
   - 中继宿主默认关闭且不跨重启持久化；中继仅转发 E2E 密文，端点侧拒聊（`DEC-016`）与邀请凭据脱敏不变；
   - 严禁未经评审夹带 `B17` 下载路由导致本地文件暴露面扩张。
4. **工程不变量不变**：全部业务 crate 维持 `#![forbid(unsafe_code)]`，禁用 `unwrap`/`expect`/`panic`，维持 Tokio Actor + 有界 `mpsc` 通道、`TaskTracker` 停机排空与核壳解耦；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR**：
  - **Wave 1（`B10` / `B17` 边界）精确章节**：`docs/specs/04-web-portal-security-and-phase1-cards.md`（§1.5 明文 HTTP 禁生码、§2 `shared/vendor/qrcodegen.ts` + `shared/qr.ts` 边界、§5 标注 `B17` 不在本轮）及 `THIRD_PARTY_NOTICES.md` §1
  - **Wave 2（`B7`/`B9`）**：`WebPortalAction` `start`/`stop` 语义、默认关闭口径落实（对齐 `docs/specs/03` §3.4）与 `relay_host_enabled` 会话级显式授权契约 `[Wave 2 核实项：待实现前核实 docs/specs/]`
  - 核对 `docs/decisions/DECISION-REGISTER.md`（批准后再更新）
- **契约夹具与前端校验**：
  - 增量 DTO 夹具（保留 `core_dtos.v1.json` 不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4）、`contract_parity.test.mjs`、`state.ts` reducer、`error_catalog.ts`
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
