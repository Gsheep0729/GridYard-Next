# GridYard-Next（鸽邮下一代全平台重构仓）

面向**整个校园网局域网**的高速大文件、目录与即时交流协作工具：**Windows + Linux + macOS 全桌面一等公民 + 局域网免安装 Web 互传**。

> **当前阶段**：**Phase 0（前置定型与实网摸底门禁）** —— 核心架构与宿主规范已按两轮独立查收收口（v1.2），当前状态见 [docs/STATUS.md](docs/STATUS.md)；在 Phase 0 实测全部签收与用户正式批复前，暂不启动 Phase 1 全量业务编码。

## 核心特性目标

- **零账号零配置上手**：同网段 UDP 广播双脉冲 + `mdns-sd` 组播双轨，≤1 秒自动互见。
- **全校园五级智能连通**：从双栈直连竞争（校内前缀策略 IPv6 + 多网卡 IPv4，TCP+TLS 1.3+`yamux` / QUIC）、`DCUtR` 协同打洞、**客户端一键【临时 Peer Relay 宿主】（有授权共同可达有线节点时解决 AP 隔离）**、独立 `gridyard-server`（TCP/WSS 443 分区目录），到诚实物理观测汇报，严守**断外网纯内网可用、数据与控制面不出校园域**。
- **3 GB 大文件工业级流水线**：`blake3` 树状并行校验、原文件偏移量断点续传、独立块 `zstd` 压缩、三端内核原语原子无覆盖落盘（绝不覆盖同名文件）、多文件部分保留与四级完成确认（`TransferDoneAck`）。
- **端到端安全与免安装 Web 互传**：原生 P2P 采用 TLS 1.3 RFC 7250 Ed25519 裸公钥认证 + 物理隔离的 `trust_pins.json`；局域网 Web 门户默认采用本地自签 HTTPS（`rcgen` + `rustls`）+ 完整指纹核验 + 一次性 6 位 PIN 扫码互传（另提供默认关闭、须红字确认的 HTTP 兼容选项）。

## 仓库目录结构

```text
GridYard-Next/
├── AGENTS.md                        # AI 执行与验收代理工程宪章（必读入口）
├── README.md
├── LICENSE-MIT / LICENSE-APACHE     # 原创代码 MIT OR Apache-2.0 双许可
├── THIRD_PARTY_NOTICES.md           # 第三方许可边界与 SBOM 合规门禁
├── docs/
│   ├── STATUS.md                    # 仓库实时状态仪表盘（新会话第一步必读）
│   ├── decisions/                   # 需求分析、技术选型全历程与决策登记总表
│   ├── plan/ROADMAP.md              # 分阶段研发路线与计划文档总导航
│   ├── handoffs/                    # 各轮执行/验收交接记录归档
│   ├── adr/ADR-001-architecture.md  # 技术架构总方案（v1.2，已闭合 B1–B6 与 R1–R3）
│   ├── phase0/                      # Phase 0 实网摸底与宿主/微原型验证清单及结果
│   ├── reviews/B1-B6-closure-matrix.md # 两轮红队查收问题逐项闭环对照表
│   └── specs/                       # Batch 2 冻结规格区（Phase 0 通过后解锁）
├── crates/
│   ├── gridyard-proto/              # 纯协议帧与状态机（无 I/O）
│   ├── gridyard-fs-atomic/          # 三端原子无覆盖落盘原语（唯一受审 unsafe 隔离区）
│   ├── gridyard-net/                # 五级智能连通引擎与传输抽象
│   ├── gridyard-storage/            # rusqlite(bundled WAL) + trust_pins.json + keyring
│   ├── gridyard-web-portal/         # 内嵌 axum 局域网免安装 Web 互传服务
│   ├── gridyard-core/               # Tokio Actor 组合根（零 UI 依赖）
│   └── gridyard-server/             # 独立校内协调目录与中继二进制
├── apps/
│   ├── web-ui/                      # TypeScript + React/Vue + Tailwind + Zod 共享前端
│   └── desktop-tauri/               # Tauri 2 三端桌面宿主（Linux/Win/macOS）
└── tests/
    └── e2e-oracle/                  # 独立黑盒故障注入验收套件（实现代理只读禁改）
```

## 文档索引

| 文档 | 用途 | 路径 |
| :--- | :--- | :--- |
| 实时状态仪表盘 | 当前阶段、门禁矩阵、单写入者与核心指纹 | [docs/STATUS.md](docs/STATUS.md) |
| 代理工程宪章 | 所有开发与验收代理必读红线与流程 | [AGENTS.md](AGENTS.md) |
| 决策登记总表 | 全部已锁定核心决策与待用户裁决事项 | [docs/decisions/DECISION-REGISTER.md](docs/decisions/DECISION-REGISTER.md) |
| 需求基线与差额 | 旧 SRS 继承不变量、解除约束与全校园增量 | [docs/decisions/01-requirements-baseline-and-delta.md](docs/decisions/01-requirements-baseline-and-delta.md) |
| 选型与穿透决策录 | 多语言横评、淘汰原因与 6 大 AP 穿透调研 | [docs/decisions/02-tech-stack-and-ap-traversal-decision-log.md](docs/decisions/02-tech-stack-and-ap-traversal-decision-log.md) |
| 研发路线总导航 | Phase 0 → Batch 2 → Phase 1~3 阶段计划 | [docs/plan/ROADMAP.md](docs/plan/ROADMAP.md) |
| 架构总方案 v1.2 | 五级连通、协议 v2 骨架、安全双配置与模块选型 | [docs/adr/ADR-001-architecture.md](docs/adr/ADR-001-architecture.md) |
| Phase 0 验证清单 v1.2 | 校园摸底、三端宿主验收、Electron 逃生与微原型 | [docs/phase0/phase0-verification-and-survey.md](docs/phase0/phase0-verification-and-survey.md) |
| 问题闭环对照 | 针对两轮独立查收意见的逐项修订证据 | [docs/reviews/B1-B6-closure-matrix.md](docs/reviews/B1-B6-closure-matrix.md) |
| 独立验收 Oracle | 黑盒验收边界与 10 项破坏性测试规则 | [tests/e2e-oracle/README.md](tests/e2e-oracle/README.md) |
| 第三方许可声明 | 原创许可与上游依赖合规门禁 | [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) |

## 许可证

本项目自有原创源代码采用 **MIT OR Apache-2.0** 双重许可（详见 [LICENSE-MIT](LICENSE-MIT) 与 [LICENSE-APACHE](LICENSE-APACHE)）；第三方组件与桌面 WebView 运行时受各自上游许可证约束，详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
