# Phase 0 P0-B5/P0-B1 收口交接

- **分支/目标**：`feat/p0-b5-b1`；Linux/x86_64；基线 HEAD `55faa3199844ab4b9bcf1ce7f78dc60ced8b03c7`。
- **架构优化（查收补强）**：① `b1-tauri-linux/src-tauri/Cargo.toml` 补齐 `image-png` 特性与 `clippy` 禁 `unwrap`/`expect`/`panic`；② `P0-B1.py` 改为 `tsc` 编译产出 `dist/app.js` + 复制 `index.html`（去 `.gitignore` 忽略依赖）并支持 `--manual-report` / `manual-verification.json` 人工结果消费；③ `P0-B5.py` 纳入第 5 个 Cargo 原型 `b1-tauri-linux`（共 289 个待扫描目标）并显式防缺锁崩溃；④ 重跑验证通过且正式收据摘要已入库追踪。
- **正式命令及退出码**：
  - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B5 --attempt 3` → `10`（`Blocked`）。
  - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B1 --attempt 3` → `10`（`Blocked`）。
  - B1 内部：`tsc -p .../tsconfig.json` → `0`（干净 `dist/` 已重建）；`cargo build --offline --release` → `101`（缺 `tauri`）；DBus/StatusNotifier/X11 探针 → `0/0/0`；`pkg-config --modversion webkit2gtk-4.1` → `1`。
  - B5 `cargo-deny` 与 npm 许可扫描均 `NotRun`（工具未安装/未登记）。
- **正式 gate**：
  - `docs/phase0/results/20261217T065154427300Z-P0-B5-attempt-3-9d620ffc3c68/gate.json`（5 Cargo 原型、1 npm 项目、289 待扫目标）。
  - `docs/phase0/results/20261217T065155432118Z-P0-B1-attempt-3-8902103749bd/gate.json`（`staticContract=Pass`、`typescriptStrict=Pass`、`distGenerated=true`、`binaryProduced=false`、`pivotEligible=false`）。
- **未覆盖与精确解锁**：B5 需安装登记 `cargo-deny`、npm 扫描器并生成 `frontend/package-lock.json` 后重跑过门（`exit 0`）；B1 需系统安装 `webkit2gtk-4.1`/GTK/AppIndicator 开发包、预拉 `tauri` 离线缓存并按下方清单实测（不满足 §2.5 硬阈值不触发 Pivot）。
- **≤5 分钟人工手测清单（当前均 `NotRun`）**：
  1. X11 与 Wayland 各用 `fcitx5`/`IBus` 输入中文：验证候选窗跟光标、预编辑 `Enter` 不误发、上屏 `Enter` 发送、`Shift+Enter` 换行。
  2. GNOME（有/无 AppIndicator）与 KDE 各启动一次：验证托盘图标、左键唤回、右键菜单、关窗保活及无托盘降级提示。
  3. Nautilus/Dolphin 拖入多文件及含中文/空格目录：验证页面不跳转且 Rust 收到完整路径。
  4. 无开发环境干净机安装 `.deb`/`.rpm`、运行 AppImage，记录冷启 ms 与空闲 RSS MiB 并写入 `manual-verification.json`。
