# Git 首次提交推送与宪章 SSH 条款交接

- 日期：2026-12-14；用户明确授权“表里的清理和 STATUS 同步现在做，然后提交推送”。本交接先于 STATUS 更新与提交写入。
- 范围：仅权限位规范化、`.gitignore` 两处、AGENTS.md 指纹同步与本交接；不改任何源码、检查器、收据内容或门禁状态。

## AGENTS.md v1.3

- 第 3 节新增第 5 条“Git 提交与推送经 SSH 进行”（用户指示，经过见 [GitHub 远程绑定交接](2026-12-13-github-remote-binding.md) 的 2026-12-14 节）。SHA-256 由 `b8fb16710042d9449305b377c6338e6cc56afcfbc38bf843d3298185d32f7353` 变为 `c7dd493612deabbbd9d2d76befc7d2971d00461b0eb69139204adcdf916cafee`，STATUS 指纹表同步为 v1.3。
- 其余五份核心文档内容未变，权限位恢复后复核一致：ADR-001 `79239c438d7a…`、phase0 手册 `03ef264b4d1e…`、闭环矩阵 `218e638aad5b…`、Oracle README `5609c9804f6f…`、THIRD_PARTY_NOTICES `ef5348c6b6e0…`。

## 提交前清理（内容零变更）

- 方法：对将入库的全部 4428 个文件，按“相对路径 + 文件 SHA-256”计算总摘要，修改权限位后重算；两次均为 `eb44307e5e8fa267ed5671794574c307bd0c97f311e7aafcc8b29bcf3e242803`。
- 权限位：4388 个无 shebang 文件去掉可执行位，其中已跟踪 24 个恢复为与索引一致的 644，`git diff --summary` 的 mode change 由 24 条降为 0。保留可执行位的 21 个文件全部带 shebang：`tools/` 7 个、`checks/` 3 个、历史收据内 `wrapper.sh`/`static-review.py` 11 个。18 个 0600 文件未动。
- `.gitignore`：新增 `__pycache__/`，`tools/__pycache__/receipt.cpython-312.pyc` 不再入库（文件本身未删除）；为交接引用的 3 份顶层收据日志加例外。

## 提交与推送

- 身份：提交命令以 `-c user.name` / `-c user.email` 使用用户全局配置中的身份；代理 shell 的 `HOME` 不是用户真实目录，直接读不到该配置。未改任何 git 配置。
- 提交 1：除 `prototypes/m3a-https/` 外的全部内容（Phase 0 工作区、检查器、M1/M2 原型、收据、交接、STATUS）。
- 提交 2：M3a 半成品 5 个文件；缺 `src/client.rs`，尚不能构建，属 WIP，不是可验收原型。
- 远程 `origin` 为 SSH 地址。本文件入库时推送尚未发生，推送结果以会话回执与本地原始日志 `docs/phase0/results/2026-12-14-git-commit-push.log`（推送后生成、被忽略、不入库）为准；本文件不自证推送成功。

## 未覆盖

- 未补 M1 登记缺口，未改任何门禁状态；未构建、未跑 gate；未核实远程仓库可见性。
- 敏感信息只做了模式扫描（私钥块、PIN/令牌字面量、Bearer、常见令牌前缀、SSH 公钥、带凭据 URL 均 0 命中），不是保证；收据含本机绝对路径与用户名。
