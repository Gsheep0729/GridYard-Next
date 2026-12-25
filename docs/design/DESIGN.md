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
- [x] 二维码底色或码块随深色主题反色/透明化，导致码块融进深色卡片、对比度趋近 1:1 无法扫描（二维码容器固定纯白底并保留 quiet zone 留白边，任何 `data-theme` 下均为白底深码）。
- [x] 深色主题未适配原生表单控件与滚动条配色（`color-scheme` / 滚动条 Token 缺失）：未勾选复选框呈实心白块形似已选中，亮白滚动条轨道在深色界面刺眼（未勾选态统一透明底+浅灰描边，勾选后才填色；滚动条轨道/滑块消费深色语义 Token）。
- [x] 用直接压低彩色按钮透明度/底色浓度的做法表达禁用态，造成浅粉底白字等低对比组合（禁用按钮改用中性灰底+高对比深灰/浅灰字，保持文字对比度 ≥ 4.5:1，不靠降不透明度糊掉文字）。
- [x] 同一错误/锁定提示在一屏多处重复粘贴，且文案宣称「已禁用/已锁定」而下方输入框、按钮与剩余次数仍呈可用态或口径互相矛盾（原因说明收敛到唯一主横幅并给出明确主恢复动作，同步真实置灰禁用关联控件、隐藏或改写剩余次数，全屏锁定/错误口径一致）。
- [x] 不可交互行只做局部置灰（仅状态标签灰、设备名与复选框仍高亮如常），让用户误判可直接勾选（禁用态作用于整行标题、复选框与辅助信息，仅保留指定的恢复入口如「去配对」高亮可点）。
- [x] 可点击的文字/链接动作复用禁用文字或静态说明的浅灰色（如「去配对」「复制目录路径」裸灰字），看起来不可点（文字动作使用链接/强调色或明确下划线与悬停反馈，与 `--gy-text-disabled` 及纯说明文字拉开层次）。
- [x] 指纹栅格把「首尾位置标记」与「差异高亮」叠在同一底色通道或同色图例上，全不同时互相覆盖、下方说明文案与实际高亮规则对不上（位置标记与差异标记用不同视觉通道如描边/角标与文字色区分，说明文案与图例严格对应真实高亮规则，常态图例不用彩色胶囊 Badge）。
- [x] 图标与动作真实语义相反或相邻不同动作共用同一图标（如「确认开启明文 HTTP」挂锁头、「发文件」用铅笔编辑图标），扫一眼误判功能（图标按真实语义取自 `icons_data.ts` 单源，加密与非加密、主确认与取消按钮在图标上明确区分或改用纯文字/警示图标）。
- [x] 面向用户的文案混入内部实现术语、开发排期/路线图预告、英文确认契约串，或正文引用的按钮名/同一目录的称呼在界面上对不上（如「后续版本接入」「平铺原子保存」「会话令牌」「禁用原 PIN」与弹窗矛盾；副标题只陈述当前用途与诚实口语边界，按钮引用与功能命名全端统一，原始契约串与枚举只进诊断导出）。
- [x] 短时长等待写成 `1:00` 这类 `m:ss` 格式并紧邻具体解锁时钟时刻，被误读为「下午 1 点」或「1 小时」（分钟以内的锁定/冷却直接写「剩余 N 秒」「请 N 秒后重试」，避免 `m:ss` 时长歧义）。
- [x] 次级配置动作抢占页面唯一主填充按钮，或只渲染孤立分区标题/超宽空灰底板而缺少对应控件、栅格蜷缩中央，呈现「未加载完」的残缺感（页面主按钮严格对齐 §3 唯一主行动约定，其余降级次级/幽灵/描边危险按钮；每个可见分区必须有完整可见且对齐的控件或明确折叠/未开放态，栅格容器宽度与列分布匹配内容）。
- [x] 输入框旁的操作按钮使用更小号按钮高度，与输入框视觉高度失衡显得像附属标签（输入行内主操作按钮统一使用标准控件高度并与输入框等高、垂直居中；紧凑小按钮只用于工具栏或卡片级动作）。
- [x] 邀请/票据读取后的核对摘要仍藏在默认折叠区，提交按钮却外露可点，用户未核对即可提交（解析成功后应在输入行下方内联展开只读核对摘要；字段校验未通过前禁用提交按钮，并以同一校验口径控制启用态）。
- [x] 运行期错误分支（如 `enterMismatch`）覆写静态 HTML 横幅正文时遗漏主恢复动作，导致唯一错误横幅缺少「怎么办」（所有调用点须统一保留「发生了什么 + 影响范围 + 主恢复动作」三段式文案，如「请关闭本页并回到电脑端核对地址与证书指纹，切勿输入 PIN」）。
- [x] 窄窗筛选栏将搜索框与紧邻的「搜索」按钮拆成同一平级 flex 行，窄视口下按钮折行落到下一行并与输入框分离（须将输入框与提交按钮包在同一不可拆分的内层 flex 组中；可点击次要操作如「停止」/「二维码」应使用清晰描边按钮而非低对比 ghost 样式，避免视觉上比相邻禁用按钮更弱）。
