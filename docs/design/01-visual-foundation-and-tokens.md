# 01 — 视觉基础与 Design Tokens 规范

- **文档版本**：v1.0.0（对应任务卡 `T-006`、`docs/design/tokens.json`、`docs/design/tokens.css`）
- **生效范围**：`GridYard-Next` 全端统一视觉底座（Tauri 2 桌面客户端 Win/Linux/macOS + 内置局域网免安装 Web 门户）
- **依据来源**：Apple HIG（`color.md`、`typography.md`、`materials.md`、`liquid-glass.md`、`dark-mode.md`、`accessibility.md`）、`apple-design`、`design-system`、以及仓库决策 `DEC-004` / `DEC-016`

> 本文档中所有色值、对比度、字号、圆角、阴影、材质参数与动效时长均与 [tokens.json](tokens.json) 和 [tokens.css](tokens.css) 保持严格 1:1 对应；标注“Apple 规则”者来自上述 HIG 文档，标注“本仓计算/建议”者为 GridYard-Next 工程化取值。

---

## 1. 品牌气质与审美定位

`GridYard-Next` 是一款面向校园多网段环境的**本地优先、零外网依赖、可验证安全**的文件传输与通信工具。视觉定位介于 macOS Finder、AirDrop 与 Keychain Access 之间：

- **专业与冷静**：采用冷中性板岩灰（Slate）画布与单一精密蓝色强调（`--gy-accent-primary`），让文件列表、传输进度、连接路径与指纹核验成为绝对主角。
- **克制与通透**：遵守 Apple HIG *Craft* 与 *Simplicity* 原则，杜绝大面积霓虹渐变、发光边框、无意义的卡片嵌套和“AI 仪表盘模板感”。
- **诚实与可信赖**：状态色遵循“一色一义”（`color.md › Best practices`），危险警告、中继受限与密码学指纹永远以高对比度、无省略、可辨识图标+文案三要素呈现，绝不靠视觉装饰掩盖风险。

---

## 2. 三层 Token 架构与命名规范

遵循 `design-system` 三层解耦模型，全部 CSS 自定义属性统一以 `--gy-` 为前缀：

```text
Layer 1: Primitive（原始色阶、4px 栅格、圆角、字体栈、字号、z-index、基础尺寸）
            └─ 颜色前缀 --gy-raw-*（业务 CSS 禁止直接引用）
            ↓
Layer 2: Semantic（明暗双套语义别名、材质层级、阴影、毛玻璃、五级路径状态）
            └─ --gy-bg-* / --gy-surface-* / --gy-border-* / --gy-text-* / --gy-accent-* / --gy-status-* / --gy-shadow-*
            ↓
Layer 3: Component（组件级语义契约，自动随明暗与高对比切换）
            └─ --gy-btn-* / --gy-card-* / --gy-badge-* / --gy-input-* / --gy-progress-* / --gy-pin-* / --gy-fp-* / --gy-sheet-* / --gy-focus-*
```

另设独立 **`motion` 命名空间**（与 `02-motion-and-interaction-spec.md` 完全对齐），统一声明 `--gy-dur-*` 与 `--gy-ease-*`。

### 2.1 `tokens.json` 与 `tokens.css` 双向契约

每条 JSON 叶子节点均显式携带：
- `cssVar`：对应的精确 CSS 变量名（例如 `--gy-accent-primary`）；
- `value`：解析后的真实色值/尺寸/时长（供自动化 WCAG 对比度脚本与设计工具读取）；
- `cssValue`：写入 `tokens.css` 的精确字面字符串（例如 `var(--gy-raw-blue-600)`，供 QA 脚本进行 100% 双向一致校验）；
- `ref`：指向下层 Token 的语义引用路径（Layer 2/3 必填）。

`tokens.css` 为纯自定义属性文件：不包含任何选择器样式规则、不含外部 URL、不含 `@import`，亦不声明 `transition` / `animation` / `@keyframes`。

### 2.2 五级连通路径状态色映射（严格对齐 `DEC-004` 与 `DEC-016`）

> 注意：旧文档草案曾有下标偏移表述，本视觉体系以仓库权威决策表 `DEC-004` 为准。

| Token 族 | 对应 `DEC-004` 路径层级 | 色相气质 | 在线聊天权限（`DEC-016`） | 浅色实底 / 文字 | 暗色主色 / 实底文字 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `--gy-status-direct*` | **Tier 0**：双栈竞争直连 | 克制翠绿青 | 允许（Direct） | `#0E6B4E` / `#0E6B4E` | `#47D4A3` / `#071A13` |
| `--gy-status-holepunch*` | **Tier 1**：`DCUtR` 有界打洞直连 | 沉稳靛蓝 | 允许（Direct） | `#3B42B8` / `#3B42B8` | `#9AA4FF` / `#0E1024` |
| `--gy-status-relay*` | **Tier 2**：临时 Peer Relay 宿主 | 温润琥珀 | **禁用置灰** | `#965200` / `#8A4B00` | `#F5B84B` / `#1E1505` |
| `--gy-status-server-relay*` | **Tier 3**：`gridyard-server` TCP/WSS 443 | 警示暖橙 | **禁用置灰** | `#B03F0A` / `#A23808` | `#FF9461` / `#210E06` |
| `--gy-status-unknown*` | **Tier 4**：事实/未知分离诊断或不可达 | 中性冷灰 | 不可用 | `#505A6A` / `#4B5463` | `#A8B2C2` / `#0D1014` |
| `--gy-status-success*` | 成功 / 已可信 / 已保存 | 纯净正绿 | — | `#166A36` / `#166A36` | `#54DC84` / `#071A0E` |
| `--gy-status-warning*` | 警告 / 待核验 / 部分保留提示 | 沉着黄褐 | — | `#835600` / `#784E00` | `#F2C94C` / `#1C1705` |
| `--gy-status-danger*` | 危险 / 错配锁定 / HTTP 风险 / 失败 | 苹果绯红 | — | `#BC202E` / `#B01D2A` | `#FF858E` / `#21090C` |

每个状态族均提供 6 个变量：`--gy-status-<k>`、`-solid`、`-on-solid`、`-text`、`-soft`、`-border`，确保徽章、横幅、图标与实心按钮在浅/暗两套下均满足 ≥4.5:1。

---

## 3. 浅色 / 暗色极性转换与高对比度模式

1. **主题机制与优先级**：
   - 默认 `:root` 为浅色主题（避免纯白刺眼，底层画布采用 `#F4F5F7`，内容卡片为 `#FFFFFF`）。
   - 系统偏好暗色且用户未显式锁定浅色时，通过 `@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { ... } }` 自动切换。
   - 测试或实验室强制切换使用 `:root[data-theme="dark"]`（两处暗色声明块逐字一致，绝不漂移）。
   - 遵循 `dark-mode.md › Best practices`：**生产客户端默认跟随系统外观**，避免重复造“App 专属外观开关”（离线设计实验室顶栏切换仅用于验视双套 Token）。
2. **暗色不是简单反色**：
   - 采用柔和曜石墨层次（画布 `#0D0F12` → 侧边栏实底 `#13161B` → 抬升卡片 `#16191E` → 纯实表面 `#1B1F26` → 轨道/静音 `#232832`），避免刺眼纯黑 `#000000` 配纯白 `#FFFFFF`。
   - 暗色实心按钮与强调色重新校准亮度：主蓝按钮底色 `#0A6AD4` 配白字（`5.22:1`），文字态链接改用提亮蓝 `#75B7FF`（≥`7.28:1`）。提示：Apple 常见参考蓝 `#007aff` 配白字仅约 `4.02:1`，**禁止直接用于白字主按钮**（`tokens.md` 实算提醒）。
3. **高对比度模式**：
   - 同时响应 `@media (prefers-contrast: more)` 与 `:root[data-contrast="more"]`。
   - 触发后自动将所有毛玻璃层切换为不透明实底（`backdrop-filter: none`），将 `--gy-border-subtle` 提升至 `0.30` alpha、`--gy-border-strong` 提升至 `0.66–0.68` alpha。

---

## 4. 零外链本地字体栈与排版规范

### 4.1 中英混排字体栈（断外网自治）

严禁引用任何外部字体服务或打包未获许可的系统字体文件（`typography.md › Using system fonts`）：

- **无衬线 UI 栈（`--gy-font-sans`）**：
  ```css
  -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", "PingFang SC", "Hiragino Sans GB", "Segoe UI", "Microsoft YaHei UI", "Noto Sans CJK SC", "Noto Sans SC", system-ui, sans-serif
  ```
  **顺序说明**：将 `-apple-system, BlinkMacSystemFont` 置于 `"SF Pro Text"` 之前，是为了确保 macOS/iOS WKWebView 优先走系统动态字体句柄，保留自动光学字号（Dynamic Optical Sizing）与动态字距表；Linux/Windows 会平滑回退到 `"Segoe UI"` / `"Microsoft YaHei UI"` / `"Noto Sans CJK SC"`。
- **等宽数据栈（`--gy-font-mono`）**：
  ```css
  ui-monospace, "SF Mono", "JetBrains Mono", "Cascadia Mono", "Noto Sans Mono CJK SC", "Consolas", monospace
  ```

### 4.2 字号、字重、光学字距与行高

- 所有字号使用 `rem`（锚定根 `16px`），尊重用户系统缩放与浏览器字号调整（`typography.md › Supporting Dynamic Type`）。
- 桌面端默认正文 `13px`–`14px`（macOS HIG 桌面默认 `13pt` / 最小 `10pt`）；**移动 Web 门户正文与输入框一律 ≥ `16px`（`--gy-text-md`）**，防止 iOS Safari 聚焦自动缩放页面。
- **禁止在小字号使用 `Ultralight / Thin / Light`（100–300）字重**；最低仅使用 `--gy-weight-regular`（400）。
- **字距随字号反向调整**：大标题 `--gy-text-xl/2xl` 配合 `--gy-tracking-tight`（`-0.02em`），正文保持 `0em`，小徽章略微放宽至 `0.02em`。

### 4.3 `tabular-nums` 等宽数字与 64-hex 指纹排版

- 所有**传输速率（MB/s）、已传/总字节、剩余时间、PIN 60 秒倒计时与锁态文案（含绝对解锁时间）、行内百分比、错误计数与目录文件数**必须启用：
  ```css
  font-variant-numeric: tabular-nums lining-nums;
  ```
  避免数字跳动引发横向抖动。
- **DER SHA-256 64 位小写 hex 指纹**：
  - 严禁截断为前 8 位或中间省略号；指纹单元（`.fp-group`）与容器**严禁使用 `overflow: hidden` 静默裁切**，须使用 `flex-wrap: wrap; overflow-wrap: anywhere;` 保障 `390px` 窄屏、窄桌面及 200% 缩放下错配 `[≠]` 标记与全部 hex 字符零裁切、零横向溢出。
  - 使用 `--gy-font-mono` + `--gy-fp-font-size`（`0.8125rem` / `13px`）+ `--gy-tracking-mono`（`0.04em`）+ `--gy-fp-bg` 底色块。
  - 按 **4×4 分组**（每组 4 个 hex 字符，16 组共 64 位，桌面建议每行 4 组共 4 行或每行 8 组共 2 行，手机端每行 4 组共 4 行），组间距 `--gy-fp-group-gap`（`8px`），并支持一键复制完整无空格 64-hex 字符串。

---

## 5. Liquid Glass / 毛玻璃三级材质降级策略

### 5.1 两层纪律（严格遵循 Apple `liquid-glass.md`）

```text
┌──────────────────────────────────────────────────────────┐
│ Functional Layer（功能层）                                │
│ 顶栏、侧边栏、悬浮控制胶囊、Sheet/弹窗、Popover             │
│ → 允许使用 --gy-surface-glass* + --gy-backdrop-glass*     │
├──────────────────────────────────────────────────────────┤
│ Content Layer（内容层）                                   │
│ 应用底层画布、设备卡片、传输队列行、指纹框、诊断分区、表单    │
│ → 严禁使用毛玻璃！一律使用 --gy-bg-elevated / --gy-surface-solid │
└──────────────────────────────────────────────────────────┘
```

禁止“玻璃叠玻璃”（如毛玻璃弹窗内再套毛玻璃子卡片），以免破坏视觉层级并拖垮合成性能。

### 5.2 三级降级矩阵（`data-material` 属性契约）

| 层级 | 属性钩子 | 适用平台与条件 | 模糊/饱和度（静态） | 浅色玻璃底 / 侧边栏 | 暗色玻璃底 / 侧边栏 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Tier A（完整玻璃）** | 默认或 `data-material="glass"` | macOS WKWebView、原生支持 `backdrop-filter` 且 GPU 合成稳定 | `blur(20px) saturate(150%)`；强玻璃 `28px` | `rgba(255,255,255,0.74)` / `rgba(244,245,247,0.82)` | `rgba(28,32,39,0.78)` / `rgba(20,23,28,0.82)` |
| **Tier B（均衡降耗）** | `data-material="balanced"` | 通用桌面浏览器、Linux GPU 驱动正常但需降低大面积合成负载 | `blur(12px) saturate(125%)`；强玻璃 `16px` | `rgba(255,255,255,0.86)` / `rgba(244,245,247,0.90)` | `rgba(28,32,39,0.88)` / `rgba(20,23,28,0.90)` |
| **Tier C（纯实兜底）** | `data-material="solid"` 或 `prefers-reduced-transparency: reduce` | Linux 设置 `WEBKIT_DISABLE_DMABUF_RENDERER=1`、软件渲染/llvmpipe、低性能省电模式、无障碍“降低透明度” | `none`（`0px` / `100%`） | `#FFFFFF` / `#ECEEF2`（搭配 `--gy-border-subtle` 分层） | `#1C2027`（强 `#20252D`）/ `#13161B` |

### 5.3 环境探测与 WebKit 兼容说明

> **关键平台限制**：`@media (prefers-reduced-transparency: reduce)` 目前主要在 Chromium 内核生效，**macOS WKWebView 与 Linux WebKitGTK（Tauri 默认引擎）可能无法仅靠 CSS 媒体查询感知系统“降低透明度”设置**。因此桌面端未来必须由 Rust 宿主辅助注入 `data-material` 属性：

```ts
// Phase 1 apps/web-ui 推荐初始化逻辑（示意，不包含业务代码）
function resolveMaterialTier(hostHints: {
  disableDmabuf?: boolean;
  softwareRenderer?: boolean;
  reduceTransparency?: boolean;
  platform: "macos" | "linux" | "windows" | "web";
}): "glass" | "balanced" | "solid" {
  if (
    hostHints.disableDmabuf ||
    hostHints.softwareRenderer ||
    hostHints.reduceTransparency ||
    !CSS.supports("backdrop-filter", "blur(12px)")
  ) {
    return "solid";
  }
  return hostHints.platform === "macos" ? "glass" : "balanced";
}
```

此外，**`backdrop-filter` 模糊半径为静态属性，严禁在滚动或弹窗进退期间动画化 `blur()`**，否则在 WebKitGTK / 低端核显上会出现掉帧甚至白屏闪烁。

---

## 6. 同心圆角公式与 4px 基准间距栅格

### 6.1 同心圆角公式

嵌套圆角容器必须满足同心几何关系（`apple-hig-reviewer` 实践建议）：

$$r_{\text{inner}} = \max(r_{\text{outer}} - p, 0)$$

其中 \(r_{\text{outer}}\) 为外层圆角，\(p\) 为外层容器到内层子元素之间的实际内边距（padding）。常用嵌套组合均严格落在本仓 4px 栅格内：

| 外层容器 | 外圆角（Token） | 内边距 \(p\) | 内层元素圆角（Token） | 校验 |
| :--- | :--- | :--- | :--- | :--- |
| 模态 Sheet / 风险弹窗 | `20px`（`--gy-radius-xl`） | `24px`（`--gy-space-6`） | 按钮/输入框 `12px`（视觉和谐不顶角） | 大容器内控件独立留白 |
| 外层窗口卡片容器 | `24px`（`--gy-radius-2xl`） | `8px`（`--gy-space-2`） | 内部面板 `16px`（`--gy-radius-lg`） | `24 - 8 = 16` |
| 常规内容卡片 | `16px`（`--gy-radius-lg`） | `8px`（`--gy-space-2`） | 列表高亮行 `8px`（`--gy-radius-sm`） | `16 - 8 = 8` |
| 常规内容卡片 | `16px`（`--gy-radius-lg`） | `4px`（`--gy-space-1`） | 内嵌指示条 `12px`（`--gy-radius-md`） | `16 - 4 = 12` |
| 分段控件/胶囊容器 | `12px`（`--gy-radius-md`） | `4px`（`--gy-space-1`） | 选中滑块 `8px`（`--gy-radius-sm`） | `12 - 4 = 8` |
| 小型输入/指纹容器 | `12px`（`--gy-radius-md`） | `8px`（`--gy-space-2`） | 微型标签 `4px`（`--gy-radius-xs`） | `12 - 8 = 4` |

### 6.2 间距栅格（4px Base Grid）

全部内外边距、组件间距仅允许取用 `--gy-space-0` 至 `--gy-space-12`（`0, 2, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48px`）。其中 `--gy-space-11`（`44px`）专供移动端触控最小热区（`--gy-touch-min`）。

---

## 7. 动效命名契约与 `prefers-reduced-motion` 策略

顶层 `tokens.css` 统一使用 100% 跨引擎兼容的 `cubic-bezier(...)` 与时长 Token，与 `02-motion-and-interaction-spec.md` 一一对应：

- **时长**：`--gy-dur-instant: 100ms`、`--gy-dur-fast: 150ms`、`--gy-dur-normal: 240ms`、`--gy-dur-slow: 320ms`、`--gy-dur-sheet: 300ms`、`--gy-dur-countdown: 60000ms`、`--gy-dur-fade-reduced: 120ms`。
- **缓动**：`--gy-ease-standard`、`--gy-ease-out-quint`、`--gy-ease-in-out`、`--gy-ease-spring-snappy`、`--gy-ease-spring-gentle`、`--gy-ease-exit`（支持 `linear(...)` 的浏览器可在业务 CSS 内通过 `@supports (transition-timing-function: linear(0, 1))` 做渐进增强，具体弹簧采样值登记于 `tokens.json` 的 `motion.progressiveEnhancement`）。
- **减少动态效果降级**：
  - `@media (prefers-reduced-motion: reduce)` 与 `:root[data-reduced-motion="true"]` 将 `--gy-dur-instant/fast/normal/slow/sheet` 收缩为 `0.01ms`（瞬时完成，禁止位移/摇动/弹簧过冲）。
  - 保留 **`--gy-dur-fade-reduced: 120ms`**，用于低刺激的纯 `opacity` 淡入淡出状态反馈（遵循 Apple *reduced motion ≠ no feedback*）。
  - 强制保留 **`--gy-dur-countdown: 60000ms`**，因为 PIN 输错 5 次后的 60 秒锁定是**真实安全限流计时器**，绝不可随无障碍动效偏好被跳过或缩短。

---

## 8. 对比度实算汇总表（WCAG 2.1 sRGB 相对亮度）

以下数据由 Python 对 [tokens.json](tokens.json) 中 130 组关键前/背景对（含玻璃半透明与底层画布/静音底 alpha 合成后真实颜色）实算得出，全部通过（文字最低 **`4.71:1`** ≥ `4.5:1`，UI 边框/焦点环最低 **`3.36:1`** ≥ `3.0:1`）。完整明细见 `tokens.json` 的 `meta.contrastPairs`。

| 语义配对 | 浅色实测 | 暗色实测 | 目标下限 | 结论 |
| :--- | :---: | :---: | :---: | :---: |
| `text-primary` / `bg-canvas` | 16.93:1 | 17.57:1 | 4.5:1 | Pass |
| `text-primary` / `bg-elevated` | 18.47:1 | 16.13:1 | 4.5:1 | Pass |
| `text-primary` / `surface-glass` (over `canvas`) | 18.06:1 | 15.60:1 | 4.5:1 | Pass |
| `text-primary` / `bg-sidebar` (over `canvas`) | 16.93:1 | 16.67:1 | 4.5:1 | Pass |
| `text-secondary` / `bg-elevated` | 8.81:1 | 9.50:1 | 4.5:1 | Pass |
| `text-secondary` / `surface-glass` (over `muted`) | 8.49:1 | 8.63:1 | 4.5:1 | Pass |
| `text-tertiary` / `bg-elevated` | 6.36:1 | 6.60:1 | 4.5:1 | Pass |
| `text-tertiary` / `surface-muted` | 5.47:1 | 5.53:1 | 4.5:1 | Pass |
| `text-tertiary` / `surface-glass` (over `muted`) | 6.12:1 | 5.99:1 | 4.5:1 | Pass |
| `text-disabled` / `surface-muted` | **4.71:1** | 4.76:1 | 4.5:1 | Pass |
| `accent-on-primary` / `accent-primary` | 5.57:1 | 5.22:1 | 4.5:1 | Pass |
| `accent-text` / `accent-primary-soft` | 5.72:1 | 7.28:1 | 4.5:1 | Pass |
| `border-strong` / `surface-muted` (UI) | **3.36:1** | 4.29:1 | 3.0:1 | Pass |
| `border-focus` / `bg-elevated` (UI) | 5.80:1 | 7.73:1 | 3.0:1 | Pass |
| `status-direct-text` / `soft` (Tier 0) | 5.74:1 | 8.15:1 | 4.5:1 | Pass |
| `status-holepunch-text` / `soft` (Tier 1) | 6.86:1 | 7.05:1 | 4.5:1 | Pass |
| `status-relay-text` / `soft` (Tier 2) | 6.18:1 | 8.73:1 | 4.5:1 | Pass |
| `status-server-relay-text` / `soft` (Tier 3) | 5.89:1 | 7.34:1 | 4.5:1 | Pass |
| `status-success-text` / `soft` | 5.94:1 | 8.81:1 | 4.5:1 | Pass |
| `status-warning-text` / `soft` | 6.62:1 | 9.72:1 | 4.5:1 | Pass |
| `status-danger-text` / `soft` | 6.01:1 | 6.99:1 | 4.5:1 | Pass |
| `status-unknown-text` / `soft` (Tier 4) | 6.58:1 | 6.90:1 | 4.5:1 | Pass |
| Tier C 实底 `text-tertiary` / `sidebar`/`glass-strong` | ≥5.47:1 | ≥5.53:1 | 4.5:1 | Pass |

> 全部 8 个状态的 `-text` 对 `elevated`/`canvas`/`soft` 以及 `-on-solid` 对 `-solid` 均已在 `tokens.json` 中逐对验证通过（浅色 ≥5.74:1，暗色 ≥6.90:1）。

---

## 9. 图标规范（纯本地 SF 风格细线矢量）

- **来源铁律**：全部图标使用精简内联本地 SVG（`viewBox="0 0 24 24"`，`fill="none"`，`stroke="currentColor"`），**严禁使用外部图标库 CDN，严禁使用 Emoji 充当主 UI 图标**。
- **线条语言**：统一 `stroke-width="1.6"`（`16px` 小号可用 `1.75` 以保持像素清晰）、`stroke-linecap="round"`、`stroke-linejoin="round"`，视觉重量与相邻 `Regular/Medium` 文本协调。
- **光学尺寸档位**：
  - `16px`：状态徽章前缀、表格行操作；
  - `20px`：侧边栏导航项、工具栏图标按钮；
  - `24px`：空状态主图、弹窗风险标题图标、设备类别图标。
- **无障碍标注**：装饰性图标标注 `aria-hidden="true"`；纯图标按钮必须提供明确的 `aria-label` 或视觉隐藏标签。
