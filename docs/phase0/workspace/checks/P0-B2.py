#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Independent P0-B2 Windows Tauri 2 checker.

Validates static Windows NSIS / portable .zip configuration, WebView2 / IME /
tray / DnD / firewall contracts, strict TypeScript compilation, and git
invariance. Consumes a real Windows operator report via --manual-report when
available; on Linux without real-device Windows evidence, returns Blocked(10).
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
import shutil
import subprocess
import sys
import time
from typing import Any

ITEM = "P0-B2"
EXIT_CODES = {"Pass": 0, "Blocked": 10, "Fail": 20, "Pivot": 30}
CASE_IDS = ("W-WEB-01", "W-IME-01", "W-TRAY-01", "W-DND-01", "W-FW-01", "W-PKG-01")
ALLOWED_STATUSES = {"Pass", "Fail", "Pivot", "Blocked", "NotRun"}
GIT = "/usr/bin/git"


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="microseconds")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def write_json(path: Path, value: Any) -> None:
    if path.exists() or path.is_symlink():
        raise ValueError(f"refusing to overwrite existing output or symlink: {path}")
    with path.open("xb") as stream:
        os.chmod(path, 0o600)
        stream.write((json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode("utf-8"))
        stream.flush()
        os.fsync(stream.fileno())


def resolve_root(value: Path) -> Path:
    root = value.resolve(strict=True)
    expected = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next").resolve()
    if root != expected:
        raise ValueError(f"--root must be the authorized repository: {expected}")
    if not (root / ".git").exists():
        raise ValueError("--root is not a git repository")
    return root


def validate_output_dir(root: Path, value: Path) -> Path:
    requested = value if value.is_absolute() else (root / value)
    if requested.is_symlink():
        raise ValueError(f"--output-dir must not be a symlink: {requested}")
    output = requested.resolve()
    target = (root / "target/phase0").resolve(strict=True)
    results = (root / "docs/phase0/results").resolve(strict=True)
    if output == target or output == results:
        raise ValueError("--output-dir must be a dedicated child directory")
    if not (output.is_relative_to(target) or output.is_relative_to(results)):
        raise ValueError("--output-dir must be inside target/phase0 or docs/phase0/results")
    if output.exists():
        if not output.is_dir() or output.is_symlink():
            raise ValueError(f"--output-dir must be a real directory: {output}")
        entries = list(output.iterdir())
        if any(entry.is_symlink() for entry in entries) or entries:
            raise ValueError(f"--output-dir must be empty: {output}")
    else:
        output.mkdir(parents=True, exist_ok=False, mode=0o700)
    if output.stat().st_uid != os.getuid():
        raise ValueError("--output-dir must be owned by the current user")
    output.chmod(0o700)
    return output


def isolated_env(root: Path, tool_paths: dict[str, Any]) -> dict[str, str]:
    phase0 = root / "target/phase0"
    home = phase0 / "b2-home"
    tmp = phase0 / "tmp"
    home.mkdir(parents=True, exist_ok=True, mode=0o700)
    tmp.mkdir(parents=True, exist_ok=True, mode=0o700)
    path_entries: list[str] = []
    for key in ("node", "npm", "rustc", "cargo"):
        val = tool_paths.get(key)
        if isinstance(val, str) and val:
            path_entries.append(str(Path(val).parent))
    path_entries.extend(("/usr/bin", "/bin"))
    return {
        "HOME": str(home),
        "TMPDIR": str(tmp),
        "PATH": os.pathsep.join(list(dict.fromkeys(path_entries))),
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "TZ": "UTC",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONNOUSERSITE": "1",
        "DO_NOT_TRACK": "1",
    }


def run_cmd(label: str, argv: list[str], cwd: Path, env: dict[str, str], output: Path, timeout: float = 120.0) -> dict[str, Any]:
    stdout_path = output / f"{label}.stdout.log"
    stderr_path = output / f"{label}.stderr.log"
    started = time.monotonic()
    rec: dict[str, Any] = {
        "label": label,
        "argv": argv,
        "cwd": str(cwd),
        "startedAt": utc_now(),
        "exitCode": None,
        "launchError": None,
        "stdoutPath": str(stdout_path),
        "stderrPath": str(stderr_path),
    }
    try:
        done = subprocess.run(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, check=False)
        stdout_path.write_bytes(done.stdout)
        stderr_path.write_bytes(done.stderr)
        rec["exitCode"] = done.returncode
    except subprocess.TimeoutExpired as err:
        stdout_path.write_bytes(err.stdout if isinstance(err.stdout, bytes) else b"")
        stderr_path.write_bytes((err.stderr if isinstance(err.stderr, bytes) else b"") + b"\ntimeout\n")
        rec["launchError"] = f"TimeoutExpired after {timeout}s"
    except OSError as err:
        stdout_path.write_bytes(b"")
        stderr_path.write_text(f"{type(err).__name__}: {err}\n", encoding="utf-8")
        rec["launchError"] = f"{type(err).__name__}: {err}"
    rec["endedAt"] = utc_now()
    rec["durationSeconds"] = round(time.monotonic() - started, 6)
    return rec


def git_snapshot(root: Path, env: dict[str, str], output: Path, tag: str) -> dict[str, Any]:
    head_rec = run_cmd(f"git-{tag}-head", [GIT, "--no-optional-locks", "-C", str(root), "rev-parse", "HEAD"], root, env, output, 15.0)
    branch_rec = run_cmd(f"git-{tag}-branch", [GIT, "--no-optional-locks", "-C", str(root), "branch", "--show-current"], root, env, output, 15.0)
    head = Path(head_rec["stdoutPath"]).read_text(encoding="utf-8").strip() if head_rec["exitCode"] == 0 else None
    branch = Path(branch_rec["stdoutPath"]).read_text(encoding="utf-8").strip() if branch_rec["exitCode"] == 0 else None
    return {"head": head or None, "branch": branch or None, "commands": [head_rec, branch_rec]}


def _check_acl_contract(cap_path: Path, failures: list[str]) -> dict[str, Any]:
    approved = {"core:event:allow-listen", "core:event:allow-unlisten", "core:default"}
    required_perms = {"core:event:allow-listen", "core:event:allow-unlisten"}
    summary: dict[str, Any] = {
        "path": str(cap_path),
        "status": "Fail",
        "windows": None,
        "permissions": [],
        "wildcards": [],
        "unapproved": [],
        "missingRequired": sorted(required_perms),
    }
    if not cap_path.is_file():
        return summary
    try:
        cap = json.loads(cap_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as err:
        failures.append(f"invalid capabilities/default.json: {err}")
        return summary
    if not isinstance(cap, dict):
        failures.append("capabilities/default.json root must be object")
        return summary
    windows = cap.get("windows")
    perms = cap.get("permissions")
    summary["windows"] = windows
    if windows != ["main"]:
        failures.append(f"capabilities/default.json windows must be ['main'], got {windows!r}")
    if not isinstance(perms, list) or not perms or not all(isinstance(p, str) for p in perms):
        failures.append("capabilities/default.json permissions must be a non-empty string list")
        return summary
    summary["permissions"] = perms
    wildcards = [p for p in perms if "*" in p]
    unapproved = [p for p in perms if p not in approved]
    missing_req = sorted(required_perms - set(perms))
    summary["wildcards"] = wildcards
    summary["unapproved"] = unapproved
    summary["missingRequired"] = missing_req
    if wildcards:
        failures.append(f"capabilities/default.json contains wildcard permissions: {wildcards}")
    if unapproved:
        failures.append(f"capabilities/default.json contains unapproved permissions: {unapproved}")
    if missing_req:
        failures.append(f"capabilities/default.json missing required permissions: {missing_req}")
    if windows == ["main"] and not wildcards and not unapproved and not missing_req:
        summary["status"] = "Pass"
    return summary


def check_static(root: Path) -> tuple[dict[str, Any], list[str], dict[str, str]]:
    proto = root / "docs/phase0/workspace/prototypes/b1-tauri-linux"
    required = (
        "src-tauri/tauri.windows.conf.json",
        "src-tauri/capabilities/default.json",
        "platform/windows-p0-b2-contract.json",
        "src-tauri/src/main.rs",
        "frontend/app.ts",
        "frontend/index.html",
        "tsconfig.json",
    )
    failures: list[str] = []
    fingerprints: dict[str, str] = {}
    for rel in required:
        path = proto / rel
        if not path.is_file():
            failures.append(f"missing required P0-B2 file: {rel}")
        else:
            fingerprints[rel] = sha256(path)

    win_conf_path = proto / "src-tauri/tauri.windows.conf.json"
    if win_conf_path.is_file():
        try:
            win_conf = json.loads(win_conf_path.read_text(encoding="utf-8"))
            bundle = win_conf.get("bundle", {})
            targets = bundle.get("targets", [])
            if not isinstance(targets, list) or "nsis" not in targets:
                failures.append("tauri.windows.conf.json bundle.targets must include nsis")
            win_cfg = bundle.get("windows", {})
            nsis_cfg = win_cfg.get("nsis", {})
            if nsis_cfg.get("installMode") != "currentUser":
                failures.append("tauri.windows.conf.json nsis.installMode must be currentUser for non-admin installs")
            wv = win_cfg.get("webviewInstallMode", {})
            if not isinstance(wv, dict) or not isinstance(wv.get("type"), str) or not wv["type"].strip():
                failures.append("tauri.windows.conf.json must declare windows.webviewInstallMode.type")
        except (OSError, json.JSONDecodeError, AttributeError, TypeError) as err:
            failures.append(f"invalid tauri.windows.conf.json: {err}")

    contract_path = proto / "platform/windows-p0-b2-contract.json"
    if contract_path.is_file():
        try:
            contract = json.loads(contract_path.read_text(encoding="utf-8"))
            if contract.get("item") != ITEM or contract.get("platform") != "windows":
                failures.append("windows-p0-b2-contract.json item/platform mismatch")
            zip_cfg = contract.get("packaging", {}).get("portableZip", {})
            if zip_cfg.get("nonAdminExecutableRun") is not True or not zip_cfg.get("requiredFiles"):
                failures.append("windows-p0-b2-contract.json portableZip contract incomplete")
            ids = {entry.get("id") for entry in contract.get("selfChecks", []) if isinstance(entry, dict)}
            missing_ids = [cid for cid in CASE_IDS if cid not in ids]
            if missing_ids:
                failures.append(f"windows-p0-b2-contract.json missing selfChecks: {', '.join(missing_ids)}")
        except (OSError, json.JSONDecodeError, AttributeError, TypeError) as err:
            failures.append(f"invalid windows-p0-b2-contract.json: {err}")

    main_rs = (proto / "src-tauri/src/main.rs").read_text(encoding="utf-8") if (proto / "src-tauri/src/main.rs").is_file() else ""
    for token in ("#![forbid(unsafe_code)]", "TrayIconBuilder", "MouseButton::Left", "CloseRequested", "api.prevent_close()", "window.hide()", "DragDropEvent::Drop", 'cfg!(target_os = "linux")'):
        if token not in main_rs:
            failures.append(f"main.rs missing P0-B2 contract token: {token}")

    app_ts = (proto / "frontend/app.ts").read_text(encoding="utf-8") if (proto / "frontend/app.ts").is_file() else ""
    for token in ("compositionstart", "compositionupdate", "compositionend", "isComposing", "keyCode === 229", "event.shiftKey", "event.preventDefault()", "native-file-drop"):
        if token not in app_ts:
            failures.append(f"frontend/app.ts missing IME/DnD token: {token}")

    tsconfig_path = proto / "tsconfig.json"
    if tsconfig_path.is_file():
        try:
            tsconfig = json.loads(tsconfig_path.read_text(encoding="utf-8"))
            opts = tsconfig.get("compilerOptions", {})
            if opts.get("strict") is not True or opts.get("noUncheckedIndexedAccess") is not True:
                failures.append("tsconfig.json must enforce strict and noUncheckedIndexedAccess")
        except (OSError, json.JSONDecodeError) as err:
            failures.append(f"invalid tsconfig.json: {err}")

    acl_summary = _check_acl_contract(proto / "src-tauri/capabilities/default.json", failures)
    return {"status": "Pass" if not failures else "Fail", "failures": failures, "aclContract": acl_summary}, failures, fingerprints


def load_manual_report(path: Path | None) -> tuple[list[dict[str, Any]], dict[str, Any] | None, float | None, float | None, str | None]:
    defaults = [{"id": cid, "status": "NotRun", "reason": "Windows 实机报告缺失，需在 Windows 10/11 真机执行。"} for cid in CASE_IDS]
    if path is None or not path.is_file():
        return defaults, None, None, None, None
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as err:
        return defaults, {"path": str(path), "valid": False}, None, None, f"manual report unreadable: {err}"
    if not isinstance(payload, dict):
        return defaults, {"path": str(path), "valid": False}, None, None, "manual report root must be object"
    operator = payload.get("operator")
    tested_at = payload.get("testedAt")
    os_version = payload.get("osVersion")
    cases_raw = payload.get("cases")
    if not isinstance(operator, str) or not operator.strip():
        return defaults, {"path": str(path), "valid": False}, None, None, "manual report missing operator"
    if not isinstance(tested_at, str) or not re.match(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:", tested_at):
        return defaults, {"path": str(path), "valid": False}, None, None, "manual report testedAt must be ISO-8601 timestamp"
    try:
        datetime.fromisoformat(tested_at.replace("Z", "+00:00"))
    except ValueError:
        return defaults, {"path": str(path), "valid": False}, None, None, "manual report testedAt is invalid ISO-8601"
    if not isinstance(os_version, str) or not os_version.strip():
        return defaults, {"path": str(path), "valid": False}, None, None, "manual report missing osVersion"
    if not isinstance(cases_raw, dict):
        return defaults, {"path": str(path), "valid": False}, None, None, "manual report missing cases object"
    missing = [cid for cid in CASE_IDS if cid not in cases_raw]
    if missing:
        return defaults, {"path": str(path), "valid": False}, None, None, f"manual report missing cases: {', '.join(missing)}"
    parsed: list[dict[str, Any]] = []
    for cid in CASE_IDS:
        entry = cases_raw[cid]
        if not isinstance(entry, dict):
            return defaults, {"path": str(path), "valid": False}, None, None, f"case {cid} must be object"
        status = entry.get("status")
        evidence = entry.get("evidence")
        if not isinstance(status, str) or status not in ALLOWED_STATUSES:
            return defaults, {"path": str(path), "valid": False}, None, None, f"case {cid} invalid status: {status!r}"
        if not isinstance(evidence, str) or not evidence.strip():
            return defaults, {"path": str(path), "valid": False}, None, None, f"case {cid} missing evidence"
        parsed.append({"id": cid, "status": status, "reason": evidence.strip()})
    cold = payload.get("coldStartMs")
    rss = payload.get("idleRssMiB")
    cold_val = float(cold) if isinstance(cold, (int, float)) and not isinstance(cold, bool) and cold > 0 else None
    rss_val = float(rss) if isinstance(rss, (int, float)) and not isinstance(rss, bool) and rss > 0 else None
    pkg_case = next(item for item in parsed if item["id"] == "W-PKG-01")
    if pkg_case["status"] == "Pass":
        if cold_val is None or rss_val is None:
            return defaults, {"path": str(path), "valid": False}, None, None, "W-PKG-01=Pass requires positive coldStartMs and idleRssMiB"
        if payload.get("nsisVerified") is not True or payload.get("portableZipVerified") is not True:
            return defaults, {"path": str(path), "valid": False}, None, None, "W-PKG-01=Pass requires nsisVerified=true and portableZipVerified=true"
    meta = {
        "path": str(path.resolve()),
        "valid": True,
        "operator": operator.strip(),
        "testedAt": tested_at.strip(),
        "osVersion": os_version.strip(),
        "nsisVerified": payload.get("nsisVerified"),
        "portableZipVerified": payload.get("portableZipVerified"),
    }
    return parsed, meta, cold_val, rss_val, None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--manual-report", type=Path, default=None)
    args = parser.parse_args()

    root = resolve_root(args.root)
    output = validate_output_dir(root, args.output_dir)
    tool_paths_file = root / "docs/phase0/workspace/tools/tool-paths.json"
    tool_paths = json.loads(tool_paths_file.read_text(encoding="utf-8"))
    env = isolated_env(root, tool_paths)

    before = git_snapshot(root, env, output, "before")
    static_res, static_failures, fingerprints = check_static(root)

    proto = root / "docs/phase0/workspace/prototypes/b1-tauri-linux"
    node_path = tool_paths.get("node")
    tsc_path = tool_paths.get("typescript")
    ts_cmd: dict[str, Any]
    ts_status = "Blocked"
    if isinstance(node_path, str) and isinstance(tsc_path, str) and Path(node_path).is_file() and Path(tsc_path).is_file():
        ts_cmd = run_cmd("typescript-strict", [node_path, tsc_path, "-p", str(proto / "tsconfig.json")], root, env, output, 120.0)
        if ts_cmd["exitCode"] == 0:
            (proto / "dist").mkdir(parents=True, exist_ok=True)
            shutil.copyfile(proto / "frontend/index.html", proto / "dist/index.html")
            ts_status = "Pass" if (proto / "dist/app.js").is_file() and (proto / "dist/index.html").is_file() else "Fail"
        else:
            ts_status = "Fail"
    else:
        ts_cmd = {"label": "typescript-strict", "exitCode": None, "launchError": "registered node or tsc unavailable"}

    manual_path = args.manual_report
    if manual_path is not None:
        manual_path = manual_path.resolve(strict=True)
        if not manual_path.is_file() or manual_path.is_symlink():
            raise ValueError("--manual-report must be a regular non-symlink file")
    elif (proto / "manual-verification-windows.json").is_file():
        manual_path = proto / "manual-verification-windows.json"

    cases, manual_meta, cold_ms, rss_mib, report_error = load_manual_report(manual_path)
    after = git_snapshot(root, env, output, "after")
    git_invariance = {
        "headBefore": before["head"],
        "headAfter": after["head"],
        "branchBefore": before["branch"],
        "branchAfter": after["branch"],
        "headUnchanged": before["head"] is not None and before["head"] == after["head"],
        "branchUnchanged": before["branch"] is not None and before["branch"] == after["branch"],
    }

    auto_failures = list(static_failures)
    if ts_status == "Fail":
        auto_failures.append("TypeScript strict check failed")
    if not git_invariance["headUnchanged"] or not git_invariance["branchUnchanged"]:
        auto_failures.append("HEAD or branch changed during run")
    if report_error:
        auto_failures.append(report_error)

    is_windows_host = platform.system().lower() == "windows"
    if auto_failures or any(c["status"] == "Fail" for c in cases):
        state = "Fail"
    elif any(c["status"] == "Pivot" for c in cases):
        state = "Pivot"
    elif ts_status != "Pass" or not is_windows_host or manual_meta is None or any(c["status"] != "Pass" for c in cases) or cold_ms is None or rss_mib is None:
        state = "Blocked"
    else:
        state = "Pass"

    not_covered = [f"{c['id']}: {c['reason']}" for c in cases if c["status"] != "Pass"]
    if not is_windows_host:
        not_covered.insert(0, "Current host is Linux; Windows 10/11 real-device execution (WebView2/IME/tray/DnD/firewall/NSIS/portable .zip) is not run")
    if cold_ms is None or rss_mib is None:
        not_covered.append("Windows coldStartMs and idleRssMiB measurements")

    evidence_paths = [
        str(tool_paths_file.resolve()),
        str(Path(ts_cmd["stdoutPath"]).resolve()) if "stdoutPath" in ts_cmd else "",
        str(Path(ts_cmd["stderrPath"]).resolve()) if "stderrPath" in ts_cmd else "",
        *(str(Path(c["stdoutPath"]).resolve()) for c in before["commands"] + after["commands"]),
        *(str(Path(c["stderrPath"]).resolve()) for c in before["commands"] + after["commands"]),
    ]
    if manual_meta and manual_meta.get("valid"):
        evidence_paths.append(str(manual_meta["path"]))
    evidence_paths = [p for p in dict.fromkeys(evidence_paths) if p and Path(p).exists()]

    result = {
        "item": ITEM,
        "state": state,
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "metrics": {
            "automatic": {
                "staticContract": static_res["status"],
                "aclContract": static_res["aclContract"],
                "typescriptStrict": ts_status,
                "distGenerated": (proto / "dist/app.js").is_file() and (proto / "dist/index.html").is_file(),
                "windowsHostExecution": "NotRun: Linux host" if not is_windows_host else "HostMatched",
                "gitInvariance": git_invariance,
            },
            "sourceFingerprints": fingerprints,
            "manualCases": cases,
            "manualReport": manual_meta,
            "coldStartMs": cold_ms,
            "idleRssMiB": rss_mib,
            "failures": auto_failures,
        },
        "evidencePaths": [*evidence_paths, str((output / "result.json").resolve())],
        "notCovered": not_covered,
    }
    write_json(output / "result.json", result)
    print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
    return EXIT_CODES[state]


if __name__ == "__main__":
    raise SystemExit(main())
