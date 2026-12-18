# GridYard-Next 离线设计系统与动效实验室（`ui-design-system-lab`）

> `SPDX-License-Identifier: MIT OR Apache-2.0` · 任务卡 `T-006` Stage 2A 交付物

本目录是零外部依赖、零打包器、零 CDN 的离线交互原型，直接通过相对路径引用唯一权威 Token 文件 `docs/design/tokens.css`，用于验证浅/暗主题、三级材质降级（`glass` / `balanced` / `solid`）、`prefers-reduced-motion` / `data-reduced-motion="true"`、桌面 `1280×800` 与手机 `390×844` 零溢出布局以及全部 6 大核心界面安全/诚实交互契约。

## 目录结构

- `index.html`：零外链入口页（通过 `../../../../design/tokens.css` 直接加载权威 Token）。
- `styles.css`：100% 消费 `--gy-*` 语义/组件 Token；严格执行合成层白名单（仅动画化 `transform`、`opacity`、`clip-path`）。
- `tsconfig.json`：开启 `strict`、`noUncheckedIndexedAccess`、`exactOptionalPropertyTypes`、`noImplicitOverride`、`skipLibCheck: false`。
- `src/icons.ts`：纯本地内联 SF 风格细线 SVG 图标工厂（零 Emoji 主图标）。
- `src/data.ts`：对齐 `DEC-004`、`DEC-006`、`DEC-016` 与 `03-screens-and-security-ux-spec.md` 的离线测试数据。
- `src/state.ts`：类型安全状态、会话代次过滤、四重 IME 预编辑守卫与安全剪贴板回退。
- `src/dom.ts`：零 `any`、零非空断言 DOM 工具、Toast 管理、模态焦点陷阱与双半圆零 Paint 倒计时环驱动。
- `src/views.ts`：6 个视图（`radar`、`queue`、`trust`、`web`、`diag`、`settings`）、HTTP 红字 `alertdialog` 与拖入覆盖层。
- `src/main.ts`：全局控制胶囊、Roving Tabindex 键盘导航、`Esc` 分层退出栈、`dragDepth` 拖拽防闪与 `visibilitychange` 倒计时校准。

## 编译与运行

```bash
# 类型检查（零错误）
./target/phase0/tool-installs/typescript/node_modules/.bin/tsc \
  -p docs/phase0/workspace/prototypes/ui-design-system-lab/tsconfig.json --noEmit

# 编译生成浏览器原生 ES 模块至 dist/（已被 .gitignore 忽略）
./target/phase0/tool-installs/typescript/node_modules/.bin/tsc \
  -p docs/phase0/workspace/prototypes/ui-design-system-lab/tsconfig.json
```

本地预览建议以 `docs/` 为静态根目录启动只读本地 HTTP 服务，然后访问 `/phase0/workspace/prototypes/ui-design-system-lab/`（浏览器原生 ES 模块在静态 HTTP 下加载最稳定）。

## 契约锚点索引（对齐 `03-screens-and-security-ux-spec.md` §9）

- 根属性：`data-theme="light|dark"`、`data-material="glass|balanced|solid"`、`data-reduced-motion="true|false"`、`data-contrast="more"`、`data-viewport="desktop|mobile"`
- 视图面板：`data-view="radar|queue|trust|web|diag|settings"`（配合 `role="tablist"` / `role="tab"` / `aria-selected` / `role="tabpanel"`）
- 路径层级：`data-tier="0|1|2|3|4"`（含 `DEC-016` 中继/不可达禁用聊天输入与草稿保留）
- 信任状态：`data-trust-state="Untrusted|Pending|Trusted|Revoked|MismatchLocked"`
- 完整 64-hex 指纹：`data-fingerprint-raw="<64hex>"`（4 行 × 4 组 × 4 字符等宽零截断）
- 安全弹窗：`role="alertdialog"`（HTTP 兼容档红字确认：点遮罩不关闭、初始焦点在“保持 HTTPS 安全模式”、`Esc` 安全退出、未勾选前危险按钮禁用）
