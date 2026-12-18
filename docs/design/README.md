# GridYard-Next 设计系统与动效规范（`docs/design/`）

> **权威地位**：本目录由 Phase 0 任务卡 `T-006` 建立，用于冻结 `GridYard-Next` 未来全端（**Tauri 2 桌面客户端** + **内置局域网免安装 Web 门户**）唯一统一的 Apple 级视觉、动效与安全交互语言。本目录仅定义规范与 Design Tokens，**不解锁 `docs/specs/` 线协议契约，也不代表已进入 Phase 1 业务编码**。

---

## 1. 文档导航

| 文件 | 角色与职责 | 机器校验 |
| :--- | :--- | :--- |
| [tokens.json](tokens.json) | 权威三层 Design Token 数据源（`primitive` → `semantic.light/dark` → `component` + `motion` + 130 组 WCAG 对比度元数据） | `verify_ui_design_system.py` 双向核验 |
| [tokens.css](tokens.css) | 精确镜像 `tokens.json` 的纯 CSS 自定义属性文件（含浅/暗、`data-material` 三级降级、高对比度与 `prefers-reduced-motion`） | 与 `tokens.json` 1:1 严格一致 |
| [01-visual-foundation-and-tokens.md](01-visual-foundation-and-tokens.md) | 品牌定位、三层 Token 架构、`DEC-004`/`DEC-016` 状态色映射、零外链字体栈、Liquid Glass 三级材质降级、同心圆角、对比度实算与 SVG 图标规范 | 与实算值一致 |
| [02-motion-and-interaction-spec.md](02-motion-and-interaction-spec.md) | 物理动效体系、合成层属性白名单、可中断性、`prefers-reduced-motion` 矩阵与 8 组 GridYard-Next 动效编排配方 | 合成层静态扫描 |
| [03-screens-and-security-ux-spec.md](03-screens-and-security-ux-spec.md) | 6 大核心界面（桌面 `1280×800` + 手机 `390×844`）线框与安全/诚实交互规范（`DEC-016`、64-hex 指纹、HTTP 红字弹窗、R3 事实/未知、IME 防误发） | 离线实验室交互验视 |

配套离线验证原型：`docs/phase0/workspace/prototypes/ui-design-system-lab/`（零外部依赖，直接消费本目录 `tokens.css`）。

---

## 2. 未来 `apps/web-ui` 接入指南

进入 Phase 1 并获用户开工批复后，桌面 Tauri 2 前端与局域网 Web 门户按以下方式接入本规范：

1. **最早引入 `tokens.css`**：在应用样式入口首行引入 `tokens.css`（构建产物直接内联，**不得**通过 CDN 或运行时外链加载）。
2. **宿主属性钩子（挂载于 `<html>` / `:root`）**：
   - `data-theme="light" | "dark"`：可选显式覆盖（生产默认不设置，交由 `@media (prefers-color-scheme: dark)` 跟随系统外观）。
   - `data-material="glass" | "balanced" | "solid"`：Tauri 宿主探测运行环境后注入。macOS 默认 `glass`；通用桌面/Linux GPU 正常默认 `balanced`；Linux `WEBKIT_DISABLE_DMABUF_RENDERER=1`、软件渲染或系统“降低透明度”强制 `solid`。
   - `data-contrast="more"`：宿主高对比辅助钩子（与 `@media (prefers-contrast: more)` 叠加生效）。
   - `data-reduced-motion="true"`：宿主/测试无障碍钩子（与 `@media (prefers-reduced-motion: reduce)` 等价）。
3. **语义与组件 Token 消费纪律**：
   - 业务组件样式**仅消费 Layer 2（`--gy-bg-*`、`--gy-surface-*`、`--gy-border-*`、`--gy-text-*`、`--gy-accent-*`、`--gy-status-*`、`--gy-shadow-*`）与 Layer 3（`--gy-btn-*`、`--gy-card-*` 等）及共享基础尺度（`--gy-space-*`、`--gy-radius-*`、`--gy-text-xs..2xl`、`--gy-dur-*`、`--gy-ease-*`）**。
   - **禁止**在业务 CSS 中直接写 `--gy-raw-*` 或裸 `#hex` / `rgba(...)` 颜色字面量。
4. **TypeScript 与边界约束**：遵守仓库宪章 `AGENTS.md §2.4`，启用 `strict: true` 与 `noUncheckedIndexedAccess: true`，禁用 `any`；前端只提交用户意图并渲染后端脱敏快照。

---

## 3. 六条视觉与动效强制红线

以下红线由自动化检查器与独立设计审计共同守卫，违反任一条即视为验收不通过（`Fail`）：

1. **禁止硬编码 Token 外视觉值**：业务组件不得绕过 `--gy-*` 语义/组件 Token 书写裸色值、自造字号/圆角体系或直接引用 `--gy-raw-*` 原始色阶。
2. **禁止任何外部网络资源**：HTML/CSS/TS/SVG 中**零 `http://`/`https://` 外部依赖**（无 Google Fonts、无远程 CDN 脚本/样式/图片/图标），严格捍卫“断外网纯内网自治”底线。
3. **禁止动画化非合成层属性**：过渡与关键帧**仅允许作用于 `transform`、`opacity`、`clip-path`**；严禁动画化 `width`、`height`、`top`、`left`、`margin`、`padding`、`box-shadow` 与 `filter: blur(...)`。进度条推进必须使用 `transform: scaleX(...)`。
4. **禁止玻璃滥用与跳过无障碍降级**：毛玻璃仅用于浮层功能层（顶栏、侧边栏、胶囊、Sheet/弹窗），严禁用于内容卡片或玻璃叠玻璃；必须支持 Tier C `solid` 实底兜底与 `prefers-reduced-motion: reduce`（收缩装饰时长但**严禁缩短 `--gy-dur-countdown: 60000ms` 安全锁定计时**）。
5. **禁止仅靠颜色传意或隐匿安全事实**：所有路径与状态必须同时提供**本地 SVG 图标 + 明确文字标签**；严格守住 **`DEC-016` 中继态聊天置灰禁用、64-hex DER SHA-256 指纹 4×4 完整展示不截断、HTTP 兼容模式红字警告不可绕过、R3 诊断“已观测事实 / 未知”严格分离**。
6. **禁止低对比度、小热区与 AI 霓虹模板感**：正文与状态文字对比度必须 ≥ `4.5:1`，核心交互边框与焦点环 ≥ `3.0:1`；移动端触控热区 ≥ `44×44px`、桌面端控件 ≥ `28×28px`；主 UI 图标一律使用本地精简细线 SVG，**零 Emoji 充当主 UI 图标，零霓虹紫蓝渐变堆砌**。
