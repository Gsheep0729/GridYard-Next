# Phase 0 公共交接：npm隔离配置最小修复（未重新签收setup）

- 日期：2026-12-13；仅公共`tools/environment.py`、README相关说明、此交接和STATUS。先保存本交接，再更新STATUS；不改checks/批准SHA、生命周期/锁/工具登记，不运行完整安全/完整setup或专项。
- 证据根 R=`docs/phase0/results/20261213T011918141762Z-public-npm-config-repair-69822c4baed4/`；既有原始Fail及旧交接不覆盖。`prewrite-and-focused-baseline.json`只核对本轮候选tools/README/check/STATUS，不全历史扫描或复制。

## 根因与最小变更

- 本ask明确指出旧`environment.py:28-34`将npm user/global配置都设为`/dev/null`。本轮原收据入口复现同一真实npm错误，R的`20261213T011918179865Z-npm-version-before-config-fix-3b94956b18ee/stderr.log:1-3`为 `Exit prior to config file resolving / cause / double-loading config "/dev/null" as "global", previously loaded as "user"`，exit1。
- `environment.py:33-34`现在固定为新仓`target/phase0/npm-config/user.npmrc`和`global.npmrc`。`:66-117`只在自有、无symlink父路径下创建0700目录及两份独占新建0600空常规文件；已存在对象只读检查uid/mode/nlink/size、空内容和路径身份，异常即拒绝，不截断/覆写/chmod既有文件，不读宿主配置。
- 两文件必须真实路径不同、inode不同、单硬链；通过目录FD和`O_NOFOLLOW/O_EXCL/O_NONBLOCK`拒绝符号链接和异常文件。`:169-186`环境构造调用该验证；`:189-218`仍比较原固定允许项，不增加变量、不允许调用方替换配置路径。官方registry、audit/fund/update关闭、代理和Git隔离策略不变。
- README仅同步npm相关说明；其他已Pass生命周期/锁/工具实现未改。environment当前SHA=`583bfd4f7a1a417ecd6b75f2762456d0d8b213d1195de1fdb0a927394dd7d7ca`，旧独立批准不自动覆盖新字节。

## 实际小诊断及边界

- 原始命令均是 `/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node /home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/npm --version`，经现有`receipt.py` CLI从新仓启动，child cwd为`docs/phase0/workspace`、timeout10秒。完整外层argv/cwd/时间/退出/日志在R的`before-npm-version-cli/`和`after-npm-version-cli/`四件收据；原始子命令四件收据各在R带时间戳目录，不硬编码返回值、不删除npm检查。
- 修复前真实CLI/子命令exit1；修复后R的`20261213T012621806071Z-npm-version-after-config-fix-1668a929368e/exit.json`为exit0，`stdout.log`逐字节为`10.9.3\n`、stderr为空，无timeout/interrupted/launch/capture/cleanup错误。它只是npm版本小诊断Pass，**不是安全集/完整setup/B5通过**。
- R的`environment-syntax/`真实exit0，仅AST/内存compile、无模块执行；`focused-postflight/`真实exit0，只读确认两份自有0600空常规文件、目录0700、不同inode（428899/428900）、单硬链，无symlink；前后记录环境变量名集合一致，仅两条配置路径值改变，registry与不遥测开关保持。
- 同一postflight确认check SHA仍`22aab0779e04523196a01e12a140b464624b0c3298b45db8fb043bfc02e9c39d`，其他公共tools/登记未变；没有修改独立候选表/批准表。非空/错误权限/归属/硬链/symlink拒绝分支本轮未做故障注入实测，不伪称负向验收通过。

## 当前事实与下一动作

- 旧安全18项Pass及独立批准按其当轮候选保留；旧完整setup真实Fail/20不追改。当前只解决npm版本小诊断，修改后安全集、完整setup、Rust编译、Rust运行、TS typecheck均NotRun；各专项仍NotRun，不能登记公共最小门Pass或自行转M1。
- 下一步由既设接续点交独立作者复核新environment字节和配置拒绝分支，必要更新其候选/批准信息后编排独立复验及完整setup；本维护员不改checks/批准SHA、不自动运行。仅完整真实exit0才登记公共最小门Pass并立即依既有授权转M1，后续M2a/b/c→M3a→M3b→B5→Linux B1→可用本地真实浏览器B4，不重复索取同一授权。
- specs/Phase1、Oracle、旧仓与外部平台/系统操作锁定；不提交/暂存/推送/换分支，无下载/网络/大负载。本轮维护收尾释放公共写入槽，不推定其他会话活跃。
