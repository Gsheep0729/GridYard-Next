# Batch 2 冻结规格区（Locked Pending Phase 0 Pass）

> **状态**：**未解锁（Locked Pending Phase 0 Pass）**。  
> 在 [../phase0/phase0-verification-and-survey.md](../phase0/phase0-verification-and-survey.md) 全部门控状态转为 **`Pass`** 并取得用户明确开工批复前，**任何执行代理不得擅自虚构、冻结或实施 Batch 2 业务卡**。

## 解锁后将在此目录产出的 3 份冻结文档

1. **`SPEC-01-protocol-v2.md`** — 《GridYard 协议 v2 与状态机冻结规格书》：结合 P0-A 校园实网摸底校准 Tier 0–4 权重，冻结全部线帧字节布局、错误码表、不可变流代次绑定、断点续传状态矩阵、双角色票据与优雅停机时序。
2. **`SPEC-02-phase1-work-packages.md`** — 《Phase 1 分卡实施计划（Work Packages）》：按 crate 与模块拆分为原子级任务卡（前置依赖、改动范围、禁改区、自测门与完成定义），直接用于驱动执行模型有序开发。
3. **`SPEC-03-e2e-oracle-spec.md`** — 《独立黑盒验收边界与故障注入手册》：把 [../../tests/e2e-oracle/README.md](../../tests/e2e-oracle/README.md) 中的 10 项破坏性用例细化为精确输入、故障注入点、预期产物与定量阈值。
