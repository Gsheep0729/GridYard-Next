# Phase 0 M2：Linux局部Pass，三端总门Blocked

- 日期：2026-12-13；本维护员仅查收本次独立收据，先保存本交接再更新STATUS；未运行P0-M2检查、Cargo或原型，不改实现、检查器、公共tools或原始证据。
- **总门Blocked/exit10；Linux子项记录Pass，Windows/macOS各Blocked**。依据[本次exit.json:2-18](../phase0/results/20261213T105528046182Z-P0-M2-independent-a4e7f7a3e38e/exit.json)、同目录result.json:2170-2183,2443。未发现本次机器失败或JSON/退出不一致；不以缺平台掩盖Fail，不把Linux局部结果升级三端门。
- R=`docs/phase0/results/20261213T105528046182Z-P0-M2-independent-a4e7f7a3e38e/`；B=R下`20261213T105528786820Z-P0-M2-build-620e67005b54/`；F=R下`20261213T105530532290Z-P0-M2-full-100-100-200-0a1113d42fda/`。

## 实际独立命令、退出和原始日志

- 外层命令：`/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/checks/P0-M2.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --output-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results`。R的command.json:3-13与exit.json:5-17一致：cwd为新仓，10:55:28.046080至10:56:04.010462 UTC，35.964372秒，exit10；stdout.log完整JSON等于result.json，stderr.log为空。
- **真实构建exit0**：`/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo build --offline --locked --release --manifest-path /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/prototypes/m2-fs-atomic/Cargo.toml --target-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/m2-build-20261213T105528046182Z-P0-M2-independent-a4e7f7a3e38e --message-format=json-render-diagnostics`。B的exit.json:29-44记录cwd=`/home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace`、1.593781秒；stdout.log有fresh=false与build-finished success=true，stderr.log:1-3为实际编译完成，不代替运行。
- 离线闭包命令：同一绝对cargo路径执行`metadata --offline --locked --format-version 1 --manifest-path /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/prototypes/m2-fs-atomic/Cargo.toml`；R下`20261213T105530387489Z-P0-M2-offline-closure-2510e4fcc169/exit.json:29-42`记录同一workspace cwd、exit0。stdout.log为两份本地包、0 registry包；不签收B5许可审计。
- **真实full运行exit0**：`/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/m2-build-20261213T105528046182Z-P0-M2-independent-a4e7f7a3e38e/release/p0-m2-fs-atomic full --work-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/m2-work-20261213T105528046182Z-P0-M2-independent-a4e7f7a3e38e`。F的exit.json:2-41记录新仓cwd、10:55:30.532365至10:55:36.397999 UTC、5.865647秒，未超时/中断，无启动、捕获、清理错误或救援信号；stderr.log为空。

## 量化结果与本轮查收范围

- 独立validation.json:2-1625的406项均记录Pass，result.json:2170的failures为空；本维护员实际只读解析全部本次JSONL与审计汇总，核对12份子command/exit与result索引逐项一致、全部exit0，并非仅采信作者summary。
- 原始F/stdout.log共4802条事件：200组外进程命令、1800个READY、200次九方屏障释放、200个wait/exit0、1800份产物、200轮竞争、200次负向及首尾config/summary。负载固定每写入者65536字节、每轮8线程+1外部OS进程；本轮对原始记录核对身份、9方数量、发布名及摘要对应，不重新读取144179200字节载荷冒充新验收。
- **M2a：100轮局部Pass**；全部哨兵前后SHA相同、0名写入者取得原名，每轮9名写入者的产物名互异且记录字节完整；原始round行24至2301，独立逐轮记录见R/independent-rounds.json。**M2b：100轮局部Pass**；每轮恰好1名取得原名、其余避让，9份完整产物无同名；原始round行2324至4601。
- **M2c：200/200局部Pass**；100次已有哨兵+100次原名不存在，均返回DiskPublishUnsupportedFs，源/目标摘要保持；原始negative行4602-4801及R/independent-negative.json一致。原名不存在案目标摘要为null，保持null，不补造文件或退出。
- 独立已存逐字节/hashlib审计总计1800份写入者产物、100份不变哨兵、144179200字节保留载荷、200个外进程wait/exit0（result.json:2356-2364）。本维护员仅从原始事件与200+200份审计JSON重算这些登记总数，未重跑逐字节审计。
- 已审源码的运行计数：M2a renameat2=5400、M2b=4500；成功竞争中真实EINVAL/硬链回退均0（result.json:2402-2424），不是独立strace。产物前后SHA相同为`8fad120697f93512b67e399e79bdbfdb5b9bf782459e6da9f6a8db03db7d9946`。
- 本ask实际维护命令为新仓cwd下`/usr/bin/env -i PATH=/usr/bin:/bin HOME=/home/gy_ubuntu LANG=C.UTF-8 /usr/bin/python3 -I - <R绝对路径>`，正文为仅标准库的收据解析断言；exit0，输出RECEIPT_CONSISTENCY_OK、BUILD_LOG_CONSISTENCY_OK、RAW_JSON_CONSISTENCY_OK、RACE_CONSISTENCY_OK、PROVENANCE_OK。只核本次15份源码/tools指纹及check SHA=`92b8a87907e07c1b7e1d9729714963eb157498e48576820f0412dc786ffd6360`，不加载执行候选代码，不新建验收收据或工具。

## 历史、依赖声明与未覆盖

- 保留[旧静态探针exit1](../phase0/results/20261213T104931691188Z-P0-M2-final-syntax-static-only-a339dd4c4f40/exit.json)及其stderr.log:1-3；[修正探针stdout.log:1](../phase0/results/20261213T105023051779Z-P0-M2-final-syntax-static-corrected-b0d54f46f1e4/stdout.log)说明将platform.system误识别为进程API，属于静态辅助探针错误，不改原始Fail、不计作本次full失败。更早公共历史从[公共门交接](2026-12-13-phase0-setup-pass.md)追溯，不全历史对账。
- THIRD_PARTY_NOTICES.md实际`git --no-optional-locks -C /home/gy_ubuntu/QT_Code_gy/GridYard-Next diff -- THIRD_PARTY_NOTICES.md`为exit0/空输出；当前SHA=`ef5348c6b6e0934191c659f8a7a90ed50d656a9e71988c06e0d84f10e71553ce`，未发生本项改动，不更新冻结表；本项DEPENDENCIES.json SHA=`1eef1a281b3195471416105a30a2bfe1ec6fe76d32d61189406cb2ff6b041509`只登记原型范围。未运行cargo-deny/npm许可检查。
- Windows/macOS无本轮获授权实机且实现仅Linux，平台运行均未执行、没有可填退出码；两平台及三端门Blocked。GUI证据由任务给定null，M2不要求GUI；不升级手机/Wayland/干净机、B1/B4等总门，不因缺设备/GTK触发Pivot。
- 未在真实双原语均不支持的FS运行；M2c仅手册允许的EINVAL+禁硬链注入，不能充当成功硬链回退证明。未覆盖产品路径安全、断电持久性、实网、独立内核追踪或其他专项；外部SIGKILL/掉电/不可中断IO仍可能使收据不全。
- 本项维护完成后按既有授权接续M3a→M3b→B5→Linux B1→可用本地真实浏览器B4；M2三端Blocked保持，不使独立本机后续验证自动暂停。M1此前查收交接未完成，本ask不补签或重跑，STATUS不再宣称所有专项未运行。
- 写前核对main、HEAD=`32c8b54f02943ce583332928be52a49c8d3949ca`、暂存区空、保护路径元数据输出空；本轮只新增本交接并更新STATUS。specs/Phase1锁定、Oracle/旧仓禁改，不提交/暂存/推送/换分支；收尾释放公共维护槽，不推定他人活跃。

## Suggested skills

- 下次接手先按任务边界读取STATUS与本交接；仅需交接整理时调用Skill工具的`handoff`，输出仍受明确的新仓路径限制；专项技能仅按实际新分派调用，不启动代理或工作流。
