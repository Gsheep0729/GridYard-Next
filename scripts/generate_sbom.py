#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Generate and verify a unified SBOM across all GridYard-Next workspaces:
1. Root core Cargo workspace (7 crates; zero GUI crates, zero MPL-2.0)
2. Standalone Tauri 2 desktop shell workspace (5 DEC-014 MPL-2.0 exceptions)
3. apps/web-ui npm packages (package-lock.json + license-checker)

Supports both offline repo cache (target/phase0/cargo-home) and standard Cargo/npm setups.
Never references Phase 0 prototype manifests.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from typing import Any

MPL2_EXCEPTIONS = [
    "cssparser",
    "cssparser-macros",
    "dtoa-short",
    "option-ext",
    "selectors",
]

FORBIDDEN_CORE_GUI_CRATES = {
    "tauri",
    "tauri-runtime",
    "tauri-runtime-wry",
    "wry",
    "tao",
    "webkit2gtk",
    "webkit2gtk-sys",
    "webkit2gtk-rs",
    "gtk",
    "gtk-sys",
    "gdk",
    "gdk-sys",
    "glib",
    "gio",
    "libayatana-appindicator",
    "tray-icon",
    "muda",
    "rfd",
}

COPYLEFT_RE = re.compile(r"\b(?:AGPL|GPL|LGPL)(?:[- v]?[0-9.]+)?(?:\b|$)", re.IGNORECASE)
MPL2_RE = re.compile(r"\bMPL-2\.0\b", re.IGNORECASE)
SPDX_TOKEN_RE = re.compile(r"\(|\)|[^\s()]+")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def resolve_cargo_home_and_offline(
    repo: Path, force_offline: bool, force_online: bool
) -> tuple[Path | None, bool]:
    env_home = os.environ.get("CARGO_HOME")
    repo_cache = repo / "target/phase0/cargo-home"
    if env_home:
        cargo_home: Path | None = Path(env_home).resolve()
    elif repo_cache.is_dir():
        cargo_home = repo_cache.resolve()
    else:
        cargo_home = None

    if force_offline:
        offline = True
    elif force_online:
        offline = False
    else:
        offline = cargo_home is not None and cargo_home == repo_cache.resolve()
    return cargo_home, offline


def resolve_license_checker(repo: Path, explicit: Path | None) -> Path:
    if explicit is not None:
        resolved = explicit.resolve()
        if not resolved.is_file():
            raise FileNotFoundError(f"license-checker not found at {resolved}")
        return resolved
    candidates = (
        (
            "license-checker.cmd",
            "license-checker-rseidelsohn.cmd",
            "license-checker.exe",
            "license-checker-rseidelsohn.exe",
            "license-checker",
            "license-checker-rseidelsohn",
        )
        if os.name == "nt"
        else ("license-checker", "license-checker-rseidelsohn")
    )
    for bin_name in candidates:
        on_path = shutil.which(bin_name)
        if on_path:
            return Path(on_path).resolve()
    bundled = repo / "target/phase0/tools/bin/license-checker"
    if bundled.is_file():
        return bundled.resolve()
    raise FileNotFoundError(
        "license-checker(-rseidelsohn) not found on PATH or target/phase0/tools/bin/license-checker; "
        "install license-checker-rseidelsohn or pass --license-checker <path>"
    )


def build_license_checker_cmd(
    checker: Path, web_ui: Path, *, is_windows: bool | None = None
) -> list[str]:
    win = (os.name == "nt") if is_windows is None else is_windows
    base = [str(checker), "--json", "--start", str(web_ui)]
    if win and checker.suffix.lower() in (".cmd", ".bat"):
        return ["cmd.exe", "/c", *base]
    return base


def run_cargo_metadata(manifest: Path, cargo_home: Path | None, offline: bool) -> dict[str, Any]:
    env = os.environ.copy()
    if cargo_home is not None:
        env["CARGO_HOME"] = str(cargo_home)
    cmd = ["cargo", "metadata", "--locked", "--format-version", "1", "--manifest-path", str(manifest)]
    if offline:
        cmd.insert(2, "--offline")
    proc = subprocess.run(
        cmd, check=True, text=True, encoding="utf-8", capture_output=True, env=env
    )
    data = json.loads(proc.stdout)
    if not isinstance(data, dict) or not isinstance(data.get("packages"), list):
        raise ValueError(f"unexpected cargo metadata output for {manifest}")
    return data


def summarize_cargo(meta: dict[str, Any], extra_exceptions: list[str] | None = None) -> dict[str, Any]:
    packages: list[dict[str, Any]] = []
    external_count = 0
    for pkg in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        source = pkg.get("source")
        if source is not None:
            external_count += 1
        packages.append(
            {
                "name": pkg["name"],
                "version": pkg["version"],
                "source": source,
                "license": pkg.get("license"),
            }
        )
    result: dict[str, Any] = {
        "packageCount": len(packages),
        "externalCount": external_count,
        "packages": packages,
    }
    if extra_exceptions is not None:
        result["mpl2Exceptions"] = list(extra_exceptions)
    return result


def _is_license_atom_allowed(atom: str, allow_mpl2: bool) -> bool:
    if COPYLEFT_RE.search(atom):
        return False
    if MPL2_RE.search(atom) and not allow_mpl2:
        return False
    return True


def is_license_expr_allowed(expr: str, *, allow_mpl2: bool) -> bool:
    """Recursive-descent SPDX evaluator respecting () and precedence WITH > AND > OR.

    Fail-closed on empty or malformed expressions.
    """
    # Cargo historically allowed whitespace-delimited "/" as an alias for SPDX "OR" (e.g. fnv 1.0.7: "Apache-2.0 / MIT").
    normalized = re.sub(r"\s+/\s+", " OR ", expr.strip())
    tokens = SPDX_TOKEN_RE.findall(normalized)
    if not tokens:
        return False
    pos = 0

    def peek() -> str | None:
        return tokens[pos] if pos < len(tokens) else None

    def parse_or() -> bool:
        nonlocal pos
        val = parse_and()
        while peek() == "OR":
            pos += 1
            rhs = parse_and()
            val = val or rhs
        return val

    def parse_and() -> bool:
        nonlocal pos
        val = parse_primary()
        while peek() == "AND":
            pos += 1
            rhs = parse_primary()
            val = val and rhs
        return val

    def parse_primary() -> bool:
        nonlocal pos
        tok = peek()
        if tok is None:
            raise ValueError("unexpected end of SPDX expression")
        if tok == "(":
            pos += 1
            val = parse_or()
            if peek() != ")":
                raise ValueError("unclosed parenthesis in SPDX expression")
            pos += 1
            return val
        if tok in (")", "AND", "OR", "WITH"):
            raise ValueError(f"unexpected token {tok!r} in SPDX expression")
        pos += 1
        atom = tok
        if peek() == "WITH":
            pos += 1
            exc = peek()
            if exc is None or exc in ("(", ")", "AND", "OR", "WITH"):
                raise ValueError("invalid WITH exception in SPDX expression")
            pos += 1
            atom = f"{tok} WITH {exc}"
        return _is_license_atom_allowed(atom, allow_mpl2)

    try:
        result = parse_or()
        return result if pos == len(tokens) else False
    except ValueError:
        return False


def check_core_licenses(core_summary: dict[str, Any]) -> list[str]:
    violations: list[str] = []
    for pkg in core_summary["packages"]:
        name = str(pkg["name"])
        version = str(pkg["version"])
        source = pkg.get("source")
        lic = str(pkg.get("license") or "")
        if source is None:
            continue
        if name in FORBIDDEN_CORE_GUI_CRATES:
            violations.append(f"core workspace includes forbidden GUI crate: {name} {version}")
        if not lic:
            violations.append(f"core crate missing license metadata: {name} {version}")
        elif not is_license_expr_allowed(lic, allow_mpl2=False):
            violations.append(f"core crate has forbidden/unapproved license ({lic}): {name} {version}")
    return violations


def check_tauri_licenses(
    tauri_summary: dict[str, Any], allowed_mpl2: set[str] | None = None
) -> list[str]:
    allowed = allowed_mpl2 if allowed_mpl2 is not None else set(MPL2_EXCEPTIONS)
    violations: list[str] = []
    for pkg in tauri_summary["packages"]:
        name = str(pkg["name"])
        version = str(pkg["version"])
        source = pkg.get("source")
        lic = str(pkg.get("license") or "")
        if source is None:
            continue
        if not lic:
            violations.append(f"tauri crate missing license metadata: {name} {version}")
        elif not is_license_expr_allowed(lic, allow_mpl2=(name in allowed)):
            violations.append(
                f"tauri crate has forbidden/unapproved license ({lic}): {name} {version}"
            )
    return violations


def check_npm_packages(
    raw: dict[str, Any],
    non_optional_lock_ids: set[str],
) -> tuple[dict[str, Any], list[str]]:
    packages: list[dict[str, Any]] = []
    violations: list[str] = []
    seen_ids: set[str] = set()
    for key in sorted(raw):
        info = raw[key]
        name, _, version = key.rpartition("@")
        if not name:
            name = key
        seen_ids.add(f"{name}@{version}")
        lic = info.get("licenses")
        is_local = name == "gridyard-web-ui"
        if not is_local and lic != "MIT":
            violations.append(f"npm external package is not MIT ({lic}): {name}@{version}")
        packages.append(
            {
                "name": name,
                "version": version,
                "license": lic,
                "local": is_local,
                "repository": info.get("repository"),
            }
        )
    missing = sorted(non_optional_lock_ids - seen_ids)
    if missing:
        violations.append(f"npm non-optional lockfile packages missing from license check: {missing}")
    summary = {
        "installedLicenseChecked": len(packages),
        "lockfileNonOptionalCount": len(non_optional_lock_ids),
        "missingLockfilePackages": missing,
        "externalAllMit": all(
            pkg["local"] or pkg["license"] == "MIT" for pkg in packages
        ),
        "packages": packages,
    }
    return summary, violations


def collect_lockfile_non_optional_ids(lock_path: Path) -> set[str]:
    lock = json.loads(lock_path.read_text(encoding="utf-8"))
    lock_pkgs = lock.get("packages", {})
    ids: set[str] = set()
    for key, info in lock_pkgs.items():
        if key == "" or info.get("optional"):
            continue
        version = info.get("version")
        if not version:
            continue
        name = info.get("name")
        if not name:
            _, _, name = key.rpartition("node_modules/")
        if name:
            ids.add(f"{name}@{version}")
    return ids


def run_npm_licenses(
    repo: Path, checker: Path, offline: bool, npm_out: Path | None
) -> tuple[dict[str, Any], list[str]]:
    web_ui = repo / "apps/web-ui"
    lock_path = web_ui / "package-lock.json"
    non_optional_ids = collect_lockfile_non_optional_ids(lock_path)

    with tempfile.TemporaryDirectory(prefix="gy-npm-cache-") as tmp_cache:
        env = os.environ.copy()
        if offline:
            env["npm_config_offline"] = "true"
        env["npm_config_cache"] = tmp_cache
        env["npm_config_update_notifier"] = "false"
        proc = subprocess.run(
            build_license_checker_cmd(checker, web_ui),
            check=True,
            text=True,
            encoding="utf-8",
            capture_output=True,
            env=env,
        )
    raw = json.loads(proc.stdout)
    if npm_out is not None:
        npm_out.parent.mkdir(parents=True, exist_ok=True)
        npm_out.write_text(json.dumps(raw, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return check_npm_packages(raw, non_optional_ids)


def build_sbom_document(
    repo: Path,
    core_summary: dict[str, Any],
    tauri_summary: dict[str, Any],
    npm_summary: dict[str, Any],
) -> dict[str, Any]:
    return {
        "schemaVersion": 1,
        "generatedBy": "scripts/generate_sbom.py",
        "sources": {
            "coreLockSha256": sha256_file(repo / "Cargo.lock"),
            "tauriLockSha256": sha256_file(repo / "apps/desktop-tauri/src-tauri/Cargo.lock"),
            "webUiLockSha256": sha256_file(repo / "apps/web-ui/package-lock.json"),
        },
        "coreWorkspace": core_summary,
        "desktopTauriWorkspace": tauri_summary,
        "webUiNpm": npm_summary,
    }


class _SelfTest(unittest.TestCase):
    def test_spdx_parser_precedence_and_parens(self) -> None:
        self.assertTrue(is_license_expr_allowed("MIT OR Apache-2.0 OR LGPL-2.1-or-later", allow_mpl2=False))
        self.assertTrue(is_license_expr_allowed("MIT AND (Apache-2.0 OR GPL-3.0-only)", allow_mpl2=False))
        self.assertTrue(is_license_expr_allowed("Apache-2.0 WITH LLVM-exception", allow_mpl2=False))
        self.assertFalse(is_license_expr_allowed("(MIT OR Apache-2.0) AND LGPL-2.1-or-later", allow_mpl2=False))
        self.assertFalse(is_license_expr_allowed("(MIT OR Apache-2.0) AND GPL-3.0-only", allow_mpl2=False))
        self.assertFalse(is_license_expr_allowed("(MIT OR Apache-2.0) AND MPL-2.0", allow_mpl2=False))
        self.assertTrue(is_license_expr_allowed("(MIT OR Apache-2.0) AND MPL-2.0", allow_mpl2=True))
        self.assertFalse(is_license_expr_allowed("GPLv3", allow_mpl2=True))
        self.assertFalse(is_license_expr_allowed("LGPLv2.1", allow_mpl2=True))
        self.assertFalse(is_license_expr_allowed("AGPLv3", allow_mpl2=True))
        self.assertFalse(is_license_expr_allowed("(MIT OR Apache-2.0", allow_mpl2=True))
        self.assertTrue(is_license_expr_allowed("Apache-2.0 / MIT", allow_mpl2=False))
        self.assertFalse(is_license_expr_allowed("GPL-3.0-only / LGPL-2.1-only", allow_mpl2=True))

    def test_core_rejects_gui_and_mpl2(self) -> None:
        clean = summarize_cargo(
            {
                "packages": [
                    {"name": "gridyard-core", "version": "0.1.0", "source": None, "license": "MIT OR Apache-2.0"},
                    {"name": "tokio", "version": "1.54.0", "source": "registry+https://example", "license": "MIT"},
                    {"name": "r-efi", "version": "5.3.0", "source": "registry+https://example", "license": "MIT OR Apache-2.0 OR LGPL-2.1-or-later"},
                ]
            }
        )
        self.assertEqual(check_core_licenses(clean), [])

        dirty = summarize_cargo(
            {
                "packages": [
                    {"name": "tauri", "version": "2.0.0", "source": "registry+x", "license": "MIT OR Apache-2.0"},
                    {"name": "gtk", "version": "0.18.0", "source": "registry+x", "license": "MIT"},
                    {"name": "cssparser", "version": "0.35.0", "source": "registry+x", "license": "MPL-2.0"},
                    {"name": "bad-gpl", "version": "1.0.0", "source": "registry+x", "license": "GPL-3.0-only"},
                    {"name": "bad-and", "version": "1.0.0", "source": "registry+x", "license": "(MIT OR Apache-2.0) AND LGPL-2.1-or-later"},
                ]
            }
        )
        errs = check_core_licenses(dirty)
        self.assertEqual(len(errs), 5)

    def test_tauri_allows_only_dec014_mpl2(self) -> None:
        ok = summarize_cargo(
            {
                "packages": [
                    {"name": "cssparser", "version": "0.35.0", "source": "registry+x", "license": "MPL-2.0"},
                    {"name": "dual", "version": "1.0.0", "source": "registry+x", "license": "MIT OR MPL-2.0"},
                ]
            },
            MPL2_EXCEPTIONS,
        )
        self.assertEqual(check_tauri_licenses(ok), [])

        bad = summarize_cargo(
            {
                "packages": [
                    {"name": "unexpected-mpl", "version": "1.0.0", "source": "registry+x", "license": "(MIT OR Apache-2.0) AND MPL-2.0"},
                    {"name": "bad-lgpl", "version": "1.0.0", "source": "registry+x", "license": "LGPL-2.1-only"},
                ]
            },
            MPL2_EXCEPTIONS,
        )
        errs = check_tauri_licenses(bad)
        self.assertEqual(len(errs), 2)

    def test_npm_requires_mit_external_and_exact_ids(self) -> None:
        summary, errs = check_npm_packages(
            {
                "gridyard-web-ui@0.1.0": {"licenses": "MIT OR Apache-2.0"},
                "zod@4.0.0": {"licenses": "MIT"},
            },
            {"zod@4.0.0"},
        )
        self.assertEqual(errs, [])
        self.assertTrue(summary["externalAllMit"])

        summary_bad, errs_bad = check_npm_packages(
            {
                "gridyard-web-ui@0.1.0": {"licenses": "MIT OR Apache-2.0"},
                "oops@1.0.0": {"licenses": "GPL-3.0"},
            },
            {"zod@4.0.0"},
        )
        self.assertFalse(summary_bad["externalAllMit"])
        self.assertEqual(len(errs_bad), 2)

    def test_npm_optional_platform_packages_cross_os(self) -> None:
        summary, errs = check_npm_packages(
            {
                "gridyard-web-ui@0.1.0": {"licenses": "MIT OR Apache-2.0"},
                "@esbuild/win32-x64@0.25.12": {"licenses": "MIT"},
                "react@19.3.1": {"licenses": "MIT"},
            },
            {"react@19.3.1"},
        )
        self.assertEqual(errs, [])
        self.assertTrue(summary["externalAllMit"])
        self.assertEqual(summary["installedLicenseChecked"], 3)

    def test_build_sbom_document_in_tempdir(self) -> None:
        with tempfile.TemporaryDirectory(prefix="gy-sbom-selftest-") as td:
            root = Path(td)
            (root / "apps/desktop-tauri/src-tauri").mkdir(parents=True)
            (root / "apps/web-ui").mkdir(parents=True)
            (root / "Cargo.lock").write_text("core\n", encoding="utf-8")
            (root / "apps/desktop-tauri/src-tauri/Cargo.lock").write_text("tauri\n", encoding="utf-8")
            (root / "apps/web-ui/package-lock.json").write_text("{}", encoding="utf-8")
            doc = build_sbom_document(
                root,
                {"packageCount": 1, "externalCount": 0, "packages": []},
                {"packageCount": 1, "externalCount": 0, "packages": [], "mpl2Exceptions": MPL2_EXCEPTIONS},
                {"installedLicenseChecked": 0, "lockfileNonOptionalCount": 0, "externalAllMit": True, "packages": []},
            )
            self.assertEqual(doc["schemaVersion"], 1)
            self.assertEqual(len(doc["sources"]["coreLockSha256"]), 64)

    def test_build_license_checker_cmd_windows_and_posix(self) -> None:
        web_ui = Path("apps/web-ui")
        win_cmd = Path("C:/tools/license-checker.cmd")
        cmd_win = build_license_checker_cmd(win_cmd, web_ui, is_windows=True)
        self.assertEqual(cmd_win, ["cmd.exe", "/c", str(win_cmd), "--json", "--start", str(web_ui)])
        win_bat = Path("C:/tools/license-checker.BAT")
        cmd_bat = build_license_checker_cmd(win_bat, web_ui, is_windows=True)
        self.assertEqual(cmd_bat, ["cmd.exe", "/c", str(win_bat), "--json", "--start", str(web_ui)])
        win_exe = Path("C:/tools/license-checker.exe")
        cmd_exe = build_license_checker_cmd(win_exe, web_ui, is_windows=True)
        self.assertEqual(cmd_exe, [str(win_exe), "--json", "--start", str(web_ui)])
        posix_checker = Path("/usr/bin/license-checker")
        cmd_posix = build_license_checker_cmd(posix_checker, web_ui, is_windows=False)
        self.assertEqual(
            cmd_posix, [str(posix_checker), "--json", "--start", str(web_ui)]
        )


def run_self_test() -> int:
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(_SelfTest)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def main() -> int:
    repo_default = Path(__file__).resolve().parents[1]
    ap = argparse.ArgumentParser(
        description="Generate unified SBOM JSON for GridYard-Next core, desktop Tauri, and web-ui."
    )
    ap.add_argument("--repo", type=Path, default=repo_default)
    ap.add_argument(
        "--output",
        type=Path,
        default=repo_default / "target/dist/linux/sbom.json",
        help="Output SBOM JSON path (default: target/dist/linux/sbom.json).",
    )
    ap.add_argument("--npm-output", type=Path, help="Optional path to save raw license-checker JSON.")
    ap.add_argument("--license-checker", type=Path, help="Explicit path to license-checker binary.")
    mode = ap.add_mutually_exclusive_group()
    mode.add_argument("--offline", action="store_true", help="Force offline cargo/npm mode.")
    mode.add_argument("--online", action="store_true", help="Disable offline flag for cargo/npm.")
    ap.add_argument(
        "--check-licenses",
        action="store_true",
        help="Fail non-zero on GUI crates in core, unapproved MPL-2.0, copyleft, or non-MIT external npm packages.",
    )
    ap.add_argument("--self-test", action="store_true", help="Run built-in unit tests and exit.")
    args = ap.parse_args()

    if args.self_test:
        return run_self_test()

    repo = args.repo.resolve()
    cargo_home, offline = resolve_cargo_home_and_offline(repo, args.offline, args.online)
    checker = resolve_license_checker(repo, args.license_checker)

    core_meta = run_cargo_metadata(repo / "Cargo.toml", cargo_home, offline)
    tauri_meta = run_cargo_metadata(
        repo / "apps/desktop-tauri/src-tauri/Cargo.toml", cargo_home, offline
    )
    core_summary = summarize_cargo(core_meta)
    tauri_summary = summarize_cargo(tauri_meta, MPL2_EXCEPTIONS)
    npm_summary, npm_violations = run_npm_licenses(repo, checker, offline, args.npm_output)

    violations: list[str] = []
    if args.check_licenses:
        violations.extend(check_core_licenses(core_summary))
        violations.extend(check_tauri_licenses(tauri_summary))
        violations.extend(npm_violations)
    elif npm_violations:
        # Always surface npm license issues even if --check-licenses wasn't set.
        violations.extend(npm_violations)

    sbom = build_sbom_document(repo, core_summary, tauri_summary, npm_summary)
    out_path = args.output.resolve()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(sbom, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    summary = {
        "out": str(out_path),
        "sizeBytes": out_path.stat().st_size,
        "sha256": sha256_file(out_path),
        "offline": offline,
        "cargoHome": str(cargo_home) if cargo_home is not None else None,
        "corePackages": core_summary["packageCount"],
        "coreExternal": core_summary["externalCount"],
        "tauriPackages": tauri_summary["packageCount"],
        "tauriExternal": tauri_summary["externalCount"],
        "npmChecked": npm_summary["installedLicenseChecked"],
        "npmLockNonOptional": npm_summary["lockfileNonOptionalCount"],
        "npmExternalAllMit": npm_summary["externalAllMit"],
        "licenseViolations": violations,
        "status": "Pass" if not violations else "Fail",
    }
    print(json.dumps(summary, indent=2, ensure_ascii=False))
    return 0 if not violations else 1


if __name__ == "__main__":
    raise SystemExit(main())
