# GridYard-Next 视觉与工程防线契约（DESIGN.md）

> **用途**：Agent 修改任何 UI、CSS、文案、图标或静态门禁前的强制契约。与 [PRODUCT.md](PRODUCT.md) 配套；细则数值以 [tokens.css](tokens.css)（源：[tokens.json](tokens.json)）与 `docs/design/02-motion-and-interaction-spec.md` 为准，**本文不抄写全量色值**。

---

## 1. Token 使用规则

业务样式一律消费 Layer 2（语义）或 Layer 3（组件）变量，**严禁直接引用 `--gy-raw-*`**：

- **背景与表面**：`--gy-bg-{canvas,elevated,sidebar}`、`--gy-surface-{glass,glass-strong,solid,muted,overlay}`
- **边框与焦点**：`--gy-border-{subtle,strong,focus,glass,glass-outer}`、`--gy-focus-ring-{width,offset}`
- **文本**：`--gy-text-{primary,secondary,tertiary,inverse,disabled}`
- **强调与状态**：`--gy-accent-{primary,primary-hover,primary-active,primary-soft,text,on-primary}`、`--gy-status-{direct,holepunch,relay,server-relay,success,warning,danger,unknown}*`
- **排版与网格**：`--gy-font-{sans,mono}`、`--gy-text-{xs..2xl}`、`--gy-weight-{regular,medium,semibold,bold}`、`--gy-leading-*`、`--gy-tracking-*`、`--gy-space-0`～`--gy-space-12`（4/8 栅格）、`--gy-radius-{xs..2xl,pill}`
- **组件与尺寸**：`--gy-btn-*`、`--gy-card-*`、`--gy-badge-*`、`--gy-input-*`、`--gy-progress-*`、`--gy-pin-cell-*`、`--gy-fp-*`、`--gy-sheet-*`、`--gy-touch-min`、`--gy-topbar-height`、`--gy-sidebar-width`、`--gy-content-max-width`
- **动效**：`--gy-dur-{instant,fast,normal,slow,sheet,fade-reduced}`、`--gy-ease-*`。**严禁缩短 `--gy-dur-countdown: 60000ms`**；仅动画合成层属性 `transform` / `opacity` / `clip-path`。

主题（`data-theme`）、材质（`data-material`：玻璃/均衡/纯色）、对比度（`data-contrast`）、降动效（`data-reduced-motion`）由 `tokens.css` 自动切换，组件不写死分支色。

**`px` 例外口径**：颜色、圆角、字号、`padding` / `gap` / `margin` 强制 Token 化；**布局容器宽度（如 `56px`/`280px`/`320px`）与媒体查询断点允许直接写 `px`**（同步允许 `0`/`1px`/`2px` 边框与焦点环）。

---

## 2. 图标与二维码资产

- **唯一图标数据源**：`apps/web-ui/shared/icons_data.ts`（纯数据、无 DOM/React）；`shared/icons.ts`（DOM 工厂）与 `desktop/icons.tsx`（React 包装）仅作渲染器，`portal/icons.ts` 复用 shared。
- **规格**：常规图标 `viewBox="0 0 24 24"`、`stroke-width: 1.6`、圆头圆角、`currentColor`，尺寸仅 `16`/`20`/`24`；品牌图标 `viewBox="0 0 256 256"` 且保留 `docs/design/brand/gridyard-mono.svg` 官方双 path；favicon 保留 `%23FAFAFA` 与 `%2318181B`（禁 `currentColor`）。
- **离线二维码（B10）**：零运行时依赖，**静态 vendor 经过验证的 MIT 极简单文件实现**（如 Nayuki `qrcodegen` TS 版）并登记至 `THIRD_PARTY_NOTICES.md`；**严禁从零手写 Reed-Solomon 纠错逻辑**。明文 HTTP 兼容档**严禁**生成二维码。

---

## 3. 视觉克制、单主按钮与层级

1. **中性底色**：90% 面积保持中性灰阶，高饱和色专供语义状态（直连/中继/锁定）与主行动。
2. **每屏最多 1 个主填充按钮**（Primary Filled）：会话=`发送`、群发=`发送给 N 台设备`、文件管理=无（目录与行内高频主动作使用次级按钮）、手机传文件=`开启/关闭手机传文件`、设置=无；其余降级为次级或幽灵按钮。
3. **Badge 仅用于异常或待办**：允许挂载于身份不一致、待接收、未读数、经中继、PIN 锁定；`已配对`、`直连`、`实色`、`DMABUF 已禁用` 等正常/默认态**禁止挂彩色徽章**，顶栏不挂默认态胶囊。
4. **禁套娃卡片与装饰物**：靠背景明度差与 1px 细分割线分区，阴影仅留给浮层；禁装饰性左侧彩条、发光、渐变、脉冲与 Emoji 功能图标。
5. **等宽防抖与零布局抖动**：IP、端口、速率、延迟、哈希、倒计时、文件大小、路径与接收时间强制 `--gy-font-mono` + `tabular-nums`（普通下拉菜单禁用等宽）；选中态**严禁改 `font-weight`**；为 hover/selected/loading 预留占位。
6. **指纹默认折叠披露与零截断栅格**：常规配对弹层、「我的设备」Sheet、「设备详情」检查器及询问/名片预览卡默认以 **6 位配对码 / 设备名** 为主，完整 64 位指纹收纳在可展开下拉栏（文案固定：`展开核对完整设备指纹（64 位）`），展开后以完整 4×4 `FingerprintGrid` 零截断展示；单元格仅含 4 位 hex，差异靠 class 与 `aria-label` 表达，**严禁追加 ` [≠]`** 撑宽列宽。**例外（保持默认展开）**：`身份不一致锁定` 高危对比弹窗、`手机传文件` 证书核对区。
7. **视口与弹窗纪律**：关键流与配对弹窗适配 `1280×800` 首屏、`760×540` 窄窗与门户 `390×844`；**禁止嵌套弹窗**（二次确认走内联展开或步骤切换）；表单控件统一自定义样式。

### 3.1 「文件管理」列表与筛选视觉规范

- **扁平单层分区**：顶部接收目录条、检索与筛选条、时间分组主列表均以 1px 细分割线与底色明度差区隔，**严禁卡片套娃**。
- **克制按钮层级**：整页无主填充按钮；`打开下载目录` 与行内主动作 `打开所在文件夹`（只定位不执行）统一使用次级按钮，其余动作（`更改目录`、`转发`、`复制路径`、`移除记录`、`清除失效记录`）使用幽灵或链接按钮。
- **类型图标单源零 Emoji**：`文档 / 图片 / 音视频 / 压缩包 / 文件夹 / 其他` 均使用 `icons_data.ts` 的 `24×24`、`stroke-width: 1.6` 线性图标，严禁 Emoji 替代。
- **筛选防抖与等宽对齐**：7 类标签与来源/排序下拉切换选中态时**严禁改变 `font-weight`**；文件大小、目录路径、接收时间强制 `--gy-font-mono` + `tabular-nums`。
- **失效文件诚实态**：磁盘缺失文件行降低不透明度灰显并文字标注 `文件已移动或删除`，隐藏/禁用打开与转发操作，仅提供 `清除失效记录`；存在失效项时在筛选区分割线下方提供批量清除入口。
- **双向响应式**：`1280×800` 单行舒展对齐；`760×540` 下目录条、筛选栏自动换行，文件行操作区纵向落位，无横向滚动溢出；全部文案严禁源码/内部术语泄漏。

---

## 4. `z-index` 层级与 Toast 铁律

- **目标栈序**：`--gy-z-base(0) < --gy-z-sticky(100) < --gy-z-popover(200) < --gy-z-toast(250) < --gy-z-modal(300)`。
- **已知待修**：当前 [tokens.css](tokens.css) 为 `--gy-z-modal: 300; --gy-z-toast: 400`（倒置）；修改时须同步 `tokens.json` 与 `tokens.generated.ts` 并通过校验脚本。
- **高危模态隔离**：`alertdialog`（身份不一致吊销、明文 HTTP 确认）打开时，普通 Toast 只排队不渲染，严禁遮挡确认区域。
- **Toast TTL**：对齐 `4000ms`（修复现 `2600ms`）；涉及错误恢复的动作优先内联在卡片或持久横幅，不靠一闪而过的 Toast。

---

## 5. 修正后 G1–G14 自动化门禁清单

保留现有 7 项静态红线（零 `any`、零外链、Token CSS+合成层、零“安全”、`ipc_schemas` 退役+`60000ms`、IME/toast/relay summary、品牌图标），增量门禁如下（首次以“只减不增”基线落地，重构完成切硬拦截）：

| ID | 门禁 | 规则摘要（确定性、零外部依赖） | 落点 |
| :--- | :--- | :--- | :--- |
| G1 | 禁源码泄漏 | 用户可见文案禁 `DEC-\d+`、`::`、`fail-closed`、`u64`、`R3`、`observedFacts`、`claimedRootCause`、`pairing_id`、`ticket_id`、`mac_hex`、`expires_at_ms`、`MismatchLocked`、`StoreCorruptOrUnreadable`、`gridyard-[a-z-]+`、`Tier\d` | `static_hygiene` |
| G2 | 禁装饰性分隔符拼词 | 仅禁止词间 ` · `、` \| `；**允许正常使用 `/`**（如 `3 / 10`、`MB/s`、`Wi-Fi/网线`） | `static_hygiene` |
| G3 | 禁 Emoji 功能图标 | 用户可见文本禁 `\p{Extended_Pictographic}` | `static_hygiene` |
| G4 | 禁内联样式 | `.tsx` 禁 `style={{`；白名单仅限写入 `--gy-*` CSS 自定义属性 | `static_hygiene` |
| G5 | 核心属性 Token 化 | **仅对颜色、圆角、字号、`padding`/`gap`/`margin` 强制 Token 化**；**允许布局容器宽度（`56px`/`280px`/`320px`）与媒体查询断点用 `px`**，及 `0`/`1px`/`2px` 边框与焦点环 | `static_hygiene` |
| G6 | 图标单源 | 除 `icons_data.ts` 与 favicon data-URI 白名单外禁内联 `d="`；双端图标名集一致；官方品牌双 path 与 favicon 色值断言保留 | `static_hygiene` |
| G7 | 层级不变量 | `--gy-z-toast < --gy-z-modal`；`alertdialog` 打开时 Toast 只排队 | `components` |
| G8 | Toast TTL | `TOAST_AUTO_DISMISS_MS === 4000` | `components` |
| G9 | 指纹栅格不撑宽 | `FingerprintGrid` 单元格仅 4 位 hex，无 `[≠]` | `components` |
| G10 | 禁截断身份 | 渲染路径禁调 `shortPeerId`（仅日志/测试允许） | `static_hygiene` |
| G11 | 群发信任门禁 | `canSelectFanoutPeer` 仅对 `Trusted` 且信任库可读返回真（注：会话页支持未配对拖入待发，见 `PRODUCT.md` §4） | `components` |
| G12 | HTTP 兼容弹窗带 HTTPS 地址 | 传入 `portal.urls` 时渲染带端口的 `https://…:<port>`；明文档不渲染二维码 | `components` |
| G13 | 默认态无彩色徽章 | `Trusted` / `Tier0` 不输出彩色徽章 class | `static_hygiene` |
| G14 | 门户固定声明 | dist 保留终点诚实句、风险条目、60s 锁文案、无“安全”，并与 `--check-portal` 字节一致并存 | `static_hygiene` |

**体积与测试纪律**：单个视图文件 ≤600 行；测试优先覆盖主路径与 5 类高危异常流（锁定、断网/离线按需探测、不支持的文件系统、中继禁聊、门户 PIN 锁定），不做 63 格机械断言。

---

## 6. Agent 审查工作流与 Anti-Patterns 回写

- **唯一主审查器**：仓内离线清单 `docs/design/DESLOP_REVIEW.md`（Phase 0 生成）；**UI 任务期间禁止叠加多个全局设计类 Skill**（如 `frontend-design` 与本 Token 体系冲突），仅动效专项卡可显式引用 `animation-performance` 且以 `02` 规范为准。
- **截图闭环**：独立干净会话按“普通大学生”视角审查 `1280×800`、`760×540` 与门户 `390×844` 截图；每次修复新问题后，在下方回写一条 Anti-Pattern，能自动化的同步追加门禁。

### Anti-Patterns（已知存量 + 后续评审回写区）

- [x] Toast 压在模态框之上（已修复：`tokens.json`/`tokens.css` `--gy-z-toast: 250 < --gy-z-modal: 300`，且 `alertdialog` 打开时 `ToastStack` 只排队不渲染；G7 守卫）。
- [x] 指纹差异组追加 `" [≠]"` 破坏 4×4 等宽对齐（已修复：`components.tsx` `FingerprintGrid`/`MismatchRevokeDialog` 仅留 4 位 hex，差异经 class 与 `aria-label` 表达；G9 守卫）。
- [x] 群发复选框不检查配对/锁定态（已修复：`views.tsx` 接入 `canSelectFanoutPeer` 并显示禁用文字原因与跳转按钮；G11 守卫）。
- [x] 顶栏常驻默认态胶囊与 ` · ` 拼词（已修复：`main.tsx` 淘汰旧顶栏默认态胶囊，改左侧 56px 5 入口导航轨；桌面端/shared G2=0）。
- [x] 错误横幅与表单直接渲染内部枚举/字段/决策号（已修复：清理 `main.tsx`/`components.tsx`/`views/*`/`shared/{error_catalog,trust_state_view,conn_tier_badge}.ts`，桌面端/shared G1=0）。
- [x] `gy-card` 内再套 `gy-card-muted` 卡片套娃（已修复：5 视图与检查器全改 `.gy-flat-panel` + `1px` 分割线与背景明度差，零套娃卡片）。
- [x] 缓存显示离线就锁死发送按钮（已修复：`ConversationTimelinePane.tsx` + `main.tsx` 保持发送按钮可点，点发按需触发探测、2.5s 未连上诚实标「未发送（对方不在线）」并保留草稿）。
- [x] 把虚拟网卡 IP（Docker/WSL/VMware/TUN/Tailscale）排在推荐物理 IP 前面（已修复：`partitionLanCandidates` 与 `MyDeviceSheet` 置顶 `recommended` 物理 IP，虚拟/链路本地地址默认折叠）。
- [x] 从零手写 QR Reed-Solomon 纠错算法，或为明文 HTTP 兼容档生成二维码（已修复：全端复用 vendored MIT `qrcodegen.ts` 与 `shared/qr.ts`；`PhonePortalView` 明文 HTTP 兼容档严禁生成二维码）。
