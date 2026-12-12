# B1–B6 与第二轮 R1–R3 / C1 独立查收问题闭环对照表（v1.2）

- **对照基线**：
  - 首轮被查收原草案（v1.0）：`GridYard零沉没成本重构技术架构总方案-ADR草案-20261213.local.md`（323 行，SHA-256 `02784221798b8e165fd7e8a8a90d2a75d736e9b5011cdf84b7313abab86776ee`）与 `GridYard重构Phase0验证清单与校园拓扑摸底表-20261213.local.md`（110 行，SHA-256 `cc0eff833fbf8c8e5371bb95c8ea01dec52ce4e920a3232dd60d83e8e91ff5c8`）
  - 首轮查收来源：[GridYard重构方案查收结论与打磨交接-20261213.md](file:///tmp/gridyard-architecture-acceptance-EbAUrLth/GridYard重构方案查收结论与打磨交接-20261213.md)
  - 次轮快速复查来源：[GridYard-Next-v1.1快速只读复查交接-20261213.md](file:///tmp/gridyard-next-v11-handoff-hAGYCu0T/GridYard-Next-v1.1快速只读复查交接-20261213.md)
  - 修订后目标（v1.2）：[../adr/ADR-001-architecture.md](../adr/ADR-001-architecture.md)、[../phase0/phase0-verification-and-survey.md](../phase0/phase0-verification-and-survey.md)、[../../AGENTS.md](../../AGENTS.md) 与 [../../tests/e2e-oracle/README.md](../../tests/e2e-oracle/README.md)

## 一、首轮 B1–B6 闭环明细

| 问题编号 | 原问题摘要 | 闭环状态 | v1.1 精确落位与修订证据 | 仍待实测 / 外部条件 |
| :--- | :--- | :--- | :--- | :--- |
| **B1** | 浏览器不认原生 RPK TLS、LAN HTTP 非 Secure Context、经桌面中继时 E2E 端点模糊 | **已文档修订；待浏览器实测** | • 用户选定 **选项 A**；<br>• `ADR-001` 第 4 章模块 3 拆分“配置一：原生 P2P/服务端（RFC 7250 RPK）”与“配置二：Web 门户（本地桌面即为应用终点，默认 `rcgen`+`rustls` 本地自签 HTTPS，默认关闭带红字风险确认的 HTTP 兼容档，PIN 5 次错锁 60s + `Host`/`Origin`/WS 鉴权）”；<br>• `Phase 0` 新增 **P0-B4 真实目标浏览器兼容与安全上下文门**。 | 须在 P0-B4 用真机手机/桌面浏览器完成 HTTPS 信任点击与拦截验证。 |
| **B2** | 原生保留 `.part` 续传与 Web 断连即删冲突；`offset`/块压缩粒度与 `DataChunk` 代次未冻结 | **已文档修订；待微原型实测** | • `ADR-001` 第 4 章模块 4 冻结 `offset` = 未压缩原文件偏移、`zstd` 按独立块压缩校验（独立于整文件发布前 `blake3_root` 校验）、`.part.meta` 绑定 `manifest_id` 与源文件 `(size, mtime_ns)`；<br>• 补齐完整 **`事件→状态→磁盘.part→可否恢复→对端结果`** 对照表（原生断网/强杀保留且受 10 GiB/24h TTL 约束；Web 一期明确不支持续传且 ≤500ms 清理）；<br>• `ADR-001` 第 5.1 节将 `(session_id, generation)` 绑定于不可变 `FileDataStream` 流头；<br>• `Phase 0` 拆分为 **P0-M3a（Web 上传与清理）** 与 **P0-M3b（原生续传与源变更防错配）**。 | 须通过 P0-M3a / P0-M3b 微原型实测。 |
| **B3** | 无覆盖发布保留了不防外部进程的协作式应用锁降级；未区分原子可见与掉电耐久 | **已文档修订；待三端压测** | • `ADR-001` 第 1.2 节与第 4 章模块 4 **彻底删除协作锁降级条款**；<br>• 明确 Linux/macOS/Windows 内核级无覆盖与等价硬链原语，不支持的文件系统必须 **fail-closed 返回 `DiskPublishUnsupportedFs`**；<br>• 显式区分目录原子可见性与断电耐久边界；<br>• `Phase 0` **P0-M2** 与 Oracle #1 纳入**不受应用锁约束的独立外部竞争进程**及不支持 FS 负向测试。 | 须在 Linux / Windows / macOS 真机通过 P0-M2 100 轮并发压力测试。 |
| **B4** | 将原创代码 `MIT OR Apache-2.0` 混同为整包含 WebKitGTK/Chromium 零 Copyleft | **已文档修订；待许可扫描** | • 根目录新增 `LICENSE-MIT`、`LICENSE-APACHE` 与 [../../THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md)；<br>• `ADR-001` 第 1.1 节与第 2.2 节修正为“原创代码 `MIT OR Apache-2.0`；第三方依赖及 WebKitGTK/WebView2/WKWebView/Electron Chromium 严守各自上游许可”；<br>• 新增旧仓净室重写声明及发行前 `cargo-deny` + npm 许可 + SBOM 门；<br>• `Phase 0` 新增 **P0-B5 许可与依赖合规基线门**。 | 须在 P0-B5 试跑 `cargo-deny` 与 npm 许可工具；发行前生成完整 SBOM。 |
| **B5** | `Pivot` 被误算入 `Pass`；`yamux` 混淆了应用层并发与 TCP 传输层丢包 HoL；缺少定量指标 | **已文档修订；待实测记录** | • `ADR-001` 第 4 章模块 2 修正 `yamux` 仅解决应用层多流调度，传输层丢包 HoL 需可选 `quinn` QUIC；<br>• `Phase 0` 第 2 节严格区分 `Pass / Pivot / Fail / Blocked / NotRun`，新增 **P0-B-ALT Electron 等效复验全表**；<br>• `Phase 0` P0-M1/M3a/M3b 补齐具体负载（≥100 MiB/s）、延迟（P95 <50 ms）、内存增量（≤64 MiB）与清理/汇合超时（≤500 ms）。 | 若触发 Electron Pivot，须完整实测 P0-B-ALT。 |
| **B6** | “防触发 IDS”措辞不当；全局 IPv6 未核留域；超时直接推算 AP 隔离；临时宿主未显式绑定共同可达前提 | **已文档修订；待校园实测** | • `ADR-001` 第 3.1/3.3/3.4 节删除“防触发 IDS”导向，改为授权目标限速/超时礼貌预算；新增全局 IPv6 校园前缀/路由核验边界；所有 Tier 2 Peer Relay 均显式标注“两端均可达且经用户授权”前提；<br>• `Phase 0` 第 1.2/1.3 节增加 IPv6 路由跳数采样与 **已证事实 / 可能原因 / 未知** 严格映射表，禁止超时直断定 AP 隔离（已于次轮 `R3` 进一步收紧）。 | 须在获准校园测试设备/网段实测填写 P0-A 摸底表。 |

---

## 二、第二轮快速复查补正（R1 / R2 / R3 / C1）

| 问题编号 | 原问题摘要 | 闭环状态 | v1.2 精确落位与修订证据 | 仍待实测 / 外部条件 |
| :--- | :--- | :--- | :--- | :--- |
| **R1** | 浏览器点击证书例外不等于核验服务器身份（缺少完整指纹流程与拒认用例） | **已文档修订；运行待测** | • `ADR-001` 第 4 章模块 3 明确桌面弹窗展示自签证书 **完整 DER SHA-256（64 hex `4×16`）**，输入 PIN/上传前必须在浏览器证书详情核对一致，指纹不匹配立即拒绝；不能查指纹的手机浏览器记 `Blocked`；<br>• `Phase 0` §2.4 更新 `WEB-TLS-01` 并新增 `WEB-TLS-02`（替换证书拒绝）；<br>• `tests/e2e-oracle/README.md` Oracle #9 同步更新。 | 待真机手机与桌面浏览器完成 P0-B4 实测。 |
| **R2** | `P0-M2` 预设哨兵与“恰好一人取得原名”自相矛盾 | **已文档修订；运行待测** | • `Phase 0` §3 将 `P0-M2` 明确拆分为 **P0-M2a（已有哨兵：0 竞争者取得原名）**、**P0-M2b（初始无文件：恰好 1 个取得原名）** 与 **P0-M2c（不支持 FS fail-closed）**；<br>• `ADR-001` 第 6.2 节 Oracle #1 与 `tests/e2e-oracle/README.md` 同步拆分，均纳入独立外部 OS 竞争进程。 | 待 Linux / Windows / macOS 三端运行 P0-M2a/b/c。 |
| **R3** | 拓扑映射仍将推断写成已证事实（O1 广播受限、O2 `traceroute` 证明留域） | **已文档修订；运行待测** | • `Phase 0` §1.3 将 `O1` 已证事实收窄为“本次发现未收到应答、手动单播建连成功”，`O2` 收窄为“本次可见路由未观察到外部公网跳点”，明确静默跳/隧道/回程未知及前缀白名单仅为准入政策；<br>• `ADR-001` 第 3.1 节同步明确“留域未知”政策边界。 | 待获准校内设备/网段实际采样。 |
| **C1** | `CancellationToken` 不替代 `tokio::select!` 取消安全 | **已文档修订** | • `AGENTS.md` §2.3 明确删除替代关系，规定 `select!` 分支要么调用真正取消安全的帧/缓冲封装保留部分进度，要么取消后立即关闭受影响流并丢弃半帧状态。 | 后续代码评审与 CI 审查门执行。 |
