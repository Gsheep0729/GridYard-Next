# 开发环境搭建指南（Dev Setup）

本指南说明如何从全新克隆开始配置 **GridYard-Next** 开发环境、运行测试与排障。仓库采用 **核壳分离** 的多工作区结构：

- **根 Cargo Workspace（无 UI，7 个 crate）**：`Cargo.toml`（`edition = "2024"`、`rust-version = "1.100"`），零 GUI、零 `MPL-2.0`。
- **桌面壳独立 Cargo Workspace**：`apps/desktop-tauri/src-tauri/Cargo.toml`（`edition = "2021"`，Tauri 2，仅按 `DEC-014` 豁免 5 个未修改上游 `MPL-2.0` crate）。
- **共享前端与门户**：`apps/web-ui/`（桌面端 React 19 + `zod@4` + `esbuild`；门户零框架严格 TS + `zod/mini` + `esbuild`）。

---

## 1. 克隆仓库

```bash
# 推荐（SSH，见 DEC-011）
git clone git@github.com:Gsheep0729/GridYard-Next.git
cd GridYard-Next

# 或 HTTPS 只读克隆
git clone https://github.com/Gsheep0729/GridYard-Next.git
cd GridYard-Next
```

> 开发者在贡献代码前请先阅读 [AGENTS.md](../../AGENTS.md) 与 [docs/STATUS.md](../../docs/STATUS.md)，了解单写入者、只读禁区（`tests/e2e-oracle/`、`docs/specs/` 等）与分支纪律。

---

## 2. 系统依赖与工具链安装

### 2.1 Ubuntu / Debian（24.04 及兼容发行版）

```bash
sudo apt update
sudo apt install -y \
  build-essential pkg-config curl git dpkg-dev \
  libwebkit2gtk-4.1-dev \
  libgtk-3-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev \
  librsvg2-common \
  libssl-dev \
  libdbus-1-dev \
  libglib2.0-dev \
  libsoup-3.0-dev \
  libjavascriptcoregtk-4.1-dev \
  python3 python3-gi gir1.2-gdkpixbuf-2.0
```

> 如需无网/纯静态查看图标无需 `librsvg2-common`，但运行 `scripts/render_brand_icons.py` 光栅化 SVG 图标时依赖 `python3-gi` + `gir1.2-gdkpixbuf-2.0` + `librsvg2-common`。

### 2.2 Rust 工具链

仓库根 workspace 使用 **Rust 1.100+（`edition = "2024"`）**。实测基线：`rustc 1.100.1`、`clippy 0.1.100`、`rustfmt 1.11.0-stable`。

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustup component add clippy rustfmt
rustc --version && cargo clippy --version && cargo fmt --version
```

### 2.3 Node.js 与 npm

实测基线：`node v22.18.0`、`npm 10.9.3`。

```bash
node --version && npm --version
cd apps/web-ui && npm ci
```

### 2.4 合规审计工具（`cargo-deny` 与 `license-checker`）

```bash
# 常规联网环境安装
cargo install --locked cargo-deny
npm install -g license-checker
```

实测基线：`cargo-deny 0.22.3`、`license-checker 4.3.0`。仓库隔离工作站也可直接复用已预置的 `target/phase0/tools/bin/cargo-deny` 与 `target/phase0/tools/bin/license-checker`（脚本会自动探测）。

---

## 3. 双路径构建：常规联网 vs 仓库隔离离线缓存

### 路径 A：常规联网构建（外部克隆 / CI）

```bash
# 1. 根核心 7 crate
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 2. 前端与内嵌门户（注：typecheck.mjs 依赖预置 tsc 7.0.2，见 §6.4）
(cd apps/web-ui && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs)

# 3. 桌面壳独立 workspace
(cd apps/desktop-tauri/src-tauri && cargo test)
```

### 路径 B：仓库隔离离线构建（受限/离线开发机）

若当前机器已准备 `target/phase0/cargo-home` 与 `target/phase0/tools/bin/`：

```bash
export CARGO_HOME="$PWD/target/phase0/cargo-home"
export PATH="$PWD/target/phase0/tools/bin:$PATH"

# 1. 根核心 7 crate（固定构建目录 target/p1）
CARGO_TARGET_DIR="$PWD/target/p1" cargo fmt --all -- --check
CARGO_TARGET_DIR="$PWD/target/p1" cargo clippy --workspace --all-targets --offline -- -D warnings
CARGO_TARGET_DIR="$PWD/target/p1" cargo test --workspace --offline
CARGO_TARGET_DIR="$PWD/target/p1" cargo deny --offline check licenses

# 2. 前端（离线，禁止修改 package-lock.json）
(cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs)

# 3. 桌面壳独立 workspace（固定构建目录 target/p1-tauri）
(
  cd apps/desktop-tauri/src-tauri
  CARGO_TARGET_DIR="$OLDPWD/target/p1-tauri" cargo fmt -- --check
  CARGO_TARGET_DIR="$OLDPWD/target/p1-tauri" cargo clippy --all-targets --offline -- -D warnings
  CARGO_TARGET_DIR="$OLDPWD/target/p1-tauri" cargo test --offline
  CARGO_TARGET_DIR="$OLDPWD/target/p1-tauri" cargo deny --offline check licenses
)
```

> **提示**：切勿删除整个 `target/phase0/` 目录，否则会丢失预置离线 `cargo-home`、`tools/` 与历史基线工具。

---

## 4. 关键 feature 审计与边界检查

根核心工作区必须额外通过以下编译守卫（全部零警告）：

```bash
cargo clippy -p gridyard-fs-atomic --features audit-guard --all-targets -- -D warnings
cargo clippy -p gridyard-net --features audit-guard --all-targets -- -D warnings
cargo clippy -p gridyard-web-portal --features test-util --all-targets -- -D warnings
```

如修改了 `apps/web-ui/portal/` 或其引用的 `shared/` 文件，必须重新同步门户内嵌资源：

```bash
cd apps/web-ui
node scripts/build.mjs --sync-portal
node scripts/build.mjs --check-portal
```

---

## 5. 开发期运行桌面端与常用环境变量

构建完成后可直接运行桌面二进制（建议开发期使用隔离目录避免污染个人数据）：

```bash
export WEBKIT_DISABLE_DMABUF_RENDERER=1
export GY_APP_DATA_DIR="$PWD/target/dev-data"
export GY_RECEIVE_DIR="$PWD/target/dev-recv"
export GY_DEVICE_NAME="GridYard-Dev"
export GY_PORTAL_PORT=8443
./target/p1-tauri/release/gridyard-desktop-tauri
```

支持的环境变量一览（定义于 `apps/desktop-tauri/src-tauri/src/{host,main}.rs`）：

| 变量 | 说明 | 默认值 |
| :--- | :--- | :--- |
| `WEBKIT_DISABLE_DMABUF_RENDERER` | Linux 下禁用 WebKitGTK DMABUF 渲染器并自动切 `solid` 材质 | Linux 默认设为 `1` |
| `GY_APP_DATA_DIR` | 覆盖应用数据目录（含 `trust_pins.json`、SQLite 与 `ipc/activate.sock`） | 系统本地数据目录 `/gridyard` |
| `GY_RECEIVE_DIR` | 覆盖默认文件接收目录 | 下载目录 `/GridYard`（若无下载目录则回落 `<GY_APP_DATA_DIR>/received`） |
| `GY_DEVICE_NAME` | 覆盖本机设备显示名（最多 64 字符） | `HOSTNAME` / `COMPUTERNAME` / `GridYard-Desktop` |
| `GY_LAN_ADDRS` | **空白分隔**的候选局域网 IP 列表（仅允许回环/私网/链路本地/ULA；不支持纯逗号分隔） | 自动本地枚举 |
| `GY_PORTAL_PORT` | 局域网 Web 门户 HTTPS 开发调试端口覆盖（`1024..=65535`，非法值忽略并回落持久化 `web_portal_port`；不隐式开启门户、不自动改写持久化端口） | 读取 `web_portal_port`（缺省 `8443`） |
| `GY_LISTEN_PORT` | 原生 P2P 监听端口（`0` 表示自动选择） | `0` |
| `GY_DISABLE_PORTAL` | 进程级最高优先强制禁用开关（设为 `1` 或 `true` 拒绝启动门户且不改写偏好） | 关闭（门户默认关闭，读 `web_portal_enabled`） |

桌面端在 stderr 输出轻量脱敏 `tracing` 日志（自动脱敏 `PIN`/`Token`/`ticket`/`sig`/`auth`/`Sec-WebSocket-Protocol` 等字段，单行 UTF-8 安全截断至 `2048 B`）。

---

## 6. 常见问题排障

1. **Ubuntu `noble-updates` 源冲突或缺包**：先运行 `sudo apt update --fix-missing`，确认 `/etc/apt/sources.list.d/ubuntu.sources` 未混用不同发行版代号或镜像延迟；`libgtk-3-0t64` 为 Ubuntu 24.04 包名，老版本为 `libgtk-3-0`。
2. **`cargo: command not found`**：确认已执行 `source "$HOME/.cargo/env"`，或在非交互 shell 中将 `$HOME/.cargo/bin` 加入 `PATH`。
3. **Linux WebKitGTK 白屏 / 黑屏 / 闪退**：保持 `WEBKIT_DISABLE_DMABUF_RENDERER=1`（`.deb` 的 `.desktop` 启动器与程序入口均已默认注入）；若 Wayland 下输入法异常，可临时尝试 `GDK_BACKEND=x11`。
4. **`tsc 7.0.2` 与类型检查前置条件**：`apps/web-ui/package.json` 当前未将 `typescript` 写入依赖，`node apps/web-ui/scripts/typecheck.mjs` 会调用预置路径 `target/phase0/tool-installs/typescript/node_modules/.bin/tsc`（实测 `7.0.2`）。全新克隆若无该隔离目录，运行 `npm run typecheck` 或 `scripts/package_linux.sh` 会报 `ENOENT`；需先单独安装/准备对应 `tsc`（或仅运行 `npm run build && npm test`），并保持 `"strict": true` 与 `"noUncheckedIndexedAccess": true`、零 `any`。
5. **图标权限不是 `0644`**：Git 仅跟踪可执行位，以 `umask 0002` 检出后 PNG 可能为 `0664`。运行 `python3 scripts/render_brand_icons.py` 或 `scripts/package_linux.sh` 会自动修正为 `0644`。
6. **磁盘空间不足**：如触发构建告警，可仅清理 `target/p1/debug`、`target/p1-tauri/debug` 等可重建子目录，**严禁删除 `target/phase0/`**。

相关阅读：[构建与打包指南](build-and-packaging.md) · [服务端部署指南](server-deployment.md) · [返回首页](../../README.md)
