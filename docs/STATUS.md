# GridYard-Next 仓库实时状态仪表盘（STATUS）

- **最后更新**：2026-12-13
- **当前阶段**：`Phase 0 — Pre-Implementation Gate`（文档基线 v1.2 已收口，等待 Phase 0 执行授权）
- **活跃单写入者**：`空闲（无活跃开发写入者）`
- **桌面宿主选择**：`Plan A = Tauri 2（待 P0-B1/2/3 实测；Linux 未过则 Pivot 至 Electron 并全套复验 P0-B-ALT）`
- **Web 门户决策**：`B1 选项 A`（默认自签 HTTPS + 完整 DER SHA-256 核验 + 6 位 PIN；可选红字警示 HTTP 默认关闭）

## 1. 当前有效授权与锁定边界

- **已就绪待执行（需用户按批派发）**：`P0-A`（校园实网摸底）、`P0-B`（三端最小宿主空壳 + 真实浏览器门 + 许可扫描）、`P0-C`（`P0-M1`/`M2`/`M3a`/`M3b` 百行微原型）。
- **明确锁定（禁止提前实施）**：`docs/specs/`（Batch 2 冻结规格未解锁）、Phase 1 全量业务代码。

## 2. Phase 0 门禁进度看板

| 门禁 | 范围 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| `P0-A` | 校园 6 场景实网拓扑摸底（NET-01～06） | `NotRun` | 待用户/实验室设备实测 |
| `P0-B1` | Linux Tauri 2（X11+Wayland IME/ksni/拖拽/包） | `NotRun` | |
| `P0-B2` | Windows Tauri 2（WebView2/IME/托盘/拖拽/包） | `NotRun` | |
| `P0-B3` | macOS Tauri 2（WKWebView/本地网络权限/Universal） | `NotRun` | |
| `P0-B-ALT` | Electron 等效三端复验（仅 Pivot 时启用） | `NotRun` | |
| `P0-B4` | 真实手机/桌面浏览器 HTTPS 完整指纹 + PIN 门 | `NotRun` | |
| `P0-B5` | `cargo-deny` + npm 许可基线扫描 | `NotRun` | |
| `P0-M1` | `rustls 0.23` RPK + `yamux` 并发调度与 ≤500ms 汇合 | `NotRun` | |
| `P0-M2a/b/c` | 三端 `fs_atomic` 哨兵/空白抢建（含外部进程）与不支持FS | `NotRun` | |
| `P0-M3a` | `axum` HTTPS 3 GB 流式上传（RSS≤64MiB，断连≤500ms清理） | `NotRun` | |
| `P0-M3b` | 原生 P2P 3 GB 独立块压缩续传与源变更拒绝 | `NotRun` | |

## 3. 核心基线文档版本与 SHA-256

| 文档 | 版本 | SHA-256（提交前核对值） |
| :--- | :--- | :--- |
| [AGENTS.md](../AGENTS.md) | v1.2 | `b8fb16710042d9449305b377c6338e6cc56afcfbc38bf843d3298185d32f7353` |
| [docs/adr/ADR-001-architecture.md](adr/ADR-001-architecture.md) | v1.2 | `79239c438d7aa5525b7895d2ba5c8ff7ae46270f6531f6c6f4d71decacecf146` |
| [docs/phase0/phase0-verification-and-survey.md](phase0/phase0-verification-and-survey.md) | v1.2 | `03ef264b4d1e39e90ce11a3c93c541ddfdf9fd27f5fa1e6d5dcc828bccd7a024` |
| [docs/reviews/B1-B6-closure-matrix.md](reviews/B1-B6-closure-matrix.md) | v1.2 | `218e638aad5b33cd716684cf79d582856ad57100c7c18b54a4460bd8694a0996` |
| [tests/e2e-oracle/README.md](../tests/e2e-oracle/README.md) | v1.2 | `5609c9804f6f7901cc6e63aa3deb18717c1e8138d6a665a6ff1d5906518b4a75` |
| [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) | v1.1 | `ef5348c6b6e0934191c659f8a7a90ed50d656a9e71988c06e0d84f10e71553ce` |

## 4. 会话交接与更新规则

1. 新会话开始时**必须先读本文件**；若涉及正在进行中的模块，同时读取 `docs/handoffs/` 最新交接。
2. 完成一轮工作、切换任务或停止前：**先将原始日志/交接文档写入 `docs/phase0/results/` 与 `docs/handoffs/`**，再在本文件更新对应门禁状态（仅限 `Pass`/`Pivot`/`Fail`/`Blocked`/`NotRun`）、写入者占用与下一跳入口。
