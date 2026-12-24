# T-014 交接报告（四波次全量收口，待独立验收与合入）

- **任务卡**：[T-014-fullstack-qa-audit-stress-and-ga-prep.md](../tasks/active/T-014-fullstack-qa-audit-stress-and-ga-prep.md)（只读）· **续跑契约**：[T-014-chief-architect-review-and-resume.md](T-014-chief-architect-review-and-resume.md)
- **分支**：`feat/t014-fullstack-qa-audit-stress-and-ga-prep`（基于 `main @ 2f65e08`；**零 `commit / push / merge`**，`main` 未改动）
- **日期**：`2026-12-25` · **状态**：**Wave 1–4 Linux 全栈门禁全部 `Pass / exit 0`（零编译警告）**，已停手待审
- **隔离环境**：`CARGO_HOME=$PWD/target/phase0/cargo-home`、根 workspace `CARGO_TARGET_DIR=target/p1`、桌面壳 `target/p1-tauri`、工具 `target/phase0/tools/bin/`、日志与报告 `target/p1-meta/t014/`（gitignored）；可用磁盘 `130G`（≥ `10 GiB`）

## 1. 四波次完成矩阵

| 波次 | 状态 | 关键证据 |
| :--- | :--- | :--- |
| Wave 1 全栈四域只读审查 + 独立复核 | `Pass` | `0 BLOCKING / 31 MAJOR / 20 MINOR / 1 INFO`（`verified=50, unconfirmed=2`）；[audit-ledger.md](../../target/p1-meta/t014/audit-ledger.md) |
| Wave 2 修复 + 品牌图标 + `server` PoP + 打包合规 | `Pass` | `fix-{base,net,webui,desktop}.json` 收敛：`0 BLOCKING / 0 未修非 DTO 受限 MAJOR`；官方 `gridyard-{dark,light,mono}.svg` 全端替换 + `.deb` 多尺寸图标与 SBOM/Notice/Licenses |
| Wave 3 大负载压测 / 续传 / 12 选 10 / 服务端 / 6 视图 | `Pass` | [stress-report.json](../../target/p1-meta/t014/stress-report.json)（`allPass=true`）：3 GiB 门户流式、512 MiB 续传、12 选 10 与第 6 项注错、220 MiB `server` 转发、双浏览器 6 视图全 `Pass` |
| Wave 4 可移植性盘点 / SBOM / release / `.deb` / 全栈回归 | `Pass` | 统一 SBOM、4.3M `gridyard-server` release、6.62 MiB `.deb`（含图标+SBOM+Notice+Licenses）、提取二进制 X11 烟测、零代理双浏览器 E2E、全栈零警告门禁全 `exit 0` |

## 2. 审计台账统计与收口（52 条）

- **汇总**：`base`（0/4/4/0，7 verified + 1 unconfirmed）· `net/core/server`（0/9/3/1 INFO，13 verified）· `portal-desktop`（0/7/5/0，12 verified）· `webui`（0/11/8/0，18 verified + 1 unconfirmed）。
- **已修复要点**：
  - `base`（7/7 verified，`fix-base.json`）：`generation.rs` 在途拒绝高代次重开、`compat_journal.rs` 无换行撕裂尾行 + `O_NOFOLLOW|O_NONBLOCK` 拒 FIFO、`storage/util.rs` Windows `sync_dir` 前置分支、`fs-atomic/storage` Unix 测试 `cfg` 隔离、`lib.rs` 传播 `clear` 失败、`history.rs` 复合游标防同毫秒漏页。
  - `net/core/server`（13/13 verified，`fix-net.json`）：`meta.rs` 活跃租约 + 字节预留（满配额显式报 `DiskFull`）、`identity.rs` 删重复 `#[test]` + Unix `O_NOFOLLOW|O_NONBLOCK` 句柄复核与 `0o600` 校验 + Windows `sync_dir`、`pairing_actor.rs` 非阻塞 `PendingTrustRefresh`（双真实 `CoreRuntime::run` 闭环）、`dispatch.rs` 历史库失败隔离降级 + 聊天正文 `<=65,536 B` 无 NUL 边界、`session.rs` 非法清单直拒零弹窗 + `LinkClosed`/`TransferClosed` 可靠投递、`tasks.rs`/`node.rs` 单一单调总停机期限、`dto.rs` Windows 盘符/UNC `Component::Prefix` 白名单、`disco.rs` 双脉冲 `Hello` 宣告、`receiver.rs` 首快照 `.part` 清理守卫、`server/main.rs` 脱敏订阅者输出 + 可选 `require_directory_pop`（默认 `false`，含 SHA-256 `seen_pops` 跨请求/跨操作防重放）。
  - `portal/webui`（6 `portal` + 19 `webui`，`fix-webui.json`）：新增 `fs-atomic::publish_compat_journaled_cancellable`，`upload.rs` 将兼容发布全量复制移出 `GenerationWatch::synchronize_blocking()`（仅最终提交持短闸门，中复制撤权/过期/停机回归通过）；`desktop/portal` favicon 换为 `gridyard-dark.svg` 内联 SVG 并于 [pages.rs](../../crates/gridyard-web-portal/src/pages.rs#L144) 最小放行 `img-src data:;`（仍 `default-src 'none'`）；修复 `@media` 嵌套 `:root[data-reduced-motion="true"]` 无效 CSS、弹窗 IME/背景 `inert`、重复信任库横幅、`chat_received` 未知层级、`ArrowLeft`/`ArrowRight` 导航与全量 `安全` 词扫描；Wave 3 实测额外抓出并修复 [styles.css](../../apps/web-ui/desktop/styles.css#L1160-L1178) 窄屏 `.gy-topbar` 换行防 `.gy-brand` 与 `.gy-topbar-pills` 重叠。
  - `desktop`（`fix-desktop.json`）：`single_instance.rs` `uid`/非链接/`0o700`/`0o600` + `accept()` 有界退避（含 `OutOfMemory`），并修复 3 处 Windows 隐患（edition 2021 `let`-chain、`max_instances(1)` 复用改 `disconnect()`、按用户+目录隔离管道名）；`host.rs` 收紧 Win/macOS `ipconfig`/`ifconfig` 解析并删冗余 `.trim()`；`main.rs` 保留核心 `JoinHandle` 于 `timeout` 外并对超时/失败返回退出码 `1`；移除冗余 `ipc::set_compat_publish_mode`；`gridyard-dark.svg` 离线光栅化 `32/128/128@2x/256` RGBA PNG + `gridyard-desktop.svg`；`build_deb.py` 扩展强制 fail-closed `--sbom` + `THIRD_PARTY_NOTICES.md` + `LICENSE-MIT` + `LICENSE-APACHE`（`/usr/share/doc/gridyard-desktop/`，`0o644`）。
- **冻结 DTO 受限 / 未确证遗留（待总架构师裁决，未擅改 `core_dtos.v1.json`）**：
  - `webui#1`（缺发送侧会话创建事件）、`webui#2`（`chat_sent` 缺 `peer_id`/`correlation_id`，已收紧为防跨对端错标）、`webui#4`（缺路径层级变更事件，未知层级默认禁聊）、`webui#18`（错配详情缺独立已钉扎/新收指纹字段）。
  - `BASE-005`（`unconfirmed`：`crates/gridyard-fs-atomic/src/platform/macos.rs:76` `ENOTSUP`/`Unsupported` 分类，待 macOS 工具链验证）。
  - `webui#16`（代码已置移动端 `.gy-relay-summary` `min-height: var(--gy-touch-min)` 且双浏览器实测 `44px`，因前序 IAB 截图超时仍标原 `unconfirmed` 口径）。

## 3. Wave 3 量化实测表（临时大文件已全部清理）

| 用例 | 实测指标 | 阈值 / 判定 |
| :--- | :--- | :--- |
| S1a 真实门户 3 GiB 流式上传 | `3,221,225,472 B`（`590.8 MiB/s`，上传 `5199.6 ms` + 磁盘复算 `1001.3 ms`），客户端/回执/磁盘 SHA-256 `771fd238...ea75` 一致；126 次采样 `VmRSS`/`VmHWM` `8932→9756 KiB`（**`+0.80 MiB`**） | `≤ 64 MiB` / **`Pass`** |
| S1b 门户中途取消（64 MiB 后 RST） | 观察到 `.part` 后 abrupt 断连，清理耗时 **`6.51 ms`**，`publishedTargetExists=false`，目录清空 | `≤ 500 ms` / **`Pass`** |
| S2a `gridyard-net` 512 MiB 续传 | 断连于 `74,448,896 B`（1 MiB 对齐），升代次 `gen=2` 续传 `2432.0 ms`，`blake3`/`sha256` 逐字节一致，零残留 | 一致 / **`Pass`** |
| S2b 64 MiB 同大小同 `mtime_ns` 篡改 | 翻转 offset `4096` 字节（保持 `size=67108864`、`mtime_ns` 不变），续传拒报 `ManifestMismatch: source_manifest_changed`，零发布零残留 | 拒收 / **`Pass`** |
| S3a 12 选 10 批量隔离 | 12 候选节点选 10，10 个互异 `session_id`，`10/10` 哈希一致，`leakReports=[]`，未选 2 台零事件零文件 | 零泄漏 / **`Pass`** |
| S3b 10 文件第 6 项 `TamperChunk` | `saved=5 / failed=1 / incomplete=4`，线帧 `FileFailed(DigestMismatch)`，前 5 文件完好无回滚，后 5 项不存在，`.part` 清理 **`0.13 ms`** | `≤ 500 ms` / **`Pass`** |
| S4 真实 `gridyard-server` release 220 MiB 转发 | `tx==rx==230,686,720 B`（`20.7 MiB/s`，`sha256=128a4212...41a`）；PoP 缺失/伪造/重放全拒 `PermissionDenied`；`zeroRegularDataFds=true`（208 次采样）、`serverCwdEmpty=true`；`VmRSS`/`VmHWM` `5040→5204 KiB`（**`+0.16 MiB`**）；`SIGTERM` **`2.51 ms`**（`exit=0`） | `≤ 32 MiB` 零落盘 / **`Pass`** |
| 桌面 6 视图双浏览器（Chrome 142 / Firefox 143） | 6 视图 + ARIA + 7/7 键盘导航、亮/暗主题、`1280×800` 与 `390×844` 零溢出零重叠（修复 `.gy-topbar` 后）、64-hex `.gy-wrap-anywhere` 3 行换行、`.gy-relay-summary` 移动 `44px`、降动效保留 `60000ms` 倒计时、`scroll-padding-top` `72px/112px`、零控制台/CSP/外链、`HttpCompatAlertDialog` 焦点陷阱/Enter 守卫/`inert`、零 `"安全"` | 全项 / **`Pass`** |

## 4. Wave 4 发行物与全栈最终门禁（全部 `exit 0`、零警告）

- **统一离线 SBOM**：`target/p1-meta/t014/sbom.json`（`119,425 B`，SHA-256 `8eda55cec2bcbbb2579dbaee7567a3d32b9246913e17f274d36b58c6c9349397`）：`core` 164（外部 157）、`tauri` 460（外部 453，仅 5 个 `DEC-014` `MPL-2.0`）、`web-ui` 10（外部 9/9 `MIT`）。
- **`gridyard-server` release**：`target/p1/release/gridyard-server`（`4,418,272 B`，SHA-256 `0493d80b08bec1762f32c354ad005f615c17e96e29a8886e48b649dac65849ad`；`ldd` 仅 `libgcc_s`/`libm`/`libc`/`ld-linux`）。
- **Linux `.deb`**：`target/p1-meta/t014/w4/gridyard-desktop_0.1.0_amd64.deb`（`6,941,780 B`，SHA-256 `61b0c724be28ea46a7fc30690e778eccbd4c9ec5e9a7dd4d79def240649d1f40`；内置二进制 SHA-256 `3c5b330c9f8ead25cc4b9b3c2bbec2a7cf965802f96dd2f7e5a65377b8a5cfe5`，`extractedShaMatch=true`；`ldd` `127/0` 缺失；图标 `32/128/256/scalable` 与 `/usr/share/doc/gridyard-desktop/{sbom.json,THIRD_PARTY_NOTICES.md,LICENSE-MIT,LICENSE-APACHE}` 全 `0o644 Pass`、`docDirMode=0o755`）。
- **提取二进制 X11 烟测**（`DISPLAY=:0`，`dmabufDisabled=true`）：`Pass`；`ipc/` `0o700`、`activate.sock` `0o600`（`201.18 ms`）；`portalProbe` `200 OK` / `https` / 指纹 64-hex / 零 `"安全"` / 内嵌样式 / 暗底内联 favicon；3 进程 `RSS 357.078 MiB` / **`PSS 95.168 MiB`**；第二实例 `23.44 ms`（`exit 0`）；`SIGTERM` `31.54 ms`（`exit 0`、`childReapMs=1608.97`、`remainingChildren=[]`、`activateSockCleaned=true`、`blockedNavWarnings=false`）。

| 门禁 | 关键结果 | 日志（`target/p1-meta/t014/w4/`） |
| :--- | :--- | :--- |
| 根 7 crate 格式 / 4× Clippy | `fmt --check`、`ws`/`fs-atomic audit-guard`/`net audit-guard`/`web-portal test-util` 全 `warnings=0` | `01-root-fmt-final.log`, `02{a..d}-*.log` |
| 根 7 crate 测试 | `cargo test --workspace --offline` raw `568` / 去重 **`566 passed / 0 failed / 0 ignored`**（复跑 `web-portal` `124/124`） | `03-root-test.log`, `03d-test-portal-final.log` |
| 根 7 crate 许可与依赖树 | `cargo-deny`: `licenses ok`；`cargo tree`: 零 GUI / 零 `MPL-2.0` 命中 | `04-root-deny.log`, `05-root-tree.log` |
| `apps/web-ui` | `--check-portal` 零漂移、`typecheck`、`node --test` **`35/35`**、外部 npm 9/9 `MIT` | `06-webui-final.log`, `00-sbom.log` |
| 零代理双浏览器直连 E2E | `gy-portal-e2e-harness` + `browser_e2e_direct.mjs`：Chrome 142 & Firefox 143 7/7 项 `Pass`（零 CSP 违例） | `07a-*.log`, `07b-browser-e2e-direct-final.log` |
| `apps/desktop-tauri` | `fmt`、`clippy -D warnings`（`warnings=0`）、`test`（`9/9`）、`release`（`warnings=0`）、`cargo-deny`（`licenses ok`） | `08..12-tauri-*.log`, `*-final.log` |
| 卫生与基线 | `P0-SETUP` 6/6 SHA-256 `mismatch=0`、`FORBIDDEN_ANY=[]`、`replace_owned_state_file` 3 处、`ADDED_UNSAFE_LINES=0`、零 `#[ignore]`、零残留进程、磁盘 `130G` | 本次终端实时复核 |

## 5. 跨平台可移植性静态盘点（本机仅 `x86_64-unknown-linux-gnu`）

- **`gridyard-fs-atomic` 平台后端接口 parity**：`linux.rs`、`macos.rs`、`windows.rs`、`unsupported.rs` 的 8 项 `pub(crate)` 原语签名一致；Windows/macOS 交叉编译与实机运行 **`NotRun`**。
- **`windows-sys` / `libc` 版本一致性**：`libc` 双 lockfile 统一 `0.2.191`；直接依赖 `gridyard-fs-atomic` 钉死 `windows-sys = 0.61.2`（与 `tokio`/`mio`/`socket2`/`errno` 一致）；根 `Cargo.lock` 仅 `ring 0.17.14` 传递 `0.52.0`；桌面 `Cargo.lock` 另含 `jni 0.21.1` → `0.45.0` 与 `dirs-sys 0.5.0` → `0.101.0`。
- **Win/macOS 实机待验重点**：`dto.rs` 盘符/UNC 路径正负例、`storage/util.rs` & `net/identity.rs` & `web-portal/tls_cert.rs` 目录 sync 无操作策略、`single_instance.rs` Windows 命名管道 `disconnect()` 复用与 SID DACL 加固、`host.rs` `ipconfig`/`ifconfig` 实机输出、`BASE-005` macOS `ENOTSUP`/`ErrorKind::Unsupported`。

## 6. 新 `.deb` 人工桌面体验核对单（≤10 步）与外部门禁入口

1. `sudo apt install ./gridyard-desktop_0.1.0_amd64.deb` 核对无缺依赖，启动菜单显示新版暗底品牌图标；
2. 检查 `/usr/share/doc/gridyard-desktop/` 含 `sbom.json`、`THIRD_PARTY_NOTICES.md`、`LICENSE-MIT`、`LICENSE-APACHE`（均 `0644`）；
3. 首次启动确认顶部仅显示无外链本地状态，无 `"安全"` 字样与默认明文 HTTP 端口监听；
4. 缩放窗口至桌面宽屏与窄屏，核对顶栏无重叠、6 视图切换流畅、亮/暗主题与降动效开关生效；
5. 打开「Web 门户」，核对完整 64-hex 指纹显示与浏览器标签页暗底 favicon 可见；
6. 开启明文 HTTP 确认红字弹窗初始焦点在「保持 HTTPS 默认档」、未勾选禁用危险按钮、`Esc` 可退；
7. 测试托盘最小化、再次运行 `gridyard-desktop` 唤起已有窗口并核对零双实例；
8. 拖放文件并输入接收目录，执行局域网互传与中文 IME（`fcitx5`/`IBus`）PIN 输入验证；
9. 执行退出 / `SIGTERM` 确认无残留进程与 `ipc/activate.sock` 已清理。
- **外部门禁实机执行入口**：直接引用 [docs/phase0/field-kit/](../phase0/field-kit/)（`README.md`、`b1-linux-manual.template.json`、`b2-windows-manual.template.json`、`b3-macos-manual.template.json`、`b4-phone-manual.template.json`、`p0-a-survey.template.json`、`verify_field_reports.py`）。

## 7. 待总架构师裁决 / 同步与诚实未覆盖

- **建议登记/裁决（未改冻结文档）**：① 决定是否为 `webui#1/#2/#4/#18` 扩展 `CoreEvent` DTO（发送会话起始、`chat_sent` 关联 ID、路径层级事件、错配双指纹）；② 确认 `gridyard-proto/src/control/chat.rs` 是否同步补 `65,536 B`/无 NUL 限制（当前 Core 已双端阻断）；③ 评估 `desktop-tauri` 是否后续补轻量 stderr `tracing` 订阅者；④ 记录 `upload_rss` 在前序高负载（load ~5.64）下曾 2 次 60s 超时、随后 6/6（含 Wave 3 3 GiB 与 Wave 4 串行）稳定通过，建议持续关注 CI 负载隔离；⑤ `docs/tasks/active/T-014` 白名单内额外涉及 `crates/gridyard-web-portal/src/pages.rs`（1 行 CSP `img-src data:;`）、`crates/gridyard-fs-atomic/src/lib.rs`（可取消兼容发布辅助）与 `target/p1-meta/t014/` 报告脚本（均在 `§4` crate 白名单内）。
- **诚实未覆盖项**：`P0-A` 校园实网 `NET-01..06`、`P0-B1` 余项（Wayland / KDE / Dolphin / 干净机安装 / 人工 IME 与视觉）、`P0-B2` Windows、`P0-B3` macOS（`1.x`）、`P0-B4` iOS Safari、`BASE-005`（macOS）、物理多机 LAN 广播发现、`Phase 2`（`T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`）。
