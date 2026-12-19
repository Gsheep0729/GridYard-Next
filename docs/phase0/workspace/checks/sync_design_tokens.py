#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Deterministic design token compiler and drift checker for GridYard-Next.

Reads docs/design/tokens.json (single source of truth) and deterministically
generates/verifies:
  - docs/design/tokens.css
  - docs/design/tokens.generated.ts

Pure Python standard library (compatible with `python3 -I`).
Exit codes:
  0  - Pass / generated cleanly
  20 - Drift, schema error, duplicate token, dual-block divergence, or external URL
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
from typing import Any

EXIT_PASS = 0
EXIT_FAIL = 20
SVG_NS_EXEMPTION = "http://www.w3.org/2000/svg"
TOKENS_JSON_REL = "docs/design/tokens.json"
TOKENS_CSS_REL = "docs/design/tokens.css"
TOKENS_TS_REL = "docs/design/tokens.generated.ts"

_DURATION_RE = re.compile(r"^([0-9]+(?:\.[0-9]+)?)(ms|s)$")
_URL_RE = re.compile(r"https?://[^\s\"'`<>()\\]+", flags=re.I)
_CSS_IMPORT_EXT_RE = re.compile(
    r"""@import\s+(?:url\(\s*)?['"]?(https?:|//)[^'")\s;]+""",
    flags=re.I,
)
_PROTO_REL_CSS_RE = re.compile(
    r"""(?:url\(\s*['"]?|@import\s+['"]?|["'])(//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+(?:[/?#][^'"\s)>]*)?)""",
    flags=re.I,
)
_TS_STR_RE = re.compile(r'"((?:\\.|[^"\\])*)"|\'((?:\\.|[^\'\\])*)\'')
_TS_CONST_VERSION_RE = re.compile(
    r'export\s+const\s+TOKEN_SCHEMA_VERSION\s*=\s*"((?:\\.|[^"\\])*)"\s+as\s+const\s*;'
)
_TS_CONST_OBJ_TEMPLATE = (
    r"export\s+const\s+{name}\s*=\s*\{{(.*?)\}}\s+as\s+const\s*;"
)
_TRAILING_COMMA_RE = re.compile(r",(\s*})")


@dataclass(frozen=True)
class TokenModel:
    schema_version: str
    license_id: str
    prim_color: dict[str, str]
    prim_rest: dict[str, str]
    motion_dur_vars: dict[str, str]
    motion_ease_vars: dict[str, str]
    motion_durations_ms: dict[str, int | float]
    motion_easings: dict[str, str]
    sem_light: dict[str, str]
    sem_dark: dict[str, str]
    component: dict[str, str]
    root_vars: dict[str, str]
    bal_light: dict[str, str]
    bal_dark: dict[str, str]
    sol_light: dict[str, str]
    sol_dark: dict[str, str]
    con_light: dict[str, str]
    con_dark: dict[str, str]
    rm_overrides: dict[str, str]
    rm_preserved: dict[str, str]


def default_repo_root() -> Path:
    return Path(__file__).resolve().parents[4]


def sha256_hex(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def norm_ws(text: str) -> str:
    return re.sub(r"\s+", " ", text).strip()


def atomic_write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{path.name}.",
        suffix=".tmp",
        dir=str(path.parent),
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(text)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp_name, path)
    except Exception:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


# ---------------------------------------------------------------------------
# Minimal CSS comment stripper & rule parser (stdlib only)
# ---------------------------------------------------------------------------


def strip_css_comments(text: str) -> str:
    out: list[str] = []
    i = 0
    n = len(text)
    quote: str | None = None
    while i < n:
        ch = text[i]
        if quote is not None:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(text[i + 1])
                i += 2
                continue
            if ch == quote:
                quote = None
            i += 1
            continue
        if ch in ("'", '"'):
            quote = ch
            out.append(ch)
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            end = text.find("*/", i + 2)
            if end == -1:
                break
            out.append("\n" * text[i : end + 2].count("\n"))
            i = end + 2
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def split_top_level(text: str, sep: str) -> list[str]:
    parts: list[str] = []
    buf: list[str] = []
    depth = 0
    quote: str | None = None
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if quote is not None:
            buf.append(ch)
            if ch == "\\" and i + 1 < n:
                buf.append(text[i + 1])
                i += 2
                continue
            if ch == quote:
                quote = None
            i += 1
            continue
        if ch in ("'", '"'):
            quote = ch
            buf.append(ch)
        elif ch == "(":
            depth += 1
            buf.append(ch)
        elif ch == ")":
            depth = max(0, depth - 1)
            buf.append(ch)
        elif ch == sep and depth == 0:
            parts.append("".join(buf))
            buf = []
        else:
            buf.append(ch)
        i += 1
    parts.append("".join(buf))
    return parts


def parse_css_rules(css_nc: str) -> list[dict[str, Any]]:
    rules: list[dict[str, Any]] = []

    def walk(segment: str, context: tuple[str, ...]) -> None:
        i = 0
        n = len(segment)
        header_start = 0
        quote: str | None = None
        while i < n:
            ch = segment[i]
            if quote is not None:
                if ch == "\\" and i + 1 < n:
                    i += 2
                    continue
                if ch == quote:
                    quote = None
                i += 1
                continue
            if ch in ("'", '"'):
                quote = ch
                i += 1
                continue
            if ch == ";":
                # Skip top-level at-statement such as @charset / @import.
                if segment[header_start:i].strip().startswith("@"):
                    header_start = i + 1
                i += 1
                continue
            if ch == "{":
                header = norm_ws(segment[header_start:i])
                depth = 1
                j = i + 1
                inner_quote: str | None = None
                while j < n and depth > 0:
                    c = segment[j]
                    if inner_quote is not None:
                        if c == "\\" and j + 1 < n:
                            j += 2
                            continue
                        if c == inner_quote:
                            inner_quote = None
                        j += 1
                        continue
                    if c in ("'", '"'):
                        inner_quote = c
                    elif c == "{":
                        depth += 1
                    elif c == "}":
                        depth -= 1
                    j += 1
                body = segment[i + 1 : j - 1] if depth == 0 else segment[i + 1 :]
                if header.startswith("@"):
                    walk(body, context + (header,))
                elif header:
                    rules.append(
                        {"context": context, "selector": header, "body": body}
                    )
                header_start = j
                i = j
                continue
            i += 1

    walk(css_nc, ())
    return rules


def parse_declarations(body: str) -> list[tuple[str, str]]:
    decls: list[tuple[str, str]] = []
    for raw in split_top_level(body, ";"):
        item = raw.strip()
        if not item or ":" not in item:
            continue
        prop, val = item.split(":", 1)
        decls.append((prop.strip(), norm_ws(val)))
    return decls


def normalized_body_lines(body: str) -> list[str]:
    return [f"{k}: {v};" for k, v in parse_declarations(body)]


# ---------------------------------------------------------------------------
# External URL cleanliness scanner
# ---------------------------------------------------------------------------


def scan_text_for_external_urls(text: str, rel: str, ext: str) -> list[str]:
    errors: list[str] = []
    for match in _URL_RE.finditer(text):
        cleaned = match.group(0).rstrip(";,")
        if cleaned != SVG_NS_EXEMPTION:
            line_no = text.count("\n", 0, match.start()) + 1
            errors.append(f"{rel}:{line_no}: forbidden external URL {cleaned!r}")
    if ext == ".css":
        css_nc = strip_css_comments(text)
        for match in _CSS_IMPORT_EXT_RE.finditer(css_nc):
            line_no = css_nc.count("\n", 0, match.start()) + 1
            errors.append(
                f"{rel}:{line_no}: forbidden external @import {match.group(0)!r}"
            )
        for match in _PROTO_REL_CSS_RE.finditer(css_nc):
            line_no = css_nc.count("\n", 0, match.start()) + 1
            errors.append(
                f"{rel}:{line_no}: forbidden protocol-relative URL {match.group(1)!r}"
            )
    elif ext == ".ts":
        for match in _TS_STR_RE.finditer(text):
            lit = match.group(1) if match.group(1) is not None else match.group(2)
            if re.match(r"^//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", lit):
                line_no = text.count("\n", 0, match.start()) + 1
                errors.append(
                    f"{rel}:{line_no}: forbidden protocol-relative URL in TS string {lit!r}"
                )
            elif re.search(
                r"url\(\s*['\"]?//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", lit, flags=re.I
            ):
                line_no = text.count("\n", 0, match.start()) + 1
                errors.append(
                    f"{rel}:{line_no}: forbidden protocol-relative CSS url() in TS string {lit!r}"
                )
    return errors


# ---------------------------------------------------------------------------
# Token model loading & validation
# ---------------------------------------------------------------------------


def collect_ordered_tokens(
    node: Any, out: dict[str, str], label: str, errors: list[str]
) -> None:
    if isinstance(node, dict):
        if "cssVar" in node and "cssValue" in node:
            key = str(node["cssVar"]).strip()
            val = str(node["cssValue"]).strip()
            if not key.startswith("--"):
                errors.append(f"{label}: invalid cssVar {key!r} (must start with '--')")
                return
            if not val:
                errors.append(f"{label}: empty cssValue for {key!r}")
                return
            if key in out:
                errors.append(
                    f"{label}: duplicate cssVar {key!r} ({out[key]!r} vs {val!r})"
                )
                return
            out[key] = val
            return
        for child in node.values():
            collect_ordered_tokens(child, out, label, errors)
    elif isinstance(node, list):
        for child in node:
            collect_ordered_tokens(child, out, label, errors)


def collect_str_map(node: Any, label: str, errors: list[str]) -> dict[str, str]:
    if not isinstance(node, dict) or not node:
        errors.append(f"{label}: must be a non-empty object")
        return {}
    out: dict[str, str] = {}
    for k, v in node.items():
        if not isinstance(k, str) or not k.strip().startswith("--"):
            errors.append(f"{label}: invalid CSS var key {k!r}")
            continue
        if not isinstance(v, str) or not v.strip():
            errors.append(f"{label}: invalid CSS var value for {k!r}: {v!r}")
            continue
        out[k.strip()] = v.strip()
    return out


def parse_duration_ms(raw: str, key: str, errors: list[str]) -> int | float:
    m = _DURATION_RE.match(raw.strip())
    if not m:
        errors.append(f"motion.durations.{key}: invalid duration {raw!r}")
        return 0
    num = float(m.group(1))
    unit = m.group(2)
    ms = num * 1000.0 if unit == "s" else num
    if ms.is_integer():
        return int(ms)
    return round(ms, 6)


def _require_dict(parent: Any, key: str, path: str, errors: list[str]) -> dict[str, Any]:
    if not isinstance(parent, dict) or not isinstance(parent.get(key), dict):
        errors.append(f"missing required object {path}")
        return {}
    return parent[key]


def _require_header_str(meta: dict[str, Any], key: str, errors: list[str]) -> str:
    val = meta.get(key)
    if not isinstance(val, str) or not val.strip():
        errors.append(f"meta.{key}: must be a non-empty string")
        return ""
    s = val.strip()
    if "*/" in s or "\n" in s or "\r" in s:
        errors.append(f"meta.{key}: forbidden comment/newline sequence in {s!r}")
        return ""
    return s


def load_token_model(tokens_data: Any) -> tuple[TokenModel | None, list[str]]:
    errors: list[str] = []
    if not isinstance(tokens_data, dict):
        return None, ["tokens.json root must be an object"]

    meta = _require_dict(tokens_data, "meta", "meta", errors)
    primitive = _require_dict(tokens_data, "primitive", "primitive", errors)
    semantic = _require_dict(tokens_data, "semantic", "semantic", errors)
    motion = _require_dict(tokens_data, "motion", "motion", errors)
    component_node = _require_dict(tokens_data, "component", "component", errors)

    schema_version = _require_header_str(meta, "schemaVersion", errors)
    license_id = _require_header_str(meta, "license", errors)

    prim_color: dict[str, str] = {}
    if "color" in primitive:
        collect_ordered_tokens(primitive["color"], prim_color, "primitive.color", errors)
    else:
        errors.append("missing required object primitive.color")

    prim_rest: dict[str, str] = {}
    for k, v in primitive.items():
        if k != "color":
            collect_ordered_tokens(v, prim_rest, f"primitive.{k}", errors)

    durations_node = _require_dict(motion, "durations", "motion.durations", errors)
    easings_node = _require_dict(motion, "easings", "motion.easings", errors)
    rm_node = _require_dict(motion, "reducedMotion", "motion.reducedMotion", errors)

    motion_dur_vars: dict[str, str] = {}
    motion_durations_ms: dict[str, int | float] = {}
    for k, v in durations_node.items():
        if not isinstance(v, dict) or "cssVar" not in v or "cssValue" not in v:
            errors.append(f"motion.durations.{k}: missing cssVar/cssValue")
            continue
        css_var = str(v["cssVar"]).strip()
        css_val = str(v["cssValue"]).strip()
        if css_var in motion_dur_vars:
            errors.append(f"motion.durations: duplicate cssVar {css_var!r}")
        else:
            motion_dur_vars[css_var] = css_val
        motion_durations_ms[k] = parse_duration_ms(css_val, k, errors)

    motion_ease_vars: dict[str, str] = {}
    motion_easings: dict[str, str] = {}
    for k, v in easings_node.items():
        if not isinstance(v, dict) or "cssVar" not in v or "cssValue" not in v:
            errors.append(f"motion.easings.{k}: missing cssVar/cssValue")
            continue
        css_var = str(v["cssVar"]).strip()
        css_val = str(v["cssValue"]).strip()
        if css_var in motion_ease_vars:
            errors.append(f"motion.easings: duplicate cssVar {css_var!r}")
        else:
            motion_ease_vars[css_var] = css_val
        motion_easings[k] = css_val

    sem_light_node = _require_dict(semantic, "light", "semantic.light", errors)
    sem_dark_node = _require_dict(semantic, "dark", "semantic.dark", errors)
    sem_light: dict[str, str] = {}
    sem_dark: dict[str, str] = {}
    collect_ordered_tokens(sem_light_node, sem_light, "semantic.light", errors)
    collect_ordered_tokens(sem_dark_node, sem_dark, "semantic.dark", errors)

    component: dict[str, str] = {}
    collect_ordered_tokens(component_node, component, "component", errors)

    # Combine :root layers in canonical order and forbid cross-layer duplicates.
    root_vars: dict[str, str] = {}
    for section_name, section_map in (
        ("primitive.color", prim_color),
        ("primitive.rest", prim_rest),
        ("motion.durations", motion_dur_vars),
        ("motion.easings", motion_ease_vars),
        ("semantic.light", sem_light),
        ("component", component),
    ):
        for k, v in section_map.items():
            if k in root_vars:
                errors.append(
                    f":root cross-layer duplicate cssVar {k!r} in {section_name} "
                    f"({root_vars[k]!r} vs {v!r})"
                )
            else:
                root_vars[k] = v

    mat_node = _require_dict(
        semantic, "materialOverrides", "semantic.materialOverrides", errors
    )
    bal_node = _require_dict(
        mat_node, "balanced", "semantic.materialOverrides.balanced", errors
    )
    sol_node = _require_dict(
        mat_node, "solid", "semantic.materialOverrides.solid", errors
    )
    con_node = _require_dict(
        semantic, "contrastMore", "semantic.contrastMore", errors
    )

    bal_light = collect_str_map(
        bal_node.get("light"), "semantic.materialOverrides.balanced.light", errors
    )
    bal_dark = collect_str_map(
        bal_node.get("dark"), "semantic.materialOverrides.balanced.dark", errors
    )
    sol_light = collect_str_map(
        sol_node.get("light"), "semantic.materialOverrides.solid.light", errors
    )
    sol_dark = collect_str_map(
        sol_node.get("dark"), "semantic.materialOverrides.solid.dark", errors
    )
    con_light = collect_str_map(
        con_node.get("light"), "semantic.contrastMore.light", errors
    )
    con_dark = collect_str_map(
        con_node.get("dark"), "semantic.contrastMore.dark", errors
    )
    rm_overrides = collect_str_map(
        rm_node.get("overrides"), "motion.reducedMotion.overrides", errors
    )
    rm_preserved = collect_str_map(
        rm_node.get("preserved"), "motion.reducedMotion.preserved", errors
    )

    if errors:
        return None, errors

    return (
        TokenModel(
            schema_version=schema_version,
            license_id=license_id,
            prim_color=prim_color,
            prim_rest=prim_rest,
            motion_dur_vars=motion_dur_vars,
            motion_ease_vars=motion_ease_vars,
            motion_durations_ms=motion_durations_ms,
            motion_easings=motion_easings,
            sem_light=sem_light,
            sem_dark=sem_dark,
            component=component,
            root_vars=root_vars,
            bal_light=bal_light,
            bal_dark=bal_dark,
            sol_light=sol_light,
            sol_dark=sol_dark,
            con_light=con_light,
            con_dark=con_dark,
            rm_overrides=rm_overrides,
            rm_preserved=rm_preserved,
        ),
        [],
    )


# ---------------------------------------------------------------------------
# Deterministic renderers
# ---------------------------------------------------------------------------


def _fmt_css_decls(mapping: dict[str, str], indent: str) -> str:
    return "\n".join(f"{indent}{k}: {v};" for k, v in mapping.items())


def render_tokens_css(model: TokenModel) -> str:
    motion_vars = {**model.motion_dur_vars, **model.motion_ease_vars}
    return "\n".join(
        [
            f"/* GridYard-Next Design Tokens (SPDX-License-Identifier: {model.license_id})",
            f" * Source of truth: {TOKENS_JSON_REL} (schemaVersion {model.schema_version})",
            " * Offline-only: zero external URLs, zero external imports, pure custom properties.",
            " */",
            "",
            ":root {",
            "  /* ===== Layer 1: Primitive Color Palette ===== */",
            _fmt_css_decls(model.prim_color, "  "),
            "",
            "  /* ===== Layer 1: Spacing, Radii, Typography, Layout & Z-Index ===== */",
            _fmt_css_decls(model.prim_rest, "  "),
            "",
            "  /* ===== Motion Contract (aligned with 02-motion-and-interaction-spec.md) ===== */",
            _fmt_css_decls(motion_vars, "  "),
            "",
            "  /* ===== Layer 2: Semantic Tokens (Light Default) ===== */",
            _fmt_css_decls(model.sem_light, "  "),
            "",
            "  /* ===== Layer 3: Component Tokens ===== */",
            _fmt_css_decls(model.component, "  "),
            "}",
            "",
            "/* ===== Explicit Dark Theme ===== */",
            ':root[data-theme="dark"] {',
            _fmt_css_decls(model.sem_dark, "  "),
            "}",
            "",
            "/* ===== System Dark Theme (when user has not pinned light) ===== */",
            "@media (prefers-color-scheme: dark) {",
            '  :root:not([data-theme="light"]) {',
            _fmt_css_decls(model.sem_dark, "    "),
            "  }",
            "}",
            "",
            "/* ===== Material Tier B: Balanced Blur (Linux GPU / Desktop Browsers) ===== */",
            ':root[data-material="balanced"] {',
            _fmt_css_decls(model.bal_light, "  "),
            "}",
            ':root[data-theme="dark"][data-material="balanced"] {',
            _fmt_css_decls(model.bal_dark, "  "),
            "}",
            "@media (prefers-color-scheme: dark) {",
            '  :root:not([data-theme="light"])[data-material="balanced"] {',
            _fmt_css_decls(model.bal_dark, "    "),
            "  }",
            "}",
            "",
            "/* ===== Material Tier C: Solid Fallback (WEBKIT_DISABLE_DMABUF_RENDERER=1 / Low Perf) ===== */",
            ':root[data-material="solid"] {',
            _fmt_css_decls(model.sol_light, "  "),
            "}",
            ':root[data-theme="dark"][data-material="solid"] {',
            _fmt_css_decls(model.sol_dark, "  "),
            "}",
            "@media (prefers-color-scheme: dark) {",
            '  :root:not([data-theme="light"])[data-material="solid"] {',
            _fmt_css_decls(model.sol_dark, "    "),
            "  }",
            "}",
            "",
            "@media (prefers-reduced-transparency: reduce) {",
            "  :root {",
            _fmt_css_decls(model.sol_light, "    "),
            "  }",
            '  :root[data-theme="dark"] {',
            _fmt_css_decls(model.sol_dark, "    "),
            "  }",
            "}",
            "@media (prefers-reduced-transparency: reduce) and (prefers-color-scheme: dark) {",
            '  :root:not([data-theme="light"]) {',
            _fmt_css_decls(model.sol_dark, "    "),
            "  }",
            "}",
            "",
            "/* ===== Increased Contrast ===== */",
            ':root[data-contrast="more"] {',
            _fmt_css_decls(model.con_light, "  "),
            "}",
            ':root[data-theme="dark"][data-contrast="more"] {',
            _fmt_css_decls(model.con_dark, "  "),
            "}",
            "@media (prefers-color-scheme: dark) {",
            '  :root:not([data-theme="light"])[data-contrast="more"] {',
            _fmt_css_decls(model.con_dark, "    "),
            "  }",
            "}",
            "@media (prefers-contrast: more) {",
            "  :root {",
            _fmt_css_decls(model.con_light, "    "),
            "  }",
            '  :root[data-theme="dark"] {',
            _fmt_css_decls(model.con_dark, "    "),
            "  }",
            "}",
            "@media (prefers-contrast: more) and (prefers-color-scheme: dark) {",
            '  :root:not([data-theme="light"]) {',
            _fmt_css_decls(model.con_dark, "    "),
            "  }",
            "}",
            "",
            "/* ===== Reduced Motion (preserves --gy-dur-countdown security timer) ===== */",
            ':root[data-reduced-motion="true"] {',
            _fmt_css_decls(model.rm_overrides, "  "),
            "}",
            "@media (prefers-reduced-motion: reduce) {",
            "  :root {",
            _fmt_css_decls(model.rm_overrides, "    "),
            "  }",
            "}",
            "",
        ]
    )


def _fmt_ts_object(mapping: dict[str, Any]) -> str:
    return json.dumps(mapping, ensure_ascii=False, indent=2)


def render_tokens_ts(model: TokenModel) -> str:
    return "\n".join(
        [
            f"// SPDX-License-Identifier: {model.license_id}",
            "// DO NOT EDIT — generated by docs/phase0/workspace/checks/sync_design_tokens.py from docs/design/tokens.json",
            "// Offline-only: zero external URLs, zero external imports, strict TypeScript.",
            "",
            f"export const TOKEN_SCHEMA_VERSION = {json.dumps(model.schema_version, ensure_ascii=False)} as const;",
            "",
            f"export const CSS_ROOT_VARS = {_fmt_ts_object(model.root_vars)} as const;",
            "",
            f"export const CSS_DARK_VARS = {_fmt_ts_object(model.sem_dark)} as const;",
            "",
            f"export const MOTION_DURATIONS_MS = {_fmt_ts_object(model.motion_durations_ms)} as const;",
            "",
            f"export const MOTION_EASINGS = {_fmt_ts_object(model.motion_easings)} as const;",
            "",
            f"export const MOTION_REDUCED_OVERRIDES = {_fmt_ts_object(model.rm_overrides)} as const;",
            "",
            f"export const MOTION_REDUCED_PRESERVED = {_fmt_ts_object(model.rm_preserved)} as const;",
            "",
            "export type CssRootVarName = keyof typeof CSS_ROOT_VARS;",
            "export type CssDarkVarName = keyof typeof CSS_DARK_VARS;",
            "export type MotionDurationKey = keyof typeof MOTION_DURATIONS_MS;",
            "export type MotionEasingKey = keyof typeof MOTION_EASINGS;",
            "",
        ]
    )


# ---------------------------------------------------------------------------
# Diff & verification helpers
# ---------------------------------------------------------------------------


def _compare_maps(
    label: str,
    expected: dict[str, Any],
    actual: dict[str, Any],
    errors: list[str],
) -> None:
    exp_keys = set(expected)
    act_keys = set(actual)
    for missing in sorted(exp_keys - act_keys):
        errors.append(f"{label}: missing key {missing} (expected {expected[missing]!r})")
    for extra in sorted(act_keys - exp_keys):
        errors.append(f"{label}: extra key {extra} (actual {actual[extra]!r})")
    for shared in sorted(exp_keys & act_keys):
        if expected[shared] != actual[shared] or type(expected[shared]) is not type(
            actual[shared]
        ):
            errors.append(
                f"{label}: value mismatch for {shared} "
                f"(expected={expected[shared]!r}, actual={actual[shared]!r})"
            )


def _first_line_diff(expected: str, actual: str) -> str:
    exp_lines = expected.splitlines()
    act_lines = actual.splitlines()
    limit = max(len(exp_lines), len(act_lines))
    for idx in range(limit):
        e = exp_lines[idx] if idx < len(exp_lines) else "<EOF>"
        a = act_lines[idx] if idx < len(act_lines) else "<EOF>"
        if e != a:
            return f"first diff at line {idx + 1}: expected={e!r}, actual={a!r}"
    return "line endings or trailing newline differ"


def _parse_ts_const_object(
    ts_text: str, name: str, errors: list[str]
) -> dict[str, Any] | None:
    pat = re.compile(_TS_CONST_OBJ_TEMPLATE.format(name=re.escape(name)), flags=re.S)
    match = pat.search(ts_text)
    if not match:
        errors.append(f"{TOKENS_TS_REL}: missing exported constant {name}")
        return None
    raw_obj = "{" + match.group(1) + "}"
    cleaned = _TRAILING_COMMA_RE.sub(r"\1", raw_obj)
    try:
        parsed = json.loads(cleaned)
    except json.JSONDecodeError as exc:
        errors.append(f"{TOKENS_TS_REL}: failed to parse {name} object literal: {exc}")
        return None
    if not isinstance(parsed, dict):
        errors.append(f"{TOKENS_TS_REL}: {name} is not an object literal")
        return None
    return parsed


def _load_and_render(
    root: Path,
) -> tuple[TokenModel | None, str, str, list[str]]:
    json_path = root / TOKENS_JSON_REL
    if not json_path.is_file():
        return None, "", "", [f"missing {TOKENS_JSON_REL}"]
    json_text = json_path.read_text(encoding="utf-8")
    errors = scan_text_for_external_urls(json_text, TOKENS_JSON_REL, ".json")
    try:
        tokens_data = json.loads(json_text)
    except json.JSONDecodeError as exc:
        errors.append(f"invalid {TOKENS_JSON_REL}: {exc}")
        return None, "", "", errors
    model, model_errors = load_token_model(tokens_data)
    errors.extend(model_errors)
    if model is None:
        return None, "", "", errors
    css_expected = render_tokens_css(model)
    ts_expected = render_tokens_ts(model)
    errors.extend(scan_text_for_external_urls(css_expected, TOKENS_CSS_REL, ".css"))
    errors.extend(scan_text_for_external_urls(ts_expected, TOKENS_TS_REL, ".ts"))
    return model, css_expected, ts_expected, errors


def generate_tokens(root: Path) -> tuple[int, dict[str, Any]]:
    model, css_text, ts_text, errors = _load_and_render(root)
    if model is None or errors:
        return EXIT_FAIL, {
            "mode": "generate",
            "status": "Fail",
            "errors": errors,
        }
    css_path = root / TOKENS_CSS_REL
    ts_path = root / TOKENS_TS_REL
    atomic_write_text(css_path, css_text)
    atomic_write_text(ts_path, ts_text)
    return EXIT_PASS, {
        "mode": "generate",
        "status": "Pass",
        "schemaVersion": model.schema_version,
        "rootVarCount": len(model.root_vars),
        "darkVarCount": len(model.sem_dark),
        "motionDurationCount": len(model.motion_durations_ms),
        "cssPath": TOKENS_CSS_REL,
        "cssBytes": len(css_text.encode("utf-8")),
        "cssSha256": sha256_hex(css_text),
        "tsPath": TOKENS_TS_REL,
        "tsBytes": len(ts_text.encode("utf-8")),
        "tsSha256": sha256_hex(ts_text),
        "errors": [],
    }


def _norm_ctx(ctx: tuple[str, ...]) -> tuple[str, ...]:
    return tuple(norm_ws(c).lower() for c in ctx)


def check_tokens(root: Path) -> tuple[int, dict[str, Any]]:
    model, css_expected, ts_expected, errors = _load_and_render(root)
    if model is None:
        return EXIT_FAIL, {
            "mode": "check",
            "status": "Fail",
            "errors": errors,
        }

    css_path = root / TOKENS_CSS_REL
    ts_path = root / TOKENS_TS_REL
    dark_blocks_verbatim_equal = False
    css_sha_actual = ""
    ts_sha_actual = ""

    # --- Verify docs/design/tokens.css ---
    if not css_path.is_file():
        errors.append(f"missing {TOKENS_CSS_REL}")
    else:
        css_actual = css_path.read_text(encoding="utf-8")
        css_sha_actual = sha256_hex(css_actual)
        errors.extend(scan_text_for_external_urls(css_actual, TOKENS_CSS_REL, ".css"))
        rules = parse_css_rules(strip_css_comments(css_actual))

        def collect_css_block(
            ctx_expected: tuple[str, ...], selector_exact: str, label: str
        ) -> tuple[dict[str, str], list[tuple[str, str]], list[str], int]:
            mapping: dict[str, str] = {}
            ordered: list[tuple[str, str]] = []
            lines: list[str] = []
            hits = 0
            for rule in rules:
                if (
                    _norm_ctx(rule["context"]) == ctx_expected
                    and rule["selector"] == selector_exact
                ):
                    hits += 1
                    decls = [
                        (k, v)
                        for (k, v) in parse_declarations(rule["body"])
                        if k.startswith("--")
                    ]
                    for k, v in decls:
                        if k in mapping and mapping[k] != v:
                            errors.append(
                                f"{label}: duplicate CSS var {k!r}: {mapping[k]!r} vs {v!r}"
                            )
                        mapping[k] = v
                    ordered.extend(decls)
                    lines.extend(normalized_body_lines(rule["body"]))
            if hits == 0:
                errors.append(f"{TOKENS_CSS_REL}: missing block {label}")
            return mapping, ordered, lines, hits

        ctx_top: tuple[str, ...] = ()
        ctx_dark = ("@media (prefers-color-scheme: dark)",)
        ctx_red_trans = ("@media (prefers-reduced-transparency: reduce)",)
        ctx_red_trans_dark = (
            "@media (prefers-reduced-transparency: reduce) and (prefers-color-scheme: dark)",
        )
        ctx_contrast = ("@media (prefers-contrast: more)",)
        ctx_contrast_dark = (
            "@media (prefers-contrast: more) and (prefers-color-scheme: dark)",
        )
        ctx_red_motion = ("@media (prefers-reduced-motion: reduce)",)

        root_css, _, _, _ = collect_css_block(ctx_top, ":root", ":root")
        dark_attr_css, dark_attr_ord, dark_attr_lines, dark_attr_hits = (
            collect_css_block(ctx_top, ':root[data-theme="dark"]', ':root[data-theme="dark"]')
        )
        dark_media_css, dark_media_ord, dark_media_lines, dark_media_hits = (
            collect_css_block(
                ctx_dark,
                ':root:not([data-theme="light"])',
                '@media (prefers-color-scheme: dark) :root:not([data-theme="light"])',
            )
        )

        _compare_maps("tokens.css :root", model.root_vars, root_css, errors)
        _compare_maps(
            'tokens.css :root[data-theme="dark"]',
            model.sem_dark,
            dark_attr_css,
            errors,
        )
        _compare_maps(
            'tokens.css @media(prefers-color-scheme:dark) :root:not([data-theme="light"])',
            model.sem_dark,
            dark_media_css,
            errors,
        )

        dark_blocks_verbatim_equal = (
            dark_attr_hits > 0
            and dark_media_hits > 0
            and dark_attr_ord == dark_media_ord
            and dark_attr_lines == dark_media_lines
        )
        if dark_attr_hits > 0 and dark_media_hits > 0 and not dark_blocks_verbatim_equal:
            errors.append(
                'tokens.css dark dual blocks (:root[data-theme="dark"] vs '
                "@media (prefers-color-scheme: dark)) are not verbatim equal"
            )

        override_specs: list[tuple[tuple[str, ...], str, str, dict[str, str]]] = [
            (ctx_top, ':root[data-material="balanced"]', 'balanced(light)', model.bal_light),
            (
                ctx_top,
                ':root[data-theme="dark"][data-material="balanced"]',
                'balanced(dark attr)',
                model.bal_dark,
            ),
            (
                ctx_dark,
                ':root:not([data-theme="light"])[data-material="balanced"]',
                'balanced(dark media)',
                model.bal_dark,
            ),
            (ctx_top, ':root[data-material="solid"]', 'solid(light)', model.sol_light),
            (
                ctx_top,
                ':root[data-theme="dark"][data-material="solid"]',
                'solid(dark attr)',
                model.sol_dark,
            ),
            (
                ctx_dark,
                ':root:not([data-theme="light"])[data-material="solid"]',
                'solid(dark media)',
                model.sol_dark,
            ),
            (ctx_red_trans, ":root", "prefers-reduced-transparency(light)", model.sol_light),
            (
                ctx_red_trans,
                ':root[data-theme="dark"]',
                "prefers-reduced-transparency(dark attr)",
                model.sol_dark,
            ),
            (
                ctx_red_trans_dark,
                ':root:not([data-theme="light"])',
                "prefers-reduced-transparency(dark media)",
                model.sol_dark,
            ),
            (ctx_top, ':root[data-contrast="more"]', "contrastMore(light)", model.con_light),
            (
                ctx_top,
                ':root[data-theme="dark"][data-contrast="more"]',
                "contrastMore(dark attr)",
                model.con_dark,
            ),
            (
                ctx_dark,
                ':root:not([data-theme="light"])[data-contrast="more"]',
                "contrastMore(dark media)",
                model.con_dark,
            ),
            (ctx_contrast, ":root", "prefers-contrast(light)", model.con_light),
            (
                ctx_contrast,
                ':root[data-theme="dark"]',
                "prefers-contrast(dark attr)",
                model.con_dark,
            ),
            (
                ctx_contrast_dark,
                ':root:not([data-theme="light"])',
                "prefers-contrast(dark media)",
                model.con_dark,
            ),
            (
                ctx_top,
                ':root[data-reduced-motion="true"]',
                "reduced-motion(attr)",
                model.rm_overrides,
            ),
            (ctx_red_motion, ":root", "prefers-reduced-motion(media)", model.rm_overrides),
        ]
        for ctx, sel, label, expected_map in override_specs:
            actual_map, _, _, hits = collect_css_block(ctx, sel, label)
            if hits > 0:
                _compare_maps(f"tokens.css {label}", expected_map, actual_map, errors)

        if css_actual != css_expected:
            errors.append(
                f"{TOKENS_CSS_REL}: byte-for-byte drift "
                f"(expected sha256={sha256_hex(css_expected)[:16]}, "
                f"actual sha256={css_sha_actual[:16]}, "
                f"{_first_line_diff(css_expected, css_actual)})"
            )

    # --- Verify docs/design/tokens.generated.ts ---
    if not ts_path.is_file():
        errors.append(f"missing {TOKENS_TS_REL}")
    else:
        ts_actual = ts_path.read_text(encoding="utf-8")
        ts_sha_actual = sha256_hex(ts_actual)
        errors.extend(scan_text_for_external_urls(ts_actual, TOKENS_TS_REL, ".ts"))

        ver_match = _TS_CONST_VERSION_RE.search(ts_actual)
        if not ver_match:
            errors.append(f"{TOKENS_TS_REL}: missing exported TOKEN_SCHEMA_VERSION")
        elif ver_match.group(1) != model.schema_version:
            errors.append(
                f"{TOKENS_TS_REL}: TOKEN_SCHEMA_VERSION mismatch "
                f"(expected={model.schema_version!r}, actual={ver_match.group(1)!r})"
            )

        for const_name, expected_map in (
            ("CSS_ROOT_VARS", model.root_vars),
            ("CSS_DARK_VARS", model.sem_dark),
            ("MOTION_DURATIONS_MS", model.motion_durations_ms),
            ("MOTION_EASINGS", model.motion_easings),
            ("MOTION_REDUCED_OVERRIDES", model.rm_overrides),
            ("MOTION_REDUCED_PRESERVED", model.rm_preserved),
        ):
            parsed = _parse_ts_const_object(ts_actual, const_name, errors)
            if parsed is not None:
                _compare_maps(f"tokens.generated.ts {const_name}", expected_map, parsed, errors)

        if ts_actual != ts_expected:
            errors.append(
                f"{TOKENS_TS_REL}: byte-for-byte drift "
                f"(expected sha256={sha256_hex(ts_expected)[:16]}, "
                f"actual sha256={ts_sha_actual[:16]}, "
                f"{_first_line_diff(ts_expected, ts_actual)})"
            )

    status = "Pass" if not errors else "Fail"
    return (
        EXIT_PASS if not errors else EXIT_FAIL,
        {
            "mode": "check",
            "status": status,
            "schemaVersion": model.schema_version,
            "rootVarCount": len(model.root_vars),
            "darkVarCount": len(model.sem_dark),
            "motionDurationCount": len(model.motion_durations_ms),
            "darkBlocksVerbatimEqual": dark_blocks_verbatim_equal,
            "cssSha256": css_sha_actual,
            "tsSha256": ts_sha_actual,
            "errors": errors,
        },
    )


# ---------------------------------------------------------------------------
# Synthetic self-test suite (strictly isolated in temp directories)
# ---------------------------------------------------------------------------


def _synthetic_tokens_json() -> dict[str, Any]:
    return {
        "meta": {
            "schemaVersion": "1.0.0",
            "license": "MIT OR Apache-2.0",
        },
        "primitive": {
            "color": {
                "slate": {
                    "0": {"cssVar": "--gy-raw-slate-0", "cssValue": "#FFFFFF"},
                    "900": {"cssVar": "--gy-raw-slate-900", "cssValue": "#111418"},
                    "950": {"cssVar": "--gy-raw-slate-950", "cssValue": "#0D0F12"},
                }
            },
            "space": {
                "2": {"cssVar": "--gy-space-2", "cssValue": "8px"},
            },
        },
        "semantic": {
            "light": {
                "bg": {
                    "canvas": {
                        "cssVar": "--gy-bg-canvas",
                        "cssValue": "var(--gy-raw-slate-0)",
                    },
                    "text": {
                        "cssVar": "--gy-text-primary",
                        "cssValue": "var(--gy-raw-slate-900)",
                    },
                }
            },
            "dark": {
                "bg": {
                    "canvas": {
                        "cssVar": "--gy-bg-canvas",
                        "cssValue": "var(--gy-raw-slate-950)",
                    },
                    "text": {
                        "cssVar": "--gy-text-primary",
                        "cssValue": "var(--gy-raw-slate-0)",
                    },
                }
            },
            "materialOverrides": {
                "balanced": {
                    "light": {"--gy-bg-canvas": "rgba(255, 255, 255, 0.90)"},
                    "dark": {"--gy-bg-canvas": "rgba(13, 15, 18, 0.90)"},
                },
                "solid": {
                    "light": {"--gy-bg-canvas": "var(--gy-raw-slate-0)"},
                    "dark": {"--gy-bg-canvas": "var(--gy-raw-slate-950)"},
                },
            },
            "contrastMore": {
                "light": {"--gy-text-primary": "#000000"},
                "dark": {"--gy-text-primary": "#FFFFFF"},
            },
        },
        "motion": {
            "durations": {
                "fast": {"cssVar": "--gy-dur-fast", "cssValue": "150ms"},
                "countdown": {"cssVar": "--gy-dur-countdown", "cssValue": "60000ms"},
            },
            "easings": {
                "standard": {
                    "cssVar": "--gy-ease-standard",
                    "cssValue": "cubic-bezier(0.2, 0, 0, 1)",
                }
            },
            "reducedMotion": {
                "overrides": {"--gy-dur-fast": "0.01ms"},
                "preserved": {"--gy-dur-countdown": "60000ms"},
            },
        },
        "component": {
            "button": {
                "radius": {"cssVar": "--gy-btn-radius", "cssValue": "12px"},
            }
        },
    }


def _write_fixture(base: Path, data: dict[str, Any] | None = None) -> None:
    design = base / "docs/design"
    design.mkdir(parents=True, exist_ok=True)
    payload = _synthetic_tokens_json() if data is None else data
    (design / "tokens.json").write_text(
        json.dumps(payload, indent=2) + "\n", encoding="utf-8"
    )


def run_self_test() -> tuple[int, dict[str, Any]]:
    cases: list[dict[str, Any]] = []

    def record(name: str, passed: bool, detail: str) -> None:
        cases.append({"case": name, "passed": passed, "detail": detail})

    # 1. Generate idempotency (two consecutive runs produce identical SHA-256)
    with tempfile.TemporaryDirectory(prefix="gy-tok-idem-") as td:
        base = Path(td)
        _write_fixture(base)
        rc1, r1 = generate_tokens(base)
        rc2, r2 = generate_tokens(base)
        ok = (
            rc1 == EXIT_PASS
            and rc2 == EXIT_PASS
            and r1["cssSha256"] == r2["cssSha256"]
            and r1["tsSha256"] == r2["tsSha256"]
        )
        record(
            "generate-idempotent",
            ok,
            f"rc1={rc1}, rc2={rc2}, cssMatch={r1.get('cssSha256') == r2.get('cssSha256')}, tsMatch={r1.get('tsSha256') == r2.get('tsSha256')}",
        )

    def run_check_mutation(
        case_name: str,
        expected_rc: int,
        expected_substr: str,
        mutate_fn: Any,
    ) -> None:
        with tempfile.TemporaryDirectory(prefix="gy-tok-case-") as td:
            base = Path(td)
            _write_fixture(base)
            gen_rc, _ = generate_tokens(base)
            if gen_rc != EXIT_PASS:
                record(case_name, False, f"fixture generate failed rc={gen_rc}")
                return
            mutate_fn(base)
            rc, report = check_tokens(base)
            joined = " | ".join(report.get("errors", []))
            ok = rc == expected_rc and (
                not expected_substr or expected_substr.lower() in joined.lower()
            )
            record(
                case_name,
                ok,
                f"rc={rc} (expected {expected_rc}), matched={expected_substr!r}: {joined[:200]}",
            )

    run_check_mutation("check-clean-baseline", EXIT_PASS, "", lambda _b: None)

    run_check_mutation(
        "detect-css-root-value-tamper",
        EXIT_FAIL,
        "value mismatch for --gy-raw-slate-0",
        lambda b: (b / TOKENS_CSS_REL).write_text(
            (b / TOKENS_CSS_REL)
            .read_text(encoding="utf-8")
            .replace("--gy-raw-slate-0: #FFFFFF;", "--gy-raw-slate-0: #FEFEFE;", 1),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-css-missing-var",
        EXIT_FAIL,
        "missing key --gy-space-2",
        lambda b: (b / TOKENS_CSS_REL).write_text(
            (b / TOKENS_CSS_REL)
            .read_text(encoding="utf-8")
            .replace("  --gy-space-2: 8px;\n", "", 1),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-css-extra-var",
        EXIT_FAIL,
        "extra key --gy-rogue-var",
        lambda b: (b / TOKENS_CSS_REL).write_text(
            (b / TOKENS_CSS_REL)
            .read_text(encoding="utf-8")
            .replace(
                "  --gy-btn-radius: 12px;\n",
                "  --gy-btn-radius: 12px;\n  --gy-rogue-var: 1px;\n",
                1,
            ),
            encoding="utf-8",
        ),
    )

    def mut_dark_media(b: Path) -> None:
        p = b / TOKENS_CSS_REL
        txt = p.read_text(encoding="utf-8")
        marker = '@media (prefers-color-scheme: dark) {\n  :root:not([data-theme="light"]) {'
        idx = txt.index(marker)
        head, tail = txt[:idx], txt[idx:]
        tail = tail.replace(
            "--gy-bg-canvas: var(--gy-raw-slate-950);",
            "--gy-bg-canvas: #000000;",
            1,
        )
        p.write_text(head + tail, encoding="utf-8")

    run_check_mutation(
        "detect-dark-dual-block-divergence",
        EXIT_FAIL,
        "not verbatim equal",
        mut_dark_media,
    )

    run_check_mutation(
        "detect-css-byte-drift-comment",
        EXIT_FAIL,
        "byte-for-byte drift",
        lambda b: (b / TOKENS_CSS_REL).write_text(
            (b / TOKENS_CSS_REL).read_text(encoding="utf-8") + "/* drift */\n",
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-css-reduced-motion-tamper",
        EXIT_FAIL,
        "reduced-motion(attr): value mismatch for --gy-dur-fast",
        lambda b: (b / TOKENS_CSS_REL).write_text(
            (b / TOKENS_CSS_REL)
            .read_text(encoding="utf-8")
            .replace(
                ':root[data-reduced-motion="true"] {\n  --gy-dur-fast: 0.01ms;',
                ':root[data-reduced-motion="true"] {\n  --gy-dur-fast: 150ms;',
                1,
            ),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-ts-value-tamper",
        EXIT_FAIL,
        "CSS_ROOT_VARS: value mismatch for --gy-btn-radius",
        lambda b: (b / TOKENS_TS_REL).write_text(
            (b / TOKENS_TS_REL)
            .read_text(encoding="utf-8")
            .replace('"--gy-btn-radius": "12px"', '"--gy-btn-radius": "99px"', 1),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-ts-missing-key",
        EXIT_FAIL,
        "CSS_ROOT_VARS: missing key --gy-space-2",
        lambda b: (b / TOKENS_TS_REL).write_text(
            (b / TOKENS_TS_REL)
            .read_text(encoding="utf-8")
            .replace('  "--gy-space-2": "8px",\n', "", 1),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-ts-extra-key",
        EXIT_FAIL,
        "CSS_ROOT_VARS: extra key --gy-extra-ts",
        lambda b: (b / TOKENS_TS_REL).write_text(
            (b / TOKENS_TS_REL)
            .read_text(encoding="utf-8")
            .replace(
                '  "--gy-btn-radius": "12px"\n',
                '  "--gy-btn-radius": "12px",\n  "--gy-extra-ts": "42px"\n',
                1,
            ),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-ts-dark-value-tamper",
        EXIT_FAIL,
        "CSS_DARK_VARS: value mismatch for --gy-bg-canvas",
        lambda b: (b / TOKENS_TS_REL).write_text(
            (b / TOKENS_TS_REL)
            .read_text(encoding="utf-8")
            .replace(
                'export const CSS_DARK_VARS = {\n  "--gy-bg-canvas": "var(--gy-raw-slate-950)"',
                'export const CSS_DARK_VARS = {\n  "--gy-bg-canvas": "#010203"',
                1,
            ),
            encoding="utf-8",
        ),
    )

    def mut_url_in_json(b: Path) -> None:
        d = _synthetic_tokens_json()
        d["meta"]["badUrl"] = "https://cdn.example.invalid/tokens.css"
        (b / TOKENS_JSON_REL).write_text(json.dumps(d, indent=2) + "\n", encoding="utf-8")

    run_check_mutation(
        "detect-external-url-in-tokens-json",
        EXIT_FAIL,
        "forbidden external URL",
        mut_url_in_json,
    )

    run_check_mutation(
        "detect-external-url-in-css",
        EXIT_FAIL,
        "forbidden external URL",
        lambda b: (b / TOKENS_CSS_REL).write_text(
            "@import url('https://cdn.example.invalid/x.css');\n"
            + (b / TOKENS_CSS_REL).read_text(encoding="utf-8"),
            encoding="utf-8",
        ),
    )

    run_check_mutation(
        "detect-missing-generated-ts",
        EXIT_FAIL,
        f"missing {TOKENS_TS_REL}",
        lambda b: (b / TOKENS_TS_REL).unlink(),
    )

    def mut_dupe_in_json(b: Path) -> None:
        d = _synthetic_tokens_json()
        d["component"]["button"]["dupe"] = {
            "cssVar": "--gy-space-2",
            "cssValue": "9px",
        }
        (b / TOKENS_JSON_REL).write_text(json.dumps(d, indent=2) + "\n", encoding="utf-8")

    run_check_mutation(
        "detect-duplicate-css-var-in-json",
        EXIT_FAIL,
        "duplicate cssVar",
        mut_dupe_in_json,
    )

    passed_count = sum(1 for c in cases if c["passed"])
    all_ok = passed_count == len(cases)
    return (
        EXIT_PASS if all_ok else EXIT_FAIL,
        {
            "mode": "self-test",
            "status": "Pass" if all_ok else "Fail",
            "total": len(cases),
            "passed": passed_count,
            "failed": len(cases) - passed_count,
            "cases": cases,
        },
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Deterministic design token compiler and parity checker."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=default_repo_root(),
        help="Repository root directory (defaults to inferred root).",
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--generate",
        action="store_true",
        help="Deterministically generate tokens.css and tokens.generated.ts from tokens.json.",
    )
    mode.add_argument(
        "--check",
        action="store_true",
        help="Verify tokens.css and tokens.generated.ts match tokens.json per-var and byte-for-byte.",
    )
    mode.add_argument(
        "--self-test",
        action="store_true",
        help="Run isolated synthetic self-tests in temp directories.",
    )
    args = parser.parse_args(argv)

    root = args.root.resolve()
    if args.self_test:
        rc, report = run_self_test()
    elif args.generate:
        rc, report = generate_tokens(root)
    else:
        rc, report = check_tokens(root)

    print(json.dumps(report, ensure_ascii=False, indent=2))
    return rc


if __name__ == "__main__":
    sys.exit(main())
