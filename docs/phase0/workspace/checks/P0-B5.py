#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-B5 LIC-01 preparation and license-scan checker.

The checker is deliberately independent of run_gate.py.  It records the current
repository identity at entry and exit, inventories the frozen Phase 0 manifests,
and runs only tools that are already registered or isolated in the new repository.
It does not choose attempt IDs. Direct checks may use target/phase0; the
pre-created gate directory under docs/phase0/results is also accepted for the
formal gate contract.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import stat
import subprocess
import sys
import time
import tomllib
from typing import Any


ITEM = "P0-B5"
ROOT = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next")
WORKSPACE = ROOT / "docs/phase0/workspace"
BASELINE = WORKSPACE / "prototypes/b5-license-baseline"
DENY_CONFIG = BASELINE / "deny.toml"
NOTICE_TEMPLATE = BASELINE / "third-party-notices-template.md"
OFFLINE_GUIDE = BASELINE / "offline-install-guide.md"
GIT = Path("/usr/bin/git")
CARGO = Path("/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo")
CARGO_PROTOTYPES = (
    ("m1-rpk-yamux", WORKSPACE / "prototypes/m1-rpk-yamux"),
    ("m2-fs-atomic", WORKSPACE / "prototypes/m2-fs-atomic"),
    ("m3a-https", WORKSPACE / "prototypes/m3a-https"),
    ("m3b-resume", WORKSPACE / "prototypes/m3b-resume"),
    ("b1-tauri-linux", WORKSPACE / "prototypes/b1-tauri-linux/src-tauri"),
    ("p0-a-net-probe", WORKSPACE / "prototypes/p0-a-net-probe"),
    ("m4-proto-v2-state-machine", WORKSPACE / "prototypes/m4-proto-v2-state-machine"),
    ("m5-peer-relay-e2e", WORKSPACE / "prototypes/m5-peer-relay-e2e"),
    ("m6-trust-pins-and-storage-resilience", WORKSPACE / "prototypes/m6-trust-pins-and-storage-resilience"),
    ("m8-five-tier-conn-engine", WORKSPACE / "prototypes/m8-five-tier-conn-engine"),
)
FRONTEND = WORKSPACE / "frontend"
KNOWN_NPM_SCANNER_NAMES = (
    "license-checker",
    "npm-license-crawler",
    "oss-attribution-builder",
    "third-party-license-file",
)


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.tmp")
    data = (json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode()
    with temporary.open("wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, path)


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.tmp")
    with temporary.open("w", encoding="utf-8", newline="") as stream:
        stream.write(text)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, path)


def inside_root(path: Path, root: Path) -> bool:
    try:
        return path.resolve().is_relative_to(root.resolve())
    except OSError:
        return False


def validate_output_dir(root: Path, output_dir: Path) -> Path:
    root = root.resolve(strict=True)
    requested = Path(output_dir)
    if requested.is_symlink():
        raise ValueError(f"输出目录不得是符号链接：{requested}")
    output_dir = requested.resolve()
    allowed_bases = (
        (root / "target/phase0").resolve(strict=True),
        (root / "docs/phase0/results").resolve(strict=True),
    )
    if root != ROOT:
        raise ValueError(f"只允许授权新仓绝对 root：{root}")
    matched_base = next(
        (base for base in allowed_bases if inside_root(output_dir, base) and output_dir != base),
        None,
    )
    if matched_base is None:
        allowed = " 或 ".join(str(base) for base in allowed_bases)
        raise ValueError(f"输出目录必须是允许收据域下的专用子目录（{allowed}）：{output_dir}")
    results_base = allowed_bases[1]
    if matched_base == results_base and not output_dir.is_dir():
        raise ValueError(f"正式 results 输出目录必须由 gate 预先创建：{output_dir}")
    if matched_base != results_base:
        output_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
    info = output_dir.stat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid():
        raise ValueError(f"输出目录必须是本用户拥有的目录：{output_dir}")
    if info.st_mode & 0o077:
        output_dir.chmod(0o700)
    return output_dir


def run_capture(
    argv: list[str],
    *,
    cwd: Path,
    env: dict[str, str] | None = None,
    timeout: int = 120,
) -> dict[str, Any]:
    started = datetime.now(timezone.utc).isoformat()
    clock = time.monotonic()
    try:
        completed = subprocess.run(
            argv,
            cwd=cwd,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
            timeout=timeout,
        )
        return {
            "argv": argv,
            "cwd": str(cwd),
            "startedAt": started,
            "endedAt": datetime.now(timezone.utc).isoformat(),
            "durationSeconds": round(time.monotonic() - clock, 6),
            "exitCode": completed.returncode,
            "launchError": None,
            "stdout": completed.stdout.decode("utf-8", errors="replace"),
            "stderr": completed.stderr.decode("utf-8", errors="replace"),
        }
    except subprocess.TimeoutExpired as error:
        stdout = error.stdout or b""
        stderr = error.stderr or b""
        if isinstance(stdout, str):
            stdout = stdout.encode()
        if isinstance(stderr, str):
            stderr = stderr.encode()
        return {
            "argv": argv,
            "cwd": str(cwd),
            "startedAt": started,
            "endedAt": datetime.now(timezone.utc).isoformat(),
            "durationSeconds": round(time.monotonic() - clock, 6),
            "exitCode": None,
            "launchError": f"TimeoutExpired after {timeout}s",
            "stdout": stdout.decode("utf-8", errors="replace"),
            "stderr": stderr.decode("utf-8", errors="replace"),
        }
    except OSError as error:
        return {
            "argv": argv,
            "cwd": str(cwd),
            "startedAt": started,
            "endedAt": datetime.now(timezone.utc).isoformat(),
            "durationSeconds": round(time.monotonic() - clock, 6),
            "exitCode": None,
            "launchError": f"{type(error).__name__}: {error}",
            "stdout": "",
            "stderr": "",
        }


def git_snapshot(root: Path) -> dict[str, Any]:
    """Read only HEAD and branch; do not inspect or change the index/worktree."""
    snapshot: dict[str, Any] = {}
    for label, args in (
        ("head", ["rev-parse", "HEAD"]),
        ("branch", ["branch", "--show-current"]),
    ):
        record = run_capture([str(GIT), "--no-optional-locks", "-C", str(root), *args], cwd=root)
        snapshot[label] = {
            "command": record["argv"],
            "exitCode": record["exitCode"],
            "stdout": record["stdout"],
            "stderr": record["stderr"],
            "value": record["stdout"].strip() if record["exitCode"] == 0 else None,
        }
    snapshot["head"] = snapshot["head"]["value"]
    snapshot["branch"] = snapshot["branch"]["value"]
    return snapshot


def load_tool_paths() -> dict[str, Any]:
    path = WORKSPACE / "tools/tool-paths.json"
    value = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(value, dict):
        raise ValueError("tool-paths.json 顶层必须为 object")
    return value


def executable_record(configured: Any, *, label: str) -> dict[str, Any]:
    if configured is None:
        return {
            "label": label,
            "configuredPath": None,
            "path": None,
            "available": False,
            "reason": "no registered path",
        }
    if not isinstance(configured, str) or not configured:
        return {
            "label": label,
            "configuredPath": configured,
            "path": None,
            "available": False,
            "reason": "registered path is not a non-empty string",
        }
    path = Path(configured)
    try:
        resolved = path.resolve(strict=True)
    except OSError as error:
        return {
            "label": label,
            "configuredPath": configured,
            "path": None,
            "available": False,
            "reason": f"registered path cannot be resolved: {type(error).__name__}: {error}",
        }
    if not resolved.is_file() or not os.access(resolved, os.X_OK):
        return {
            "label": label,
            "configuredPath": configured,
            "path": str(resolved),
            "available": False,
            "reason": "registered path is not an executable regular file",
        }
    return {
        "label": label,
        "configuredPath": configured,
        "path": str(resolved),
        "available": True,
        "reason": None,
    }


def isolated_environment(root: Path) -> dict[str, str]:
    phase0 = root / "target/phase0"
    rust_bin = CARGO.parent
    node = Path("/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node")
    npm = Path("/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/npm")
    path_entries = [
        str(phase0 / "tools/bin"),
        str(rust_bin),
        str(phase0 / "tool-installs/typescript/node_modules/.bin"),
        str(node.parent),
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ]
    environment = {
        "HOME": str(phase0 / "home"),
        "CARGO_HOME": str(phase0 / "cargo-home"),
        "RUSTUP_HOME": str(phase0 / "rustup-home"),
        "CARGO_TARGET_DIR": str(phase0 / "cargo-target"),
        "TMPDIR": str(phase0 / "tmp"),
        "XDG_CACHE_HOME": str(phase0 / "xdg-cache"),
        "XDG_CONFIG_HOME": str(phase0 / "xdg-config"),
        "XDG_DATA_HOME": str(phase0 / "xdg-data"),
        "NODE_COMPILE_CACHE": str(phase0 / "node-compile-cache"),
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "TZ": "UTC",
        "CARGO_BUILD_JOBS": "1",
        "RUSTUP_NO_UPDATE_CHECK": "1",
        "DO_NOT_TRACK": "1",
        "CARGO_NET_OFFLINE": "true",
        "npm_config_audit": "false",
        "npm_config_fund": "false",
        "npm_config_update_notifier": "false",
        "npm_config_registry": "https://registry.npmjs.org/",
        "npm_config_cache": str(phase0 / "npm-cache"),
        "npm_config_userconfig": str(phase0 / "npm-config/user.npmrc"),
        "npm_config_globalconfig": str(phase0 / "npm-config/global.npmrc"),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONNOUSERSITE": "1",
        "PATH": os.pathsep.join(path_entries),
        "RUSTC": str(rust_bin / "rustc"),
        "RUSTDOC": str(rust_bin / "rustdoc"),
    }
    # Preserve only the proxy and display/session names needed by the existing
    # Phase 0 policy. Values are never included in evidence files.
    for key in (
        "http_proxy", "https_proxy", "all_proxy", "no_proxy",
        "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY",
        "DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS",
        "XAUTHORITY", "QT_IM_MODULE", "GTK_IM_MODULE", "XMODIFIERS",
    ):
        if key in os.environ:
            environment[key] = os.environ[key]
    if not node.is_file() or not npm.is_file():
        # npm version probing will report the exact missing path; do not silently
        # substitute a shell-resolved executable.
        pass
    return environment


def tool_version(path: str | None, *, cwd: Path, env: dict[str, str], args: list[str]) -> dict[str, Any]:
    if path is None:
        return {"attempted": False, "argv": None, "exitCode": None, "stdout": "", "stderr": "", "launchError": None}
    record = run_capture([path, *args], cwd=cwd, env=env, timeout=30)
    return {
        "attempted": True,
        "argv": record["argv"],
        "exitCode": record["exitCode"],
        "stdout": record["stdout"],
        "stderr": record["stderr"],
        "launchError": record["launchError"],
    }


def cache_summary(root: Path) -> dict[str, Any]:
    phase0 = root / "target/phase0"
    names = ("cargo-home", "npm-cache", "tool-installs", "downloads")
    result: dict[str, Any] = {}
    for name in names:
        path = phase0 / name
        files = 0
        directories = 0
        bytes_total = 0
        symlinks = 0
        if path.exists() and not path.is_symlink():
            for current, dirs, names_in_dir in os.walk(path, followlinks=False):
                current_path = Path(current)
                directories += len(dirs)
                for directory in list(dirs):
                    if (current_path / directory).is_symlink():
                        symlinks += 1
                for filename in names_in_dir:
                    candidate = current_path / filename
                    if candidate.is_symlink():
                        symlinks += 1
                        continue
                    try:
                        files += 1
                        bytes_total += candidate.stat().st_size
                    except OSError:
                        pass
        result[name] = {
            "path": str(path),
            "exists": path.exists(),
            "isSymlink": path.is_symlink(),
            "fileCount": files,
            "directoryCount": directories,
            "byteCount": bytes_total,
            "symlinkCount": symlinks,
        }
    return result


def cargo_lock_packages(lock_path: Path) -> list[dict[str, Any]]:
    data = tomllib.loads(lock_path.read_text(encoding="utf-8"))
    packages = data.get("package", [])
    if not isinstance(packages, list):
        raise ValueError(f"Cargo.lock package 表不是数组：{lock_path}")
    result = []
    for package in packages:
        if not isinstance(package, dict):
            raise ValueError(f"Cargo.lock 包记录不是 object：{lock_path}")
        result.append({
            "name": package.get("name"),
            "version": package.get("version"),
            "source": package.get("source", "path/local"),
            "checksumPresent": isinstance(package.get("checksum"), str),
            "dependencyCount": len(package.get("dependencies", [])) if isinstance(package.get("dependencies", []), list) else None,
        })
    return result


def dependency_declarations(path: Path) -> dict[tuple[str, str], dict[str, Any]]:
    value = json.loads(path.read_text(encoding="utf-8"))
    records: list[Any] = []
    if isinstance(value.get("dependencies"), list):
        records = value["dependencies"]
    elif isinstance(value.get("cargoGraph"), dict) and isinstance(value["cargoGraph"].get("packages"), list):
        records = value["cargoGraph"]["packages"]
    elif isinstance(value.get("cargoGraph"), dict) and isinstance(value["cargoGraph"].get("registryPackages"), list):
        records = value["cargoGraph"]["registryPackages"]
    elif isinstance(value.get("packages"), list):
        records = value["packages"]
    declarations: dict[tuple[str, str], dict[str, Any]] = {}
    for record in records:
        if not isinstance(record, dict):
            continue
        name = record.get("name")
        version = record.get("version")
        if isinstance(name, str) and isinstance(version, str):
            declarations[(name, version)] = {
                "declaredLicense": record.get("licenseSpdxDeclared", record.get("license")),
                "relationship": record.get("relationship", record.get("role")),
                "linuxX8664Reachable": record.get("linuxX8664Reachable"),
                "source": record.get("source"),
            }
    return declarations


def cargo_inventory(root: Path) -> tuple[list[dict[str, Any]], list[str]]:
    projects: list[dict[str, Any]] = []
    pending: list[str] = []
    for project_id, directory in CARGO_PROTOTYPES:
        manifest = directory / "Cargo.toml"
        lock = directory / "Cargo.lock"
        dependencies = directory / "DEPENDENCIES.json"
        project: dict[str, Any] = {
            "id": project_id,
            "directory": str(directory),
            "manifest": str(manifest),
            "lockfile": str(lock),
            "dependenciesInventory": str(dependencies),
            "manifestExists": manifest.is_file(),
            "lockfileExists": lock.is_file(),
            "dependenciesInventoryExists": dependencies.is_file(),
            "manifestSha256": digest(manifest) if manifest.is_file() else None,
            "lockSha256": digest(lock) if lock.is_file() else None,
            "dependencyInventorySha256": digest(dependencies) if dependencies.is_file() else None,
            "packages": [],
            "pendingLicenseTargets": [],
        }
        if not manifest.is_file() or not lock.is_file():
            pending.append(f"{project_id}: Cargo.toml and Cargo.lock are required for a real cargo-deny scan")
        if not dependencies.is_file():
            pending.append(f"{project_id}: DEPENDENCIES.json is absent; declared-license cross-check is incomplete")
        if lock.is_file():
            packages = cargo_lock_packages(lock)
            declarations = dependency_declarations(dependencies) if dependencies.is_file() else {}
            for package in packages:
                key = (package["name"], package["version"])
                declaration = declarations.get(key, {})
                package_record = {
                    **package,
                    "declaredLicense": declaration.get("declaredLicense"),
                    "declaredRelationship": declaration.get("relationship"),
                    "linuxX8664Reachable": declaration.get("linuxX8664Reachable"),
                    "declarationSource": str(dependencies) if key in declarations else None,
                    "scanState": "Pending: cargo-deny not yet executed for this target",
                }
                project["packages"].append(package_record)
                project["pendingLicenseTargets"].append({
                    "ecosystem": "cargo",
                    "project": project_id,
                    "name": package["name"],
                    "version": package["version"],
                    "source": package["source"],
                    "declaredLicense": package_record["declaredLicense"],
                    "licenseEvidence": str(dependencies) if key in declarations else None,
                    "state": "Pending",
                })
                pending.append(f"cargo:{project_id}:{package['name']}@{package['version']}")
        projects.append(project)
    return projects, pending


def npm_inventory(root: Path) -> tuple[list[dict[str, Any]], list[str]]:
    package_json = FRONTEND / "package.json"
    package_lock = FRONTEND / "package-lock.json"
    value = json.loads(package_json.read_text(encoding="utf-8")) if package_json.is_file() else {}
    dependencies = value.get("dependencies", {}) if isinstance(value, dict) else {}
    dev_dependencies = value.get("devDependencies", {}) if isinstance(value, dict) else {}
    if not isinstance(dependencies, dict):
        dependencies = {}
    if not isinstance(dev_dependencies, dict):
        dev_dependencies = {}
    targets = []
    for section, records in (("dependencies", dependencies), ("devDependencies", dev_dependencies)):
        for name, version in sorted(records.items()):
            targets.append({
                "ecosystem": "npm",
                "project": "frontend",
                "name": name,
                "requestedVersion": version,
                "source": "package.json",
                "state": "Pending",
            })
    if not targets:
        targets.append({
            "ecosystem": "npm",
            "project": "frontend",
            "name": "<no declared dependency>",
            "requestedVersion": None,
            "source": "package.json",
            "state": "Pending: scanner still required by LIC-01",
        })
    project = {
        "id": "frontend",
        "directory": str(FRONTEND),
        "packageJson": str(package_json),
        "packageLock": str(package_lock),
        "packageJsonExists": package_json.is_file(),
        "packageLockExists": package_lock.is_file(),
        "packageJsonSha256": digest(package_json) if package_json.is_file() else None,
        "packageLockSha256": digest(package_lock) if package_lock.is_file() else None,
        "declaredDependencyCount": len(dependencies) + len(dev_dependencies),
        "dependencies": targets,
        "scanState": "Pending: npm license scanner not yet executed",
    }
    missing = []
    if not package_json.is_file():
        missing.append("frontend: package.json is absent")
    if not package_lock.is_file():
        missing.append("frontend: package-lock.json is absent; no locked npm closure is available")
    return [project], missing + [
        f"npm:frontend:{target['name']}@{target.get('requestedVersion')}" for target in targets
    ]


def scanner_candidates(root: Path) -> list[str]:
    bin_dir = root / "target/phase0/tools/bin"
    found = []
    for name in KNOWN_NPM_SCANNER_NAMES:
        path = bin_dir / name
        if path.is_file() and os.access(path, os.X_OK):
            found.append(str(path.resolve()))
    return found


def cargo_deny_fallback(root: Path, configured: dict[str, Any]) -> dict[str, Any]:
    """Discover only the isolated cargo-deny fallback permitted by LIC-01."""
    if configured["available"]:
        return configured
    candidate = root / "target/phase0/tools/bin/cargo-deny"
    if not candidate.is_file() or not os.access(candidate, os.X_OK):
        return configured
    discovered = executable_record(str(candidate), label="cargo-deny")
    if not discovered["available"]:
        return configured
    discovered["configuredPath"] = configured["configuredPath"]
    discovered["discoveredFrom"] = "target/phase0/tools/bin"
    return discovered


def scanner_command(path: str, *, output_dir: Path) -> list[str]:
    name = Path(path).name
    if name == "license-checker":
        return [path, "--json", "--start", str(FRONTEND)]
    if name == "npm-license-crawler":
        return [path, "--start", str(FRONTEND), "--json", str(output_dir / "npm-license-report.json")]
    if name == "oss-attribution-builder":
        return [path, "--input", str(FRONTEND), "--output", str(output_dir / "npm-license-report.json")]
    return [path, "--json", str(output_dir / "npm-license-report.json")]


def save_command_record(output_dir: Path, label: str, record: dict[str, Any]) -> dict[str, Any]:
    stdout_path = output_dir / f"{label}.stdout.log"
    stderr_path = output_dir / f"{label}.stderr.log"
    write_text(stdout_path, record.get("stdout", ""))
    write_text(stderr_path, record.get("stderr", ""))
    saved = {key: value for key, value in record.items() if key not in ("stdout", "stderr")}
    saved["stdoutPath"] = str(stdout_path)
    saved["stderrPath"] = str(stderr_path)
    return saved


def cargo_denied_licenses(record: dict[str, Any]) -> list[dict[str, str]]:
    """Extract rejected crate/license facts from cargo-deny's error blocks."""
    stdout = record.get("stdout", "")
    stderr = record.get("stderr", "")
    if not stdout and record.get("stdoutPath"):
        stdout = Path(record["stdoutPath"]).read_text(encoding="utf-8")
    if not stderr and record.get("stderrPath"):
        stderr = Path(record["stderrPath"]).read_text(encoding="utf-8")
    text = f"{stdout}\n{stderr}"
    rejected: list[dict[str, str]] = []
    blocks = re.split(r"(?=^error\[)", text, flags=re.MULTILINE)
    for block in blocks:
        if not block.startswith("error[rejected]:"):
            continue
        license_match = re.search(r'license = "([^"]+)"', block)
        package_match = re.search(
            r"^\s*[├└] ([A-Za-z0-9_.+-]+) v([0-9][^ ]*)\s*$",
            block,
            flags=re.MULTILINE,
        )
        if license_match and package_match:
            item = {
                "name": package_match.group(1),
                "version": package_match.group(2),
                "license": license_match.group(1),
            }
            if item not in rejected:
                rejected.append(item)
    return rejected


def scan_state_for_records(records: list[dict[str, Any]]) -> str:
    if not records:
        return "Blocked"
    if any(record.get("launchError") for record in records):
        return "Blocked"
    if any(record.get("exitCode") != 0 for record in records):
        return "Fail"
    return "Pass"


def cargo_scan_state_for_records(records: list[dict[str, Any]]) -> tuple[str, list[dict[str, str]]]:
    if not records:
        return "Blocked", []
    if any(record.get("launchError") for record in records):
        return "Blocked", []
    pending = [
        item
        for record in records
        for item in cargo_denied_licenses(record)
        if item["license"] == "MPL-2.0"
    ]
    for record in records:
        if record.get("exitCode") == 0:
            continue
        stderr = record.get("stderr", "")
        if not stderr and record.get("stderrPath"):
            stderr = Path(record["stderrPath"]).read_text(encoding="utf-8")
        error_kinds = re.findall(r"^error\[([^]]+)\]:", stderr, flags=re.MULTILINE)
        rejected = cargo_denied_licenses(record)
        if (
            not error_kinds
            or any(kind != "rejected" for kind in error_kinds)
            or not rejected
            or any(item["license"] != "MPL-2.0" for item in rejected)
            or len(rejected) != error_kinds.count("rejected")
        ):
            return "Fail", pending
    if any(record.get("exitCode") != 0 for record in records):
        return "Blocked", pending
    return "Pass", pending


def result_payload(
    *,
    state: str,
    platform_name: str,
    metrics: dict[str, Any],
    evidence: list[Path],
    not_covered: list[str],
) -> dict[str, Any]:
    return {
        "item": ITEM,
        "state": state,
        "platform": platform_name,
        "metrics": metrics,
        "evidencePaths": [str(path) for path in evidence if path.exists()],
        "notCovered": list(dict.fromkeys(not_covered)),
    }


def main(root: Path, output_dir: Path) -> int:
    root = root.resolve(strict=True)
    output_dir = validate_output_dir(root, output_dir)
    before = git_snapshot(root)
    write_json(output_dir / "git-before.json", before)

    tools = load_tool_paths()
    environment = isolated_environment(root)
    cargo_deny = cargo_deny_fallback(
        root,
        executable_record(tools.get("cargoDeny"), label="cargo-deny"),
    )
    npm_path = executable_record(tools.get("npm"), label="npm")
    configured_npm_scanner = executable_record(tools.get("npmLicenseScanner"), label="npm-license-scanner")
    candidates = scanner_candidates(root)
    if not configured_npm_scanner["available"] and candidates:
        configured_npm_scanner = executable_record(candidates[0], label="npm-license-scanner")
        configured_npm_scanner["discoveredFrom"] = "target/phase0/tools/bin"

    npm_version = tool_version(npm_path["path"], cwd=FRONTEND, env=environment, args=["--version"])
    tool_inventory = {
        "schemaVersion": 2,
        "cargoDeny": cargo_deny,
        "npm": {**npm_path, "versionProbe": npm_version},
        "npmLicenseScanner": {
            **configured_npm_scanner,
            "candidatePaths": candidates,
        },
        "cacheSummary": cache_summary(root),
        "isolation": {
            "home": environment["HOME"],
            "cargoHome": environment["CARGO_HOME"],
            "rustupHome": environment["RUSTUP_HOME"],
            "cargoTargetDir": environment["CARGO_TARGET_DIR"],
            "npmCache": environment["npm_config_cache"],
            "networkPolicy": "cargo offline; npm registry fixed but no npm scan attempted without a registered scanner",
            "userCargoAndRustupHomeWrites": "not permitted",
        },
    }
    write_json(output_dir / "tool-inventory.json", tool_inventory)

    cargo_projects, cargo_pending = cargo_inventory(root)
    npm_projects, npm_pending = npm_inventory(root)
    all_pending = [*cargo_pending, *npm_pending]
    dependency_inventory = {
        "schemaVersion": 1,
        "licenseScan": "Pending unless a real scanner record below reports Pass",
        "cargo": cargo_projects,
        "npm": npm_projects,
        "pendingScanTargets": all_pending,
        "evidenceBasis": [
            "Cargo.toml",
            "Cargo.lock",
            "DEPENDENCIES.json",
            "package.json",
            "package-lock.json when present",
        ],
    }
    write_json(output_dir / "dependency-inventory.json", dependency_inventory)
    write_json(output_dir / "pending-scan.json", {
        "schemaVersion": 1,
        "state": "Pending",
        "targets": [
            target
            for project in cargo_projects
            for target in project["pendingLicenseTargets"]
        ] + [
            target
            for project in npm_projects
            for target in project["dependencies"]
        ],
        "missingInputs": [
            f"{project['id']}: package-lock.json absent"
            for project in npm_projects
            if not project["packageLockExists"]
        ],
    })

    scan_records: list[dict[str, Any]] = []
    scan_not_covered: list[str] = []
    missing_lockfile = False
    if cargo_deny["available"]:
        for project_id, directory in CARGO_PROTOTYPES:
            if not (directory / "Cargo.lock").is_file():
                missing_lockfile = True
                scan_not_covered.append(
                    f"LIC-01 cargo-deny scan skipped for {project_id}: Cargo.lock is absent"
                )
                continue
            label = f"cargo-deny-{project_id}"
            argv = [
                cargo_deny["path"],
                "--config", str(DENY_CONFIG),
                "--manifest-path", str(directory / "Cargo.toml"),
                "--locked",
                "--offline",
                "check", "licenses",
            ]
            record = run_capture(argv, cwd=directory, env=environment, timeout=600)
            scan_records.append(save_command_record(output_dir, label, record))
    else:
        scan_not_covered.append(
            f"LIC-01 cargo-deny scan not run: {cargo_deny['reason']} (tool-paths.json cargoDeny={cargo_deny['configuredPath']!r})"
        )

    if configured_npm_scanner["available"]:
        argv = scanner_command(configured_npm_scanner["path"], output_dir=output_dir)
        record = run_capture(argv, cwd=FRONTEND, env=environment, timeout=600)
        scan_records.append(save_command_record(output_dir, "npm-license-scan", record))
    else:
        scan_not_covered.append(
            f"LIC-01 npm license scan not run: {configured_npm_scanner['reason']}; no registered or isolated scanner candidate"
        )
    write_json(output_dir / "scan-records.json", scan_records)

    sbom_script = BASELINE / "generate_notices_and_sbom.py"
    sbom_json_path = root / "target/phase0/b5-sbom/phase0-sbom.json"
    if sbom_script.is_file():
        sbom_raw = run_capture(
            [sys.executable, "-I", str(sbom_script), "--check", "--ensure-sbom", "--root", str(root)],
            cwd=root,
            env=environment,
            timeout=120,
        )
        sbom_record = save_command_record(output_dir, "sbom-notices-check", sbom_raw)
        sbom_check_state = (
            "Blocked"
            if sbom_record.get("launchError")
            else ("Pass" if sbom_record.get("exitCode") == 0 else "Fail")
        )
        if sbom_check_state != "Pass":
            scan_not_covered.append(
                f"LIC-01 SBOM/notices --check state={sbom_check_state} (exit={sbom_record.get('exitCode')})"
            )
    else:
        sbom_record = None
        sbom_check_state = "Fail"
        scan_not_covered.append("LIC-01 SBOM/notices generator script is absent")

    after = git_snapshot(root)
    write_json(output_dir / "git-after.json", after)
    head_unchanged = before.get("head") is not None and before.get("head") == after.get("head")
    branch_unchanged = before.get("branch") is not None and before.get("branch") == after.get("branch")
    git_invariant = {
        "headBefore": before.get("head"),
        "headAfter": after.get("head"),
        "branchBefore": before.get("branch"),
        "branchAfter": after.get("branch"),
        "headUnchanged": head_unchanged,
        "branchUnchanged": branch_unchanged,
    }

    cargo_records = [record for record in scan_records if record["argv"] and Path(record["argv"][0]).name == "cargo-deny"]
    npm_records = [record for record in scan_records if record not in cargo_records]
    pending_license_decisions: list[dict[str, str]] = []
    if not cargo_deny["available"]:
        cargo_scan_state = "Blocked"
    else:
        cargo_scan_state, pending_license_decisions = cargo_scan_state_for_records(cargo_records)
        if cargo_scan_state == "Pass" and missing_lockfile:
            cargo_scan_state = "Blocked"
    npm_scan_state = "Blocked" if not configured_npm_scanner["available"] else scan_state_for_records(npm_records)
    if cargo_scan_state == "Fail" or npm_scan_state == "Fail" or sbom_check_state == "Fail":
        lic01_state = "Fail"
    elif cargo_scan_state == "Pass" and npm_scan_state == "Pass" and sbom_check_state == "Pass":
        lic01_state = "Pass"
    else:
        lic01_state = "Blocked"
    state = lic01_state if head_unchanged and branch_unchanged else "Fail"
    if not head_unchanged:
        scan_not_covered.append("HEAD changed during this run; LIC-01 result cannot be accepted")
    if not branch_unchanged:
        scan_not_covered.append("current branch changed during this run; LIC-01 result cannot be accepted")
    if not npm_projects[0]["packageLockExists"]:
        scan_not_covered.append("frontend package-lock.json is absent; the npm locked closure remains pending")
    scan_not_covered.append("full Phase 1 dependency graph")
    scan_not_covered.append("root THIRD_PARTY_NOTICES.md was not modified; only the isolated template was prepared")

    metrics = {
        "lic01": {
            "state": lic01_state,
            "cargoDeny": {
                "available": cargo_deny["available"],
                "configuredPath": cargo_deny["configuredPath"],
                "discoveredFrom": cargo_deny.get("discoveredFrom"),
                "path": cargo_deny["path"],
                "scanExecuted": bool(cargo_records),
                "scanExitCodes": [record["exitCode"] for record in cargo_records],
                "scanState": cargo_scan_state,
                "pendingLicenseDecisions": pending_license_decisions,
            },
            "npmLicenseScanner": {
                "available": configured_npm_scanner["available"],
                "configuredPath": configured_npm_scanner["configuredPath"],
                "scanExecuted": bool(npm_records),
                "scanExitCodes": [record["exitCode"] for record in npm_records],
                "scanState": npm_scan_state,
            },
            "sbomNoticesCheck": {
                "executed": sbom_record is not None,
                "exitCode": sbom_record.get("exitCode") if sbom_record else None,
                "state": sbom_check_state,
                "sbomPath": str(sbom_json_path),
                "sbomExists": sbom_json_path.is_file(),
                "sbomSha256": digest(sbom_json_path) if sbom_json_path.is_file() else None,
            },
            "missingTools": [
                tool["label"]
                for tool in (cargo_deny, configured_npm_scanner)
                if not tool["available"]
            ],
            "pendingLicenseDecisions": pending_license_decisions,
            "pendingTargetCount": len(all_pending),
            "cargoPrototypeCount": len(cargo_projects),
            "npmProjectCount": len(npm_projects),
        },
        "gitInvariance": git_invariant,
        "toolInventoryPath": str(output_dir / "tool-inventory.json"),
        "dependencyInventoryPath": str(output_dir / "dependency-inventory.json"),
        "pendingScanPath": str(output_dir / "pending-scan.json"),
        "baseline": {
            "denyConfig": str(DENY_CONFIG),
            "denyConfigSha256": digest(DENY_CONFIG),
            "thirdPartyNoticesTemplate": str(NOTICE_TEMPLATE),
            "thirdPartyNoticesTemplateSha256": digest(NOTICE_TEMPLATE),
            "offlineInstallGuide": str(OFFLINE_GUIDE),
            "offlineInstallGuideSha256": digest(OFFLINE_GUIDE),
        },
    }
    evidence = [
        output_dir / "git-before.json",
        output_dir / "git-after.json",
        output_dir / "tool-inventory.json",
        output_dir / "dependency-inventory.json",
        output_dir / "pending-scan.json",
        output_dir / "scan-records.json",
        DENY_CONFIG,
        NOTICE_TEMPLATE,
        OFFLINE_GUIDE,
        sbom_script,
        sbom_json_path,
    ]
    if sbom_record is not None:
        evidence.extend([Path(sbom_record["stdoutPath"]), Path(sbom_record["stderrPath"])])
    evidence.extend(
        Path(record["stdoutPath"])
        for record in scan_records
        if record.get("stdoutPath")
    )
    evidence.extend(
        Path(record["stderrPath"])
        for record in scan_records
        if record.get("stderrPath")
    )
    result = result_payload(
        state=state,
        platform_name=f"{platform.system().lower()}/{platform.machine()}",
        metrics=metrics,
        evidence=list(dict.fromkeys(evidence)),
        not_covered=scan_not_covered,
    )
    write_json(output_dir / "result.json", result)
    print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
    return {"Pass": 0, "Blocked": 10, "Fail": 20}[state]


def entrypoint() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    try:
        return main(args.root, args.output_dir)
    except Exception as error:
        print(f"P0-B5 checker failed before a valid LIC-01 result: {type(error).__name__}: {error}", file=sys.stderr)
        return 20


if __name__ == "__main__":
    raise SystemExit(entrypoint())
