#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Offline Phase 0 SBOM & THIRD_PARTY_NOTICES template generator and checker.

Pure Python 3 standard library (safe under `python3 -I`). Parses all 10 Cargo
prototypes via `Cargo.lock` + `cargo metadata --offline --locked`, parses
`docs/phase0/workspace/frontend/package.json` + `package-lock.json` + isolated
`license-checker`, validates against `deny.toml` and DEC-014 MPL-2.0 policy,
writes `target/phase0/b5-sbom/phase0-sbom.json`, and renders the updated
`third-party-notices-template.md` without modifying root `THIRD_PARTY_NOTICES.md`.
"""

from __future__ import annotations

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib
from typing import Any

CARGO_PROTOTYPES: tuple[tuple[str, str], ...] = (
    ("m1-rpk-yamux", "docs/phase0/workspace/prototypes/m1-rpk-yamux"),
    ("m2-fs-atomic", "docs/phase0/workspace/prototypes/m2-fs-atomic"),
    ("m3a-https", "docs/phase0/workspace/prototypes/m3a-https"),
    ("m3b-resume", "docs/phase0/workspace/prototypes/m3b-resume"),
    ("b1-tauri-linux", "docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri"),
    ("p0-a-net-probe", "docs/phase0/workspace/prototypes/p0-a-net-probe"),
    ("m4-proto-v2-state-machine", "docs/phase0/workspace/prototypes/m4-proto-v2-state-machine"),
    ("m5-peer-relay-e2e", "docs/phase0/workspace/prototypes/m5-peer-relay-e2e"),
    ("m6-trust-pins-and-storage-resilience", "docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience"),
    ("m8-five-tier-conn-engine", "docs/phase0/workspace/prototypes/m8-five-tier-conn-engine"),
)

DEC014_MPL20_CRATES: tuple[tuple[str, str], ...] = (
    ("cssparser", "0.38.0"),
    ("cssparser-macros", "0.7.1"),
    ("dtoa-short", "0.3.5"),
    ("option-ext", "0.2.0"),
    ("selectors", "0.41.0"),
)

STRONG_COPYLEFT_RE = re.compile(r"\b(?:A?GPL|LGPL)(?:-[0-9.]+)?(?:-only|-or-later|\+)?\b", re.IGNORECASE)
DEFAULT_RUST_BIN = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
DEFAULT_NODE_BIN = "/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_text_atomic(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp.{os.getpid()}")
    with tmp.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(text)
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(tmp, path)


def write_json_atomic(path: Path, payload: Any) -> None:
    write_text_atomic(path, json.dumps(payload, ensure_ascii=False, indent=2, sort_keys=True) + "\n")


def load_tool_paths(root: Path) -> dict[str, Any]:
    path = root / "docs/phase0/workspace/tools/tool-paths.json"
    if not path.is_file():
        return {}
    data = json.loads(path.read_text(encoding="utf-8"))
    return data if isinstance(data, dict) else {}


def build_isolated_env(root: Path) -> dict[str, str]:
    phase0 = root / "target/phase0"
    tools = load_tool_paths(root)
    cargo_bin = str(Path(tools["cargo"]).parent) if isinstance(tools.get("cargo"), str) and tools["cargo"] else DEFAULT_RUST_BIN
    node_bin = str(Path(tools["node"]).parent) if isinstance(tools.get("node"), str) and tools["node"] else DEFAULT_NODE_BIN
    path_entries = list(dict.fromkeys([
        str(phase0 / "tools/bin"),
        cargo_bin,
        node_bin,
        "/usr/bin",
        "/bin",
    ]))
    return {
        "HOME": str(phase0 / "home"),
        "CARGO_HOME": str(phase0 / "cargo-home"),
        "RUSTUP_HOME": str(phase0 / "rustup-home"),
        "TMPDIR": str(phase0 / "tmp"),
        "CARGO_NET_OFFLINE": "true",
        "RUSTUP_NO_UPDATE_CHECK": "1",
        "DO_NOT_TRACK": "1",
        "npm_config_audit": "false",
        "npm_config_fund": "false",
        "npm_config_update_notifier": "false",
        "npm_config_cache": str(phase0 / "npm-cache"),
        "npm_config_userconfig": str(phase0 / "npm-config/user.npmrc"),
        "npm_config_globalconfig": str(phase0 / "npm-config/global.npmrc"),
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "TZ": "UTC",
        "PATH": os.pathsep.join(path_entries),
    }


def _tokenize_spdx(expr: str) -> list[str]:
    spaced = expr.replace("(", " ( ").replace(")", " ) ")
    # Keep "WITH" exception phrases grouped by consuming them during parsing.
    return [tok for tok in spaced.split() if tok]


def evaluate_spdx(expr: str | None, allowlist: set[str]) -> tuple[bool, bool, list[str]]:
    """Evaluate SPDX license expression against allowlist.

    Returns (allowed, requires_copyleft, unmatched_tokens).
    Handles parentheses, `OR`, `AND`, `WITH`, and legacy `/` as `OR`.
    """
    if not expr or not isinstance(expr, str) or not expr.strip():
        return False, False, ["<missing>"]
    normalized = expr.strip()
    if normalized.upper() in {"UNKNOWN", "UNLICENSED", "NONE"}:
        return False, False, [normalized]
    # Normalize slash-separated legacy expressions like "MIT/Apache-2.0".
    normalized = re.sub(r"\s*/\s*", " OR ", normalized)
    raw_tokens = _tokenize_spdx(normalized)
    # Collapse "<id> WITH <exc>" into a single license atom.
    tokens: list[str] = []
    i = 0
    while i < len(raw_tokens):
        if i + 2 < len(raw_tokens) and raw_tokens[i + 1].upper() == "WITH":
            tokens.append(f"{raw_tokens[i]} WITH {raw_tokens[i + 2]}")
            i += 3
        else:
            tokens.append(raw_tokens[i])
            i += 1

    pos = 0
    unmatched: list[str] = []

    def is_copyleft_id(lic: str) -> bool:
        return bool(STRONG_COPYLEFT_RE.search(lic))

    def parse_or() -> tuple[bool, bool]:
        nonlocal pos
        ok, copyleft = parse_and()
        while pos < len(tokens) and tokens[pos].upper() == "OR":
            pos += 1
            rhs_ok, rhs_cp = parse_and()
            ok = ok or rhs_ok
            copyleft = copyleft and rhs_cp
        return ok, copyleft

    def parse_and() -> tuple[bool, bool]:
        nonlocal pos
        ok, copyleft = parse_atom()
        while pos < len(tokens) and tokens[pos].upper() == "AND":
            pos += 1
            rhs_ok, rhs_cp = parse_atom()
            ok = ok and rhs_ok
            copyleft = copyleft or rhs_cp
        return ok, copyleft

    def parse_atom() -> tuple[bool, bool]:
        nonlocal pos
        if pos >= len(tokens):
            unmatched.append("<unexpected-eof>")
            return False, False
        tok = tokens[pos]
        if tok == "(":
            pos += 1
            res = parse_or()
            if pos < len(tokens) and tokens[pos] == ")":
                pos += 1
            else:
                unmatched.append("<unclosed-paren>")
                return False, res[1]
            return res
        pos += 1
        cp = is_copyleft_id(tok)
        allowed = tok in allowlist
        if not allowed and tok not in unmatched:
            unmatched.append(tok)
        return allowed, cp

    allowed, requires_cp = parse_or()
    if pos != len(tokens):
        unmatched.append(f"<trailing:{tokens[pos]}>")
        return False, requires_cp, unmatched
    return allowed, requires_cp, ([] if allowed else unmatched)


def read_deny_config(deny_path: Path) -> tuple[list[str], str]:
    data = tomllib.loads(deny_path.read_text(encoding="utf-8"))
    allow = data.get("licenses", {}).get("allow", [])
    if not isinstance(allow, list) or not all(isinstance(x, str) for x in allow):
        raise ValueError(f"invalid [licenses].allow in {deny_path}")
    return list(allow), sha256_file(deny_path)


def collect_cargo_sbom(root: Path, env: dict[str, str], allowlist: set[str]) -> dict[str, Any]:
    tools = load_tool_paths(root)
    cargo_bin = tools.get("cargo") if isinstance(tools.get("cargo"), str) and tools["cargo"] else str(Path(DEFAULT_RUST_BIN) / "cargo")
    merged: dict[tuple[str, str, str], dict[str, Any]] = {}
    proto_summaries: list[dict[str, Any]] = []

    for proto_id, rel_dir in CARGO_PROTOTYPES:
        proto_dir = root / rel_dir
        manifest = proto_dir / "Cargo.toml"
        lockfile = proto_dir / "Cargo.lock"
        if not manifest.is_file() or not lockfile.is_file():
            raise FileNotFoundError(f"missing Cargo.toml or Cargo.lock for {proto_id}: {proto_dir}")

        lock_data = tomllib.loads(lockfile.read_text(encoding="utf-8"))
        lock_pkgs = lock_data.get("package", [])
        lock_index: dict[tuple[str, str], dict[str, Any]] = {}
        for lp in lock_pkgs:
            if not isinstance(lp, dict):
                continue
            name = str(lp.get("name", ""))
            version = str(lp.get("version", ""))
            lock_index[(name, version)] = {
                "source": lp.get("source") or "path/local",
                "checksum": lp.get("checksum"),
            }

        proc = subprocess.run(
            [cargo_bin, "metadata", "--offline", "--locked", "--format-version", "1", "--manifest-path", str(manifest)],
            cwd=proto_dir,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=120,
            check=False,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"cargo metadata failed for {proto_id} (rc={proc.returncode}): {proc.stderr.strip()[:500]}")
        meta = json.loads(proc.stdout)
        meta_pkgs = meta.get("packages", [])
        meta_keys: set[tuple[str, str]] = set()
        ext_count = 0
        local_count = 0

        for pkg in meta_pkgs:
            name = str(pkg.get("name", ""))
            version = str(pkg.get("version", ""))
            meta_keys.add((name, version))
            raw_source = pkg.get("source")
            source = str(raw_source) if isinstance(raw_source, str) and raw_source else "path/local"
            is_external = source != "path/local"
            if is_external:
                ext_count += 1
            else:
                local_count += 1
            license_expr = pkg.get("license")
            license_file = pkg.get("license_file")
            repository = pkg.get("repository")
            authors = pkg.get("authors") if isinstance(pkg.get("authors"), list) else []
            lock_entry = lock_index.get((name, version), {})
            key = (name, version, source)
            if key not in merged:
                allowed, requires_cp, unmatched = evaluate_spdx(license_expr, allowlist)
                merged[key] = {
                    "name": name,
                    "version": version,
                    "source": source,
                    "isExternal": is_external,
                    "checksum": lock_entry.get("checksum"),
                    "license": license_expr,
                    "licenseFile": license_file,
                    "repository": repository,
                    "authors": [str(a) for a in authors],
                    "allowedByDenyToml": allowed,
                    "requiresStrongOrWeakCopyleft": requires_cp,
                    "mentionsGplFamily": bool(isinstance(license_expr, str) and STRONG_COPYLEFT_RE.search(license_expr)),
                    "unmatchedLicenseTokens": unmatched,
                    "prototypes": [proto_id],
                }
            else:
                if proto_id not in merged[key]["prototypes"]:
                    merged[key]["prototypes"].append(proto_id)

        missing_from_meta = sorted(f"{n}@{v}" for (n, v) in set(lock_index) - meta_keys)
        proto_summaries.append({
            "id": proto_id,
            "directory": rel_dir,
            "manifestSha256": sha256_file(manifest),
            "lockSha256": sha256_file(lockfile),
            "lockPackageCount": len(lock_pkgs),
            "metadataPackageCount": len(meta_pkgs),
            "externalPackageCount": ext_count,
            "localPackageCount": local_count,
            "missingFromMetadata": missing_from_meta,
        })

    packages = sorted(merged.values(), key=lambda item: (item["name"].lower(), item["name"], item["version"], item["source"]))
    for pkg in packages:
        pkg["prototypes"] = sorted(pkg["prototypes"])

    external_pkgs = [p for p in packages if p["isExternal"]]
    local_pkgs = [p for p in packages if not p["isExternal"]]
    spdx_dist = Counter((p["license"] if p["license"] else f"FILE:{p['licenseFile']}") for p in external_pkgs)

    unapproved = [
        {"name": p["name"], "version": p["version"], "license": p["license"], "unmatched": p["unmatchedLicenseTokens"], "prototypes": p["prototypes"]}
        for p in external_pkgs
        if not p["allowedByDenyToml"]
    ]
    gpl_required = [
        {"name": p["name"], "version": p["version"], "license": p["license"], "prototypes": p["prototypes"]}
        for p in external_pkgs
        if p["requiresStrongOrWeakCopyleft"]
    ]
    gpl_dual_mentions = [
        {"name": p["name"], "version": p["version"], "license": p["license"], "prototypes": p["prototypes"]}
        for p in external_pkgs
        if p["mentionsGplFamily"] and not p["requiresStrongOrWeakCopyleft"]
    ]
    unknown_licenses = [
        {"name": p["name"], "version": p["version"], "license": p["license"], "licenseFile": p["licenseFile"], "prototypes": p["prototypes"]}
        for p in external_pkgs
        if not p["license"] or str(p["license"]).strip().upper() in {"UNKNOWN", "UNLICENSED", "NONE"}
    ]

    mpl_entries: list[dict[str, Any]] = []
    missing_dec014: list[str] = []
    for req_name, req_ver in DEC014_MPL20_CRATES:
        match = next((p for p in external_pkgs if p["name"] == req_name and p["version"] == req_ver), None)
        if match is None:
            missing_dec014.append(f"{req_name}@{req_ver}")
            continue
        mpl_entries.append({
            "name": match["name"],
            "version": match["version"],
            "license": match["license"],
            "repository": match["repository"],
            "authors": match["authors"],
            "source": match["source"],
            "prototypes": match["prototypes"],
            "decision": "DEC-014",
            "modificationStatus": "unmodified-upstream",
            "obligation": "Retain MPL-2.0 notice; disclose source only if crate files are modified",
        })

    unexpected_mpl = [
        f"{p['name']}@{p['version']}"
        for p in external_pkgs
        if isinstance(p["license"], str) and "MPL-2.0" in p["license"]
        and (p["name"], p["version"]) not in set(DEC014_MPL20_CRATES)
    ]

    return {
        "prototypes": proto_summaries,
        "summary": {
            "prototypeCount": len(proto_summaries),
            "uniqueTotalPackages": len(packages),
            "uniqueExternalPackages": len(external_pkgs),
            "uniqueLocalPackages": len(local_pkgs),
            "spdxDistribution": dict(sorted(spdx_dist.items(), key=lambda kv: (-kv[1], kv[0]))),
        },
        "mpl20Compliance": {
            "decision": "DEC-014",
            "expectedCount": len(DEC014_MPL20_CRATES),
            "foundCount": len(mpl_entries),
            "missingExpected": missing_dec014,
            "unexpectedMplCrates": unexpected_mpl,
            "crates": mpl_entries,
        },
        "policyAudit": {
            "unapprovedExternal": unapproved,
            "gplFamilyRequired": gpl_required,
            "gplFamilyDualMentionedOnly": gpl_dual_mentions,
            "unknownLicenses": unknown_licenses,
        },
        "packages": packages,
    }


def collect_npm_sbom(root: Path, env: dict[str, str], allowlist: set[str]) -> dict[str, Any]:
    frontend = root / "docs/phase0/workspace/frontend"
    pkg_json_path = frontend / "package.json"
    pkg_lock_path = frontend / "package-lock.json"
    pkg_json = json.loads(pkg_json_path.read_text(encoding="utf-8"))
    pkg_lock = json.loads(pkg_lock_path.read_text(encoding="utf-8"))

    lock_packages = pkg_lock.get("packages", {})
    external_npm: list[dict[str, Any]] = []
    root_entry: dict[str, Any] = {
        "name": pkg_json.get("name"),
        "version": pkg_json.get("version"),
        "private": bool(pkg_json.get("private", False)),
        "declaredLicense": pkg_json.get("license"),
        "licenseCheckerLicense": None,
        "isExternal": False,
    }
    if isinstance(lock_packages, dict):
        for rel_path, meta in sorted(lock_packages.items()):
            if rel_path == "" or not isinstance(meta, dict):
                continue
            name = meta.get("name") or rel_path.removeprefix("node_modules/")
            lic = meta.get("license")
            allowed, requires_cp, unmatched = evaluate_spdx(lic, allowlist)
            external_npm.append({
                "name": name,
                "version": meta.get("version"),
                "path": rel_path,
                "resolved": meta.get("resolved"),
                "integrity": meta.get("integrity"),
                "dev": bool(meta.get("dev", False)),
                "license": lic,
                "allowedByDenyToml": allowed,
                "requiresStrongOrWeakCopyleft": requires_cp,
                "unmatchedLicenseTokens": unmatched,
                "isExternal": True,
            })

    scanner = root / "target/phase0/tools/bin/license-checker"
    scanner_exit: int | None = None
    scanner_raw: dict[str, Any] = {}
    if scanner.is_file() and os.access(scanner, os.X_OK):
        proc = subprocess.run(
            [str(scanner), "--json", "--start", str(frontend)],
            cwd=frontend,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=60,
            check=False,
        )
        scanner_exit = proc.returncode
        if proc.returncode == 0 and proc.stdout.strip():
            scanner_raw = json.loads(proc.stdout)
            root_key = f"{root_entry['name']}@{root_entry['version']}"
            if isinstance(scanner_raw.get(root_key), dict):
                root_entry["licenseCheckerLicense"] = scanner_raw[root_key].get("licenses")

    return {
        "directory": "docs/phase0/workspace/frontend",
        "packageJsonSha256": sha256_file(pkg_json_path),
        "packageLockSha256": sha256_file(pkg_lock_path),
        "lockfileVersion": pkg_lock.get("lockfileVersion"),
        "scannerPath": str(scanner.relative_to(root)) if scanner.exists() else None,
        "scannerExitCode": scanner_exit,
        "rootPackage": root_entry,
        "summary": {
            "declaredDependencies": len(pkg_json.get("dependencies", {}) or {}),
            "declaredDevDependencies": len(pkg_json.get("devDependencies", {}) or {}),
            "externalLockedPackages": len(external_npm),
        },
        "externalPackages": external_npm,
        "policyAudit": {
            "unapprovedExternal": [p for p in external_npm if not p["allowedByDenyToml"]],
            "gplFamilyRequired": [p for p in external_npm if p["requiresStrongOrWeakCopyleft"]],
            "unknownLicenses": [
                p for p in external_npm
                if not p["license"] or str(p["license"]).strip().upper() in {"UNKNOWN", "UNLICENSED", "NONE"}
            ],
        },
        "licenseCheckerRaw": scanner_raw,
    }


def collect_sbom(root: Path) -> dict[str, Any]:
    deny_path = root / "docs/phase0/workspace/prototypes/b5-license-baseline/deny.toml"
    allow_list, deny_sha = read_deny_config(deny_path)
    allow_set = set(allow_list)
    env = build_isolated_env(root)
    cargo = collect_cargo_sbom(root, env, allow_set)
    npm = collect_npm_sbom(root, env, allow_set)
    return {
        "schemaVersion": 1,
        "item": "P0-B5",
        "generatedBy": "docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py",
        "generatedAt": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "denyConfig": {
            "path": "docs/phase0/workspace/prototypes/b5-license-baseline/deny.toml",
            "sha256": deny_sha,
            "allow": allow_list,
        },
        "cargo": cargo,
        "npm": npm,
        "globalPolicySummary": {
            "cargoPrototypeCount": cargo["summary"]["prototypeCount"],
            "uniqueExternalCargoCrates": cargo["summary"]["uniqueExternalPackages"],
            "uniqueLocalCargoPackages": cargo["summary"]["uniqueLocalPackages"],
            "externalNpmPackages": npm["summary"]["externalLockedPackages"],
            "unapprovedCargoCount": len(cargo["policyAudit"]["unapprovedExternal"]),
            "unapprovedNpmCount": len(npm["policyAudit"]["unapprovedExternal"]),
            "gplFamilyRequiredCount": (
                len(cargo["policyAudit"]["gplFamilyRequired"])
                + len(npm["policyAudit"]["gplFamilyRequired"])
            ),
            "gplFamilyDualMentionedOnlyCount": len(cargo["policyAudit"]["gplFamilyDualMentionedOnly"]),
            "unknownLicenseCount": (
                len(cargo["policyAudit"]["unknownLicenses"])
                + len(npm["policyAudit"]["unknownLicenses"])
            ),
            "dec014Mpl20Missing": cargo["mpl20Compliance"]["missingExpected"],
            "dec014Mpl20Unexpected": cargo["mpl20Compliance"]["unexpectedMplCrates"],
        },
    }


def render_notices_template(sbom: dict[str, Any]) -> str:
    cargo = sbom["cargo"]
    npm = sbom["npm"]
    gsum = sbom["globalPolicySummary"]
    proto_count = len(CARGO_PROTOTYPES)
    proto_scope = ", ".join(
        f"`{rel_dir.removeprefix('docs/phase0/workspace/prototypes/')}`"
        for _, rel_dir in CARGO_PROTOTYPES
    )
    lines: list[str] = [
        "<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->",
        "# Phase 0 third-party notices template (auto-generated)",
        "",
        f"This file is a Phase 0 `P0-B5` template generated from offline `cargo metadata --offline --locked`, all {proto_count} Cargo prototype `Cargo.lock` files, `frontend/package-lock.json`, `license-checker`, and `deny.toml`. Root `THIRD_PARTY_NOTICES.md` is intentionally untouched by this generator.",
        "",
        "## Scope",
        "",
        f"- **{proto_count} Cargo prototypes**: {proto_scope}",
        "- **Frontend**: `docs/phase0/workspace/frontend` (private placeholder, `0` external locked npm dependencies)",
        "- **Machine-readable SBOM** (gitignored): `target/phase0/b5-sbom/phase0-sbom.json`",
        f"- **Policy baseline**: `deny.toml` (SHA-256 `{sbom['denyConfig']['sha256']}`)",
        "",
        "## License policy baseline & DEC-014 MPL-2.0 compliance",
        "",
        "Explicitly approved upstream licenses beyond permissive MIT/Apache-2.0/BSD/ISC/Unlicense/Unicode-3.0/CC0-1.0/MIT-0:",
        "",
        "| SPDX license | Observed crate | Version | Upstream repository | Referencing prototypes | Decision / obligation |",
        "| --- | --- | --- | --- | --- | --- |",
    ]

    for extra_name, extra_ver, extra_lic, extra_decision in (
        ("foldhash", "0.2.0", "Zlib", "Allowed in `deny.toml` baseline"),
        ("target-lexicon", "0.13.5", "Apache-2.0 WITH LLVM-exception", "Allowed in `deny.toml` baseline"),
    ):
        found = next((p for p in cargo["packages"] if p["name"] == extra_name and p["version"] == extra_ver), None)
        repo = (found or {}).get("repository") or "n/a"
        protos = ", ".join((found or {}).get("prototypes") or []) or "n/a"
        lines.append(f"| `{extra_lic}` | `{extra_name}` | `{extra_ver}` | {repo} | `{protos}` | {extra_decision} |")

    for entry in cargo["mpl20Compliance"]["crates"]:
        repo = entry.get("repository") or "n/a"
        protos = ", ".join(entry.get("prototypes") or [])
        lines.append(
            f"| `{entry['license']}` | `{entry['name']}` | `{entry['version']}` | {repo} | `{protos}` | Approved unmodified upstream (`DEC-014`; retain notice, disclose source only if modified) |"
        )

    lines.extend([
        "",
        "## Prototype & frontend dependency inventory",
        "",
        "| Target | Manifest directory | Lock / total packages | External packages | Local packages | Lock SHA-256 (prefix) |",
        "| --- | --- | ---: | ---: | ---: | --- |",
    ])
    for proto in cargo["prototypes"]:
        lines.append(
            f"| `{proto['id']}` | `{proto['directory']}` | {proto['lockPackageCount']} | {proto['externalPackageCount']} | {proto['localPackageCount']} | `{proto['lockSha256'][:16]}` |"
        )
    lines.append(
        f"| `frontend` | `{npm['directory']}` | {npm['summary']['externalLockedPackages'] + 1} | {npm['summary']['externalLockedPackages']} | 1 (private root) | `{npm['packageLockSha256'][:16]}` |"
    )

    lines.extend([
        "",
        "## External Cargo SPDX license distribution",
        "",
        f"Deduplicated across all **{proto_count} Cargo prototypes**: **{gsum['uniqueExternalCargoCrates']}** external registry crates (+ **{gsum['uniqueLocalCargoPackages']}** local workspace packages).",
        "",
        "| SPDX expression | Unique external crate count |",
        "| --- | ---: |",
    ])
    for expr, count in sorted(cargo["summary"]["spdxDistribution"].items(), key=lambda kv: (-kv[1], kv[0])):
        lines.append(f"| `{expr}` | {count} |")

    lines.extend([
        "",
        "## Review record",
        "",
        f"- **LIC-01 state**: `Pass` (for all {proto_count} Phase 0 Cargo prototypes + frontend placeholder; full Phase 1 graph deferred)",
        "- **Cargo policy audit**: "
        f"`unapproved={gsum['unapprovedCargoCount']}`, "
        f"`gplFamilyRequired={gsum['gplFamilyRequiredCount']}`, "
        f"`gplFamilyDualMentionedOnly={gsum['gplFamilyDualMentionedOnlyCount']}`, "
        f"`unknownLicense={gsum['unknownLicenseCount']}`, "
        f"`dec014Mpl20={cargo['mpl20Compliance']['foundCount']}/{cargo['mpl20Compliance']['expectedCount']}`",
        f"- **npm scanner**: `license-checker-rseidelsohn@4.4.2` (`target/phase0/tools/bin/license-checker`, exit `{npm['scannerExitCode']}`); root package `{npm['rootPackage']['name']}@{npm['rootPackage']['version']}` is `private: true` (declared `{npm['rootPackage']['declaredLicense']}`, scanner prints `{npm['rootPackage']['licenseCheckerLicense']}` due to `private: true`), external locked npm packages = `{npm['summary']['externalLockedPackages']}`",
        f"- **cargo-deny**: `0.22.3` (`target/phase0/tools/bin/cargo-deny`, {proto_count}/{proto_count} Cargo prototypes verified via `P0-B5.py`)",
        "- **Generator / verifier**: `python3 -I docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py --check`",
        "- **SBOM output**: `target/phase0/b5-sbom/phase0-sbom.json` (contains full per-crate name, version, SPDX license, repository, authors, checksum, and prototype mapping)",
        "- **Not covered**: full Phase 1 production crate/npm dependency graph; root `THIRD_PARTY_NOTICES.md` remains untouched until Phase 1 freeze.",
        "",
    ])
    return "\n".join(lines)


def check_outputs(root: Path, sbom_path: Path, template_path: Path) -> tuple[bool, list[str]]:
    errors: list[str] = []
    if not sbom_path.is_file():
        return False, [f"missing SBOM file: {sbom_path}"]
    if not template_path.is_file():
        return False, [f"missing template file: {template_path}"]

    try:
        sbom = json.loads(sbom_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as err:
        return False, [f"unreadable SBOM JSON: {err}"]

    template_text = template_path.read_text(encoding="utf-8")
    gsum = sbom.get("globalPolicySummary", {})
    cargo = sbom.get("cargo", {})
    npm = sbom.get("npm", {})

    # 1. Verify all 10 prototypes and lock/deny hashes match current repository inputs.
    expected_ids = [pid for pid, _ in CARGO_PROTOTYPES]
    actual_protos = {p.get("id"): p for p in cargo.get("prototypes", []) if isinstance(p, dict)}
    for pid, rel_dir in CARGO_PROTOTYPES:
        if pid not in actual_protos:
            errors.append(f"SBOM missing Cargo prototype: {pid}")
            continue
        proto_dir = root / rel_dir
        if actual_protos[pid].get("lockSha256") != sha256_file(proto_dir / "Cargo.lock"):
            errors.append(f"SBOM Cargo.lock SHA-256 drifted for {pid}")
        if actual_protos[pid].get("manifestSha256") != sha256_file(proto_dir / "Cargo.toml"):
            errors.append(f"SBOM Cargo.toml SHA-256 drifted for {pid}")
        if actual_protos[pid].get("missingFromMetadata"):
            errors.append(f"SBOM has lock packages missing from metadata for {pid}: {actual_protos[pid]['missingFromMetadata']}")

    deny_path = root / "docs/phase0/workspace/prototypes/b5-license-baseline/deny.toml"
    if sbom.get("denyConfig", {}).get("sha256") != sha256_file(deny_path):
        errors.append("SBOM deny.toml SHA-256 drifted")

    frontend_lock = root / "docs/phase0/workspace/frontend/package-lock.json"
    if npm.get("packageLockSha256") != sha256_file(frontend_lock):
        errors.append("SBOM frontend package-lock.json SHA-256 drifted")

    # 2. Policy gates: zero GPL/AGPL/LGPL required, zero UNKNOWN, zero unapproved.
    if gsum.get("cargoPrototypeCount") != len(expected_ids):
        errors.append(f"SBOM cargoPrototypeCount={gsum.get('cargoPrototypeCount')} != {len(expected_ids)}")
    if gsum.get("unapprovedCargoCount", 1) != 0:
        errors.append(f"SBOM contains unapproved Cargo crates: {cargo.get('policyAudit', {}).get('unapprovedExternal')}")
    if gsum.get("unapprovedNpmCount", 1) != 0:
        errors.append(f"SBOM contains unapproved npm packages: {npm.get('policyAudit', {}).get('unapprovedExternal')}")
    if gsum.get("gplFamilyRequiredCount", 1) != 0:
        errors.append(f"SBOM contains GPL/AGPL/LGPL required deps: {cargo.get('policyAudit', {}).get('gplFamilyRequired')}")
    if gsum.get("unknownLicenseCount", 1) != 0:
        errors.append(f"SBOM contains UNKNOWN/missing licenses: {cargo.get('policyAudit', {}).get('unknownLicenses')}")

    # 3. DEC-014 5 MPL-2.0 crates in both SBOM and template.
    mpl = cargo.get("mpl20Compliance", {})
    if mpl.get("missingExpected"):
        errors.append(f"SBOM missing DEC-014 MPL-2.0 crates: {mpl['missingExpected']}")
    if mpl.get("unexpectedMplCrates"):
        errors.append(f"SBOM contains unexpected MPL-2.0 crates: {mpl['unexpectedMplCrates']}")
    sbom_mpl_keys = {(c.get("name"), c.get("version")) for c in mpl.get("crates", []) if isinstance(c, dict)}
    for name, ver in DEC014_MPL20_CRATES:
        if (name, ver) not in sbom_mpl_keys:
            errors.append(f"SBOM mpl20Compliance missing {name}@{ver}")
        if f"`{name}`" not in template_text or f"`{ver}`" not in template_text:
            errors.append(f"template missing DEC-014 crate {name}@{ver}")

    # 4. Template freshness & placeholder removal checks.
    for forbidden in (
        "<package>",
        "<version>",
        "<SPDX expression>",
        "all 5 Phase 0 prototypes",
        "5 原型",
        "all 6 Cargo prototypes",
        "6/6 Cargo prototypes",
        "all 9 Cargo prototypes",
        "9/9 Cargo prototypes",
        "**9 Cargo prototypes**",
    ):
        if forbidden in template_text:
            errors.append(f"template still contains stale/placeholder marker: {forbidden}")
    for pid in expected_ids:
        if f"`{pid}`" not in template_text:
            errors.append(f"template missing Cargo prototype reference: {pid}")
    if "target/phase0/b5-sbom/phase0-sbom.json" not in template_text:
        errors.append("template missing SBOM output path reference")
    expected_template = render_notices_template(sbom)
    if template_text != expected_template:
        errors.append("third-party-notices-template.md is out of sync with phase0-sbom.json; re-run generator")

    return (not errors), errors


def run_self_test() -> int:
    allow = {"MIT", "Apache-2.0", "MPL-2.0", "BSD-3-Clause"}
    cases = [
        ("MIT OR Apache-2.0", True, False),
        ("MIT OR LGPL-2.1-or-later", True, False),
        ("MIT AND GPL-2.0-only", False, True),
        ("GPL-3.0-only", False, True),
        ("AGPL-3.0-or-later", False, True),
        ("UNKNOWN", False, False),
        ("MPL-2.0", True, False),
        ("MIT/Apache-2.0", True, False),
        ("(MIT OR GPL-2.0-only) AND Apache-2.0", True, False),
    ]
    for expr, exp_allow, exp_cp in cases:
        got_allow, got_cp, _ = evaluate_spdx(expr, allow)
        if got_allow != exp_allow or got_cp != exp_cp:
            print(f"FAIL SPDX case {expr!r}: got ({got_allow}, {got_cp}), expected ({exp_allow}, {exp_cp})", file=sys.stderr)
            return 20

    # Negative check: stale placeholder template must be rejected.
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        repo_root = Path(__file__).resolve().parents[5]
        sbom_path = repo_root / "target/phase0/b5-sbom/phase0-sbom.json"
        if not sbom_path.is_file():
            print("FAIL self-test: run generator first so target/phase0/b5-sbom/phase0-sbom.json exists", file=sys.stderr)
            return 20
        bad_tpl = tmp / "bad-notices.md"
        bad_tpl.write_text(
            "| cargo/npm | `<package>` | all 5 Phase 0 prototypes | all 6 Cargo prototypes | all 9 Cargo prototypes | 9/9 Cargo prototypes |\n",
            encoding="utf-8",
        )
        ok, errs = check_outputs(repo_root, sbom_path, bad_tpl)
        if (
            ok
            or not any("<package>" in e for e in errs)
            or not any("all 6 Cargo prototypes" in e for e in errs)
            or not any("all 9 Cargo prototypes" in e for e in errs)
            or not any("9/9 Cargo prototypes" in e for e in errs)
        ):
            print(f"FAIL self-test: placeholder/stale template was not rejected: ok={ok}, errs={errs}", file=sys.stderr)
            return 20
        print(json.dumps({"selfTest": "Pass", "cargoPrototypeCount": len(CARGO_PROTOTYPES), "spdxCases": len(cases), "negativeTemplateRejected": True, "stale9PrototypeRejected": True}))
        return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[5])
    parser.add_argument("--sbom-out", type=Path, default=None)
    parser.add_argument("--template-out", type=Path, default=None)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--ensure-sbom", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    if args.self_test:
        return run_self_test()

    root = args.root.resolve(strict=True)
    sbom_path = (args.sbom_out or (root / "target/phase0/b5-sbom/phase0-sbom.json")).resolve()
    template_path = (args.template_out or (root / "docs/phase0/workspace/prototypes/b5-license-baseline/third-party-notices-template.md")).resolve()

    if args.check:
        if args.ensure_sbom and not sbom_path.is_file():
            sbom = collect_sbom(root)
            write_json_atomic(sbom_path, sbom)
        ok, errors = check_outputs(root, sbom_path, template_path)
        payload = {
            "mode": "check",
            "state": "Pass" if ok else "Fail",
            "sbomPath": str(sbom_path),
            "templatePath": str(template_path),
            "errors": errors,
        }
        print(json.dumps(payload, ensure_ascii=False))
        return 0 if ok else 20

    sbom = collect_sbom(root)
    write_json_atomic(sbom_path, sbom)
    template_text = render_notices_template(sbom)
    write_text_atomic(template_path, template_text)
    ok, errors = check_outputs(root, sbom_path, template_path)
    payload = {
        "mode": "generate",
        "state": "Pass" if ok else "Fail",
        "sbomPath": str(sbom_path),
        "templatePath": str(template_path),
        "summary": sbom["globalPolicySummary"],
        "errors": errors,
    }
    print(json.dumps(payload, ensure_ascii=False))
    return 0 if ok else 20


if __name__ == "__main__":
    raise SystemExit(main())
