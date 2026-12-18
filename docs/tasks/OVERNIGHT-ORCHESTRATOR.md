# GridYard-Next 夜间主控 + 子智能体编排规程（OVERNIGHT-ORCHESTRATOR）

> 本文件依据 `DEC-015` 设立，配套 [T-004](active/T-004-conn-engine-web-hardening-and-batch2-prep.md)（`/teamwork` 4 阶段多智能体版），供**单个夜间主控 Agent（Coordinator）**按路线图自动推进已签发工作包，免去负责人夜间反复复制粘贴提示词。**严禁突破 Phase 0 退出硬门**（未获跨端/真机/校园实网 `Pass` 与负责人开工批复前，绝不解锁 `docs/specs/` 或触碰 `crates/`、`apps/`、`tests/e2e-oracle/`）。

---

## 1. 核心铁律（模型一致 + 分域单写入 + 串行锁互斥）

1. **子智能体模型一致铁律（强制）**：
   - 主控派发的**每一个**子智能体（无论 `Worker-A/B/C/D`、`Auditor` 或重试补修智能体）**必须使用与主控完全相同的模型**！
   - 使用 `invoke_subagent` 时**显式传 `Model: "inherit"`**；若使用 `/teamwork` / `swarm` `add`，**不要降级传 `flash` / `flash_lite` / 更小模型**（留空 `model` 默认继承主控自身模型，或显式指定与主控完全一致的模型名）。
   - 主控须在最终交接汇报中**逐一列出每个子智能体使用的模型配置**供总架构师查验。
2. **主控职责边界**：
   - 主控负责冷启动核验、建分支、派发与协调阶段依赖、在阶段 3 独占执行共享串行门禁与 `P0-B5`/交接文档更新、接收阶段 4 审计结论并决定是否打回返工（最多 2 轮收敛）。
   - **禁止主控包揽重编码**，也**禁止盲信子智能体口头汇报**——每次收口必须直接核查落盘 JSON、日志与命令退出码。
3. **文件单写入者与 `serial.lock` 互斥**：
   - 所有并行子智能体严格遵循 [T-004 §4 分域矩阵](active/T-004-conn-engine-web-hardening-and-batch2-prep.md#4-严格分域白名单与只读禁区single-writer-矩阵)，**严禁跨界修改文件**。
   - **`target/phase0/serial.lock` 全局互斥**：子智能体**严禁**调用 `run_gate.py`、`with_env.py` 或 `P0-SETUP.py --safety-only`；所有串行门禁、`P0-B5.py`、`generate_notices_and_sbom.py`、`docs/STATUS.md`、`docs/handoffs/T-004-handoff.md` 仅限主控在阶段 3/4 独占写入/执行。
   - 并行 `cargo build` / `cargo test` 须显式传入独立 `CARGO_TARGET_DIR`（`target/phase0/targets/{m8,m4,m5,m6}`），避免编译锁争用；若某检查器固定读取默认 `target/phase0/...`，按其实际行为对齐，勿破坏检查器原有路径约定。
4. **分支与禁提交红线**：
   - 仅主控开局从 `main` 创建并切换到 `feat/t004-conn-engine-web-hardening-and-batch2-prep`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**；严禁修改 `docs/tasks/` 下任何文件正文。
5. **诚实五态与熔断规则**：
   - 严格区分 `Pass / Pivot / Fail / Blocked / NotRun`。若 `M9` 暴露被测 `m3a-https` 真实安全缺陷，**严禁篡改 `m3a-https` 或放宽断言**，诚实保留 `Fail` 与复现请求/响应交总架构师晨间裁决。

---

## 2. 按开发路线的 4 阶段自动推进流程（对应 `T-004`）

| 阶段 | 执行者（均须与主控同模型） | 核心任务 | 放行下一阶段门控 |
| :--- | :--- | :--- | :--- |
| **Stage 0** | 主控（直接） | 读 `AGENTS.md` / `STATUS.md` / `T-004`；核对 `git status` 干净、6 基线 SHA 一致；建并切换 `feat/t004-conn-engine-web-hardening-and-batch2-prep` | 基线 SHA 6/6 一致且分支就绪 |
| **Stage 1（并行）** | `Worker-A` + `Worker-B` + `Worker-C` + `Worker-D`（4 个独立子智能体，均 `inherit`） | `A`: `m8` 五级连通引擎 + `P0-M8`（6 场景 + 零公网出口）；<br>`B`: `P0-M9` 黑盒只读对抗 `m3a-https`（6 用例）；<br>`C`: 原地固化 `T-003` §8 的 7 项 `M4–M6` 审阅提示 + 回归；<br>`D`: 编写 `verify_phase0_prototypes.py` | 4 个子智能体均落盘产物并回报实际退出码与指标 |
| **Stage 2** | `Worker-D`（复用同一子智能体继续，或同模型新派） | 编排并实跑 `P0-M10-cross-proto-drill.py`（跨原型联合负向演练）；编写 `docs/handoffs/batch2-pre-readiness-brief.md`（≤160 行，严禁碰 `docs/specs/`） | `M10` 产出真实 `result.json`，简报包含 `M1–M10` + 7 项固化表 |
| **Stage 3（串行）** | 主控（独占） | `P0-B5.py` + `generate_notices_and_sbom.py` + 模板扩至 **10** 原型（纳入 `m8`）；按序跑 `py_compile`、`generate_notices_and_sbom.py --self-test/--check`、`verify_phase0_prototypes.py --self-test/--json`、`run_gate.py --item P0-B5 --attempt 3`、`P0-SETUP.py --safety-only`（移入归档）、5 个 `field-kit` 自测 | `P0-B5` `10/10 Pass`（`unapproved=0`, 外部 crate `449`），`P0-SETUP` `18/18 Pass` |
| **Stage 4（只读审计）** | `Auditor`（独立只读子智能体，同模型 `inherit`） | 红队核对：6 基线 SHA、§4 白名单与禁区、`m3a-https` 零改动、Rust `#![forbid(unsafe_code)]`/零 `unwrap`/`expect`/`panic`、原始收据真实性、零残留进程、`docs/phase0/results/` 卫生 | 无阻断项（有阻断则派回原 Worker 返工，最多 2 轮收敛）→ 写入 `T-004-handoff.md` 与 `STATUS.md` 后**硬门停机** |

> **硬门停机说明**：Stage 4 结束后，由于 `P0-A` / `P0-B1`（4 项）/ `P0-B2` / `P0-B3` / `P0-B4`（iOS）/ `P0-M2`（Win+macOS）仍处于外部实机/实网 `Blocked` 态，主控**必须立即停止**，绝不自行解锁 `docs/specs/` 或进入 Phase 1（`crates/`、`apps/`）。

---

## 3. 子智能体派单标准模板（主控派发时套用）

```text
Role: <Worker-A-M8 | Worker-B-M9 | Worker-C-M4M6 | Worker-D-MatrixDrill | Auditor>
Model: inherit   # 强制与主控完全相同，禁止降级
Prompt:
你负责 GridYard-Next 夜间多智能体任务卡 T-004 中的分域工作包：<具体阶段与职责>。
1. 必读：docs/tasks/OVERNIGHT-ORCHESTRATOR.md 与 docs/tasks/active/T-004-conn-engine-web-hardening-and-batch2-prep.md 中属于你的章节与必读指针（勿全仓读无关文档）。
2. 唯一可写白名单：<精确复制 T-004 §4 对应行>；Auditor 无写权限。严禁修改白名单外任何文件、严禁 git commit/push/merge、严禁调用 run_gate.py / with_env.py / P0-SETUP.py。
3. 隔离环境：PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH；CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home；独立 CARGO_TARGET_DIR=target/phase0/targets/<name>。
4. 完成后仅返回精简结构化回执：改动文件清单、实际命令与退出码、关键实测指标/JSON 路径、未覆盖项或阻塞点（勿粘贴大段源码）。
```
