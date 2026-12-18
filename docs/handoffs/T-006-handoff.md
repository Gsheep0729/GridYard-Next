# 任务交接：T-006 Apple 级统一 UI / 动效规范与离线交互实验室

- **分支**：`feat/t006-apple-ui-motion-spec-and-lab`（基于 `main`，未执行 `commit/push/merge`）
- **状态**：`Pass`（Round 1 修复 + Round 2 双独立复审均 **0 `BLOCKING`**，主控完成最终验收定版）
- **日期**：`2026-12-19` ｜ **范围**：仅新增 `docs/design/`、`ui-design-system-lab/`、`verify_ui_design_system.py`；Phase 0 禁区与 6 份核心基线零变动

## 1. 权威规范索引（`docs/design/` 5+1 齐全）

| 文件 | 角色与定版口径 |
| :--- | :--- |
| [README.md](../design/README.md) | 接入指南、`data-*` 根属性契约与 6 条视觉/动效强制红线 |
| [01-visual-foundation-and-tokens.md](../design/01-visual-foundation-and-tokens.md) | 三层 Token、中英零外链字体、`tabular-nums`、三级材质降级、同心圆角、130 组对比度实算 |
| [02-motion-and-interaction-spec.md](../design/02-motion-and-interaction-spec.md) | 物理动效体系、合成层白名单、可中断手势、Reduced Motion 矩阵与 8 组专属编排配方 |
| [03-screens-and-security-ux-spec.md](../design/03-screens-and-security-ux-spec.md) | 6 核心界面（`1280×800`/`390×844`）、`DEC-004`/`DEC-016` 状态机、错误映射与键盘/IME 规范 |
| [tokens.json](../design/tokens.json) / [tokens.css](../design/tokens.css) | `:root` 311 变量、暗色 81 变量（双块逐字一致）、7 时长 + 6 缓动、130 组 WCAG 配对 |

- **离线实验室**：`docs/phase0/workspace/prototypes/ui-design-system-lab/`（直链 `../../../../design/tokens.css`，零 npm 依赖，TS 7.0.2 严格模式，`dist/` 忽略）
- **QA 检查器**：`docs/phase0/workspace/checks/verify_ui_design_system.py`（纯 stdlib，兼容 `python3 -I`，含 RFC 6455 CDP 与 PNG 像素防空白）

## 2. 子智能体清单与模型一致性确认（全部 `Model: "inherit"`，零降级）

| 阶段 | 角色 | 类型 | 会话 ID | 模型 |
| :--- | :--- | :--- | :--- | :--- |
| 1A | `Design-Token-Architect` | `self` | `2c05f082-2d8e-4b29-97fd-9764c4a28181` | `inherit` |
| 1B | `Motion-Choreographer` | `self` | `6ebc1e14-703a-41db-95ee-e8d68049e2e5` | `inherit` |
| 1C | `UX-Security-Designer` | `self` | `ebaf93ff-ad7a-41db-95ee-e8d68049e229` | `inherit` |
| 1B 校准 | `Motion-Spec-Harmonizer` | `self` | `f26ff777-a8c3-41bc-b114-84e5e3ad0fe9` | `inherit` |
| 2A | `UI-Lab-Builder` | `self` | `a2f4f490-d013-480c-ac48-8f5f3dc004a9` | `inherit` |
| 2B | `UI-QA-Checker-Author` | `self` | `92cb1237-8b1f-4b74-b1ff-e6fb33732e84` | `inherit` |
| 2B 修1/2 | `UI-QA-Checker-Fixer` (×2) | `self` | `567ac6a6-a190-48cd-93f4-0b9f67c5b6c2`, `4b5aae10-cd80-43f8-b389-3d5a99bdec04` | `inherit` |
| 4 R1 | `Visual-Critic` / `Design-Auditor` | `research` | `3b5a56bf-a0d6-457d-963f-b901c85d47bd`, `898f28a2-363b-4a84-885b-59f291795ede` | `inherit` |
| R1 修复 | `UI-Lab-Fixer` / `UI-QA-Checker-Round1` / `Motion-And-Docs-Polisher` | `self` | `4b4c11f8-ac15-4f12-afb2-c5b4e95f8fbb`, `b8d23fc1-f98f-48aa-9d63-4e8ce2bcfb50`, `413e9d48-d45d-4084-b0b7-a233cfcf28c4` | `inherit` |
| 4 R2 | `Visual-Critic-R2` / `Design-Auditor-R2` | `research` | `c5bc44d1-e7b1-49be-8966-a6979ccea4ab`, `bdc19469-8732-4d6a-b907-9237aa58b556` | `inherit` |

> 各规范与实现代理均先实读 `~/.gemini/config/skills/` 对应全局 Skill（`apple-design`、`apple-hig-reviewer`、`design-system`、`frontend-design`、`animate`、`choreograph`、`animation-performance`、`gestures`、`emil-design-eng`）；主控与 `Design-Auditor*` 未读取任何 PNG，`Visual-Critic*` 仅返回纯文本。

## 3. 验收命令与退出码（均在 Round 2 / 静默态实测）

| 命令 | 退出码 | 核心指标 / 证据路径 |
| :--- | :---: | :--- |
| `python3 -W error -m py_compile docs/phase0/workspace/checks/verify_ui_design_system.py` | `0` | 零警告 |
| `python3 -I docs/phase0/workspace/checks/verify_ui_design_system.py --self-test` | `0` | `22/22 Pass`（`target/phase0/t006-runs/self-test-r2.json`） |
| `python3 -I docs/phase0/workspace/checks/verify_ui_design_system.py --root "$PWD" --output-dir target/phase0/t006-runs` | `0` | `6/6 Pass`（`target/phase0/t006-runs/result.json`） |
| `python3 -I docs/phase0/workspace/checks/verify_phase0_prototypes.py --root "$PWD" --json` | `0` | Linux `11/11 Pass`，`M2` 核心门如实 `Blocked`（`target/phase0/t006-runs/verify_phase0_prototypes.json`） |
| `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only ...` | `0` | `18/18 Pass`，`allSafetyFailures=[]`（已归档 `target/phase0/archive/20261218T201557Z-P0-SETUP-safety-t006-final`；首次因并行编辑触发变更检出 `exit 20`，静默重跑 `exit 0`） |
| 5 个 `docs/phase0/field-kit/*.py` (`--self-test` / `--dry-run`) | 全 `0` | `fk1..fk5` 全过 |

## 4. 关键量化指标与浏览器矩阵

- **Token 与对比度**：`:root` 311 / 暗色 81（双块逐字一致）；130 组 WCAG 2.1 实算全过（文字最低 **`4.71:1`** `light.text-disabled-on-muted`，UI 最低 **`3.36:1`** `light.border-strong-on-muted`）。
- **合成层与动效**：20 条 `transition` + 13 处 `@keyframes` stop 全合规；`--gy-dur-fast`/`normal` 在 Reduced Motion 下收至 `0.01ms`，保留 `--gy-dur-fade-reduced: 120ms` 与安全锁 `--gy-dur-countdown: 60000ms`。
- **零外链与 TS**：扫描 16 文件，`exemptionsCount: 2`（仅 `src/icons.ts:5` 与 `dist/icons.js:4` 标准字面量 `http://www.w3.org/2000/svg`）；TS 7.0.2 `--noEmit` 与编译均 `0`（零 `any`）。
- **浏览器矩阵**：Chrome `142.0.7444.175`（6 视图、`1280×800` 与 `390×844` 零溢出、12/12 触控 `≥44px`、`DEC-016`/部分失败默认折叠 `height=0`+展开 10 条 `progressbar`/64-hex 错配/HTTP 弹窗/R3/备份隔离/PIN 锁 `60s→57s` & 弧旋转 `0.03°→16.95°`/全视图 Toast `0` 遮挡、`consoleWarnings=[]`）；Firefox `143.0.3` 无头渲染烟测 `Pass`（右侧工作区 `nonBgRatio=0.4527`、`distinctBuckets=202`）。
- **截图目录**：`target/phase0/t006-runs/screenshots/`（13 张 PNG：`desktop-{light,dark}`、`queue-batch{,-expanded}`、`trust-mismatch`、`http-warning-modal`、`diag-r3`、`mobile-portal{,-pin}`、`mobile-trust-mismatch`、`trust-pin-lock{,-mid}`、`firefox-smoke`）。

## 5. 双独立复审摘要与主控最终定版规范

- **R1 → R2 收敛**：R1 `Visual-Critic` 检出 3 项阻断（Firefox `@starting-style` 主区空白、`.batch-items` 覆写 `[hidden]`、残留 Toast 遮挡手机按钮）及 `Design-Auditor` 6 项 `SHOULD_FIX`（`icons.ts` 拆分字符串、3 进度条缺 ARIA、检查器未展开校验、PIN 锁态重摇、魔法时长、`02` 旧变量与 `0.56` 示例）；R1 修复后 R2 全部闭环：**`Visual-Critic-R2` = `Pass with minor polish`（0 `BLOCKING`）**，**`Design-Auditor-R2` = `Pass with minor info`（0 `BLOCKING`）**。
- **主控最终定版（供 Phase 1 `apps/web-ui` 强制遵循）**：
  1. **UI 与材质**：单一权威 `tokens.css`，浮层才用毛玻璃（高危弹窗必用实底 `--gy-surface-solid`），内容卡零模糊；Linux `WEBKIT_DISABLE_DMABUF_RENDERER=1` 强制 `data-material="solid"`；每视图仅 1–2 个主蓝操作；禁用 `overflow: hidden` 静默裁切安全指纹；全局设 `scroll-padding-top` 避让 sticky 顶栏；窄屏横滚条隐藏加边缘渐隐并居中激活项。
  2. **动效与无障碍**：仅动画 `transform`/`opacity`/审慎 `clip-path`（零 `transition: all`/零 `width`/`height` 进度条，零魔法时长）；根属性统一 `data-reduced-motion="true"`（保守优先）；首屏严禁 `@starting-style { opacity: 0 }`；Toast `2.6s` 自动回收、上限 2、切视图清理；锁态摇动按 nonce 仅播 1 次；`--gy-dur-countdown: 60000ms` 永不缩短。
  3. **用户操作与业务逻辑**：`Tier 0–4` 严格依 `DEC-004`；`DEC-016` 非直连禁聊置灰保留草稿、提示文案严禁随禁用框降对比度；`generation` 单调丢弃旧事件；10 文件批次默认折叠明示部分失败不回滚、`DiskPublishUnsupportedFs` fail-closed 无强行覆盖；完整 64-hex 4×4 双侧错配交叉高亮（动态差异计数）；PIN 错 5 错锁 60s 镜像后端；HTTP 兼容档红字 `alertdialog` 默认聚焦安全按钮且禁点遮罩关；R3 事实/未知双分零臆测；备份排除私钥与 `trust_pins.json`；聊天/重命名/PIN/搜索全覆盖四重 IME 守卫。

## 6. 卫生核验与诚实未覆盖项

- **卫生核验**：6 份基线 SHA-256 与 `STATUS.md` §3 完全一致；`git status` 仅新增白名单文件（`docs/tasks/` 与已追踪源码零修改）；零残留 headless Chrome/Firefox 进程。
- **诚实未覆盖项（留待 Phase 1 / 实机）**：真实 WebKitGTK / macOS WKWebView / Windows WebView2 毛玻璃降级与 60/120Hz 实帧率、真实 fcitx5/IBus 候选窗、iOS Safari、`trust-pin-lock` 后半程 `<30s` 截帧、390px 第二指纹面板 `c742 [≠]` 入镜截图及 `.fp-group` 移除 `overflow: hidden` / `scroll-padding-top` / 移动端隐藏滚动条等 R2 `POLISH-1..3` 与 `MINOR-1..4` 实验室细节；静态正则对拆分字符串存在盲区（已由 `exemptionsCount: 2` + CDP 网络日志 + 说明文字诚实披露）；Firefox 仅作渲染像素烟测（交互断言于 Chrome CDP 完成）；`verify_ui_design_system.py` 后续可将 `js_inspect_toasts` 全量置 `fail_on_overlap=True` 并校验 `scaleX` 与 `aria-valuenow/100` 一致性。
