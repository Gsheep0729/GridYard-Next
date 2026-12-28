<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/design/brand/gridyard-dark.svg" />
    <img src="docs/design/brand/gridyard-light.svg" alt="GridYard-Next Logo" width="128" height="128" />
  </picture>

  <h1>GridYard-Next</h1>
  <p>面向校园网与局域网的离线优先高速大文件、目录与直连消息协作工具（纯 Rust 核心 + Tauri 2 + React 19 + 免安装 Web 门户）。</p>

  <p>
    <code>License: MIT OR Apache-2.0</code>
    &middot;
    <code>Platforms: Linux (Pilot) | Windows (Pending) | macOS (1.x)</code>
    &middot;
    <code>Rust 1.100+ · Tauri 2 · React 19</code>
    &middot;
    <code>Zero Public Control Plane</code>
  </p>
</div>

---

> **当前状态（2026-12-25）**：Wave 1 + Wave 2（B1–B18、5 入口 IA、门户清零、系统通知与定位目录）及 `T-023` 跨平台可移植性硬化均已合入或收敛中，可一键生成 `.deb`（单一 `zbus v5.19.0`）与独立 `gridyard-server`；外部实机与校园实网门禁（`P0-A`、`P0-B1` 余项、`P0-B2` Windows、`P0-B4` iOS Safari）以及 `Phase 2` 特性仍按诚实五态追踪，详见 [docs/STATUS.md](docs/STATUS.md)。

## 架构概览

```text
+-------------------------------------------------------------------+
|  apps/desktop-tauri (Tauri 2 极薄壳，仅提交 Intent / 渲染快照)     |
|    └── apps/web-ui (React 19 + zod@4 + tokens.css + esbuild)      |
+-------------------------------+-----------------------------------+
                                | 脱敏 JSON DTO（u64 十进制字符串）
                                v
+-------------------------------------------------------------------+
|  crates/gridyard-core (Tokio Actor 组合根，零 GUI / 零 MPL-2.0)    |
|   ├── gridyard-proto       纯协议 v2 帧、GYS2 流头、状态机与错误码  |
|   ├── gridyard-net         T0/T2/T4 连通、TLS 1.3 RPK、续传流水线  |
|   ├── gridyard-storage     SQLite WAL + trust_pins.json 物理隔离   |
|   ├── gridyard-fs-atomic   无覆盖原子落盘（唯一受审 unsafe 隔离区） |
|   └── gridyard-web-portal  内嵌 axum HTTPS/PIN 免安装手机互传门户   |
+-------------------------------------------------------------------+
                                | 可选盲中继 / 分区目录（客户端自动接线待 T3）
                                v
+-------------------------------------------------------------------+
|  crates/gridyard-server (独立无头二进制，零落盘 E2E 密文盲转发)     |
+-------------------------------------------------------------------+
```

## 核心特性与安全留域原则

- **严守零公网红线**：断外网纯内网可用，**零公网控制面、零 STUN/TURN、零外部 DNS、零遥测、零外链 CDN**。
- **端到端身份与信任隔离**：原生 P2P 采用 `TLS 1.3 RFC 7250` Ed25519 裸公钥（RPK）+ `yamux` 多路复用 + 6 位 SAS（`DEC-019`）；历史库（`rusqlite` bundled WAL/`FULL`）与 `trust_pins.json` 物理隔离并强制 OS 级进程单实例锁。
- **无覆盖原子落盘与可续传流水线**：`1 MiB` 块（`4096` 对齐）、两级 `blake3` 树状哈希、同 `session_id` 高代次断点续传（检测同大小同 `mtime_ns` 篡改即拒）、三端内核原语无覆盖发布（默认 fail-closed，兼容模式需显式开启并记意图日志）。
- **低内存免安装 Web 门户（`DEC-019`）**：默认本地自签 HTTPS（持久化私钥）+ 分级指纹展示（16+16 hex 已核验 / 未核验诚实标注，同时展示完整 64-hex）+ 一次性 6 位 PIN（错 5 次锁 60 s）+ `256-bit` Token；HTTP 兼容档默认关闭、须红字二次确认且限 10 分钟自动关闭。3 GiB 流式上传实测进程 RSS 增长仅 `+0.80 MiB`。
- **中继路径聊天约束（`DEC-016`）**：在线聊天仅限直连路径，经中继时由**端点侧**拒绝并提示 `ChatRelayForbidden`（服务端仅见密文不检查帧类型）。
- **Wave 1 + Wave 2 桌面与门户体验（`DEC-024`–`027`）**：5 入口左侧图标导航轨（`会话 / 群发与队列 / 文件管理 / 手机传文件 / 设置`）；自动发现与重扫（B1）、只输 IP 询问（B2）、常用设备持久化与 `GY1-` 离线连接名片（B3/B5/B10）、稳定监听端口（B13）、在线存在性轻刷新（B14）；历史分页/最近会话/未读水位（B4）、门户按需启停与偏好持久化（B7）、会话级临时中继宿主授权与 `GYR1-` 整串邀请（B9）、14 键封闭偏好（B11）、系统通知隐私脱敏（B15）、只定位不执行的文件管理器打开与接收目录打开（B16）、已收文件多维索引与仅删记录不删硬盘文件（B18）。前端门禁全仓 G1–G14 = `0`，测试 **`75/75`** 通过；Linux 桌面壳单一 `zbus v5.19.0`。

## 连通层级实现现状矩阵

| 层级 | 能力说明 | 当前状态 | 备注 |
| :--- | :--- | :--- | :--- |
| **`T0`** | 双栈直连（TCP + TLS 1.3 RPK + `yamux`，LAN 不压缩） | **已实现** | 核心与压测均已通过 |
| **`T1`** | `DCUtR` 协同打洞 + `quinn` QUIC 协议栈 | **规划中（`Phase 2`）** | 按 `DEC-017`/`DEC-018` 延后 |
| **`T2`** | 客户端一键【临时 Peer Relay 宿主】（一次性 HMAC 票据，`zstd` 1 级） | **已实现** | 端点侧执行 `DEC-016` 禁聊 |
| **`T3`** | 独立 `gridyard-server` 分区目录与盲中继（TCP / 外层 WSS 443） | **服务端 MVP 与桌面客户端接线已实现** | 服务端与 T3 端到端测试已通过；校园实网参数仍待 P0-A，WSS 客户端路径不在当前 DEC-029 范围 |
| **`T4` / `R3`** | 有界包速率物理观测与诊断报告 | **已实现** | 停止时诚实汇报已观测事实，不猜填根因 |

## 快速开始

从克隆到运行测试与打包 Linux `.deb`（完整依赖安装与离线缓存双路径详见 [docs/guides/dev-setup.md](docs/guides/dev-setup.md)）：

```bash
git clone git@github.com:Gsheep0729/GridYard-Next.git
cd GridYard-Next
cargo test --workspace                                   # 根核心 7 crate（无 GUI）
(cd apps/web-ui && npm ci && npm run build && npm test)  # 前端构建与测试（typecheck 另见 dev-setup.md）
./scripts/package_linux.sh                               # 生成统一 SBOM 与 Linux .deb（需预置 tsc 7.0.2）
```

> 说明：`apps/web-ui/package.json` 当前未内置 `typescript`，`scripts/typecheck.mjs` 会依次探测 `TSC_BIN`、预置 `target/phase0/tool-installs/typescript`、`apps/web-ui/node_modules/.bin/tsc` 与 `PATH` 中的 `tsc`；三端打包脚本与 GitHub Actions 矩阵详见 [docs/guides/build-and-packaging.md](docs/guides/build-and-packaging.md)。切换至 `platform/windows` 或 `platform/macos` 后，请先执行 `git merge main` 同步最新 Wave 1+2 与 `T-023` 跨平台修复。

## 仓库目录结构

```text
GridYard-Next/
├── AGENTS.md                        # 代理工程宪章与架构不变量
├── README.md
├── LICENSE-MIT / LICENSE-APACHE     # 原创源码 MIT OR Apache-2.0 双许可
├── THIRD_PARTY_NOTICES.md           # 第三方组件与随包合规声明
├── scripts/                         # 可复现构建、图标光栅化、统一 SBOM 与三端打包
│   ├── render_brand_icons.py
│   ├── generate_sbom.py
│   ├── build_server_release.sh
│   ├── package_linux.sh
│   ├── package_windows.ps1
│   └── package_macos.sh
├── .github/workflows/               # 三端原生 CI / Draft Release 矩阵（ci.yml / release.yml）
├── crates/                          # 无 UI 核心 Cargo Workspace（零 GUI / 零 MPL-2.0）
│   ├── gridyard-proto/              # 纯协议帧、GYS2 流头、状态机与错误码
│   ├── gridyard-fs-atomic/          # 跨平台原子无覆盖落盘（唯一受审 unsafe 隔离区）
│   ├── gridyard-storage/            # rusqlite(bundled WAL) + trust_pins.json + 单实例锁
│   ├── gridyard-net/                # T0/T2/T4 连通引擎、RPK、yamux 与续传流水线
│   ├── gridyard-web-portal/         # 内嵌 axum HTTPS/PIN 免安装 Web 门户
│   ├── gridyard-core/               # Tokio Actor 组合根与脱敏 DTO 契约层
│   └── gridyard-server/             # 独立无头协调目录与盲中继服务端 MVP
├── apps/
│   ├── web-ui/                      # React 19 桌面 UI + 零框架手机门户（zod / esbuild）
│   └── desktop-tauri/               # Tauri 2 独立桌面壳 workspace 与 .deb 组装脚本
├── tests/
│   └── e2e-oracle/                  # 独立黑盒验收与故障注入套件（只读禁改区）
└── docs/
    ├── guides/                      # 开发者上手、构建打包与服务端部署实战指南
    ├── design/                      # 统一视觉 Token、动效规范与官方品牌 SVG
    ├── specs/                       # 冻结 Batch 2 协议与安全规格（v1.3；02 保持 v1.1）
    ├── adr/                         # 架构总方案 ADR-001
    ├── decisions/                   # 需求基线、技术选型演进与决策登记总表
    ├── phase0/                      # Phase 0 验证清单与现场实机工具包 field-kit
    ├── tasks/                       # 任务卡驱动闭环（active / archive）
    └── handoffs/                    # 里程碑交接报告与收据索引
```

## 文档总导航

| 主题 | 文档 |
| :--- | :--- |
| 开发环境搭建与排障 | [docs/guides/dev-setup.md](docs/guides/dev-setup.md) |
| 构建、SBOM 与跨平台打包 | [docs/guides/build-and-packaging.md](docs/guides/build-and-packaging.md) |
| 发布、代码签名与 macOS 公证 | [docs/guides/release-signing.md](docs/guides/release-signing.md) |
| `gridyard-server` 无头部署 | [docs/guides/server-deployment.md](docs/guides/server-deployment.md) |
| 仓库实时状态仪表盘 | [docs/STATUS.md](docs/STATUS.md) |
| 决策登记总表（`DEC-001`–`027`） | [docs/decisions/DECISION-REGISTER.md](docs/decisions/DECISION-REGISTER.md) |
| 架构总方案（`ADR-001`） | [docs/adr/ADR-001-architecture.md](docs/adr/ADR-001-architecture.md) |
| 冻结规格索引（`v1.3`，`02` 为 `v1.1`） | [docs/specs/README.md](docs/specs/README.md) |
| 视觉与动效设计规范 | [docs/design/README.md](docs/design/README.md) |
| 现场实机验证工具包 | [docs/phase0/field-kit/README.md](docs/phase0/field-kit/README.md) |
| 独立黑盒验收边界 | [tests/e2e-oracle/README.md](tests/e2e-oracle/README.md) |
| 第三方许可与合规门禁 | [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) |

## 已知边界与路线图

- **待外部实机 / 校园实网闭环（GA 前）**：`P0-A`（校园 6 场景拓扑摸底 `NET-01..06`）、`P0-B1` 余项（Wayland / KDE / Dolphin 拖拽 / 干净机安装与 `fcitx5` 候选窗人工目视）、`P0-B2`（Windows 宿主构建与实测）、`P0-B4`（iOS Safari）。
- **`1.x` 跟进**：macOS（`P0-B3` 与 `BASE-005` `ENOTSUP` 验证）、桌面端自动接入 `gridyard-server` 协调目录（`T3`）。
- **`Phase 2` 规划**：`T1 DCUtR` 协同打洞、`quinn` QUIC、`mdns-sd` 组播发现、`keyring` 系统凭据库、`spake2` 配对升级。

## 参与贡献与许可证

- **贡献约定**：请遵循 [AGENTS.md](AGENTS.md) 中的净室重构（Clean-Room）、零公网红线、单写入者、`#![forbid(unsafe_code)]` 与独立验收区（`tests/e2e-oracle/`）只读纪律；变更线协议或决策须先在 [DECISION-REGISTER.md](docs/decisions/DECISION-REGISTER.md) 登记。
- **双许可证**：本项目自有原创源代码采用 **`MIT OR Apache-2.0`** 双重许可（见 [LICENSE-MIT](LICENSE-MIT) 与 [LICENSE-APACHE](LICENSE-APACHE)）；第三方依赖及系统动态库（如 `libwebkit2gtk-4.1`、`libayatana-appindicator3`）遵循各自上游条款，详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
