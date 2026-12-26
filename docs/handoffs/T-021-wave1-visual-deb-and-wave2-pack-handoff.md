# T-021 三视口视觉评审、Wave 1 `.deb` 复打冒烟与 Wave 2 审批包交接单（执行单 #6）

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t021-wave1-visual-audit-deb-and-wave2-pack`（切自干净 `main @ bbd56cb`，`HEAD=bbd56cb89a7d9040311bacea087f1f8b17d8410d`；本单未执行 `commit/push/merge`）
- **总体结论**：`Fail`（唯一未达验收门的硬项是 **1 个 BLOCKING 位于红线禁改区 `apps/web-ui/portal/index.html:71`**：指纹不一致横幅标题泄漏英文内部枚举 `CertificateFingerprintMismatch`；本单按红线零触碰未改 `portal/*`，已纳入 [Wave 2 审批包](../design/dec-drafts/WAVE2-APPROVAL-PACK.md) §6 联动清零。其余项均 `Pass`：23/23 截图、桌面独立复评 0 BLOCKING、前端 67/67、`.deb` 复打/合规审计、新二进制进程冒烟、Wave 2 四草案占位清零与最终确定性门禁。）

## 1. 交付摘要

1. **三视口截图与独立评审闭环**：
   - 实产截图 **23/23** 张（`verify_shots.py` `ok=true, present=23/23, issues=[]`），位于 `target/p1-meta/t021/screenshots/`：`1280×800` 浅/深 16 张、`760×540` 窄窗 4 张、门户 `390×844` 3 张。
   - 动态工作流完成 4 轮“普通大学生”独立小白评审（blocking / major / minor）：R1 `2/15/10` → R2 `1/15/9` → R3 `1/9/7` → R4 `1/14/11`；每轮门禁 `Pass`，截图复拍 4 次。4 轮唯一持续 BLOCKING 均为门户枚举泄漏 `CertificateFingerprintMismatch`（红线禁改）。
2. **工作流后桌面端补修与独立复评**（均在白名单 `apps/web-ui/desktop/`）：
   - 首轮补修：`FanoutQueueView.tsx`+`styles.css` 未配对整行置灰；`components.tsx`+`styles.css` 指纹位置/差异双通道并修正图例；`SettingsView.tsx` 去内部术语、内联核对摘要并禁用未就绪的「加入临时中继」；`ConversationsView.tsx`「询问」按钮等高；`FilesView.tsx` 去内部术语。
   - 独立复评（20 张桌面截图）：**0 BLOCKING / 3 MAJOR / 8 MINOR**。已补修全部 3 MAJOR + 5 项易修 MINOR：`ConversationTimelinePane.tsx`「发文件」改用 `upload` 图标；`HttpCompatAlertDialog` 危险确认键改用 `alert` 图标；`PhonePortalView.tsx`+`styles.css` 指纹栅格容器收紧（`gy-fp-compact`）；`SettingsView.tsx` 中继核对摘要/按钮移到手动折叠项之前、平台显示 `Linux`；`ConversationsView.tsx` 占位符统一「连接名片」；`DeviceInspector.tsx` 备注名标签改「留空时显示对方设备名」；指纹图例缩短避免折词。补修后已复拍 23/23 张并重跑门禁，未再读图复评；剩余 3 项纯观感 MINOR（导航角标偏移、检查器已知地址对齐等）未修。
   - 桌面检查器默认折叠契约未破坏：`timeline/DeviceInspector.tsx:158` 仍 `defaultExpanded={false}`；工作流 R4 该项为按任务要求手动展开截图的误报。
3. **前端门禁与截图复拍**：前端 `typecheck + build --check-portal + node --test` → exit `0`（**67/67 pass**）；`python3 -I target/p1-meta/t021/desktop_capture.py` exit `0` 重拍 20 张桌面端截图，`verify_shots.py` 23/23 `Pass`；760×540 四张均 `overflow=False`、`docScrollWidth=760`。
4. **DESIGN.md 回写**：[`docs/design/DESIGN.md`](../design/DESIGN.md) §6 Anti-Patterns 新增 **13** 条（工作流 11 条 + 主会话补修新增「输入行按钮高度失衡」与「核对摘要藏在折叠区但提交按钮外露」2 条）。
5. **Wave 2 四份草案与审批包**：
   - `DEC-024`～`DEC-027` 四份草案占位从 **33 行 / 35 处**（含简介句中的字样；方括号占位符 29 行）清零（`draftsZero=true`），同步补齐接口/表结构/宿主对话框契约细节。
   - 审批包：[WAVE2-APPROVAL-PACK.md](../design/dec-drafts/WAVE2-APPROVAL-PACK.md) 已生成，结构对齐 WAVE1（范围与硬不变量、DECISION-REGISTER 摘要行、Wave 2 增量命令/事件/SQL 表索引/错误码、B15/B16 依赖与离线缓存/许可/SBOM/THIRD_PARTY_NOTICES 前置、docs/specs v1.3 修订章节、门户联动清零、一键签字清单）。
   - **独立复核与二次修订（已闭环）**：工作流内核对发现 zbus 口径矛盾；主会话统一 `DEC-027` 与审批包为宿主精确钉 `notify-rust = "=4.18.2"`（`4.19.x` 的 zbus 升 `^6` 会与 opener/plugin 的 `zbus ^5` 双版本并存；`4.18.2` 默认 feature `z` 不启用 optional `dbus`），`open` 统一 `5.4.x`。第二次独立复核又发现 9 项一致性/引用问题，主会话已全部修正：① 全部 `forbid(unsafe_code)` 表述改为“除既有唯一受审 FFI crate `gridyard-fs-atomic` 外”；② `DEC-025` 状态与正文/摘要/表/§5 全部同步 14 键（含 `presence_auto_refresh`）及 `mark_conversation_read`/`remove_received_records`/`clear_missing_received_records`；③ `DEC-027` `open_path` 仅限 `open_receive_dir` 已验目录例外、`spawn_blocking` 由宿主显式外包、`notify-rust` 仅作宿主精确钉依赖；④ capabilities 改为零新增权限；⑤ 四草案 `TAGS` 统一注明合批值 `CoreCommand=36`/`CoreEvent=44`；⑥ 审批包增量豁免白名单行号改 `dto.rs:1144-1151`/`:1152-1160`（循环在 `:1172-1183`）；⑦ `DEC-025` `source_label` 明确 `web_portal` 才回退「手机网页上传」、P2P 绝不回退该值；⑧ QR 容量更正为 Version 14-M `362 B`/15-M `412 B`；⑨ 错误码交叉引用更正为 §3.5。修正后占位符/死链/P0-SETUP 6/6 复跑通过，未进行第三次独立复核（NotRun）。
   - **门户联动清零补充**：审批包 §6 已把 T-021 发现的 `index.html:71` 英文枚举 `CertificateFingerprintMismatch` 泄漏、锁定态「剩余尝试次数/1:00」矛盾与重复报错文案纳入 Wave 2 清理范围与签字清单；`copy_hygiene.test.mjs` 建议增补枚举泄漏 G1 断言。

## 2. `.deb` 产物与进程冒烟指标（最终复打）

- **`.deb` 产物**：`target/dist/linux/gridyard-desktop_0.1.0_amd64.deb`；`package_linux.sh` exit `0`（零编译警告、离线 `CARGO_HOME=target/phase0/cargo-home`）、`status=Pass`、`allPass=true`。
  - 字节数 **7,185,966 B**；SHA-256 **`16d420e50fa425b6035166b0c4368bbf81b61d4ae406378f8caf2802da295eff`**（与 `deb-report.json` 及 `read_deb.py` 实测一致）；解包二进制 SHA-256 `30bd94cf6e9f7f44f6ecb311fd63aad2af8d97d402f3a8d64642c4932734df9e`（`extractedShaMatch=true`）。
  - **`ldd`**：`Pass`，链接动态库 `127` 个，缺失 `0`。
  - **图标与合规文档**：4 图标（`32x32`/`128x128`/`256x256`/`scalable`）全 `Pass`；`sbom.json`、`THIRD_PARTY_NOTICES.md`、`LICENSE-MIT`、`LICENSE-APACHE` 全 `Pass`；`sbomLicensesOk=true`（`generate_sbom.py --check-licenses` 通过）；`docDirMode=0o755`。
- **新二进制进程冒烟**（`target/p1-meta/t021/smoke.sh` exit `0`，收据 `smoke-report.json`）：二进制 SHA 与 `deb-report.json` 一致；`activate.sock` 权限 **`0o600`**（`ipc/` `0o700`）；单实例二开 **exit `0`**（103ms）；`SIGTERM` 优雅退出码 `0`、耗时 **`129ms`**；残留进程 **`0`**；stderr **零密钥/PIN 泄漏**（`secretLeaked=false`）；断言总耗时 `1353ms`。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [Pass]（独立复评 0 BLOCKING；3 MAJOR 已补修并复拍，补修后未再读图） | 760×540 [Pass] | 门户 390×844 [Fail]
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Fail（仅剩红线 `portal/index.html:71` 枚举泄漏、门户锁定态矛盾/重复与 `portal/*` G2=15/`pages.rs:36`，均已入 Wave 2；桌面端/shared 全 0）
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass（桌面端静态/单测 67/67；图标语义与栅格容器已补修）
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass（桌面端 G7/G8/G10/G11/G12 门禁与单测全过；未配对行整行置灰，指纹差异双通道说明已对齐）
- 文件管理 B18 专项（扁平分区、无主填充按钮、失效诚实态、平铺落盘）：Pass（Wave 1 诚实骨架；顶部说明已去内部术语，非完整 B18 磁盘历史实现）
- 5 类高危异常流覆盖（未做 63 格机械断言）：前端 67/67 单测覆盖①身份不一致锁定 ②离线按需探测不锁死 ③不支持防覆盖 FS ④经中继禁聊 ⑤PIN 锁 60s+HTTP 禁生码；截图覆盖身份不一致双指纹、门户 PIN/锁定/不一致、明文 HTTP 确认
- 回写 DESIGN.md Anti-Patterns 条目：新增 13 条

## 3. 实跑验证收据（Linux/x86_64）

- `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` → exit `0`（`# tests 67 / # pass 67 / # fail 0`）。
- `python3 -I target/p1-meta/t021/desktop_capture.py` → exit `0`；`python3 -I target/p1-meta/t021/verify_shots.py` → exit `0`（`present=23/23, issues=[]`）。
- `bash scripts/package_linux.sh`（`PATH` 含 rustup stable 与 `target/phase0/tools/bin`，`CARGO_HOME=target/phase0/cargo-home`）→ exit `0`；`python3 -I target/p1-meta/t021/read_deb.py` → `allPass=true`（明细见 §2）。
- `bash target/p1-meta/t021/smoke.sh` → exit `0`（明细见 §2）。
- `grep -nE "Wave 2 核实项|待实现前核实|TODO|TBD" docs/design/dec-drafts/WAVE2-APPROVAL-PACK.md docs/design/dec-drafts/DEC-02*.md` → 无命中（`WAVE2_PACK_ZERO_PLACEHOLDERS`）。
- `python3 -I target/p1-meta/t021/check_final.py` → exit `0`：`placeholders=[]`、`baselinesCount=6`、`mismatches=[]`、`deadLinks=[]`、`whitelistViolations=[]`、`statusScope.ok=true`、`strayProcs=[]`。
- `git branch --show-current` = `feat/t021-wave1-visual-audit-deb-and-wave2-pack`；未执行 `git commit/push/merge`。

## 4. 未覆盖 / NotRun / 失败项

- **视觉验收剩余 BLOCKING（本单 Fail 根因）**：`portal-390-fingerprint-mismatch.png` 对应 `apps/web-ui/portal/index.html:71` 可见标题含 `CertificateFingerprintMismatch`；`portal/*` 与 `crates/gridyard-web-portal/src/*` 属本单红线禁改区，未越界修改，需在 Wave 2 扩权/签批后清零（审批包 §6 已列精确位置与文案改法）。
- **桌面补修后最终独立读图复评**：`NotRun`（桌面独立复评 0 BLOCKING 后补修的 3 MAJOR/5 MINOR 仅经 67/67 前端门禁与 23/23 截图结构校验，未再安排读图）；剩余 3 项纯观感 MINOR 未修。
- **审批包第三次独立复核**：`NotRun`（9 项问题已全部在文档内修正并通过零占位/零死链/基线检查）；正式签批仍待产品负责人。
- **Wave 2 正式实现与门户 G2/G5 清零**：未施工（草案/审批包阶段）；`cargo fetch`/`cargo tree -i zbus`/`cargo-deny` 离线预热与 `THIRD_PARTY_NOTICES.md`/SBOM 更新为 Wave 2 施工前置，`NotRun`。
- **外部平台与实网**：Windows 实机（`P0-B2`）、macOS 实机（`P0-B3`）、校园实网（`P0-A`）与 `dpkg -i` 安装/卸载全流程均 `NotRun`。

## 5. 白名单与红线零触碰声明

- 全部工作区改动均在白名单内：`apps/web-ui/desktop/`（15 个前端文件，无 `shared/`/`portal/*`/`tests/` 改动）、`docs/STATUS.md`（仅顶部写入者与 §1 第 3 条索引，`## 2.` 起与 `HEAD` 逐字节一致）、`docs/design/DESIGN.md`（仅 §6 Anti-Patterns +13 条）、4 份 `docs/design/dec-drafts/DEC-02*.md`、新建 `docs/design/dec-drafts/WAVE2-APPROVAL-PACK.md` 与 `docs/handoffs/T-021-wave1-visual-deb-and-wave2-pack-handoff.md`。
- **红线零触碰**：未改任何 `.rs`、`Cargo.toml`/`Cargo.lock`/`deny.toml`、`apps/web-ui/package*.json`、`apps/desktop-tauri/src-tauri/capabilities/default.json`、`docs/specs/`、`docs/decisions/`、`docs/adr/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`THIRD_PARTY_NOTICES.md`、`tests/e2e-oracle/`、`apps/web-ui/portal/*`、`crates/gridyard-web-portal/src/*`、`AGENTS.md`、`docs/design/{PRODUCT.md,DESLOP_REVIEW.md,GRIDYARD_NEXT_REFORM_DECISION.md,tokens.*,brand/,prototypes/}`；临时截图/Mock/校验脚本均在 `target/p1-meta/t021/`（gitignored）；未执行 `git commit` / `push` / `merge`，未削弱任何测试或门禁。
