# T-026 全仓业务逻辑与 UI 深度重审与全面优化（执行单 #11）

- **状态**：已签发，待执行（只读任务卡：依 `AGENTS.md` §3.8，执行代理**严禁修改本文件正文**）
- **基线 / 分支**：从干净 `main`（含 `b6cf733` 及本任务卡提交）切出新特性分支 **`feat/t026-holistic-reform-audit-and-optimization`**
- **执行模式**：主控（Coordinator）+ 派发子智能体，**任意时刻并发严格 `≤ 3`**
- **交接输出**：`docs/handoffs/T-026-gpt63a-holistic-audit-and-optimization-handoff.md`

---

## 一、唯一目标与角色边界

你作为 **GridYard-Next 首席系统与体验优化主控（Coordinator）**，基于干净 `main` 切出新特性分支 **`feat/t026-holistic-reform-audit-and-optimization`**。

你的任务不是“为了改而改”，而是对照 **`docs/design/GRIDYARD_NEXT_REFORM_DECISION.md`（严格以末尾附录 C 最终定型裁决为准）**、**`docs/design/ai_slop.md`**、**`docs/design/PRODUCT.md`**、**`docs/design/DESIGN.md`** 与 **`docs/design/DESLOP_REVIEW.md`**，把整个项目（Rust 业务逻辑、桌面壳、前端 5 入口 UI/动效、内嵌手机门户、异常恢复链路）**重新做一次高标准端到端审视与全面打磨**，消灭一切残余的逻辑缝隙、交互别扭点、视觉粗糙感与代码隐患，在不破坏已冻结契约与三端 CI 基线的前提下把产品质感拉到发布级水准。

### 编排硬纪律（强制遵守）
1. **主控 + 子智能体模式，并发上限严格 `≤ 3`**：任何时刻同时运行中的子智能体不得超过 **3** 个；主控负责读核、决策、拆单、目录写隔离、集成门禁与终审收敛，不亲自陷入海量细枝末节。
2. **截图卫生**：**主控与非视觉子智能体严禁直接读取 `.png` 截图**；所有多模态视觉评审必须交由短生命周期视觉评审子智能体独立读图，仅返回纯文本问题清单（含文件/视图/严重级/具体改法）。
3. **写隔离纪律**：进入实施阶段时，严禁两个并行子智能体写入同一个文件或同一目录；所有依赖彼此的收尾（如 `--sync-portal`、全量测试、`.deb` 打包）由主控串行收敛。
4. **防回退铁律（必读）**：`GRIDYARD_NEXT_REFORM_DECISION.md` 正文早期写的是“4 入口 + 常规常展 64 位指纹”。**凡正文与附录 C（C.1–C.4）、`PRODUCT.md`、`DESIGN.md`、`prototype-final.html` 冲突处，一律以后者为准**：
   - 保持 **5 入口 56px 左侧图标导航轨**（`会话 / 群发与队列 / 文件管理 / 手机传文件 / 设置` + 底部主题切换）；
   - 保持 **会话左栏双子页签（`常用 / 附近`）** 与 **离线不锁死发送** 与 **未配对拖入待发**；
   - 保持 **常规视图 64 位指纹默认折叠、展开为 4×4 零截断**（仅身份不一致锁定弹窗与手机门户核对区默认展开）；
   - 保持 **手机门户默认关闭**、`B17`（桌面→手机下载）不做、`DEC-016` 1.0 中继端点侧禁聊运行时行为不变。
5. **Git 严禁越权**：**严禁执行 `git commit`、`git push`、`git merge`、`git rebase` 或切换/修改 `main`、`platform/*` 分支**；全部修改保留在特性分支工作树待总控验收。
6. **诚实五态**：所有结论严格区分 `Pass / Pivot / Fail / Blocked / NotRun`，不得虚报未测项。

---

## 二、最小必读文件白名单（先读这些，再按需下钻源码）

1. 治理与状态：`AGENTS.md`、`docs/STATUS.md`、`docs/handoffs/T-025-ci-3os-green-and-crossplatform-sweep-handoff.md`（了解最新 `main` 与跨平台 CI 基线）。
2. 产品与视觉权威契约：`docs/design/PRODUCT.md`、`docs/design/DESIGN.md`、`docs/design/DESLOP_REVIEW.md`、`docs/design/ai_slop.md`、`docs/design/GRIDYARD_NEXT_REFORM_DECISION.md`（重点读模块 1–5 与**附录 C 全文**）、`docs/design/prototypes/prototype-final.html`（结构参考）。
3. 实现与测试入口（由对应子智能体按分域精准读取，禁止盲扫无关大文件）：
   - Rust 核心与宿主：`crates/gridyard-{core,net,storage,web-portal}/src/`、`apps/desktop-tauri/src-tauri/src/`；
   - 前端与门户：`apps/web-ui/{shared,desktop,portal,tests}/`、`crates/gridyard-web-portal/src/pages.rs`、`crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`。

---

## 三、四阶段执行流程（严格按阶段收敛，全程 `≤ 3` 并发）

### Phase 1 — 三线并发只读深审（并发 = 3，零代码改动）
主控先确认当前仓库状态干净并切出特性分支 `feat/t026-holistic-reform-audit-and-optimization`（如当前已有三视口截图可复用，或先快速运行已有截图脚本拍出基线图至 `target/p1-meta/t026/before/`），随后**同时派发 3 个只读审计子智能体**（并发 = 3）：

1. **`Audit-BizLogic`（业务逻辑、状态机与用户旅程深审，只读）**
   - 对照 `GRIDYARD_NEXT_REFORM_DECISION.md`（含附录 C）与 `PRODUCT.md` 逐项走查当前 Rust + `state.ts` + `bridge.ts` + `main.tsx` 真实闭环：
     - **找人漏斗 L1–L5**：自动发现/重扫冷却与提示、只输 IP 单播询问、物理/虚拟网卡排序、`GY1-` 连接名片编解码与剪贴板自动感知、首次空状态双向引导；
     - **会话与传输流**：统一时间线（聊天+文件混排）、离线按需探测失败后的草稿保留与重试、未配对拖入待发全链、接收确认/进度/取消/断点续传、群发 12 选 10 信任前置拦截与部分失败恢复；
     - **文件管理 B18 + 偏好 B11 + 门户 B7 + 中继 B9 + 通知/定位 B15/B16**：分页/检索/筛选边界、失效记录清除零删盘、14 键偏好边界与门户运行禁改目录体验、中继宿主启停与 `GYR1-` 邀请流程、历史库只读降级与本地服务断开恢复。
   - 输出结构化问题清单（精确到 `file:line`、复现路径、严重级 `P0/P1/P2`、是否触碰冻结契约）。

2. **`Audit-VisualUX`（UI 质感、动效、排版与文案苛刻评审，只读 + 独立读图）**
   - 独立读取 `target/p1-meta/t026/before/` 三视口截图（桌面 `1280×800` 浅/深、`760×540` 窄窗、门户 `390×844`）并审阅 5 视图源码 + `styles.css` + `portal/`，以「顶级消费级桌面工具设计师 + 普通大学生小白」双重视角挑刺：
     - 查残余 AI Slop（多余副标题/解释词、重复边框/卡片嵌套、视觉重心分散、默认态多余徽章、文案不够自然口语化）；
     - 查布局排版与对齐（含 `T-025` 遗留的 2 项既有观察：`1280×800` 文件管理禁用提示横向距离过远、`settings` 数字输入框过宽与顶部路径等宽字体命中核实）、窄窗折叠/挤压、按钮视觉权重层次（主/次/幽灵/禁用区分）；
     - 查微交互与无障碍（hover/active/focus-visible 物理曲线、键盘导航、弹窗焦点陷阱、4 层 IME 拦截、`prefers-reduced-motion`、无布局抖动）。
   - 返回纯文本清单（精确到视图/CSS 选择器/严重级 `BLOCKING/MAJOR/MINOR`）。

3. **`Audit-SecurityPerf`（安全边界、并发可靠性与跨平台代码质量深审，只读）**
   - 审阅 `crates/gridyard-{core,net,storage,web-portal}` 与 `apps/desktop-tauri/src-tauri/src/`：
     - 检查异步取消安全（`tokio::select!`）、`TaskTracker` 有界汇合、代次防复活、无锁/无跨 `.await` 持锁；
     - 检查路径安全（含 Windows `\\?\` / UNC 与符号链接逃逸）、脱敏日志（零 PIN/Token/ticket/`GYR1-`/私钥/主目录泄漏）、`trust_pins.json` 隔离、门户头/鉴权/兼容档红线；
     - 检查跨平台兼容性（确保不破坏刚修绿的 Linux/Windows/macOS 3-OS CI，无 `unused-imports`、无 `clippy::unnecessary_box_pin`、无跨平台路径/CRLF 隐患）及代码冗余/坏味道。
   - 返回纯文本清单（精确到 `file:line` 与最小稳妥改法）。

### Phase 2 — 主控收敛优化蓝图（串行，写入检查点）
主控汇总三路报告后执行**严格分流**，并把筛选后的优化蓝图先记入 `docs/handoffs/T-026-gpt63a-holistic-audit-and-optimization-handoff.md`（阶段检查点）：
- **立即落地池（本单执行）**：所有 **零新依赖、零改冻结契约/红线、高收益、可确定性测试验证** 的 P0/P1 业务逻辑修复、交互顺手度提升、UI 视觉精修、动效/无障碍打磨与安全/性能加固；
- **暂缓建议池（只写文档不越界动手）**：凡涉及新增依赖、改 `docs/specs/*`、改 53 错误码、改 `core_dtos.*.json` 既有夹具、改 `DEC-016` 运行时、开 `B17`、或改 `03 §8` 互斥量锁定的项，一律归入交接单「待负责人拍板的架构级优化建议」，**绝不越界偷改**。

### Phase 3 — 分域并行实施（并发 ≤ 3，按目录严格隔离）
仅针对 Phase 2 批准落地池，按**互不重叠目录边界**派发最多 3 个写入子智能体（若某域无改动则跳过，减少无谓并发）：
1. **`Impl-Rust-CoreHost`**：仅写 `crates/gridyard-{core,net,storage,web-portal}/src/`（除 `web-portal/src/{index.html,panel.js,pages.rs}`）、`apps/desktop-tauri/src-tauri/src/` 与新增/更新 Rust 测试（严禁改 `core_e2e.rs`、`tests/e2e-oracle/`、`Cargo.{toml,lock}`）。
2. **`Impl-Desktop-UI`**：仅写 `apps/web-ui/desktop/**`、`apps/web-ui/shared/`（严禁改 `error_catalog.ts`、`vendor/*`）与 `apps/web-ui/tests/**`；强制保持 **5 视图每文件 `≤ 600` 行**、**全仓 G1–G14 = `0`**、**单主按钮**、**零硬编码裸像素/色值**。
3. **`Impl-Portal-UI`**（仅当门户确有高价值优化时派发）：仅写 `apps/web-ui/portal/{index.html,portal.ts,styles.css}`、`crates/gridyard-web-portal/src/pages.rs` 与 `crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`（保留「本地桌面端即本次 Web 互传终点」、完整 64-hex 核对与零「安全」红线；禁止手改 `crates/gridyard-web-portal/src/{index.html,panel.js}`）。

### Phase 4 — 主控集成验证 + 双轨终审（并发 = 2）+ `.deb` 复打冒烟 + 交接
1. **同步与全栈离线门禁**（`CARGO_HOME="$PWD/target/phase0/cargo-home"`，PATH 含 rustup stable 与 `target/phase0/tools/bin`）：
   - `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --sync-portal && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`（全仓 G1–G14 = `0`）；
   - 根 7 crate：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --offline -- -D warnings`、3 组 feature clippy（`gridyard-fs-atomic --features audit-guard`、`gridyard-net --features audit-guard`、`gridyard-web-portal --features test-util`）、`cargo test --workspace --offline`、`cargo-deny --offline --locked check licenses`、`cargo tree --offline --locked -e normal` 零 GUI；
   - 桌面壳（进入 `apps/desktop-tauri/src-tauri`）：`cargo fmt -- --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --offline`、`cargo tree --offline --locked -i zbus`（单一 `zbus v5.19.0`）、`cargo-deny --offline --locked check licenses`；
   - 脚本与基线：`python3 -I scripts/render_brand_icons.py --check && python3 -I scripts/render_brand_icons.py --self-test`、`python3 -I scripts/generate_sbom.py --self-test`、`P0-SETUP` 6/6 基线全匹配、如存在 `sync_design_tokens.py --check` 则一并验证 exit `0`。
2. **三视口复拍 + 双轨独立只读终审（并发 = 2）**：
   - 重拍全部三视口截图至 `target/p1-meta/t026/after/`（覆盖浅/深、`1280×800`、`760×540`、门户 `390×844` 及本次改动涉及的交互态）；
   - 并行派发 **`Final-Visual-Judge`**（独立读图，输出纯文本 `B/M/m`）与 **`Final-Code-Auditor`**（只读审查全部 `git diff` 确认红线零触碰、无新 `unwrap`/`expect`/`panic`/`unsafe`、无跨平台 CI 退化、无 Rust `1.101.0` `Box::pin` 冗余、无非 Linux 平台 `unused-imports`）。
   - **收敛硬标准**：若任一终审报 `BLOCKING` 或 `MAJOR`，必须立即修复并重跑门禁与复评，直至 **`0 BLOCKING / 0 MAJOR`**；新总结的视觉教训回写 `docs/design/DESIGN.md` §6 Anti-Patterns。
3. **Linux `.deb` 复打与隔离冒烟**：
   - `bash scripts/package_linux.sh`（零编译警告、`ldd` 0 缺失、4 图标与 4 合规文档 Pass、SBOM `licenses ok`）；
   - 隔离临时目录跑新二进制进程冒烟（`activate.sock 0o600`、`ipc/ 0o700`、二开 exit 0、`SIGTERM` 优雅退出、零残留进程、零秘密泄漏；勿触碰宿主机原有实例）。
4. **交接收尾**：
   - 定稿 `docs/handoffs/T-026-gpt63a-holistic-audit-and-optimization-handoff.md`（包含：Phase 1 发现统计 → Phase 2 取舍 → Phase 3 逐项改进对照表 → 全量命令收据 → `DESLOP_REVIEW` 自检回执 → 待负责人拍板的架构级建议）；
   - **仅更新 `docs/STATUS.md` 顶部与 §1.3**（严禁改动 §2/§3 表格与 SHA 基线）；
   - **严禁执行 `git commit` / `git push` / `git merge` / `git rebase`**。

---

## 四、允许修改的白名单与绝对红线

- **允许修改 / 新建**：
  - Rust：`crates/gridyard-{core,net,storage,web-portal}/`（`web-portal/src/{index.html,panel.js}` 仅经 `--sync-portal` 自动生成，**禁改 `core_e2e.rs` 与 `tests/fixtures/*`**）、`apps/desktop-tauri/src-tauri/src/**`。
  - 前端：`apps/web-ui/{desktop/**,shared/**,portal/**,tests/**}`（**禁改 `shared/error_catalog.ts`、`shared/vendor/*`、`package*.json`**）。
  - 文档：`docs/design/DESIGN.md`（仅 §6 Anti-Patterns 如有新总结）、`docs/STATUS.md`（仅顶部与 §1.3）、新建 `docs/handoffs/T-026-gpt63a-holistic-audit-and-optimization-handoff.md`。
- **绝对红线（严禁触碰）**：
  - `AGENTS.md`、`docs/decisions/DECISION-REGISTER.md`、`docs/specs/*`、`THIRD_PARTY_NOTICES.md`、`docs/phase0/workspace/checks/P0-SETUP.py`、`docs/tasks/active/T-026-holistic-reform-audit-and-optimization.md`（本任务卡正文）、`crates/gridyard-proto/*`、`crates/gridyard-core/tests/fixtures/*`、`crates/gridyard-core/tests/core_e2e.rs`、`tests/e2e-oracle/`、`apps/desktop-tauri/src-tauri/{Cargo.toml,Cargo.lock,deny.toml,capabilities/default.json}`、`apps/web-ui/{package.json,package-lock.json,shared/error_catalog.ts,shared/vendor/*}`、`docs/design/{PRODUCT.md,DESLOP_REVIEW.md,GRIDYARD_NEXT_REFORM_DECISION.md,tokens.*,brand/,prototypes/}`、`docs/STATUS.md` §2/§3、`.gitattributes`。
  - 严禁生产 `unwrap`/`expect`/`panic`、严禁 `gridyard-fs-atomic` 外新增 `unsafe`、严禁 B18 删硬盘文件、严禁放宽 G1–G14 正则、严禁违反附录 C（5 入口/指纹默认折叠/离线不锁死/门户默认关/无 B17/无 DEC-016 运行时变更）。
  - **严禁执行 `git commit` / `git push` / `git merge` / `git rebase` 或切换至 `main` / `platform/*`**。

---

## 五、确定性验证命令与固定 ≤15 行交接格式

收尾前实跑并确保全部退出码 `0`：红线 `git diff --stat` 为空；双仓 `fmt`/`clippy -D warnings`/3 组 feature clippy/`test`/`cargo-deny`/`zbus v5.19.0`/`ROOT_TREE_ZERO_GUI_OK`；前端 `typecheck` + `--check-portal` + `node --test`（全仓 G1–G14 = 0，5 视图 `≤ 600` 行）；`render_brand_icons.py --check/--self-test`、`generate_sbom.py --self-test`、`P0-SETUP` 6/6；`package_linux.sh` + 隔离冒烟；零残留进程。**禁止 commit/push/merge。**

**最终回复严格控制在以下 15 行以内：**
```text
[执行单 #11（T-026）汇报]
- 总体结论：<Pass / Pivot / Fail / Blocked / NotRun>
- 分支与文件卫生：feat/t026-holistic-reform-audit-and-optimization | 红线 diff=空 | 峰值并发=≤3 | 未 commit/push/merge
- Phase 1 三线深审：发现(Biz/Visual/Sec)=<N1/N2/N3> | 落地=<M> 项 | 暂缓待 DEC=<K> 项
- Phase 3 核心业务优化：<2-3 项最高价值 Rust/状态机/恢复链路改进摘要>
- Phase 3 视觉与交互优化：<2-3 项最高价值 UI/排版/微交互/门户改进摘要> | Views 最大行数=<N≤600>
- Phase 4 全栈门禁：root=<pass/fail> | desktop=<pass/fail> | zbus=<版本> | deny/SBOM=<状态> | web-ui=<pass/fail, G1–G14=0> | P0-SETUP 6/6=<状态>
- 双轨终审结论：Visual-Judge(截图<N>张)=<桌面 B/M/m | 门户 B/M/m> | Code-Auditor=<结论/跨平台隐患=0> | DESIGN §6 新增=<N>
- .deb 与隔离冒烟：size=<B> | SHA-256=<前12> | ldd=<链/缺> | 冒烟=<0o600/二开/SIGTERM/残留>
- 交接单路径：docs/handoffs/T-026-gpt63a-holistic-audit-and-optimization-handoff.md
- 未覆盖/Blocked/NotRun：<Win/macOS 实机、校园实网 P0-A、iOS Safari、dpkg -i、远端 CI 复跑>
- 需总控注意的异常或待拍板点：<含暂缓待 DEC 的架构级优化清单摘要>
```

---

## 总架构师验收评语（2026-12-26，已归档）

- **裁决**：`Accept & Merge`（特性提交 `6939b8c`，`--no-ff` 合入 `main @ 2234952`）。
- **独立复核收据**：红线 `diff` 为空、`P0-SETUP` 6/6 基线匹配、双仓 `fmt`/`clippy -D warnings` 全绿、根仓 606/606 零 GUI、桌面壳 20/20 单一 `zbus v5.19.0`、前端 130/130（全仓 G1–G14=0，5 视图 `≤486` 行）、双轨终审（59 图 0B/0M、代码 0B/0M/0m）、`.deb` `8,604,766 B` SHA `c7af3b419a9e` + 隔离冒烟通过。
- **留待拍板项**：审计 B16/V07（文件管理单文件转发/复制路径）、审计 B17（群发部分启动后按目标重试）、`DEC-016` GA 方案 A/B、`03 §8` Windows 固定互斥量 A/B 及 `T3` 客户端接线。
