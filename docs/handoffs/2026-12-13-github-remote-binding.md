# GitHub 远程绑定交接

- 用户授权：新仓已在 GitHub 创建、SSH 已由用户配置；本轮仅绑定连接，不提交、不推送。
- 本地目录：`/home/gy_ubuntu/QT_Code_gy/GridYard-Next`。
- 已有基线：`main`，HEAD `32c8b54f02943ce583332928be52a49c8d3949ca`；本轮没有初始化或创建提交。
- 本轮实际配置：添加 `origin = git@github.com:Gsheep0729/GridYard-Next.git`，fetch/push 两个地址核对一致。
- 旧仓远程复核：`git@github.com:Gsheep0729/GridYard.git`，未改动旧仓或全局 SSH/Git 配置。
- 连接验证：GitHub SSH 22 端口在认证前关闭（exit 255）；备用 `ssh.github.com:443` banner 超时（exit 255）；`git ls-remote origin` 同样在认证前失败（exit 128）。没有成功验证 GitHub 账号身份或仓库访问权限；不应据此判定密钥失效。
- 未执行：add/stage/commit/push、分支切换、Phase 0 微原型、任何校园探测、密钥替换或网络/代理配置变更。
- 收据：[逐命令输出与退出码](../phase0/results/2026-12-13-github-remote-binding.log)。终端中的其他辅助诊断输出未完整另存，不称为完整网络取证。
- 并行归属：核对期间发现另一会话正在搭建 Phase 0 公共工作区并维护 `docs/STATUS.md`、`2026-12-13-phase0-workspace.md`；没有覆盖或暂存该会话修改。
- 状态入口：为避免争写，`docs/STATUS.md` 留给其当前维护员；本轮连接结果仅记在本独立交接，不改任何门禁状态。
- 首轮下一动作（历史保留）：本地 origin 可继续使用；先恢复 SSH 通路，再运行严格主机校验的 `git ls-remote origin`。此交接不授权修改路由/代理、首次推送或发布。

## 用户要求重试后的验证

- 授权：用户明确要求“重试”；仅重试连接，不扩大为提交或推送授权。
- `ssh -T` 严格主机校验认证成功，输出 `Hi Gsheep0729! You've successfully authenticated, but GitHub does not provide shell access.`；exit 1 是 GitHub 不提供 shell 的正常结果，不是认证失败。
- `git ls-remote origin` 严格主机校验执行成功，exit 0，无引用输出；已验证 SSH 远程读取，远程未公布任何引用，与新建空仓状态一致。
- 结论：origin 已绑定，SSH 账号认证与远程读取已验证成功；首次推送与写权限未测试，不宣称已上传或已同步。
- [重试命令原始输出与退出码](../phase0/results/2026-12-13-github-remote-retry.log)。旧失败收据保留，不回写成成功。
- 没有修改全局 SSH/代理配置、旧仓、公共 STATUS 或他人 Phase 0 成果；仅新增本线重试收据并续记本交接。

## 2026-12-14 再次重试与 AGENTS.md 登记

- 授权：用户明确要求“重试”；仅重试连接，未提交、暂存、推送或切换分支，未改 SSH/代理/路由配置或密钥。
- 重试前失败（本次会话内）：未加额外选项的 `git ls-remote origin` 在认证前被关闭，报 `Connection closed by 198.18.0.84 port 22`；该次输出未另存收据，仅见会话记录。
- 重试：`ssh -T`（`BatchMode=yes`、`StrictHostKeyChecking=yes`、`ConnectTimeout=12`）输出 `Hi Gsheep0729! You've successfully authenticated, but GitHub does not provide shell access.`，exit 1 是 GitHub 不提供 shell 的正常结果，不是认证失败；同选项 `GIT_SSH_COMMAND` 下的 `git -C <新仓> ls-remote origin` exit 0、无引用输出，远程仍为空。当时 `github.com` 解析为 `20.6.7.17`。
- [本次重试原始输出、UTC 时间与退出码](../phase0/results/2026-12-14-github-remote-retry.log)。首次推送与写权限仍未测试，不宣称已上传或已同步。
- AGENTS.md 第 3 节新增第 5 条“Git 提交与推送经 SSH 进行”（用户指示）；其 SHA-256 由 `b8fb16710042d9449305b377c6338e6cc56afcfbc38bf843d3298185d32f7353` 变为 `c7dd493612deabbbd9d2d76befc7d2971d00461b0eb69139204adcdf916cafee`，公共 STATUS 指纹表尚未同步（仍登记 v1.2 与旧值）。
- 未修改公共 STATUS、`docs/specs/`、Oracle 或其他 Phase 0 成果。
