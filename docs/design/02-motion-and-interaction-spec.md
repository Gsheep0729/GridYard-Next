# GridYard-Next 动效与微交互规范

> **文档状态**：Phase 0 设计规范基线（`T-006` Stage 1B 交付）
> **适用范围**：桌面端 Tauri 2 宿主（macOS WKWebView / Windows WebView2 / Linux WebKitGTK）与局域网免安装 Web 门户（Chrome / Firefox / Android Chrome / iOS Safari，含 `390×844` 移动端视口）
> **对齐源**：与 [tokens.json](./tokens.json)、[tokens.css](./tokens.css)、[01-visual-foundation-and-tokens.md](./01-visual-foundation-and-tokens.md) 及 [03-screens-and-security-ux-spec.md](./03-screens-and-security-ux-spec.md) 共享单一事实源（SSOT）。若 Stage 1A 最终落盘的 `tokens.{json,css}` 存在细微数值修订，以主控仲裁后的 `tokens.{json,css}` 为准。
> **核心铁律**：纯内网零外链、零额外动画库硬依赖、合成层白名单（仅 `transform` / `opacity` / 审慎 `clip-path`）、全程可中断、100% 支持 `prefers-reduced-motion: reduce`。

---

## 目录

1. [动效哲学与克制决策树](#1-动效哲学与克制决策树)
2. [Token 命名契约与物理缓动推导](#2-token-命名契约与物理缓动推导)
3. [合成层属性白名单铁律与渲染预算](#3-合成层属性白名单铁律与渲染预算)
4. [可中断性、手势物理与微交互规范](#4-可中断性手势物理与微交互规范)
5. [完整 Reduced Motion 与无障碍降级矩阵](#5-完整-reduced-motion-与无障碍降级矩阵)
6. [GridYard-Next 专属 8 组动效编排配方](#6-gridyard-next-专属-8-组动效编排配方)
7. [防反模式检查表与 60/120Hz 验证方案](#7-防反模式检查表与-60120hz-验证方案)
8. [参考来源与技能溯源](#8-参考来源与技能溯源)

---

## 1. 动效哲学与克制决策树

GridYard-Next 是面向高频局域网文件互传与安全诊断的**安静、精密、可信赖的工具型应用**，而非营销落地页。遵循 Apple HIG（`motion.md › Best practices`：“Add motion purposefully, supporting the experience without overshadowing it.”）与 Emil Kowalski 的动效工艺原则，每一段动画必须先通过两道硬门禁，才能进入选型与编码。

### 1.1 第一道门：频率判定（高频工具动作零等待感）

| 使用频率 | 典型 GridYard-Next 交互 | 决策 |
| :--- | :--- | :--- |
| **高频（100+ 次/天）及全部键盘驱动操作** | `Tab` 焦点切换、快捷键（`Esc`/`Enter`/`Cmd/Ctrl+K` 类动作）、中文 IME 预编辑（`isComposing`）、日志流/诊断条目滚动、高速传输中的数字刷新、队列滚动筛选 | **禁止动画（0ms）**。立即切换状态或使用静态高对比焦点环，绝不让用户等界面“演完”。 |
| **中高频（数十次/天）** | 按钮按压、列表行悬停、Tooltip 连续切换、路径胶囊微切换、Tab 指示器 | **极短微反馈（100–160ms）** 或无动画；连续触发时跳过延迟与过渡。 |
| **偶发（数次/天）** | 模态 Sheet、确认弹窗、全局拖入光晕、10 文件批次折叠/展开、设备上下线 | **标准编排（150–320ms）**；严格保持轻盈、快速、可中断。 |
| **罕见 / 安全警示 / 首次** | 首次配对指纹核验成功、PIN 错 5 次锁定警示、`MismatchLocked` 阻断提示 | **语义强化预算**；成功保持克制确认（无彩带撒花），安全阻断保持严肃冷静停顿。 |

> **关键原则**：**“键盘触发即无动画”是硬 disqualifier，不是主观审美选择。** 如果用户通过 `Shift+Tab`、快捷键或 `Enter` 频繁切换视图，任何入场位移都会制造拖泥带水感。

### 1.2 第二道门：单一合法目的

在写下任何 CSS/TS 动画前，必须能用以下 **6 个词之一** 命名其目的；若答不出，则禁止添加该动画：

1. **Feedback（操作确认）**：按压缩放、确认点击已被系统受理。
2. **Spatial consistency（空间一致）**：Popover 从触发器长出、Sheet 沿入场轴原路退场。
3. **State indication（状态指示）**：直连切中继胶囊变化、进度推进、锁定态倒计时。
4. **Preventing jarring change（避免跳变）**：队列行删除时兄弟项平滑补位、弹窗与遮罩柔和显隐。
5. **Explanation（说明演示）**：仅限首次引导说明（GridYard-Next 主工具界面原则上不使用）。
6. **Delight（情感点缀）**：严格限定于罕见时刻，且绝不能与安全告警混用。

### 1.3 工具选型阶梯（零额外 npm 依赖，最便宜够用原则）

自上而下匹配，命中即停，**禁止仅为淡入淡出或微反馈引入第三方动画库**：

| 需求场景 | 选用工具 | 执行线程与可中断性 |
| :--- | :--- | :--- |
| 悬停、按压、状态类切换、颜色/透明度/变换过渡 | **CSS `transition`** | 可硬件加速、原生可中断重定目标（retarget） |
| 挂载即入场（无额外 JS `mounted` 状态） | **CSS `@starting-style`**（老 WebKitGTK 降级为 `data-mounted` 属性触发 `transition`） | 合成层可加速 |
| 固定单次节奏、需在主线程繁忙时保持顺滑（如 PIN 锁定衰减摇动、完成态微扫光） | **CSS `@keyframes`**（严禁用于高频可打断组件如 Toast/开关） | 合成层可加速 |
| 需 JS 编程控制启停/取消/同步（如 FLIP 队列补位、手势后收尾） | **Web Animations API（`el.animate()`）** | 可硬件加速、`animation.cancel()` 可控 |
| 1:1 触控拖拽跟踪、释放速度延续与橡皮筋边界 | **Pointer Events + `el.style.transform` 直写 + 轻量阻尼/临界弹簧积分**（无需依赖外部框架） | Track 期零延迟跟手，Release 期基于实时位置/速度续接 |

---

## 2. Token 命名契约与物理缓动推导

本节与 `docs/design/tokens.json`、`docs/design/tokens.css` 严格对齐。所有业务组件 CSS 与 TS 动效**必须引用 `--gy-dur-*` 与 `--gy-ease-*` Token**，禁止在组件内散落手写魔法数（如 `237ms` 或随意编造的 `cubic-bezier(0.4, 0, 0.2, 1)`）。

### 2.1 时长 Token 契约

| Token 名称 | 标准值 | 分档定位 | 典型适用场景 |
| :--- | :--- | :--- | :--- |
| `--gy-dur-instant` | `100ms` | 微反馈（100–160ms） | 按钮 `:active` 按压缩放、悬停微反馈、快速错误态切换 |
| `--gy-dur-fast` | `150ms` | 微反馈（100–160ms） | 图标/徽章切换、Popover/下拉/Tooltip 入退场、Sheet/弹窗退场、拖拽光晕显隐 |
| `--gy-dur-normal` | `240ms` | 面板转场（220–300ms） | 设备雷达上下线入场、路径胶囊切换、`DEC-016` 聊天区退让置灰、Modal 内容入场、队列行 FLIP 补位 |
| `--gy-dur-slow` | `320ms` | Modal/Sheet（260–340ms） | 弹簧增强型大尺寸移动/重定位、完成态微扫光、复杂确认层入场（日常普通 UI 禁止超过 300ms） |
| `--gy-dur-sheet` | `300ms` | Modal/Sheet（260–340ms） | 移动端 `390×844` 底部 Sheet 弹出与归位主时长（退场默认缩短约 20%，取 `240ms` / `--gy-dur-normal`） |
| `--gy-dur-countdown` | `60000ms` | 协议倒计时专用 | Web 门户 PIN 错 5 次锁定 60 秒真实安全限流倒计时（严禁用于普通 UI 动画；**Reduced Motion 下强制保留，严禁缩短**） |
| `--gy-dur-fade-reduced` | `120ms` | 无障碍淡变专用 | `@media (prefers-reduced-motion: reduce)` 或 `[data-reduced-motion="true"]` 下允许保留的低刺激纯 `opacity` 淡变时长（已落盘 `tokens.css`） |

> **对称与非对称节奏铁律**：
> - **入场 vs 退场**：退场时长应等于或略短于入场（约快 20–25%，如 Sheet 入场 `300ms` → 按钮关闭退场 `240ms`；Modal 入场 `240ms` → 退出 `150ms`）。用户已决定离开时，系统绝不挽留。
> - **深思 vs 响应**：涉及“按住确认”等防误触操作时，按压积蓄期慢且匀速（`linear`），中途松手取消期瞬时利落（`150ms` `--gy-ease-out-quint`）。

### 2.2 缓动 Token 契约与弹簧物理推导

| Token 名称 | 基线 `cubic-bezier(...)` 值 | 语义定位 | 使用边界 |
| :--- | :--- | :--- | :--- |
| `--gy-ease-standard` | `cubic-bezier(0.2, 0, 0, 1)` | 通用平滑减速 | 颜色/透明度、常规状态过渡、默认安全回退曲线 |
| `--gy-ease-out-quint` | `cubic-bezier(0.22, 1, 0.36, 1)` | 强力 `ease-out`（UI 首选） | 入场、按压释放、Popover/Modal 弹出、拖拽归位、对称退场。在 `t=0.25` 处已完成 `76.5%` 位移（与 Emil 推荐 `cubic-bezier(0.23, 1, 0.32, 1)` 偏差 <0.01，同属强 ease-out 家族） |
| `--gy-ease-in-out` | `cubic-bezier(0.42, 0, 0.58, 1)` | 对称位移 / 淡入淡出 | 屏内位置切换、标签滑动指示器、`clip-path` 擦除揭示 |
| `--gy-ease-spring-snappy` | `cubic-bezier(0.32, 0.72, 0, 1)` | 临界阻尼轻快响应近似（Apple Sheet/按钮风格，基线零过冲） | 仅用于带物理动量感的小组件（路径指示滑块、手势甩出后轻快落定、确认图标微入）；支持 `linear(...)` 时可按 `tokens.json` 启用微过冲弹性增强。禁止用于安全报错或大面积背景 |
| `--gy-ease-spring-gentle` | `cubic-bezier(0.25, 1, 0.5, 1)` | 柔和无过冲弹簧近似（浮层/拖拽吸附） | 底部 Sheet、大卡片重定位、面板级浮层；基线与增强态均保持零过冲（`max y = 1.000`） |
| `--gy-ease-exit` | `cubic-bezier(0.4, 0, 1, 1)` | 加速纯退场 | **严格限定**：仅用于元素彻底消失时的纯 `opacity` 淡出或极短（`100–150ms`）退场；**严禁用于任何入场动画**！可中断/沿原路返回的 Drawer 与 Sheet 退场优先使用 `--gy-ease-out-quint` |

#### 2.2.1 曲线采样对比（验证初速与响应感）

通过求解贝塞尔参数方程得到的归一化进度表（证明 `--gy-ease-out-quint` 立即响应，而 `--gy-ease-exit` 仅适合纯消失）：

| 曲线 | `t = 0.15` | `t = 0.25` | `t = 0.50` | `t = 0.75` |
| :--- | :---: | :---: | :---: | :---: |
| `--gy-ease-standard` `(0.2, 0, 0, 1)` | 0.351 | 0.607 | 0.878 | 0.975 |
| `--gy-ease-out-quint` `(0.22, 1, 0.36, 1)` | 0.554 | 0.765 | 0.961 | 0.997 |
| `--gy-ease-in-out` `(0.42, 0, 0.58, 1)` | 0.045 | 0.129 | 0.500 | 0.871 |
| `--gy-ease-spring-snappy` 基线 `(0.32, 0.72, 0, 1)` | 0.457 | 0.779 | 0.955 | 0.992 |
| `--gy-ease-spring-gentle` 基线 `(0.25, 1, 0.5, 1)` | 0.483 | 0.689 | 0.934 | 0.994 |
| `--gy-ease-exit` `(0.4, 0, 1, 1)` | 0.039 | 0.099 | 0.325 | 0.630 |

#### 2.2.2 `@supports (transition-timing-function: linear(...))` 弹簧增强推导与降级

基于二阶阻尼谐振子阶跃响应 $x(t)$（初始 $x(0)=0, v(0)=0$，目标值 $1$），固有角频率 $\omega_0 = \sqrt{k/m}$，阻尼比 $\zeta = \frac{c}{2\sqrt{km}}$：

- 欠阻尼（$\zeta < 1$）：$x(t) = 1 - e^{-\zeta\omega_0 t}\left(\cos(\omega_d t) + \frac{\zeta}{\sqrt{1-\zeta^2}}\sin(\omega_d t)\right)$，其中 $\omega_d = \omega_0\sqrt{1-\zeta^2}$；
- 临界阻尼（$\zeta = 1$）：$x(t) = 1 - e^{-\omega_0 t}(1 + \omega_0 t)$；
- 过阻尼（$\zeta > 1$）：双指数衰减（本规范不使用，避免末尾发黏）。

精确物理参数与 13 点均匀采样（收敛阈值 $|x(t)-1| \le 0.002$）：

| Token | 物理参数 (`m / k / c`) | $\omega_0$ (rad/s) | 阻尼比 $\zeta$ | 最大过冲与峰值时刻 | 收敛总时长 | 对应 Apple `damping / response` 体感 |
| :--- | :--- | :---: | :---: | :---: | :---: | :--- |
| `--gy-ease-spring-snappy` | `mass=1`, `stiffness=500`, `damping=34` | `22.361` | `0.7603` | `2.53%` @ `216.5ms` | `369ms` | 轻快微弹性（近似 `damping ≈ 0.76, response ≈ 0.28s`） |
| `--gy-ease-spring-gentle` | `mass=1`, `stiffness=320`, `damping=35.8` | `17.889` | `1.0006` | `0.00%`（无过冲） | `494ms` | 临界阻尼沉稳着陆（近似 Apple 默认 `damping 1.0, response ≈ 0.35s`） |
| *参考：Sheet 动量甩出曲线* | `mass=1`, `stiffness=350`, `damping=30` | `18.708` | `0.8018` | `1.48%` @ `281.0ms` | `449ms` | 近似 Apple 抽屉参数 `damping 0.8, response 0.3s` |

可直接注入 `tokens.css` 渐进增强块（不破坏老旧 WebKitGTK / Safari 16 引擎）：

```css
/* 基线：全引擎兼容（含老版本 WebKitGTK / Firefox ESR / Safari） */
:root {
  --gy-ease-standard: cubic-bezier(0.2, 0, 0, 1);
  --gy-ease-out-quint: cubic-bezier(0.22, 1, 0.36, 1);
  --gy-ease-in-out: cubic-bezier(0.42, 0, 0.58, 1);
  --gy-ease-spring-snappy: cubic-bezier(0.32, 0.72, 0, 1);
  --gy-ease-spring-gentle: cubic-bezier(0.25, 1, 0.5, 1);
  --gy-ease-exit: cubic-bezier(0.4, 0, 1, 1);
}

/* 渐进增强：支持 CSS linear() 的现代引擎启用精确弹簧采样 */
@supports (transition-timing-function: linear(0, 1)) {
  :root {
    /* m=1, k=500, c=34, zeta=0.7603, overshoot=2.53% */
    --gy-ease-spring-snappy: linear(
      0, 0.1656 8.3%, 0.4591 16.7%, 0.7149 25.0%, 0.8852 33.3%,
      0.9775 41.7%, 1.0163 50.0%, 1.0253 58.3%, 1.0213 66.7%,
      1.0139 75.0%, 1.0074 83.3%, 1.0030 91.7%, 1
    );
    /* m=1, k=320, c=35.8, zeta=1.0006, overshoot=0.00%（临界阻尼） */
    --gy-ease-spring-gentle: linear(
      0, 0.1685 8.3%, 0.4329 16.7%, 0.6474 25.0%, 0.7923 33.3%,
      0.8819 41.7%, 0.9345 50.0%, 0.9643 58.3%, 0.9808 66.7%,
      0.9898 75.0%, 0.9946 83.3%, 0.9972 91.7%, 1
    );
  }
}
```

> **权威值对照（`tokens.json › motion.progressiveEnhancement`）**：`tokens.css` 顶层保持 100% 跨引擎兼容的 `cubic-bezier(...)` 以确保与 `tokens.json` 1:1 严格对齐；业务样式表若按需局部开启 `linear(...)` 渐进增强（且须限定在 `@media (prefers-reduced-motion: no-preference)` 与 `:root:not([data-reduced-motion="true"])` 内），**以下列 `tokens.json` 登记值为权威基线**：
>
> - `springSnappyLinear`：`linear(0, 0.009, 0.035 2.1%, 0.141, 0.281 6.7%, 0.723 12.9%, 0.938 16.7%, 1.017 19.6%, 1.031 21.8%, 1.028 24.4%, 1.008 33.8%, 0.998 44.5%, 1)`（峰值 `1.031` @ `21.8%`，回落 `0.998` @ `44.5%` 后收敛至 `1`，与上方 `m=1/k=500/c=34` 推导参考值同属利落微过冲家族）；
> - `springGentleLinear`：`linear(0, 0.006, 0.025 2.8%, 0.101 6.1%, 0.539 18.9%, 0.721 25.3%, 0.849 31.5%, 0.937 38.1%, 0.988 46.8%, 1)`（单调无过冲，`46.8%` 达 `0.988` 后平缓收敛至 `1`，与上方临界阻尼 `0.00%` 推导参考值性格一致）。
>
> 上方代码块中的 13 点等距数组仅作二阶阻尼谐振子解析推导参考，避免下游产生两套并行基线。若老引擎不支持 `linear(...)`，浏览器将静默忽略 `@supports` 块并无损退回基线 `cubic-bezier(...)`。
>
> **补充**：若需在“手势释放”时携带真实初速度（velocity handoff），CSS `linear(...)` 无法动态注入速度，必须按 [§4.2](#42-移动端-390844-sheet-手势与橡皮筋物理) 使用轻量 JS 临界弹簧或 rAF 积分器接管，或直接回退至基线 `--gy-ease-spring-snappy`（`cubic-bezier(0.32, 0.72, 0, 1)`）过渡。

### 2.3 可选扩展建议表（供主控与 Stage 1A 仲裁，不破坏核心命名）

以下 Token 暂未列入核心锁定命名集合；建议主控在合并 `tokens.{json,css}` 时按需采纳，或在组件层以 `--gy-motion-local-*` 作用域引用：

| 建议 Token | 建议值 | 用途与理由 |
| :--- | :--- | :--- |
| `--gy-ease-drawer` | `cubic-bezier(0.32, 0.72, 0, 1)` | iOS/Ionic 风格边缘抽屉曲线（`t=0.25` 达 `77.9%`，与核心基线 `--gy-ease-spring-snappy` 同值，可作抽屉语义别名） |
| `--gy-dur-tooltip-delay` | `400ms` | 首次悬停 Tooltip 防误触延迟（后续相邻悬停降为 `0ms`） |
| `--gy-dur-tooltip` | `125ms` | Tooltip 缩放淡入/淡出时长 |
| `--gy-dur-shake` | `380ms` | PIN 错 5 次锁定衰减水平摇动总时长 |
| `--gy-dur-fade-reduced` | `120ms` | *已收编至 §2.1 核心 Token（替代原草案 `--gy-dur-reduced: 80ms`）*，Reduced Motion 下允许的纯 `opacity` 淡变时长 |
| `--gy-scale-press` | `0.97` | 全局按钮/可按压卡片 `:active` 缩放系数（范围 `0.95–0.98`） |

---

## 3. 合成层属性白名单铁律与渲染预算

### 3.1 帧预算

| 刷新率目标 | 单帧总预算 | JS/样式/布局/绘制安全水位 | 适用设备 |
| :---: | :---: | :---: | :--- |
| `60 Hz` | `16.7 ms` | `≤ 8 ms` | 主流办公笔记本、Linux 桌面 WebKitGTK、老款手机 |
| `120 Hz` | `8.3 ms` | `≤ 4 ms` | ProMotion Mac/iPhone、高刷安卓机与高刷外接屏 |

**设计准则**：一律按更严苛的 **`8 ms`（120Hz）** 上限规划动画属性成本，禁止以“在我的旗舰笔记本上看着不卡”作为放行依据。

### 3.2 渲染管线分层与白名单 / 黑名单

浏览器呈现每帧经历 **Layout（布局）→ Paint（光栅化绘制）→ Composite（合成）** 三步：

| 分类 | 属性集合 | 规则 | 说明 |
| :--- | :--- | :--- | :--- |
| **白名单（默认首选）** | `transform`（`translate3d`/`translateX`/`translateY`/`scale`/`scaleX`/`scaleY`/`rotate`）、`opacity` | **强制优先** | 跳过 Layout 与 Paint，可下放合成器线程，主线程繁忙（大文件哈希、表格渲染）时仍保持流畅。 |
| **白名单（审慎受控）** | `clip-path`（仅简单矩形 `inset(...)`） | **少量审慎使用** | 在现代 Chromium 中可合成，但部分引擎及 Linux 软件光栅化存在重绘/GPU 纹理上传开销；**禁止**在 >600×600px 大面积层或滚动列表 >12 行同时动画化，且软件渲染降级模式须切回 `opacity` + `transform`。 |
| **静态非动画白名单** | `color`、`background-color`、`border-color`（仅瞬态或 `≤150ms` 的静态焦点/禁用语义切换） | **仅允许非位移状态色切换** | 严格审查：如自动化 QA 检查器采用最严纯合成层白名单，状态色直接瞬切或通过上层伪元素 `opacity` 交叉过渡代替。 |
| **严禁动画化黑名单** | `width`、`height`、`min/max-width`、`min/max-height`、`top`、`left`、`right`、`bottom`、`margin`、`padding`、`border-width`、`box-shadow`、`filter`（尤其 `filter: blur(...)`）、`backdrop-filter` 半径、`background-position`、`background-size`、`font-size`、`letter-spacing`、`border-radius`、`stroke-dashoffset`（默认受限，见 §3.4） | **自动化 QA 拦截（`Fail`）** | 引发每帧 Layout 或 Paint 重绘；`box-shadow` 动画在低端 GPU 上极易掉帧，`filter: blur()` 在 Safari/WebKitGTK 上尤为昂贵。 |
| **严禁通配声明** | `transition: all ...`、`transition-property: all` | **自动化 QA 拦截（`Fail`）** | 会意外动画化未来新增的任意布局属性；必须显式枚举属性名（如 `transition: transform 150ms var(--gy-ease-out-quint), opacity 150ms var(--gy-ease-out-quint);`）。 |

### 3.3 两个“看起来合规、实则掉帧”的隐藏陷阱

1. **陷阱 A：在父容器动画化可继承 CSS 自定义属性**。
   - *错误*：拖动手势或进度更新时，在队列列表父容器写 `container.style.setProperty('--swipe-y', ...)` 或 `--progress`。由于 CSS 变量默认继承，会迫使整棵子树所有节点每帧重算样式（Vaul 超过 20 个列表项时即出现明显掉帧）。
   - *正确*：始终将 `transform`（或仅作用于单叶子的变量）直接写在**真正移动的叶子 DOM 元素自身**：`barFill.style.transform = ...`。
2. **陷阱 B：高频事件回调驱动 UI 框架状态重渲染**。
   - *错误*：在 `pointermove`、`requestAnimationFrame`、`dragover` 或每包网络分片回调中直接 `setState` / 全表重绘 DOM。
   - *正确*：拖拽/进度推进绕开整树渲染，直接更新目标节点 `ref.style.transform`；进度文本与百分比通过 `rAF` 合并或按 `100ms`（10Hz）节流更新。

### 3.4 关键组件零 Layout 实现示范

#### A. 进度条（严禁动画化 `width`）

- **方案 A（`scaleX` 模式——适合 2–4px 细长槽与高密度队列行）**：
  容器定高、`border-radius`、`overflow: hidden`；填充层 `width: 100%` 固定不变，通过 `transform-origin: left center` + `transform: scaleX(p)` 缩放。注意：由于 `scaleX` 会将自身圆角水平压缩，**填充层保持直角（`border-radius: 0`）**，靠父容器 `overflow: hidden` 裁出左侧完美圆角，避免左右两端畸变。
- **方案 B（GPU 滑轨位移模式——推荐用于 6–8px 胶囊圆角进度条，两端圆角 100% 零畸变）**：
  容器定高、`border-radius: 9999px`、`overflow: hidden`；填充层保持 `width: 100%`、`border-radius: 9999px`，初始 `transform: translate3d(-100%, 0, 0)`，随进度 `p ∈ [0, 1]` 推进至 `translate3d((p - 1) * 100%, 0, 0)`。**无论是 1% 还是 99%，填充条前端胶囊圆弧永远正圆不拉伸，且 100% 仅改变 `transform`！**

```css
/* 推荐：方案 B（保圆角 GPU 滑轨） */
.gy-progress-track {
  position: relative;
  height: 6px;
  border-radius: var(--gy-radius-pill);
  overflow: hidden;
  background-color: var(--gy-surface-muted);
  contain: strict; /* 隔离内部重绘，不外泄布局 */
}

.gy-progress-fill {
  width: 100%;
  height: 100%;
  border-radius: inherit;
  background-color: var(--gy-accent-primary);
  transform: translate3d(-100%, 0, 0);
  transition: transform var(--gy-dur-fast) var(--gy-ease-standard);
}

/* 方案 A（极简细槽 scaleX，可选） */
.gy-progress-fill--scalex {
  border-radius: 0;
  transform-origin: left center;
  transform: scaleX(0);
}
```

#### B. 60s 倒计时环（与 QA 合成层白名单 100% 兼容）

SVG `stroke-dashoffset` 会触发矢量重绘（Paint），且容易被严格合成层扫描器拦截；CSS `@property` + `conic-gradient` 同样属于 Paint 且在旧版 WebKitGTK 兼容性不足。因此本规范**强制推荐“双半圆遮罩纯 `transform: rotate(...)` 法”**：

- 两个固定尺寸的半圆容器各含一个半圆环（`border` 静态绘制，**绝不修改 `border-width`/`border-color`**）；
- 仅通过 `transform: rotate(...)` 与瞬态 `opacity` 驱动左/右半环依次显隐遮挡，实现顺时针平滑推进的 60 秒倒计时环；
- 中心配合 `font-variant-numeric: tabular-nums` 静态等宽数字倒计时（`60s` → `0s`），确保屏幕阅读器、色觉缺陷与软件渲染降级下信息 100% 等价准确。

```css
/* 零 layout、零 paint、100% 通过合成层白名单校验的倒计时环骨架 */
.gy-ring {
  position: relative;
  width: 48px;
  height: 48px;
  contain: layout style paint;
}
.gy-ring-half {
  position: absolute;
  top: 0;
  width: 24px;
  height: 48px;
  overflow: hidden;
}
.gy-ring-half--right { left: 24px; }
.gy-ring-half--left  { left: 0; }

.gy-ring-arc {
  position: absolute;
  top: 0;
  width: 48px;
  height: 48px;
  border-radius: 9999px;
  border: 3px solid var(--gy-status-danger);
  box-sizing: border-box;
  /* 静态 clip 半圆，不做动画化 */
}
.gy-ring-half--right .gy-ring-arc {
  left: -24px;
  clip-path: inset(0 0 0 50%);
}
.gy-ring-half--left .gy-ring-arc {
  left: 0;
  clip-path: inset(0 50% 0 0);
}
/* JS 每秒或 rAF 直接写入 .gy-ring-arc 的 transform: rotate(...) */
```

> **前后台漂移防卫**：倒计时进度**严禁靠纯 CSS 60s `@keyframes` 独自走完**作为业务真值（浏览器后台标签页会降频或暂停动画）。必须以 `lockUntilMs = performance.now() + 60_000`（或服务端返回的绝对截止时间戳）作为单一真值，页面恢复可见（`visibilitychange`）时立即重算角度与剩余秒数。

### 3.5 `will-change` 克制原则

- **严禁全局或常驻开启**：禁止 `* { will-change: transform; }` 或在所有列表卡片常驻 `will-change: transform, opacity;`（每提升一层都会占用独立 GPU 纹理显存）。
- **按需挂载、及时卸载**：仅在实测出现起止 1px 偏移或帧率抖动时，于交互启动瞬间（如 `pointerdown`、弹窗准备打开、`dragenter`）添加 `.is-animating` 类（挂载 `will-change: transform`），并在 `transitionend` / `animationend` / `pointerup`（加一个 `duration + 120ms` 兜底定时器防止中断泄漏）后移除。

### 3.6 Linux `WEBKIT_DISABLE_DMABUF_RENDERER=1` 与软件渲染降级策略

根据本仓库 Phase 0 `P0-B1` 实测收据，Linux 桌面环境存在启用 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 回退软件/非 DMA-BUF 合成路径的运行场景（以及老旧核显、虚拟机或省电模式）。对此采取三级性能预算：

| 运行档位 | 识别信号 | 材质与动效策略 |
| :--- | :--- | :--- |
| **Tier A（硬件合成默认）** | 支持正常 GPU 合成且非软件渲染降级 | 允许 `transform` + `opacity` + 小范围 `clip-path`（≤4 个并发元素）；`backdrop-filter` 按 `01-visual-foundation-and-tokens.md` 规范静态存在，**永不动画化模糊半径**。 |
| **Tier B（DMA-BUF 禁用 / 软件渲染兜底）** | 宿主进程注入 `data-render-mode="software"`（如 Linux 携带 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 启动参数） | 材质切换为实色微层次兜底（移除 `backdrop-filter`）；**禁用 `clip-path` 过渡**，改用纯 `opacity` + 简单 `translate3d`；并发活跃动画上限 **≤3 个**；设备列表错峰入场直接降为同帧微淡入。 |
| **Tier C（低性能 / 省电手动降级）** | `[data-reduced-motion="true"]` 或系统 `prefers-reduced-motion: reduce` | 全面遵循 [§5 Reduced Motion 矩阵](#5-完整-reduced-motion-与无障碍降级矩阵)，仅保留即时状态色/文字与 `≤120ms`（`--gy-dur-fade-reduced`）纯 `opacity` 淡变（强制保留 `--gy-dur-countdown: 60000ms` 安全限流计时）。 |

> **关键原则**：**Web 前端代码无法可靠地从纯 JS 直接嗅探 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 环境变量**；未来 Phase 1 由 Tauri 2 Rust 宿主在初始化窗口时读取环境并注入 `<html data-render-mode="software">` 属性（或在低帧率自检探针连续 3 次 >32ms/frame 后提供用户可见降级提示），不作虚构检测假设。

### 3.7 触屏 Hover 误触门控

所有 `:hover` 位移、微放大或边框高亮动效**必须**包裹在 `@media (hover: hover) and (pointer: fine)` 中，防止手机端与平板端轻点按钮后残留幽灵悬停态。`:active` 按压反馈不需门控（触屏同样需要真实按下反馈）。

```css
.gy-btn {
  transition: transform var(--gy-dur-instant) var(--gy-ease-out-quint),
              opacity var(--gy-dur-instant) var(--gy-ease-standard);
}
.gy-btn:active {
  transform: scale(0.97);
}
@media (hover: hover) and (pointer: fine) {
  .gy-btn:hover {
    opacity: 0.92;
  }
}
```

---

## 4. 可中断性、手势物理与微交互规范

### 4.1 可中断性与零输入锁死

遵循 Apple HIG（`motion.md › Providing feedback`：“Let people cancel motion.”）：

1. **严禁 `pointer-events: none` 等待动画完成**：关闭弹窗过程中用户立即点另一个入口，或正在切入 Tier 2 时点取消，系统必须立刻响应最新意图。仅当真实业务处于不可重入互斥状态（如 PIN 锁定倒计时、`MismatchLocked` 阻断、正在提交的关键安全确认）时才可禁用对应操作控件，并同步提供原因说明。
2. **连续触发使用 `transition` 而非 `@keyframes`**：Tab 切换、路径徽章变更、Toast 增减、折叠展开均使用 CSS `transition`——中途打断会从**当前实时呈现值（presentation value）**平滑转向新目标，不会像 `@keyframes` 那样跳回零点重播。
3. **打断既有 WAAPI 动画**：在启动新 FLIP 或手势动画前，必须显式读取当前位置并取消旧动画：
   ```ts
   function startInterruptibleTransform(
     el: HTMLElement,
     targetTransform: string,
     durationMs: number,
     easing: string,
   ): Animation {
     const currentTransform = getComputedStyle(el).transform;
     const liveTransform = currentTransform === 'none' ? 'translate3d(0, 0, 0)' : currentTransform;
     for (const anim of el.getAnimations()) {
       anim.cancel();
     }
     return el.animate(
       [{ transform: liveTransform }, { transform: targetTransform }],
       { duration: durationMs, easing, fill: 'none' },
     );
   }
   ```
4. **错误瞬间打断正常态**：一旦在传输中、配对中或输入 PIN 时收到安全阻断或断连事件，立即取消一切正向微动画（如完成扫光或呼吸提示），切换为高对比静态语义警示状态。

### 4.2 移动端（`390×844`）Sheet 手势与橡皮筋物理

针对 Web 门户手机端底部 Sheet，区分**两阶段物理模型**，杜绝“拖着像泡在糖浆里”或“松手位置突然跳变”：

| 阶段 | 状态 | 规则 |
| :--- | :--- | :--- |
| **Track（跟手期）** | 指针按下并超过 `10px` 方向滞回阈值 | **1:1 映射指针位移**；强制关闭 `transition: none`；使用 `el.setPointerCapture(e.pointerId)`；保留抓取偏移 `grabOffset`；忽略第二根手指（多指保护）；**直接写 `el.style.transform`**（禁止写父级 CSS 变量或触发框架 `setState`）；背景遮罩 `opacity` 由同一 `progress` 单源实时计算。 |
| **Release（释放期）** | `pointerup` / `pointercancel` | 基于**位移或速度**判定关闭还是回弹：位移 ≥ Sheet 高度的 `40%`，**或** 向下甩出速度 `v ≥ 0.11 px/ms`（`110 px/s`，快 flick）；亦可结合 Apple 动量投影 `projected = offset + (vPxPerSec / 1000) * 0.998 / (1 - 0.998)` 与 `40%` 高度比较。**仅手势甩出释放允许轻微 bounce（0.15–0.2）**；点击“关闭/取消”按钮或按 `Esc` 关闭时 **bounce = 0**。 |

#### 边界橡皮筋阻尼公式（源自 Apple *Designing Fluid Interfaces*）

当用户将底部 Sheet 向上拖过自然顶边界（`overshoot < 0`）时，禁止像撞墙一样死停，应用渐进阻力：

```ts
export function rubberband(overshoot: number, dimension: number, constant = 0.55): number {
  if (dimension <= 0) return 0;
  return (overshoot * dimension * constant) / (dimension + constant * Math.abs(overshoot));
}

export function projectMomentum(velocityPxPerSec: number, decelerationRate = 0.998): number {
  return ((velocityPxPerSec / 1000) * decelerationRate) / (1 - decelerationRate);
}

// 速度窗口采样：取最近 <=100ms 内的样本计算加权释放速度（px/s），避免抬手瞬间抖动
export function shouldDismissSheet(
  offsetY: number,
  velocityPxPerSec: number,
  sheetHeight: number,
): boolean {
  const distanceThreshold = sheetHeight * 0.4;
  const flickVelocityPxPerSec = 500; // 等价快速下滑甩出（参考 Motion/Apple 阈值）；慢速拖拽但 ≥110px/s（0.11 px/ms）且接近距离阈值时可由动量投影命中
  // 底部 Sheet 选用更利落的 0.992 衰减率（普通长列表滚动参考 0.998）
  const projected = offsetY + projectMomentum(velocityPxPerSec, 0.992);
  return offsetY >= distanceThreshold || velocityPxPerSec >= flickVelocityPxPerSec || projected >= distanceThreshold * 1.35;
}
```

#### `touch-action` 与触控无障碍契约

- 垂直拖拽关闭的底部 Sheet 抓手条区域：`touch-action: none`（防止浏览器下拉刷新劫持）。
- Sheet 正文可垂直滚动区：仅在滚动位置 `scrollTop === 0` 且继续下拉时接管拖拽；横向滑动标签栏设置 `touch-action: pan-x`（不阻止纵向关闭）。
- 内部可交互按钮/输入框/开关标注 `data-swipe-ignore="true"`，防止点击按钮误启动拖拽。
- 手机端全部可点击热区 **≥ `44×44px`**（小图标可用不可见伪元素 `::before` 扩展热区）。
- **永远提供非手势等效出口**：每个可拖拽关闭的 Sheet 必须同时具备显式关闭按钮与 `Esc` 键盘关闭支持（`accessibility.md › Mobility`）。
- **安全例外**：`HTTP 兼容档红字风险确认弹窗` **禁用下拉滑走关闭与遮罩误触关闭**，用户必须显式点击“我了解风险并开启兼容 HTTP”或“取消”。

### 4.3 微交互细则（按压、锚点、Tooltip、IME）

1. **按压态（Press）**：所有按钮与可交互卡片在 `:active` 时即时响应（不等 `click`/`touchend`）`transform: scale(0.97)`，配合 `--gy-dur-instant`（`100ms`）`--gy-ease-out-quint`。
2. **Popover / 下拉菜单 / 上下文菜单锚点**：
   - `transform-origin` **必须锚定在触发元素侧**（如 `var(--transform-origin)`，或依据弹出方向设 `top left` / `bottom right`）；
   - 入场起始态：`opacity: 0; transform: scale(0.95);`（**严禁 `scale(0)`**，现实世界没有物体从零体积凭空出现）。
   - **豁免**：居中的视口 Modal 与系统告警弹窗保持 `transform-origin: center`。
3. **Tooltip 延迟与连贯跳过策略**：
   - 首个 Tooltip 悬停延迟 **`400ms`** 后淡入缩放（`opacity: 0; transform: scale(0.97)` → `1 / scale(1)`，`125ms` `--gy-ease-out-quint`），防止鼠标扫过工具栏时到处闪烁；
   - 一旦某个 Tooltip 已打开，在 **`300ms` 冷却窗**内移至相邻工具按钮时，添加 `[data-instant]` 属性：**延迟 `0ms` 且 `transition-duration: 0ms`**，整条工具栏瞬间变得极度干脆。
4. **中文输入法（fcitx5 / IBus）`isComposing` 期间禁动效**：
   - 当输入框处于 `compositionstart` 至 `compositionend` 之间（`event.isComposing === true` 或 `keyCode === 229`），**严禁**触发发送反馈动效、报错摇动、焦点转移或快捷键切换，避免干扰候选词弹窗定位与误发消息。
5. **窄屏横向导航滚动与自动居中**：
   - `≤760px` 窄屏与移动预览模式下，横向滚动条（导航 Tab、控制栏、分段切换）统一隐藏原生滚动条（`scrollbar-width: none` / `::-webkit-scrollbar { display: none; }`），并依实时滚动位置维护 `data-scroll-left` / `data-scroll-right` 动态边缘渐隐（`mask-image`，不拦截指针事件，首尾贴边不无谓遮暗）；
   - 切换视图或进入窄屏时对当前激活项调用 `scrollIntoView({ behavior: reduced ? "auto" : "smooth", inline: "center", block: "nearest" })`，严禁引发整页纵跳；启用 Reduced Motion（`data-reduced-motion="true"` 或 `prefers-reduced-motion: reduce`）时强制降为 `behavior: "auto"`。

---

## 5. 完整 Reduced Motion 与无障碍降级矩阵

Reduced Motion **不等于完全零反馈**，而是“去掉引起前庭不适的位移、缩放过冲、摇动与旋转，保留帮助理解的瞬时淡变与清晰语义色/文字状态”（`accessibility.md › Cognitive` & `apple-design`）。

### 5.1 系统偏好与应用内开关组合规则

应用根元素维护 `data-reduced-motion="true" | "false"`（默认未设置或 `"false"` 时跟随 `@media (prefers-reduced-motion: reduce)`；实验室顶栏开关与设置页开关通过设置 `data-reduced-motion="true"` 开启降级，与 `tokens.css` 及 `03-screens-and-security-ux-spec.md` 一致）：

| 系统 `prefers-reduced-motion` | 应用内 `data-reduced-motion` | 最终生效态 | 说明 |
| :---: | :---: | :---: | :--- |
| `no-preference` | 未设置 / `"false"` | **完整动效** | 默认档位（仍受渲染降级档控制） |
| `reduce` | 未设置 / `"false"` | **Reduced Motion** | 默认无条件尊重操作系统无障碍设置 |
| `no-preference` | `"true"` | **Reduced Motion** | 应用内用户主动开启减少动态效果 |
| `reduce` | `"true"` | **Reduced Motion** | 双重开启，严格降级 |
| `reduce` | `"false"` | **Reduced Motion（保守优先）** | 安全/无障碍默认原则：系统已开启减少动态效果时，应用内不强制恢复强动效；界面提示“系统已启用减少动态效果”并继续禁用摇动/弹跳/大位移。 |

### 5.2 协同响应其他无障碍媒体查询

- **`prefers-reduced-transparency: reduce`**：毛玻璃表面切换为高不透明实色背景并关闭 `backdrop-filter`，避免背景滚动信息透出干扰阅读（与 `01-visual-foundation-and-tokens.md` 一致）。
- **`prefers-contrast: more`**：确保边框、焦点环与禁用/中继提示条对比度进一步提升至明显实线分隔。

### 5.3 全部 8 组场景 Reduced Motion 降级矩阵

| # | 场景 | 默认动效 | Reduced Motion 行为（`@media (prefers-reduced-motion: reduce)` / `[data-reduced-motion="true"]`） | 语义等价信息载体（确保 100% 不丢信息） | 上限时长 |
| :-: | :--- | :--- | :--- | :--- | :---: |
| 1 | 设备上线 / 离线雷达 | 轻移 `translate3d(0, 8px, 0)` + `opacity` 非均匀错峰入场；离线缩出 | **禁位移、禁错峰、禁脉冲呼吸点**；同帧直接 `opacity` 淡入/淡出 | 设备名称、在线/离线文字标签、连接层级徽章（`Tier 0–4`）与数量计数 | `≤ 120ms`（`--gy-dur-fade-reduced`） |
| 2 | 全局拖拽接收光晕 | 遮罩 `opacity` + 内框微缩 `scale(1.015 → 1)` 吸入感 | **禁缩放与呼吸光晕**；纯 `opacity` 显隐静态高对比虚线框 | 醒目居中图标 + 文案“松开以加入发送队列（共 N 项）” | `≤ 120ms`（`--gy-dur-fade-reduced`） |
| 3 | 文件队列行增删与批次折叠 | FLIP `translateY` 补位 + 轻移淡入/淡出 + `clip-path` 折叠 | **禁位移与 `clip-path` 扫擦**；立即切换显隐或 `opacity` 轻淡变 | 明确批次汇总文案（如“5 已保存 / 1 失败 / 4 未完成”）与展开箭头静态切换（无旋转动画） | `≤ 120ms`（`--gy-dur-fade-reduced`） |
| 4 | 进度条 GPU 缩放推进 | 连续 `translate3d` / `scaleX` 平滑推进 + 完成态单次扫光 | 进度条**仍准确表达真实百分比长度**（静态瞬时跳步更新，关闭平滑补间过渡与完成扫光） | 等宽 `tabular-nums` 百分比数值、已传/总字节、速率与“已完成”✓ 徽章 | `0ms`（瞬时反映） |
| 5 | PIN 错 5 次锁定 + 60s 倒计时环 | 水平衰减微摇（`±6px`）+ 双半圆连续旋转倒计时环 | **严禁水平摇动、严禁连续旋转**；报错瞬间亮起静态高对比红边框；倒计时环仅每整秒静态跳步（**保留 `--gy-dur-countdown: 60000ms` 真实安全限流计时，绝不缩短**） | 明确红字警示“连续输入错误 5 次，已锁定 60 秒”+ 等宽 `tabular-nums` 倒计时秒数 + `aria-live="assertive"` | `0ms` 告警 / `60000ms` 锁定 |
| 6 | 指纹匹配 ✓ / 不匹配警示（`MismatchLocked`） | 匹配轻缩微确认；错配 120ms 冷静停顿 + 单次轻 `opacity` 强调 | **禁缩放、禁微呼吸**；匹配态纯 `opacity` 淡变，`MismatchLocked` 瞬时切为红色锁定盾牌高对比状态 | 完整 64 位小写 hex DER SHA-256 指纹 + “指纹已匹配 / 检测到密钥变更，已阻断传输”文字 | 匹配 `≤ 120ms` / 错配 `0ms` |
| 7 | Peer / Server Relay 切换 + `DEC-016` 置灰 | 胶囊微滑交叉淡变 + 聊天输入区柔和退让置灰 | **禁胶囊滑动**；直接 `opacity` 轻淡变切换徽章与聊天禁用态 | 显式路径徽章文本（直连/Peer Relay/Server Relay）+ 固定提示“当前为中继路径，按开发期安全策略在线聊天仅限直连” | `≤ 120ms`（`--gy-dur-fade-reduced`） |
| 8 | 模态 Sheet / 确认弹窗弹出与关闭 | Modal `scale(0.96 → 1)` + 遮罩淡入；Sheet `translateY(100% → 0)` | **禁缩放与滑入**；保留纯 `opacity` 极短淡变；手势 Track 阶段仍跟手（直接操纵由用户发起），释放时取消弹簧过冲 | 清晰背景变暗遮罩、弹窗标题、显式焦点环（自动落入安全按钮）与关闭按钮 | `≤ 120ms`（`--gy-dur-fade-reduced`） |

### 5.4 全局 Reduced Motion CSS 基座

```css
/* 全局降级开关：与 tokens.css 严格对齐（保守优先，系统 reduce 不可被应用内强行解除） */
@media (prefers-reduced-motion: reduce) {
  :root {
    --gy-dur-instant: 0.01ms;
    --gy-dur-fast: 0.01ms;
    --gy-dur-normal: 0.01ms;
    --gy-dur-slow: 0.01ms;
    --gy-dur-sheet: 0.01ms;
    /* 保留 --gy-dur-fade-reduced: 120ms 与 --gy-dur-countdown: 60000ms（严禁覆盖缩短） */
  }
  .gy-motion-transform,
  .gy-radar-card,
  .gy-queue-row,
  .gy-modal-panel,
  .gy-sheet-panel,
  .gy-pin-group.is-locked-shake,
  .gy-progress-shimmer {
    animation-duration: 0.01ms !important;
    animation-iteration-count: 1 !important;
    transition-property: opacity !important;
    transition-duration: var(--gy-dur-fade-reduced) !important;
  }
  .gy-pin-group.is-locked-shake,
  .gy-progress-shimmer {
    animation-name: none !important;
  }
  .gy-progress-fill {
    transition-duration: 0ms !important;
  }
}

:root[data-reduced-motion="true"] {
  --gy-dur-instant: 0.01ms;
  --gy-dur-fast: 0.01ms;
  --gy-dur-normal: 0.01ms;
  --gy-dur-slow: 0.01ms;
  --gy-dur-sheet: 0.01ms;
  /* 保留 --gy-dur-fade-reduced: 120ms 与 --gy-dur-countdown: 60000ms（严禁覆盖缩短） */
}
:root[data-reduced-motion="true"] .gy-motion-transform,
:root[data-reduced-motion="true"] .gy-radar-card,
:root[data-reduced-motion="true"] .gy-queue-row,
:root[data-reduced-motion="true"] .gy-modal-panel,
:root[data-reduced-motion="true"] .gy-sheet-panel,
:root[data-reduced-motion="true"] .gy-pin-group.is-locked-shake,
:root[data-reduced-motion="true"] .gy-progress-shimmer {
  animation-duration: 0.01ms !important;
  animation-iteration-count: 1 !important;
  transition-property: opacity !important;
  transition-duration: var(--gy-dur-fade-reduced) !important;
}
:root[data-reduced-motion="true"] .gy-pin-group.is-locked-shake,
:root[data-reduced-motion="true"] .gy-progress-shimmer {
  animation-name: none !important;
}
:root[data-reduced-motion="true"] .gy-progress-fill {
  transition-duration: 0ms !important;
}
```

> **提示**：`tokens.css` 在 Reduced Motion 下允许保留 **`--gy-dur-fade-reduced: 120ms`** 用于低刺激纯 `opacity` 淡变，并**强制保留 `--gy-dur-countdown: 60000ms`**（PIN 错 5 次锁定倒计时属真实安全限流计时器，绝不随无障碍偏好缩短）。检查器与运行时均需验证 Reduced Motion 下所有**非零信息反馈**（倒计时秒数、进度数值、`MismatchLocked` 红框文案、`DEC-016` 禁用原因）保持 100% 可见、可读、可交互。

---

## 6. GridYard-Next 专属 8 组动效编排配方

每组配方严格定义 **触发与门禁 → 角色与时间线 → 合成属性 → Token → 中断/退出 → Reduced Motion → 关键实现 → 不动什么**。

---

### 配方 1：设备上线 / 离线雷达微入场与退场

- **触发与门禁**：局域网发现新设备上线或设备超时离线。频率：偶发；目的：**State indication + Preventing jarring change**。
- **编排原则**：**同一容器仅做一次入场**；单批新发现 `≤ 4` 台采用非均匀递减错峰（避免机械等距节拍器），总错峰跨度严格控制在 `≤ 255ms`；若单批 **`> 12` 台（校园网启动全量扫描）**，**彻底抑制错峰**，全部节点同帧轻淡入。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 第 1 台设备卡片 | Lead | `0ms` | `240ms` | `opacity: 0 → 1` + `translate3d(0, 8px, 0) → 0` | — |
| 第 2 台设备卡片 | Support | `45ms` | `210ms` | `opacity: 0 → 1` + `translate3d(0, 6px, 0) → 0` | Overlap（+45ms） |
| 第 3 台设备卡片 | Support | `80ms` | `190ms` | `opacity: 0 → 1` + `translate3d(0, 5px, 0) → 0` | Overlap（+35ms） |
| 第 4 台及以上（≤12 台） | Support | `105ms` | `180ms` | `opacity: 0 → 1` + `translate3d(0, 4px, 0) → 0` | Overlap（封顶 105ms，不无限累加） |
| `>12` 台全量刷新 | Support | `0ms` | `150ms` | 仅 `opacity: 0 → 1`（无位移无错峰） | Together |
| 内部图标 / Tier 徽章 | Decoration | `0ms` | — | 随父卡片 Carry，无独立动画 | Static（绝不双重入场） |
| 离线退场卡片 | Lead | `0ms` | `150ms` | 先 `position: absolute` 脱流，再 `opacity: 1 → 0` + `scale(0.97)` | Together（兄弟行同时补位） |

- **合成层属性**：仅 `transform`、`opacity`。
- **Token**：入场 `--gy-dur-normal`（`240ms`）`--gy-ease-out-quint`；退场 `--gy-dur-fast`（`150ms`）`--gy-ease-exit`（纯消失，可选 `--gy-ease-out-quint`）。
- **中断与退出**：新设备连续上下线时，若卡片正在退场期间收到同设备 `deviceId` 重新上线心跳，直接移除 `.is-exiting` 并恢复 `opacity: 1; transform: translate3d(0,0,0)`，**不得出现重复 DOM 双卡片**。卡片在动画开始的第 1ms 即可点击发起连接/发文件。
- **Reduced Motion**：禁 `translate3d`、禁错峰延迟，全部 `opacity` `var(--gy-dur-fade-reduced)`（`120ms`）同帧切换。
- **不动什么**：静态列表容器背景、顶部搜索框、`Tier` 徽章内部文字均不独立动画化（一容器一入场）。

```css
.gy-radar-card {
  opacity: 1;
  transform: translate3d(0, 0, 0);
  transition:
    transform var(--gy-dur-normal) var(--gy-ease-out-quint),
    opacity var(--gy-dur-normal) var(--gy-ease-out-quint);
  transition-delay: var(--_item-delay, 0ms); /* 组件私有局部延迟变量，非核心冻结 Token */
}

@starting-style {
  .gy-radar-card {
    opacity: 0;
    transform: translate3d(0, 8px, 0);
  }
}

.gy-radar-card.is-bulk {
  --_item-delay: 0ms;
  transition-duration: var(--gy-dur-fast);
}

.gy-radar-card.is-exiting {
  position: absolute;
  pointer-events: none; /* 仅对正在销毁移出的僵尸副本禁点击 */
  opacity: 0;
  transform: scale(0.97);
  transition:
    transform var(--gy-dur-fast) var(--gy-ease-out-quint),
    opacity var(--gy-dur-fast) var(--gy-ease-exit);
}
```

```ts
export function computeRadarEnterDelayMs(index: number, batchSize: number): number {
  if (batchSize > 12) return 0; // 大规模校园网发现：彻底抑制错峰
  const waveDelays = [0, 45, 80, 105] as const;
  return waveDelays[Math.min(index, waveDelays.length - 1)] ?? 105;
}
```

---

### 配方 2：全局拖拽接收光晕（Dropzone Overlay）

- **触发与门禁**：桌面端将系统文件拖入应用窗口范围，或移动端/桌面端拖动至上传热区。频率：偶发；目的：**Feedback + State indication**（`drag-and-drop.md › Providing feedback`）。
- **核心防闪烁工程细节**：浏览器在鼠标穿越子元素时会频繁派发配对的 `dragenter` → `dragleave` 事件，**必须用整数引用计数器 `dragDepth`** 而非布尔值，否则光晕会剧烈闪烁；同时必须监听 `drop`、`dragleave`（`depth === 0`）、`window.blur` 及 `Escape` 兜底清零，避免窗口切走后光晕永远卡在屏幕上。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 半透明遮罩背景 | Support | `0ms` | `150ms` | `opacity: 0 → 1` | Together |
| 虚线内框光晕层 | Lead | `0ms` | `150ms` | `opacity: 0 → 1` + `scale(1.015 → 1)`（轻吸合，禁 `scale(0)`） | Together |
| 居中指示文案与图标 | Decoration | `0ms` | `150ms` | 随内框 Carry，无独立延时 | Carry |
| 主工作区底层列表 | Static | — | — | 不做模糊半径动画，不缩放 | Static |

- **合成层属性**：仅 `opacity`、`transform`（**严禁动画化 `box-shadow`、`border-width` 或 `backdrop-filter` 半径**；光晕由预先绘制好的静态边框/柔和阴影伪元素通过 `opacity` 淡入呈现！）。
- **Token**：`--gy-dur-fast`（`150ms`）`--gy-ease-out-quint`。
- **中断与退出**：拖入→瞬间拖出→再次拖入，CSS `transition` 直接从当前实时 `opacity` 与 `scale` 平滑反向，零闪烁、零延迟。
- **Reduced Motion**：禁 `scale(1.015)`，保留静态高对比虚线框的 `var(--gy-dur-fade-reduced)`（`120ms`）`opacity` 显隐与“松开以加入队列”文字。
- **不动什么**：底层页面内容保持静止清晰（不抖动、不动态加重 blur）。

```css
.gy-drop-overlay {
  position: fixed;
  inset: 0;
  pointer-events: none; /* 不截获底层 drop 判定或造成自身 enter/leave 环 */
  opacity: 0;
  transition: opacity var(--gy-dur-fast) var(--gy-ease-out-quint);
  contain: layout style paint;
}
.gy-drop-overlay[data-active="true"] {
  opacity: 1;
}
.gy-drop-frame {
  position: absolute;
  inset: 16px;
  border: 2px dashed var(--gy-accent-primary);
  border-radius: var(--gy-radius-lg, 16px);
  transform: scale(1.015);
  transition: transform var(--gy-dur-fast) var(--gy-ease-out-quint);
}
.gy-drop-overlay[data-active="true"] .gy-drop-frame {
  transform: scale(1);
}
```

```ts
export function createDropzoneCounter(onActiveChange: (active: boolean) => void) {
  let depth = 0;
  const hasFiles = (e: DragEvent): boolean =>
    e.dataTransfer !== null && Array.from(e.dataTransfer.types).includes('Files');

  const reset = (): void => {
    if (depth !== 0) {
      depth = 0;
      onActiveChange(false);
    }
  };

  return {
    onDragEnter(e: DragEvent): void {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth += 1;
      if (depth === 1) onActiveChange(true);
    },
    onDragOver(e: DragEvent): void {
      if (!hasFiles(e)) return;
      e.preventDefault();
    },
    onDragLeave(e: DragEvent): void {
      if (!hasFiles(e)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0) onActiveChange(false);
    },
    onDrop(e: DragEvent): void {
      e.preventDefault();
      reset();
    },
    reset, // 绑定 window blur / visibilitychange / Esc 兜底
  };
}
```

---

### 配方 3：文件队列行增删与 10 文件批次折叠 / 展开

- **触发与门禁**：向队列新增/取消文件行，或点击“10 文件批次（5 已保存 / 1 失败 / 4 未完成）”折叠头切换展开状态。频率：偶发–中频；目的：**Preventing jarring change + Spatial consistency**。
- **硬约束**：**严禁动画化 `height`、`max-height`、`padding` 或 `margin`！**（`height` 动画每帧触发整表重排，直接违反本规范合成层白名单铁律。）
- **部分失败语义红线**：当批次为“5 已保存 / 1 失败 / 4 未完成”时，失败项仅局部呈现静态语义红徽章与“重试失败项”操作，**严禁整批容器闪红、整批回滚动画或自动隐藏失败项**。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 折叠箭头图标 | Support | `0ms` | `150ms` | `transform: rotate(0deg) ↔ rotate(90deg)` | Together |
| 批次明细面板 | Lead | `0ms` | `240ms` | `transform: translate3d(0, -6px, 0) → 0` + `opacity: 0 → 1`（或小区域 `clip-path: inset(0 0 100% 0) → inset(0 0 0 0)`） | Together |
| 删除/取消的队列行 | Lead | `0ms` | `150ms` | 先记录 `getBoundingClientRect()` 并 `position: absolute` 脱流，再 `opacity: 1 → 0` + `scale(0.97)` | Together |
| 下方兄弟队列行 | Support | `0ms` | `240ms` | FLIP：先逆向 `translate3d(0, Δy, 0)`，下一帧动画归 `translate3d(0, 0, 0)` | Together（同帧补位，不留空顿） |

- **合成层属性**：`transform`、`opacity`；折叠明细在小容器（`≤10` 行且非软件渲染模式）下审慎允许 `clip-path: inset(...)`；软件渲染模式一律退回 `opacity` + `translate3d`。
- **Token**：展开/补位 `--gy-dur-normal`（`240ms`）`--gy-ease-out-quint`；退场 `--gy-dur-fast`（`150ms`）`--gy-ease-exit`；箭头旋转 `--gy-dur-fast`（`150ms`）`--gy-ease-out-quint`。
- **中断与退出**：连续快速点击折叠头时，面板先切目标 `data-expanded` 属性，由 CSS `transition` 反向收敛（无队列堆积）；删除行时立刻记录兄弟 `top`，取消旧 FLIP 动画再重算新 `Δy`。
- **Reduced Motion**：禁 `clip-path`、禁 FLIP 位移、禁箭头旋转过渡（瞬时切换展开/收起方向符号）；行增删直接切 `opacity` `var(--gy-dur-fade-reduced)`（`120ms`）。
- **不动什么**：批次汇总条的“5 已保存 / 1 失败 / 4 未完成”文字与操作按钮（重试失败项 / 打开目录 / 取消）位置保持稳定不跳动。

```css
.gy-batch-chevron {
  display: inline-flex;
  transform: rotate(0deg);
  transition: transform var(--gy-dur-fast) var(--gy-ease-out-quint);
}
.gy-batch[data-expanded="true"] .gy-batch-chevron {
  transform: rotate(90deg);
}

/* 零 height 动画方案：收起态通过 hidden 属性退出文档流，展开态通过 transform+opacity/clip-path 揭示 */
.gy-batch-items {
  opacity: 1;
  transform: translate3d(0, 0, 0);
  clip-path: inset(0 0 0 0);
  transition:
    opacity var(--gy-dur-normal) var(--gy-ease-out-quint),
    transform var(--gy-dur-normal) var(--gy-ease-out-quint),
    clip-path var(--gy-dur-normal) var(--gy-ease-out-quint);
}
@starting-style {
  .gy-batch-items {
    opacity: 0;
    transform: translate3d(0, -6px, 0);
    clip-path: inset(0 0 100% 0);
  }
}

/* 软件渲染降级：关闭 clip-path 过渡 */
:root[data-render-mode="software"] .gy-batch-items {
  clip-path: none;
  transition-property: opacity, transform;
}
```

```ts
// FLIP 零 layout 兄弟行补位（无依赖，可中断）
export function animateSiblingFlip(rows: HTMLElement[], mutateDom: () => void): void {
  const beforeTop = new Map<HTMLElement, number>();
  for (const row of rows) {
    beforeTop.set(row, row.getBoundingClientRect().top);
  }
  mutateDom();
  if (
    window.matchMedia('(prefers-reduced-motion: reduce)').matches ||
    document.documentElement.dataset.reducedMotion === 'true'
  ) return;
  for (const row of rows) {
    const prev = beforeTop.get(row);
    if (prev === undefined || !row.isConnected) continue;
    const deltaY = prev - row.getBoundingClientRect().top;
    if (Math.abs(deltaY) < 1) continue;
    for (const anim of row.getAnimations()) anim.cancel();
    row.animate(
      [{ transform: `translate3d(0, ${deltaY}px, 0)` }, { transform: 'translate3d(0, 0, 0)' }],
      { duration: 240, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' },
    );
  }
}
```

---

### 配方 4：进度条 GPU 缩放平滑推进

- **触发与门禁**：传输任务进度变化（`0% → 100%`）或进入已完成态。频率：连续高频数据流；目的：**State indication + 消除卡顿幻觉**（`progress-indicators.md › Best practices`：“Keep progress indicators moving so people know something is continuing to happen.”）。
- **核心铁律**：
  1. **严禁改 `width`**：采用 §3.4 保圆角 GPU 滑轨模式（`translate3d((p-1)*100%, 0, 0)`）或细槽 `scaleX(p)`；
  2. **叶子节点直写 + 节流**：Rust 后端可能每秒上报数十次字节进度，前端必须按 **`rAF` 合并且 `≥ 66ms`（≤15Hz）或 `Δp ≥ 0.005`** 节流更新 `.gy-progress-fill` 的 `style.transform`；进度数值与速率文字独立按 `10Hz` 更新（等宽 `tabular-nums` 防数字抖动）；
  3. **禁止在不确定态与确定态间切换造型**（`progress-indicators.md`：spinner 与 progress bar 不相互变形）；
  4. **诚实汇报**：若实际速率归零超过 `3s`（网络停滞），停止假装平滑前移并给出明确“已暂停/等待重连，已传输 X / Y”文本。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| `.gy-progress-fill` | Lead | 每次进度节拍 | `150ms` | `transform: translate3d((p-1)*100%, 0, 0)`（或 `scaleX(p)`） | — |
| 完成态微闪光 `.gy-progress-shimmer` | Decoration | 达 `100%` 时 | `320ms` | 伪元素 `translate3d(-100%, 0, 0) → translate3d(100%, 0, 0)` + 末尾 `opacity: 0`，**仅触发 1 次** | Sequence（紧跟抵达 100%） |
| 百分比数字 | Static | — | `0ms` | 仅替换文字，`tabular-nums` 零宽度跳动 | Static |

- **合成层属性**：仅 `transform`、`opacity`。
- **Token**：推进 `--gy-dur-fast`（`150ms`）`--gy-ease-standard`；完成微闪光 `--gy-dur-slow`（`320ms`）`--gy-ease-out-quint`。
- **中断与退出**：传输中点击取消/失败时，立即清除过渡类（`transition-duration: 0ms`）或冻结在真实已传百分比，禁用完成扫光，诚实显示停下位置（绝不退回 `0%` 假装没传过）。
- **Reduced Motion**：进度条即时反映真实进度值，关闭平滑补间过渡（`0ms`）与完成态扫光。
- **不动什么**：轨道高度、外边框、文件名与速率文本位置不动。

```css
.gy-progress-track {
  position: relative;
  height: 6px;
  border-radius: 9999px;
  overflow: hidden;
  background-color: var(--gy-surface-muted);
  contain: strict;
}
.gy-progress-fill {
  position: relative;
  width: 100%;
  height: 100%;
  border-radius: inherit;
  background-color: var(--gy-accent-primary);
  transform: translate3d(-100%, 0, 0);
  transition: transform var(--gy-dur-fast) var(--gy-ease-standard);
}
.gy-progress-fill.is-halted {
  transition-duration: 0ms;
  background-color: var(--gy-status-relay);
}
.gy-progress-fill.is-failed {
  transition-duration: 0ms;
  background-color: var(--gy-status-danger);
}
.gy-progress-shimmer {
  position: absolute;
  inset: 0;
  pointer-events: none;
  opacity: 0;
  background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.45), transparent);
  transform: translate3d(-100%, 0, 0);
}
.gy-progress-shimmer.is-complete {
  animation: gy-shimmer-once var(--gy-dur-slow) var(--gy-ease-out-quint) 1 forwards;
}
@keyframes gy-shimmer-once {
  0%   { opacity: 0.9; transform: translate3d(-100%, 0, 0); }
  85%  { opacity: 0.9; transform: translate3d(100%, 0, 0); }
  100% { opacity: 0;   transform: translate3d(100%, 0, 0); }
}
```

```ts
export function setProgressBar(fillEl: HTMLElement, ratio: number): void {
  const clamped = Math.max(0, Math.min(1, Number.isFinite(ratio) ? ratio : 0));
  const pct = (clamped - 1) * 100;
  fillEl.style.transform = `translate3d(${pct.toFixed(3)}%, 0, 0)`;
}
```

---

### 配方 5：PIN 错 5 次锁定水平微摇 + 60s 倒计时环

- **触发与门禁**：局域网 Web 门户连续输入 6 位 PIN 错误第 5 次，后端返回锁定状态与 60s 剩余时长。频率：罕见高警示；目的：**Feedback + State indication**（防止用户误以为按键没反应，清晰传达锁定剩余时间）。
- **编排原则**：水平衰减微摇严格克制（振幅递减 `0 → -6 → +6 → -4 → +4 → -2 → +2 → 0px`，总时长 `380ms`），**同步**呈现红框与 `aria-live="assertive"` 文案；双半圆遮罩倒计时环采用纯 `transform: rotate(...)` 匀速倒数 `60000ms`（`--gy-dur-countdown`），绝不使用 `stroke-dashoffset` 或动画化 `conic-gradient`！

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 6 位 PIN 格容器 | Lead | `0ms` | `380ms` | `translate3d(±6px → 0, 0, 0)` 衰减微摇（1 次） | — |
| 60s 双半圆倒计时环 | Support | `0ms` | `60000ms`（`--gy-dur-countdown`） | 左/右半环按单调截止时间戳 `transform: rotate(...)` 匀速推进 | Together |
| 倒计时数字（`60s`→`0s`） | Static | `0ms` | 每整秒切换 | `tabular-nums` 等宽字符更新 | Static（主信息载体） |
| 锁定说明红字与输入框禁用态 | Support | `0ms` | `150ms` | `opacity: 0 → 1` | Together |

- **合成层属性**：仅 `transform`、`opacity`（**100% 兼容 QA 合成层白名单**）。
- **Token**：摇动 `380ms`（可运行样式直接写 `380ms` 或复用冻结 `--gy-dur-slow`；`--gy-dur-shake` 仅为 §2.3 扩展建议，非核心冻结变量）`--gy-ease-standard`；倒计时环 `--gy-dur-countdown`（`60000ms`）`linear`；说明显隐 `--gy-dur-fast`（`150ms`）`--gy-ease-out-quint`。
- **中断与退出**：
  - 摇动中触发 `unlock` / 重置：立即移除 `.is-locked-shake`、取消倒计时定时器、恢复输入焦点；
  - 锁定期间重复按键盘：**绝不重新触发摇动**，避免癫痫/晕眩风险；
  - 页面切后台再切回：按 `lockUntilMs - Date.now()` 立刻校正环角度与秒数，到期自动解锁（或提示刷新状态向后端确认）。
- **Reduced Motion**：**彻底禁用水平摇动与连续旋转**；立即亮起静态高对比红框 + 锁定图标，倒计时秒数与半圆环每整秒静态跳步（或仅显示数字倒计时），**且强制保留 `--gy-dur-countdown: 60000ms` 安全限流计时不缩短**。
- **不动什么**：PIN 格尺寸、边框粗细、页面主标题、弹窗外框均不动。

```css
.gy-pin-group.is-locked-shake {
  animation: gy-pin-shake 380ms var(--gy-ease-standard) 1;
}
@keyframes gy-pin-shake {
  0%, 100% { transform: translate3d(0, 0, 0); }
  16%      { transform: translate3d(-6px, 0, 0); }
  33%      { transform: translate3d(6px, 0, 0); }
  50%      { transform: translate3d(-4px, 0, 0); }
  66%      { transform: translate3d(4px, 0, 0); }
  83%      { transform: translate3d(-2px, 0, 0); }
}
/* 双半圆环结构见 §3.4 B；以下驱动逻辑零 paint / 零 layout */
```

```ts
export function applyCountdownRingAngles(
  rightArc: HTMLElement,
  leftArc: HTMLElement,
  remainingFraction: number, // 1 = 满环(60s), 0 = 清空(0s)
): void {
  const f = Math.max(0, Math.min(1, remainingFraction));
  // 顺时针消耗：1.0 -> 0.5 旋转右半环 0..180deg；0.5 -> 0 旋转左半环 0..180deg
  const rightDeg = f > 0.5 ? (1 - f) * 360 : 180;
  const leftDeg = f > 0.5 ? 0 : (0.5 - f) * 360;
  rightArc.style.transform = `rotate(${rightDeg.toFixed(2)}deg)`;
  leftArc.style.transform = `rotate(${leftDeg.toFixed(2)}deg)`;
  // 归零时隐藏残留边界像素
  rightArc.style.opacity = f > 0.5 ? '1' : '0';
  leftArc.style.opacity = f > 0 ? '1' : '0';
}
```

---

### 配方 6：指纹匹配 ✓ / 不匹配警示（含 `MismatchLocked`）

- **触发与门禁**：用户在四态信任配对页（`Untrusted` / `Pending` / `Trusted` / `Revoked` + `MismatchLocked`）核对完整 64 位小写 hex DER SHA-256 指纹后确认一致，或后端检测到对端 SPKI 公钥突变进入 `MismatchLocked`。频率：罕见高安全；目的：**State indication + 传达恰当情绪（确定 vs 严肃警惕）**。
- **关键安全情绪铁律**：
  - **指纹匹配（`Trusted`）**：平静利落的确定感——勾号图标从 `scale(0.92)` 微升至 `1.0` + `opacity` 淡入（`240ms` `--gy-ease-out-quint`），**零彩带、零过度弹跳**。
  - **指纹不匹配（`MismatchLocked`）**：**严禁使用轻浮弹跳、趣味晃动或弹簧过冲！** 必须以严肃、克制的**“120ms 冷静停顿 + 瞬间切换高对比语义红警示卡与盾牌图标 + 单次轻微透明度强调后彻底静止锁定”**，确保用户清晰读完完整 **64 位小写 hex（16 组×4 字符，即 ADR-001 `4×16` 分组、可按 4 行×4 组等宽排布，绝不截断！）** 及风险说明。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 匹配 ✓ 图标 | Lead | `0ms` | `240ms` | `scale(0.92 → 1)` + `opacity: 0 → 1` | Together |
| 匹配状态标签 | Support | `40ms` | `150ms` | `opacity: 0 → 1` | Overlap |
| `MismatchLocked` 警示容器 | Lead | `120ms` 停顿后 | `150ms` | 无位移/无缩放，仅 `opacity: 0.72 → 1` 单次强调后静止锁定 | Sequence（停顿制造严肃注意锚点） |
| 64-hex DER SHA-256 指纹块 | Static | — | `0ms` | **全程静止**，便于逐组核对与一键复制 | Static（绝不晃动或省略） |

- **合成层属性**：仅 `transform`（仅限匹配确认微缩放）、`opacity`。
- **Token**：匹配 `--gy-dur-normal`（`240ms`）`--gy-ease-out-quint`；警示切换 `--gy-dur-fast`（`150ms`）`--gy-ease-standard`（前导 `120ms` 停顿仅作语义强调，**不阻止**用户立刻点击“中止/断开”按钮！）。
- **中断与退出**：`MismatchLocked` 具有最高状态优先级，一旦触发立即取消任何进行中的 `Pending`/`Trusted` 过渡并锁死传输按钮；直到用户走显式人工核验重置流前不得自动消退。
- **Reduced Motion**：匹配态直接 `var(--gy-dur-fade-reduced)`（`120ms`）`opacity` 淡入；`MismatchLocked` 瞬时（`0ms`）切至高对比红边框与阻断说明文本。
- **不动什么**：**64 位指纹文本、复制按钮、四态标签文字**全程绝对静止。

```css
.gy-trust-check {
  opacity: 1;
  transform: scale(1);
  transition:
    opacity var(--gy-dur-normal) var(--gy-ease-out-quint),
    transform var(--gy-dur-normal) var(--gy-ease-out-quint);
}
@starting-style {
  .gy-trust-check {
    opacity: 0;
    transform: scale(0.92);
  }
}

/* MismatchLocked：无弹跳、无摇晃、严肃静止阻断 */
.gy-trust-mismatch-banner {
  opacity: 1;
  transition: opacity var(--gy-dur-fast) var(--gy-ease-standard) 120ms;
}
.gy-trust-mismatch-banner.is-active {
  animation: gy-mismatch-hold var(--gy-dur-normal) var(--gy-ease-standard) 1 forwards;
}
@keyframes gy-mismatch-hold {
  0%   { opacity: 0.72; }
  50%  { opacity: 1; }
  100% { opacity: 1; }
}
```

---

### 配方 7：Peer / Server Relay 路径切换提示（关联 `DEC-016`）

- **触发与门禁**：连接引擎在 `Tier 0`（直连）、`Tier 1`（打洞）、`Tier 2`（Peer Relay）、`Tier 3`（Server Relay）、`Tier 4`（诊断不可达）之间切换。频率：偶发–中频；目的：**State indication + 清晰传达安全策略边界（`DEC-016`）**。
- **与 `DEC-016` 强联动**：进入中继态（`Tier 2` / `Tier 3`）时，聊天输入区必须同步平滑退让置灰并呈现明确禁用提示条：“当前为中继路径，按开发期安全策略在线聊天仅限直连”。**绝不清空用户尚未发出的草稿文本**；切回直连（`Tier 0` / `Tier 1`）时无缝恢复可编辑。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 旧路径胶囊文本 | Support | `0ms` | `100ms` | `opacity: 1 → 0` + `translate3d(0, -4px, 0)` | Together（Crossfade） |
| 新路径胶囊文本/语义色 | Lead | `0ms` | `240ms` | `opacity: 0 → 1` + `translate3d(0, 4px → 0, 0)` | Together（同框替换，零宽度跳动） |
| 禁用输入控件（`<textarea>` / 发送按钮） | Support | `0ms` | `240ms` | `opacity: 1 → 0.68`（**严禁连带淡化容器与 `#chat-lock-reason` 安全策略提示文案，以免损害 WCAG 对比度**） | Together（同源状态同步） |
| `DEC-016` 禁止中继聊天提示条 | Lead | `40ms` | `200ms` | `opacity: 0 → 1` + `translate3d(0, 4px → 0, 0)` | Overlap（+40ms 紧随胶囊） |

- **合成层属性**：仅 `transform`、`opacity`。
- **Token**：切换 `--gy-dur-normal`（`240ms`）`--gy-ease-out-quint`；旧胶囊退场 `--gy-dur-instant`（`100ms`）`--gy-ease-exit`。
- **中断与退出**：网络抖动导致 `Tier 0 ↔ Tier 2` 快速反复切换时，CSS `transition` 自动平滑插值，建议路径胶囊加 `150ms` 业务层展示防抖（**但 `DEC-016` 真实拦截裁决由 Rust 后端实时 fail-closed 执行，零前端延迟信任**）。
- **Reduced Motion**：禁 `±4px` 位移；胶囊文字、语义色与聊天置灰仅做 `≤ 120ms`（`var(--gy-dur-fade-reduced)`）`opacity` 交叉过渡。
- **不动什么**：聊天记录历史列表、未发送草稿文本内容、文件传输队列均保持绝对静止。

```css
.gy-tier-badge-label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  transition:
    opacity var(--gy-dur-normal) var(--gy-ease-out-quint),
    transform var(--gy-dur-normal) var(--gy-ease-out-quint);
}
.gy-tier-badge-label.is-swapping-out {
  opacity: 0;
  transform: translate3d(0, -4px, 0);
  transition-duration: var(--gy-dur-instant);
  transition-timing-function: var(--gy-ease-exit);
}

/* DEC-016 聊天区平滑退让置灰（不清空草稿）
 * 仅淡化被禁用的输入控件；严禁连带淡化 #chat-lock-reason / .gy-dec016-notice 安全策略提示文案，以免损害 WCAG 对比度。
 */
.gy-chat-composer {
  opacity: 1;
}
.gy-chat-composer :is(textarea, button) {
  opacity: 1;
  transition: opacity var(--gy-dur-normal) var(--gy-ease-out-quint);
}
.gy-chat-composer[data-relay-blocked="true"] :is(textarea, button) {
  opacity: 0.68;
}
.gy-dec016-notice {
  opacity: 0;
  transform: translate3d(0, 4px, 0);
  transition:
    opacity var(--gy-dur-normal) var(--gy-ease-out-quint),
    transform var(--gy-dur-normal) var(--gy-ease-out-quint);
}
.gy-chat-composer[data-relay-blocked="true"] .gy-dec016-notice {
  opacity: 1;
  transform: translate3d(0, 0, 0);
}
```

---

### 配方 8：模态 Sheet / 确认弹窗弹出与关闭

- **触发与门禁**：桌面端确认弹窗 / `HTTP 兼容档红字风险弹窗`（居中 Modal）；移动端 `390×844` 操作面板 / 详情抽屉（底部 Sheet）。频率：偶发；目的：**Spatial consistency + Focus isolation**（`apple-design §12`：“Dim to focus, separate to keep flow.”）。
- **双形态差异**：
  - **桌面居中 Modal**：`transform-origin: center`（非锚定触发器，居中豁免），`scale(0.96) + opacity: 0` → `scale(1) + opacity: 1`；
  - **移动端底部 Sheet**：沿屏幕底边 `translate3d(0, 100%, 0)` → `translate3d(0, 0, 0)`，**原路滑回底边退场**；支持 [§4.2](#42-移动端-390844-sheet-手势与橡皮筋物理) 1:1 拖拽关闭（`HTTP 兼容档红字弹窗` 除外！）。

| 元素 | 角色（Role） | 开始时间 | 时长 | 动效 | 关系（Relationship） |
| :--- | :--- | :---: | :---: | :--- | :--- |
| 背景遮罩 `.gy-backdrop` | Support | `0ms` | 入场 `240ms` / 退场 `180ms` | `opacity: 0 → 1` | Together（微差先起显出层次） |
| Modal 面板（桌面） | Lead | `20ms` | 入场 `240ms` / 退场 `150ms` | `opacity: 0 → 1` + `scale(0.96 → 1)` | Overlap（+20ms，与遮罩同家族） |
| Sheet 面板（手机 `390×844`） | Lead | `0ms` | 入场 `300ms` / 退场 `240ms` | `translate3d(0, 100%, 0) → 0`（无缩放） | Together（遮罩 opacity 与拖动进度单源绑定） |
| 弹窗内部按钮与段落 | Static | — | — | 随面板 Carry，**绝不二次错峰** | Static |

- **焦点管理与键盘无障碍（强制）**：
  - 打开前保存 `previousFocus = document.activeElement`；
  - 打开时将焦点移至对话框内安全首选控件（普通弹窗为标题或主按钮；**`HTTP 兼容档红字风险弹窗` 默认焦点落于“取消”按钮**，防止盲敲 `Enter` 误开不安全模式！）；
  - `Tab` / `Shift+Tab` 仅在弹窗内部循环（焦点陷阱 Focus Trap）；
  - `Esc` 关闭普通弹窗与 Sheet（红字确认弹窗按 `Esc` 等同“取消”）；关闭动画完成后恢复 `previousFocus?.focus()`。
- **合成层属性**：仅 `transform`、`opacity`。
- **Token**：Modal 入场 `--gy-dur-normal`（`240ms`）`--gy-ease-out-quint`、退场 `--gy-dur-fast`（`150ms`）`--gy-ease-exit`；Sheet 入场 `--gy-dur-sheet`（`300ms`）`--gy-ease-spring-gentle`（支持 `linear(...)` 无过冲平滑着陆；若需要更利落抽屉曲线请用已冻结 `--gy-ease-spring-snappy`，`--gy-ease-drawer` 仅为 §2.3 扩展建议，非核心冻结变量）、退场 `--gy-dur-normal`（`240ms`）`--gy-ease-out-quint`。
- **中断与退出**：关闭过程中可随时被再次打开请求打断（移除 `data-state="closing"` 即平滑反向弹出，无需等待退场完成）。
- **Reduced Motion**：Modal 与 Sheet 均禁 `scale` / `translateY`，仅保留 `≤ 120ms`（`var(--gy-dur-fade-reduced)`）纯 `opacity` 淡入淡出。

```css
.gy-backdrop {
  position: fixed;
  inset: 0;
  background-color: var(--gy-surface-overlay);
  opacity: 0;
  transition: opacity var(--gy-dur-normal) var(--gy-ease-out-quint);
}
.gy-backdrop[data-open="true"] { opacity: 1; }

.gy-modal-panel {
  transform-origin: center;
  opacity: 0;
  transform: scale(0.96);
  transition:
    opacity var(--gy-dur-fast) var(--gy-ease-exit),
    transform var(--gy-dur-fast) var(--gy-ease-out-quint);
}
.gy-modal-panel[data-open="true"] {
  opacity: 1;
  transform: scale(1);
  transition:
    opacity var(--gy-dur-normal) var(--gy-ease-out-quint),
    transform var(--gy-dur-normal) var(--gy-ease-out-quint) 20ms;
}

.gy-sheet-panel {
  transform: translate3d(0, 100%, 0);
  transition: transform var(--gy-dur-normal) var(--gy-ease-out-quint);
  touch-action: pan-x;
}
.gy-sheet-panel[data-open="true"] {
  transform: translate3d(0, 0, 0);
  transition: transform var(--gy-dur-sheet) var(--gy-ease-spring-gentle);
}
/* 拖拽 Track 期强制关闭 transition，保证 1:1 零滞后跟手 */
.gy-sheet-panel[data-swiping="true"] {
  transition: none !important;
}
```

---

## 7. 防反模式检查表与 60/120Hz 验证方案

### 7.1 防反模式对照表（`Review Format` 硬拦截清单）

| Before（严禁写法） | After（规范写法） | Why（原因） |
| :--- | :--- | :--- |
| `transition: all 240ms ease` | `transition: transform var(--gy-dur-normal) var(--gy-ease-out-quint), opacity var(--gy-dur-normal) var(--gy-ease-out-quint)` | `all` 会意外动画化布局属性；弱默认 `ease` 缺乏利落质感 |
| `transform: scale(0)` 入场 | `transform: scale(0.95); opacity: 0` | 物体不会从零体积凭空出现；`scale(0.95)` 自然克制 |
| 下拉菜单 / Modal 入场用 `ease-in` | 入场统一用 `--gy-ease-out-quint` | `ease-in` 起步迟缓，恰在用户最关注的瞬间拖延反馈 |
| 进度条 `transition: width 200ms` | GPU 滑轨 `transform: translate3d(...)` 或 `scaleX(...)` | 改 `width` 每帧触发 Layout + Paint |
| 批次折叠 `transition: height 250ms` | `transform` + `opacity` / 审慎 `clip-path`（禁用 `height`） | `height` 每帧重排整列兄弟元素，违反合成层白名单 |
| 拖动光晕动画化 `box-shadow` 或 `border-width` | 静态描边伪元素动画化 `opacity` + `scale` | `box-shadow` / `border-width` 每帧触发光栅化重绘 |
| 倒计时环用 `stroke-dashoffset` 动画 | 双半圆遮罩纯 `transform: rotate(...)` | 规避 SVG Paint 动画及严格 QA 合成层拦截 |
| 弹层动画化 `backdrop-filter: blur(0 → 20px)` | 静态保持 `backdrop-filter`，仅动画化 `opacity` 与 `transform` | 动态 blur 半径在 Safari/WebKitGTK 上极度耗费 GPU |
| 在列表父容器写 `--swipe-amount` / `--progress` | 直接在目标叶子节点写 `el.style.transform` | CSS 自定义变量可继承，导致全子树每帧样式重算 |
| `* { will-change: transform; }` | 交互前按需挂载并在 `transitionend` 后卸载 | 全局提升图层会急剧消耗显存并导致低端设备卡顿 |
| 弹窗开启时 `pointer-events: none` 锁死 UI | 动画期间全程可交互、可打断、可重定目标 | 用户意图优先于过渡动画播放 |
| 触发器 Popover 用 `transform-origin: center` | `transform-origin: var(--transform-origin)`（Modal 居中豁免） | 丧失空间因果来源 |
| 键盘快捷键 / `isComposing` 期间播放动效 | 立即无动画切换状态；IME 预编辑期禁动效 | 高频键盘动作动画显迟钝，IME 期间易打断候选词 |
| 未包裹 `@media (hover: hover) and (pointer: fine)` 的 `:hover` 位移 | 包裹媒体查询；`:active` 无需门控 | 触屏点击会触发幽灵 hover 状态 |
| `MismatchLocked` 使用晃动/弹性过冲 | 120ms 冷静停顿 + 静态高对比红框 + 64-hex 静止 | 安全阻断需严肃可信，而非轻浮游戏化反馈 |
| `@keyframes` 用于频繁连点的 Toast / 开关 | 改用 CSS `transition` 或 WAAPI 可打断取消 | `@keyframes` 中途重触发会跳回零点重播 |
| 仅靠颜色/摇动传达锁定或中继禁用 | 同步配清晰图标、文字与 `aria-live` | 满足色觉障碍、读屏与 Reduced Motion 100% 等价 |
| 校园网单批 >12 台设备仍逐台错峰 | 超过 12 台抑制错峰，同帧 `150ms` 淡入 | 防止排队等待感 |

### 7.2 验证边界与 60Hz / 120Hz 实测验证方案（诚实五态）

> **Phase 0 诚实声明**：本阶段在无头浏览器（headless Chrome / Firefox）中运行 `docs/phase0/workspace/checks/verify_ui_design_system.py` **仅能完成静态与 DOM 级验证**，绝不得将 headless 静态全绿宣称为“真机 120fps 丝滑通过”。

| 验证项 | 验证阶段 | 方法与判据 | 当前状态 |
| :--- | :--- | :--- | :--- |
| Token 命名与值双向一致（`tokens.json` ↔ `tokens.css`） | Phase 0（`T-006`） | `verify_ui_design_system.py` 自动化比对 | 待 Stage 2/3 执行 |
| 合成层属性白名单（禁 `transition: all` / `width` / `height` / `box-shadow` / `blur` 动画） | Phase 0（`T-006`） | CSS 正则/AST 静态扫描 + `--self-test` 注入拦截验证 | 待 Stage 2/3 执行 |
| `@media (prefers-reduced-motion: reduce)` 存在且覆盖关键动效 | Phase 0（`T-006`） | 静态扫描 + headless DOM `data-reduced-motion="true"` 切换校验 | 待 Stage 2/3 执行 |
| `1280×800` / `390×844` 零溢出、零 console 错、6 视图状态切换 | Phase 0（`T-006`） | Headless Chrome / Firefox 实跑 + 截图落盘 | 待 Stage 2/3 执行 |
| **60Hz（16.7ms）/ 120Hz（8.3ms）物理帧耗时 p95/p99 与掉帧率** | **Phase 1 真机门** | Chrome DevTools Performance + Animations 2–5× 慢放逐帧检查；`Frame Rendering Stats` 与 Layers 显存观察；模拟大文件哈希（CPU 繁忙）期间同步验证进度条与 Tab 切换不掉帧 | **`NotRun`（留待 Phase 1）** |
| **三端原生 WebView 手感（macOS WKWebView / Windows WebView2 / Linux WebKitGTK）** | **Phase 1 真机门** | 分别在三端实机运行，Linux 专项覆盖默认模式与 `WEBKIT_DISABLE_DMABUF_RENDERER=1`（核对 `[data-render-mode="software"]` 降级） | **`NotRun`（留待 Phase 1）** |
| **真机手机触屏拖拽 Sheet 跟手度、速度甩出与幽灵 hover 检查** | **Phase 1 真机门** | 局域网 IP 直连真机（Android Chrome + iOS Safari ProMotion 120Hz），验证 `touch-action`、橡皮筋阻力、44px 热区、中断反抓与次日复审（fresh eyes） | **`NotRun`（留待 Phase 1）** |

#### Phase 1 人工感官复核清单（Feel-check）
1. 在 DevTools **Animations 面板将播放速率降至 20%–50%**，逐帧拖动检查：弹窗遮罩与面板是否读作“同一物体”、`DEC-016` 胶囊切换与输入区置灰是否同步、倒计时双半环在 `50%` 交界处（`30s`）是否有 1px 接缝闪烁；
2. 连续快速点击 6 个视图 Tab、反复连点批次折叠头、在 Sheet 关闭一半时立即反向按住上拉——确认无卡死、无双实例叠影、无跳回原点；
3. 次日以新鲜视角重新体验一次高频传输流程：任何第 50 次操作时让你想跳过的动画，直接删减或缩短。

---

## 8. 参考来源与技能溯源

- **Apple Human Interface Guidelines（本机离线参考，已实读）**：
  - `apple-hig-reviewer/references/hig/motion.md`（*Best practices*、*Providing feedback*）
  - `apple-hig-reviewer/references/hig/accessibility.md`（*Mobility*、*Cognitive*、Reduce Motion 要求）
  - `apple-hig-reviewer/references/hig/gestures.md`（*Best practices*、*Standard gestures*）
  - `apple-hig-reviewer/references/hig/drag-and-drop.md`（*Providing feedback*、*Accepting drops*）
  - `apple-hig-reviewer/references/hig/progress-indicators.md`（*Best practices*）
- **全局设计工程与动效 Skills（已实读）**：
  - `animate/SKILL.md` 及 `RECIPES.md`（频率门禁、目的命名、工具阶梯、按压/锚点/Tooltip 延迟配方）
  - `choreograph/SKILL.md` 及 `RECIPES.md`（角色分派 Lead/Support/Decoration/Static、Together/Overlap/Sequence/Carry、一容器一入场、非均匀错峰、FLIP 脱流补位）
  - `animation-performance/SKILL.md`（8ms/16.7ms 帧预算、合成层分层、继承 CSS 变量陷阱、React state 陷阱、`will-change` 克制原则）
  - `gestures/SKILL.md`（Track/Release 两阶段模型、速度阈值、多指保护、pointer capture、`touch-action`）
  - `emil-design-eng/SKILL.md`（Sonner 原则、Review Format、`scale(0)` 禁止、`ease-in` 禁止、hover 门控）
  - `apple-design/SKILL.md`（WWDC *Designing Fluid Interfaces* Web 翻译：`damping/response` 物理参数、`rubberband`、`project` 动量投影、多感官与减少透明/增强对比协同）
- **GridYard-Next 仓库上下文**：
  - `docs/tasks/active/T-006-apple-ui-motion-spec-and-lab.md`（任务白名单与 §5/§6 指标）
  - `docs/decisions/DECISION-REGISTER.md`（`DEC-004` 五级连通、`DEC-006` Web 门户 64-hex 与 6 位 PIN、`DEC-016` 中继禁聊）
  - `docs/phase0/workspace/checks/P0-B1.py`（Linux `WEBKIT_DISABLE_DMABUF_RENDERER=1` 实测模式依据）
- **数值来源说明**：贝塞尔采样表与谐振子推导参考数组为本地 Python 解析复算（误差 <`1e-4`）；核心基线 `cubic-bezier(...)`、`--gy-dur-fade-reduced`、`--gy-dur-countdown` 及 `linear(...)` 渐进增强权威值均与 `docs/design/tokens.{json,css}` 1:1 对齐；`rubberband(0.55)`、`project(0.998)` 与速度阈值 `0.11 px/ms` 来自上述 `apple-design` / `emil-design-eng` 技能规范。
