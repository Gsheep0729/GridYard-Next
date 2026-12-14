# Phase 0 公共最小门Pass：立即转M1

- 日期：2026-12-13；本轮仅只读查收最新收据并维护本交接/STATUS，先本交接后状态；不重跑验收、不改实现/checks、不再扩建公共工具。
- R=`docs/phase0/results/20261213T013802833691Z-P0-SETUP-full-6846a34ec651/`。`result.json:2-7,117-165`为linux/x86_64、full-independent **Pass**，安全18项全Pass、49条独立命令；`exit.json:11-15`为01:38:02.836008至01:40:09.420448 UTC、真实exit0。登记公共最小门P0-SETUP **Pass**，不是Phase 0全部签收。
- 原始完整命令（R的`exit.json:2-10`）：`/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/checks/P0-SETUP.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --output-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results`。这是已存独立执行，本维护员只读核对，未在本ask重跑。

## Rust编译、运行与TS分别登记

- **Rust编译Pass/exit0**：R的`37-case-cargo-build-d917e7/public/20261213T014007792808Z-independent-command-67515687bc10/exit.json:29-45`保存 `/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo build --offline --locked --manifest-path /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/Cargo.toml -p p0-smoke --target-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/setup-smoke/20261213T013802833691Z-P0-SETUP-full-6846a34ec651 --message-format=json-render-diagnostics`；stdout.log:1-2产物fresh=false、build-finished success=true，stderr.log:1-2记录真实编译完成，不拿版本命令代替。
- **Rust运行Pass/exit0**：R的`38-case-smoke-run-e4e64d/public/20261213T014008668852Z-independent-command-ae1684751a04/exit.json:29-35`保存实际运行 `/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/setup-smoke/20261213T013802833691Z-P0-SETUP-full-6846a34ec651/debug/p0-smoke`；stdout.log:1为`{"probe":"p0-smoke","scope":"toolchain-only"}`、stderr为空。R的result.json:121-123登记产物SHA=`cad86c0920bfde98fbb8a5a1bf899baacd17bd113d399b345727a219034374a5`。
- **TS typecheck Pass/exit0**：R的`39-case-typescript-typecheck-a5e439/public/20261213T014008897018Z-independent-command-0bea0bc7cd65/exit.json:29-39`保存 `/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc --project /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/frontend/tsconfig.json --noEmit`；stdout/stderr均空，未以静态指纹代替实际typecheck。

## 历史、未覆盖与接续

- 旧npm完整Fail及修复：[旧Fail交接](2026-12-13-phase0-setup-npm-fail.md)、[npm修复交接](2026-12-13-phase0-npm-config-repair.md)、[原始Fail结果](../phase0/results/20261213T010448455321Z-P0-SETUP-full-e4aa0067b388/result.json)。安全/旧canary/启动错误历史继续从[工作区旧交接](2026-12-13-phase0-workspace.md)查阅；原始Fail/未执行事实不追改、不复制长日志、不全历史对账。
- 本次只是最小工具链/安全小负载通过；专项M1/M2/M3/B5/B1/B4全NotRun，真实浏览器、IME/托盘/拖拽/包/干净机及外部平台未测。R的result.json:145-162中cargo-deny/rustfmt/clippy未执行、空间仅预算，不证明专项负载峰值或触发Pivot。
- **唯一下一动作：既设接续点立即转M1**，按已批准负载及真实指标执行；之后M2a/b/c→M3a→M3b→B5→Linux B1→可用本地真实浏览器B4。不再造公共工具、不重复请求同一授权，不把公共Pass升级为专项Pass。本轮维护员仅交接，不代替专项作者或独立验收执行。
- specs/Phase1继续锁定，Oracle/旧仓禁改；P0-A、Windows/macOS及系统级操作边界不变，不提交/暂存/推送/换分支。公共维护收尾释放写入槽，不推定其他会话活跃状态。
- 本轮实际仅Git元数据核对：main、HEAD=32c8b54f02943ce583332928be52a49c8d3949ca、既有STATUS修改，暂存区/保护路径输出为空，均exit0；上述安全/编译/运行/TS是本次查收的独立原始结果，非本维护员本ask新增运行。
