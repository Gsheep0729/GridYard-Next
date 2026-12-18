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
import ctypes
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import subprocess
import sys
import threading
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


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


DEB_DEPENDS = (
    "libwebkit2gtk-4.1-0, "
    "libgtk-3-0t64 | libgtk-3-0, "
    "libayatana-appindicator3-1 | libappindicator3-1"
)
KEY_RUNTIME_LIB_PREFIXES = (
    "libwebkit2gtk-4.1",
    "libgtk-3",
    "libgdk_pixbuf-2.0",
    "libglib-2.0",
    "libgio-2.0",
    "libsoup-3.0",
    "libjavascriptcoregtk-4.1",
    "libdbus-1",
    "libcairo",
    "libgdk-3",
)
SYSTEM_LIB_PREFIXES = ("/lib/", "/usr/lib/", "/lib64/", "/usr/lib64/")


def _parse_deb_pkg_groups(raw: str) -> list[list[str]]:
    groups: list[list[str]] = []
    for group in raw.split(","):
        group = group.strip()
        if not group:
            continue
        alts: list[str] = []
        for alt in group.split("|"):
            name = re.sub(r"\s*\([^)]*\)", "", alt).strip().split(":", 1)[0].strip()
            if name:
                alts.append(name)
        if alts:
            groups.append(alts)
    return groups


def _toggle_usrmerge_path(path: str) -> str | None:
    if path.startswith("/lib/"):
        return "/usr" + path
    if path.startswith("/lib64/"):
        return "/usr" + path
    if path.startswith("/usr/lib/"):
        return path[4:]
    if path.startswith("/usr/lib64/"):
        return path[4:]
    return None


def _parse_dpkg_s_output(text: str) -> dict[str, str]:
    owners: dict[str, str] = {}
    for line in text.splitlines():
        if not line or line.startswith("diversion by ") or ": " not in line:
            continue
        pkg_part, file_path = line.split(": ", 1)
        first_pkg = pkg_part.split(",", 1)[0].strip().split(":", 1)[0].strip()
        if first_pkg and file_path.startswith("/"):
            owners[file_path.strip()] = first_pkg
    return owners


def audit_deb_ldd(
    root: Path,
    tool_paths: dict[str, Any],
    build_binary: Path,
    depends_str: str,
    log_root: Path,
) -> tuple[dict[str, Any], list[str]]:
    env = command_env(root, tool_paths, desktop=False)
    ldd_bin = shutil.which("ldd", path=env["PATH"])
    dpkg_query_bin = shutil.which("dpkg-query", path=env["PATH"])
    summary_path = log_root / "ldd-audit.json"
    if not ldd_bin:
        audit: dict[str, Any] = {
            "status": "Blocked",
            "reason": "ldd not available on host",
            "resolvedCount": 0,
            "notFound": [],
            "unexpectedExternal": [],
            "unownedPaths": [],
            "uncoveredPackages": [],
            "uncoveredNonEssentialPackages": [],
            "missingKeyLibs": list(KEY_RUNTIME_LIB_PREFIXES),
            "appindicatorDeclared": False,
        }
        write_json(summary_path, audit)
        return audit, [str(summary_path.resolve())]

    ldd_cmd = run_command(
        label="deb-ldd-audit",
        argv=[ldd_bin, str(build_binary)],
        cwd=root,
        env=env,
        log_root=log_root,
        timeout=30,
    )
    evidence = [str(Path(str(ldd_cmd["summaryPath"])).resolve()), str(summary_path.resolve())]
    ldd_stdout = Path(str(ldd_cmd["stdoutPath"])).read_text(encoding="utf-8", errors="replace")
    if ldd_cmd.get("exitCode") != 0:
        audit = {
            "status": "Fail",
            "reason": f"ldd exited with {ldd_cmd.get('exitCode')}",
            "lddExitCode": ldd_cmd.get("exitCode"),
            "resolvedCount": 0,
            "notFound": [],
            "unexpectedExternal": [],
            "unownedPaths": [],
            "uncoveredPackages": [],
            "uncoveredNonEssentialPackages": [],
            "missingKeyLibs": list(KEY_RUNTIME_LIB_PREFIXES),
            "appindicatorDeclared": False,
        }
        write_json(summary_path, audit)
        return audit, evidence

    resolved_libs: list[dict[str, str]] = []
    not_found: list[str] = []
    unexpected_external: list[str] = []
    interpreter: str | None = None
    for raw_line in ldd_stdout.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("linux-vdso.so"):
            continue
        if "=> not found" in line:
            not_found.append(line)
            continue
        match = re.match(r"^(\S+)\s*=>\s*(\S+)\s*\(", line)
        if match:
            soname, path = match.group(1), match.group(2)
            resolved_libs.append({"soname": soname, "path": path})
            if not path.startswith(SYSTEM_LIB_PREFIXES):
                unexpected_external.append(f"{soname} => {path}")
            continue
        loader_match = re.match(r"^(/\S+)\s*\(", line)
        if loader_match:
            interpreter = loader_match.group(1)

    declared_groups = _parse_deb_pkg_groups(depends_str)
    declared_pkgs = {pkg for group in declared_groups for pkg in group}
    appindicator_declared = bool(
        {"libayatana-appindicator3-1", "libappindicator3-1"} & declared_pkgs
    )

    owners: dict[str, str] = {}
    unowned_paths: list[str] = []
    closure_pkgs: set[str] = set()
    essential_pkgs: set[str] = set()
    dpkg_available = bool(dpkg_query_bin)
    dpkg_ok = False
    if dpkg_query_bin and resolved_libs:
        all_paths = sorted({item["path"] for item in resolved_libs})
        search_cmd = run_command(
            label="deb-dpkg-search",
            argv=[dpkg_query_bin, "-S", *all_paths],
            cwd=root,
            env=env,
            log_root=log_root,
            timeout=60,
        )
        evidence.append(str(Path(str(search_cmd["summaryPath"])).resolve()))
        raw_owners = _parse_dpkg_s_output(
            Path(str(search_cmd["stdoutPath"])).read_text(encoding="utf-8", errors="replace")
        )
        alt_to_orig: dict[str, str] = {}
        for path in all_paths:
            if path in raw_owners:
                owners[path] = raw_owners[path]
            else:
                alt = _toggle_usrmerge_path(path)
                if alt:
                    alt_to_orig[alt] = path
        if alt_to_orig:
            alt_cmd = run_command(
                label="deb-dpkg-search-usrmerge",
                argv=[dpkg_query_bin, "-S", *sorted(alt_to_orig)],
                cwd=root,
                env=env,
                log_root=log_root,
                timeout=60,
            )
            evidence.append(str(Path(str(alt_cmd["summaryPath"])).resolve()))
            alt_owners = _parse_dpkg_s_output(
                Path(str(alt_cmd["stdoutPath"])).read_text(encoding="utf-8", errors="replace")
            )
            for alt_path, orig_path in alt_to_orig.items():
                if alt_path in alt_owners:
                    owners[orig_path] = alt_owners[alt_path]
        unowned_paths = [path for path in all_paths if path not in owners]

        db_cmd = run_command(
            label="deb-dpkg-deps",
            argv=[
                dpkg_query_bin,
                "-W",
                "-f=${Package}\t${db:Status-Abbrev}\t${Essential}\t${Provides}\t${Pre-Depends}\t${Depends}\n",
            ],
            cwd=root,
            env=env,
            log_root=log_root,
            timeout=60,
        )
        evidence.append(str(Path(str(db_cmd["summaryPath"])).resolve()))
        if db_cmd.get("exitCode") == 0:
            dpkg_ok = True
            installed: set[str] = set()
            pkg_deps: dict[str, list[list[str]]] = {}
            provides: dict[str, set[str]] = {}
            db_text = Path(str(db_cmd["stdoutPath"])).read_text(encoding="utf-8", errors="replace")
            for line in db_text.splitlines():
                parts = line.split("\t")
                if len(parts) < 6:
                    continue
                pkg, status_abbrev, ess, prov, pre_dep, dep = parts[:6]
                if not status_abbrev.startswith("ii"):
                    continue
                installed.add(pkg)
                if ess.strip().lower() == "yes":
                    essential_pkgs.add(pkg)
                for group in _parse_deb_pkg_groups(prov):
                    for virtual in group:
                        provides.setdefault(virtual, set()).add(pkg)
                pkg_deps[pkg] = _parse_deb_pkg_groups(pre_dep) + _parse_deb_pkg_groups(dep)
            queue: list[str] = []
            for group in declared_groups:
                for alt in group:
                    if alt in installed and alt not in closure_pkgs:
                        closure_pkgs.add(alt)
                        queue.append(alt)
                        break
            while queue:
                current = queue.pop(0)
                for group in pkg_deps.get(current, []):
                    for alt in group:
                        targets = [alt] if alt in installed else list(provides.get(alt, ()))
                        for target in targets:
                            if target in installed and target not in closure_pkgs:
                                closure_pkgs.add(target)
                                queue.append(target)

    owner_pkgs = sorted(set(owners.values()))
    uncovered_pkgs = sorted(set(owner_pkgs) - closure_pkgs) if dpkg_ok else []
    uncovered_non_essential = sorted(set(uncovered_pkgs) - essential_pkgs) if dpkg_ok else []

    key_lib_checks: dict[str, dict[str, Any]] = {}
    missing_key_libs: list[str] = []
    for prefix in KEY_RUNTIME_LIB_PREFIXES:
        matched = [item for item in resolved_libs if item["soname"].startswith(prefix)]
        if not matched:
            key_lib_checks[prefix] = {"linked": False, "covered": False, "soname": None, "package": None}
            missing_key_libs.append(prefix)
            continue
        first = matched[0]
        pkg = owners.get(first["path"])
        covered = bool(pkg and (pkg in closure_pkgs or pkg in essential_pkgs)) if dpkg_ok else False
        key_lib_checks[prefix] = {
            "linked": True,
            "covered": covered,
            "soname": first["soname"],
            "package": pkg,
        }
        if dpkg_ok and not covered:
            missing_key_libs.append(prefix)

    if not dpkg_available:
        audit_status = "Blocked"
        reason = "dpkg-query unavailable for transitive Depends coverage audit"
    elif (
        not_found
        or unexpected_external
        or not dpkg_ok
        or unowned_paths
        or uncovered_non_essential
        or missing_key_libs
        or not appindicator_declared
    ):
        audit_status = "Fail"
        reason = "ldd/Depends coverage audit found missing or uncovered runtime libraries"
    else:
        audit_status = "Pass"
        reason = (
            f"{len(resolved_libs)} linked .so libraries across {len(owner_pkgs)} packages "
            "are fully covered by DEBIAN/control Depends transitive closure."
        )

    audit = {
        "status": audit_status,
        "reason": reason,
        "lddExitCode": ldd_cmd.get("exitCode"),
        "interpreter": interpreter,
        "resolvedCount": len(resolved_libs),
        "ownerPackageCount": len(owner_pkgs),
        "declaredDependsRoots": sorted(declared_pkgs),
        "transitiveClosureCount": len(closure_pkgs),
        "notFound": not_found,
        "unexpectedExternal": unexpected_external,
        "unownedPaths": unowned_paths,
        "uncoveredPackages": uncovered_pkgs,
        "uncoveredNonEssentialPackages": uncovered_non_essential,
        "keyRuntimeLibs": key_lib_checks,
        "missingKeyLibs": missing_key_libs,
        "appindicatorDeclared": appindicator_declared,
        "dlopenOptionalPackages": ["libayatana-appindicator3-1 | libappindicator3-1"],
    }
    write_json(summary_path, audit)
    return audit, evidence


def build_and_verify_deb(
    root: Path,
    tool_paths: dict[str, Any],
    dpkg_deb: str,
    build_binary: Path,
    icon_path: Path,
    log_root: Path,
) -> tuple[dict[str, Any], list[str]]:
    machine = platform.machine().lower()
    deb_arch = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64"}.get(machine, machine)
    package_name = "gridyard-p0-b1-tauri-linux"
    version = "0.1.0"
    stage_dir = log_root / "deb-stage"
    extract_dir = log_root / "deb-extract"
    deb_path = root / "target" / "phase0" / "b1-packages" / f"{package_name}_{version}_{deb_arch}.deb"
    for target in (stage_dir, extract_dir):
        if target.exists():
            shutil.rmtree(target)
    deb_path.parent.mkdir(parents=True, exist_ok=True)
    if deb_path.exists():
        deb_path.unlink()

    debian_dir = stage_dir / "DEBIAN"
    bin_dir = stage_dir / "usr" / "bin"
    apps_dir = stage_dir / "usr" / "share" / "applications"
    icons_dir = stage_dir / "usr" / "share" / "icons" / "hicolor" / "32x32" / "apps"
    for directory in (stage_dir, debian_dir, stage_dir / "usr", bin_dir, stage_dir / "usr" / "share", apps_dir,
                      stage_dir / "usr" / "share" / "icons", stage_dir / "usr" / "share" / "icons" / "hicolor",
                      stage_dir / "usr" / "share" / "icons" / "hicolor" / "32x32", icons_dir):
        directory.mkdir(parents=True, exist_ok=True)
        os.chmod(directory, 0o755)

    staged_bin = bin_dir / package_name
    shutil.copyfile(build_binary, staged_bin)
    os.chmod(staged_bin, 0o755)

    desktop_content = (
        "[Desktop Entry]\n"
        "Type=Application\n"
        "Name=GridYard P0-B1 Linux Probe\n"
        "Comment=Phase 0 Tauri 2 validation probe\n"
        f"Exec=/usr/bin/{package_name}\n"
        f"Icon={package_name}\n"
        "Terminal=false\n"
        "Categories=Network;Utility;\n"
    )
    staged_desktop = apps_dir / f"{package_name}.desktop"
    staged_desktop.write_text(desktop_content, encoding="utf-8")
    os.chmod(staged_desktop, 0o644)

    staged_icon = icons_dir / f"{package_name}.png"
    shutil.copyfile(icon_path, staged_icon)
    os.chmod(staged_icon, 0o644)

    installed_kib = (staged_bin.stat().st_size + staged_desktop.stat().st_size + staged_icon.stat().st_size + 1023) // 1024
    control_content = (
        f"Package: {package_name}\n"
        f"Version: {version}\n"
        "Section: net\n"
        "Priority: optional\n"
        f"Architecture: {deb_arch}\n"
        f"Installed-Size: {installed_kib}\n"
        "Maintainer: GridYard-Next Phase 0 <phase0@gridyard.local>\n"
        f"Depends: {DEB_DEPENDS}\n"
        "Description: GridYard-Next Phase 0 Linux Tauri 2 desktop probe\n"
        " Unprivileged Phase 0 package for IME, tray, drag-and-drop, and RSS sampling.\n"
    )
    control_file = debian_dir / "control"
    control_file.write_text(control_content, encoding="utf-8")
    os.chmod(control_file, 0o644)

    env = command_env(root, tool_paths, desktop=False)
    build_cmd = run_command(
        label="deb-build",
        argv=[dpkg_deb, "--build", "--root-owner-group", str(stage_dir), str(deb_path)],
        cwd=root,
        env=env,
        log_root=log_root,
        timeout=120,
    )
    evidence = [str(Path(str(build_cmd["summaryPath"])).resolve())]
    if build_cmd.get("exitCode") != 0 or not deb_path.is_file():
        return {
            "status": "Fail",
            "path": str(deb_path.resolve()),
            "bytes": None,
            "sha256": None,
            "depends": DEB_DEPENDS,
            "infoVerified": False,
            "contentsVerified": False,
            "extractVerified": False,
            "lddAudit": None,
            "commands": {"build": build_cmd},
        }, evidence

    info_cmd = run_command(label="deb-info", argv=[dpkg_deb, "--info", str(deb_path)], cwd=root, env=env, log_root=log_root, timeout=30)
    contents_cmd = run_command(label="deb-contents", argv=[dpkg_deb, "--contents", str(deb_path)], cwd=root, env=env, log_root=log_root, timeout=30)
    extract_cmd = run_command(label="deb-extract", argv=[dpkg_deb, "-x", str(deb_path), str(extract_dir)], cwd=root, env=env, log_root=log_root, timeout=60)
    for cmd in (info_cmd, contents_cmd, extract_cmd):
        evidence.append(str(Path(str(cmd["summaryPath"])).resolve()))

    info_stdout = Path(str(info_cmd["stdoutPath"])).read_text(encoding="utf-8", errors="replace")
    contents_stdout = Path(str(contents_cmd["stdoutPath"])).read_text(encoding="utf-8", errors="replace")
    info_ok = (
        info_cmd.get("exitCode") == 0
        and f"Package: {package_name}" in info_stdout
        and "libwebkit2gtk-4.1-0" in info_stdout
        and "libgtk-3-0t64 | libgtk-3-0" in info_stdout
        and "libayatana-appindicator3-1 | libappindicator3-1" in info_stdout
    )
    contents_ok = (
        contents_cmd.get("exitCode") == 0
        and f"./usr/bin/{package_name}" in contents_stdout
        and f"./usr/share/applications/{package_name}.desktop" in contents_stdout
        and f"./usr/share/icons/hicolor/32x32/apps/{package_name}.png" in contents_stdout
    )
    binary_sha = sha256_file(build_binary)
    extracted_bin = extract_dir / "usr" / "bin" / package_name
    extracted_desktop = extract_dir / "usr" / "share" / "applications" / f"{package_name}.desktop"
    extracted_icon = extract_dir / "usr" / "share" / "icons" / "hicolor" / "32x32" / "apps" / f"{package_name}.png"
    extracted_match = extracted_bin.is_file() and sha256_file(extracted_bin) == binary_sha
    extract_ok = extract_cmd.get("exitCode") == 0 and extracted_match and extracted_desktop.is_file() and extracted_icon.is_file()
    ldd_audit, ldd_evidence = audit_deb_ldd(root, tool_paths, build_binary, DEB_DEPENDS, log_root)
    evidence.extend(ldd_evidence)
    ldd_ok = ldd_audit.get("status") == "Pass"
    overall_ok = info_ok and contents_ok and extract_ok and ldd_ok
    return {
        "status": "Pass" if overall_ok else "Fail",
        "path": str(deb_path.resolve()),
        "bytes": deb_path.stat().st_size,
        "sha256": sha256_file(deb_path),
        "architecture": deb_arch,
        "binarySha256": binary_sha,
        "extractedBinaryMatches": extracted_match,
        "depends": DEB_DEPENDS,
        "infoVerified": info_ok,
        "contentsVerified": contents_ok,
        "extractVerified": extract_ok,
        "lddAudit": ldd_audit,
        "commands": {
            "buildExit": build_cmd.get("exitCode"),
            "infoExit": info_cmd.get("exitCode"),
            "contentsExit": contents_cmd.get("exitCode"),
            "extractExit": extract_cmd.get("exitCode"),
            "lddExit": ldd_audit.get("lddExitCode"),
        },
    }, evidence


def read_smaps_rollup(pid_dir: Path) -> tuple[int | None, int | None]:
    """Read deduplicated Pss and SwapPss (KiB) from /proc/<pid>/smaps_rollup."""
    rollup_path = pid_dir / "smaps_rollup"
    try:
        text = rollup_path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None, None
    pss_kib: int | None = None
    swap_pss_kib: int | None = None
    for line in text.splitlines():
        if line.startswith("Pss:"):
            match = re.search(r"\d+", line)
            if match:
                pss_kib = int(match.group(0))
        elif line.startswith("SwapPss:"):
            match = re.search(r"\d+", line)
            if match:
                swap_pss_kib = int(match.group(0))
    return pss_kib, swap_pss_kib


def collect_process_tree(root_pid: int) -> list[dict[str, Any]]:
    entries: dict[int, dict[str, Any]] = {}
    children: dict[int, list[int]] = {}
    proc_root = Path("/proc")
    for candidate in proc_root.iterdir():
        if not candidate.name.isdigit():
            continue
        pid = int(candidate.name)
        try:
            text = (candidate / "status").read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        name = ""
        ppid = 0
        rss_kib = 0
        for line in text.splitlines():
            if line.startswith("Name:"):
                name = line.split(":", 1)[1].strip()
            elif line.startswith("PPid:"):
                match = re.search(r"\d+", line)
                ppid = int(match.group(0)) if match else 0
            elif line.startswith("VmRSS:"):
                match = re.search(r"\d+", line)
                rss_kib = int(match.group(0)) if match else 0
        entries[pid] = {"pid": pid, "ppid": ppid, "name": name, "vmRssKiB": rss_kib}
        children.setdefault(ppid, []).append(pid)
    if root_pid not in entries:
        return []
    tree: list[dict[str, Any]] = []
    queue = [root_pid]
    seen: set[int] = set()
    while queue:
        current = queue.pop(0)
        if current in seen:
            continue
        seen.add(current)
        if current in entries:
            tree.append(entries[current])
        queue.extend(sorted(children.get(current, [])))
    tree.sort(key=lambda item: item["pid"])
    for item in tree:
        pss_kib, swap_pss_kib = read_smaps_rollup(proc_root / str(item["pid"]))
        item["pssKiB"] = pss_kib
        item["swapPssKiB"] = swap_pss_kib
    return tree


def process_group_alive(pgid: int) -> bool:
    try:
        os.killpg(pgid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _child_subreaper(value: int | None = None) -> int | None:
    if sys.platform != "linux":
        return None
    libc = ctypes.CDLL(None, use_errno=True)
    previous = ctypes.c_int()
    if libc.prctl(37, ctypes.byref(previous), 0, 0, 0) != 0:
        return None
    if value is not None and libc.prctl(36, value, 0, 0, 0) != 0:
        return None
    return previous.value


def _reap_children(proc: subprocess.Popen[bytes], current_exit: int | None) -> int | None:
    while True:
        try:
            pid, status = os.waitpid(-1, os.WNOHANG)
        except ChildProcessError:
            return current_exit
        if pid == 0:
            return current_exit
        if pid == proc.pid:
            code = os.waitstatus_to_exitcode(status)
            proc.returncode = code
            current_exit = code


def sample_x11_runtime(
    root: Path,
    tool_paths: dict[str, Any],
    build_binary: Path,
    log_root: Path,
    *,
    timeout_sec: float = 10.0,
    settle_sec: float = 2.0,
    extra_env: dict[str, str] | None = None,
    sample_name: str = "runtime-sample",
    mode: str = "default",
) -> tuple[dict[str, Any], list[str]]:
    sample_dir = log_root / sample_name
    sample_dir.mkdir(parents=True, exist_ok=True)
    stdout_path = sample_dir / "runtime.stdout.log"
    stderr_path = sample_dir / "runtime.stderr.log"
    summary_path = sample_dir / f"{sample_name}.json"
    env = command_env(root, tool_paths, desktop=True)
    if extra_env:
        env.update(extra_env)
    marker = b"P0-B1 UI log host-status:"
    cold_event = threading.Event()
    cold_time: list[float | None] = [None]
    started = time.monotonic()
    cold_start_ms: float | None = None
    idle_rss_mib: float | None = None
    idle_pss_mib: float | None = None
    total_kib = 0
    total_pss_kib: int | None = None
    total_swap_pss_kib: int | None = None
    pss_complete = False
    pss_readable = 0
    tree: list[dict[str, Any]] = []
    reason = ""
    exit_code: int | None = None
    group_alive_after = False
    orphan_pids: list[int] = []
    status = "NotRun"

    def drain_stderr(pipe: Any, sink: Any) -> None:
        while True:
            chunk = pipe.readline()
            if not chunk:
                break
            sink.write(chunk)
            sink.flush()
            if marker in chunk and not cold_event.is_set():
                cold_time[0] = time.monotonic()
                cold_event.set()

    proc: subprocess.Popen[bytes] | None = None
    reader: threading.Thread | None = None
    old_subreaper = _child_subreaper(1)
    try:
        with stdout_path.open("wb") as out_log, stderr_path.open("wb") as err_log:
            proc = subprocess.Popen(
                [str(build_binary)],
                cwd=root,
                env=env,
                stdout=out_log,
                stderr=subprocess.PIPE,
                start_new_session=True,
            )
            reader = threading.Thread(target=drain_stderr, args=(proc.stderr, err_log), daemon=True)
            reader.start()
            deadline = started + timeout_sec
            while time.monotonic() < deadline:
                if cold_event.wait(timeout=0.05):
                    break
                if proc.poll() is not None:
                    break
            if cold_event.is_set() and cold_time[0] is not None:
                cold_start_ms = round((cold_time[0] - started) * 1000.0, 3)
                settle_deadline = time.monotonic() + settle_sec
                early_exit = False
                while time.monotonic() < settle_deadline:
                    if proc.poll() is not None:
                        early_exit = True
                        break
                    time.sleep(0.1)
                if not early_exit and proc.poll() is None:
                    tree = collect_process_tree(proc.pid)
                    total_kib = sum(int(item["vmRssKiB"]) for item in tree)
                    pss_values = [int(item["pssKiB"]) for item in tree if item.get("pssKiB") is not None]
                    swap_pss_values = [int(item["swapPssKiB"]) for item in tree if item.get("swapPssKiB") is not None]
                    pss_readable = len(pss_values)
                    pss_complete = bool(tree) and pss_readable == len(tree)
                    if pss_values:
                        total_pss_kib = sum(pss_values)
                        if total_pss_kib > 0:
                            idle_pss_mib = round(total_pss_kib / 1024.0, 3)
                    if swap_pss_values:
                        total_swap_pss_kib = sum(swap_pss_values)
                    if tree and total_kib > 0:
                        idle_rss_mib = round(total_kib / 1024.0, 3)
                    else:
                        reason = "进程树 VmRSS 采样为空"
                else:
                    reason = f"进程在稳定等待 {settle_sec}s 期间提前退出 (rc={proc.poll()})"
            elif proc.poll() is not None:
                reason = f"进程在输出 host-status 前退出 (rc={proc.poll()})"
            else:
                reason = f"在 {timeout_sec}s 内未观测到 P0-B1 UI log host-status:"

            pgid = proc.pid
            exit_code = proc.poll()
            if exit_code is None or process_group_alive(pgid):
                try:
                    os.killpg(pgid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                term_deadline = time.monotonic() + 3.0
                while time.monotonic() < term_deadline:
                    exit_code = _reap_children(proc, exit_code)
                    if exit_code is not None and not process_group_alive(pgid):
                        break
                    time.sleep(0.05)
            if exit_code is None or process_group_alive(pgid):
                try:
                    os.killpg(pgid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                kill_deadline = time.monotonic() + 2.0
                while time.monotonic() < kill_deadline:
                    exit_code = _reap_children(proc, exit_code)
                    if exit_code is not None and not process_group_alive(pgid):
                        break
                    time.sleep(0.05)
            exit_code = _reap_children(proc, exit_code)
            if exit_code is None:
                try:
                    exit_code = proc.wait(timeout=2.0)
                except subprocess.TimeoutExpired:
                    exit_code = proc.poll()
                exit_code = _reap_children(proc, exit_code)
            if reader is not None:
                reader.join(timeout=2.0)
            exit_code = _reap_children(proc, exit_code)
            group_alive_after = process_group_alive(pgid)
            orphan_pids = [int(item["pid"]) for item in collect_process_tree(pgid)]
    except OSError as error:
        reason = f"{type(error).__name__}: {error}"
    finally:
        if proc is not None and proc.stderr is not None:
            proc.stderr.close()
        if old_subreaper is not None:
            _child_subreaper(old_subreaper)

    acl_errors: list[str] = []
    if stderr_path.is_file():
        for line in stderr_path.read_text(encoding="utf-8", errors="replace").splitlines():
            if "not allowed by ACL" in line:
                acl_errors.append(line.strip())

    if acl_errors:
        status = "Fail"
        reason = f"运行时出现 Tauri ACL 拒绝 ({len(acl_errors)} 条): {acl_errors[0]}"
    elif cold_start_ms is not None and idle_rss_mib is not None and not group_alive_after and not orphan_pids:
        status = "Pass"
        reason = f"已从 X11 会话采集冷启耗时与 {len(tree)} 个进程的总 VmRSS，退出后进程组无残留。"
    elif not reason:
        reason = f"退出后仍存在进程残留: groupAlive={group_alive_after}, orphans={orphan_pids}"

    sample = {
        "status": status,
        "mode": mode,
        "extraEnv": dict(extra_env or {}),
        "reason": reason,
        "coldStartMs": cold_start_ms,
        "idleRssMiB": idle_rss_mib,
        "totalVmRssKiB": total_kib if idle_rss_mib is not None else None,
        "idlePssMiB": idle_pss_mib,
        "totalPssKiB": total_pss_kib,
        "totalSwapPssKiB": total_swap_pss_kib,
        "pssComplete": pss_complete,
        "pssReadableProcesses": pss_readable,
        "pssProcessCount": len(tree),
        "settleSeconds": settle_sec,
        "timeoutSeconds": timeout_sec,
        "processes": tree,
        "aclErrors": acl_errors,
        "exitCode": exit_code,
        "processGroupAliveAfterStop": group_alive_after,
        "orphanPidsAfterStop": orphan_pids,
        "stdoutPath": str(stdout_path.resolve()),
        "stderrPath": str(stderr_path.resolve()),
    }
    write_json(summary_path, sample)
    return sample, [str(summary_path.resolve())]


def _diff_metric(after: float | None, before: float | None) -> float | None:
    if after is None or before is None:
        return None
    return round(after - before, 3)


def build_renderer_comparison(default_sample: dict[str, Any], dmabuf_sample: dict[str, Any]) -> dict[str, Any]:
    def_rss = default_sample.get("idleRssMiB")
    def_pss = default_sample.get("idlePssMiB")
    dis_rss = dmabuf_sample.get("idleRssMiB")
    dis_pss = dmabuf_sample.get("idlePssMiB")
    dedup_savings = None
    if isinstance(def_rss, (int, float)) and isinstance(def_pss, (int, float)) and def_rss > 0:
        dedup_savings = round((def_rss - def_pss) / def_rss, 4)
    return {
        "defaultStatus": default_sample.get("status"),
        "dmabufDisabledStatus": dmabuf_sample.get("status"),
        "defaultColdStartMs": default_sample.get("coldStartMs"),
        "dmabufDisabledColdStartMs": dmabuf_sample.get("coldStartMs"),
        "coldStartDeltaMs": _diff_metric(dmabuf_sample.get("coldStartMs"), default_sample.get("coldStartMs")),
        "defaultIdleRssMiB": def_rss,
        "dmabufDisabledIdleRssMiB": dis_rss,
        "idleRssDeltaMiB": _diff_metric(dis_rss, def_rss),
        "defaultIdlePssMiB": def_pss,
        "dmabufDisabledIdlePssMiB": dis_pss,
        "idlePssDeltaMiB": _diff_metric(dis_pss, def_pss),
        "defaultPssVsRssDeltaMiB": _diff_metric(def_pss, def_rss),
        "defaultPssDedupSavingsRatio": dedup_savings,
    }


def default_manual_checks(build_status: str, deb_ready: bool = False) -> list[dict[str, Any]]:
    pkg_reason = (
        "发行二进制构建状态为 %s；已生成并校验 deb（缺 rpm/AppImage），尚未在无开发环境干净机实测启动。" % build_status
        if deb_ready
        else "发行二进制构建状态为 %s；当前未生成 deb/rpm/AppImage，未有无开发环境干净机。" % build_status
    )
    return [
        {
            "id": "L-IME-01-X11-fcitx5",
            "status": "NotRun",
            "reason": "发行二进制构建状态为 %s；需要人工在 X11 窗口肉眼验证候选窗与 Enter 行为。" % build_status,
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
            "reason": pkg_reason,
            "steps": "在无 Rust/Node/WebKitGTK 开发环境的 Linux 机安装 deb/rpm，并运行 AppImage；记录首次启动、冷启 ms、空闲 RSS MiB。",
        },
    ]


def load_manual_checks(
    build_status: str,
    report_path: Path | None,
    deb_ready: bool = False,
) -> tuple[list[dict[str, Any]], dict[str, Any] | None, float | None, float | None, str | None]:
    defaults = default_manual_checks(build_status, deb_ready=deb_ready)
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

    deb_result: dict[str, Any] | None = None
    deb_evidence: list[str] = []
    if binary_ready and package_tools.get("dpkg-deb"):
        deb_result, deb_evidence = build_and_verify_deb(
            root,
            tool_paths,
            str(package_tools["dpkg-deb"]),
            build_binary,
            prototype / "src-tauri" / "icons" / "icon.png",
            run_dir,
        )

    runtime_evidence: list[str] = []
    dmabuf_sample: dict[str, Any] | None = None
    if binary_ready and host_inventory["x11"] and x11_probe.get("exitCode") == 0:
        runtime_sample, runtime_evidence = sample_x11_runtime(root, tool_paths, build_binary, run_dir)
        dmabuf_sample, dmabuf_evidence = sample_x11_runtime(
            root,
            tool_paths,
            build_binary,
            run_dir,
            extra_env={"WEBKIT_DISABLE_DMABUF_RENDERER": "1"},
            sample_name="runtime-sample-dmabuf-disabled",
            mode="dmabuf-disabled",
        )
        runtime_sample["dmabufDisabledSample"] = dmabuf_sample
        runtime_sample["rendererComparison"] = build_renderer_comparison(runtime_sample, dmabuf_sample)
        write_json(run_dir / "runtime-sample" / "runtime-sample.json", runtime_sample)
        runtime_evidence.extend(dmabuf_evidence)
    else:
        skip_reason = "二进制未就绪" if not binary_ready else (
            "DISPLAY 不存在" if not host_inventory["x11"] else f"x11_probe exitCode={x11_probe.get('exitCode')}"
        )
        runtime_sample = {
            "status": "NotRun",
            "mode": "default",
            "reason": skip_reason,
            "coldStartMs": None,
            "idleRssMiB": None,
            "totalVmRssKiB": None,
            "idlePssMiB": None,
            "totalPssKiB": None,
            "totalSwapPssKiB": None,
            "pssComplete": False,
            "processes": [],
            "dmabufDisabledSample": None,
            "rendererComparison": None,
        }

    report_candidate = manual_report if manual_report is not None else (prototype / "manual-verification.json")
    manual, manual_meta, cold_start_ms, idle_rss_mib, report_error = load_manual_checks(
        cargo_status,
        report_candidate if (manual_report is not None or report_candidate.is_file()) else None,
        deb_ready=(deb_result is not None and deb_result.get("status") == "Pass"),
    )
    if cold_start_ms is None and runtime_sample.get("status") == "Pass":
        cold_start_ms = runtime_sample.get("coldStartMs")
    if idle_rss_mib is None and runtime_sample.get("status") == "Pass":
        idle_rss_mib = runtime_sample.get("idleRssMiB")

    automatic_failures: list[str] = []
    if contract["status"] != "Pass":
        automatic_failures.append("prototype static contract")
    if typecheck_status == "Fail":
        automatic_failures.append("TypeScript strict typecheck")
    if git_integrity["status"] != "Pass":
        automatic_failures.append("HEAD/branch integrity")
    if deb_result is not None and deb_result.get("status") != "Pass":
        automatic_failures.append("deb package assembly/verification")
    if runtime_sample.get("status") == "Fail":
        automatic_failures.append("X11 runtime ACL/execution check")
    if dmabuf_sample is not None and dmabuf_sample.get("status") == "Fail":
        automatic_failures.append("X11 DMABUF-disabled runtime ACL/execution check")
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
        *deb_evidence,
        *runtime_evidence,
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
            "idlePssMiB": runtime_sample.get("idlePssMiB"),
            "runtimeSample": runtime_sample,
            "packages": {
                "deb": deb_result,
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
