# GridYard-Next 决策登记总表（Decision Register）

- **文档版本**：v1.4
- **最后更新**：2026-12-19
- **维护边界**：所有需求口径、技术栈、安全配置、协议骨架或治理规则的变更，必须先在本表追加或修订编号并取得用户确认，再更新对应 ADR/规格文件；历史已决项通过 `Superseded by DEC-xxx` 保留追溯链，不静默覆盖历史结论。

---

## 一、已锁定核心决策（Locked Decisions）

| 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
| :--- | :--- | :--- | :--- | :--- |
| **DEC-001** | 仓库与重写方式 | 新建独立仓库 `GridYard-Next` 实施**净室重构（Clean-Room）**；旧 C++/Qt 仓仅作业务语义参考，禁止盲抄源码 | 彻底摆脱历史课程技术束缚与双语混编包袱，对齐清晰许可边界 | [AGENTS.md](../../AGENTS.md) |
| **DEC-002** | 目标平台与场景边界 | **Windows + Linux + macOS 全桌面一等公民** + **局域网免安装 Web 互传** + **全校园网局域网可达** | 手机/访客浏览器零安装即可与桌面互传；一期不单独维护原生移动端安装包 | [01-requirements-baseline-and-delta.md](01-requirements-baseline-and-delta.md) |
| **DEC-003** | 总体技术栈与逃生舱 | **无 UI Rust 核心/服务端 + TypeScript 共享前端 + Tauri 2 三端宿主**；若 Linux 宿主硬门失败，**Pivot 至 Electron 并全套复验 `P0-B-ALT`**（核心零重写） | 多语言多模型横向比对 + Agent 强反馈收益最大；桌面与 Web 共用一套 TS 前端 | [02-tech-stack-and-ap-traversal-decision-log.md](02-tech-stack-and-ap-traversal-decision-log.md) |
| **DEC-004** | 全校园 AP 穿透与留域路线 | **五级智能连通引擎**（Tier 0 双栈竞争 → Tier 1 `DCUtR` 有界打洞 → Tier 2 **一键临时 Peer Relay 宿主** → Tier 3 `gridyard-server` TCP/WSS 443 → Tier 4 事实/未知分离诊断） | **零公网控制面/STUN/中继/DNS/遥测**；不依附全局 TUN 虚拟网卡，支持无服务器部署场景 | [ADR-001-architecture.md](../adr/ADR-001-architecture.md) §3 |
| **DEC-005** | 原生 P2P 安全与协议 v2 | **TLS 1.3 RFC 7250 Ed25519 RPK 双向认证** + `yamux`（及可选 `quinn`）+ `blake3` 树状校验 + `TransferDoneAck` 四级确认 + 原文件偏移断点续传 + 独立块 `zstd` + 单调 `generation` | 解决旧版无强制加密、空摘要豁免、流控拥堵与迟到回调复活会话风险 | [ADR-001-architecture.md](../adr/ADR-001-architecture.md) §4–5 |
| **DEC-006** | Web 门户安全双配置 | 锁定 **B1 选项 A**：桌面端即互传终点；默认 **本地自签 HTTPS（`rcgen`+`rustls`）+ 完整 64-hex DER SHA-256 指纹核验 + 6 位 PIN（5 次错锁 60s 与轮换）+ `Host`/`Origin`/WS 严格校验**；HTTP 兼容模式默认关闭且须红字确认 | 兼容浏览器 Secure Context 与拒绝 MITM 降级；手机无原生证书指纹能力时不虚报已认证 | [B1-B6-closure-matrix.md](../reviews/B1-B6-closure-matrix.md) (`B1`, `R1`) |
| **DEC-007** | 跨平台无覆盖原子落盘 | 锁定 **B3**：OS 原生无覆盖原语隔离在 `gridyard-fs-atomic`（`renameat2` / `renamex_np` / `MoveFileExW(0)`），不支持时 **fail-closed 返回 `DiskPublishUnsupportedFs`** | 严禁覆写型 `std::fs::rename` 与应用层协作锁降级；防外部竞争进程撞写 | [B1-B6-closure-matrix.md](../reviews/B1-B6-closure-matrix.md) (`B3`, `R2`) |
| **DEC-008** | 数据隔离与落库/保留口径 | SQLite（`rusqlite` bundled WAL + FIFO Actor）与 `trust_pins.json`（严格四态）**物理隔离**；备份导出排除私钥与信任库；**成功才落库**；多文件失败**保留已完成文件，不整单回滚** | 历史库损坏不影响安全传输；防群发信息泄露与部分成功误回滚 | [01-requirements-baseline-and-delta.md](01-requirements-baseline-and-delta.md) |
| **DEC-009** | 开源许可与依赖门禁 | 锁定 **B4**：自有原创代码 **MIT OR Apache-2.0**；第三方依赖及 OS WebView / Chromium 运行时严守上游许可，发行前过 `cargo-deny`、npm 扫描与 SBOM | 终结旧仓许可声明矛盾，显式履行 WebKitGTK/LGPL 等上游合规义务 | [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) |
| **DEC-010** | 研发门禁与独立验收 | **Phase 0 全部签收先于 Phase 1 业务编码**；实现代理禁止修改 `tests/e2e-oracle/`；单写入者；诚实五态 `Pass / Pivot / Fail / Blocked / NotRun` | 防止 AI 编码代理先写后改口径或修改测试凑绿 | [AGENTS.md](../../AGENTS.md) §3 |
| **DEC-011** | Git 远程与推送方式 | 通过 SSH 远程 `origin`（`git@github.com:Gsheep0729/GridYard-Next.git`）提交与推送 | 确立标准协作与版本沉淀路径 | [AGENTS.md](../../AGENTS.md) §3.5 |
| **DEC-012** | 本地决策分层与仓库卫生 | 宪章 `AGENTS.md` 保持精简路由，`docs/STATUS.md` 保持精简看板；全历程分析/选型/路线归档至 `docs/decisions/` 与 `docs/plan/ROADMAP.md`；**禁止海量中间预检收据或不可构建 WIP 直接提交到 `main`** | 避免新会话上下文爆炸与仓库体积膨胀 | [AGENTS.md](../../AGENTS.md) §1, §3.6–3.7 |
| **DEC-013** | 仓库历史瘦身、收据白名单与检查器去死锁 | 基于 `32c8b54` 交互式重写 `main` 历史，剥离 `86174f0` 的 150 个中间过程目录与 `0c04dd0` 不可构建 WIP；`.gitignore` 默认屏蔽 `docs/phase0/results/*`，仅显式追踪各门禁最终里程碑摘要 JSON 与交接引用日志；瘦身 `STATUS.md` 第 1 节；同步 `P0-SETUP.py` 至 `AGENTS.md` v1.4 SHA 并改为运行期 `HEAD`/分支不变校验 | 落实 `DEC-012` 仓库卫生纪律，恢复 `main` 全可构建基线，避免后续正常提交/建分支触发 `P0-SETUP.py` 误报 | [.gitignore](../../.gitignore) / [STATUS.md](../STATUS.md) |
| **DEC-014** | 上游 MPL-2.0 文件级弱传染依赖准入规则 | 批准未修改的上游 `MPL-2.0` 传递依赖 crate（当前为 Tauri 2 引入的 `cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`）纳入 `deny.toml` 允许清单；严禁修改其源码（若修改须按 MPL-2.0 公开对应文件），发行时在 `THIRD_PARTY_NOTICES.md` 与 SBOM 中完整保留版权与 MPL-2.0 声明；继续严禁 GPL/AGPL/LGPL 等强传染或未审许可 | `MPL-2.0` §3.3 允许未修改文件与 `MIT OR Apache-2.0` 作品组合分发而不传染自有代码，符合 `DEC-009`（B4）第三方合规基线 | [deny.toml](../phase0/workspace/prototypes/b5-license-baseline/deny.toml) / [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) |
| **DEC-015** | 任务卡驱动的多 Agent 闭环研发协议与 `docs/tasks/` 分层 | 新增 `docs/tasks/{README.md,active/,archive/}` 作为总架构师向执行代理派单的唯一权威源；每张活跃卡 `T-NNN-<slug>.md` 与 `docs/handoffs/T-NNN-handoff.md` 1:1 绑定；执行代理严禁修改任务卡正文且支持按卡断点续跑；总架构师制卡必附进度/作用简报与一句话启动口令，验收后归档至 `archive/` | 告别手工复制长提示词，实现派单边界可追溯、防改标准凑绿与长任务无缝接力 | [docs/tasks/README.md](../tasks/README.md) / [AGENTS.md](../../AGENTS.md) §3.8 |
| **DEC-016** | 在线聊天路径约束（关闭 `OPEN-01`） | Phase 1 与开发验证期在线聊天**严格限定仅局域网/P2P 直连（Direct）**，**禁止经中继转发在线聊天消息**（中继通道收到聊天帧 fail-closed 拒收并返回显式错误）；若未来在 Phase 2 重新评估开放，必须同时满足“UI 强显式路径标识 + 默认关闭独立策略开关 + 升级决策审批” | 确保开发与测试阶段 100% 辨识直连与中继转发路径，防止路径混淆影响排障与真实局域网连通性验证 | [01-requirements-baseline-and-delta.md](01-requirements-baseline-and-delta.md) / [ADR-001-architecture.md](../adr/ADR-001-architecture.md) |

---

## 二、待用户裁决或待实测闭环事项（Open / Pending Decisions）

| 编号 | 待决事项 | 当前状态 | 冲突点 / 阻塞条件 | 后续触发动作 |
| :--- | :--- | :--- | :--- | :--- |
| **OPEN-01** | **无线隔离网段下在线聊天是否允许经 E2E 加密中继** | `已闭环（见 DEC-016）` | 旧基线主张“聊天仅直连”；全校园跨隔离目标曾探讨加密中继 | 2026-12-19 用户明确拍板：开发与 Phase 1 阶段禁止在线聊天走中继，确保直连与中继路径边界清晰可观测 |
| **OPEN-02** | **桌面宿主最终定型（Tauri 2 vs Electron）** | `待 P0-B1/B2/B3 实测` | Linux WebKitGTK 在中文 IME、托盘 `ksni` 与原生拖放体验未实机过门 | `P0-B1` 通过则锁定 Tauri 2；任一硬门不通过即 Pivot Electron 并跑 `P0-B-ALT` |
| **OPEN-03** | **校园实网拓扑摸底结论与默认连通策略** | `待 P0-A 实测` | 尚缺真实校园网 6 场景（NET-01~06）ACL、IPv6 可达性与 AP 隔离实测数据 | 用户/实验室环境采样后确定默认端口优先级与服务部署建议 |
| **OPEN-04** | **存量过程收据清理与 `main` WIP 修复策略** | `已闭环（见 DEC-013）` | `86174f0` 已将 150 个中间目录（4,403 文件）提交入 Git；`0c04dd0` 将不可构建的 M3a WIP 推上 `main` | 2026-12-15 已按 `DEC-013` 完成 `.gitignore` 封口、`STATUS.md` 瘦身、`P0-SETUP.py` 去死锁及基于 `32c8b54` 的 `main` 历史重建与强推 |
