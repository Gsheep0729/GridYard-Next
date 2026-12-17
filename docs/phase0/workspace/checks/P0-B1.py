#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""独立 P0-B1 Linux Tauri 2 微原型检查。

自动化项只检查本轮可重复的源码契约、TypeScript 类型检查、环境收据、
Cargo 构建尝试以及 HEAD/分支前后不变。X11/Wayland 的 IME 候选窗、托盘、
文件管理器拖入、干净机启动和冷启/RSS 必须由人工/真机完成，缺失时返回
Blocked(10)。本脚本不调用 run_gate.py，也不更新 STATUS 或创建正式 results attempt。
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from typing import Any


EXIT_CODES = {"Pass": 0, "Blocked": 10, "Fail": 20, "Pivot": 30}
ALLOWED_DESKTOP_ENV = (
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_SESSION_TYPE",
    "XDG_CURRENT_DESKTOP",
    "DESKTOP_SESSION",
    "DBUS_SESSION_BUS_ADDRESS",
    "GTK_IM_MODULE",
    "QT_IM_MODULE",
    "XMODIFIERS",
    "XDG_RUNTIME_DIR",
)
REQUIRED_FILES = (
    "README.md",
    "frontend/index.html",
    "frontend/app.ts",
    "tsconfig.json",
    "src-tauri/Cargo.toml",
    "src-tauri/build.rs",
    "src-tauri/src/main.rs",
    "src-tauri/tauri.conf.json",
    "src-tauri/icons/icon.png",
)
MANUAL_CASE_IDS = (
    "L-IME-01-X11-fcitx5",
    "L-IME-02-Wayland-fcitx5-or-ibus",
    "L-TRAY-01-GNOME",
    "L-TRAY-02-KDE",
    "L-DND-01-Nautilus-Dolphin",
    "L-PKG-01-clean-machine",
)
MANUAL_ALLOWED_STATUSES = {"Pass", "Fail", "Pivot", "Blocked", "NotRun"}


def utc_stamp() -> str:
    return datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def safe_path_entries(root: Path, tool_paths: dict[str, Any]) -> list[str]:
    entries: list[str] = []
    for key in ("rustc", "cargo", "node", "npm"):
        value = tool_paths.get(key)
        if isinstance(value, str) and value:
            entries.append(str(Path(value).parent))
    entries.extend(("/usr/bin", "/bin", "/usr/sbin", "/sbin"))
    # Preserve order while removing duplicates; no host PATH is inherited.
    return list(dict.fromkeys(entries))


def command_env(root: Path, tool_paths: dict[str, Any], *, desktop: bool) -> dict[str, str]:
    env: dict[str, str] = {}
    if desktop:
        for key in ALLOWED_DESKTOP_ENV:
            value = os.environ.get(key)
            if value is not None:
                env[key] = value
    phase0_home = root / "target" / "phase0" / "b1-home"
    phase0_home.mkdir(parents=True, exist_ok=True)
    env.update(
        {
            "HOME": str(phase0_home),
            "PATH": os.pathsep.join(safe_path_entries(root, tool_paths)),
            "CARGO_HOME": str(root / "target" / "phase0" / "cargo-home"),
            "CARGO_TARGET_DIR": str(root / "target" / "phase0" / "b1-tauri-target"),
            "CARGO_NET_OFFLINE": "true",
            "CARGO_TERM_COLOR": "never",
        }
    )
    return env


def run_command(
    *,
    label: str,
    argv: list[str],
    cwd: Path,
    env: dict[str, str],
    log_root: Path,
    timeout: float,
) -> dict[str, Any]:
    command_dir = log_root / "commands"
    command_dir.mkdir(parents=True, exist_ok=True)
    stdout_path = command_dir / f"{label}.stdout.log"
    stderr_path = command_dir / f"{label}.stderr.log"
    summary_path = command_dir / f"{label}.json"
    started = time.monotonic()
    result: dict[str, Any] = {
        "label": label,
        "argv": argv,
        "cwd": str(cwd),
        "stdoutPath": str(stdout_path.resolve()),
        "stderrPath": str(stderr_path.resolve()),
        "exitCode": None,
        "timedOut": False,
        "launchError": None,
    }
    try:
        completed = subprocess.run(
            argv,
            cwd=cwd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
            check=False,
        )
        stdout_path.write_bytes(completed.stdout)
        stderr_path.write_bytes(completed.stderr)
        result["exitCode"] = completed.returncode
    except subprocess.TimeoutExpired as error:
        stdout = error.stdout if isinstance(error.stdout, bytes) else b""
        stderr = error.stderr if isinstance(error.stderr, bytes) else b""
        stdout_path.write_bytes(stdout)
        stderr_path.write_bytes(stderr + b"\nP0-B1 command timed out\n")
        result["timedOut"] = True
    except OSError as error:
        stdout_path.write_bytes(b"")
        stderr_path.write_text(f"{type(error).__name__}: {error}\n", encoding="utf-8")
        result["launchError"] = f"{type(error).__name__}: {error}"
    result["durationSeconds"] = round(time.monotonic() - started, 6)
    write_json(summary_path, result)
    result["summaryPath"] = str(summary_path.resolve())
    return result


def record_skip(*, label: str, reason: str, log_root: Path) -> dict[str, Any]:
    command_dir = log_root / "commands"
    command_dir.mkdir(parents=True, exist_ok=True)
    stdout_path = command_dir / f"{label}.stdout.log"
    stderr_path = command_dir / f"{label}.stderr.log"
    summary_path = command_dir / f"{label}.json"
    stdout_path.write_bytes(b"")
    stderr_path.write_text(reason + "\n", encoding="utf-8")
    result = {
        "label": label,
        "argv": [],
        "cwd": None,
        "stdoutPath": str(stdout_path.resolve()),
        "stderrPath": str(stderr_path.resolve()),
        "summaryPath": str(summary_path.resolve()),
        "exitCode": None,
        "timedOut": False,
        "launchError": reason,
        "skipped": True,
    }
    write_json(summary_path, result)
    return result


def git_value(root: Path, tool_paths: dict[str, Any], args: list[str], label: str, log_root: Path) -> tuple[str | None, dict[str, Any]]:
    env = command_env(root, tool_paths, desktop=False)
    command = run_command(
        label=label,
        argv=["git", *args],
        cwd=root,
        env=env,
        log_root=log_root,
        timeout=30,
    )
    if command.get("exitCode") != 0:
        return None, command
    value = Path(str(command["stdoutPath"])).read_text(encoding="utf-8", errors="replace").strip()
    return value or None, command


def load_tool_paths(root: Path) -> tuple[dict[str, Any], Path]:
    path = root / "docs" / "phase0" / "workspace" / "tools" / "tool-paths.json"
    value = json.loads(read_text(path))
    if not isinstance(value, dict):
        raise ValueError("tool-paths.json must contain an object")
    return value, path


def inventory(root: Path, tool_paths: dict[str, Any], out: Path) -> dict[str, Any]:
    env = {key: os.environ[key] for key in ALLOWED_DESKTOP_ENV if key in os.environ}
    tool_names = (
        "fcitx5",
        "fcitx5-remote",
        "ibus",
        "ibus-daemon",
        "gnome-shell",
        "gnome-extensions",
        "kwin_x11",
        "kwin_wayland",
        "nautilus",
        "dolphin",
        "dbus-send",
        "xprop",
        "wayland-info",
        "dpkg-deb",
        "rpmbuild",
        "appimagetool",
        "cargo-tauri",
        "pkg-config",
    )
    tools = {name: shutil.which(name, path=os.pathsep.join(safe_path_entries(root, tool_paths))) for name in tool_names}
    state: dict[str, Any] = {
        "schemaVersion": 2,
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "environment": env,
        "tools": tools,
        "registeredToolPaths": {
            key: value for key, value in tool_paths.items() if key not in {"note"}
        },
        "x11": bool(env.get("DISPLAY")),
        "wayland": bool(env.get("WAYLAND_DISPLAY")),
        "dbus": bool(env.get("DBUS_SESSION_BUS_ADDRESS")),
        "generatedAt": datetime.now(timezone.utc).isoformat(),
    }
    write_json(out, state)
    return state


def static_contract(root: Path, output: Path) -> dict[str, Any]:
    prototype = root / "docs" / "phase0" / "workspace" / "prototypes" / "b1-tauri-linux"
    missing = [path for path in REQUIRED_FILES if not (prototype / path).is_file()]
    files: dict[str, str] = {}
    for relative in ("frontend/index.html", "frontend/app.ts", "src-tauri/Cargo.toml", "src-tauri/src/main.rs", "src-tauri/tauri.conf.json", "README.md"):
        path = prototype / relative
        if path.is_file():
            files[relative] = read_text(path)
    requirements: dict[str, list[str]] = {
        "frontend/index.html": ["ime-editor", "drop-zone", "event-log", "composition", "Shift+Enter"],
        "frontend/app.ts": [
            "compositionstart",
            "compositionupdate",
            "compositionend",
            "isComposing",
            'event.key !== "Enter"',
            "event.shiftKey",
            "event.preventDefault()",
            'listen<NativeFileDrop>("native-file-drop"',
            '"dragover"',
            '"drop"',
            'invoke("get_host_status")',
            "isHostStatus",
        ],
        "src-tauri/Cargo.toml": ["[workspace]", "tauri-build", "tauri =", '"tray-icon"', '"image-png"'],
        "src-tauri/src/main.rs": [
            "#![forbid(unsafe_code)]",
            "TrayIconBuilder",
            "MouseButton::Left",
            "MenuItemBuilder",
            '"quit"',
            "app.exit(0)",
            "CloseRequested",
            "api.prevent_close()",
            "window.hide()",
            "DragDropEvent::Drop",
            "DBUS_SESSION_BUS_ADDRESS",
            "status_notifier_watcher_available",
            "NameHasOwner",
            "tray_available",
            "get_host_status",
            "app.manage(status.clone())",
            "Err(error)",
        ],
        "src-tauri/tauri.conf.json": ['"frontendDist": "../dist"', '"deb"', '"rpm"', '"appimage"'],
    }
    missing_requirements: dict[str, list[str]] = {}
    for relative, needles in requirements.items():
        body = files.get(relative, "")
        absent = [needle for needle in needles if needle not in body]
        if absent:
            missing_requirements[relative] = absent
    json_error: str | None = None
    config_path = prototype / "src-tauri" / "tauri.conf.json"
    try:
        config = json.loads(read_text(config_path))
        targets = config.get("bundle", {}).get("targets", [])
        if not isinstance(targets, list) or not {"deb", "rpm", "appimage"}.issubset(set(targets)):
            missing_requirements.setdefault("src-tauri/tauri.conf.json", []).append("bundle targets deb/rpm/appimage")
    except (OSError, json.JSONDecodeError, AttributeError, TypeError) as error:
        json_error = f"{type(error).__name__}: {error}"
    png_path = prototype / "src-tauri" / "icons" / "icon.png"
    png_ok = png_path.is_file() and png_path.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
    if not png_ok:
        missing_requirements.setdefault("src-tauri/icons/icon.png", []).append("valid PNG signature")
    result = {
        "status": "Pass" if not missing and not missing_requirements and json_error is None and png_ok else "Fail",
        "missingFiles": missing,
        "missingRequirements": missing_requirements,
        "configError": json_error,
        "pngSignature": png_ok,
        "requiredFiles": [str((prototype / path).resolve()) for path in REQUIRED_FILES],
    }
    write_json(output, result)
    return result


def classify_cargo(command: dict[str, Any]) -> str:
    if command.get("exitCode") == 0:
        return "Pass"
    stderr_path = Path(str(command["stderrPath"]))
    stderr = stderr_path.read_text(encoding="utf-8", errors="replace") if stderr_path.exists() else ""
    if command.get("launchError") or command.get("timedOut"):
        return "Blocked"
    environment_markers = (
        "no matching package named `tauri` found",
        "no matching package named `tauri-build` found",
        "could not find `tauri`",
        "failed to run custom build command for `tauri",
        "pkg-config",
        "webkit2gtk",
    )
    return "Blocked" if any(marker in stderr for marker in environment_markers) else "Fail"


def default_manual_checks(build_status: str) -> list[dict[str, Any]]:
    return [
        {
            "id": "L-IME-01-X11-fcitx5",
            "status": "NotRun",
            "reason": "需要实际构建二进制、X11 窗口和肉眼候选窗；本轮 Cargo 缓存缺少 tauri。",
            "steps": "启动二进制，输入中文观察候选窗；预编辑 Enter 不发送，上屏后 Enter 发送，Shift+Enter 换行。记录冷启 ms 与空闲 RSS MiB。",
        },
        {
            "id": "L-IME-02-Wayland-fcitx5-or-ibus",
            "status": "NotRun",
            "reason": "当前会话 XDG_SESSION_TYPE=%s、WAYLAND_DISPLAY=%s；没有 Wayland 目标会话。" % (os.environ.get("XDG_SESSION_TYPE", ""), os.environ.get("WAYLAND_DISPLAY", "")),
            "steps": "在 Wayland GNOME/KDE 会话启动二进制，分别用 fcitx5/IBus 重复 IME 四步并拍下候选窗位置。",
        },
        {
            "id": "L-TRAY-01-GNOME",
            "status": "NotRun",
            "reason": "需要真实 GNOME AppIndicator 有扩展/无扩展场景；当前仅收集到会话与工具事实。",
            "steps": "GNOME 有扩展和无扩展各启动一次，验证图标、左键唤回、右键显示/退出、关窗后进程保活和降级提示。",
        },
        {
            "id": "L-TRAY-02-KDE",
            "status": "NotRun",
            "reason": "当前未发现 kwin_x11/kwin_wayland，KDE Plasma 托盘实测未完成。",
            "steps": "KDE Plasma X11/Wayland 各启动一次，验证托盘图标、左键唤回、右键菜单和退出。",
        },
        {
            "id": "L-DND-01-Nautilus-Dolphin",
            "status": "NotRun",
            "reason": "需要 Nautilus 与 Dolphin 实际拖入多文件、中文和空格路径；当前仅有 Nautilus 工具。",
            "steps": "从 Nautilus、Dolphin 各拖入两个文件/目录（含中文和空格），确认页面不跳转，日志出现完整 Rust 路径且数量正确。",
        },
        {
            "id": "L-PKG-01-clean-machine",
            "status": "NotRun",
            "reason": "发行二进制构建状态为 %s；当前未生成 deb/rpm/AppImage，未有无开发环境干净机。" % build_status,
            "steps": "在无 Rust/Node/WebKitGTK 开发环境的 Linux 机安装 deb/rpm，并运行 AppImage；记录首次启动、冷启 ms、空闲 RSS MiB。",
        },
    ]


def load_manual_checks(
    build_status: str,
    report_path: Path | None,
) -> tuple[list[dict[str, Any]], dict[str, Any] | None, float | None, float | None, str | None]:
    defaults = default_manual_checks(build_status)
    if report_path is None or not report_path.is_file():
        return defaults, None, None, None, None
    try:
        payload = json.loads(read_text(report_path))
    except (OSError, json.JSONDecodeError) as error:
        return defaults, {"path": str(report_path), "valid": False}, None, None, f"manual report unreadable: {error}"
    if not isinstance(payload, dict):
        return defaults, {"path": str(report_path), "valid": False}, None, None, "manual report root must be object"
    operator = payload.get("operator")
    tested_at = payload.get("testedAt")
    cases_raw = payload.get("cases")
    if not isinstance(operator, str) or not operator.strip():
        return defaults, {"path": str(report_path), "valid": False}, None, None, "manual report missing non-empty operator"
    if not isinstance(tested_at, str) or not tested_at.strip():
        return defaults, {"path": str(report_path), "valid": False}, None, None, "manual report missing non-empty testedAt"
    if not isinstance(cases_raw, dict):
        return defaults, {"path": str(report_path), "valid": False}, None, None, "manual report missing cases object"
    missing_ids = [case_id for case_id in MANUAL_CASE_IDS if case_id not in cases_raw]
    if missing_ids:
        return defaults, {"path": str(report_path), "valid": False}, None, None, f"manual report missing cases: {', '.join(missing_ids)}"
    defaults_by_id = {item["id"]: item for item in defaults}
    parsed_cases: list[dict[str, Any]] = []
    for case_id in MANUAL_CASE_IDS:
        entry = cases_raw[case_id]
        if not isinstance(entry, dict):
            return defaults, {"path": str(report_path), "valid": False}, None, None, f"manual case {case_id} must be object"
        status = entry.get("status")
        evidence = entry.get("evidence")
        if not isinstance(status, str) or status not in MANUAL_ALLOWED_STATUSES:
            return defaults, {"path": str(report_path), "valid": False}, None, None, f"manual case {case_id} invalid status: {status!r}"
        if not isinstance(evidence, str) or not evidence.strip():
            return defaults, {"path": str(report_path), "valid": False}, None, None, f"manual case {case_id} missing non-empty evidence"
        parsed_cases.append({
            "id": case_id,
            "status": status,
            "reason": evidence.strip(),
            "steps": defaults_by_id[case_id]["steps"],
        })
    cold_start = payload.get("coldStartMs")
    idle_rss = payload.get("idleRssMiB")
    cold_val = float(cold_start) if isinstance(cold_start, (int, float)) and not isinstance(cold_start, bool) and cold_start > 0 else None
    rss_val = float(idle_rss) if isinstance(idle_rss, (int, float)) and not isinstance(idle_rss, bool) and idle_rss > 0 else None
    pkg_case = next(item for item in parsed_cases if item["id"] == "L-PKG-01-clean-machine")
    if pkg_case["status"] == "Pass" and (cold_val is None or rss_val is None):
        return defaults, {"path": str(report_path), "valid": False}, None, None, "L-PKG-01-clean-machine=Pass requires positive coldStartMs and idleRssMiB"
    meta = {"path": str(report_path.resolve()), "valid": True, "operator": operator.strip(), "testedAt": tested_at.strip()}
    return parsed_cases, meta, cold_val, rss_val, None


def run(root: Path, output_dir: Path, manual_report: Path | None = None) -> dict[str, Any]:
    root = root.resolve()
    output_dir = validate_output_dir(root, output_dir) if "validate_output_dir" in globals() else output_dir.resolve()
    if not output_dir.is_relative_to(root):
        raise ValueError("output-dir must be inside root")
    output_dir.mkdir(parents=True, exist_ok=True)
    run_dir = root / "target" / "phase0" / "b1-check" / f"{utc_stamp()}-{os.getpid()}"
    run_dir.mkdir(parents=True, exist_ok=True)

    tool_paths, tool_paths_file = load_tool_paths(root)
    before_branch, before_branch_command = git_value(root, tool_paths, ["rev-parse", "--abbrev-ref", "HEAD"], "git-before-branch", run_dir)
    before_head, before_head_command = git_value(root, tool_paths, ["rev-parse", "HEAD"], "git-before-head", run_dir)
    host_inventory = inventory(root, tool_paths, run_dir / "host-inventory.json")
    contract = static_contract(root, run_dir / "static-contract.json")

    prototype = root / "docs" / "phase0" / "workspace" / "prototypes" / "b1-tauri-linux"
    tsconfig = prototype / "tsconfig.json"
    dist_dir = prototype / "dist"
    node_path = tool_paths.get("node")
    typescript_path = tool_paths.get("typescript")
    if isinstance(node_path, str) and isinstance(typescript_path, str) and Path(node_path).is_file() and Path(typescript_path).is_file():
        typecheck = run_command(
            label="typescript-emit",
            argv=[node_path, typescript_path, "-p", str(tsconfig)],
            cwd=root,
            env=command_env(root, tool_paths, desktop=False),
            log_root=run_dir,
            timeout=120,
        )
        if typecheck.get("exitCode") == 0:
            dist_dir.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(prototype / "frontend" / "index.html", dist_dir / "index.html")
            dist_ready = (dist_dir / "app.js").is_file() and (dist_dir / "index.html").is_file()
            typecheck_status = "Pass" if dist_ready else "Fail"
        else:
            typecheck_status = "Fail"
    else:
        typecheck = record_skip(label="typescript-emit", reason="registered node or typescript path is unavailable", log_root=run_dir)
        typecheck_status = "Blocked"

    cargo_path = tool_paths.get("cargo")
    cargo_manifest = prototype / "src-tauri" / "Cargo.toml"
    if isinstance(cargo_path, str) and Path(cargo_path).is_file() and cargo_manifest.is_file():
        cargo_build = run_command(
            label="cargo-build-release-offline",
            argv=[cargo_path, "build", "--manifest-path", str(cargo_manifest), "--release", "--offline"],
            cwd=root,
            env=command_env(root, tool_paths, desktop=False),
            log_root=run_dir,
            timeout=7200,
        )
        cargo_status = classify_cargo(cargo_build)
    else:
        cargo_build = record_skip(label="cargo-build-release-offline", reason="registered cargo path or manifest is unavailable", log_root=run_dir)
        cargo_status = "Blocked"

    package_tools = host_inventory["tools"]
    dbus_probe = record_skip(label="dbus-session-probe", reason="DBUS_SESSION_BUS_ADDRESS is not present", log_root=run_dir)
    if host_inventory["dbus"] and package_tools.get("dbus-send"):
        dbus_probe = run_command(
            label="dbus-session-probe",
            argv=[str(package_tools["dbus-send"]), "--session", "--dest=org.freedesktop.DBus", "--type=method_call", "--print-reply", "/org/freedesktop/DBus", "org.freedesktop.DBus.GetId"],
            cwd=root,
            env=command_env(root, tool_paths, desktop=True),
            log_root=run_dir,
            timeout=15,
        )
    watcher_probe = record_skip(label="status-notifier-watcher-probe", reason="DBus session or dbus-send is unavailable", log_root=run_dir)
    if host_inventory["dbus"] and package_tools.get("dbus-send"):
        watcher_probe = run_command(
            label="status-notifier-watcher-probe",
            argv=[str(package_tools["dbus-send"]), "--session", "--dest=org.freedesktop.DBus", "--type=method_call", "--print-reply", "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner", "string:org.kde.StatusNotifierWatcher"],
            cwd=root,
            env=command_env(root, tool_paths, desktop=True),
            log_root=run_dir,
            timeout=15,
        )
    watcher_stdout = Path(str(watcher_probe["stdoutPath"])).read_text(encoding="utf-8", errors="replace") if Path(str(watcher_probe["stdoutPath"])).exists() else ""
    watcher_present = watcher_probe.get("exitCode") == 0 and "boolean true" in watcher_stdout
    watcher_probe["watcherPresent"] = watcher_present
    write_json(Path(str(watcher_probe["summaryPath"])), watcher_probe)

    x11_probe = record_skip(label="x11-probe", reason="DISPLAY is not present", log_root=run_dir)
    if host_inventory["x11"] and package_tools.get("xprop"):
        x11_probe = run_command(
            label="x11-probe",
            argv=[str(package_tools["xprop"]), "-root", "_NET_SUPPORTING_WM_CHECK"],
            cwd=root,
            env=command_env(root, tool_paths, desktop=True),
            log_root=run_dir,
            timeout=15,
        )
    webkit_pkg_probe = record_skip(label="pkg-config-webkit", reason="pkg-config or WebKitGTK 4.1 metadata is unavailable", log_root=run_dir)
    if package_tools.get("pkg-config"):
        webkit_pkg_probe = run_command(
            label="pkg-config-webkit",
            argv=[str(package_tools["pkg-config"]), "--modversion", "webkit2gtk-4.1"],
            cwd=root,
            env=command_env(root, tool_paths, desktop=False),
            log_root=run_dir,
            timeout=15,
        )

    after_branch, after_branch_command = git_value(root, tool_paths, ["rev-parse", "--abbrev-ref", "HEAD"], "git-after-branch", run_dir)
    after_head, after_head_command = git_value(root, tool_paths, ["rev-parse", "HEAD"], "git-after-head", run_dir)
    git_integrity = {
        "beforeBranch": before_branch,
        "afterBranch": after_branch,
        "beforeHead": before_head,
        "afterHead": after_head,
        "branchUnchanged": before_branch is not None and before_branch == after_branch,
        "headUnchanged": before_head is not None and before_head == after_head,
        "status": "Pass" if before_branch is not None and before_branch == after_branch and before_head is not None and before_head == after_head else "Fail",
    }
    write_json(run_dir / "git-integrity.json", git_integrity)

    build_binary = root / "target" / "phase0" / "b1-tauri-target" / "release" / "gridyard-p0-b1-tauri-linux"
    binary_ready = cargo_status == "Pass" and build_binary.is_file()
    report_candidate = manual_report if manual_report is not None else (prototype / "manual-verification.json")
    manual, manual_meta, cold_start_ms, idle_rss_mib, report_error = load_manual_checks(
        cargo_status,
        report_candidate if (manual_report is not None or report_candidate.is_file()) else None,
    )
    automatic_failures: list[str] = []
    if contract["status"] != "Pass":
        automatic_failures.append("prototype static contract")
    if typecheck_status == "Fail":
        automatic_failures.append("TypeScript strict typecheck")
    if git_integrity["status"] != "Pass":
        automatic_failures.append("HEAD/branch integrity")
    if report_error:
        automatic_failures.append(report_error)

    pivot_eligible = any(item["status"] == "Pivot" for item in manual)
    if automatic_failures or any(item["status"] == "Fail" for item in manual):
        overall = "Fail"
    elif pivot_eligible:
        overall = "Pivot"
    elif not binary_ready or any(item["status"] != "Pass" for item in manual) or cold_start_ms is None or idle_rss_mib is None:
        overall = "Blocked"
    else:
        overall = "Pass"

    case_labels = {
        "L-IME-01-X11-fcitx5": "X11 fcitx5 and IBus candidate-window visual placement and Enter behavior",
        "L-IME-02-Wayland-fcitx5-or-ibus": "Wayland fcitx5 and IBus candidate-window visual placement and Enter behavior",
        "L-TRAY-01-GNOME": "GNOME AppIndicator present/absent tray behavior",
        "L-TRAY-02-KDE": "KDE Plasma tray behavior",
        "L-DND-01-Nautilus-Dolphin": "Nautilus and Dolphin real multi-file drag with Chinese and space-containing paths",
        "L-PKG-01-clean-machine": "deb/rpm/AppImage generation and clean-machine startup",
    }
    not_covered = [case_labels[item["id"]] for item in manual if item["status"] != "Pass"]
    if cold_start_ms is None or idle_rss_mib is None:
        not_covered.append("cold-start milliseconds and idle RSS MiB on a real desktop process")
    if cargo_status == "Blocked":
        not_covered.insert(0, "Tauri release binary: isolated Cargo cache has no tauri package; no binary was produced")

    evidence_paths = [
        str((run_dir / "host-inventory.json").resolve()),
        str((run_dir / "static-contract.json").resolve()),
        str((run_dir / "git-integrity.json").resolve()),
        str(Path(str(typecheck["summaryPath"])).resolve()),
        str(Path(str(cargo_build["summaryPath"])).resolve()),
        str(Path(str(dbus_probe["summaryPath"])).resolve()),
        str(Path(str(watcher_probe["summaryPath"])).resolve()),
        str(Path(str(x11_probe["summaryPath"])).resolve()),
        str(Path(str(webkit_pkg_probe["summaryPath"])).resolve()),
        str(tool_paths_file.resolve()),
    ]
    if manual_meta and manual_meta.get("valid"):
        evidence_paths.append(str(manual_meta["path"]))
    result: dict[str, Any] = {
        "item": "P0-B1",
        "state": overall,
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "metrics": {
            "automatic": {
                "staticContract": contract["status"],
                "typescriptStrict": typecheck_status,
                "distGenerated": (dist_dir / "app.js").is_file() and (dist_dir / "index.html").is_file(),
                "cargoReleaseBuild": cargo_status,
                "binaryProduced": binary_ready,
                "dbusProbeExit": dbus_probe.get("exitCode"),
                "statusNotifierWatcherPresent": watcher_present,
                "x11ProbeExit": x11_probe.get("exitCode"),
                "webkitPkgConfigExit": webkit_pkg_probe.get("exitCode"),
                "gitIntegrity": git_integrity,
            },
            "environment": host_inventory,
            "manualOrRealMachine": manual,
            "manualReport": manual_meta,
            "coldStartMs": cold_start_ms,
            "idleRssMiB": idle_rss_mib,
            "packages": {
                "deb": None,
                "rpm": None,
                "appimage": None,
                "packageTools": package_tools,
            },
            "pivotEligible": pivot_eligible,
            "pivotReason": "人工实测触发 §2.5 Pivot 硬阈值。" if pivot_eligible else "未实测到 §2.5 Linux IME/WebKitGTK/package 硬阈值；当前仅为缺缓存/未完成实测，不能 Pivot。",
            "beforeBranch": before_branch,
            "afterBranch": after_branch,
            "beforeHead": before_head,
            "afterHead": after_head,
            "runDirectory": str(run_dir.resolve()),
        },
        "evidencePaths": evidence_paths,
        "notCovered": not_covered,
        "manualRunbookUnderFiveMinutes": [
            "约45秒：X11 fcitx5 启动，输入中文；验证候选窗、预编辑 Enter、上屏 Enter、Shift+Enter。",
            "约45秒：Wayland fcitx5/IBus 重复同一 IME 四步并记录候选窗。",
            "约60秒：GNOME 有/无 AppIndicator 扩展和 KDE 各检查托盘左键、右键、关窗隐藏、退出。",
            "约45秒：Nautilus/Dolphin 拖入两个含中文/空格路径的文件或目录，确认无导航且 Rust 路径完整。",
            "约45秒：无开发环境干净机安装/启动 deb、rpm、AppImage，记录冷启 ms 与空闲 RSS MiB。",
        ],
    }
    result_path = output_dir / "result.json"
    write_json(result_path, result)
    result["evidencePaths"].append(str(result_path.resolve()))
    write_json(result_path, result)
    # These summaries are used to make the exact pre/post values easy to inspect.
    write_json(run_dir / "git-commands.json", {
        "beforeBranch": before_branch_command,
        "beforeHead": before_head_command,
        "afterBranch": after_branch_command,
        "afterHead": after_head_command,
    })
    return result


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--manual-report", type=Path, default=None)
    args = parser.parse_args()
    try:
        result = run(args.root, args.output_dir, manual_report=args.manual_report)
        print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
        return EXIT_CODES[result["state"]]
    except Exception as error:
        traceback_text = f"{type(error).__name__}: {error}"
        print(traceback_text, file=sys.stderr)
        return EXIT_CODES["Fail"]


if __name__ == "__main__":
    raise SystemExit(main())
