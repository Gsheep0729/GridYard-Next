#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Read-only Phase 1 offline readiness and dependency gap auditor (stdlib only).

Scans local caches, offline toolchains, spec drafts, ADR-001, disk capacity, and
the P0-B5 SBOM baseline without network access, package installation, or writes
outside the explicitly designated JSON output file.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from typing import Any

SCHEMA_VERSION = 1
DISK_WARN_FREE_GIB = 10.0
DISK_CRITICAL_FREE_GIB = 3.0
DEFAULT_REL_OUTPUT = Path("target/phase0/t008-runs/phase1-readiness.json")
DEFAULT_SBOM_REL = Path("target/phase0/b5-sbom/phase0-sbom.json")
DEFAULT_CARGO_HOME_REL = Path("target/phase0/cargo-home")
DEFAULT_TOOL_INSTALLS_REL = Path("target/phase0/tool-installs")
DEFAULT_TOOLS_BIN_REL = Path("target/phase0/tools/bin")
DEFAULT_FRONTEND_REL = Path("docs/phase0/workspace/frontend")
DEFAULT_PROTOTYPES_REL = Path("docs/phase0/workspace/prototypes")
DEFAULT_IPC_SCHEMAS_REL = Path(
    "docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/ipc_schemas.ts"
)
DEFAULT_B1_LOCK_REL = Path(
    "docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/Cargo.lock"
)
DEFAULT_SPEC_DRAFTS_REL = Path("docs/handoffs/spec-drafts")
DEFAULT_ADR_REL = Path("docs/adr/ADR-001-architecture.md")
DEFAULT_RESULTS_REL = Path("docs/phase0/results")
DEFAULT_TOOLCHAIN_BIN = Path(
    "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
)
DEFAULT_CARGO_BIN = Path("/home/gy_ubuntu/.cargo/bin")
DEFAULT_NODE_BIN = Path("/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin")

FORBIDDEN_OUTPUT_ROOTS = (
    Path("crates"),
    Path("apps"),
    Path("docs/specs"),
    Path("tests/e2e-oracle"),
    Path("docs/tasks"),
    Path("docs/decisions"),
    Path("docs/design"),
    Path("docs/phase0/results"),
)

REQUIRED_TOOLCHAIN_TOOLS = (
    "rustc",
    "cargo",
    "rustdoc",
    "clippy-driver",
    "cargo-clippy",
    "rustfmt",
    "cargo-fmt",
    "rust-analyzer",
)

FRONTEND_KEY_PACKAGES = (
    "zod",
    "eslint",
    "vitest",
    "@tauri-apps/api",
    "react",
    "vue",
    "tailwindcss",
    "@tanstack/virtual",
)


@dataclass(frozen=True)
class DepSpec:
    name: str
    ecosystem: str  # "rust_crate" | "rust_concept" | "npm_pkg" | "tool"
    patterns: tuple[str, ...]
    priority: str  # "P0" | "P1" | "P2"
    purpose: str
    remediation: str
    license_note: str
    case_sensitive: bool = False
    alternative_crates: tuple[str, ...] = ()
    zero_dep_alt_id: str | None = None


DEP_CATALOG: tuple[DepSpec, ...] = (
    # Core Rust crates expected to be cached
    DepSpec("tokio", "rust_crate", ("tokio",), "P0", "异步运行时与 Actor/mpsc 调度", "已缓存直接复用（统一单一版本）", "MIT"),
    DepSpec("tokio-util", "rust_crate", ("tokio-util",), "P0", "TaskTracker 与 CancellationToken 汇合", "已缓存直接复用", "MIT"),
    DepSpec("tokio-rustls", "rust_crate", ("tokio-rustls",), "P0", "Tokio TLS 1.3 传输封装", "已缓存直接复用", "MIT/Apache-2.0"),
    DepSpec("yamux", "rust_crate", ("yamux",), "P0", "TCP 上应用层多流复用（非消除 TCP 丢包 HoL）", "已缓存直接复用", "MIT/Apache-2.0"),
    DepSpec("rustls", "rust_crate", ("rustls",), "P0", "TLS 1.3 RPK 与本地 HTTPS（纯 Rust，零 OpenSSL）", "已缓存直接复用", "Apache-2.0/ISC/MIT"),
    DepSpec("ring", "rust_crate", ("ring",), "P0", "密码原语、Ed25519、HMAC 与常量时间比对", "已缓存直接复用；Phase 1 替代 constant_time_eq", "Apache-2.0/ISC"),
    DepSpec("rcgen", "rust_crate", ("rcgen",), "P0", "Web 门户本地自签 X.509 证书生成", "已缓存直接复用", "MIT/Apache-2.0"),
    DepSpec("axum", "rust_crate", ("axum",), "P0", "内嵌 HTTPS/WS Web 门户框架", "已缓存直接复用", "MIT"),
    DepSpec("hyper", "rust_crate", ("hyper",), "P0", "HTTP/1.1 边界与流式上传底层", "已缓存直接复用；保留全路由禁 TE", "MIT"),
    DepSpec("serde", "rust_crate", ("serde",), "P0", "跨模块与 IPC DTO 序列化", "已缓存直接复用（建议收敛至单一版本）", "MIT/Apache-2.0"),
    DepSpec("serde_json", "rust_crate", ("serde_json",), "P0", "JSON 控制帧/备份/诊断编码", "已缓存直接复用（注意 3 个缓存版本）", "MIT/Apache-2.0"),
    DepSpec("blake3", "rust_crate", ("blake3",), "P0", "PeerId、块级与整文件完整性校验", "已缓存直接复用", "CC0-1.0/Apache-2.0"),
    DepSpec("sha2", "rust_crate", ("sha2",), "P1", "DER SHA-256 指纹与摘要", "已缓存直接复用（注意 2 个缓存版本）", "MIT/Apache-2.0"),
    DepSpec("zstd", "rust_crate", ("zstd",), "P0", "独立分块压缩与续传流水线", "已缓存直接复用（注意 2 个缓存版本）", "MIT"),
    DepSpec("tauri", "rust_crate", ("tauri",), "P1", "Tauri 2 三端桌面宿主（仅 apps/desktop-tauri）", "已缓存；core 等业务 crate 严禁依赖", "MIT/Apache-2.0"),
    DepSpec("wry", "rust_crate", ("wry",), "P1", "系统 WebView 绑定（仅桌面宿主传递依赖）", "已缓存；受系统 WebKitGTK/WebView2 条款约束", "MIT/Apache-2.0"),
    DepSpec("tracing", "rust_crate", ("tracing",), "P1", "结构化脱敏诊断日志门面", "已缓存；另缺 tracing-subscriber 离线包", "MIT"),
    DepSpec("rand", "rust_crate", ("rand",), "P1", "非秘密随机与测试采样（秘密仍优先 ring SystemRandom）", "已缓存直接复用", "MIT/Apache-2.0"),
    DepSpec("libc", "rust_crate", ("libc",), "P0", "Linux/macOS 原子无覆盖发布 FFI（仅 fs-atomic）", "已缓存直接复用", "MIT/Apache-2.0"),
    DepSpec("constant_time_eq", "rust_crate", ("constant_time_eq",), "P2", "m6 原型 SPKI 常量时间比对", "已缓存；SPEC-02 计划迁移至 ring::constant_time", "CC0-1.0/MIT-0/Apache-2.0"),
    # Missing Rust crates explicitly referenced in spec-drafts / ADR-001
    DepSpec(
        "rusqlite",
        "rust_crate",
        ("rusqlite",),
        "P0",
        "SQLite 历史库与迁移（bundled + WAL FIFO Actor）",
        "离线预取 crate 及传递依赖至 cargo-home/vendor，更新 Cargo.lock 与 SBOM",
        "MIT；须配合 bundled libsqlite3-sys 核验 C 源码声明",
    ),
    DepSpec(
        "libsqlite3-sys",
        "rust_crate",
        ("libsqlite3-sys",),
        "P0",
        "rusqlite bundled 内嵌 SQLite C 引擎（无系统 sqlite 依赖）",
        "随 rusqlite 同步离线预取并确认 cc/vcpkg/pkg-config 依赖完整",
        "MIT 包装 + SQLite C 公有领域（须核验 deny.toml 与 NOTICE）",
    ),
    DepSpec(
        "quinn",
        "rust_crate",
        ("quinn",),
        "P1",
        "UDP 畅通路径下无传输层 HoL 的 QUIC 竞争通道",
        "离线预取 quinn/quinn-proto/quinn-udp 并对齐 rustls 0.23 + ring",
        "MIT/Apache-2.0；须复核新增传递依赖及 TLS feature 一致性",
    ),
    DepSpec(
        "keyring",
        "rust_crate",
        ("keyring",),
        "P1",
        "三端 OS 钥匙串存储本机 Ed25519 私钥",
        "离线预取 keyring 及三端后端（Linux secret-service/Win/macOS）",
        "MIT/Apache-2.0；须确认 Linux 后端未引入 OpenSSL/GPL 依赖",
    ),
    DepSpec(
        "mdns-sd",
        "rust_crate",
        ("mdns-sd",),
        "P1",
        "同广播域 ≤1s 零配置设备发现",
        "离线预取 mdns-sd 并核对多播 socket 权限与 macOS 权限描述",
        "MIT/Apache-2.0；须纳入 cargo-deny 复扫",
    ),
    DepSpec(
        "rustix",
        "rust_crate",
        ("rustix",),
        "P2",
        "ADR-001/SPEC-03 提及的 renameat_with 安全封装选项",
        "可选离线预取；当前 m2-fs-atomic 已用 libc/直接 FFI，冻结二选一",
        "Apache-2.0 WITH LLVM-exception/Apache-2.0/MIT",
        alternative_crates=("libc",),
    ),
    DepSpec(
        "linux-ksni",
        "rust_crate",
        ("linux-ksni", "ksni"),
        "P2",
        "Linux StatusNotifierItem 托盘（ADR-001/SPEC-04 提及）",
        "离线确认 tauri/tray-icon 特征或单独预取 ksni（注：b1 现用 tray-icon 0.27.0 + libappindicator 0.10.0）",
        "需核查选定 crate 上游许可（ksni 通常为 Apache-2.0；libappindicator 注意系统 LGPL）",
        alternative_crates=("tray-icon", "libappindicator"),
    ),
    # Capability/concept mentions in specs where crate choice is optional or not yet cached
    DepSpec(
        "ed25519-dalek",
        "rust_concept",
        ("ed25519-dalek",),
        "P2",
        "Ed25519 密钥与签名（若不用 ring::signature）",
        "SPEC/ADR 仅提及 Ed25519 能力；优先复用已缓存 ring 0.17.14，无需额外引入",
        "BSD-3-Clause（仅引入时审查）",
        alternative_crates=("ring",),
    ),
    DepSpec(
        "spake2",
        "rust_concept",
        ("spake2",),
        "P2",
        "ADR-001 提及的 SPAKE2 PAKE 短口令首次配对",
        "若 Phase 1 启用 PAKE 需离线预取并完成密码学实现审查",
        "MIT/Apache-2.0（引入时复核密码库来源与传递依赖）",
    ),
    DepSpec(
        "hmac",
        "rust_concept",
        ("hmac",),
        "P2",
        "中继双角色一次性 HMAC-SHA256 票据签名",
        "优先复用已缓存 ring 0.17.14（ring::hmac），无需额外引入 hmac crate",
        "MIT/Apache-2.0（仅引入时审查）",
        alternative_crates=("ring", "sha2"),
    ),
    DepSpec(
        "tracing-subscriber",
        "rust_concept",
        ("tracing-subscriber",),
        "P1",
        "ADR-001 模块 5-9 提及的 tracing 脱敏滚动日志落地",
        "仅 cached tracing 门面；需离线预取 tracing-subscriber 与滚动写入组件或自建轻量脱敏 Layer",
        "MIT（引入时复核正则/ANSI 传递依赖）",
    ),
    # Frontend npm dependencies referenced in specs / ADR-001
    DepSpec(
        "zod",
        "npm_pkg",
        ("zod",),
        "P1",
        "Tauri Command 与 axum/WS 边界运行时 Schema 校验",
        "已有零依赖语义等价实现 ipc_schemas.ts 可过渡；若 WP-08 切正式 zod 需离线缓存 tarball",
        "MIT（引入后更新 npm license-checker 与 SBOM）",
        zero_dep_alt_id="ipc_schemas.ts",
    ),
    DepSpec(
        "react",
        "npm_pkg",
        ("react",),
        "P1",
        "apps/web-ui 前端框架候选（React 19 / Vue 3 二选一）",
        "待 WP-08 拍板框架后离线预置 tarball 与 package-lock.json",
        "MIT（需同步 npm SBOM）",
    ),
    DepSpec(
        "vue",
        "npm_pkg",
        ("vue",),
        "P1",
        "apps/web-ui 前端框架候选（React 19 / Vue 3 二选一）",
        "待 WP-08 拍板框架后离线预置 tarball 与 package-lock.json",
        "MIT（需同步 npm SBOM）",
    ),
    DepSpec(
        "tailwindcss",
        "npm_pkg",
        ("tailwind", "tailwindcss"),
        "P1",
        "ADR-001 提及的样式工具链（当前已有统一 tokens.css）",
        "如采用需离线预置 tarball；或直接复用 tokens.css/tokens.generated.ts 零依赖方案",
        "MIT（需同步 npm SBOM）",
    ),
    DepSpec(
        "@tanstack/virtual",
        "npm_pkg",
        ("@tanstack/virtual",),
        "P2",
        "ADR-001 提及的大列表/传输记录虚拟滚动",
        "离线预置 tarball 或 Phase 1 按实测规模评估原生轻量虚拟列表",
        "MIT（需同步 npm SBOM）",
    ),
    # Supply-chain CLI tool referenced in specs
    DepSpec(
        "cargo-deny",
        "tool",
        ("cargo-deny",),
        "P0",
        "Rust 依赖许可/来源/多版本离线门禁检查",
        "已离线存在于 target/phase0/tools/bin/cargo-deny（非 tool-installs/cargo-deny）",
        "MIT/Apache-2.0（开发期 CLI，不随产品分发）",
    ),
)

NEW_DEP_LICENSE_CHECKLIST: tuple[dict[str, str], ...] = (
    {
        "component": "rusqlite + libsqlite3-sys (bundled)",
        "risk": "high-review",
        "notes": "包含内嵌 SQLite C 源码（公有领域声明）及构建期 cc/pkg-config/vcpkg；须核验 deny.toml 许可白名单、更新 THIRD_PARTY_NOTICES.md 与发行 SBOM。",
    },
    {
        "component": "quinn / quinn-proto / quinn-udp",
        "risk": "medium-review",
        "notes": "须与现有 rustls 0.23.46 + ring 0.17.14 对齐以避免引入 aws-lc-sys（含 C/汇编构建链与许可复核）；重跑 cargo-deny。",
    },
    {
        "component": "keyring (Linux/Win/macOS)",
        "risk": "medium-review",
        "notes": "Linux 后端需确认采用纯 Rust zbus/secret-service（避免拉入系统 OpenSSL 动态库或 GPL 依赖），并在 Win/macOS 复核传递依赖与 SBOM。",
    },
    {
        "component": "mdns-sd / spake2 / linux-ksni",
        "risk": "medium-review",
        "notes": "引入前逐个锁定版本并核对 cargo-deny（unknown-registry/unknown-git = deny）；注意 Linux 托盘现行 libappindicator 系统库 LGPL 边界。",
    },
    {
        "component": "clippy / rustfmt / rust-analyzer",
        "risk": "low-build-only",
        "notes": "仅离线构建期/开发期 lint 与格式化工具（MIT OR Apache-2.0），不随客户端分发，不计入运行期 SBOM，但仍须校验官方工具链离线校验和。",
    },
    {
        "component": "npm deps (zod / react|vue / tailwindcss / @tanstack/virtual)",
        "risk": "medium-review",
        "notes": "Phase 0 当前 externalNpmPackages=0；一旦接入 apps/web-ui 需锁定 package-lock.json、重跑 license-checker 并刷新 SBOM。",
    },
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def dir_size_bytes(path: Path, seen_inodes: set[tuple[int, int]] | None = None) -> int:
    total = 0
    if not path.exists():
        return 0
    seen = seen_inodes if seen_inodes is not None else set()
    if path.is_file() or path.is_symlink():
        if path.is_symlink():
            return 0
        st = path.lstat()
        key = (st.st_dev, st.st_ino)
        if key in seen:
            return 0
        seen.add(key)
        return st.st_size
    for root, dirs, files in os.walk(path, followlinks=False):
        root_p = Path(root)
        # Skip symlinked directories to avoid double counting or loops.
        dirs[:] = [d for d in dirs if not (root_p / d).is_symlink()]
        for name in files:
            fp = root_p / name
            try:
                st = fp.lstat()
            except OSError:
                continue
            if not fp.is_symlink():
                key = (st.st_dev, st.st_ino)
                if key not in seen:
                    seen.add(key)
                    total += st.st_size
    return total


def bytes_to_mib(num_bytes: int) -> float:
    return round(num_bytes / (1024 * 1024), 2)


def bytes_to_gib(num_bytes: int) -> float:
    return round(num_bytes / (1024 * 1024 * 1024), 2)


def parse_crate_filename(filename: str) -> tuple[str, str] | None:
    if not filename.endswith(".crate"):
        return None
    stem = filename[:-6]
    match = re.match(r"^(.+?)-(\d+\.\d+\.\d+.*)$", stem)
    if not match:
        return None
    return match.group(1), match.group(2)


def run_probe(cmd: list[str], timeout_sec: int = 10) -> dict[str, Any]:
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            timeout=timeout_sec,
            check=False,
        )
        return {
            "executed": True,
            "exitCode": proc.returncode,
            "stdout": proc.stdout.strip()[:240],
            "stderr": proc.stderr.strip()[:240],
        }
    except (OSError, subprocess.TimeoutExpired) as exc:
        return {
            "executed": False,
            "exitCode": None,
            "stdout": "",
            "stderr": str(exc)[:240],
        }


def validate_output_path(repo_root: Path, output_path: Path) -> None:
    """Refuse symlinks and forbidden repository paths."""
    if output_path.is_symlink():
        raise ValueError(f"refusing symlink output path: {output_path}")
    resolved_root = repo_root.resolve()
    resolved_out = output_path.resolve(strict=False)
    for rel in FORBIDDEN_OUTPUT_ROOTS:
        forbidden = (resolved_root / rel).resolve(strict=False)
        if resolved_out == forbidden or forbidden in resolved_out.parents:
            raise ValueError(
                f"refusing to write output inside forbidden path {rel}: {output_path}"
            )


def evaluate_disk_status(
    free_bytes: int,
    warn_gib: float = DISK_WARN_FREE_GIB,
    critical_gib: float = DISK_CRITICAL_FREE_GIB,
) -> str:
    free_gib = free_bytes / (1024 * 1024 * 1024)
    if free_gib < critical_gib:
        return "critical"
    if free_gib < warn_gib:
        return "warn"
    return "ok"


def scan_cargo_home(cargo_home: Path) -> dict[str, Any]:
    if not cargo_home.is_dir():
        return {
            "exists": False,
            "path": str(cargo_home),
            "crateCount": 0,
            "srcDirCount": 0,
            "totalBytes": 0,
            "totalMiB": 0.0,
            "cacheBytes": 0,
            "srcBytes": 0,
            "indexBytes": 0,
            "hasConfig": False,
            "hasConfigToml": False,
            "hasGitDir": False,
            "hasVendorDir": False,
            "cachedCrates": {},
            "multiVersionCrates": {},
        }

    crates_map: dict[str, set[str]] = {}
    crate_count = 0
    cache_root = cargo_home / "registry" / "cache"
    if cache_root.is_dir():
        for reg_dir in sorted(p for p in cache_root.iterdir() if p.is_dir()):
            for entry in sorted(reg_dir.iterdir()):
                if entry.is_file() and entry.name.endswith(".crate"):
                    crate_count += 1
                    parsed = parse_crate_filename(entry.name)
                    if parsed is not None:
                        name, version = parsed
                        crates_map.setdefault(name, set()).add(version)

    src_count = 0
    src_root = cargo_home / "registry" / "src"
    if src_root.is_dir():
        for reg_dir in sorted(p for p in src_root.iterdir() if p.is_dir()):
            src_count += sum(1 for entry in reg_dir.iterdir() if entry.is_dir())

    cached_crates = {k: sorted(v) for k, v in sorted(crates_map.items())}
    multi_version = {k: v for k, v in cached_crates.items() if len(v) > 1}
    cache_bytes = dir_size_bytes(cache_root)
    src_bytes = dir_size_bytes(src_root)
    index_bytes = dir_size_bytes(cargo_home / "registry" / "index")
    total_bytes = dir_size_bytes(cargo_home)

    companion_names = (
        "thiserror",
        "uuid",
        "zeroize",
        "futures",
        "socket2",
        "tokio-tungstenite",
        "tracing-subscriber",
        "ed25519-dalek",
    )
    companion_status = {
        name: cached_crates.get(name, []) for name in companion_names
    }

    return {
        "exists": True,
        "path": str(cargo_home),
        "crateCount": crate_count,
        "uniqueCrateNames": len(cached_crates),
        "srcDirCount": src_count,
        "totalBytes": total_bytes,
        "totalMiB": bytes_to_mib(total_bytes),
        "cacheBytes": cache_bytes,
        "cacheMiB": bytes_to_mib(cache_bytes),
        "srcBytes": src_bytes,
        "srcMiB": bytes_to_mib(src_bytes),
        "indexBytes": index_bytes,
        "indexMiB": bytes_to_mib(index_bytes),
        "hasConfig": (cargo_home / "config").exists(),
        "hasConfigToml": (cargo_home / "config.toml").exists(),
        "hasGitDir": (cargo_home / "git").exists(),
        "hasVendorDir": (cargo_home / "vendor").exists(),
        "companionCrateStatus": companion_status,
        "cachedCrates": cached_crates,
        "multiVersionCrates": multi_version,
    }


def scan_rust_toolchain(
    toolchain_bin: Path,
    cargo_bin: Path,
    tools_bin: Path,
    tool_installs: Path,
    *,
    probe_binaries: bool = True,
) -> dict[str, Any]:
    toolchain_files = (
        sorted(p.name for p in toolchain_bin.iterdir() if p.is_file() or p.is_symlink())
        if toolchain_bin.is_dir()
        else []
    )
    cargo_bin_entries: dict[str, str] = {}
    if cargo_bin.is_dir():
        for p in sorted(cargo_bin.iterdir()):
            if p.is_symlink():
                cargo_bin_entries[p.name] = f"symlink->{os.readlink(p)}"
            elif p.is_file():
                cargo_bin_entries[p.name] = f"file({p.stat().st_size})"

    tools_report: dict[str, dict[str, Any]] = {}
    for name in REQUIRED_TOOLCHAIN_TOOLS:
        in_toolchain = name in toolchain_files
        in_cargo_bin = name in cargo_bin_entries
        candidate: Path | None = None
        if in_toolchain:
            candidate = toolchain_bin / name
        elif in_cargo_bin:
            candidate = cargo_bin / name
        probe = (
            run_probe([str(candidate), "--version"])
            if (probe_binaries and candidate is not None)
            else {"executed": False, "exitCode": None, "stdout": "", "stderr": ""}
        )
        runnable = bool(probe["executed"] and probe["exitCode"] == 0)
        tools_report[name] = {
            "inToolchainBin": in_toolchain,
            "inCargoBin": in_cargo_bin,
            "cargoBinKind": cargo_bin_entries.get(name),
            "runnable": runnable,
            "version": probe["stdout"] if runnable else None,
            "probeExitCode": probe["exitCode"],
            "probeError": probe["stderr"] if not runnable else None,
        }

    cargo_deny_candidates = [
        tools_bin / "cargo-deny",
        tool_installs / "cargo-deny" / "cargo-deny",
        cargo_bin / "cargo-deny",
        toolchain_bin / "cargo-deny",
    ]
    cargo_deny_found: Path | None = None
    for cand in cargo_deny_candidates:
        if cand.is_file():
            cargo_deny_found = cand
            break
    deny_probe = (
        run_probe([str(cargo_deny_found), "--version"])
        if (probe_binaries and cargo_deny_found is not None)
        else {"executed": False, "exitCode": None, "stdout": "", "stderr": ""}
    )
    cargo_deny_runnable = bool(deny_probe["executed"] and deny_probe["exitCode"] == 0)

    rustup_components: list[str] = []
    rustup_bin = cargo_bin / "rustup"
    if probe_binaries and rustup_bin.is_file():
        rp = run_probe([str(rustup_bin), "component", "list", "--installed"])
        if rp["executed"] and rp["exitCode"] == 0 and rp["stdout"]:
            rustup_components = [line.strip() for line in rp["stdout"].splitlines() if line.strip()]

    tool_install_cargo_deny_dir = tool_installs / "cargo-deny"
    tool_install_cargo_deny_empty = (
        tool_install_cargo_deny_dir.is_dir()
        and not any(tool_install_cargo_deny_dir.iterdir())
    )

    return {
        "toolchainBin": str(toolchain_bin),
        "toolchainBinExists": toolchain_bin.is_dir(),
        "toolchainBinFiles": toolchain_files,
        "cargoBin": str(cargo_bin),
        "cargoBinExists": cargo_bin.is_dir(),
        "rustupInstalledComponents": rustup_components,
        "tools": tools_report,
        "cargoDeny": {
            "found": cargo_deny_found is not None,
            "path": str(cargo_deny_found) if cargo_deny_found else None,
            "runnable": cargo_deny_runnable,
            "version": deny_probe["stdout"] if cargo_deny_runnable else None,
            "sizeBytes": cargo_deny_found.stat().st_size if cargo_deny_found else 0,
            "toolInstallsDirEmpty": tool_install_cargo_deny_empty,
        },
        "clippyReady": bool(
            tools_report["clippy-driver"]["runnable"]
            and tools_report["cargo-clippy"]["runnable"]
        ),
        "rustfmtReady": bool(
            tools_report["rustfmt"]["runnable"]
            and tools_report["cargo-fmt"]["runnable"]
        ),
    }


def scan_frontend_and_node(
    node_bin: Path,
    tool_installs: Path,
    tools_bin: Path,
    frontend_dir: Path,
    ipc_schemas_path: Path,
    *,
    probe_binaries: bool = True,
) -> dict[str, Any]:
    node_exe = node_bin / "node"
    npm_exe = node_bin / "npm"
    node_probe = (
        run_probe([str(node_exe), "--version"])
        if (probe_binaries and node_exe.is_file())
        else {"executed": False, "exitCode": None, "stdout": "", "stderr": ""}
    )
    npm_probe = (
        run_probe([str(npm_exe), "--version"])
        if (probe_binaries and npm_exe.is_file())
        else {"executed": False, "exitCode": None, "stdout": "", "stderr": ""}
    )

    tool_install_entries = (
        sorted(p.name for p in tool_installs.iterdir()) if tool_installs.is_dir() else []
    )
    ts_dir = tool_installs / "typescript"
    ts_pkg_ver: str | None = None
    ts_installed_pkg = ts_dir / "node_modules" / "typescript" / "package.json"
    if ts_installed_pkg.is_file():
        try:
            ts_pkg_ver = str(json.loads(ts_installed_pkg.read_text(encoding="utf-8")).get("version"))
        except (OSError, json.JSONDecodeError):
            ts_pkg_ver = None
    tsc_bin = ts_dir / "node_modules" / ".bin" / "tsc"
    tsc_probe = (
        run_probe([str(tsc_bin), "--version"])
        if (probe_binaries and tsc_bin.exists())
        else {"executed": False, "exitCode": None, "stdout": "", "stderr": ""}
    )

    lc_wrapper = tools_bin / "license-checker"
    lc_pkg_dir = tool_installs / "license-checker" / "node_modules" / "license-checker-rseidelsohn"
    lc_version: str | None = None
    if (lc_pkg_dir / "package.json").is_file():
        try:
            lc_version = str(
                json.loads((lc_pkg_dir / "package.json").read_text(encoding="utf-8")).get("version")
            )
        except (OSError, json.JSONDecodeError):
            lc_version = None

    frontend_nm = frontend_dir / "node_modules"
    frontend_pkg_status: dict[str, bool] = {}
    for pkg in FRONTEND_KEY_PACKAGES:
        frontend_pkg_status[pkg] = (frontend_nm / Path(*pkg.split("/"))).exists()

    frontend_lock_external = 0
    frontend_lock = frontend_dir / "package-lock.json"
    if frontend_lock.is_file():
        try:
            lock_data = json.loads(frontend_lock.read_text(encoding="utf-8"))
            pkgs = lock_data.get("packages", {})
            if isinstance(pkgs, dict):
                frontend_lock_external = sum(1 for k in pkgs if k != "")
        except (OSError, json.JSONDecodeError):
            frontend_lock_external = -1

    ipc_exists = ipc_schemas_path.is_file()
    ipc_lines = 0
    ipc_exported_schemas = 0
    if ipc_exists:
        txt = ipc_schemas_path.read_text(encoding="utf-8")
        ipc_lines = len(txt.splitlines())
        ipc_exported_schemas = len(re.findall(r"^export const \w+Schema\b", txt, re.M))

    return {
        "nodeBin": str(node_bin),
        "nodeBinExists": node_bin.is_dir(),
        "nodeRunnable": bool(node_probe["executed"] and node_probe["exitCode"] == 0),
        "nodeVersion": node_probe["stdout"] if node_probe["exitCode"] == 0 else None,
        "npmRunnable": bool(npm_probe["executed"] and npm_probe["exitCode"] == 0),
        "npmVersion": npm_probe["stdout"] if npm_probe["exitCode"] == 0 else None,
        "toolInstallsDir": str(tool_installs),
        "toolInstallsEntries": tool_install_entries,
        "typescript": {
            "installed": ts_installed_pkg.is_file(),
            "packageVersion": ts_pkg_ver,
            "tscPath": str(tsc_bin) if tsc_bin.exists() else None,
            "tscVersion": tsc_probe["stdout"] if tsc_probe["exitCode"] == 0 else None,
        },
        "licenseChecker": {
            "wrapperPath": str(lc_wrapper) if lc_wrapper.is_file() else None,
            "installed": lc_pkg_dir.is_dir(),
            "version": lc_version,
        },
        "frontend": {
            "path": str(frontend_dir),
            "nodeModulesExists": frontend_nm.is_dir(),
            "externalLockedPackages": frontend_lock_external,
            "keyPackagesPresent": frontend_pkg_status,
        },
        "zeroDepAlternatives": {
            "ipc_schemas.ts": {
                "exists": ipc_exists,
                "path": str(ipc_schemas_path),
                "lineCount": ipc_lines,
                "exportedSchemaCount": ipc_exported_schemas,
                "covers": "Zero-dependency Zod-semantic runtime validation for IPC/Portal/Backup JSON payloads",
            }
        },
    }


def extract_spec_references(doc_paths: list[Path]) -> dict[str, list[str]]:
    refs: dict[str, list[str]] = {}
    docs_text: list[tuple[str, str]] = []
    for p in doc_paths:
        if p.is_file():
            docs_text.append((p.name, p.read_text(encoding="utf-8")))

    for spec in DEP_CATALOG:
        found_in: list[str] = []
        flags = 0 if spec.case_sensitive else re.IGNORECASE
        regexes = [
            re.compile(r"(?<![A-Za-z0-9_@/-])" + re.escape(pat) + r"(?![A-Za-z0-9_/-])", flags)
            for pat in spec.patterns
        ]
        for fname, text in docs_text:
            if any(rx.search(text) for rx in regexes):
                found_in.append(fname)
        refs[spec.name] = found_in
    return refs


def scan_prototype_cargo_deps(prototypes_dir: Path) -> dict[str, list[str]]:
    usage: dict[str, set[str]] = {}
    if not prototypes_dir.is_dir():
        return {}
    for root, dirs, files in os.walk(prototypes_dir):
        if "target" in dirs:
            dirs.remove("target")
        if "Cargo.toml" not in files:
            continue
        toml_path = Path(root) / "Cargo.toml"
        proto_label = str(toml_path.parent.relative_to(prototypes_dir))
        in_deps = False
        for raw_line in toml_path.read_text(encoding="utf-8").splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#"):
                continue
            if line.startswith("["):
                in_deps = line.endswith("dependencies]")
                continue
            if in_deps and "=" in line:
                key = line.split("=", 1)[0].strip()
                if re.match(r"^[A-Za-z0-9_-]+$", key):
                    usage.setdefault(key, set()).add(proto_label)
    return {k: sorted(v) for k, v in sorted(usage.items())}


def scan_b1_lock_notes(b1_lock: Path) -> dict[str, Any]:
    if not b1_lock.is_file():
        return {"exists": False, "path": str(b1_lock), "packages": {}}
    text = b1_lock.read_text(encoding="utf-8")
    wanted = ("tauri", "tauri-build", "wry", "tao", "tray-icon", "libappindicator", "ksni", "webkit2gtk")
    found: dict[str, list[str]] = {}
    for pkg in wanted:
        matches = re.findall(
            r'\[\[package\]\]\s*\nname = "' + re.escape(pkg) + r'"\s*\nversion = "([^"]+)"',
            text,
        )
        if matches:
            found[pkg] = sorted(set(matches))
    return {"exists": True, "path": str(b1_lock), "packages": found}


def classify_dependencies(
    refs: dict[str, list[str]],
    cached_crates: dict[str, list[str]],
    frontend_info: dict[str, Any],
    cargo_deny_info: dict[str, Any],
    proto_usage: dict[str, list[str]],
    b1_lock_notes: dict[str, Any],
) -> dict[str, list[dict[str, Any]]]:
    cached: list[dict[str, Any]] = []
    missing: list[dict[str, Any]] = []
    zero_dep_alt: list[dict[str, Any]] = []
    alternative_cached: list[dict[str, Any]] = []
    b1_pkgs = b1_lock_notes.get("packages", {})

    for spec in DEP_CATALOG:
        referenced_in = refs.get(spec.name, [])
        if not referenced_in and spec.name not in proto_usage:
            continue
        entry: dict[str, Any] = {
            "name": spec.name,
            "ecosystem": spec.ecosystem,
            "priority": spec.priority,
            "referencedIn": referenced_in,
            "usedInPrototypes": proto_usage.get(spec.name, []),
            "purpose": spec.purpose,
            "remediation": spec.remediation,
            "licenseNote": spec.license_note,
        }
        if spec.ecosystem == "tool" and spec.name == "cargo-deny":
            if cargo_deny_info.get("runnable"):
                entry["versions"] = [cargo_deny_info.get("version")]
                entry["location"] = cargo_deny_info.get("path")
                cached.append(entry)
            else:
                missing.append(entry)
        elif spec.ecosystem in ("rust_crate", "rust_concept"):
            if spec.name in cached_crates:
                entry["versions"] = cached_crates[spec.name]
                cached.append(entry)
            elif spec.zero_dep_alt_id and frontend_info.get("zeroDepAlternatives", {}).get(spec.zero_dep_alt_id, {}).get("exists"):
                entry["alternative"] = spec.zero_dep_alt_id
                zero_dep_alt.append(entry)
            else:
                alts_available = {
                    alt: (cached_crates.get(alt) or b1_pkgs.get(alt))
                    for alt in spec.alternative_crates
                    if alt in cached_crates or alt in b1_pkgs
                }
                if alts_available:
                    entry["availableAlternatives"] = alts_available
                    alternative_cached.append(entry)
                else:
                    missing.append(entry)
        elif spec.ecosystem == "npm_pkg":
            present = bool(
                frontend_info.get("frontend", {}).get("keyPackagesPresent", {}).get(spec.name)
            )
            if present:
                cached.append(entry)
            elif (
                spec.zero_dep_alt_id
                and frontend_info.get("zeroDepAlternatives", {})
                .get(spec.zero_dep_alt_id, {})
                .get("exists")
            ):
                entry["alternative"] = spec.zero_dep_alt_id
                entry["alternativeMeta"] = frontend_info["zeroDepAlternatives"][spec.zero_dep_alt_id]
                zero_dep_alt.append(entry)
            else:
                missing.append(entry)

    return {
        "cached": cached,
        "missing": missing,
        "zeroDepAlternative": zero_dep_alt,
        "alternativeCached": alternative_cached,
    }


def find_latest_b5_gate_sha(results_dir: Path) -> dict[str, Any]:
    if not results_dir.is_dir():
        return {"found": False, "path": None, "sbomSha256": None, "state": None}
    matches = sorted(results_dir.glob("*P0-B5*/gate.json"))
    if not matches:
        return {"found": False, "path": None, "sbomSha256": None, "state": None}
    latest = matches[-1]
    try:
        data = json.loads(latest.read_text(encoding="utf-8"))
        sha = (
            data.get("metrics", {})
            .get("lic01", {})
            .get("sbomNoticesCheck", {})
            .get("sbomSha256")
        )
        return {
            "found": True,
            "path": str(latest),
            "state": data.get("state"),
            "sbomSha256": sha,
        }
    except (OSError, json.JSONDecodeError):
        return {"found": False, "path": str(latest), "sbomSha256": None, "state": None}


def parse_sbom(sbom_path: Path, results_dir: Path | None = None) -> dict[str, Any]:
    if not sbom_path.is_file():
        return {"exists": False, "path": str(sbom_path)}
    raw = sbom_path.read_bytes()
    actual_sha = hashlib.sha256(raw).hexdigest()
    data = json.loads(raw.decode("utf-8"))

    global_summary = data.get("globalPolicySummary", {})
    cargo_sec = data.get("cargo", {})
    cargo_summary = cargo_sec.get("summary", {})
    mpl_sec = cargo_sec.get("mpl20Compliance", {})
    npm_sec = data.get("npm", {})
    deny_cfg = data.get("denyConfig", {})

    mpl_crates = [
        f"{c.get('name')}@{c.get('version')}"
        for c in mpl_sec.get("crates", [])
        if isinstance(c, dict)
    ]
    gpl_dual = [
        f"{c.get('name')}@{c.get('version')}"
        for c in cargo_sec.get("policyAudit", {}).get("gplFamilyDualMentionedOnly", [])
        if isinstance(c, dict)
    ]
    b5_gate = (
        find_latest_b5_gate_sha(results_dir)
        if results_dir is not None
        else {"found": False, "path": None, "sbomSha256": None, "state": None}
    )
    sha_matches_gate = (
        bool(b5_gate["found"] and b5_gate["sbomSha256"] == actual_sha)
        if b5_gate.get("sbomSha256")
        else None
    )

    return {
        "exists": True,
        "path": str(sbom_path),
        "sizeBytes": len(raw),
        "sha256": actual_sha,
        "schemaVersion": data.get("schemaVersion"),
        "generatedAt": data.get("generatedAt"),
        "cargoPrototypeCount": global_summary.get("cargoPrototypeCount", cargo_summary.get("prototypeCount")),
        "uniqueExternalCargoCrates": global_summary.get(
            "uniqueExternalCargoCrates", cargo_summary.get("uniqueExternalPackages")
        ),
        "uniqueLocalCargoPackages": global_summary.get(
            "uniqueLocalCargoPackages", cargo_summary.get("uniqueLocalPackages")
        ),
        "externalNpmPackages": global_summary.get("externalNpmPackages", 0),
        "unapprovedCargoCount": global_summary.get("unapprovedCargoCount", 0),
        "unapprovedNpmCount": global_summary.get("unapprovedNpmCount", 0),
        "unknownLicenseCount": global_summary.get("unknownLicenseCount", 0),
        "gplFamilyRequiredCount": global_summary.get("gplFamilyRequiredCount", 0),
        "gplFamilyDualMentionedOnly": gpl_dual,
        "dec014Mpl20Crates": mpl_crates,
        "dec014Mpl20Missing": global_summary.get("dec014Mpl20Missing", []),
        "dec014Mpl20Unexpected": global_summary.get("dec014Mpl20Unexpected", []),
        "denyConfigPath": deny_cfg.get("path"),
        "denyConfigSha256": deny_cfg.get("sha256"),
        "denyAllowCount": len(deny_cfg.get("allow", [])),
        "spdxExpressionCount": len(cargo_summary.get("spdxDistribution", {})),
        "spdxDistribution": cargo_summary.get("spdxDistribution", {}),
        "npmPackageJsonSha256": npm_sec.get("packageJsonSha256"),
        "npmPackageLockSha256": npm_sec.get("packageLockSha256"),
        "latestB5Gate": b5_gate,
        "sha256MatchesLatestB5Gate": sha_matches_gate,
        "newDependencyLicenseChecklist": list(NEW_DEP_LICENSE_CHECKLIST),
    }


def scan_disk_usage(repo_root: Path) -> dict[str, Any]:
    target_phase0 = repo_root / "target" / "phase0"
    repo_du = shutil.disk_usage(repo_root)
    tp_du = shutil.disk_usage(target_phase0 if target_phase0.exists() else repo_root)

    subdirs: list[dict[str, Any]] = []
    target_total = 0
    seen_total: set[tuple[int, int]] = set()
    if target_phase0.is_dir():
        for entry in sorted(target_phase0.iterdir()):
            if entry.is_dir() and not entry.is_symlink():
                sz = dir_size_bytes(entry)
                target_total += dir_size_bytes(entry, seen_total)
                subdirs.append({"name": entry.name, "bytes": sz, "mib": bytes_to_mib(sz)})
            elif entry.is_file() and not entry.is_symlink():
                st = entry.lstat()
                key = (st.st_dev, st.st_ino)
                if key not in seen_total:
                    seen_total.add(key)
                    target_total += st.st_size
    top_subdirs = sorted(subdirs, key=lambda x: x["bytes"], reverse=True)[:8]

    return {
        "repoFs": {
            "path": str(repo_root),
            "totalBytes": repo_du.total,
            "usedBytes": repo_du.used,
            "freeBytes": repo_du.free,
            "totalGiB": bytes_to_gib(repo_du.total),
            "usedGiB": bytes_to_gib(repo_du.used),
            "freeGiB": bytes_to_gib(repo_du.free),
            "status": evaluate_disk_status(repo_du.free),
        },
        "targetPhase0Fs": {
            "path": str(target_phase0),
            "totalBytes": tp_du.total,
            "usedBytes": tp_du.used,
            "freeBytes": tp_du.free,
            "totalGiB": bytes_to_gib(tp_du.total),
            "usedGiB": bytes_to_gib(tp_du.used),
            "freeGiB": bytes_to_gib(tp_du.free),
            "status": evaluate_disk_status(tp_du.free),
        },
        "targetPhase0SizeBytes": target_total,
        "targetPhase0SizeMiB": bytes_to_mib(target_total),
        "targetPhase0SizeGiB": bytes_to_gib(target_total),
        "thresholds": {
            "warnFreeGiB": DISK_WARN_FREE_GIB,
            "criticalFreeGiB": DISK_CRITICAL_FREE_GIB,
        },
        "topSubdirs": top_subdirs,
    }


def compute_readiness_verdict(
    toolchain: dict[str, Any],
    classified: dict[str, list[dict[str, Any]]],
    disk: dict[str, Any],
    sbom: dict[str, Any],
) -> tuple[bool, list[str]]:
    blockers: list[str] = []
    if not toolchain.get("clippyReady"):
        blockers.append("toolchain_missing_clippy")
    if not toolchain.get("rustfmtReady"):
        blockers.append("toolchain_missing_rustfmt")
    if not toolchain.get("cargoDeny", {}).get("runnable"):
        blockers.append("toolchain_missing_cargo_deny")
    for item in classified.get("missing", []):
        if item.get("priority") == "P0":
            blockers.append(f"missing_p0_dep:{item['name']}")
    if disk.get("repoFs", {}).get("status") == "critical":
        blockers.append("disk_free_critical")
    if not sbom.get("exists"):
        blockers.append("sbom_missing")
    else:
        if sbom.get("unapprovedCargoCount", 0) > 0:
            blockers.append("sbom_unapproved_cargo")
        if sbom.get("unapprovedNpmCount", 0) > 0:
            blockers.append("sbom_unapproved_npm")
    return (len(blockers) == 0, blockers)


def build_compact_summary(report: dict[str, Any], output_path: Path) -> dict[str, Any]:
    deps = report["dependencies"]
    missing = deps["missing"]
    return {
        "schemaVersion": report["schemaVersion"],
        "readyForPhase1Offline": report["readyForPhase1Offline"],
        "phase1Unlocked": report["phase1Unlocked"],
        "networkUsed": report["networkUsed"],
        "blockers": report["blockers"],
        "outputJson": str(output_path),
        "toolchainSummary": {
            "rustc": report["rustToolchain"]["tools"]["rustc"]["version"],
            "cargo": report["rustToolchain"]["tools"]["cargo"]["version"],
            "clippyReady": report["rustToolchain"]["clippyReady"],
            "rustfmtReady": report["rustToolchain"]["rustfmtReady"],
            "rustAnalyzerRunnable": report["rustToolchain"]["tools"]["rust-analyzer"]["runnable"],
            "cargoDenyPath": report["rustToolchain"]["cargoDeny"]["path"],
            "cargoDenyVersion": report["rustToolchain"]["cargoDeny"]["version"],
        },
        "cargoCacheSummary": {
            "crateCount": report["cargoHome"]["crateCount"],
            "uniqueCrateNames": report["cargoHome"]["uniqueCrateNames"],
            "srcDirCount": report["cargoHome"]["srcDirCount"],
            "totalMiB": report["cargoHome"]["totalMiB"],
            "hasVendorDir": report["cargoHome"]["hasVendorDir"],
            "hasConfigToml": report["cargoHome"]["hasConfigToml"],
            "multiVersionCount": len(report["cargoHome"]["multiVersionCrates"]),
        },
        "frontendSummary": {
            "nodeVersion": report["frontendAndNode"]["nodeVersion"],
            "npmVersion": report["frontendAndNode"]["npmVersion"],
            "tscVersion": report["frontendAndNode"]["typescript"]["tscVersion"],
            "frontendNodeModulesExists": report["frontendAndNode"]["frontend"]["nodeModulesExists"],
            "ipcSchemasExported": report["frontendAndNode"]["zeroDepAlternatives"]["ipc_schemas.ts"]["exportedSchemaCount"],
        },
        "dependencyCounts": {
            "cached": len(deps["cached"]),
            "missing": len(missing),
            "zeroDepAlternative": len(deps["zeroDepAlternative"]),
            "alternativeCached": len(deps["alternativeCached"]),
        },
        "missingP0": [x["name"] for x in missing if x["priority"] == "P0"],
        "missingP1": [x["name"] for x in missing if x["priority"] == "P1"],
        "missingP2": [x["name"] for x in missing if x["priority"] == "P2"],
        "zeroDepAlternatives": [x["name"] for x in deps["zeroDepAlternative"]],
        "diskSummary": {
            "freeGiB": report["diskUsage"]["repoFs"]["freeGiB"],
            "totalGiB": report["diskUsage"]["repoFs"]["totalGiB"],
            "status": report["diskUsage"]["repoFs"]["status"],
            "targetPhase0GiB": report["diskUsage"]["targetPhase0SizeGiB"],
        },
        "sbomSummary": {
            "path": report["sbom"].get("path"),
            "sha256": report["sbom"].get("sha256"),
            "sha256MatchesLatestB5Gate": report["sbom"].get("sha256MatchesLatestB5Gate"),
            "cargoPrototypeCount": report["sbom"].get("cargoPrototypeCount"),
            "uniqueExternalCargoCrates": report["sbom"].get("uniqueExternalCargoCrates"),
            "uniqueLocalCargoPackages": report["sbom"].get("uniqueLocalCargoPackages"),
            "externalNpmPackages": report["sbom"].get("externalNpmPackages"),
            "unapprovedCargoCount": report["sbom"].get("unapprovedCargoCount"),
            "unapprovedNpmCount": report["sbom"].get("unapprovedNpmCount"),
            "dec014Mpl20Count": len(report["sbom"].get("dec014Mpl20Crates", [])),
        },
    }


def collect_report(repo_root: Path) -> dict[str, Any]:
    cargo_home_path = repo_root / DEFAULT_CARGO_HOME_REL
    sbom_path = repo_root / DEFAULT_SBOM_REL
    spec_dir = repo_root / DEFAULT_SPEC_DRAFTS_REL
    adr_path = repo_root / DEFAULT_ADR_REL
    for req_label, req_path in (
        ("repo_root", repo_root),
        ("cargo_home", cargo_home_path),
        ("sbom", sbom_path),
        ("spec_drafts", spec_dir),
        ("adr_001", adr_path),
    ):
        if not req_path.exists():
            raise FileNotFoundError(f"required input missing ({req_label}): {req_path}")

    spec_docs = sorted(spec_dir.glob("0[1-4]-*.draft.md"))
    if len(spec_docs) < 4:
        raise FileNotFoundError(f"expected 4 spec drafts in {spec_dir}, found {len(spec_docs)}")
    doc_paths = spec_docs + [adr_path]

    cargo_home = scan_cargo_home(cargo_home_path)
    rust_toolchain = scan_rust_toolchain(
        DEFAULT_TOOLCHAIN_BIN,
        DEFAULT_CARGO_BIN,
        repo_root / DEFAULT_TOOLS_BIN_REL,
        repo_root / DEFAULT_TOOL_INSTALLS_REL,
    )
    frontend = scan_frontend_and_node(
        DEFAULT_NODE_BIN,
        repo_root / DEFAULT_TOOL_INSTALLS_REL,
        repo_root / DEFAULT_TOOLS_BIN_REL,
        repo_root / DEFAULT_FRONTEND_REL,
        repo_root / DEFAULT_IPC_SCHEMAS_REL,
    )
    refs = extract_spec_references(doc_paths)
    proto_usage = scan_prototype_cargo_deps(repo_root / DEFAULT_PROTOTYPES_REL)
    b1_lock_notes = scan_b1_lock_notes(repo_root / DEFAULT_B1_LOCK_REL)
    classified = classify_dependencies(
        refs,
        cargo_home["cachedCrates"],
        frontend,
        rust_toolchain["cargoDeny"],
        proto_usage,
        b1_lock_notes,
    )
    disk = scan_disk_usage(repo_root)
    sbom = parse_sbom(sbom_path, repo_root / DEFAULT_RESULTS_REL)
    ready, blockers = compute_readiness_verdict(rust_toolchain, classified, disk, sbom)

    return {
        "schemaVersion": SCHEMA_VERSION,
        "generatedAtUtc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platform": f"{sys.platform}/{platform.machine()} ({platform.release()})",
        "pythonVersion": platform.python_version(),
        "repoRoot": str(repo_root),
        "readOnly": True,
        "networkUsed": False,
        "phase1Unlocked": False,
        "readyForPhase1Offline": ready,
        "blockers": blockers,
        "scannedDocs": [str(p.relative_to(repo_root)) for p in doc_paths],
        "cargoHome": cargo_home,
        "rustToolchain": rust_toolchain,
        "frontendAndNode": frontend,
        "b1LockNotes": b1_lock_notes,
        "dependencies": classified,
        "diskUsage": disk,
        "sbom": sbom,
    }


def _make_fake_exe(path: Path, body: str = "#!/bin/sh\necho fake 1.0.0\n") -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8")
    path.chmod(0o755)


def run_self_tests() -> tuple[int, int, list[str]]:
    results: list[tuple[str, bool, str]] = []

    def check(name: str, cond: bool, detail: str = "") -> None:
        results.append((name, bool(cond), detail))

    with tempfile.TemporaryDirectory(prefix="p1-readiness-test-") as td:
        tmp = Path(td)

        # 1. parse_crate_filename standard
        check(
            "parse_crate_standard",
            parse_crate_filename("tokio-1.54.1.crate") == ("tokio", "1.54.1"),
        )
        # 2. parse_crate_filename hyphen + prerelease/build metadata
        check(
            "parse_crate_hyphen_build",
            parse_crate_filename("zstd-sys-2.2.0+zstd.1.6.0.crate")
            == ("zstd-sys", "2.2.0+zstd.1.6.0"),
        )
        # 3. parse_crate_filename rejects non-crate
        check("parse_crate_rejects_other", parse_crate_filename("README.md") is None)

        # 4. scan_cargo_home counts crates, multi-version, and missing vendor/config
        ch = tmp / "cargo-home"
        reg = ch / "registry" / "cache" / "index.crates.io-abc"
        src = ch / "registry" / "src" / "index.crates.io-abc"
        reg.mkdir(parents=True)
        (src / "tokio-1.54.1").mkdir(parents=True)
        (src / "serde-1.0.229").mkdir(parents=True)
        (reg / "tokio-1.54.1.crate").write_bytes(b"a" * 100)
        (reg / "tokio-1.54.2.crate").write_bytes(b"b" * 120)
        (reg / "serde-1.0.229.crate").write_bytes(b"c" * 80)
        ch_info = scan_cargo_home(ch)
        check(
            "scan_cargo_home_counts_and_multiversion",
            ch_info["crateCount"] == 3
            and ch_info["uniqueCrateNames"] == 2
            and ch_info["srcDirCount"] == 2
            and ch_info["multiVersionCrates"] == {"tokio": ["1.54.1", "1.54.2"]}
            and not ch_info["hasVendorDir"]
            and not ch_info["hasConfigToml"],
            str(ch_info),
        )

        # 5. scan_rust_toolchain detects missing clippy/rustfmt
        tc_miss = tmp / "tc-miss"
        cb_miss = tmp / "cb-miss"
        tb_miss = tmp / "tools-bin"
        ti_miss = tmp / "tool-installs"
        (ti_miss / "cargo-deny").mkdir(parents=True)
        _make_fake_exe(tc_miss / "rustc", "#!/bin/sh\necho 'rustc 1.100.1'\n")
        _make_fake_exe(tc_miss / "cargo", "#!/bin/sh\necho 'cargo 1.100.1'\n")
        _make_fake_exe(cb_miss / "cargo-clippy", "#!/bin/sh\necho missing >&2\nexit 1\n")
        _make_fake_exe(tb_miss / "cargo-deny", "#!/bin/sh\necho 'cargo-deny 0.22.3'\n")
        r_miss = scan_rust_toolchain(tc_miss, cb_miss, tb_miss, ti_miss, probe_binaries=True)
        check(
            "toolchain_missing_clippy_and_rustfmt",
            (not r_miss["clippyReady"])
            and (not r_miss["rustfmtReady"])
            and r_miss["cargoDeny"]["runnable"]
            and r_miss["cargoDeny"]["toolInstallsDirEmpty"],
        )

        # 6. scan_rust_toolchain detects present clippy/rustfmt
        tc_ok = tmp / "tc-ok"
        for tool in ("rustc", "cargo", "rustdoc", "clippy-driver", "cargo-clippy", "rustfmt", "cargo-fmt"):
            _make_fake_exe(tc_ok / tool, f"#!/bin/sh\necho '{tool} 1.0.0'\n")
        r_ok = scan_rust_toolchain(tc_ok, cb_miss, tb_miss, ti_miss, probe_binaries=True)
        check("toolchain_present_clippy_and_rustfmt", r_ok["clippyReady"] and r_ok["rustfmtReady"])

        # 7. extract_spec_references matches exact docs
        d1 = tmp / "01.draft.md"
        d2 = tmp / "03.draft.md"
        d1.write_text("Uses `tokio::select!`, `yamux`, and `quinn`.\n", encoding="utf-8")
        d2.write_text("Needs `rusqlite` + `libsqlite3-sys` and `Zod`.\n", encoding="utf-8")
        refs = extract_spec_references([d1, d2])
        check(
            "extract_spec_references_exact",
            refs["tokio"] == ["01.draft.md"]
            and refs["quinn"] == ["01.draft.md"]
            and refs["rusqlite"] == ["03.draft.md"]
            and refs["libsqlite3-sys"] == ["03.draft.md"]
            and refs["zod"] == ["03.draft.md"]
            and refs["mdns-sd"] == [],
        )

        # 8. extract_spec_references avoids substring false positives
        d3 = tmp / "04.draft.md"
        d3.write_text("my_tokiobar and not-quinn-x and rustlsfoo.\n", encoding="utf-8")
        refs_fp = extract_spec_references([d3])
        check(
            "extract_spec_references_no_substring_fp",
            refs_fp["tokio"] == [] and refs_fp["quinn"] == [] and refs_fp["rustls"] == [],
        )

        # 9. classify_dependencies separates cached, missing, zero-dep alt, and alt-cached
        fake_frontend = {
            "frontend": {"keyPackagesPresent": {"zod": False, "react": False}},
            "zeroDepAlternatives": {"ipc_schemas.ts": {"exists": True, "exportedSchemaCount": 2}},
        }
        classified = classify_dependencies(
            {
                "tokio": ["01.draft.md"],
                "rusqlite": ["03.draft.md"],
                "zod": ["04.draft.md"],
                "ed25519-dalek": ["01.draft.md"],
                "quinn": ["01.draft.md"],
                "cargo-deny": ["04.draft.md"],
            },
            {"tokio": ["1.54.1"], "ring": ["0.17.14"]},
            fake_frontend,
            {"runnable": True, "version": "cargo-deny 0.22.3", "path": "/x/cargo-deny"},
            {},
            {"packages": {}},
        )
        check(
            "classify_dependencies_buckets",
            {x["name"] for x in classified["cached"]} == {"tokio", "cargo-deny"}
            and {x["name"] for x in classified["missing"]} == {"rusqlite", "quinn"}
            and {x["name"] for x in classified["zeroDepAlternative"]} == {"zod"}
            and {x["name"] for x in classified["alternativeCached"]} == {"ed25519-dalek"},
        )

        # 10. parse_sbom extracts counts and verifies gate SHA match
        sbom_p = tmp / "phase0-sbom.json"
        sbom_payload = {
            "schemaVersion": 1,
            "generatedAt": "2026-12-18T19:23:16+00:00",
            "denyConfig": {"path": "deny.toml", "sha256": "abc", "allow": ["MIT", "MPL-2.0"]},
            "globalPolicySummary": {
                "cargoPrototypeCount": 10,
                "uniqueExternalCargoCrates": 449,
                "uniqueLocalCargoPackages": 11,
                "externalNpmPackages": 0,
                "unapprovedCargoCount": 0,
                "unapprovedNpmCount": 0,
                "unknownLicenseCount": 0,
                "gplFamilyRequiredCount": 0,
                "dec014Mpl20Missing": [],
                "dec014Mpl20Unexpected": [],
            },
            "cargo": {
                "summary": {"spdxDistribution": {"MIT": 103}},
                "mpl20Compliance": {"crates": [{"name": "cssparser", "version": "0.38.0"}]},
                "policyAudit": {"gplFamilyDualMentionedOnly": [{"name": "r-efi", "version": "5.3.0"}]},
            },
            "npm": {"packageJsonSha256": "p1", "packageLockSha256": "p2"},
        }
        sbom_raw = json.dumps(sbom_payload).encode("utf-8")
        sbom_p.write_bytes(sbom_raw)
        sbom_sha = hashlib.sha256(sbom_raw).hexdigest()
        res_dir = tmp / "results" / "20261218-P0-B5-1"
        res_dir.mkdir(parents=True)
        (res_dir / "gate.json").write_text(
            json.dumps(
                {
                    "state": "Pass",
                    "metrics": {"lic01": {"sbomNoticesCheck": {"sbomSha256": sbom_sha}}},
                }
            ),
            encoding="utf-8",
        )
        sb_info = parse_sbom(sbom_p, tmp / "results")
        check(
            "parse_sbom_extracts_and_matches_gate_sha",
            sb_info["exists"]
            and sb_info["uniqueExternalCargoCrates"] == 449
            and sb_info["uniqueLocalCargoPackages"] == 11
            and sb_info["dec014Mpl20Crates"] == ["cssparser@0.38.0"]
            and sb_info["gplFamilyDualMentionedOnly"] == ["r-efi@5.3.0"]
            and sb_info["sha256MatchesLatestB5Gate"] is True,
        )

        # 11. parse_sbom handles missing file cleanly
        check("parse_sbom_missing_file", not parse_sbom(tmp / "nope.json")["exists"])

        # 12. evaluate_disk_status ok/warn/critical
        gib = 1024 * 1024 * 1024
        check(
            "disk_thresholds",
            evaluate_disk_status(int(12.0 * gib)) == "ok"
            and evaluate_disk_status(int(8.0 * gib)) == "warn"
            and evaluate_disk_status(int(2.0 * gib)) == "critical",
        )

        # 13. validate_output_path refuses forbidden directories
        fake_root = tmp / "repo"
        fake_root.mkdir()
        refused_crates = False
        try:
            validate_output_path(fake_root, fake_root / "crates" / "bad.json")
        except ValueError:
            refused_crates = True
        check("reject_write_to_crates", refused_crates)

        # 14. validate_output_path refuses tests/e2e-oracle and docs/specs
        refused_oracle = False
        refused_specs = False
        try:
            validate_output_path(fake_root, fake_root / "tests" / "e2e-oracle" / "x.json")
        except ValueError:
            refused_oracle = True
        try:
            validate_output_path(fake_root, fake_root / "docs" / "specs" / "x.json")
        except ValueError:
            refused_specs = True
        check("reject_write_to_oracle_and_specs", refused_oracle and refused_specs)

        # 15. validate_output_path refuses symlink output path
        sym_target = tmp / "target.json"
        sym_target.write_text("{}", encoding="utf-8")
        sym_path = tmp / "link.json"
        sym_path.symlink_to(sym_target)
        refused_symlink = False
        try:
            validate_output_path(fake_root, sym_path)
        except ValueError:
            refused_symlink = True
        check("reject_symlink_output", refused_symlink)

        # 16. validate_output_path allows target/phase0/t008-runs/...
        allowed = True
        try:
            validate_output_path(fake_root, fake_root / DEFAULT_REL_OUTPUT)
        except ValueError:
            allowed = False
        check("allow_default_output_path", allowed)

        # 17. compute_readiness_verdict reports False on gaps
        ready_f, blockers_f = compute_readiness_verdict(
            r_miss,
            classified,
            {"repoFs": {"status": "ok"}},
            sb_info,
        )
        check(
            "verdict_false_with_expected_blockers",
            (not ready_f)
            and "toolchain_missing_clippy" in blockers_f
            and "toolchain_missing_rustfmt" in blockers_f
            and "missing_p0_dep:rusqlite" in blockers_f,
            str(blockers_f),
        )

        # 18. compute_readiness_verdict reports True when all P0 satisfied
        ready_t, blockers_t = compute_readiness_verdict(
            r_ok,
            {"missing": [{"name": "quinn", "priority": "P1"}]},
            {"repoFs": {"status": "ok"}},
            sb_info,
        )
        check("verdict_true_when_p0_ready", ready_t and blockers_t == [], str(blockers_t))

    passed = sum(1 for _, ok, _ in results if ok)
    failures = [f"{name}: {detail}" for name, ok, detail in results if not ok]
    return passed, len(results), failures


def default_repo_root() -> Path:
    return Path(__file__).resolve().parents[4]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Read-only Phase 1 offline readiness and dependency gap auditor."
    )
    parser.add_argument("--self-test", action="store_true", help="Run pure-function self-tests")
    parser.add_argument("--root", type=Path, default=None, help="Repository root path")
    parser.add_argument("--output-json", type=Path, default=None, help="Full JSON output path")
    parser.add_argument("--json", action="store_true", help="Print compact JSON summary to stdout")
    args = parser.parse_args(argv)

    if args.self_test:
        passed, total, failures = run_self_tests()
        payload = {"selfTest": "Pass" if not failures else "Fail", "passed": passed, "total": total, "failures": failures}
        print(json.dumps(payload, ensure_ascii=False))
        return 0 if not failures else 1

    repo_root = (args.root if args.root is not None else default_repo_root()).resolve()
    output_path = (
        args.output_json
        if args.output_json is not None
        else repo_root / DEFAULT_REL_OUTPUT
    )
    if not output_path.is_absolute():
        output_path = (Path.cwd() / output_path).resolve(strict=False)

    try:
        validate_output_path(repo_root, output_path)
        report = collect_report(repo_root)
    except (FileNotFoundError, ValueError, json.JSONDecodeError, OSError) as exc:
        err_payload = {"error": str(exc), "readyForPhase1Offline": False}
        print(json.dumps(err_payload, ensure_ascii=False), file=sys.stderr)
        return 2

    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    if args.json:
        summary = build_compact_summary(report, output_path)
        print(json.dumps(summary, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
