# T-014 总架构师中期验收与续跑契约（完成 Wave 2 剩余项 + Wave 3 + Wave 4）

- **日期**：`2026-12-24`
- **当前分支**：`feat/t014-fullstack-qa-audit-stress-and-ga-prep`（基于 `main @ 2f65e08`，工作树已有 **61 个已修改 + 6 个未跟踪文件，全部未提交**，**严禁回滚或覆盖既有有效修复！**）
- **原任务卡（只读）**：[T-014-fullstack-qa-audit-stress-and-ga-prep.md](../tasks/active/T-014-fullstack-qa-audit-stress-and-ga-prep.md)
- **前序中断交接与台账**：[T-014-handoff.md](T-014-handoff.md) · [target/p1-meta/t014/audit-ledger.md](../../target/p1-meta/t014/audit-ledger.md) · `target/p1-meta/t014/{fix-base,fix-desktop}.json`

---

## 1. 总架构师中期验收结论

| 波次 | 结论 | 核实要点 |
| :--- | :--- | :--- |
| **Wave 1** 四域只读审查 + 独立复核 | **`Pass`（质量极高）** | `0 BLOCKING / 31 MAJOR / 20 MINOR / 1 INFO`（`verified=50, unconfirmed=2`）；捕获多处真缺陷（如 `RefreshTrust` 死锁、`generation.rs` 在途重置、Windows 目录 `sync_dir`、Hub `try_send` 漏回收、暂存配额无租约、缺双脉冲 `Hello`、兼容发布占代次闸门等）。 |
| **Wave 2** `base` 域（`proto`/`fs-atomic`/`storage`） | **`Pass`（待全仓回归）** | `fix-base.json` 报告 7 项已修，`base` 单独测试与 `rustfmt` 已过，`replace_owned_state_file` 仍严格 3 处生产调用点（`compat_journal.rs:263`/`trust.rs:541`/`auth.rs:675`）。仅 `BASE-005`（macOS `ENOTSUP`）诚实保持 `unconfirmed`。 |
| **Wave 2** `desktop` 域 | **部分完成（被 `net` 阻断）** | 官方 `gridyard-dark.svg` 已光栅化为 `32/128/128@2x/256` RGBA PNG + `gridyard-desktop.svg` 并打包进 `hicolor`（`deb-report.json` 全 `Pass`）；`single_instance.rs` uid/退避、移除冗余 `ipc::set_compat_publish_mode`、`main.rs:168` 停机失败返回非零退出码已落盘。**缺项**：`build_deb.py` 尚未随包安装 SBOM 与 `THIRD_PARTY_NOTICES.md`；`clippy`/`test`/`release` 须待 `net` 恢复后重跑。 |
| **Wave 2** `webui` + `web-portal` 域 | **部分完成（缺 `fix-webui.json`）** | 23 文件已改，`--check-portal`/`typecheck`/`node --test 32/32`/`cargo test -p gridyard-web-portal` 已有 `exit 0` 日志（`TaskAborts::prune_finished`、`byId<T>` 移除、`229` IME、`PublishedButSourceRetained` 文案已实核）。**缺项**：`crates/gridyard-web-portal/src/upload.rs:234`（兼容发布占全局代次闸门）**零改动未修**；`index.html` 内联 favicon 用 `currentColor`（深色标签栏不可见）；未出具逐条核对报告 `fix-webui.json`。 |
| **Wave 2** `net` / `core` / `server` 域 | **`Fail / 阻断`（中断点）** | `cargo check --workspace --all-targets --offline` `exit 101`（`meta.rs:1150-1157` 5 个类型错）；`cargo fmt --all -- --check` 失败；**缺 `fix-net.json`**；多项 confirmed MAJOR 仍未修完。 |
| **Wave 3 & Wave 4** | **`NotRun`** | 按用户指示暂停，待本续跑一次性完成。 |

**基线与边界核实**：只读禁区 `READONLY_CLEAN`、`P0-SETUP` 6/6 SHA-256 `mismatch=0`、零残留后台进程。

---

## 2. 本次续跑精确施工清单（按优先级一次性收口）

### 阶段 A：收口 Wave 2（补齐阻断与全部已确认项）

1. **优先修复 `net` 编译阻断与总架构师新抓细项**：
   - `crates/gridyard-net/src/transfer/meta.rs:811-849, 1150-1157`：不要只把返回值改成 `Result`！请真正实现**活跃租约（active lease）+ 字节预留（reservation）**（仅淘汰非活跃可恢复条目、释放时归还预留、无法满足预留返回显式错误而非静默 `break`），同步更新 `receiver.rs` 与 `meta.rs` 测试并补小配额并发测试；
   - `crates/gridyard-net/src/identity.rs:271-273`：删除重复的 `#[test]`（消除编译警告）；`load_from_file` 建议补 Unix `O_NOFOLLOW | O_NONBLOCK` 打开后 `metadata()` 复核（对齐 `trust.rs` 做法，消除 `symlink_metadata`→`fs::read` 小窗口与 FIFO 阻塞）；
   - 核对并修复其余 `net`/`core`/`server` **全部 verified 项**（见 `audit-ledger.md` §3 #5–#13 与 §2 `net` #10–#12）：
     - `core/pairing_actor.rs:794`：**`RefreshTrust` 死锁**（拆为 Core Actor 后续状态，补双真实 `CoreRuntime::run` 配对闭环测试）；
     - `core/runtime/dispatch.rs:72`：业务历史入库失败隔离降级（不杀死 Core 全局服务）+ 对齐协议与存储聊天正文长度/NUL 边界；
     - `net/session.rs:1761`：清单 `Rejected` 直接写规范拒收响应，**禁建 Receiver、禁弹 `TransferOffered`**；
     - `net/session.rs:877` & `sender.rs:64`：`LinkClosed`/`TransferClosed` 改为取消感知可靠投递（防 Hub 256 队列满永久遗留死链路/活跃标记）；
     - `net/tasks.rs:105` & `node.rs:417`：使用单个单调绝对期限消费剩余停机预算（不重复等待 2s+2s）；
     - `core/dto.rs:841`：按平台放行经校验的 Windows 盘符/UNC `Component::Prefix`（仍拒盘符相对/`ParentDir`/非法设备命名空间）；
     - `net/disco.rs:37`：补齐归属 `TaskOwner`、取消安全的**启动双脉冲 `Hello` 宣告**（限目标与包速率，零公网/DNS），补无人工注入的双节点互见测试；
     - `net/transfer/receiver.rs:657`：首份快照创建失败用清理守卫删除本次未登记 `.part`；
     - `server/src/main.rs:23`：提供可观察的 `--help`/启动/错误输出（零新依赖）；完成 `server` 可选 `require_directory_pop`（默认 `false`）正负向与跨请求防重放核查；
   - 产出 `target/p1-meta/t014/fix-net.json`（逐条列 `fixed` / `testsRun` / `remaining`）。

2. **补齐 `portal` / `webui` / `desktop` 剩余项**：
   - `crates/gridyard-web-portal/src/upload.rs:234`（**`MAJOR` 尚未改动！**）：消除兼容发布全量复制长时间占住全局代次闸门的问题（分阶段/可取消复制，仅在最终提交持短闸门，保留 `create_new` 无覆盖、意图日志、半成品告警与吊销/到期/锁 PIN 线性化；补慢复制期间吊销/到期回归）；
   - `apps/web-ui/{desktop,portal}/index.html` favicon：当前 `<link rel="icon" href="data:image/svg+xml,...">` 内含 `currentColor`（浏览器 favicon 不继承 CSS `currentColor`，深色标签栏易全黑不可见）→ 替换为 `docs/design/brand/gridyard-dark.svg`（或含 `prefers-color-scheme` 配色）的内联 `data:` SVG，执行 `build.mjs --sync-portal` 确保门户零漂移；
   - 逐条对照 `audit-ledger.md` 中 **19 条 `webui` + 12 条 `portal-desktop`**，确认全部 `verified MAJOR` 与已修 `MINOR` 均落地并带验证证据，写出 `target/p1-meta/t014/fix-webui.json`（并刷新 `fix-desktop.json`）；
   - **明确授权扩展 `apps/desktop-tauri/scripts/build_deb.py`**：按 `audit-ledger.md` §3 #20，将统一生成的离线 SBOM JSON、`THIRD_PARTY_NOTICES.md`、`LICENSE-MIT` 与 `LICENSE-APACHE` 一并安装到 `/usr/share/doc/gridyard-desktop/`（权限 `0o644`），并在 `deb-report.json` 中逐项校验存在与权限！

3. **格式化与 Wave 2 阶段性校验**：执行 `cargo fmt --all`，验证 `cargo check --workspace --all-targets --offline`、`cargo fmt --all -- --check`、`apps/web-ui` `--check-portal` / `typecheck` / `node --test` 全 `exit 0` 后，立即更新 `docs/handoffs/T-014-handoff.md` 检查点。

### 阶段 B：执行 Wave 3（大负载可靠性、续传、服务端与桌面 6 视图实测）

所有临时大文件用完立即删除；实测数据写入 `target/p1-meta/t014/stress-report.json`：
1. **真实 `gridyard-web-portal` 3 GB 流式上传 + 中途取消**：RSS 增量 `≤ 64 MiB`，落盘字节与哈希一致；中途断连 `.part` 清理 `≤ 500 ms` 且零目标文件发布；
2. **真实 `gridyard-core` / `gridyard-net` 大文件（≥ 512 MiB，视耗时扩展至 1–3 GB）续传与源变更拒绝**：强断恢复逐字节一致；同大小/同 mtime 内容变更拒绝旧 `.part`；
3. **12 选 10 批量部分失败保留与元数据隔离**：零跨接收方元数据泄漏；第 6 项注错保留前 5 个完整文件、`.part` 及时清理、无整目录回滚；
4. **`gridyard-server` ≥ 200 MiB 持续密文转发负载**：零落盘（`/proc/<pid>/fd` + cwd）、RSS/HWM 增量 `≤ 32 MiB`、开启 `require_directory_pop=true` 正负向实测、有界 `SIGTERM` 排空；
5. **`apps/web-ui/dist/desktop/` 双浏览器（Chrome 142 + Firefox 143）6 视图渲染核查**：覆盖 6 视图、亮/暗主题、`1280×800` 与 `390×844` 零横向溢出（含真实长设备 ID）、`prefers-reduced-motion`、零控制台错误、零外链、`scroll-padding-top` 与弹窗焦点陷阱（如需查看截图，仅由独立轻量检查输出纯文本指标，避免把大批图片读入长主对话）。

### 阶段 C：执行 Wave 4（可移植性盘点、发行物构建与全栈最终回归）

1. 静态核查全部 `#[cfg(windows)]` 与 `#[cfg(target_os = "macos")]` 分支（本机无交叉目标则诚实记 `NotRun`，列明 Win/macOS 实机待验项与 `BASE-005` `macOS ENOTSUP` 确认点）；
2. 构建 **`gridyard-server` release 二进制**（记录大小/SHA-256/`ldd`）与最新 **`gridyard-desktop_0.1.0_amd64.deb`**（含新多尺寸品牌图标 + `scalable` SVG + `/usr/share/doc/gridyard-desktop/` SBOM/Notice/Licenses；`ldd` 零缺失 + X11 烟测 + `portalProbe`）；刷新统一 SBOM 草稿至 `target/p1-meta/t014/sbom.json`（先生成 SBOM 再打 `.deb`，确保 `.deb` 内置最新 SBOM！）；
3. 串行跑通全栈最终门禁（全部 `exit 0`、**零编译警告**）：
   - 根 7 crate：`fmt --check` / 4× `clippy --all-targets --offline -- -D warnings`（`ws`、`fs-atomic audit-guard`、`net audit-guard`、`web-portal test-util`）/ `cargo test --workspace --offline`（0 fail / 0 ignored）/ `cargo-deny licenses ok` / `cargo tree` 零 GUI 与零 `MPL-2.0`；
   - `apps/web-ui`：`build.mjs --check-portal` / `typecheck.mjs` / `node --test`（含 `panel_fingerprint.test.mjs`）/ `license-checker`（9/9 外部包 `MIT`）/ **直连真实 `gridyard-web-portal` 双浏览器 E2E**（零代理）；
   - `apps/desktop-tauri`：`fmt --check` / `clippy -D warnings`（**0 warnings**）/ `test` / `release`（**0 warnings**）/ `cargo-deny`（仅 5 `DEC-014` `MPL-2.0`）/ `.deb` + X11 烟测；
   - 卫生核查：`P0-SETUP` 6/6 基线 SHA-256 零变动、`replace_owned_state_file` 仍仅 3 处生产调用点、零新增 Rust `unsafe`、零残留进程、磁盘可用 ≥ 10 GiB、临时 3 GB 文件已清理。
4. 定稿 `docs/handoffs/T-014-handoff.md`（≤ 180 行，附 ≤ 10 步《新 `.deb` 人工桌面体验核对单》、外部门禁入口 `docs/phase0/field-kit/`、待总架构师同步项与诚实未覆盖项）；仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引；停手汇报。

---

## 3. 铁律与红线（不变量）

- **100% 离线、零新依赖**：`CARGO_HOME=$PWD/target/phase0/cargo-home`、`target/p1`、`target/p1-tauri`；严禁改动 `package*.json`、`apps/desktop-tauri/src-tauri/Cargo.*`、根/Tauri `deny.toml`；
- **编排自由度**：不写死子智能体派发方式、数量、并发上限或模型选择，仅守“同文件单写入者”与“直接核查磁盘实证和退出码”；
- **只读禁区**：严禁改 `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`docs/design/brand/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、`core_dtos.v1.json`、`core_e2e.rs` 与旧仓；
- **禁提交**：严禁切换破坏 `feat/t014-fullstack-qa-audit-stress-and-ga-prep`，严禁修改 `main`，**严禁执行 `git commit / push / merge`**；
- **诚实五态**：外部实机/校园实网（`P0-A`、`P0-B1` 余项、`P0-B2`、`P0-B3 1.x`、`P0-B4` iOS）、`BASE-005`（macOS）与 `Phase 2` 严禁伪装 `Pass`。
