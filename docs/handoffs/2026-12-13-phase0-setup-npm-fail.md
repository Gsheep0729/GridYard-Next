# Phase 0 公共交接：安全通过，完整setup在npm版本命令失败

- 日期：2026-12-13；本轮只读对账并维护本交接/STATUS，不运行验收、构建或专项，不修改实现/checks。
- 先保存本交接，再更新STATUS；历史交接和原始结果不覆盖，不复制日志，不做全历史对账，不新建计划。

## 本次已存原始结果（非本维护员重跑）

- S=`docs/phase0/results/20261213T010041918754Z-P0-SETUP-safety-73d8aa4cbca6/`。
- S的`exit.json:2-16`保存命令 `/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/checks/P0-SETUP.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --output-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results --safety-only`，01:00:41.921511至01:02:44.787644 UTC、真实exit0。`result.json:7-122`登记18项全Pass、35条独立命令，仅安全小负载通过。
- 本ask提供独立批准`approved=true、blockers=[]`；这是对所审候选的独立批准，不是完整setup或Phase 0通过。本维护员未改批准表、未自行重跑或重新签收安全集。
- F=`docs/phase0/results/20261213T010448455321Z-P0-SETUP-full-e4aa0067b388/`。
- F的`exit.json:2-15`保存同一独立脚本、同一root/output-dir参数但不带`--safety-only`的完整运行，01:04:48.457782至01:06:52.553148 UTC、真实exit20。`result.json:3,7-136`登记full-independent **Fail**，内部安全18项Pass、39条独立命令；不能因安全通过登记公共最小门通过，也不能把完整Fail改Blocked/未执行。

## 当前具体失败与未运行项

- F的`result.json:134-136`停在`33-case-npm-version-97d677`。该案`command-stdout.log:1`及`public/20261213T010652340170Z-independent-command-f7f95b8ad539/exit.json:2-7,29-37`保存实际命令 `/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node /home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/npm --version`，workspace cwd、exit1，无timeout/interrupted/launchError/captureErrors。
- 该公共收据`stderr.log:1-3`为 `Exit prior to config file resolving` / `cause` / `double-loading config "/dev/null" as "global", previously loaded as "user"`；stdout为空。外层`command-stderr.log`为空，不等于npm没有错误。当前具体阻塞是npm配置重复载入；本轮不定位源码归属、不改配置凑绿。
- **Rust编译：NotRun；Rust运行：NotRun；TS typecheck：NotRun**（F的`result.json:117-119`）。`:129-132`仅有rustc/cargo/node版本输出，TS六文件指纹在`:121-128`，均不等于编译/运行/typecheck通过。
- 旧canary假阴性按本ask输入保留，旧真实Fail/20及旧cwd/inline启动失败原始历史不改；此前两轮未执行记录仍未执行，不说成此次两轮运行。S/F才是本次真实新安全/完整执行。

## 下一动作与边界

- 由既设接续点针对npm双载同一配置路径的具体错误最小定向处理，保留隔离策略，不降低断言；必要的候选复核与完整setup真实复验后，只有完整exit0才登记公共最小门Pass并**立即转M1**。本轮不绕过npm版本步骤、不擅自重跑或修改实现/检查。
- 当前安全层已Pass且有给定独立批准；公共最小门仍**Fail/exit20**。不能继续沿用旧“安全未通过/完整未执行”的最新状态，也不能把本次失败扩大为微原型需求不可能或Pivot。
- 专项全NotRun、授权继续有效：M1→M2a/b/c→M3a→M3b→B5→Linux B1→可用本地真实浏览器B4；不重复请求同一授权。specs/Phase1、Oracle及外部平台/系统操作边界保持锁定。
- 本轮实际仅Git元数据核对：main、HEAD=32c8b54f02943ce583332928be52a49c8d3949ca、既有STATUS修改，暂存区/保护路径输出为空，均exit0；不是本维护员运行安全/完整检查的证据。收尾释放公共维护写入槽，不推定其他会话活跃状态。
- 建议接续技能：实际处理npm缺陷时调用`diagnosing-bugs`；本轮仅交接，不启动诊断或实现流程。
