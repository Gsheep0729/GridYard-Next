# 任务卡 T-006（主控 + 同模型子智能体 4 阶段）：Apple 级统一 UI / 动效规范与离线交互实验室

- **任务编号**：`T-006`（主控 + 同模型 `Model: "inherit"` 多阶段流水线）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t006-apple-ui-motion-spec-and-lab`
- **对应交接路径**：`docs/handoffs/T-006-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（调用已全局安装至 `~/.gemini/config/skills/` 的顶级 Apple UI / 动效 / Design System Skills，建立 GridYard-Next 未来全端统一的视觉与动效规范，并在纯离线独立实验室原型中跑通实测）**：
  1. **阶段 1（3 并行规范制定子智能体 → `docs/design/`）**：制定可机器校验的 **3 层 Design Tokens（`tokens.json` + `tokens.css`）**、**视觉基础与材质规范**（Apple HIG、Liquid Glass 分级降级、Light/Dark、中英混排字体、`tabular-nums`、WCAG AA ≥4.5:1）、**物理动效与微交互规范**（弹簧/缓动、合成层属性白名单、可中断手势、`prefers-reduced-motion: reduce`）、以及 **6 大核心界面与安全/诚实状态 UX 规范**（`Tier 0–4` 徽章、`DEC-016` 中继聊天置灰、64-hex DER SHA-256 指纹不可省略、HTTP 兼容红字警告不可绕过、R3 事实/未知分离、fcitx5/IBus IME 防误发）。
  2. **阶段 2（2 并行实现子智能体 → 零依赖离线原型实验室 + 自动化质检器）**：在 `docs/phase0/workspace/prototypes/ui-design-system-lab/` 构建零外部 npm 依赖、零 CDN/外链、纯 TypeScript（`strict: true` + `noUncheckedIndexedAccess: true`）+ 原生 CSS/HTML 交互实验室；同步编写纯标准库 `docs/phase0/workspace/checks/verify_ui_design_system.py`（Token 双向一致、WCAG 对比度、合成层属性白名单、`reduced-motion`、零外链、`tsc --noEmit`、headless Chrome/Firefox DOM/溢出/控制台零错 + 截图采样 + `--self-test`）。
  3. **阶段 3（主控独占串行集成验收）**：对齐 `tokens.css`、运行 `py_compile`、`verify_ui_design_system.py --self-test` 及实跑采样、`verify_phase0_prototypes.py --json`（确认仍 `exit 0`）、`P0-SETUP --safety-only`（18/18 归档）与 5 个 `field-kit` 自检。
  4. **阶段 4（独立只读 `Design-Auditor` + 可选纯文本视觉子智能体审阅 → 硬门停机交接）**：用 `apple-hig-reviewer` 与 `emil-design-eng` 做独立设计/无障碍/安全 UX 审查与禁区核验（最多 2 轮收敛），写 `docs/handoffs/T-006-handoff.md` 并更新 `docs/STATUS.md` 后停手汇报。
- **对全局的作用**：锁定未来桌面 Tauri 2 与局域网免安装 Web 门户**唯一统一**的 Apple 级 UI/动效语言（告别后续各页面各自发挥或“AI 模板感”），同时 100% 不破坏已全绿的 Phase 0 软件原型与 6 份核心基线文档，也不越权解锁 `docs/specs/` 或进入 Phase 1。

---

## 2. 已安装全局 Skills、模型一致性与安全红线

1. **必须按职责激活并阅读的全局 Skills（位于 `~/.gemini/config/skills/`）**：
   - `apple-design`（Apple 界面工艺与物理动效 Web 翻译）
   - `apple-hig-reviewer`（Apple HIG 跨平台审查官，含 `references/hig/*.md` 136 份离线文档：`color`/`typography`/`materials`/`liquid-glass`/`dark-mode`/`motion`/`drag-and-drop`/`notifications`/`progress-indicators`/`sidebars`/`windows`/`accessibility`）
   - `animate`（含 `RECIPES.md`）、`choreograph`（含 `RECIPES.md`）、`animation-performance`、`gestures`、`emil-design-eng`
   - `design-system`（三层 Token 架构：`references/{token-architecture,primitive-tokens,semantic-tokens,component-tokens,component-specs,states-and-variants}.md`）
   - `frontend-design`（高质量辨识度与排版）
2. **分支与禁提交红线**：仅主控开局从 `main` 创建并切换到 `feat/t006-apple-ui-motion-spec-and-lab`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
3. **模型一致性铁律（强制）**：主控派发的**每一个**子智能体（Stage 1/2/4 与任何返工/视觉子智能体）**必须使用与主控完全相同的模型（`Model: "inherit"`，严禁降级为 `flash` / `flash_lite`）**；最终交接报告须列出全部子智能体实际模型配置。
4. **长会话上下文与截图卫生（强制）**：主控与 `Design-Auditor` **不要在主会话直接读取 PNG 截图**（防止上下文膨胀与缓存失效）；如需目视复核 `target/phase0/t006-runs/screenshots/*.png`，单独派发一个短生命周期 `Visual-Critic` 子智能体（`Model: "inherit"`）读图并仅返回**纯文本**审阅清单（问题、像素/间距、具体 CSS 修改建议）。
5. **零外链与零新依赖铁律**：严禁引入任何 npm 包或修改 `docs/phase0/workspace/frontend/package*.json`；严禁 Google Fonts CDN、外部图片/图标 URL；严禁动 `target/phase0/serial.lock` 并发调 `P0-SETUP.py` / `run_gate.py`（仅主控 Stage 3 串行调用）。
6. **Phase 0 绝对停止门**：严禁触碰 `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、6 份核心基线文档、`m1..m8`/`m3a`/`m3b`/`b1`/`p0-a`、`deny.toml`、`field-kit/`、既有检查脚本与旧仓。

---

## 3. 精简必读指针（按角色按需加载，勿全仓塞入上下文）

- **主控**：`AGENTS.md`（v1.5）、`docs/STATUS.md`、本任务卡。
- **Stage 1A (`Design-Token-Architect`)**：`apple-design`、`apple-hig-reviewer`（`color`/`typography`/`materials`/`liquid-glass`/`dark-mode`）、`design-system`、`docs/decisions/01-requirements-baseline-and-delta.md`。
- **Stage 1B (`Motion-Choreographer`)**：`animate`、`choreograph`、`animation-performance`、`gestures`、`emil-design-eng`、`apple-hig-reviewer`（`motion`）。
- **Stage 1C (`UX-Security-Designer`)**：`apple-hig-reviewer`（`drag-and-drop`/`notifications`/`progress-indicators`/`sidebars`/`windows`/`accessibility`）、`frontend-design`、`docs/decisions/DECISION-REGISTER.md`（`DEC-004`/`DEC-006`/`DEC-016`）、`docs/phase0/workspace/prototypes/b1-tauri-linux/frontend/app.ts`（了解现有 IME 要求）。
- **Stage 2A (`UI-Lab-Builder`)**：`docs/design/` 全部产出、`docs/phase0/workspace/frontend/tsconfig.json`（对齐 `strict` + `noUncheckedIndexedAccess`）。
- **Stage 2B (`UI-QA-Checker-Author`)**：`docs/design/tokens.{json,css}`、`docs/phase0/workspace/checks/P0-B4.py`（仅参考本地 headless Chrome/Firefox 启动探测方式）。
- **Stage 4 (`Design-Auditor`)**：`apple-hig-reviewer`（`references/code-audit.md`）、`emil-design-eng`、本卡 §4/§6、`docs/STATUS.md` §3 SHA 表。

---

## 4. 严格分域白名单与只读禁区（Single-Writer 矩阵）

| 角色 | 唯一可写路径（严禁越界） |
| :--- | :--- |
| **主控（Coordinator）** | 建分支、`docs/handoffs/T-006-handoff.md`、`docs/STATUS.md`（仅顶部时间/写入者与 §1.3 交接索引） |
| **Stage 1A：`Design-Token-Architect`** | `docs/design/README.md`、`docs/design/01-visual-foundation-and-tokens.md`、`docs/design/tokens.json`、`docs/design/tokens.css` |
| **Stage 1B：`Motion-Choreographer`** | `docs/design/02-motion-and-interaction-spec.md` |
| **Stage 1C：`UX-Security-Designer`** | `docs/design/03-screens-and-security-ux-spec.md` |
| **Stage 2A：`UI-Lab-Builder`** | `docs/phase0/workspace/prototypes/ui-design-system-lab/`（`tsconfig.json`、`index.html`、`styles.css`、`src/*.ts`、`README.md`） |
| **Stage 2B：`UI-QA-Checker-Author`** | `docs/phase0/workspace/checks/verify_ui_design_system.py` |
| **Stage 4：`Design-Auditor` & `Visual-Critic`** | **严格只读（无写权限）** |

- **全员绝对只读禁区**：`crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、6 份核心基线文档、`docs/decisions/`、`docs/handoffs/{T-001..T-005,batch2-*}.md`、`docs/phase0/workspace/{tools,field-kit,frontend,p0-smoke}/`、既有 `docs/phase0/workspace/prototypes/{m1..m8,m3a,m3b,b1,b5,p0-a}/`、既有 `docs/phase0/workspace/checks/P0-*.py` 与 `verify_phase0_prototypes.py`、旧仓。

---

## 5. 四阶段执行流水线（全部子智能体 `Model: "inherit"`）

### 阶段 1：并行制定统一 UI 与动效规范（3 个子智能体）

1. **`Design-Token-Architect`**：
   - 在 `tokens.json` 定义 **3 层语义 Token**（`primitive` / `semantic.light` / `semantic.dark` / `component` + `motion` 预留命名空间与 `Motion-Choreographer` 对齐），并在 `tokens.css` 生成精确对应的 CSS 自定义属性（`:root` 浅色、`[data-theme="dark"]` 与 `@media (prefers-color-scheme: dark)` 暗色、清晰命名如 `--gy-bg-canvas`、`--gy-surface-glass`、`--gy-text-primary`、`--gy-accent-primary`、`--gy-status-direct`、`--gy-status-relay`、`--gy-status-danger`、`--gy-radius-*`、`--gy-space-*`、`--gy-ease-*`、`--gy-dur-*`）。
   - `01-visual-foundation-and-tokens.md` 必须明确：① 中英混排零外链本地字体栈（SF Pro / PingFang SC / Segoe UI / Noto Sans CJK / 系统等宽 `tabular-nums`）；② Liquid Glass / 毛玻璃**三级材质降级策略**（macOS/支持 `backdrop-filter` → 高质感半透明层；Linux `WEBKIT_DISABLE_DMABUF_RENDERER=1` / 低性能/省电 → 实色微层次兜底，绝不白屏或掉帧）；③ 同心圆角公式（`inner = max(outer - padding, 0)`）；④ 全部关键文本/背景对比度 ≥4.5:1。
   - `docs/design/README.md` 写明未来 `apps/web-ui` 接入方式与 6 条视觉/动效强制红线。
2. **`Motion-Choreographer`**：
   - 在 `02-motion-and-interaction-spec.md` 定义统一动效物理体系：
     - **与 `tokens.css` 对齐的命名契约**：`--gy-ease-standard`、`--gy-ease-out-quint`、`--gy-ease-spring-snappy`（CSS `linear(...)` 或近似 `cubic-bezier` + 降级）、`--gy-dur-instant/fast/normal/slow`（微反馈 `100–160ms`、面板转场 `220–300ms`、Modal/Sheet `260–340ms`）；
     - **合成层白名单铁律**：仅允许动画化 `transform`、`opacity`、`clip-path`（严禁动画化 `width`/`height`/`top`/`left`/`margin`/`padding`/`box-shadow`；进度条必须用 `transform: scaleX(...)` 而非改 `width`！）；
     - **可中断性与 60/120fps**：状态连点、取消、错误打断必须平滑衔接，禁止锁死 UI；
     - **完整 `prefers-reduced-motion: reduce` 降级矩阵**（禁位移动效/摇动/弹簧过冲，保留即时透明淡变与语义颜色反馈）；
     - **GridYard-Next 专属 8 组动效编排配方**：设备上线/离线雷达微入场、全局拖拽接收光晕、文件队列行增删、进度条 GPU 缩放平滑推进、PIN 错 5 次锁定水平微摇+倒计时环、指纹匹配✓/不匹配警示、Peer/Server Relay 切换提示、模态 Sheet 弹出与关闭。
3. **`UX-Security-Designer`**：
   - 在 `03-screens-and-security-ux-spec.md` 完整定义 6 大核心界面（桌面 `1280×800` + 手机 Web `390×844` 响应式）及安全诚实交互：
     1. **设备雷达与连接路径（`Tier 0–4`）**：清晰的直连（绿/蓝）/ 打洞 / Peer Relay（琥珀）/ Server Relay（橙）/ 诊断不可达（灰）徽章；**`DEC-016` 中继态聊天输入区明确置灰禁用并给出简洁原因文案**（“当前为中继路径，按开发期安全策略在线聊天仅限直连”）。
     2. **传输队列与部分失败保留**：单文件与 10 文件批量折叠视图，清晰展示“5 已保存 / 1 失败 / 4 未完成”（绝不暗示整批回滚！），支持“重试失败项/打开目录/取消”。
     3. **四态信任配对与指纹核验**：`Untrusted` / `Pending` / `Trusted` / `Revoked` + `MismatchLocked` 五种清晰视觉态；**完整 64 位小写 hex DER SHA-256 指纹分 4×4 等宽分组展示**（绝不截断为前 8 位！），复制与核对动作明晰。
     4. **局域网免安装 Web 门户**：手机端单手触控（热区 ≥44×44px）、6 位 PIN 分格输入（5 错锁定 60s 倒计时）、**HTTP 兼容档开启前不可绕过的红字风险弹窗**（须显式确认，披露非 Secure Context 与无防篡改加密）。
     5. **R3 诊断卡片**：严格分区显示 **“已观测事实”** vs **“未知（无法从本地判定）”**，绝不臆测根因。
     6. **设置、键盘与 IME 规范**：本地目录与存储/备份隔离说明（明示备份不含私钥与信任库）、`Tab`/`Esc`/`Enter`/`Shift+Enter` 焦点环与 **fcitx5/IBus 预编辑 `isComposing` 防误发**规范。

### 阶段 2：并行实现离线实验室与自动化 QA 脚本（2 个子智能体）

- **`UI-Lab-Builder`**：
  - 在 `docs/phase0/workspace/prototypes/ui-design-system-lab/` 实现零依赖、零外链、纯 TS 严格模式（`strict: true`、`noUncheckedIndexedAccess: true`、`noImplicitAny: true`，禁 `any`）的交互式设计实验室：
    - 直接引用 `../../../../design/tokens.css`（或同步复制并由 QA 脚本强校验 SHA 一致）；
    - 顶栏克制的苹果风控制胶囊：浅色/深色切换、`Reduced Motion` 开关、桌面/手机视口切换、以及 6 个视图 Tab（设备雷达 / 传输队列 / 信任配对 / Web 门户 / R3 诊断 / 设置与备份）+ 内置状态触发器（切换 Tier 0/2/3/4 验证 `DEC-016` 置灰、切换 Trust 4 态+错配锁、触发 PIN 错 5 次锁定摇动、触发 HTTP 兼容红字确认弹窗、模拟文件拖入光晕）。
    - **纯本地 SVG 图标（内联精简 SF 风格细线图标），零 Emoji 当主 UI 图标，零 AI 霓虹渐变堆砌**！
    - 使用离线 `tsc`（`target/phase0/tool-installs/typescript/`）编译通过（零错误；`dist/` 由 `.gitignore` 忽略，检查器现场构建）。
- **`UI-QA-Checker-Author`**：
  - 编写 `docs/phase0/workspace/checks/verify_ui_design_system.py`（纯 Python 3 标准库，safe under `python3 -I`）：
    1. 校验 `docs/design/tokens.json` 与 `tokens.css` 变量集合与值 100% 一致；
    2. 校验 Light/Dark 所有关键语义前景/背景对 WCAG 2.1 对比度 ≥4.5:1（大字/UI 边框 ≥3:1）；
    3. 扫描 `styles.css` 与 `tokens.css`：验证所有 `transition` / `transition-property` / `@keyframes` **仅动画化合成层安全属性**（禁止 `width`/`height`/`top`/`left`/`margin`/`padding`/`box-shadow`/`filter: blur` 动画），验证存在 `@media (prefers-reduced-motion: reduce)`；
    4. 扫描全部 HTML/CSS/TS/JS：验证 **0 条外部 `http://`/`https://` 资源引用**（无外链字体/CDN/脚本）；
    5. 调用本机离线 `tsc --noEmit` 验证 `ui-design-system-lab` 严格类型通过；
    6. 启动临时本地 `127.0.0.1:0` 静态服务，用本机已有 headless Chrome/Firefox 执行 DOM 冒烟 + 交互验证（切换 6 视图、Dark 模式、Reduced Motion、Tier 2 聊天禁用、`HTTP` 弹窗、Desktop `1280×800` 与 Mobile `390×844` 零横向溢出、零 console/page error），导出截图至 `target/phase0/t006-runs/screenshots/`（如 `desktop-light.png`、`desktop-dark.png`、`mobile-portal.png`、`trust-pin-lock.png`）与收据 `target/phase0/t006-runs/result.json`；
    7. 支持 `--self-test`：构造临时样本验证低对比度、非法 `transition: width`、外链 CDN、缺失 `reduced-motion`、Token 不一致 5 类错误均可准确触发 `Fail`（exit `20`）。

### 阶段 3：主控独占串行验收与零退化核验

1. 主控确认 `docs/design/tokens.css` 与 `ui-design-system-lab` 引用/同步一致；
2. 依次串行执行并记录退出码：
   - `python3 -m py_compile docs/phase0/workspace/checks/verify_ui_design_system.py`（exit `0`）
   - `python3 -I docs/phase0/workspace/checks/verify_ui_design_system.py --self-test`（exit `0`）
   - `python3 -I docs/phase0/workspace/checks/verify_ui_design_system.py --root "$PWD" --output-dir target/phase0/t006-runs`（`Pass / exit 0`）
   - `python3 -I docs/phase0/workspace/checks/verify_phase0_prototypes.py --root "$PWD" --json`（仍 `Pass / exit 0`，11/11 零退化）
   - `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir "$PWD/docs/phase0/results/<ts>-P0-SETUP-safety-t006"`（18/18 `Pass / exit 0`，跑完移入 `target/phase0/archive/`）
   - 5 个 `field-kit` 工具 `--self-test` / `--dry-run`（全 exit `0`）

### 阶段 4：独立只读审计（`Design-Auditor` + 短生命周期 `Visual-Critic`）→ 停手交接

1. `Visual-Critic`（`Model: "inherit"`，独立短会话）：读取 `target/phase0/t006-runs/screenshots/*.png`，**仅向主控返回纯文本审阅报告**（排版层级、苹果克制感、留白对齐、暗色通透度、手机触控、毛玻璃对比度、发现的具体瑕疵与像素建议）。
2. `Design-Auditor`（`Model: "inherit"`，严格只读）：对照 `apple-hig-reviewer` + `emil-design-eng` + `docs/STATUS.md` §3 SHA 表 + `T-006` §4 白名单核验：规范一致性、安全 UX 完整性（`DEC-016`/64-hex 指纹/HTTP 红字/R3 事实-未知）、WCAG 与合成层证据、零外链/零新依赖、禁区零触碰、零残留进程。
3. 若发现阻断瑕疵或明显视觉硬伤，主控派回对应责任 Worker 修复并复验（最多 2 轮收敛）；完成后写入 `docs/handoffs/T-006-handoff.md`（≤100 行）并更新 `docs/STATUS.md`（顶部写入者置`空闲`、§1.3 追加 `T-006` 与 `docs/design/README.md` 索引），**严禁 commit/push/merge，严禁进 Phase 1，停手汇报**。

---

## 6. 量化验收标准与诚实五态

- **`docs/design/` 5+1 份权威文件齐全**：`README.md`、`01-visual-foundation-and-tokens.md`、`02-motion-and-interaction-spec.md`、`03-screens-and-security-ux-spec.md`、`tokens.json`、`tokens.css`（全部中文清晰可读、零占位符）。
- **`verify_ui_design_system.py`（`--self-test` 与实跑均 `Pass / exit 0`）**：Token 双向一致、WCAG AA 对比度全 ≥4.5:1（大字/UI ≥3:1）、零非合成层动画属性、`prefers-reduced-motion` 完整存在、零外链/CDN、`tsc --noEmit` 零错误、headless 浏览器 6 视图 + Desktop/Mobile 零溢出零 console 错、截图已落盘 `target/phase0/t006-runs/screenshots/`。
- **`Visual-Critic` 与 `Design-Auditor`**：零阻断缺陷，全部子智能体 `Model: "inherit"` 已如实列明。
- **零退化与禁区保护**：`verify_phase0_prototypes.py --json` 仍 `exit 0`、`P0-SETUP --safety-only` 18/18 `Pass`、6 份核心基线 SHA-256 零变动、零残留后台进程。

---

## 7. 交接契约

1. 撰写 `docs/handoffs/T-006-handoff.md`（≤100 行）：分支名、全部子智能体 ID 与 `Model: "inherit"` 确认、`docs/design/` 索引、UI 实验室验证命令/退出码、WCAG/合成层/浏览器矩阵数据、`Visual-Critic` 纯文本结论摘要、截图路径与诚实未覆盖项（如真机 WebKitGTK/macOS WKWebView/Windows WebView2 毛玻璃与 120Hz 实帧率留待 Phase 1）。
2. 更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）与 §1.3 交接索引（严禁改 §2 门禁状态与 §3 SHA 表）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师查收。

---

## 8. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-006-handoff.md](../../handoffs/T-006-handoff.md)）。
- **独立核验**：
  - 全部 15 个子智能体均显式传 `Model: "inherit"`；主控与 `Design-Auditor*` 零读 PNG，仅短生命周期 `Visual-Critic*` 纯文本审图；
  - 6 份核心基线 SHA-256 零变动；`docs/design/` 5+1 份权威文件齐全，零外链/CDN（仅 `icons.ts:5` 标准 SVG 命名空间字面量），`ui-design-system-lab/` 零 `any`、零 `transition: all`、`dist/` 正确受 `.gitignore` 忽略；
  - `verify_ui_design_system.py` 6/6 `Pass / exit 0`（`:root` 311 / 暗色 81、130/130 WCAG 2.1、20 条 `transition` + 13 处 `@keyframes` 全合成层、Chrome 142 6 视图双视口零溢出 + Firefox 143 烟测 Pass），零残留进程。
- **下一步**：R2 留存的 `POLISH-1..3` / `MINOR-1..4`、可复用无框架 `ui-component-kit` + `node --test` 单测、Web 门户实时预览、`sync_design_tokens.py` 及 4 份 Batch 2 `spec-drafts`（仍不解锁 `docs/specs/`）已打包签发为 5 波次超长夜间任务卡 `T-007`。
