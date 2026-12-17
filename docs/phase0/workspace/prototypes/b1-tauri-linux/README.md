<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# P0-B1 Linux Tauri 2 微原型

这个目录是 Phase 0 的独立 Linux 宿主探针，不属于 `apps/desktop-tauri/`，也不加入仓库 Rust workspace。

## 目标

- 前端 `frontend/app.ts` 记录 `compositionstart/update/end`、`isComposing`、Enter 与 Shift+Enter。
- Rust 使用 Tauri 2 `tray-icon`：托盘左键唤回，右键显示/退出，关窗隐藏保活。
- 会话 DBus 缺失、StatusNotifierWatcher 不存在或托盘初始化失败会捕获错误并通过宿主状态降级提示；托盘不可用时关窗正常退出，避免隐藏后无法唤回。
- DOM `dragenter/dragover/drop` 全部 `preventDefault`，Rust 接收 Tauri 原生拖入路径并回显多文件、中文和空格路径。
- `tauri.conf.json` 请求 `deb`、`rpm`、`appimage` 三种 Linux 包。

## 本地操作

在仓库根目录执行，避免从外来下载/解包目录运行解释器或构建工具：

```text
/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node \
  /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc \
  -p /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/prototypes/b1-tauri-linux/tsconfig.json

/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo \
  build --manifest-path docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/Cargo.toml \
  --target-dir target/phase0/b1-tauri-target --offline
```

实际门禁仍须执行 `P0-B1.py`；本轮不调用 `run_gate.py`，也不创建正式 results attempt 目录。
