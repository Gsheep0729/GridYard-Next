#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Automated offline QA checker for GridYard-Next UI design system and lab."""
from __future__ import annotations

import argparse
import base64
import ctypes
import functools
import hashlib
import http.server
import json
import math
import mimetypes
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from typing import Any
import urllib.parse
import urllib.request
import zlib

EXIT_CODES = {"Pass": 0, "Blocked": 10, "Fail": 20}
ALLOWED_ANIM_PROPS = frozenset({"transform", "opacity", "clip-path", "none"})
ALLOWED_KEYFRAME_PROPS = frozenset({"transform", "opacity", "clip-path"})
IGNORED_KEYFRAME_META_PROPS = frozenset(
    {"animation-timing-function", "transition-timing-function"}
)
SVG_NS_EXEMPTION = "http://www.w3.org/2000/svg"
URL_SCAN_EXTS = frozenset(
    {".html", ".htm", ".css", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".svg"}
)
JS_TS_EXTS = frozenset({".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"})
MARKUP_STYLE_EXTS = frozenset({".html", ".htm", ".css", ".svg", ".json"})

TIMING_KEYWORDS = frozenset(
    {"ease", "ease-in", "ease-out", "ease-in-out", "linear", "step-start", "step-end"}
)
TRANSITION_BEHAVIOR_KEYWORDS = frozenset({"normal", "allow-discrete"})
CSS_GLOBAL_KEYWORDS = frozenset({"inherit", "initial", "unset", "revert", "revert-layer"})
REQUIRED_VIEWS = ("radar", "queue", "trust", "web", "diag", "settings")
PROGRESS_SCALE_TOLERANCE = 0.006  # +/-0.005 integer aria-valuenow rounding + 0.00005 toFixed(4) + 0.00095 float/matrix headroom
PROGRESS_SCALE_TOLERANCE_TRANSITION = 0.02  # reference tolerance for unsettled mid-transition frames
PIN_LOCK_LATE_MAX_SECONDS = 30
PIN_LOCK_LATE_TARGET_SECONDS = 24
PIN_LOCK_LATE_MIN_SWEEP_DEG = 180.0
PIN_LOCK_LATE_MAX_SWEEP_DEG = 359.0
TEST_CLOCK_SHIM_JS = r"""(() => {
    const perf = globalThis.performance;
    if (!perf || typeof perf.now !== 'function') return;
    const origNow = perf.now.bind(perf);
    let offsetMs = 0;
    if (!Object.prototype.hasOwnProperty.call(globalThis, '__gyAdvanceTestClock')) {
        Object.defineProperty(globalThis, '__gyAdvanceTestClock', {
            value: (deltaMs) => {
                if (typeof deltaMs === 'number' && Number.isFinite(deltaMs) && deltaMs > 0) {
                    offsetMs += deltaMs;
                }
                return origNow() + offsetMs;
            },
            configurable: false,
            enumerable: false,
            writable: false,
        });
    }
    if (!Object.prototype.hasOwnProperty.call(globalThis, '__gyTestClockOffsetMs')) {
        Object.defineProperty(globalThis, '__gyTestClockOffsetMs', {
            get: () => offsetMs,
            configurable: false,
            enumerable: false,
        });
    }
    try {
        Object.defineProperty(perf, 'now', {
            value: () => origNow() + offsetMs,
            configurable: true,
            writable: true,
        });
    } catch (_e) {
        perf.now = () => origNow() + offsetMs;
    }
})();"""
VIEW_LABEL_FALLBACKS = {
    "radar": ("设备雷达", "雷达"),
    "queue": ("传输队列", "队列"),
    "trust": ("信任配对", "信任"),
    "web": ("Web 门户", "门户"),
    "diag": ("R3 诊断", "诊断"),
    "settings": ("设置与备份", "设置"),
}


class CheckFailure(RuntimeError):
    """Raised when a runtime or browser assertion fails."""


def default_repo_root() -> Path:
    return Path(__file__).resolve().parents[4]


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def wait_for(predicate: Any, timeout: float, label: str) -> Any:
    deadline = time.monotonic() + timeout
    last_value: Any = None
    last_error: str | None = None
    while time.monotonic() < deadline:
        try:
            last_value = predicate()
            if last_value:
                return last_value
        except Exception as exc:
            last_error = f"{type(exc).__name__}: {exc}"
        time.sleep(0.08)
    raise CheckFailure(
        f"timeout waiting for {label} (last={last_value!r}, error={last_error})"
    )


# ---------------------------------------------------------------------------
# Process & Subreaper Hygiene (adapted from P0-B4.py)
# ---------------------------------------------------------------------------


def enable_child_subreaper() -> bool:
    if platform.system().lower() != "linux":
        return False
    try:
        libc = ctypes.CDLL(None, use_errno=True)
        return libc.prctl(36, 1, 0, 0, 0) == 0
    except OSError:
        return False


def direct_child_pids() -> set[int]:
    pids: set[int] = set()
    task_dir = Path(f"/proc/{os.getpid()}/task")
    if not task_dir.is_dir():
        return pids
    for task in task_dir.iterdir():
        try:
            pids.update(int(v) for v in (task / "children").read_text().split())
        except (OSError, ValueError):
            pass
    return pids


def reap_adopted_children(timeout: float = 5.0) -> None:
    if platform.system().lower() != "linux":
        return
    deadline = time.monotonic() + timeout
    while True:
        while True:
            try:
                pid, _ = os.waitpid(-1, os.WNOHANG)
            except ChildProcessError:
                return
            if pid == 0:
                break
        children = direct_child_pids()
        if not children:
            return
        if time.monotonic() < deadline:
            time.sleep(0.05)
            continue
        for pid in children:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        time.sleep(0.2)
        while True:
            try:
                pid, _ = os.waitpid(-1, os.WNOHANG)
            except ChildProcessError:
                return
            if pid == 0:
                return


def browser_env() -> dict[str, str]:
    env = os.environ.copy()
    env["TMPDIR"] = "/tmp"
    return env


def stop_main_process(proc: subprocess.Popen[bytes] | None, timeout: float = 12.0) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            proc.terminate()
        except ProcessLookupError:
            pass
    try:
        proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        terminate_process_group(proc)


def terminate_process_group(proc: subprocess.Popen[bytes] | None) -> None:
    if proc is None:
        return
    pgid = proc.pid
    try:
        os.killpg(pgid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass
    deadline = time.monotonic() + 6.0
    while time.monotonic() < deadline:
        try:
            os.killpg(pgid, 0)
        except (ProcessLookupError, PermissionError):
            break
        if proc.poll() is not None:
            break
        time.sleep(0.05)
    else:
        try:
            os.killpg(pgid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        time.sleep(0.15)
    if proc.poll() is None:
        try:
            proc.wait(timeout=5.0)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(pgid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
            try:
                proc.wait(timeout=5.0)
            except subprocess.TimeoutExpired:
                pass


def cleanup_dir(tmp: tempfile.TemporaryDirectory[str]) -> None:
    deadline = time.monotonic() + 2.5
    while True:
        try:
            tmp.cleanup()
            return
        except OSError:
            if time.monotonic() >= deadline:
                shutil.rmtree(tmp.name, ignore_errors=True)
                return
            time.sleep(0.05)


# ---------------------------------------------------------------------------
# CSS / JS / TS Lexical Helpers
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
            out.append("".join("\n" if c == "\n" else " " for c in text[i : end + 2]))
            i = end + 2
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def strip_js_comments_and_strings(text: str, *, keep_strings: bool = False) -> str:
    """Strip comments (and optionally string/template contents) for TS/JS scans."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            end = text.find("\n", i + 2)
            if end == -1:
                break
            out.append("\n")
            i = end + 1
            continue
        if ch == "/" and nxt == "*":
            end = text.find("*/", i + 2)
            if end == -1:
                break
            out.append("".join("\n" if c == "\n" else " " for c in text[i : end + 2]))
            i = end + 2
            continue
        if ch in ("'", '"', "`"):
            quote = ch
            out.append(quote if keep_strings else quote)
            i += 1
            while i < n:
                sc = text[i]
                if sc == "\\" and i + 1 < n:
                    if keep_strings:
                        out.append(text[i : i + 2])
                    else:
                        out.append("  ")
                    i += 2
                    continue
                if sc == quote:
                    out.append(quote)
                    i += 1
                    break
                if keep_strings or sc == "\n":
                    out.append(sc)
                else:
                    out.append(" ")
                i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def extract_js_strings(text: str) -> list[tuple[int, str]]:
    """Return (1-based line number, raw literal content) for JS/TS strings."""
    items: list[tuple[int, str]] = []
    i = 0
    n = len(text)
    line = 1
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch == "/" and nxt == "/":
            end = text.find("\n", i + 2)
            if end == -1:
                break
            i = end
            continue
        if ch == "/" and nxt == "*":
            end = text.find("*/", i + 2)
            if end == -1:
                break
            line += text.count("\n", i, end + 2)
            i = end + 2
            continue
        if ch in ("'", '"', "`"):
            quote = ch
            start_line = line
            buf: list[str] = []
            i += 1
            while i < n:
                sc = text[i]
                if sc == "\n":
                    line += 1
                if sc == "\\" and i + 1 < n:
                    buf.append(text[i : i + 2])
                    if text[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if sc == quote:
                    i += 1
                    break
                buf.append(sc)
                i += 1
            items.append((start_line, "".join(buf)))
            continue
        i += 1
    return items


def split_top_level(text: str, sep: str) -> list[str]:
    parts: list[str] = []
    buf: list[str] = []
    depth = 0
    quote: str | None = None
    i = 0
    while i < len(text):
        ch = text[i]
        if quote is not None:
            buf.append(ch)
            if ch == "\\" and i + 1 < len(text):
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


def split_top_level_whitespace(text: str) -> list[str]:
    tokens: list[str] = []
    buf: list[str] = []
    depth = 0
    quote: str | None = None
    i = 0
    while i < len(text):
        ch = text[i]
        if quote is not None:
            buf.append(ch)
            if ch == "\\" and i + 1 < len(text):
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
        elif ch.isspace() and depth == 0:
            if buf:
                tokens.append("".join(buf))
                buf = []
        else:
            buf.append(ch)
        i += 1
    if buf:
        tokens.append("".join(buf))
    return tokens


def norm_ws(text: str) -> str:
    return re.sub(r"\s+", " ", text.strip())


def parse_css_tree(css_no_comments: str) -> tuple[list[dict[str, Any]], list[dict[str, Any]], list[str]]:
    """Parse comment-stripped CSS into style rules, keyframes rules, and at-rules."""
    style_rules: list[dict[str, Any]] = []
    keyframe_rules: list[dict[str, Any]] = []
    at_headers: list[str] = []

    def walk(segment: str, context: tuple[str, ...], in_keyframes: str | None) -> None:
        i = 0
        n = len(segment)
        header_start = 0
        while i < n:
            ch = segment[i]
            if ch in ("'", '"'):
                quote = ch
                i += 1
                while i < n:
                    if segment[i] == "\\" and i + 1 < n:
                        i += 2
                        continue
                    if segment[i] == quote:
                        i += 1
                        break
                    i += 1
                continue
            if ch == ";" and in_keyframes is None:
                # Top-level statement such as @import / @charset
                stmt = segment[header_start:i].strip()
                if stmt.startswith("@"):
                    at_headers.append(norm_ws(stmt))
                header_start = i + 1
                i += 1
                continue
            if ch == "{":
                header = norm_ws(segment[header_start:i])
                depth = 1
                j = i + 1
                quote: str | None = None
                while j < n and depth > 0:
                    c = segment[j]
                    if quote is not None:
                        if c == "\\" and j + 1 < n:
                            j += 2
                            continue
                        if c == quote:
                            quote = None
                        j += 1
                        continue
                    if c in ("'", '"'):
                        quote = c
                    elif c == "{":
                        depth += 1
                    elif c == "}":
                        depth -= 1
                    j += 1
                body = segment[i + 1 : j - 1]
                if in_keyframes is not None:
                    keyframe_rules.append(
                        {
                            "context": context,
                            "name": in_keyframes,
                            "stop": header,
                            "body": body,
                        }
                    )
                elif header.startswith("@"):
                    at_headers.append(header)
                    lower = header.lower()
                    if re.match(r"^@(?:-[a-z-]+-)?keyframes\b", lower):
                        kf_name = re.sub(
                            r"^@(?:-[a-z-]+-)?keyframes\s+", "", header, flags=re.I
                        ).strip()
                        walk(body, context, kf_name)
                    elif lower.startswith(("@media", "@supports", "@layer", "@container", "@scope")):
                        walk(body, context + (header,), None)
                    else:
                        # @font-face / @property etc.
                        style_rules.append(
                            {"context": context, "selector": header, "body": body}
                        )
                else:
                    style_rules.append(
                        {"context": context, "selector": header, "body": body}
                    )
                header_start = j
                i = j
                continue
            i += 1

    walk(css_no_comments, (), None)
    return style_rules, keyframe_rules, at_headers


def parse_declarations(body: str) -> list[tuple[str, str]]:
    decls: list[tuple[str, str]] = []
    for raw in split_top_level(body, ";"):
        item = raw.strip()
        if not item or ":" not in item:
            continue
        prop, value = item.split(":", 1)
        decls.append((prop.strip(), value.strip()))
    return decls


def normalized_body_lines(body: str) -> list[str]:
    return [line.strip() for line in body.splitlines() if line.strip()]


# ---------------------------------------------------------------------------
# Check 1: Token Bidirectional Consistency
# ---------------------------------------------------------------------------


def collect_tokens_from_section(node: Any, out: dict[str, str], label: str, dupes: list[str]) -> None:
    if isinstance(node, dict):
        if "cssVar" in node and "cssValue" in node:
            key = str(node["cssVar"]).strip()
            val = str(node["cssValue"]).strip()
            if key in out and out[key] != val:
                dupes.append(f"{label}: duplicate {key!r} ({out[key]!r} vs {val!r})")
            out[key] = val
            return
        for child in node.values():
            collect_tokens_from_section(child, out, label, dupes)
    elif isinstance(node, list):
        for child in node:
            collect_tokens_from_section(child, out, label, dupes)


def load_token_expectations(tokens_data: dict[str, Any]) -> tuple[dict[str, str], dict[str, str], list[str]]:
    root_vars: dict[str, str] = {}
    dark_vars: dict[str, str] = {}
    errors: list[str] = []

    if "primitive" in tokens_data:
        collect_tokens_from_section(tokens_data["primitive"], root_vars, "primitive", errors)
    semantic = tokens_data.get("semantic", {})
    if isinstance(semantic, dict):
        if "light" in semantic:
            collect_tokens_from_section(semantic["light"], root_vars, "semantic.light", errors)
        if "dark" in semantic:
            collect_tokens_from_section(semantic["dark"], dark_vars, "semantic.dark", errors)
    motion = tokens_data.get("motion", {})
    if isinstance(motion, dict):
        for sub in ("durations", "easings"):
            if sub in motion:
                collect_tokens_from_section(motion[sub], root_vars, f"motion.{sub}", errors)
    if "component" in tokens_data:
        collect_tokens_from_section(tokens_data["component"], root_vars, "component", errors)

    return root_vars, dark_vars, errors


def check_token_parity(root: Path) -> dict[str, Any]:
    json_path = root / "docs/design/tokens.json"
    css_path = root / "docs/design/tokens.css"
    errors: list[str] = []

    if not json_path.is_file() or not css_path.is_file():
        return {
            "id": "token-parity",
            "status": "Fail",
            "errors": [f"missing tokens file: json={json_path.is_file()}, css={css_path.is_file()}"],
        }

    try:
        tokens_data = json.loads(json_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return {"id": "token-parity", "status": "Fail", "errors": [f"invalid tokens.json: {exc}"]}

    root_json, dark_json, collect_errors = load_token_expectations(tokens_data)
    errors.extend(collect_errors)

    css_text = css_path.read_text(encoding="utf-8")
    css_nc = strip_css_comments(css_text)
    style_rules, _, _ = parse_css_tree(css_nc)

    def collect_block_vars(
        ctx_pred: Any, selector_exact: str
    ) -> tuple[dict[str, str], list[tuple[str, str]], list[str], int]:
        mapping: dict[str, str] = {}
        ordered: list[tuple[str, str]] = []
        lines: list[str] = []
        hits = 0
        for rule in style_rules:
            if ctx_pred(rule["context"]) and rule["selector"] == selector_exact:
                hits += 1
                decls = [
                    (k, v) for (k, v) in parse_declarations(rule["body"]) if k.startswith("--")
                ]
                for k, v in decls:
                    if k in mapping and mapping[k] != v:
                        errors.append(
                            f"CSS duplicate {selector_exact} {k!r}: {mapping[k]!r} vs {v!r}"
                        )
                    mapping[k] = v
                ordered.extend(decls)
                lines.extend(normalized_body_lines(rule["body"]))
        return mapping, ordered, lines, hits

    is_top = lambda ctx: len(ctx) == 0
    is_dark_media = lambda ctx: (
        len(ctx) == 1
        and re.fullmatch(
            r"@media\s*\(\s*prefers-color-scheme\s*:\s*dark\s*\)", ctx[0], flags=re.I
        )
        is not None
    )

    root_css, _, _, root_hits = collect_block_vars(is_top, ":root")
    dark_attr_css, dark_attr_ord, dark_attr_lines, dark_attr_hits = collect_block_vars(
        is_top, ':root[data-theme="dark"]'
    )
    dark_media_css, dark_media_ord, dark_media_lines, dark_media_hits = collect_block_vars(
        is_dark_media, ':root:not([data-theme="light"])'
    )

    if root_hits == 0:
        errors.append("missing top-level :root block in tokens.css")
    if dark_attr_hits == 0:
        errors.append('missing top-level :root[data-theme="dark"] block in tokens.css')
    if dark_media_hits == 0:
        errors.append(
            'missing @media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) } block in tokens.css'
        )

    def compare_maps(label: str, expected: dict[str, str], actual: dict[str, str]) -> None:
        exp_keys = set(expected)
        act_keys = set(actual)
        for missing in sorted(exp_keys - act_keys):
            errors.append(f"{label}: missing CSS var {missing} (expected {expected[missing]!r})")
        for extra in sorted(act_keys - exp_keys):
            errors.append(f"{label}: extra CSS var {extra} (actual {actual[extra]!r})")
        for shared in sorted(exp_keys & act_keys):
            if expected[shared] != actual[shared]:
                errors.append(
                    f"{label}: value mismatch for {shared} (json={expected[shared]!r}, css={actual[shared]!r})"
                )

    compare_maps(":root", root_json, root_css)
    compare_maps(':root[data-theme="dark"]', dark_json, dark_attr_css)
    compare_maps(
        '@media(prefers-color-scheme:dark) :root:not([data-theme="light"])',
        dark_json,
        dark_media_css,
    )

    dark_blocks_verbatim_equal = (
        dark_attr_hits > 0
        and dark_media_hits > 0
        and dark_attr_ord == dark_media_ord
        and dark_attr_lines == dark_media_lines
    )
    if dark_attr_hits > 0 and dark_media_hits > 0 and not dark_blocks_verbatim_equal:
        errors.append(
            "dark theme blocks (:root[data-theme=\"dark\"] vs @media prefers-color-scheme: dark) are not verbatim equal"
        )

    return {
        "id": "token-parity",
        "status": "Pass" if not errors else "Fail",
        "rootJsonCount": len(root_json),
        "rootCssCount": len(root_css),
        "darkJsonCount": len(dark_json),
        "darkAttrCssCount": len(dark_attr_css),
        "darkMediaCssCount": len(dark_media_css),
        "darkBlocksVerbatimEqual": dark_blocks_verbatim_equal,
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Check 2: WCAG 2.1 Contrast Verification (with alpha compositing)
# ---------------------------------------------------------------------------


def parse_color(raw: str) -> tuple[float, float, float, float]:
    value = raw.strip()
    m_hex = re.fullmatch(r"#([0-9a-fA-F]{3,8})", value)
    if m_hex:
        h = m_hex.group(1)
        if len(h) == 3:
            r, g, b = (int(c * 2, 16) / 255.0 for c in h)
            return r, g, b, 1.0
        if len(h) == 4:
            r, g, b, a = (int(c * 2, 16) / 255.0 for c in h)
            return r, g, b, a
        if len(h) == 6:
            return (
                int(h[0:2], 16) / 255.0,
                int(h[2:4], 16) / 255.0,
                int(h[4:6], 16) / 255.0,
                1.0,
            )
        if len(h) == 8:
            return (
                int(h[0:2], 16) / 255.0,
                int(h[2:4], 16) / 255.0,
                int(h[4:6], 16) / 255.0,
                int(h[6:8], 16) / 255.0,
            )
    m_rgb = re.fullmatch(
        r"rgba?\(\s*([0-9.]+%?)\s*[,\s]\s*([0-9.]+%?)\s*[,\s]\s*([0-9.]+%?)(?:\s*[,/]\s*([0-9.]+%?))?\s*\)",
        value,
        flags=re.I,
    )
    if m_rgb:
        def ch_val(s: str) -> float:
            if s.endswith("%"):
                return max(0.0, min(1.0, float(s[:-1]) / 100.0))
            return max(0.0, min(1.0, float(s) / 255.0))

        alpha = 1.0
        if m_rgb.group(4) is not None:
            a_str = m_rgb.group(4)
            alpha = (
                max(0.0, min(1.0, float(a_str[:-1]) / 100.0))
                if a_str.endswith("%")
                else max(0.0, min(1.0, float(a_str)))
            )
        return ch_val(m_rgb.group(1)), ch_val(m_rgb.group(2)), ch_val(m_rgb.group(3)), alpha
    raise ValueError(f"unsupported color format: {raw!r}")


def resolve_css_var_value(name_or_val: str, env: dict[str, str], seen: set[str] | None = None) -> str:
    seen = set() if seen is None else set(seen)
    current = name_or_val.strip()
    while True:
        if current.startswith("--"):
            if current in seen:
                raise ValueError(f"cyclic CSS variable reference: {current}")
            if current not in env:
                raise ValueError(f"undefined CSS variable: {current}")
            seen.add(current)
            current = env[current].strip()
            continue
        m_var = re.fullmatch(r"var\(\s*(--[A-Za-z0-9_-]+)(?:\s*,\s*(.+))?\s*\)", current)
        if m_var:
            var_name = m_var.group(1)
            fallback = m_var.group(2)
            if var_name in seen:
                raise ValueError(f"cyclic CSS variable reference: {var_name}")
            if var_name in env:
                seen.add(var_name)
                current = env[var_name].strip()
                continue
            if fallback is not None:
                current = fallback.strip()
                continue
            raise ValueError(f"undefined CSS variable: {var_name}")
        return current


def alpha_composite(
    fg: tuple[float, float, float, float], bg: tuple[float, float, float, float]
) -> tuple[float, float, float, float]:
    fr, fg_c, fb, fa = fg
    br, bg_c, bb, ba = bg
    out_a = fa + ba * (1.0 - fa)
    if out_a <= 0.0:
        return 0.0, 0.0, 0.0, 0.0
    out_r = (fr * fa + br * ba * (1.0 - fa)) / out_a
    out_g = (fg_c * fa + bg_c * ba * (1.0 - fa)) / out_a
    out_b = (fb * fa + bb * ba * (1.0 - fa)) / out_a
    return out_r, out_g, out_b, out_a


def relative_luminance(rgb: tuple[float, float, float, float]) -> float:
    def lin(c: float) -> float:
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])


def contrast_ratio(
    fg: tuple[float, float, float, float], bg: tuple[float, float, float, float]
) -> float:
    l1 = relative_luminance(fg)
    l2 = relative_luminance(bg)
    hi, lo = (l1, l2) if l1 >= l2 else (l2, l1)
    return (hi + 0.05) / (lo + 0.05)


def check_wcag_contrast(root: Path) -> dict[str, Any]:
    json_path = root / "docs/design/tokens.json"
    if not json_path.is_file():
        return {"id": "wcag-contrast", "status": "Fail", "errors": ["missing tokens.json"]}

    try:
        tokens_data = json.loads(json_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return {"id": "wcag-contrast", "status": "Fail", "errors": [f"invalid tokens.json: {exc}"]}

    root_vars, dark_vars, collect_errors = load_token_expectations(tokens_data)
    errors = list(collect_errors)
    pairs = tokens_data.get("meta", {}).get("contrastPairs", [])
    if not isinstance(pairs, list) or not pairs:
        return {
            "id": "wcag-contrast",
            "status": "Fail",
            "errors": ["meta.contrastPairs missing or empty in tokens.json"],
        }

    min_text: tuple[float, str] | None = None
    min_ui: tuple[float, str] | None = None
    checked = 0

    for idx, pair in enumerate(pairs):
        pid = str(pair.get("id", f"pair[{idx}]"))
        theme = str(pair.get("theme", "light")).lower()
        env = root_vars if theme == "light" else {**root_vars, **dark_vars}
        kind = str(pair.get("kind", "text")).lower()
        required = 4.5 if kind == "text" else 3.0
        if "minRatio" in pair:
            required = max(required, float(pair["minRatio"]))
        try:
            fg_raw = resolve_css_var_value(str(pair["fgVar"]), env)
            bg_raw = resolve_css_var_value(str(pair["bgVar"]), env)
            fg_rgba = parse_color(fg_raw)
            bg_rgba = parse_color(bg_raw)
            if pair.get("baseVar"):
                base_raw = resolve_css_var_value(str(pair["baseVar"]), env)
                base_rgba = parse_color(base_raw)
                comp_bg = alpha_composite(bg_rgba, base_rgba)
            else:
                comp_bg = bg_rgba
            if comp_bg[3] < 0.999:
                errors.append(
                    f"{pid}: background {pair['bgVar']}={bg_raw!r} is translucent (alpha={comp_bg[3]:.3f}) without opaque baseVar"
                )
                continue
            comp_fg = alpha_composite(fg_rgba, comp_bg) if fg_rgba[3] < 0.999 else fg_rgba
            ratio = contrast_ratio(comp_fg, comp_bg)
            checked += 1
            if kind == "text":
                if min_text is None or ratio < min_text[0]:
                    min_text = (ratio, pid)
            else:
                if min_ui is None or ratio < min_ui[0]:
                    min_ui = (ratio, pid)
            if ratio + 1e-9 < required:
                errors.append(
                    f"{pid} ({theme}/{kind}): {pair['fgVar']}={fg_raw} on {pair['bgVar']}={bg_raw} "
                    f"ratio={ratio:.2f}:1 < {required:.1f}:1"
                )
        except Exception as exc:
            errors.append(f"{pid}: failed to evaluate contrast ({exc})")

    return {
        "id": "wcag-contrast",
        "status": "Pass" if not errors else "Fail",
        "pairCount": len(pairs),
        "checkedCount": checked,
        "minTextRatio": round(min_text[0], 2) if min_text else None,
        "minTextPairId": min_text[1] if min_text else None,
        "minUiRatio": round(min_ui[0], 2) if min_ui else None,
        "minUiPairId": min_ui[1] if min_ui else None,
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Check 3: Compositor-Only Animations & prefers-reduced-motion
# ---------------------------------------------------------------------------


def classify_transition_token(token: str) -> str:
    """Return 'skip', 'allowed', 'forbidden-all', or 'property'."""
    low = token.strip().lower()
    if not low or low == "!important":
        return "skip"
    if low == "none":
        return "allowed"
    if low == "all":
        return "forbidden-all"
    if low in TIMING_KEYWORDS or low in TRANSITION_BEHAVIOR_KEYWORDS or low in CSS_GLOBAL_KEYWORDS:
        return "skip"
    if re.fullmatch(r"[+-]?(?:\d+\.?\d*|\.\d+)(?:ms|s)", low):
        return "skip"
    if low.startswith(("cubic-bezier(", "linear(", "steps(")):
        return "skip"
    if re.fullmatch(r"var\(\s*--(?:gy-)?(?:dur|duration|ease|timing)[a-z0-9_-]*\s*(?:,.*)?\)", low):
        return "skip"
    return "property"


def inspect_css_animations(path: Path, rel: str) -> tuple[list[str], dict[str, bool], int, int]:
    errors: list[str] = []
    css_nc = strip_css_comments(path.read_text(encoding="utf-8"))
    style_rules, keyframe_rules, at_headers = parse_css_tree(css_nc)
    flags = {
        "hasReducedMotionMedia": False,
        "hasReducedMotionAttr": False,
    }
    transition_count = 0
    keyframe_count = len(keyframe_rules)

    for hdr in at_headers:
        if re.search(r"prefers-reduced-motion\s*:\s*reduce", hdr, flags=re.I):
            flags["hasReducedMotionMedia"] = True
    for rule in style_rules:
        if re.search(r'\[data-reduced-motion\s*=\s*["\']true["\']\]', rule["selector"], flags=re.I):
            flags["hasReducedMotionAttr"] = True
        for prop, val in parse_declarations(rule["body"]):
            pl = prop.lower()
            clean_val = re.sub(r"\s*!important\s*$", "", val, flags=re.I).strip()
            if pl == "transition-property":
                transition_count += 1
                for item in split_top_level(clean_val, ","):
                    t = item.strip().lower()
                    if t in CSS_GLOBAL_KEYWORDS:
                        continue
                    if t not in ALLOWED_ANIM_PROPS:
                        errors.append(
                            f"{rel} [{rule['selector']}]: forbidden transition-property {t!r}"
                        )
            elif pl == "transition":
                transition_count += 1
                for item in split_top_level(clean_val, ","):
                    item_s = item.strip()
                    if not item_s:
                        continue
                    if item_s.lower() in CSS_GLOBAL_KEYWORDS or item_s.lower() == "none":
                        continue
                    tokens = split_top_level_whitespace(item_s)
                    found_prop = False
                    for tok in tokens:
                        kind = classify_transition_token(tok)
                        if kind == "forbidden-all":
                            found_prop = True
                            errors.append(
                                f"{rel} [{rule['selector']}]: forbidden 'transition: all' ({item_s!r})"
                            )
                        elif kind == "allowed":
                            found_prop = True
                        elif kind == "property":
                            found_prop = True
                            tl = tok.lower()
                            if tl not in ALLOWED_ANIM_PROPS:
                                errors.append(
                                    f"{rel} [{rule['selector']}]: non-compositor transition property {tok!r} in {item_s!r}"
                                )
                    if not found_prop:
                        errors.append(
                            f"{rel} [{rule['selector']}]: transition omits property (defaults to 'all'): {item_s!r}"
                        )

    for kf in keyframe_rules:
        for prop, _val in parse_declarations(kf["body"]):
            pl = prop.lower()
            if pl in IGNORED_KEYFRAME_META_PROPS:
                continue
            if pl not in ALLOWED_KEYFRAME_PROPS:
                errors.append(
                    f"{rel} [@keyframes {kf['name']} {kf['stop']}]: non-compositor property {prop!r}"
                )

    return errors, flags, transition_count, keyframe_count


def check_compositor_and_reduced_motion(root: Path) -> dict[str, Any]:
    tokens_css = root / "docs/design/tokens.css"
    lab_dir = root / "docs/phase0/workspace/prototypes/ui-design-system-lab"
    css_files: list[Path] = []
    if tokens_css.is_file():
        css_files.append(tokens_css)
    if lab_dir.is_dir():
        css_files.extend(sorted(p for p in lab_dir.rglob("*.css") if "node_modules" not in p.parts))

    if not css_files:
        return {
            "id": "compositor-and-reduced-motion",
            "status": "Fail",
            "errors": ["no CSS files found to scan"],
        }

    errors: list[str] = []
    has_media = False
    has_attr = False
    tokens_has_media = False
    tokens_has_attr = False
    total_transitions = 0
    total_keyframes = 0

    for css_path in css_files:
        rel = str(css_path.relative_to(root))
        file_errors, flags, t_cnt, kf_cnt = inspect_css_animations(css_path, rel)
        errors.extend(file_errors)
        has_media = has_media or flags["hasReducedMotionMedia"]
        has_attr = has_attr or flags["hasReducedMotionAttr"]
        if css_path == tokens_css:
            tokens_has_media = flags["hasReducedMotionMedia"]
            tokens_has_attr = flags["hasReducedMotionAttr"]
        total_transitions += t_cnt
        total_keyframes += kf_cnt

    if not tokens_has_media:
        errors.append("docs/design/tokens.css missing @media (prefers-reduced-motion: reduce)")
    if not tokens_has_attr:
        errors.append('docs/design/tokens.css missing :root[data-reduced-motion="true"]')

    return {
        "id": "compositor-and-reduced-motion",
        "status": "Pass" if not errors else "Fail",
        "scannedFiles": [str(p.relative_to(root)) for p in css_files],
        "transitionDeclsChecked": total_transitions,
        "keyframeStopsChecked": total_keyframes,
        "hasReducedMotionMedia": has_media,
        "hasReducedMotionAttr": has_attr,
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Check 4: Zero External URLs / CDN / External @import
# ---------------------------------------------------------------------------


def scan_file_for_urls(path: Path, rel: str) -> tuple[list[str], list[str]]:
    text = path.read_text(encoding="utf-8", errors="replace")
    errors: list[str] = []
    exemptions: list[str] = []
    ext = path.suffix.lower()

    # 1. Zero tolerance for http:// or https:// across raw text (exempt exact SVG NS literal only).
    for match in re.finditer(r"https?://[^\s\"'`<>()\\]+", text, flags=re.I):
        url = match.group(0)
        line_no = text.count("\n", 0, match.start()) + 1
        # Trim trailing punctuation that might follow in JSON/CSS (not part of URL host)
        cleaned = url.rstrip(";,")
        if cleaned == SVG_NS_EXEMPTION:
            exemptions.append(f"{rel}:{line_no}: {cleaned}")
        else:
            errors.append(f"{rel}:{line_no}: forbidden external URL {cleaned!r}")

    # 2. CSS @import pointing to external addresses
    if ext == ".css":
        css_nc = strip_css_comments(text)
        for match in re.finditer(
            r"""@import\s+(?:url\(\s*)?['"]?(https?:|//)[^'")\s;]+""",
            css_nc,
            flags=re.I,
        ):
            line_no = css_nc.count("\n", 0, match.start()) + 1
            errors.append(f"{rel}:{line_no}: forbidden external @import {match.group(0)!r}")

    # 3. Protocol-relative URLs (//host.tld/...)
    if ext in MARKUP_STYLE_EXTS:
        scan_text = strip_css_comments(text) if ext == ".css" else text
        proto_re = re.compile(
            r"""(?:url\(\s*['"]?|src\s*=\s*['"]?|href\s*=\s*['"]?|@import\s+['"]?|["'])(//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+(?:[/?#][^'"\s)>]*)?)""",
            flags=re.I,
        )
        for match in proto_re.finditer(scan_text):
            line_no = scan_text.count("\n", 0, match.start()) + 1
            errors.append(
                f"{rel}:{line_no}: forbidden protocol-relative URL {match.group(1)!r}"
            )
    elif ext in JS_TS_EXTS:
        for line_no, literal in extract_js_strings(text):
            if re.match(r"^//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", literal):
                errors.append(
                    f"{rel}:{line_no}: forbidden protocol-relative URL in string {literal!r}"
                )
            elif re.search(r"url\(\s*['\"]?//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", literal, flags=re.I):
                errors.append(
                    f"{rel}:{line_no}: forbidden protocol-relative CSS url() in string {literal!r}"
                )

    return errors, exemptions


def check_zero_external_urls(root: Path) -> dict[str, Any]:
    targets: list[Path] = []
    for rel in ("docs/design/tokens.json", "docs/design/tokens.css"):
        p = root / rel
        if p.is_file():
            targets.append(p)
    lab_dir = root / "docs/phase0/workspace/prototypes/ui-design-system-lab"
    if lab_dir.is_dir():
        for p in sorted(lab_dir.rglob("*")):
            if not p.is_file():
                continue
            if "node_modules" in p.parts:
                continue
            if p.suffix.lower() in URL_SCAN_EXTS:
                targets.append(p)

    errors: list[str] = []
    exemptions: list[str] = []
    for path in targets:
        rel = str(path.relative_to(root))
        fe, fx = scan_file_for_urls(path, rel)
        errors.extend(fe)
        exemptions.extend(fx)

    return {
        "id": "zero-external-urls",
        "status": "Pass" if not errors else "Fail",
        "scannedFileCount": len(targets),
        "exemptionsCount": len(exemptions),
        "exemptions": exemptions,
        "exemptionPolicy": f"Only exact literal {SVG_NS_EXEMPTION!r} is exempted.",
        "staticScanLimitationNote": (
            "正则检查覆盖原文 URL/外部 @import/协议相对链接，运行时外网拦截由 Chrome CDP 网络日志补充。"
        ),
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Check 5: Offline TypeScript Strict Check & Zero `any`
# ---------------------------------------------------------------------------


def find_node_binary() -> Path | None:
    found = shutil.which("node")
    if found:
        return Path(found)
    nvm_dir = Path.home() / ".nvm/versions/node"
    if nvm_dir.is_dir():
        candidates = sorted(nvm_dir.glob("*/bin/node"), reverse=True)
        for cand in candidates:
            if cand.is_file() and os.access(cand, os.X_OK):
                return cand
    return None


def scan_ts_for_any(lab_dir: Path, root: Path) -> tuple[list[str], int]:
    errors: list[str] = []
    src_dir = lab_dir / "src"
    ts_files = sorted(src_dir.rglob("*.ts")) if src_dir.is_dir() else []
    patterns = [
        ("type annotation ': any'", re.compile(r":\s*any\b")),
        ("assertion 'as any'", re.compile(r"\bas\s+any\b")),
        ("angle cast '<any>'", re.compile(r"<\s*any\s*>")),
        ("array 'any[]'", re.compile(r"\bany\s*\[\s*\]")),
        ("generic 'Array<any>'", re.compile(r"\b(?:Array|ReadonlyArray|Promise|Set)\s*<\s*any\s*>")),
        ("generic 'Record/Map<..., any>'", re.compile(r"\b(?:Record|Map)\s*<[^,>]+,\s*any\s*>")),
    ]
    for path in ts_files:
        cleaned = strip_js_comments_and_strings(path.read_text(encoding="utf-8", errors="replace"))
        rel = str(path.relative_to(root))
        for label, pat in patterns:
            for match in pat.finditer(cleaned):
                line_no = cleaned.count("\n", 0, match.start()) + 1
                errors.append(f"{rel}:{line_no}: forbidden TypeScript {label}")
    return errors, len(ts_files)


def strip_jsonc_comments(text: str) -> str:
    return strip_js_comments_and_strings(text, keep_strings=True)


def check_offline_tsc(root: Path) -> dict[str, Any]:
    lab_dir = root / "docs/phase0/workspace/prototypes/ui-design-system-lab"
    tsconfig = lab_dir / "tsconfig.json"
    errors: list[str] = []

    if not lab_dir.is_dir() or not tsconfig.is_file():
        return {
            "id": "offline-tsc",
            "status": "Fail",
            "errors": [f"missing lab tsconfig: {tsconfig}"],
        }

    # Check strict flags in tsconfig.json
    try:
        cfg = json.loads(strip_jsonc_comments(tsconfig.read_text(encoding="utf-8")))
        co = cfg.get("compilerOptions", {})
        if co.get("strict") is not True:
            errors.append("tsconfig.json compilerOptions.strict must be true")
        if co.get("noUncheckedIndexedAccess") is not True:
            errors.append("tsconfig.json compilerOptions.noUncheckedIndexedAccess must be true")
    except Exception as exc:
        errors.append(f"failed to parse tsconfig.json: {exc}")

    # Scan for forbidden `any`
    any_errors, ts_count = scan_ts_for_any(lab_dir, root)
    errors.extend(any_errors)

    tsc_bin = root / "target/phase0/tool-installs/typescript/node_modules/.bin/tsc"
    tsc_js = root / "target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc"
    node_bin = find_node_binary()

    if not tsc_js.is_file() and not tsc_bin.is_file():
        return {
            "id": "offline-tsc",
            "status": "Blocked",
            "tsFileCount": ts_count,
            "errors": errors + [f"offline tsc not found under {root / 'target/phase0/tool-installs/typescript'}"],
        }

    if tsc_js.is_file() and node_bin is not None:
        base_cmd = [str(node_bin), str(tsc_js)]
    elif tsc_bin.is_file() and node_bin is not None:
        base_cmd = [str(node_bin), str(tsc_bin)]
    elif tsc_bin.is_file():
        base_cmd = [str(tsc_bin)]
    else:
        return {
            "id": "offline-tsc",
            "status": "Blocked",
            "tsFileCount": ts_count,
            "errors": errors + ["node binary not found in PATH or ~/.nvm"],
        }

    noemit_cmd = base_cmd + ["-p", str(tsconfig), "--noEmit"]
    res_check = subprocess.run(
        noemit_cmd,
        cwd=str(lab_dir),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=60,
        check=False,
    )
    if res_check.returncode != 0:
        detail = (res_check.stdout + "\n" + res_check.stderr).strip()[:2000]
        errors.append(f"tsc --noEmit failed (exit {res_check.returncode}): {detail}")

    # Emit into lab dist/ so index.html loads ./dist/main.js directly (dist/ is gitignored)
    emit_dir = lab_dir / "dist"
    emit_cmd = base_cmd + [
        "-p",
        str(tsconfig),
        "--noEmit",
        "false",
        "--outDir",
        str(emit_dir),
    ]
    res_emit = subprocess.run(
        emit_cmd,
        cwd=str(lab_dir),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=60,
        check=False,
    )
    if res_emit.returncode != 0:
        detail = (res_emit.stdout + "\n" + res_emit.stderr).strip()[:2000]
        errors.append(f"tsc emit failed (exit {res_emit.returncode}): {detail}")

    return {
        "id": "offline-tsc",
        "status": "Pass" if not errors else "Fail",
        "tsFileCount": ts_count,
        "tscCommand": base_cmd,
        "noEmitExitCode": res_check.returncode,
        "emitExitCode": res_emit.returncode,
        "emitDir": str(emit_dir),
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Check 6: Restricted Static Server + Headless Chrome CDP + Firefox Smoke
# ---------------------------------------------------------------------------


class RestrictedStaticHandler(http.server.BaseHTTPRequestHandler):
    """Serves only /design/tokens.css and /phase0/workspace/prototypes/ui-design-system-lab/**."""

    def __init__(self, *args: Any, docs_root: Path, **kwargs: Any) -> None:
        self.docs_root = docs_root.resolve()
        self.lab_root = (self.docs_root / "phase0/workspace/prototypes/ui-design-system-lab").resolve()
        self.tokens_css = (self.docs_root / "design/tokens.css").resolve()
        super().__init__(*args, **kwargs)

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        return

    def _send_status(self, code: int, body: bytes = b"") -> None:
        self.send_response(code)
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Cache-Control", "no-store")
        if body:
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)

    def _resolve_target(self) -> tuple[int, Path | None]:
        parsed = urllib.parse.urlsplit(self.path)
        raw_path = urllib.parse.unquote(parsed.path)
        if "\x00" in raw_path or "\\" in raw_path:
            return 403, None
        if raw_path == "/favicon.ico":
            return 204, None
        if any(part == ".." for part in raw_path.split("/")):
            return 403, None
        if raw_path == "/design/tokens.css":
            return (200, self.tokens_css) if self.tokens_css.is_file() else (404, None)
        prefix = "/phase0/workspace/prototypes/ui-design-system-lab/"
        if raw_path == "/phase0/workspace/prototypes/ui-design-system-lab":
            raw_path = prefix
        if not raw_path.startswith(prefix):
            return 403, None
        rel = raw_path[len(prefix) :]
        if not rel or rel.endswith("/"):
            rel = rel + "index.html"
        candidate = (self.lab_root / rel).resolve()
        if not candidate.is_relative_to(self.lab_root):
            return 403, None
        if not candidate.is_file():
            return 404, None
        return 200, candidate

    def do_GET(self) -> None:
        code, target = self._resolve_target()
        if code == 204:
            self._send_status(204)
            return
        if code != 200 or target is None:
            self._send_status(code, f"{code}".encode("ascii"))
            return
        data = target.read_bytes()
        mime, _ = mimetypes.guess_type(target.name)
        if target.suffix.lower() in (".js", ".mjs"):
            mime = "application/javascript; charset=utf-8"
        elif target.suffix.lower() == ".css":
            mime = "text/css; charset=utf-8"
        elif target.suffix.lower() == ".html":
            mime = "text/html; charset=utf-8"
        elif target.suffix.lower() == ".svg":
            mime = "image/svg+xml"
        elif mime is None:
            mime = "application/octet-stream"
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.end_headers()
        self.wfile.write(data)

    def do_HEAD(self) -> None:
        code, target = self._resolve_target()
        if code == 204:
            self._send_status(204)
            return
        if code != 200 or target is None:
            self._send_status(code)
            return
        size = target.stat().st_size
        self.send_response(200)
        self.send_header("Content-Length", str(size))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.end_headers()

    def do_POST(self) -> None:
        self._send_status(405)

    def do_PUT(self) -> None:
        self._send_status(405)

    def do_DELETE(self) -> None:
        self._send_status(405)


class StaticServer:
    def __init__(self, docs_root: Path) -> None:
        handler = functools.partial(RestrictedStaticHandler, docs_root=docs_root)
        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.port = int(self.httpd.server_address[1])
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    @property
    def lab_url(self) -> str:
        return f"{self.origin}/phase0/workspace/prototypes/ui-design-system-lab/index.html"

    def start(self) -> None:
        self.thread.start()

    def stop(self) -> None:
        self.httpd.shutdown()
        self.httpd.server_close()
        self.thread.join(timeout=3.0)


class WSClient:
    """Minimal RFC 6455 WebSocket client using Python stdlib only."""

    WS_MAGIC = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

    def __init__(self, url: str) -> None:
        parsed = urllib.parse.urlsplit(url)
        host = parsed.hostname or "127.0.0.1"
        port_num = parsed.port or 80
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"
        self.sock = socket.create_connection((host, port_num), timeout=10)
        self.sock.settimeout(10)
        ws_key = base64.b64encode(os.urandom(16)).decode("ascii")
        expected_accept = base64.b64encode(
            hashlib.sha1((ws_key + self.WS_MAGIC).encode("ascii")).digest()
        ).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port_num}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            f"Sec-WebSocket-Key: {ws_key}\r\n\r\n"
        )
        self.sock.sendall(req.encode("ascii"))
        buf = bytearray()
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise CheckFailure("WebSocket handshake closed unexpectedly")
            buf.extend(chunk)
            if len(buf) > 65536:
                raise CheckFailure("WebSocket handshake header too large")
        header_bytes, rest = bytes(buf).split(b"\r\n\r\n", 1)
        self._rx_buf = bytearray(rest)
        header_block = header_bytes.decode("latin-1")
        lines = header_block.split("\r\n")
        if not lines[0].startswith("HTTP/1.1 101"):
            raise CheckFailure(f"WebSocket handshake failed: {lines[0]!r}")
        headers: dict[str, str] = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers[k.strip().lower()] = v.strip()
        if headers.get("sec-websocket-accept") != expected_accept:
            raise CheckFailure("WebSocket Sec-WebSocket-Accept mismatch")

    def send_frame(self, opcode: int, payload: bytes) -> None:
        mask = os.urandom(4)
        length = len(payload)
        if length < 126:
            header = bytes((0x80 | opcode, 0x80 | length))
        elif length < 65536:
            header = bytes((0x80 | opcode, 0x80 | 126)) + struct.pack("!H", length)
        else:
            header = bytes((0x80 | opcode, 0x80 | 127)) + struct.pack("!Q", length)
        masked = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
        self.sock.sendall(header + mask + masked)

    def _recv_exact(self, size: int) -> bytes:
        while len(self._rx_buf) < size:
            chunk = self.sock.recv(size - len(self._rx_buf))
            if not chunk:
                raise CheckFailure("WebSocket closed while reading frame")
            self._rx_buf.extend(chunk)
        out = bytes(self._rx_buf[:size])
        del self._rx_buf[:size]
        return out

    def recv_frame(self) -> tuple[bool, int, bytes]:
        b0, b1 = self._recv_exact(2)
        fin = bool(b0 & 0x80)
        opcode = b0 & 0x0F
        length = b1 & 0x7F
        if length == 126:
            length = struct.unpack("!H", self._recv_exact(2))[0]
        elif length == 127:
            length = struct.unpack("!Q", self._recv_exact(8))[0]
        mask = self._recv_exact(4) if (b1 & 0x80) else b""
        payload = self._recv_exact(length)
        if mask:
            payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
        return fin, opcode, payload

    def recv_message(self) -> str:
        msg_opcode: int | None = None
        chunks: list[bytes] = []
        while True:
            fin, opcode, payload = self.recv_frame()
            if opcode == 0x9:  # ping
                self.send_frame(0xA, payload)
                continue
            if opcode == 0xA:  # pong
                continue
            if opcode == 0x8:  # close
                raise CheckFailure("WebSocket closed by browser")
            if opcode == 0x0:
                chunks.append(payload)
            else:
                msg_opcode = opcode
                chunks = [payload]
            if fin and msg_opcode == 0x1:
                return b"".join(chunks).decode("utf-8")

    def close(self) -> None:
        try:
            self.send_frame(0x8, b"\x03\xe8")
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass


class CDPClient:
    def __init__(self, ws_url: str, allowed_origin: str) -> None:
        self.ws = WSClient(ws_url)
        self.serial = 0
        self.allowed_origin = allowed_origin
        self.console_errors: list[str] = []
        self.console_warnings: list[str] = []
        self.page_exceptions: list[str] = []
        self.log_errors: list[str] = []
        self.failed_requests: list[str] = []
        self.external_requests: list[str] = []

    def _handle_event(self, event: dict[str, Any]) -> None:
        method = str(event.get("method", ""))
        params = event.get("params", {}) or {}
        if method == "Runtime.consoleAPICalled":
            ctype = params.get("type")
            args = [
                str(a.get("value", a.get("description", "")))
                for a in params.get("args", [])
            ]
            msg = " ".join(args)
            if ctype == "error":
                self.console_errors.append(msg)
            elif ctype == "warning":
                self.console_warnings.append(msg)
        elif method == "Runtime.exceptionThrown":
            details = params.get("exceptionDetails", {})
            text = details.get("text", "exception")
            exc_desc = (details.get("exception") or {}).get("description", "")
            self.page_exceptions.append(f"{text}: {exc_desc}".strip(": "))
        elif method == "Log.entryAdded":
            entry = params.get("entry", {})
            if entry.get("level") == "error":
                self.log_errors.append(
                    f"{entry.get('source', '')}: {entry.get('text', '')} ({entry.get('url', '')})"
                )
        elif method == "Network.requestWillBeSent":
            url = str((params.get("request") or {}).get("url", ""))
            if url and not (
                url.startswith(self.allowed_origin + "/")
                or url == self.allowed_origin
                or url.startswith(("data:", "about:", "blob:"))
            ):
                self.external_requests.append(url)
        elif method == "Network.responseReceived":
            resp = params.get("response") or {}
            status = int(resp.get("status", 0))
            url = str(resp.get("url", ""))
            if status >= 400:
                self.failed_requests.append(f"HTTP {status} {url}")
        elif method == "Network.loadingFailed":
            url = str(params.get("errorText", "loadingFailed"))
            if not params.get("canceled"):
                self.failed_requests.append(f"loadingFailed: {url}")

    def call(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        self.serial += 1
        req_id = self.serial
        payload = json.dumps(
            {"id": req_id, "method": method, "params": params or {}},
            separators=(",", ":"),
        ).encode("utf-8")
        self.ws.send_frame(0x1, payload)
        while True:
            raw = self.ws.recv_message()
            msg = json.loads(raw)
            if "id" not in msg:
                self._handle_event(msg)
                continue
            if msg.get("id") != req_id:
                continue
            if "error" in msg:
                raise CheckFailure(f"CDP {method} error: {msg['error']}")
            return msg.get("result", {})

    def evaluate(self, expression: str) -> Any:
        result = self.call(
            "Runtime.evaluate",
            {
                "expression": expression,
                "awaitPromise": True,
                "returnByValue": True,
                "userGesture": True,
            },
        )
        if "exceptionDetails" in result:
            raise CheckFailure(f"page JS exception: {result['exceptionDetails']}")
        remote = result.get("result", {})
        if remote.get("subtype") == "error":
            raise CheckFailure(f"page JS error: {remote}")
        return remote.get("value")

    def set_viewport(self, width: int, height: int, *, mobile: bool = False) -> None:
        self.call(
            "Emulation.setDeviceMetricsOverride",
            {
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": mobile,
            },
        )

    def screenshot(self, path: Path) -> int:
        time.sleep(0.18)
        self.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
        res = self.call("Page.captureScreenshot", {"format": "png", "fromSurface": True})
        data = base64.b64decode(res["data"])
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return len(data)

    def press_escape(self) -> None:
        for ev_type in ("keyDown", "keyUp"):
            self.call(
                "Input.dispatchKeyEvent",
                {
                    "type": ev_type,
                    "key": "Escape",
                    "code": "Escape",
                    "windowsVirtualKeyCode": 27,
                    "nativeVirtualKeyCode": 27,
                },
            )

    def mouse_click(self, x: float, y: float) -> None:
        self.call(
            "Input.dispatchMouseEvent",
            {"type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1},
        )
        self.call(
            "Input.dispatchMouseEvent",
            {"type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1},
        )

    def close(self) -> None:
        self.ws.close()


def chrome_json(url: str) -> Any:
    with urllib.request.urlopen(url, timeout=2.5) as resp:
        return json.loads(resp.read().decode("utf-8"))


def chrome_new_target(debug_port: int) -> dict[str, Any]:
    req = urllib.request.Request(
        f"http://127.0.0.1:{debug_port}/json/new?url=about:blank", method="PUT"
    )
    with urllib.request.urlopen(req, timeout=3.0) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    if not isinstance(data, dict) or not data.get("webSocketDebuggerUrl"):
        raise CheckFailure("Chrome /json/new returned no page target")
    return data


def find_chrome_binary() -> Path | None:
    for cand in ("/usr/bin/google-chrome", shutil.which("google-chrome"), shutil.which("chromium"), shutil.which("chromium-browser")):
        if cand and Path(cand).is_file():
            return Path(cand)
    return None


def find_firefox_binary() -> Path | None:
    for cand in ("/usr/bin/firefox", shutil.which("firefox")):
        if cand and Path(cand).is_file():
            return Path(cand)
    return None


def start_chrome(
    chrome_bin: Path, out_dir: Path, allowed_origin: str
) -> tuple[subprocess.Popen[bytes], tempfile.TemporaryDirectory[str], CDPClient, str]:
    profile = tempfile.TemporaryDirectory(dir=str(out_dir), prefix="ui-qa-chrome-")
    proc: subprocess.Popen[bytes] | None = None
    cdp: CDPClient | None = None
    try:
        debug_port = free_port()
        argv = [
            str(chrome_bin),
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            f"--remote-debugging-port={debug_port}",
            "--remote-allow-origins=*",
            f"--user-data-dir={profile.name}",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "about:blank",
        ]
        log_path = out_dir / "chrome-launch.log"
        with log_path.open("wb") as log:
            proc = subprocess.Popen(
                argv,
                env=browser_env(),
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        deadline = time.monotonic() + 25.0
        target: dict[str, Any] | None = None
        last_err = ""
        while time.monotonic() < deadline and proc.poll() is None:
            try:
                targets = chrome_json(f"http://127.0.0.1:{debug_port}/json/list")
                if isinstance(targets, list):
                    target = next(
                        (
                            t
                            for t in targets
                            if t.get("type") == "page" and t.get("webSocketDebuggerUrl")
                        ),
                        None,
                    )
                if target is None:
                    target = chrome_new_target(debug_port)
                if target is not None:
                    break
            except Exception as exc:
                last_err = f"{type(exc).__name__}: {exc}"
            time.sleep(0.1)
        if target is None:
            raise CheckFailure(
                f"Chrome CDP endpoint unavailable (poll={proc.poll()}, lastError={last_err})"
            )
        cdp = CDPClient(str(target["webSocketDebuggerUrl"]), allowed_origin)
        ver = subprocess.run(
            [str(chrome_bin), "--version"],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=10,
            check=False,
        ).stdout.decode("utf-8", errors="replace").strip()
        return proc, profile, cdp, ver
    except BaseException:
        if cdp is not None:
            try:
                cdp.close()
            except Exception:
                pass
        terminate_process_group(proc)
        cleanup_dir(profile)
        raise


def stop_chrome(
    proc: subprocess.Popen[bytes], profile: tempfile.TemporaryDirectory[str], cdp: CDPClient
) -> None:
    try:
        cdp.call("Browser.close")
    except Exception:
        pass
    try:
        cdp.close()
    except Exception:
        pass
    stop_main_process(proc)
    terminate_process_group(proc)
    cleanup_dir(profile)


def js_click_matching_button(cdp: CDPClient, patterns: list[str], scope_selector: str = "body") -> str:
    res = cdp.evaluate(
        """(() => {
            const scope = document.querySelector(%s) || document;
            const patterns = %s;
            const candidates = Array.from(scope.querySelectorAll('button, [role="button"], input[type="checkbox"], [role="switch"]'));
            for (const p of patterns) {
                const re = new RegExp(p, 'i');
                for (const el of candidates) {
                    const text = (el.textContent || '').trim();
                    const aria = (el.getAttribute('aria-label') || '').trim();
                    const attrs = [
                        el.getAttribute('data-action'),
                        el.getAttribute('data-nav-tab'),
                        el.getAttribute('data-path-preset'),
                        el.getAttribute('data-tier'),
                        el.getAttribute('data-set-tier'),
                        el.getAttribute('data-trust-switch'),
                        el.getAttribute('data-trust-state'),
                        el.getAttribute('data-queue-scenario'),
                        el.getAttribute('data-queue-state'),
                        el.getAttribute('data-diag-scenario'),
                        el.getAttribute('data-scenario'),
                        el.getAttribute('data-testid'),
                        el.id
                    ].filter(Boolean);
                    if (re.test(text) || re.test(aria) || attrs.some(a => re.test(a))) {
                        const label = text || aria || attrs.join(',') || el.tagName;
                        el.click();
                        return label;
                    }
                }
            }
            return null;
        })()"""
        % (json.dumps(scope_selector), json.dumps(patterns))
    )
    if not res:
        raise CheckFailure(f"button matching {patterns!r} not found in {scope_selector!r}")
    return str(res)


def js_select_tab(cdp: CDPClient, view: str) -> None:
    labels = list(VIEW_LABEL_FALLBACKS.get(view, (view,)))
    res = cdp.evaluate(
        """(() => {
            const view = %s;
            const labels = %s;
            const findTab = () => {
                let t = document.querySelector(`[role="tab"][data-view="${view}"], [role="tab"][data-nav-tab="${view}"]`);
                if (!t) {
                    const tabs = Array.from(document.querySelectorAll('[role="tab"]'));
                    t = tabs.find(el => labels.some(l => (el.textContent || '').includes(l))) || null;
                }
                return t;
            };
            const tab = findTab();
            if (!tab) return { ok: false, reason: 'tab not found' };
            tab.click();
            const liveTab = findTab();
            if (!liveTab) return { ok: false, reason: 'tab missing after rerender' };
            const selected = liveTab.getAttribute('aria-selected');
            return {
                ok: liveTab.isConnected && selected === 'true',
                selected,
                text: (liveTab.textContent || '').trim(),
            };
        })()"""
        % (json.dumps(view), json.dumps(labels))
    )
    if not isinstance(res, dict) or not res.get("ok"):
        raise CheckFailure(f"tab {view!r} activation failed: {res}")


def js_overflow_check(cdp: CDPClient, label: str) -> dict[str, Any]:
    res = cdp.evaluate(
        """(() => ({
            scrollWidth: document.documentElement.scrollWidth,
            clientWidth: document.documentElement.clientWidth,
            innerWidth: window.innerWidth,
        }))()"""
    )
    if res["scrollWidth"] > res["clientWidth"] or res["scrollWidth"] > res["innerWidth"]:
        raise CheckFailure(f"horizontal overflow at {label}: {res}")
    return res


def js_active_panel_text(cdp: CDPClient) -> str:
    return str(
        cdp.evaluate(
            """(() => {
                const panels = Array.from(document.querySelectorAll('[role="tabpanel"]'));
                const visible = panels.find(p => !p.hidden && getComputedStyle(p).display !== 'none');
                return (visible ? visible.innerText : document.body.innerText) || '';
            })()"""
        )
    )


PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
WORKSPACE_CROP = (320, 1180, 120, 700)  # x0, x1, y0, y1 on 1280x800 desktop capture
WORKSPACE_SAMPLE_STEP = 2
WORKSPACE_BG_TOLERANCE = 12
WORKSPACE_COLOR_BUCKET_STEP = 16
WORKSPACE_MIN_NON_BG_RATIO = 0.015
WORKSPACE_MIN_DISTINCT_BUCKETS = 6
WORKSPACE_MIN_WIDTH = 1000
WORKSPACE_MIN_HEIGHT = 600
MAX_PNG_DIM = 8192


def _paeth_predictor(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def decode_png_rgb_rows(data: bytes) -> tuple[int, int, int, list[bytearray]]:
    """Decode an 8-bit non-interlaced RGB/RGBA PNG (filter types 0-4) using stdlib only."""
    if len(data) < 8 or data[:8] != PNG_SIGNATURE:
        raise ValueError("invalid PNG signature")

    pos = 8
    width = height = bit_depth = color_type = compression = filter_method = interlace = -1
    saw_ihdr = False
    saw_iend = False
    idat = bytearray()

    while pos < len(data):
        if pos + 12 > len(data):
            raise ValueError("truncated PNG chunk header")
        length, chunk_type = struct.unpack(">I4s", data[pos : pos + 8])
        chunk_start = pos + 8
        chunk_end = chunk_start + length
        crc_end = chunk_end + 4
        if crc_end > len(data):
            raise ValueError(f"truncated PNG chunk payload for {chunk_type!r}")
        payload = data[chunk_start:chunk_end]
        expected_crc = struct.unpack(">I", data[chunk_end:crc_end])[0]
        actual_crc = zlib.crc32(payload, zlib.crc32(chunk_type)) & 0xFFFFFFFF
        if actual_crc != expected_crc:
            raise ValueError(f"PNG CRC mismatch in chunk {chunk_type!r}")
        pos = crc_end

        if chunk_type == b"IHDR":
            if saw_ihdr or length != 13:
                raise ValueError("invalid IHDR chunk")
            width, height, bit_depth, color_type, compression, filter_method, interlace = struct.unpack(
                ">IIBBBBB", payload
            )
            saw_ihdr = True
        elif chunk_type == b"IDAT":
            if not saw_ihdr:
                raise ValueError("IDAT encountered before IHDR")
            idat.extend(payload)
        elif chunk_type == b"IEND":
            saw_iend = True
            break

    if not saw_ihdr or not saw_iend or not idat:
        raise ValueError("incomplete PNG stream (missing IHDR/IDAT/IEND)")
    if width <= 0 or height <= 0 or width > MAX_PNG_DIM or height > MAX_PNG_DIM:
        raise ValueError(f"invalid or oversized PNG dimensions: {width}x{height}")
    if bit_depth != 8 or color_type not in (2, 6):
        raise ValueError(
            f"unsupported PNG format (bit_depth={bit_depth}, color_type={color_type}; only 8-bit RGB/RGBA supported)"
        )
    if compression != 0 or filter_method != 0 or interlace != 0:
        raise ValueError(
            f"unsupported PNG encoding (compression={compression}, filter={filter_method}, interlace={interlace})"
        )

    bpp = 3 if color_type == 2 else 4
    stride = width * bpp
    try:
        raw = zlib.decompress(bytes(idat))
    except zlib.error as exc:
        raise ValueError(f"PNG zlib decompression failed: {exc}") from exc

    expected_raw_len = height * (1 + stride)
    if len(raw) != expected_raw_len:
        raise ValueError(f"unexpected decompressed PNG size: got {len(raw)}, expected {expected_raw_len}")

    rows: list[bytearray] = []
    prev = bytearray(stride)
    offset = 0
    for y in range(height):
        ftype = raw[offset]
        offset += 1
        row = bytearray(raw[offset : offset + stride])
        offset += stride
        if ftype == 0:
            pass
        elif ftype == 1:  # Sub
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif ftype == 2:  # Up
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif ftype == 3:  # Average
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:  # Paeth
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth_predictor(a, b, c)) & 0xFF
        else:
            raise ValueError(f"unsupported PNG filter type {ftype} at row {y}")
        rows.append(row)
        prev = row

    return width, height, bpp, rows


def analyze_png_workspace(
    shot_path: Path,
    crop: tuple[int, int, int, int] = WORKSPACE_CROP,
    *,
    step: int = WORKSPACE_SAMPLE_STEP,
    bg_tolerance: int = WORKSPACE_BG_TOLERANCE,
    bucket_step: int = WORKSPACE_COLOR_BUCKET_STEP,
    min_non_bg_ratio: float = WORKSPACE_MIN_NON_BG_RATIO,
    min_distinct_buckets: int = WORKSPACE_MIN_DISTINCT_BUCKETS,
    enforce_desktop_min_size: bool = True,
) -> dict[str, Any]:
    rationale = (
        f"Crop {crop} isolates the right main workspace on 1280x800 captures (excluding topbar/sidebar). "
        f"An empty Firefox workspace renders 0.00% non-background pixels (Chebyshev delta > {bg_tolerance}) "
        f"and 2 quantized color buckets (step={bucket_step}); valid desktop renders show ~45-50% non-bg "
        f"and ~190-205 buckets. Requiring nonBgRatio >= {min_non_bg_ratio:.3f} and distinctBuckets >= "
        f"{min_distinct_buckets} rejects blank or flat two-tone chrome without risking false negatives."
    )
    try:
        data = shot_path.read_bytes()
        width, height, bpp, rows = decode_png_rgb_rows(data)
    except Exception as exc:
        return {
            "status": "Fail",
            "error": f"PNG decode failed (refusing false pass): {type(exc).__name__}: {exc}",
            "thresholdRationale": rationale,
        }

    if enforce_desktop_min_size and (width < WORKSPACE_MIN_WIDTH or height < WORKSPACE_MIN_HEIGHT):
        return {
            "status": "Fail",
            "dimensions": {"width": width, "height": height},
            "error": (
                f"PNG dimensions {width}x{height} smaller than minimum desktop smoke size "
                f"{WORKSPACE_MIN_WIDTH}x{WORKSPACE_MIN_HEIGHT}"
            ),
            "thresholdRationale": rationale,
        }

    x0, x1, y0, y1 = crop
    cx0 = max(0, x0)
    cx1 = min(width, x1)
    cy0 = max(0, y0)
    cy1 = min(height, y1)
    if cx1 <= cx0 or cy1 <= cy0:
        return {
            "status": "Fail",
            "dimensions": {"width": width, "height": height},
            "crop": {"x0": x0, "x1": x1, "y0": y0, "y1": y1},
            "error": f"workspace crop {crop} is empty for PNG {width}x{height}",
            "thresholdRationale": rationale,
        }

    samples: list[tuple[int, int, int]] = []
    exact_counts: dict[tuple[int, int, int], int] = {}
    bucket_counts: dict[tuple[int, int, int], int] = {}
    transparent_samples = 0

    for y in range(cy0, cy1, step):
        row = rows[y]
        for x in range(cx0, cx1, step):
            idx = x * bpp
            if bpp == 4:
                a = row[idx + 3]
                if a == 0:
                    transparent_samples += 1
                    rgb = (255, 255, 255)
                elif a == 255:
                    rgb = (row[idx], row[idx + 1], row[idx + 2])
                else:
                    inv = 255 - a
                    rgb = (
                        (row[idx] * a + 255 * inv + 127) // 255,
                        (row[idx + 1] * a + 255 * inv + 127) // 255,
                        (row[idx + 2] * a + 255 * inv + 127) // 255,
                    )
            else:
                rgb = (row[idx], row[idx + 1], row[idx + 2])
            samples.append(rgb)
            exact_counts[rgb] = exact_counts.get(rgb, 0) + 1
            bkey = (rgb[0] // bucket_step, rgb[1] // bucket_step, rgb[2] // bucket_step)
            bucket_counts[bkey] = bucket_counts.get(bkey, 0) + 1

    total = len(samples)
    dominant_rgb, dominant_count = max(exact_counts.items(), key=lambda kv: kv[1])
    dr, dg, db = dominant_rgb
    non_bg = 0
    for r, g, b in samples:
        if max(abs(r - dr), abs(g - dg), abs(b - db)) > bg_tolerance:
            non_bg += 1
    non_bg_ratio = non_bg / total
    distinct_buckets = len(bucket_counts)
    passed = non_bg_ratio >= min_non_bg_ratio and distinct_buckets >= min_distinct_buckets
    res: dict[str, Any] = {
        "status": "Pass" if passed else "Fail",
        "format": "8-bit RGBA" if bpp == 4 else "8-bit RGB",
        "dimensions": {"width": width, "height": height},
        "crop": {"x0": cx0, "x1": cx1, "y0": cy0, "y1": cy1},
        "sampleStep": step,
        "sampledPixels": total,
        "transparentSampleRatio": round(transparent_samples / total, 6),
        "dominantRgb": list(dominant_rgb),
        "dominantShare": round(dominant_count / total, 6),
        "nonBgRatio": round(non_bg_ratio, 6),
        "distinctBuckets": distinct_buckets,
        "bgChannelTolerance": bg_tolerance,
        "colorBucketStep": bucket_step,
        "thresholds": {
            "minNonBgRatio": min_non_bg_ratio,
            "minDistinctBuckets": min_distinct_buckets,
        },
        "thresholdRationale": rationale,
    }
    if not passed:
        res["error"] = (
            f"Firefox workspace appears blank/uniform: nonBgRatio={non_bg_ratio:.4%} "
            f"(min {min_non_bg_ratio:.2%}), distinctBuckets={distinct_buckets} "
            f"(min {min_distinct_buckets})"
        )
    return res


def js_click_in_active_panel(cdp: CDPClient, selector: str) -> bool:
    return bool(
        cdp.evaluate(
            """(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const el = panel.querySelector(%s);
                if (!el) return false;
                el.click();
                return true;
            })()"""
            % json.dumps(selector)
        )
    )


_CSS_NUM_RE = r"[-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?"
_SCALEX_RE = re.compile(rf"scaleX\(\s*({_CSS_NUM_RE})\s*\)", re.I)
_SCALE_RE = re.compile(rf"\bscale\(\s*({_CSS_NUM_RE})(?:\s*,\s*{_CSS_NUM_RE})?\s*\)", re.I)
_MATRIX3D_RE = re.compile(rf"matrix3d\(\s*({_CSS_NUM_RE})\s*(?:,\s*{_CSS_NUM_RE}\s*){{15}}\)", re.I)
_MATRIX_RE = re.compile(rf"matrix\(\s*({_CSS_NUM_RE})\s*(?:,\s*{_CSS_NUM_RE}\s*){{5}}\)", re.I)
_INLINE_TRANSFORM_DECL_RE = re.compile(r"(?:^|;)\s*transform\s*:\s*([^;]+)", re.I)
_DISALLOWED_SIZE_UNIT_RE = re.compile(r"%|px|rem|em|vw|vh|ch|pt", re.I)
_DISALLOWED_PROGRESS_TRANSITION_PROPS = frozenset(
    {"width", "height", "max-width", "max-height", "min-width", "min-height", "all"}
)
_CSS_PX_RE = re.compile(rf"^\s*({_CSS_NUM_RE})\s*px\s*$", re.I)
_CSS_ZERO_RE = re.compile(r"^\s*0(?:\.0+)?\s*$")


def _is_real_number(val: Any) -> bool:
    return not isinstance(val, bool) and isinstance(val, (int, float)) and math.isfinite(val)


def parse_scale_x_from_transform(transform_str: str | None) -> float | None:
    if not transform_str:
        return None
    s = str(transform_str).strip()
    if not s or s.lower() == "none":
        return None
    m = _SCALEX_RE.search(s)
    if m:
        v = float(m.group(1))
        return v if math.isfinite(v) else None
    m = _MATRIX3D_RE.search(s)
    if m:
        v = float(m.group(1))
        return v if math.isfinite(v) else None
    m = _MATRIX_RE.search(s)
    if m:
        v = float(m.group(1))
        return v if math.isfinite(v) else None
    m = _SCALE_RE.search(s)
    if m:
        v = float(m.group(1))
        return v if math.isfinite(v) else None
    return None


def _extract_inline_transform_value(style_prop: str | None, style_attr: str | None) -> str:
    if style_prop and str(style_prop).strip():
        return str(style_prop).strip()
    if style_attr:
        m = _INLINE_TRANSFORM_DECL_RE.search(str(style_attr))
        if m:
            return m.group(1).strip()
    return ""


def _is_disallowed_progress_size(value: str | None) -> bool:
    if not value:
        return False
    s = str(value).strip().lower()
    if not s or s in ("auto", "inherit", "initial", "unset"):
        return False
    if re.fullmatch(r"100(?:\.0+)?%", s):
        return False
    return bool(_DISALLOWED_SIZE_UNIT_RE.search(s))


def _parse_css_duration_seconds(token: str) -> float | None:
    s = token.strip().lower()
    if not s:
        return None
    m = re.fullmatch(r"([+-]?(?:\d+\.?\d*|\.\d+))(ms|s)", s)
    if not m:
        return None
    val = float(m.group(1))
    return val / 1000.0 if m.group(2) == "ms" else val


def _disallowed_progress_transition_props(
    transition_prop: str | None,
    transition_duration: str | None = None,
) -> list[str]:
    if not transition_prop:
        return []
    props = [raw.strip().lower() for raw in str(transition_prop).split(",")]
    durs: list[float | None] | None = None
    if transition_duration is not None and str(transition_duration).strip() != "":
        durs = [_parse_css_duration_seconds(d) for d in str(transition_duration).split(",")]
    hits: list[str] = []
    for idx, tok in enumerate(props):
        if tok not in _DISALLOWED_PROGRESS_TRANSITION_PROPS:
            continue
        # CSS initial value is transition-property: all with transition-duration: 0s.
        # Only ignore when duration is explicitly known and zero for that slot.
        if durs is not None and len(durs) > 0:
            dur = durs[idx % len(durs)]
            if dur is not None and dur <= 0.0:
                continue
        if tok not in hits:
            hits.append(tok)
    return hits


def validate_progressbars(
    bars_raw: list[dict[str, Any]],
    label: str,
    *,
    min_count: int = 1,
    tolerance: float = PROGRESS_SCALE_TOLERANCE,
    require_inline: bool = True,
) -> dict[str, Any]:
    bar_results: list[dict[str, Any]] = []
    overall_max_delta = 0.0
    for idx, bar in enumerate(bars_raw):
        reasons: list[str] = []
        raw_now = bar.get("ariaValueNow")
        raw_min = bar.get("ariaValueMin")
        raw_max = bar.get("ariaValueMax")
        bar_label = str(bar.get("label") or "").strip()

        val_min = 0.0
        if raw_min is not None and str(raw_min).strip() != "":
            try:
                val_min = float(str(raw_min).strip())
            except ValueError:
                reasons.append(f"invalid aria-valuemin={raw_min!r}")
                val_min = float("nan")
        val_max = 100.0
        if raw_max is not None and str(raw_max).strip() != "":
            try:
                val_max = float(str(raw_max).strip())
            except ValueError:
                reasons.append(f"invalid aria-valuemax={raw_max!r}")
                val_max = float("nan")
        val_now: float | None = None
        if raw_now is None or str(raw_now).strip() == "":
            reasons.append("missing aria-valuenow")
        else:
            try:
                parsed_now = float(str(raw_now).strip())
                if math.isfinite(parsed_now):
                    val_now = parsed_now
                else:
                    reasons.append(f"non-finite aria-valuenow={raw_now!r}")
            except ValueError:
                reasons.append(f"invalid aria-valuenow={raw_now!r}")

        expected: float | None = None
        if (
            val_now is not None
            and math.isfinite(val_min)
            and math.isfinite(val_max)
            and val_max > val_min
        ):
            if val_now < val_min or val_now > val_max:
                reasons.append(
                    f"aria-valuenow {val_now} out of range [{val_min}, {val_max}]"
                )
            else:
                expected = (val_now - val_min) / (val_max - val_min)
        elif not (math.isfinite(val_min) and math.isfinite(val_max) and val_max > val_min):
            reasons.append(f"invalid aria range [{raw_min!r}, {raw_max!r}]")

        nodes = list(bar.get("nodes") or [])
        wh_reasons: list[str] = []
        inline_scale_x: float | None = None
        computed_scale_x: float | None = None
        # Prefer child fill element carrying scaleX/matrix transform; fallback to root node.
        ordered_nodes = [n for n in nodes if not n.get("isRoot")] + [
            n for n in nodes if n.get("isRoot")
        ]
        for node in nodes:
            if not node.get("isRoot"):
                iw = node.get("inlineWidth")
                ih = node.get("inlineHeight")
                if _is_disallowed_progress_size(iw):
                    wh_reasons.append(f"child inline width={iw!r}")
                if _is_disallowed_progress_size(ih):
                    wh_reasons.append(f"child inline height={ih!r}")
            bad_t = _disallowed_progress_transition_props(
                node.get("transitionProperty"),
                node.get("transitionDuration"),
            )
            if bad_t:
                wh_reasons.append(f"disallowed transition-property={bad_t}")
        for node in ordered_nodes:
            it_str = _extract_inline_transform_value(
                node.get("inlineTransform"), node.get("inlineStyleAttr")
            )
            ct_str = str(node.get("computedTransform") or "")
            cand_in = parse_scale_x_from_transform(it_str)
            cand_cp = parse_scale_x_from_transform(ct_str)
            if inline_scale_x is None and cand_in is not None:
                inline_scale_x = cand_in
            if computed_scale_x is None and cand_cp is not None:
                computed_scale_x = cand_cp
            if inline_scale_x is not None and computed_scale_x is not None:
                break

        if wh_reasons:
            reasons.append(f"width/height driven progressbar: {', '.join(wh_reasons)}")
        if require_inline and inline_scale_x is None:
            reasons.append("missing inline scaleX() transform")
        if computed_scale_x is None:
            reasons.append("missing computed matrix()/matrix3d() scaleX")

        inline_delta: float | None = None
        computed_delta: float | None = None
        max_abs_delta: float | None = None
        if expected is not None:
            if inline_scale_x is not None:
                inline_delta = round(abs(inline_scale_x - expected), 6)
                if inline_delta > tolerance:
                    reasons.append(
                        f"inline scaleX={inline_scale_x} differs from expected={expected:.6f} "
                        f"by {inline_delta:.6f} > {tolerance}"
                    )
            if computed_scale_x is not None:
                computed_delta = round(abs(computed_scale_x - expected), 6)
                if computed_delta > tolerance:
                    reasons.append(
                        f"computed scaleX={computed_scale_x} differs from expected={expected:.6f} "
                        f"by {computed_delta:.6f} > {tolerance}"
                    )
            deltas = [d for d in (inline_delta, computed_delta) if d is not None]
            if deltas:
                max_abs_delta = max(deltas)
                overall_max_delta = max(overall_max_delta, max_abs_delta)

        bar_results.append(
            {
                "idx": idx,
                "label": bar_label,
                "ariaValueMin": round(val_min, 4) if math.isfinite(val_min) else None,
                "ariaValueNow": round(val_now, 4) if val_now is not None else None,
                "ariaValueMax": round(val_max, 4) if math.isfinite(val_max) else None,
                "expected": round(expected, 6) if expected is not None else None,
                "inlineScaleX": round(inline_scale_x, 6) if inline_scale_x is not None else None,
                "computedScaleX": round(computed_scale_x, 6) if computed_scale_x is not None else None,
                "inlineDelta": inline_delta,
                "computedDelta": computed_delta,
                "maxAbsDelta": max_abs_delta,
                "tolerance": tolerance,
                "widthHeightDriven": bool(wh_reasons),
                "widthHeightReason": ", ".join(wh_reasons) if wh_reasons else None,
                "ok": not reasons,
                "reasons": reasons,
            }
        )

    all_valid = all(r["ok"] for r in bar_results)
    ok = len(bars_raw) >= min_count and all_valid
    summary = {
        "ok": ok,
        "label": label,
        "barCount": len(bars_raw),
        "minCount": min_count,
        "tolerance": tolerance,
        "toleranceRationale": (
            "0.006 covers integer aria-valuenow rounding (±0.005) + toFixed(4) truncation "
            "(±0.00005) + Chromium matrix float margin after CSS transition settle; "
            "0.02 reference applies only to unsettled mid-transition frames."
        ),
        "maxAbsDelta": round(overall_max_delta, 6),
        "allBarsValid": all_valid if bars_raw else (min_count == 0),
        "invalidBars": [r for r in bar_results if not r["ok"]][:10],
        "bars": bar_results,
    }
    if not ok:
        raise CheckFailure(f"progressbar validation failed at {label}: {summary}")
    return summary


def js_inspect_progressbars(
    cdp: CDPClient,
    label: str,
    *,
    container_selector: str | None = None,
    min_count: int = 1,
    tolerance: float = PROGRESS_SCALE_TOLERANCE,
    settle_timeout: float = 1.5,
) -> dict[str, Any]:
    read_bars_js = (
        """(() => {
            const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
            const scope = %s ? panel.querySelector(%s) : panel;
            if (!scope) return [];
            const bars = Array.from(scope.querySelectorAll('[role="progressbar"]'));
            return bars.map(b => {
                const nodes = [b, ...Array.from(b.querySelectorAll('*'))].map((c, ci) => {
                    const cs = getComputedStyle(c);
                    return {
                        isRoot: ci === 0,
                        inlineTransform: c.style ? (c.style.transform || '') : '',
                        inlineStyleAttr: c.getAttribute('style') || '',
                        computedTransform: cs.transform || '',
                        inlineWidth: c.style ? (c.style.width || '') : '',
                        inlineHeight: c.style ? (c.style.height || '') : '',
                        transitionProperty: cs.transitionProperty || '',
                        transitionDuration: cs.transitionDuration || '',
                    };
                });
                return {
                    label: (b.getAttribute('aria-label') || '').trim().slice(0, 64),
                    ariaValueNow: b.getAttribute('aria-valuenow'),
                    ariaValueMin: b.getAttribute('aria-valuemin'),
                    ariaValueMax: b.getAttribute('aria-valuemax'),
                    nodes,
                };
            });
        })()"""
        % (json.dumps(container_selector), json.dumps(container_selector))
    )
    bars_raw = cdp.evaluate(read_bars_js)
    if bars_raw:
        deadline = time.monotonic() + settle_timeout
        while time.monotonic() < deadline:
            needs_wait = False
            for bar in bars_raw:
                nodes = bar.get("nodes") or []
                ordered = [n for n in nodes if not n.get("isRoot")] + [
                    n for n in nodes if n.get("isRoot")
                ]
                in_sx = None
                cp_sx = None
                for node in ordered:
                    it_str = _extract_inline_transform_value(
                        node.get("inlineTransform"), node.get("inlineStyleAttr")
                    )
                    if in_sx is None:
                        in_sx = parse_scale_x_from_transform(it_str)
                    if cp_sx is None:
                        cp_sx = parse_scale_x_from_transform(node.get("computedTransform"))
                    if in_sx is not None and cp_sx is not None:
                        break
                if in_sx is not None and (cp_sx is None or abs(cp_sx - in_sx) > tolerance):
                    needs_wait = True
                    break
            if not needs_wait:
                break
            time.sleep(0.06)
            bars_raw = cdp.evaluate(read_bars_js)
    return validate_progressbars(bars_raw, label, min_count=min_count, tolerance=tolerance)


def validate_pin_lock_late(
    sec_val: Any,
    sweep_angle_deg: Any,
    *,
    right_opacity: float | None = None,
    left_opacity: float | None = None,
    inline_sweep_angle_deg: float | None = None,
    max_seconds: int = PIN_LOCK_LATE_MAX_SECONDS,
    min_sweep_deg: float = PIN_LOCK_LATE_MIN_SWEEP_DEG,
    max_sweep_deg: float = PIN_LOCK_LATE_MAX_SWEEP_DEG,
) -> dict[str, Any]:
    reasons: list[str] = []
    if isinstance(sec_val, bool) or not isinstance(sec_val, int):
        reasons.append(f"secVal must be int, got {sec_val!r}")
    elif not (0 < sec_val < max_seconds):
        reasons.append(f"secVal={sec_val} must satisfy 0 < secVal < {max_seconds}")
    if not _is_real_number(sweep_angle_deg):
        reasons.append(f"sweepAngleDeg must be finite number, got {sweep_angle_deg!r}")
    elif not (min_sweep_deg < float(sweep_angle_deg) < max_sweep_deg):
        reasons.append(
            f"sweepAngleDeg={sweep_angle_deg} must satisfy {min_sweep_deg} < deg < {max_sweep_deg}"
        )
    if right_opacity is not None:
        if not _is_real_number(right_opacity) or float(right_opacity) > 0.05:
            reasons.append(
                f"rightArc opacity={right_opacity!r} must be <= 0.05 in second half"
            )
    if left_opacity is not None:
        if not _is_real_number(left_opacity) or float(left_opacity) <= 0.5:
            reasons.append(
                f"leftArc opacity={left_opacity!r} must be > 0.5 in second half"
            )
    if inline_sweep_angle_deg is not None:
        if not _is_real_number(inline_sweep_angle_deg):
            reasons.append(
                f"inlineSweepAngleDeg must be finite number, got {inline_sweep_angle_deg!r}"
            )
        elif not (min_sweep_deg < float(inline_sweep_angle_deg) < max_sweep_deg):
            reasons.append(
                f"inlineSweepAngleDeg={inline_sweep_angle_deg} must satisfy {min_sweep_deg} < deg < {max_sweep_deg}"
            )
        elif _is_real_number(sweep_angle_deg) and abs(
            float(sweep_angle_deg) - float(inline_sweep_angle_deg)
        ) > 5.0:
            reasons.append(
                f"sweepAngleDeg={sweep_angle_deg} trails inlineSweepAngleDeg={inline_sweep_angle_deg} by > 5 deg"
            )
    if reasons:
        raise CheckFailure(f"PIN lockout late-state assertion failed: {reasons}")
    return {
        "ok": True,
        "secVal": sec_val,
        "arcAngleDeg": round(float(sweep_angle_deg), 2),
        "inlineSweepAngleDeg": (
            round(float(inline_sweep_angle_deg), 2)
            if inline_sweep_angle_deg is not None
            else None
        ),
        "rightOpacity": right_opacity,
        "leftOpacity": left_opacity,
    }


def parse_css_px(value: str | None) -> float | None:
    if value is None:
        return 0.0
    s = str(value).strip().lower()
    if not s or s in ("auto", "none"):
        return 0.0
    if _CSS_ZERO_RE.match(s):
        return 0.0
    m = _CSS_PX_RE.match(s)
    if not m:
        return None
    v = float(m.group(1))
    return v if math.isfinite(v) else None


def validate_scroll_padding_top(info: dict[str, Any], label: str) -> dict[str, Any]:
    raw_sp = info.get("scrollPaddingTop")
    if "scrollPaddingTopPx" in info and _is_real_number(info["scrollPaddingTopPx"]):
        sp_px: float | None = float(info["scrollPaddingTopPx"])
    else:
        sp_px = parse_css_px(str(raw_sp) if raw_sp is not None else None)
    topbar_h = info.get("topbarHeightPx")
    topbar_pos = str(info.get("topbarPosition") or "")
    reasons: list[str] = []
    if not _is_real_number(topbar_h) or float(topbar_h) <= 0:
        reasons.append(f"invalid sticky topbarHeightPx={topbar_h!r}")
    if sp_px is None:
        reasons.append(f"unparseable scroll-padding-top={raw_sp!r}")
    elif sp_px <= 0:
        reasons.append(f"scroll-padding-top must be > 0, got {raw_sp!r} ({sp_px}px)")
    elif _is_real_number(topbar_h) and sp_px + 0.5 < float(topbar_h):
        reasons.append(
            f"scroll-padding-top {sp_px:.2f}px < sticky topbar height {float(topbar_h):.2f}px"
        )
    deficit = (
        round(max(0.0, float(topbar_h) - sp_px), 2)
        if _is_real_number(topbar_h) and sp_px is not None
        else None
    )
    out = {
        "ok": not reasons,
        "label": label,
        "scrollPaddingTop": raw_sp,
        "scrollPaddingTopPx": round(sp_px, 2) if sp_px is not None else None,
        "topbarHeightPx": round(float(topbar_h), 2) if _is_real_number(topbar_h) else None,
        "topbarPosition": topbar_pos,
        "deficitPx": deficit,
        "reasons": reasons,
    }
    if reasons:
        raise CheckFailure(f"scroll-padding-top check failed at {label}: {out}")
    return out


def js_inspect_scroll_padding_top(cdp: CDPClient, label: str) -> dict[str, Any]:
    info = cdp.evaluate(
        """(() => {
            const sp = getComputedStyle(document.documentElement).scrollPaddingTop || '';
            const topbar = document.querySelector('.lab-topbar, header');
            if (!topbar) return { scrollPaddingTop: sp, topbarHeightPx: 0, topbarPosition: '' };
            const cs = getComputedStyle(topbar);
            const r = topbar.getBoundingClientRect();
            return {
                scrollPaddingTop: sp,
                topbarHeightPx: Math.round(r.height * 100) / 100,
                topbarBottomPx: Math.round(r.bottom * 100) / 100,
                topbarPosition: cs.position || '',
            };
        })()"""
    )
    return validate_scroll_padding_top(info, label)


def validate_fp_groups_overflow(
    info: dict[str, Any],
    label: str,
    *,
    require_groups: bool = True,
) -> dict[str, Any]:
    groups = list(info.get("groups") or [])
    hidden_hits: list[dict[str, Any]] = []
    clipped_hits: list[dict[str, Any]] = []
    for idx, g in enumerate(groups):
        ov = str(g.get("overflow") or "").strip().lower()
        ovx = str(g.get("overflowX") or "").strip().lower()
        ovy = str(g.get("overflowY") or "").strip().lower()
        if "hidden" in (ov, ovx, ovy):
            hidden_hits.append(
                {
                    "idx": idx,
                    "text": str(g.get("text") or "")[:24],
                    "overflow": ov,
                    "overflowX": ovx,
                    "overflowY": ovy,
                }
            )
        sw = g.get("scrollWidth")
        cw = g.get("clientWidth")
        if (
            ovx not in ("", "visible")
            and _is_real_number(sw)
            and _is_real_number(cw)
            and float(sw) > float(cw) + 1.0
        ):
            clipped_hits.append(
                {
                    "idx": idx,
                    "text": str(g.get("text") or "")[:24],
                    "overflowX": ovx,
                    "scrollWidth": sw,
                    "clientWidth": cw,
                }
            )
    reasons: list[str] = []
    if require_groups and not groups:
        reasons.append("no .fp-group elements found")
    if hidden_hits:
        reasons.append(f"{len(hidden_hits)} .fp-group elements use overflow: hidden")
    out = {
        "ok": not reasons,
        "label": label,
        "groupCount": len(groups),
        "hiddenOverflowCount": len(hidden_hits),
        "hiddenHits": hidden_hits[:10],
        "clippedCount": len(clipped_hits),
        "clippedHits": clipped_hits[:10],
        "reasons": reasons,
    }
    if reasons:
        raise CheckFailure(f".fp-group overflow check failed at {label}: {out}")
    return out


def js_inspect_fp_groups_overflow(
    cdp: CDPClient,
    label: str,
    *,
    require_groups: bool = True,
) -> dict[str, Any]:
    info = cdp.evaluate(
        """(() => {
            const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
            const groups = Array.from(panel.querySelectorAll('.fp-group')).map(el => {
                const cs = getComputedStyle(el);
                return {
                    text: (el.textContent || '').trim().slice(0, 24),
                    overflow: cs.overflow || '',
                    overflowX: cs.overflowX || '',
                    overflowY: cs.overflowY || '',
                    scrollWidth: el.scrollWidth,
                    clientWidth: el.clientWidth,
                };
            });
            return { groups };
        })()"""
    )
    return validate_fp_groups_overflow(info, label, require_groups=require_groups)


def validate_toast_inspection(
    info: dict[str, Any],
    label: str,
    *,
    fail_on_overlap: bool = True,
) -> dict[str, Any]:
    if fail_on_overlap and info.get("overlapCount", 0) > 0:
        raise CheckFailure(f"stale toast occludes critical controls at {label}: {info}")
    return info


def js_inspect_toasts(
    cdp: CDPClient,
    label: str,
    *,
    fail_on_overlap: bool = True,
) -> dict[str, Any]:
    info = cdp.evaluate(
        """(() => {
            const region = document.getElementById('toast-region');
            const regionVisible = (() => {
                if (!region) return false;
                const rcs = getComputedStyle(region);
                return rcs.display !== 'none' && rcs.visibility !== 'hidden' && Number.parseFloat(rcs.opacity || '1') > 0.01;
            })();
            const toastNodes = Array.from(
                new Set([
                    ...(region && regionVisible
                        ? Array.from(region.querySelectorAll('.toast-item, [role="status"], [role="alert"]'))
                        : []),
                    ...Array.from(document.querySelectorAll('.toast-item')),
                ])
            );
            const visibleToasts = [];
            for (const t of toastNodes) {
                const inHiddenRegion = region && region.contains(t) && !regionVisible;
                if (inHiddenRegion) continue;
                const cs = getComputedStyle(t);
                const r = t.getBoundingClientRect();
                const opacity = Number.parseFloat(cs.opacity || '1');
                if (cs.display === 'none' || cs.visibility === 'hidden' || !(opacity > 0.01)) continue;
                if (r.width <= 0 || r.height <= 0) continue;
                visibleToasts.push({
                    text: (t.textContent || '').trim().slice(0, 80),
                    rect: { x: r.x, y: r.y, right: r.right, bottom: r.bottom, w: r.width, h: r.height },
                    openAttr: t.getAttribute('data-open'),
                });
            }
            const controls = Array.from(
                document.querySelectorAll('button, input, textarea, select, a, [role="tab"], [role="button"], [data-pin-index]')
            ).filter(el => {
                if (region && region.contains(el)) return false;
                const panel = el.closest('[role="tabpanel"]');
                if (panel && (panel.hidden || getComputedStyle(panel).display === 'none')) return false;
                const type = (el.getAttribute('type') || '').toLowerCase();
                if (type === 'hidden') return false;
                const cs = getComputedStyle(el);
                if (cs.display === 'none' || cs.visibility === 'hidden' || Number.parseFloat(cs.opacity || '1') <= 0.01) return false;
                const r = el.getBoundingClientRect();
                return r.width > 0 && r.height > 0;
            });
            const overlaps = [];
            for (const t of visibleToasts) {
                for (const c of controls) {
                    const cr = c.getBoundingClientRect();
                    const ix = Math.min(t.rect.right, cr.right) - Math.max(t.rect.x, cr.x);
                    const iy = Math.min(t.rect.bottom, cr.bottom) - Math.max(t.rect.y, cr.y);
                    if (ix > 1 && iy > 1) {
                        overlaps.push({
                            toast: t.text,
                            controlTag: c.tagName,
                            controlLabel: ((c.textContent || c.getAttribute('aria-label') || c.getAttribute('placeholder') || c.id || '')).trim().slice(0, 40),
                            overlapPx: { w: Math.round(ix * 10) / 10, h: Math.round(iy * 10) / 10 },
                        });
                    }
                }
            }
            return {
                label: %s,
                visibleCount: visibleToasts.length,
                texts: visibleToasts.map(t => t.text),
                overlapCount: overlaps.length,
                overlaps: overlaps.slice(0, 10),
            };
        })()"""
        % json.dumps(label)
    )
    return validate_toast_inspection(info, label, fail_on_overlap=fail_on_overlap)


def run_firefox_smoke(firefox_bin: Path, out_dir: Path, url: str) -> dict[str, Any]:
    profile = tempfile.TemporaryDirectory(dir=str(out_dir), prefix="ui-qa-firefox-")
    shot = out_dir / "screenshots/firefox-smoke.png"
    shot.parent.mkdir(parents=True, exist_ok=True)
    proc: subprocess.Popen[bytes] | None = None
    try:
        env = browser_env()
        env["MOZ_HEADLESS"] = "1"
        ver = subprocess.run(
            [str(firefox_bin), "--version"],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=10,
            check=False,
        ).stdout.decode("utf-8", errors="replace").strip()
        log_path = out_dir / "firefox-smoke.log"
        argv = [
            str(firefox_bin),
            "--headless",
            "--no-remote",
            "--profile",
            profile.name,
            "--screenshot",
            str(shot),
            "--window-size=1280,800",
            url,
        ]
        with log_path.open("wb") as log:
            proc = subprocess.Popen(
                argv,
                env=env,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        try:
            rc = proc.wait(timeout=35)
        except subprocess.TimeoutExpired:
            terminate_process_group(proc)
            return {
                "status": "Fail",
                "version": ver,
                "mode": "headless-screenshot-smoke",
                "error": "Firefox headless screenshot timed out",
            }
        size = shot.stat().st_size if shot.is_file() else 0
        if rc != 0 or size <= 1024:
            return {
                "status": "Fail",
                "version": ver,
                "mode": "headless-screenshot-smoke",
                "exitCode": rc,
                "screenshot": str(shot) if shot.is_file() else None,
                "bytes": size,
                "error": f"Firefox screenshot failed or too small (exitCode={rc}, bytes={size})",
                "note": "Smoke render check only; interactive DOM assertions executed on Chrome CDP.",
            }
        ws_check = analyze_png_workspace(shot)
        ok = ws_check["status"] == "Pass"
        result: dict[str, Any] = {
            "status": "Pass" if ok else "Fail",
            "version": ver,
            "mode": "headless-screenshot-smoke",
            "exitCode": rc,
            "screenshot": str(shot),
            "bytes": size,
            "workspacePixelCheck": ws_check,
            "note": "Smoke render check with PNG workspace pixel validation; interactive DOM assertions executed on Chrome CDP.",
        }
        if not ok:
            result["error"] = ws_check.get("error", "Firefox workspace pixel check failed")
        return result
    finally:
        stop_main_process(proc, timeout=8.0)
        terminate_process_group(proc)
        cleanup_dir(profile)


def check_browser_runtime(root: Path, out_dir: Path) -> dict[str, Any]:
    docs_root = root / "docs"
    lab_index = docs_root / "phase0/workspace/prototypes/ui-design-system-lab/index.html"
    if not lab_index.is_file():
        return {
            "id": "browser-dom-smoke",
            "status": "Fail",
            "errors": [f"lab index.html missing: {lab_index}"],
        }

    chrome_bin = find_chrome_binary()
    firefox_bin = find_firefox_binary()
    if chrome_bin is None:
        return {
            "id": "browser-dom-smoke",
            "status": "Blocked",
            "errors": ["headless Chrome/Chromium binary not found"],
            "browsers": {"chrome": None, "firefox": str(firefox_bin) if firefox_bin else None},
        }

    shots_dir = out_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    screenshots: list[dict[str, Any]] = []
    errors: list[str] = []
    view_results: dict[str, Any] = {}
    assertions: dict[str, Any] = {}
    toast_checks: dict[str, Any] = {}
    scroll_padding_checks: dict[str, Any] = {}
    fp_group_overflow_checks: dict[str, Any] = {}
    progressbar_checks: dict[str, Any] = {}
    assertions["toasts"] = toast_checks
    assertions["scrollPaddingTop"] = scroll_padding_checks
    assertions["fpGroupOverflow"] = fp_group_overflow_checks
    assertions["progressbars"] = progressbar_checks
    firefox_result: dict[str, Any] = {"status": "NotRun", "reason": "Firefox not installed"}
    chrome_version = ""

    enable_child_subreaper()
    server = StaticServer(docs_root)
    server.start()
    proc: subprocess.Popen[bytes] | None = None
    profile: tempfile.TemporaryDirectory[str] | None = None
    cdp: CDPClient | None = None
    try:
        proc, profile, cdp, chrome_version = start_chrome(chrome_bin, out_dir, server.origin)
        cdp.call("Page.enable")
        cdp.call("Runtime.enable")
        cdp.call("Log.enable")
        cdp.call("Network.enable")
        cdp.call("Page.addScriptToEvaluateOnNewDocument", {"source": TEST_CLOCK_SHIM_JS})

        # 1. Desktop 1280x800 Light
        cdp.set_viewport(1280, 800, mobile=False)
        cdp.call("Page.navigate", {"url": server.lab_url})
        wait_for(
            lambda: cdp.evaluate(
                "document.readyState === 'complete' && !!document.querySelector('[role=\"tablist\"]')"
            ),
            15.0,
            "lab document & tablist",
        )
        time.sleep(0.25)
        light_overflow = js_overflow_check(cdp, "desktop-light")
        tab_info = cdp.evaluate(
            """(() => {
                const tabs = document.querySelectorAll('[role="tab"]').length;
                const posTabindex = Array.from(document.querySelectorAll('[tabindex]'))
                    .filter(el => Number(el.getAttribute('tabindex')) > 0).length;
                return { tabs, posTabindex, theme: document.documentElement.getAttribute('data-theme') };
            })()"""
        )
        if tab_info["tabs"] < 6:
            raise CheckFailure(f"expected >= 6 role=tab controls, found {tab_info['tabs']}")
        if tab_info["posTabindex"] > 0:
            raise CheckFailure(f"found {tab_info['posTabindex']} elements with tabindex > 0")
        assertions["desktopLight"] = {"overflow": light_overflow, **tab_info}
        scroll_padding_checks["desktop"] = js_inspect_scroll_padding_top(cdp, "desktop-1280x800")
        p_light = shots_dir / "desktop-light.png"
        screenshots.append({"name": p_light.name, "path": str(p_light), "bytes": cdp.screenshot(p_light)})

        # 2. Switch to Dark theme
        cur_theme = cdp.evaluate("document.documentElement.getAttribute('data-theme')")
        if cur_theme != "dark":
            js_click_matching_button(
                cdp,
                [r"深色", r"暗色", r"\bdark\b", r"toggle-theme", r"切换.*主题"],
            )
        wait_for(
            lambda: cdp.evaluate("document.documentElement.getAttribute('data-theme') === 'dark'"),
            5.0,
            "data-theme=dark",
        )
        dark_overflow = js_overflow_check(cdp, "desktop-dark")
        assertions["desktopDark"] = {"overflow": dark_overflow}
        p_dark = shots_dir / "desktop-dark.png"
        screenshots.append({"name": p_dark.name, "path": str(p_dark), "bytes": cdp.screenshot(p_dark)})

        # Switch back to light for crisp secondary captures
        js_click_matching_button(
            cdp,
            [r"浅色", r"亮色", r"\blight\b", r"toggle-theme", r"切换.*主题"],
        )
        wait_for(
            lambda: cdp.evaluate("document.documentElement.getAttribute('data-theme') !== 'dark'"),
            5.0,
            "restore light theme",
        )

        # 3. Reduced Motion toggle (keeps --gy-dur-countdown == 60000ms)
        js_click_matching_button(
            cdp,
            [r"reduced-motion", r"toggle-motion", r"减少动", r"Reduced\s*Motion"],
        )
        wait_for(
            lambda: cdp.evaluate(
                "document.documentElement.getAttribute('data-reduced-motion') === 'true'"
            ),
            5.0,
            "data-reduced-motion=true",
        )
        rm_vars = cdp.evaluate(
            """(() => {
                const cs = getComputedStyle(document.documentElement);
                return {
                    fast: cs.getPropertyValue('--gy-dur-fast').trim(),
                    normal: cs.getPropertyValue('--gy-dur-normal').trim(),
                    countdown: cs.getPropertyValue('--gy-dur-countdown').trim(),
                    fadeReduced: cs.getPropertyValue('--gy-dur-fade-reduced').trim(),
                };
            })()"""
        )
        if rm_vars["countdown"] != "60000ms":
            raise CheckFailure(
                f"reduced motion altered --gy-dur-countdown: {rm_vars['countdown']!r}"
            )
        if rm_vars["fadeReduced"] != "120ms":
            raise CheckFailure(
                f"reduced motion expected --gy-dur-fade-reduced == '120ms', got {rm_vars['fadeReduced']!r}"
            )
        if rm_vars["fast"] not in ("0.01ms", "0ms", "0.01s") and not re.match(
            r"^0(\.0+)?1?ms$", rm_vars["fast"]
        ):
            raise CheckFailure(f"--gy-dur-fast did not contract in reduced motion: {rm_vars}")
        assertions["reducedMotion"] = rm_vars
        # Turn reduced motion back off
        js_click_matching_button(
            cdp,
            [r"reduced-motion", r"toggle-motion", r"减少动", r"Reduced\s*Motion"],
        )
        wait_for(
            lambda: cdp.evaluate(
                "document.documentElement.getAttribute('data-reduced-motion') !== 'true'"
            ),
            5.0,
            "restore reduced-motion=false",
        )

        # 4. Traverse all 6 views with view-specific security UX assertions
        for view in REQUIRED_VIEWS:
            js_select_tab(cdp, view)
            time.sleep(0.12)
            ov = js_overflow_check(cdp, f"desktop-view-{view}")
            view_results[view] = {"overflow": ov, "ariaSelected": True}

            if view == "radar":
                for tier_num, expected_sub in (
                    ("2", "中继路径"),
                    ("3", "中继路径"),
                    ("4", "直连路径"),
                ):
                    js_click_matching_button(
                        cdp,
                        [
                            rf"^{tier_num}$",
                            rf"data-tier.*{tier_num}",
                            rf"\bT{tier_num}\b",
                            "Peer Relay" if tier_num == "2" else ("Server Relay" if tier_num == "3" else "耗尽"),
                        ],
                    )
                    time.sleep(0.1)
                    ta_state = cdp.evaluate(
                        """(() => {
                            const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                                .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                            const ta = panel.querySelector('[data-testid="chat-textarea"], textarea');
                            return ta ? {
                                disabled: ta.disabled,
                                ariaDisabled: ta.getAttribute('aria-disabled'),
                                text: panel.innerText || '',
                            } : null;
                        })()"""
                    )
                    if not ta_state:
                        raise CheckFailure(f"radar T{tier_num}: chat <textarea> not found")
                    if not ta_state["disabled"] or ta_state["ariaDisabled"] != "true":
                        raise CheckFailure(
                            f"radar T{tier_num}: DEC-016 violation, textarea not disabled+aria-disabled=true: {ta_state['disabled']}/{ta_state['ariaDisabled']}"
                        )
                    if expected_sub not in ta_state["text"]:
                        raise CheckFailure(
                            f"radar T{tier_num}: missing policy notice containing {expected_sub!r}"
                        )
                # Return to T0 and verify editable
                js_click_matching_button(cdp, [r"^0$", r"\bT0\b", r"局域网"])
                time.sleep(0.1)
                t0_enabled = cdp.evaluate(
                    """(() => {
                        const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                            .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                        const ta = panel.querySelector('[data-testid="chat-textarea"], textarea');
                        return ta ? !ta.disabled : false;
                    })()"""
                )
                if not t0_enabled:
                    raise CheckFailure("radar T0: chat <textarea> should be editable")
                view_results["radar"]["dec016Verified"] = True

            elif view == "queue":
                js_click_matching_button(cdp, [r"^partial-fail$", r"部分失败", r"10\s*文件", r"partial"])
                time.sleep(0.12)
                q_text = js_active_panel_text(cdp)
                q_norm = re.sub(r"\s+", " ", q_text)
                for expected in ("5 已保存", "1 失败", "4 未完成"):
                    if expected not in q_norm:
                        raise CheckFailure(f"queue partial-failure view missing {expected!r}")
                collapsed_check = cdp.evaluate(
                    r"""(() => {
                        const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                            .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                        const toggle = panel.querySelector('[data-action="toggle-batch"]');
                        const list = panel.querySelector('#batch-10-items');
                        const hasForceOverwrite = Array.from(panel.querySelectorAll('button'))
                            .some(btn => (btn.textContent || '').includes('强行覆盖'));
                        const ariaExpanded = toggle ? toggle.getAttribute('aria-expanded') : null;
                        const listHidden = list ? list.hidden : null;
                        const listHasHiddenAttr = list ? list.hasAttribute('hidden') : null;
                        const listDisplay = list ? getComputedStyle(list).display : null;
                        const listHeight = list ? Math.round(list.getBoundingClientRect().height * 100) / 100 : null;
                        const ok = !!toggle && !!list && ariaExpanded === 'false'
                            && listHidden === true && listHasHiddenAttr === true
                            && listDisplay === 'none' && listHeight === 0
                            && !hasForceOverwrite;
                        return {
                            ok,
                            toggleFound: !!toggle,
                            listFound: !!list,
                            ariaExpanded,
                            listHidden,
                            listHasHiddenAttr,
                            listDisplay,
                            listHeight,
                            hasForceOverwrite,
                        };
                    })()"""
                )
                if not collapsed_check["ok"]:
                    raise CheckFailure(
                        f"queue partial-failure must start collapsed and fail-closed: {collapsed_check}"
                    )
                p_q = shots_dir / "queue-batch.png"
                screenshots.append({"name": p_q.name, "path": str(p_q), "bytes": cdp.screenshot(p_q)})

                if not js_click_in_active_panel(cdp, '[data-action="toggle-batch"]'):
                    raise CheckFailure("queue partial-failure missing clickable [data-action='toggle-batch']")
                wait_for(
                    lambda: cdp.evaluate(
                        """(() => {
                            const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                                .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                            const toggle = panel.querySelector('[data-action="toggle-batch"]');
                            const list = panel.querySelector('#batch-10-items');
                            return !!toggle && !!list
                                && toggle.getAttribute('aria-expanded') === 'true'
                                && !list.hidden && !list.hasAttribute('hidden')
                                && getComputedStyle(list).display !== 'none'
                                && list.getBoundingClientRect().height > 0;
                        })()"""
                    ),
                    5.0,
                    "batch-10-items expanded",
                )
                time.sleep(0.15)
                expanded_overflow = js_overflow_check(cdp, "desktop-view-queue-partial-expanded")
                expanded_bars = js_inspect_progressbars(
                    cdp,
                    "queue-batch-expanded",
                    container_selector="#batch-10-items",
                    min_count=10,
                )
                progressbar_checks["queue-batch-expanded"] = expanded_bars
                expanded_check = cdp.evaluate(
                    r"""(() => {
                        const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                            .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                        const toggle = panel.querySelector('[data-action="toggle-batch"]');
                        const list = panel.querySelector('#batch-10-items');
                        if (!toggle || !list) return { ok: false, reason: 'missing toggle or #batch-10-items' };
                        const hasForceOverwrite = Array.from(panel.querySelectorAll('button'))
                            .some(btn => (btn.textContent || '').includes('强行覆盖'));
                        const ok = toggle.getAttribute('aria-expanded') === 'true'
                            && !list.hidden
                            && !hasForceOverwrite;
                        return { ok, hasForceOverwrite };
                    })()"""
                )
                if not expanded_check["ok"]:
                    raise CheckFailure(
                        f"queue partial-failure expanded state check failed: {expanded_check}"
                    )
                cdp.evaluate(
                    """(() => {
                        const t = document.querySelector('[data-action="toggle-batch"]');
                        if (t) t.scrollIntoView({ block: 'start', behavior: 'instant' });
                    })()"""
                )
                time.sleep(0.12)
                p_q_exp = shots_dir / "queue-batch-expanded.png"
                screenshots.append({"name": p_q_exp.name, "path": str(p_q_exp), "bytes": cdp.screenshot(p_q_exp)})
                cdp.evaluate("window.scrollTo(0, 0)")
                view_results["queue"]["partialFailCollapsed"] = collapsed_check
                view_results["queue"]["partialFailExpanded"] = {
                    "overflow": expanded_overflow,
                    "barCount": expanded_bars["barCount"],
                    "allBarsValid": expanded_bars["allBarsValid"],
                    "maxAbsDelta": expanded_bars["maxAbsDelta"],
                    "tolerance": expanded_bars["tolerance"],
                    "hasForceOverwrite": expanded_check["hasForceOverwrite"],
                    "bars": expanded_bars["bars"],
                }

                js_click_matching_button(cdp, [r"^normal$", r"正常四级进度"])
                time.sleep(0.1)
                bar_check = js_inspect_progressbars(cdp, "queue-normal", min_count=1)
                progressbar_checks["queue-normal"] = bar_check

                js_click_matching_button(cdp, [r"^unsupported-fs$", r"DiskPublishUnsupportedFs", r"不支持原子"])
                time.sleep(0.1)
                fs_check = cdp.evaluate(
                    """(() => {
                        const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                            .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                        const hasForce = Array.from(panel.querySelectorAll('button'))
                            .some(btn => (btn.textContent || '').includes('强行覆盖'));
                        return { text: panel.innerText || '', hasForce };
                    })()"""
                )
                if fs_check["hasForce"]:
                    raise CheckFailure("queue DiskPublishUnsupportedFs must not offer '强行覆盖' button")
                if "DiskPublishUnsupportedFs" not in fs_check["text"] and "无覆盖原子写入" not in fs_check["text"]:
                    raise CheckFailure("queue DiskPublishUnsupportedFs notice missing")
                view_results["queue"]["partialAndFailClosedVerified"] = True

            elif view == "trust":
                fp_check = cdp.evaluate(
                    """(() => {
                        const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                            .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                        const nodes = Array.from(panel.querySelectorAll('[data-fingerprint-raw]'));
                        if (nodes.length === 0) return { ok: false, reason: 'missing [data-fingerprint-raw]' };
                        const results = [];
                        for (const n of nodes) {
                            const raw = (n.getAttribute('data-fingerprint-raw') || '').trim();
                            const visible = (n.textContent || '');
                            const compact = visible.replace(/\\s+/g, '').toLowerCase();
                            const hasEllipsis = visible.includes('…') || visible.includes('...');
                            const ok = /^[0-9a-f]{64}$/.test(raw) && compact.includes(raw) && !hasEllipsis;
                            results.push({ ok, rawLen: raw.length, hasEllipsis, containsFull: compact.includes(raw) });
                        }
                        return { ok: results.every(r => r.ok), results };
                    })()"""
                )
                if not fp_check["ok"]:
                    raise CheckFailure(f"trust 64-hex fingerprint check failed: {fp_check}")

                js_click_matching_button(cdp, [r"^Pending$", r"\bPending\b", r"待确认"])
                time.sleep(0.1)
                pending_check = cdp.evaluate(
                    """(() => {
                        const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                            .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                        const chk = panel.querySelector('[data-testid="trust-verify-checkbox"]');
                        const btn = panel.querySelector('[data-testid="trust-confirm-btn"]') ||
                            Array.from(panel.querySelectorAll('button'))
                                .find(b => (b.textContent || '').includes('确认信任'));
                        return btn ? {
                            found: true,
                            disabled: btn.disabled,
                            checkboxFound: !!chk,
                            checkboxChecked: chk ? chk.checked : null,
                        } : { found: false };
                    })()"""
                )
                if (
                    not pending_check.get("found")
                    or not pending_check.get("disabled")
                    or pending_check.get("checkboxChecked") is True
                ):
                    raise CheckFailure(f"trust Pending confirm button must be disabled before checkbox: {pending_check}")

                js_click_matching_button(cdp, [r"^MismatchLocked$", r"MismatchLocked", r"错配"])
                time.sleep(0.12)
                mm_text = js_active_panel_text(cdp)
                if "[≠]" not in mm_text:
                    raise CheckFailure("trust MismatchLocked view missing '[≠]' diff marker")
                fp_group_overflow_checks["desktop-trust-mismatch"] = js_inspect_fp_groups_overflow(
                    cdp, "desktop-trust-mismatch"
                )
                p_mm = shots_dir / "trust-mismatch.png"
                screenshots.append({"name": p_mm.name, "path": str(p_mm), "bytes": cdp.screenshot(p_mm)})
                view_results["trust"]["fingerprintAndMismatchVerified"] = True

            elif view == "diag":
                d_text = js_active_panel_text(cdp)
                if "已观测事实" not in d_text or "未知" not in d_text:
                    raise CheckFailure("R3 diag view missing '已观测事实' or '未知' section")
                toast_checks["diag-r3"] = js_inspect_toasts(cdp, "diag-r3", fail_on_overlap=True)
                p_diag = shots_dir / "diag-r3.png"
                screenshots.append({"name": p_diag.name, "path": str(p_diag), "bytes": cdp.screenshot(p_diag)})
                view_results["diag"]["factsAndUnknownVerified"] = True

            elif view == "web":
                js_click_matching_button(cdp, [r"^open-http-dialog$", r"开启\s*HTTP\s*兼容", r"HTTP\s*兼容档", r"开启明文\s*HTTP"])
                wait_for(
                    lambda: cdp.evaluate(
                        """(() => {
                            const d = document.querySelector('[role="alertdialog"][data-open="true"]') ||
                                Array.from(document.querySelectorAll('[role="alertdialog"]')).find(el => {
                                    const rr = el.getBoundingClientRect();
                                    return rr.width > 0 && rr.height > 0;
                                });
                            if (!d) return false;
                            const r = d.getBoundingClientRect();
                            return r.width > 0 && r.height > 0;
                        })()"""
                    ),
                    5.0,
                    "HTTP warning alertdialog",
                )
                dlg_state = cdp.evaluate(
                    """(() => {
                        const d = document.querySelector('[role="alertdialog"][data-open="true"]') ||
                            Array.from(document.querySelectorAll('[role="alertdialog"]')).find(el => {
                                const rr = el.getBoundingClientRect();
                                return rr.width > 0 && rr.height > 0;
                            });
                        if (!d) return null;
                        const text = d.innerText || '';
                        const activeEl = document.activeElement;
                        const activeText = (activeEl?.textContent || '').trim();
                        const initialFocusAttr = activeEl?.getAttribute('data-initial-focus') || null;
                        const riskChk = d.querySelector('[data-testid="http-risk-checkbox"]');
                        const confirmBtn = d.querySelector('[data-testid="http-confirm-danger-btn"]') ||
                            Array.from(d.querySelectorAll('button'))
                                .find(b => (b.textContent || '').includes('确认开启'));
                        const r = d.getBoundingClientRect();
                        return {
                            text,
                            activeText,
                            initialFocusAttr,
                            checkboxFound: !!riskChk,
                            checkboxChecked: riskChk ? riskChk.checked : null,
                            confirmFound: !!confirmBtn,
                            confirmDisabled: confirmBtn ? confirmBtn.disabled : null,
                            rect: { x: r.x, y: r.y, w: r.width, h: r.height },
                        };
                    })()"""
                )
                if not dlg_state:
                    raise CheckFailure("HTTP alertdialog disappeared before inspection")
                if "保持 HTTPS 安全模式" not in dlg_state["activeText"]:
                    raise CheckFailure(
                        f"HTTP alertdialog initial focus must be on '保持 HTTPS 安全模式', got {dlg_state['activeText']!r}"
                    )
                if "Secure Context" not in dlg_state["text"] or "防篡改" not in dlg_state["text"]:
                    raise CheckFailure("HTTP alertdialog missing 'Secure Context' or '防篡改' disclosure")
                if (
                    not dlg_state["confirmFound"]
                    or not dlg_state["confirmDisabled"]
                    or dlg_state["checkboxChecked"] is True
                ):
                    raise CheckFailure(
                        f"HTTP alertdialog danger confirm button must be disabled before checkbox: {dlg_state}"
                    )
                p_http = shots_dir / "http-warning-modal.png"
                screenshots.append({"name": p_http.name, "path": str(p_http), "bytes": cdp.screenshot(p_http)})

                # Click backdrop outside alertdialog rect -> must NOT close
                r = dlg_state["rect"]
                click_x = max(4.0, r["x"] - 16.0) if r["x"] > 24 else 4.0
                click_y = max(4.0, r["y"] - 16.0) if r["y"] > 24 else 4.0
                cdp.mouse_click(click_x, click_y)
                time.sleep(0.15)
                still_open = cdp.evaluate(
                    """(() => {
                        const d = document.querySelector('[role="alertdialog"][data-open="true"]') ||
                            Array.from(document.querySelectorAll('[role="alertdialog"]')).find(el => {
                                const rr = el.getBoundingClientRect();
                                return rr.width > 0 && rr.height > 0;
                            });
                        if (!d) return false;
                        const rr = d.getBoundingClientRect();
                        return rr.width > 0 && rr.height > 0;
                    })()"""
                )
                if not still_open:
                    raise CheckFailure("HTTP alertdialog closed on backdrop click (must be non-dismissible)")

                # Press Escape -> MUST safely close
                cdp.press_escape()
                wait_for(
                    lambda: cdp.evaluate(
                        """(() => {
                            const d = document.querySelector('[role="alertdialog"][data-open="true"]') ||
                                Array.from(document.querySelectorAll('[role="alertdialog"]')).find(el => {
                                    const rr = el.getBoundingClientRect();
                                    return rr.width > 0 && rr.height > 0;
                                });
                            if (!d) return true;
                            const rr = d.getBoundingClientRect();
                            return rr.width === 0 || rr.height === 0;
                        })()"""
                    ),
                    5.0,
                    "HTTP alertdialog close on Esc",
                )
                view_results["web"]["httpModalVerified"] = True

            elif view == "settings":
                s_text = js_active_panel_text(cdp)
                if "trust_pins.json" not in s_text or "不包含" not in s_text:
                    raise CheckFailure("settings view missing trust_pins.json backup exclusion notice")
                view_results["settings"]["backupIsolationVerified"] = True

            if view != "queue":
                extra_bars = js_inspect_progressbars(cdp, f"desktop-view-{view}", min_count=0)
                if extra_bars["barCount"] > 0:
                    progressbar_checks[f"desktop-view-{view}"] = extra_bars

        # 5. Mobile 390x844 Web Portal touch targets + overflow + toast occlusion
        cdp.set_viewport(390, 844, mobile=True)
        cdp.evaluate("window.scrollTo(0, 0)")
        js_select_tab(cdp, "web")
        time.sleep(0.2)
        mob_overflow = js_overflow_check(cdp, "mobile-390x844-web")
        scroll_padding_checks["mobile"] = js_inspect_scroll_padding_top(cdp, "mobile-390x844")
        touch_check = cdp.evaluate(
            """(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const targets = [];
                const seen = new Set();
                for (const el of panel.querySelectorAll('button, input')) {
                    if (seen.has(el)) continue;
                    seen.add(el);
                    const type = (el.getAttribute('type') || '').toLowerCase();
                    if (type === 'hidden' || type === 'checkbox' || type === 'file') continue;
                    const style = getComputedStyle(el);
                    if (style.display === 'none' || style.visibility === 'hidden') continue;
                    const r = el.getBoundingClientRect();
                    if (r.width === 0 && r.height === 0) continue;
                    targets.push({
                        tag: el.tagName,
                        label: ((el.textContent || el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.id || '')).trim().slice(0, 32),
                        w: Math.round(r.width * 100) / 100,
                        h: Math.round(r.height * 100) / 100,
                        ok: r.width >= 44 && r.height >= 44,
                    });
                }
                const bad = targets.filter(t => !t.ok);
                return { ok: targets.length > 0 && bad.length === 0, count: targets.length, bad };
            })()"""
        )
        assertions["mobilePortal"] = {"overflow": mob_overflow, "touchTargets": touch_check}
        if not touch_check["ok"]:
            raise CheckFailure(f"mobile 390x844 touch targets < 44x44px: {touch_check}")
        toast_checks["mobile-portal"] = js_inspect_toasts(
            cdp, "mobile-portal", fail_on_overlap=True
        )
        p_mob = shots_dir / "mobile-portal.png"
        screenshots.append({"name": p_mob.name, "path": str(p_mob), "bytes": cdp.screenshot(p_mob)})

        # 5b. Mobile 390x844 scrolled to Step 2 6-digit PIN box
        pin_scroll_state = cdp.evaluate(
            """(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const pinGroup = panel.querySelector('.pin-group')
                    || panel.querySelector('[data-pin-index="0"]')?.parentElement
                    || panel.querySelector('#pin-countdown-ring');
                if (!pinGroup) return { found: false };
                pinGroup.scrollIntoView({ block: 'center', behavior: 'instant' });
                return { found: true };
            })()"""
        )
        if not pin_scroll_state["found"]:
            raise CheckFailure("mobile-portal-pin: Step 2 6-digit PIN group not found")
        time.sleep(0.15)
        mob_pin_overflow = js_overflow_check(cdp, "mobile-390x844-web-pin")
        mob_pin_vis = cdp.evaluate(
            """(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const pinInputs = Array.from(panel.querySelectorAll('[data-pin-index], [data-pin-cell], input[maxlength="1"], input[inputmode="numeric"]'));
                const pinGroup = panel.querySelector('.pin-group') || pinInputs[0]?.parentElement;
                const r = pinGroup ? pinGroup.getBoundingClientRect() : null;
                const visible = !!r && r.height > 0 && r.bottom > 0 && r.top < window.innerHeight;
                return { pinCount: pinInputs.length, visible, rect: r ? { top: Math.round(r.top), bottom: Math.round(r.bottom), w: Math.round(r.width), h: Math.round(r.height) } : null };
            })()"""
        )
        if mob_pin_vis["pinCount"] < 6 or not mob_pin_vis["visible"]:
            raise CheckFailure(f"mobile-portal-pin: 6-digit PIN box not visible in viewport: {mob_pin_vis}")
        assertions["mobilePortalPin"] = {"overflow": mob_pin_overflow, **mob_pin_vis}
        p_mob_pin = shots_dir / "mobile-portal-pin.png"
        screenshots.append({"name": p_mob_pin.name, "path": str(p_mob_pin), "bytes": cdp.screenshot(p_mob_pin)})

        # 5c. Mobile 390x844 Trust MismatchLocked (zero horizontal overflow)
        cdp.evaluate("window.scrollTo(0, 0)")
        js_select_tab(cdp, "trust")
        time.sleep(0.15)
        js_click_matching_button(cdp, [r"^MismatchLocked$", r"MismatchLocked", r"错配"])
        time.sleep(0.15)
        mob_mm_overflow = js_overflow_check(cdp, "mobile-390x844-trust-mismatch")
        mob_mm_check = cdp.evaluate(
            """(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const text = panel.innerText || '';
                const fps = Array.from(panel.querySelectorAll('[data-fingerprint-raw]'));
                const fpOverflowCount = fps.filter(el => el.scrollWidth > el.clientWidth + 1).length;
                return { hasDiffMarker: text.includes('[≠]'), fpCount: fps.length, fpOverflowCount };
            })()"""
        )
        if not mob_mm_check["hasDiffMarker"] or mob_mm_check["fpCount"] == 0:
            raise CheckFailure(f"mobile-trust-mismatch missing '[≠]' or fingerprints: {mob_mm_check}")
        fp_group_overflow_checks["mobile-trust-mismatch"] = js_inspect_fp_groups_overflow(
            cdp, "mobile-trust-mismatch"
        )
        toast_checks["mobile-trust-mismatch"] = js_inspect_toasts(
            cdp, "mobile-trust-mismatch", fail_on_overlap=True
        )
        assertions["mobileTrustMismatch"] = {"overflow": mob_mm_overflow, **mob_mm_check}
        p_mob_mm = shots_dir / "mobile-trust-mismatch.png"
        screenshots.append({"name": p_mob_mm.name, "path": str(p_mob_mm), "bytes": cdp.screenshot(p_mob_mm)})

        # 5d. Mobile 390x844 scrolled to second fingerprint panel (c742 + [≠])
        peer2_state = cdp.evaluate(
            r"""(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const fpPanels = Array.from(panel.querySelectorAll('.fp-panel'));
                const targetIdx = fpPanels.findIndex(p => {
                    const t = (p.innerText || '').toLowerCase();
                    return t.includes('c742') && t.includes('[≠]');
                });
                const peer2 = targetIdx >= 0 ? fpPanels[targetIdx] : (fpPanels[1] || null);
                if (!peer2) return { found: false, panelCount: fpPanels.length };
                peer2.scrollIntoView({ block: 'center', behavior: 'instant' });
                return { found: true, panelCount: fpPanels.length, targetIdx };
            })()"""
        )
        if not peer2_state.get("found"):
            raise CheckFailure(f"mobile-trust-mismatch-peer2 panel not found: {peer2_state}")
        time.sleep(0.15)
        mob_mm_peer2_overflow = js_overflow_check(cdp, "mobile-390x844-trust-mismatch-peer2")
        peer2_check = cdp.evaluate(
            r"""(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const fpPanels = Array.from(panel.querySelectorAll('.fp-panel'));
                const targetIdx = fpPanels.findIndex(p => {
                    const t = (p.innerText || '').toLowerCase();
                    return t.includes('c742') && t.includes('[≠]');
                });
                const peer2 = targetIdx >= 0 ? fpPanels[targetIdx] : null;
                if (!peer2) return { ok: false, reason: 'peer2 panel with c742 and [≠] not found' };
                const pr = peer2.getBoundingClientRect();
                const topbar = document.querySelector('.lab-topbar, header');
                const topbarBottom = topbar ? topbar.getBoundingClientRect().bottom : 0;
                const spPx = Number.parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop || '0') || 0;
                const rawEl = peer2.querySelector('[data-fingerprint-raw]');
                const rawHex = rawEl ? (rawEl.getAttribute('data-fingerprint-raw') || '').trim().toLowerCase() : '';
                const visibleText = peer2.innerText || '';
                const charsHex = Array.from(peer2.querySelectorAll('.fp-chars'))
                    .map(e => (e.textContent || '').trim())
                    .join('')
                    .toLowerCase();
                const hasEllipsis = visibleText.includes('…') || visibleText.includes('...');
                const hasFull64Hex = /^[0-9a-f]{64}$/.test(rawHex) && charsHex === rawHex && !hasEllipsis;
                const hasC742 = visibleText.toLowerCase().includes('c742');
                const hasDiffMarker = visibleText.includes('[≠]');
                const fullyVisible = pr.top >= topbarBottom - 1 && pr.bottom <= window.innerHeight + 1
                    && pr.left >= -1 && pr.right <= window.innerWidth + 1;
                const groups = Array.from(peer2.querySelectorAll('.fp-group'));
                const hiddenOverflowGroups = groups.filter(g => {
                    const cs = getComputedStyle(g);
                    return [cs.overflow, cs.overflowX, cs.overflowY].some(v => (v || '').toLowerCase() === 'hidden');
                }).length;
                const outsideGroups = groups.filter(g => {
                    const gr = g.getBoundingClientRect();
                    return gr.left < pr.left - 1 || gr.right > pr.right + 1
                        || gr.top < pr.top - 1 || gr.bottom > pr.bottom + 1;
                }).length;
                const clippedGroups = groups.filter(g => {
                    const cs = getComputedStyle(g);
                    return (cs.overflowX || '').toLowerCase() !== 'visible' && g.scrollWidth > g.clientWidth + 1;
                }).length;
                const ok = targetIdx === 1 && hasC742 && hasDiffMarker && hasFull64Hex
                    && fullyVisible && hiddenOverflowGroups === 0 && outsideGroups === 0 && clippedGroups === 0;
                return {
                    ok,
                    targetIdx,
                    hasC742,
                    hasDiffMarker,
                    hasFull64Hex,
                    hasEllipsis,
                    fullyVisible,
                    scrollPaddingTopPx: Math.round(spPx * 100) / 100,
                    topbarBottomPx: Math.round(topbarBottom * 100) / 100,
                    panelRect: {
                        top: Math.round(pr.top * 100) / 100,
                        bottom: Math.round(pr.bottom * 100) / 100,
                        left: Math.round(pr.left * 100) / 100,
                        right: Math.round(pr.right * 100) / 100,
                        w: Math.round(pr.width * 100) / 100,
                        h: Math.round(pr.height * 100) / 100,
                    },
                    groupCount: groups.length,
                    hiddenOverflowGroups,
                    outsideGroups,
                    clippedGroups,
                };
            })()"""
        )
        if not peer2_check.get("ok"):
            raise CheckFailure(f"mobile-trust-mismatch-peer2 assertion failed: {peer2_check}")
        fp_group_overflow_checks["mobile-trust-mismatch-peer2"] = js_inspect_fp_groups_overflow(
            cdp, "mobile-trust-mismatch-peer2"
        )
        toast_checks["mobile-trust-mismatch-peer2"] = js_inspect_toasts(
            cdp, "mobile-trust-mismatch-peer2", fail_on_overlap=True
        )
        assertions["mobileTrustMismatchPeer2"] = {"overflow": mob_mm_peer2_overflow, **peer2_check}
        p_mob_mm2 = shots_dir / "mobile-trust-mismatch-peer2.png"
        screenshots.append({"name": p_mob_mm2.name, "path": str(p_mob_mm2), "bytes": cdp.screenshot(p_mob_mm2)})

        # 6. PIN 5-wrong lockout + 60s countdown ring (initial, ~2.5s mid, and <30s late capture)
        cdp.set_viewport(1280, 800, mobile=False)
        cdp.evaluate("window.scrollTo(0, 0)")
        js_select_tab(cdp, "web")
        time.sleep(0.15)
        toast_checks["trust-pin-lock-after-tab"] = js_inspect_toasts(
            cdp, "trust-pin-lock-after-tab", fail_on_overlap=True
        )
        js_click_matching_button(cdp, [r"^pin-lock-5$", r"错\s*5\s*次", r"5\s*次.*锁", r"触发.*锁"])
        time.sleep(0.25)
        read_ring_js = r"""(() => {
            const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
            const ring = panel.querySelector('#pin-countdown-ring, [data-countdown-ring]');
            const secEl = panel.querySelector('#pin-lock-seconds');
            const secText = (secEl ? secEl.textContent : '') || '';
            const secMatch = secText.match(/(\d+)/) || (panel.innerText || '').match(/(\d+)\s*(?:秒|s\b)/);
            const secVal = secMatch ? Number.parseInt(secMatch[1], 10) : null;
            const arcs = ring ? Array.from(ring.querySelectorAll('.ring-arc')) : [];
            const numRe = '(-?\\d+(?:\\.\\d+)?(?:e[-+]?\\d+)?)';
            const rotRe = new RegExp('rotate\\(\\s*' + numRe + 'deg\\s*\\)', 'i');
            const matRe = new RegExp('matrix\\(\\s*' + numRe + '\\s*,\\s*' + numRe + '\\s*,', 'i');
            const arcStates = arcs.map((arc, idx) => {
                const inlineT = arc.style.transform || '';
                const compT = getComputedStyle(arc).transform || '';
                const opacity = Number.parseFloat(getComputedStyle(arc).opacity || '1');
                let inlineDeg = null;
                const rotM = inlineT.match(rotRe);
                if (rotM) {
                    inlineDeg = ((Number.parseFloat(rotM[1]) % 360) + 360) % 360;
                }
                let compDeg = null;
                const matM = compT.match(matRe);
                if (matM) {
                    const a = Number.parseFloat(matM[1]);
                    const b = Number.parseFloat(matM[2]);
                    compDeg = ((Math.atan2(b, a) * 180 / Math.PI) % 360 + 360) % 360;
                }
                return {
                    idx,
                    inlineT,
                    compT,
                    opacity,
                    inlineDeg: inlineDeg !== null ? Math.round(inlineDeg * 100) / 100 : null,
                    compDeg: compDeg !== null ? Math.round(compDeg * 100) / 100 : null,
                };
            });
            const visibleArcs = arcStates.filter(a => a.opacity > 0.05);
            const nonZeroAngle = (deg) => deg !== null && deg >= 2.0 && deg <= 358.0;
            const hasNonZeroRotation = visibleArcs.some(
                a => nonZeroAngle(a.compDeg) && (a.inlineDeg === null || nonZeroAngle(a.inlineDeg))
            );
            const maxAngleDeg = visibleArcs.reduce((mx, a) => {
                const d = a.compDeg !== null ? (a.compDeg > 180 ? 360 - a.compDeg : a.compDeg) : 0;
                return Math.max(mx, d);
            }, 0);
            const normZero = (deg) => (deg === null || deg >= 359.5) ? 0 : deg;
            const rightArc = arcStates[0] || null;
            const leftArc = arcStates[1] || null;
            let sweepAngleDeg = null;
            if (rightArc && rightArc.opacity > 0.05 && rightArc.compDeg !== null) {
                sweepAngleDeg = normZero(rightArc.compDeg);
            } else if (leftArc && leftArc.opacity > 0.05 && rightArc && rightArc.opacity <= 0.05 && leftArc.compDeg !== null) {
                sweepAngleDeg = 180 + normZero(leftArc.compDeg);
            }
            let inlineSweepAngleDeg = null;
            if (rightArc && rightArc.opacity > 0.05 && rightArc.inlineDeg !== null) {
                inlineSweepAngleDeg = normZero(rightArc.inlineDeg);
            } else if (leftArc && leftArc.opacity > 0.05 && rightArc && rightArc.opacity <= 0.05 && leftArc.inlineDeg !== null) {
                inlineSweepAngleDeg = 180 + normZero(leftArc.inlineDeg);
            }
            return {
                hasRing: !!ring,
                secText: secText.trim(),
                secVal,
                arcStates,
                hasNonZeroRotation,
                maxAngleDeg: Math.round(maxAngleDeg * 100) / 100,
                rightOpacity: rightArc ? rightArc.opacity : null,
                leftOpacity: leftArc ? leftArc.opacity : null,
                rightCompDeg: rightArc ? rightArc.compDeg : null,
                leftCompDeg: leftArc ? leftArc.compDeg : null,
                rightInlineDeg: rightArc ? rightArc.inlineDeg : null,
                leftInlineDeg: leftArc ? leftArc.inlineDeg : null,
                sweepAngleDeg: sweepAngleDeg !== null ? Math.round(sweepAngleDeg * 100) / 100 : null,
                inlineSweepAngleDeg: inlineSweepAngleDeg !== null ? Math.round(inlineSweepAngleDeg * 100) / 100 : null,
                clockOffsetMs: typeof globalThis.__gyTestClockOffsetMs === 'number' ? globalThis.__gyTestClockOffsetMs : 0,
            };
        })()"""
        lock_state = cdp.evaluate(
            r"""(() => {
                const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                    .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                const pinInputs = Array.from(panel.querySelectorAll('[data-pin-index], [data-pin-cell], input[maxlength="1"], input[inputmode="numeric"]'));
                const disabledCount = pinInputs.filter(el => el.disabled).length;
                const lockedPanel = panel.querySelector('[data-pin-locked="true"]');
                const hasLockedPanel = !!lockedPanel;
                const hasRing = !!panel.querySelector('[data-countdown-ring], #pin-countdown-ring, [class*="countdown"], [class*="lock-ring"]');
                const text = panel.innerText || '';
                const hasSeconds = /(?:60|5[0-9]|4[0-9])\s*秒|\b(?:60|5[0-9])s\b/.test(text);
                if (lockedPanel) {
                    const r = lockedPanel.getBoundingClientRect();
                    if (r.top < 0 || r.bottom > window.innerHeight) {
                        lockedPanel.scrollIntoView({ block: 'center', behavior: 'instant' });
                    }
                }
                return { pinCount: pinInputs.length, disabledCount, hasLockedPanel, hasRing, hasSeconds };
            })()"""
        )
        assertions["pinLock"] = lock_state
        if lock_state["pinCount"] < 6 or lock_state["disabledCount"] < 6:
            raise CheckFailure(f"PIN lockout must disable all 6 PIN cells: {lock_state}")
        if not lock_state["hasLockedPanel"]:
            raise CheckFailure(f"PIN lockout missing [data-pin-locked='true'] panel: {lock_state}")
        if not (lock_state["hasRing"] and lock_state["hasSeconds"]):
            raise CheckFailure(f"PIN lockout missing countdown ring or 60s text: {lock_state}")
        toast_checks["trust-pin-lock"] = js_inspect_toasts(
            cdp, "trust-pin-lock", fail_on_overlap=True
        )
        initial_ring = cdp.evaluate(read_ring_js)
        p_lock = shots_dir / "trust-pin-lock.png"
        screenshots.append({"name": p_lock.name, "path": str(p_lock), "bytes": cdp.screenshot(p_lock)})

        # Wait ~2.5s and verify countdown decremented & dual-semicircle ring rotated away from 0 deg
        time.sleep(2.5)
        mid_ring = cdp.evaluate(read_ring_js)
        sec_decremented = (
            isinstance(initial_ring.get("secVal"), int)
            and isinstance(mid_ring.get("secVal"), int)
            and 0 < mid_ring["secVal"] < initial_ring["secVal"]
        )
        rotation_advanced = (
            bool(mid_ring.get("hasNonZeroRotation"))
            and mid_ring.get("maxAngleDeg", 0) > initial_ring.get("maxAngleDeg", 0)
        )
        assertions["pinLockMid"] = {
            "initial": initial_ring,
            "mid": mid_ring,
            "secondsDecremented": sec_decremented,
            "nonZeroArcRotation": rotation_advanced,
        }
        if not sec_decremented:
            raise CheckFailure(
                f"PIN lockout countdown did not decrement after ~2.5s: initial={initial_ring}, mid={mid_ring}"
            )
        if not rotation_advanced:
            raise CheckFailure(
                f"PIN lockout dual-semicircle ring did not rotate past 0 deg after ~2.5s: initial={initial_ring}, mid={mid_ring}"
            )
        p_lock_mid = shots_dir / "trust-pin-lock-mid.png"
        screenshots.append({"name": p_lock_mid.name, "path": str(p_lock_mid), "bytes": cdp.screenshot(p_lock_mid)})

        # 6c. Advance isolated CDP session clock into second half (<30s remaining, >180 deg sweep)
        has_clock_shim = bool(cdp.evaluate("typeof globalThis.__gyAdvanceTestClock === 'function'"))
        if not has_clock_shim:
            raise CheckFailure("isolated CDP test clock shim (__gyAdvanceTestClock) not installed")
        mid_sec = int(mid_ring["secVal"])
        advance_ms = max(30000, min(40000, (mid_sec - PIN_LOCK_LATE_TARGET_SECONDS) * 1000))
        cdp.evaluate(f"globalThis.__gyAdvanceTestClock({advance_ms})")
        wait_for(
            lambda: cdp.evaluate(
                r"""(() => {
                    const panel = Array.from(document.querySelectorAll('[role="tabpanel"]'))
                        .find(p => !p.hidden && getComputedStyle(p).display !== 'none') || document.body;
                    const secEl = panel.querySelector('#pin-lock-seconds');
                    const m = ((secEl ? secEl.textContent : '') || '').match(/(\d+)/);
                    const secVal = m ? Number.parseInt(m[1], 10) : null;
                    const ring = panel.querySelector('#pin-countdown-ring, [data-countdown-ring]');
                    const arcs = ring ? Array.from(ring.querySelectorAll('.ring-arc')) : [];
                    if (secVal === null || !(secVal > 0 && secVal < 30) || arcs.length < 2) return false;
                    const rOp = Number.parseFloat(getComputedStyle(arcs[0]).opacity || '1');
                    const lOp = Number.parseFloat(getComputedStyle(arcs[1]).opacity || '1');
                    if (rOp > 0.05 || lOp <= 0.9) return false;
                    const rotM = (arcs[1].style.transform || '').match(/rotate\(\s*(-?\d+(?:\.\d+)?)deg\s*\)/i);
                    const matM = (getComputedStyle(arcs[1]).transform || '').match(/matrix\(\s*(-?\d+(?:\.\d+)?(?:e[-+]?\d+)?)\s*,\s*(-?\d+(?:\.\d+)?(?:e[-+]?\d+)?)\s*,/i);
                    if (!rotM || !matM) return false;
                    const inDeg = ((Number.parseFloat(rotM[1]) % 360) + 360) % 360;
                    const cpDeg = ((Math.atan2(Number.parseFloat(matM[2]), Number.parseFloat(matM[1])) * 180 / Math.PI) % 360 + 360) % 360;
                    const diff = Math.min(Math.abs(cpDeg - inDeg), 360 - Math.abs(cpDeg - inDeg));
                    return inDeg > 1.0 && inDeg < 179.0 && cpDeg > 1.0 && cpDeg < 179.0 && diff <= 3.0;
                })()"""
            ),
            5.0,
            "PIN lock late countdown ring settled (<30s, >180 deg)",
        )
        toast_checks["trust-pin-lock-late"] = js_inspect_toasts(
            cdp, "trust-pin-lock-late", fail_on_overlap=True
        )
        late_ring = cdp.evaluate(read_ring_js)
        late_validation = validate_pin_lock_late(
            late_ring.get("secVal"),
            late_ring.get("sweepAngleDeg"),
            right_opacity=late_ring.get("rightOpacity"),
            left_opacity=late_ring.get("leftOpacity"),
            inline_sweep_angle_deg=late_ring.get("inlineSweepAngleDeg"),
        )
        assertions["pinLockLate"] = {
            "clockAdvanceMs": advance_ms,
            "clockMethod": (
                "Page.addScriptToEvaluateOnNewDocument performance.now() offset shim "
                "(offset=0 until after trust-pin-lock-mid.png); driven by real "
                "setInterval(syncCountdownTick, 250) and real CSS .ring-arc transition"
            ),
            "late": late_ring,
            "validated": late_validation,
        }
        p_lock_late = shots_dir / "trust-pin-lock-late.png"
        screenshots.append({"name": p_lock_late.name, "path": str(p_lock_late), "bytes": cdp.screenshot(p_lock_late)})

        # Final console / exception / network cleanliness checks
        if cdp.console_errors:
            errors.append(f"console errors: {cdp.console_errors}")
        if cdp.page_exceptions:
            errors.append(f"page exceptions: {cdp.page_exceptions}")
        if cdp.log_errors:
            errors.append(f"browser log errors: {cdp.log_errors}")
        if cdp.failed_requests:
            errors.append(f"failed network requests: {cdp.failed_requests}")
        if cdp.external_requests:
            errors.append(f"external network requests blocked/detected: {cdp.external_requests}")

        # 7. Firefox headless smoke (optional supplementary engine)
        if firefox_bin is not None:
            firefox_result = run_firefox_smoke(firefox_bin, out_dir, server.lab_url)
            if firefox_result["status"] != "Pass":
                errors.append(f"firefox headless smoke failed: {firefox_result}")
    except CheckFailure as exc:
        errors.append(str(exc))
    except Exception as exc:
        errors.append(f"{type(exc).__name__}: {exc}\n{traceback.format_exc(limit=4)}")
    finally:
        if cdp is not None and proc is not None and profile is not None:
            stop_chrome(proc, profile, cdp)
        elif proc is not None:
            terminate_process_group(proc)
            if profile is not None:
                cleanup_dir(profile)
        server.stop()
        reap_adopted_children(5.0)

    return {
        "id": "browser-dom-smoke",
        "status": "Pass" if not errors else "Fail",
        "chromeVersion": chrome_version,
        "firefox": firefox_result,
        "views": view_results,
        "assertions": assertions,
        "screenshots": screenshots,
        "consoleWarnings": cdp.console_warnings if cdp is not None else [],
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Check 7: --self-test (isolated negative fixtures, never mutates repo)
# ---------------------------------------------------------------------------


def build_valid_fixture(base: Path) -> None:
    design = base / "docs/design"
    lab = base / "docs/phase0/workspace/prototypes/ui-design-system-lab"
    (lab / "src").mkdir(parents=True, exist_ok=True)
    design.mkdir(parents=True, exist_ok=True)

    tokens = {
        "meta": {
            "schemaVersion": "1.0.0",
            "contrastPairs": [
                {
                    "id": "light.text-primary-on-canvas",
                    "theme": "light",
                    "fgVar": "--gy-text-primary",
                    "bgVar": "--gy-bg-canvas",
                    "kind": "text",
                    "minRatio": 4.5,
                },
                {
                    "id": "dark.text-primary-on-canvas",
                    "theme": "dark",
                    "fgVar": "--gy-text-primary",
                    "bgVar": "--gy-bg-canvas",
                    "kind": "text",
                    "minRatio": 4.5,
                },
                {
                    "id": "light.border-on-canvas",
                    "theme": "light",
                    "fgVar": "--gy-border-strong",
                    "bgVar": "--gy-bg-canvas",
                    "kind": "ui",
                    "minRatio": 3.0,
                },
            ],
        },
        "primitive": {
            "color": {
                "bgLight": {"cssVar": "--gy-raw-bg-light", "cssValue": "#F4F5F7"},
                "bgDark": {"cssVar": "--gy-raw-bg-dark", "cssValue": "#0D0F12"},
                "fgLight": {"cssVar": "--gy-raw-fg-light", "cssValue": "#111418"},
                "fgDark": {"cssVar": "--gy-raw-fg-dark", "cssValue": "#F3F5F8"},
                "borderLight": {"cssVar": "--gy-raw-border-light", "cssValue": "rgba(17, 20, 24, 0.50)"},
            }
        },
        "semantic": {
            "light": {
                "bgCanvas": {"cssVar": "--gy-bg-canvas", "cssValue": "var(--gy-raw-bg-light)"},
                "textPrimary": {"cssVar": "--gy-text-primary", "cssValue": "var(--gy-raw-fg-light)"},
                "borderStrong": {"cssVar": "--gy-border-strong", "cssValue": "var(--gy-raw-border-light)"},
            },
            "dark": {
                "bgCanvas": {"cssVar": "--gy-bg-canvas", "cssValue": "var(--gy-raw-bg-dark)"},
                "textPrimary": {"cssVar": "--gy-text-primary", "cssValue": "var(--gy-raw-fg-dark)"},
            },
        },
        "motion": {
            "durations": {
                "fast": {"cssVar": "--gy-dur-fast", "cssValue": "150ms"},
                "countdown": {"cssVar": "--gy-dur-countdown", "cssValue": "60000ms"},
            },
            "easings": {
                "standard": {"cssVar": "--gy-ease-standard", "cssValue": "cubic-bezier(0.2, 0, 0, 1)"},
            },
        },
        "component": {
            "cardRadius": {"cssVar": "--gy-radius-card", "cssValue": "12px"},
        },
    }
    (design / "tokens.json").write_text(json.dumps(tokens, indent=2) + "\n", encoding="utf-8")

    dark_block = (
        "  --gy-bg-canvas: var(--gy-raw-bg-dark);\n"
        "  --gy-text-primary: var(--gy-raw-fg-dark);\n"
    )
    tokens_css = (
        ":root {\n"
        "  --gy-raw-bg-light: #F4F5F7;\n"
        "  --gy-raw-bg-dark: #0D0F12;\n"
        "  --gy-raw-fg-light: #111418;\n"
        "  --gy-raw-fg-dark: #F3F5F8;\n"
        "  --gy-raw-border-light: rgba(17, 20, 24, 0.50);\n"
        "  --gy-bg-canvas: var(--gy-raw-bg-light);\n"
        "  --gy-text-primary: var(--gy-raw-fg-light);\n"
        "  --gy-border-strong: var(--gy-raw-border-light);\n"
        "  --gy-dur-fast: 150ms;\n"
        "  --gy-dur-countdown: 60000ms;\n"
        "  --gy-ease-standard: cubic-bezier(0.2, 0, 0, 1);\n"
        "  --gy-radius-card: 12px;\n"
        "}\n"
        ':root[data-theme="dark"] {\n'
        f"{dark_block}"
        "}\n"
        "@media (prefers-color-scheme: dark) {\n"
        '  :root:not([data-theme="light"]) {\n'
        f"  {dark_block.replace(chr(10), chr(10) + '  ').rstrip()}\n"
        "  }\n"
        "}\n"
        ':root[data-reduced-motion="true"] {\n'
        "  --gy-dur-fast: 0.01ms;\n"
        "}\n"
        "@media (prefers-reduced-motion: reduce) {\n"
        "  :root {\n"
        "    --gy-dur-fast: 0.01ms;\n"
        "  }\n"
        "}\n"
    )
    (design / "tokens.css").write_text(tokens_css, encoding="utf-8")

    (lab / "index.html").write_text(
        '<!doctype html><html><head><link rel="stylesheet" href="styles.css"></head>'
        '<body><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"></svg></body></html>\n',
        encoding="utf-8",
    )
    (lab / "styles.css").write_text(
        ".btn { transition: transform var(--gy-dur-fast) var(--gy-ease-standard), opacity 120ms ease; }\n"
        ".progress { transform: scaleX(0.5); transition-property: transform, opacity; }\n"
        "@keyframes fadeIn { from { opacity: 0; transform: translateY(4px); } to { opacity: 1; transform: translateY(0); } }\n",
        encoding="utf-8",
    )
    (lab / "src/main.ts").write_text(
        "// avoid any issues in comment\n"
        "export const msg: string = 'Select any file // not a URL';\n",
        encoding="utf-8",
    )


def run_static_suite(base: Path) -> list[dict[str, Any]]:
    return [
        check_token_parity(base),
        check_wcag_contrast(base),
        check_compositor_and_reduced_motion(base),
        check_zero_external_urls(base),
    ]


def static_exit_code(results: list[dict[str, Any]]) -> int:
    if any(r["status"] == "Fail" for r in results):
        return EXIT_CODES["Fail"]
    if any(r["status"] == "Blocked" for r in results):
        return EXIT_CODES["Blocked"]
    return EXIT_CODES["Pass"]


def run_self_test() -> int:
    cases: list[dict[str, Any]] = []

    def expect_case(name: str, mutator: Any, expected_code: int, expected_fail_id: str | None = None) -> None:
        with tempfile.TemporaryDirectory(prefix="gy-ui-qa-selftest-") as tmp:
            base = Path(tmp)
            build_valid_fixture(base)
            mutator(base)
            results = run_static_suite(base)
            code = static_exit_code(results)
            by_id = {r["id"]: r for r in results}
            ok = code == expected_code
            if expected_fail_id is not None:
                ok = ok and by_id[expected_fail_id]["status"] == "Fail"
            if expected_code == 0:
                ok = ok and by_id["zero-external-urls"]["exemptionsCount"] == 1
            cases.append(
                {
                    "case": name,
                    "ok": ok,
                    "expectedExitCode": expected_code,
                    "actualExitCode": code,
                    "expectedFailId": expected_fail_id,
                    "checkStatuses": {r["id"]: r["status"] for r in results},
                }
            )

    expect_case("valid-baseline", lambda _b: None, 0)

    def mut_low_contrast(base: Path) -> None:
        tj = base / "docs/design/tokens.json"
        tc = base / "docs/design/tokens.css"
        data = json.loads(tj.read_text(encoding="utf-8"))
        data["primitive"]["color"]["fgLight"]["cssValue"] = "#C8CDD6"
        tj.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
        tc.write_text(tc.read_text(encoding="utf-8").replace("#111418", "#C8CDD6"), encoding="utf-8")

    expect_case("neg1-low-contrast", mut_low_contrast, 20, "wcag-contrast")

    def mut_transition_width(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/styles.css"
        p.write_text(p.read_text(encoding="utf-8") + ".bad { transition: width 200ms ease; }\n", encoding="utf-8")

    expect_case("neg2a-transition-width", mut_transition_width, 20, "compositor-and-reduced-motion")

    def mut_transition_all(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/styles.css"
        p.write_text(p.read_text(encoding="utf-8") + ".bad { transition: all 150ms ease; }\n", encoding="utf-8")

    expect_case("neg2b-transition-all", mut_transition_all, 20, "compositor-and-reduced-motion")

    def mut_keyframes_height(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/styles.css"
        p.write_text(p.read_text(encoding="utf-8") + "@keyframes grow { from { height: 0; } to { height: 40px; } }\n", encoding="utf-8")

    expect_case("neg2c-keyframes-height", mut_keyframes_height, 20, "compositor-and-reduced-motion")

    def mut_transition_omitted_prop(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/styles.css"
        p.write_text(p.read_text(encoding="utf-8") + ".bad { transition: 200ms ease; }\n", encoding="utf-8")

    expect_case("neg2d-transition-omits-prop", mut_transition_omitted_prop, 20, "compositor-and-reduced-motion")

    def mut_external_script(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/index.html"
        p.write_text(
            p.read_text(encoding="utf-8").replace(
                "</body>", '<script src="https://cdn.example.invalid/x.js"></script></body>'
            ),
            encoding="utf-8",
        )

    expect_case("neg3a-external-cdn-script", mut_external_script, 20, "zero-external-urls")

    def mut_external_import(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/styles.css"
        p.write_text('@import url("https://fonts.example.invalid/css");\n' + p.read_text(encoding="utf-8"), encoding="utf-8")

    expect_case("neg3b-external-css-import", mut_external_import, 20, "zero-external-urls")

    def mut_protocol_relative(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/styles.css"
        p.write_text(p.read_text(encoding="utf-8") + '.x { background: url("//cdn.example.invalid/a.png"); }\n', encoding="utf-8")

    expect_case("neg3c-protocol-relative-url", mut_protocol_relative, 20, "zero-external-urls")

    def mut_spoofed_svg_ns(base: Path) -> None:
        p = base / "docs/phase0/workspace/prototypes/ui-design-system-lab/index.html"
        p.write_text(
            p.read_text(encoding="utf-8").replace(
                "http://www.w3.org/2000/svg", "http://www.w3.org/2000/svg.evil.invalid"
            ),
            encoding="utf-8",
        )

    expect_case("neg3d-spoofed-svg-ns", mut_spoofed_svg_ns, 20, "zero-external-urls")

    def mut_missing_reduced_motion(base: Path) -> None:
        p = base / "docs/design/tokens.css"
        txt = p.read_text(encoding="utf-8")
        txt = re.sub(r"@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{.*?\}\s*\}", "", txt, flags=re.S)
        p.write_text(txt, encoding="utf-8")

    expect_case("neg4-missing-reduced-motion", mut_missing_reduced_motion, 20, "compositor-and-reduced-motion")

    def mut_token_value_mismatch(base: Path) -> None:
        p = base / "docs/design/tokens.css"
        p.write_text(p.read_text(encoding="utf-8").replace("--gy-radius-card: 12px;", "--gy-radius-card: 16px;"), encoding="utf-8")

    expect_case("neg5a-token-value-mismatch", mut_token_value_mismatch, 20, "token-parity")

    def mut_dark_block_divergence(base: Path) -> None:
        p = base / "docs/design/tokens.css"
        txt = p.read_text(encoding="utf-8")
        target = ':root:not([data-theme="light"]) {\n    --gy-bg-canvas: var(--gy-raw-bg-dark);\n'
        p.write_text(txt.replace(target, ':root:not([data-theme="light"]) {\n    --gy-bg-canvas: #000000;\n'), encoding="utf-8")

    expect_case("neg5b-dark-block-divergence", mut_dark_block_divergence, 20, "token-parity")

    def mut_extra_dark_var(base: Path) -> None:
        p = base / "docs/design/tokens.css"
        p.write_text(
            p.read_text(encoding="utf-8").replace(
                ':root[data-theme="dark"] {\n',
                ':root[data-theme="dark"] {\n  --gy-extra-ghost: #123456;\n',
            ),
            encoding="utf-8",
        )

    expect_case("neg5c-extra-dark-var", mut_extra_dark_var, 20, "token-parity")

    # Also test TS `any` detector explicitly
    with tempfile.TemporaryDirectory(prefix="gy-ui-qa-tsany-") as tmp:
        b = Path(tmp)
        (b / "docs/phase0/workspace/prototypes/ui-design-system-lab/src").mkdir(parents=True)
        (b / "docs/phase0/workspace/prototypes/ui-design-system-lab/src/bad.ts").write_text(
            "export const x = (a: unknown) => a as any;\n", encoding="utf-8"
        )
        errs, cnt = scan_ts_for_any(b / "docs/phase0/workspace/prototypes/ui-design-system-lab", b)
        cases.append(
            {
                "case": "bonus-ts-any-detector",
                "ok": cnt == 1 and len(errs) >= 1,
                "expectedExitCode": 20,
                "actualExitCode": 20 if errs else 0,
                "expectedFailId": "offline-tsc",
                "errors": errs,
            }
        )

    # Verify exact SVG NS exemption works cleanly in src/icons.ts + limitation note present
    with tempfile.TemporaryDirectory(prefix="gy-ui-qa-icons-") as tmp:
        b = Path(tmp)
        build_valid_fixture(b)
        idx = b / "docs/phase0/workspace/prototypes/ui-design-system-lab/index.html"
        idx.write_text(
            idx.read_text(encoding="utf-8").replace(' xmlns="http://www.w3.org/2000/svg"', ""),
            encoding="utf-8",
        )
        icons = b / "docs/phase0/workspace/prototypes/ui-design-system-lab/src/icons.ts"
        icons.write_text(f'const SVG_NS = "{SVG_NS_EXEMPTION}";\nexport {{ SVG_NS }};\n', encoding="utf-8")
        res = check_zero_external_urls(b)
        note_ok = "Chrome CDP" in str(res.get("staticScanLimitationNote", ""))
        cases.append(
            {
                "case": "bonus-icons-svg-ns-exemption",
                "ok": res["status"] == "Pass" and res["exemptionsCount"] == 1 and note_ok,
                "expectedExitCode": 0,
                "actualExitCode": 0 if res["status"] == "Pass" else 20,
                "expectedFailId": None,
                "exemptionsCount": res["exemptionsCount"],
                "hasLimitationNote": note_ok,
            }
        )
        icons.write_text(f'const SVG_NS = "{SVG_NS_EXEMPTION}/";\nexport {{ SVG_NS }};\n', encoding="utf-8")
        res_bad = check_zero_external_urls(b)
        cases.append(
            {
                "case": "bonus-icons-spoofed-svg-ns",
                "ok": res_bad["status"] == "Fail",
                "expectedExitCode": 20,
                "actualExitCode": 20 if res_bad["status"] == "Fail" else 0,
                "expectedFailId": "zero-external-urls",
                "errors": res_bad["errors"],
            }
        )

    # Pure-stdlib PNG decoder & Firefox workspace pixel check self-tests
    def _png_chunk(ctype: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(payload, zlib.crc32(ctype)) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", crc)

    def _encode_png(
        width: int,
        height: int,
        rows_raw: list[bytes],
        *,
        color_type: int = 6,
        bit_depth: int = 8,
        interlace: int = 0,
        filter_types: list[int] | None = None,
    ) -> bytes:
        bpp = 4 if color_type == 6 else 3
        stride = width * bpp
        buf = bytearray()
        prev = bytes(stride)
        for y, row in enumerate(rows_raw):
            ft = filter_types[y % len(filter_types)] if filter_types else 0
            buf.append(ft)
            if ft == 0:
                buf.extend(row)
            elif ft == 1:
                for i in range(stride):
                    a = row[i - bpp] if i >= bpp else 0
                    buf.append((row[i] - a) & 0xFF)
            elif ft == 2:
                for i in range(stride):
                    buf.append((row[i] - prev[i]) & 0xFF)
            elif ft == 3:
                for i in range(stride):
                    a = row[i - bpp] if i >= bpp else 0
                    buf.append((row[i] - ((a + prev[i]) >> 1)) & 0xFF)
            elif ft == 4:
                for i in range(stride):
                    a = row[i - bpp] if i >= bpp else 0
                    b_px = prev[i]
                    c = prev[i - bpp] if i >= bpp else 0
                    buf.append((row[i] - _paeth_predictor(a, b_px, c)) & 0xFF)
            prev = row
        ihdr = struct.pack(">IIBBBBB", width, height, bit_depth, color_type, 0, 0, interlace)
        return (
            PNG_SIGNATURE
            + _png_chunk(b"IHDR", ihdr)
            + _png_chunk(b"IDAT", zlib.compress(bytes(buf), level=1))
            + _png_chunk(b"IEND", b"")
        )

    with tempfile.TemporaryDirectory(prefix="gy-ui-qa-png-") as tmp:
        ptmp = Path(tmp)
        # Filter types 0..4 roundtrip (RGB & RGBA)
        rt_ok = True
        for ct in (2, 6):
            bpp = 4 if ct == 6 else 3
            orig_rows: list[bytes] = []
            for y in range(10):
                row = bytearray()
                for x in range(8):
                    r = (x * 31 + y * 17) & 0xFF
                    g = (x * 13 + y * 43 + 29) & 0xFF
                    bl = (x * 7 + y * 23 + 91) & 0xFF
                    if bpp == 4:
                        row.extend((r, g, bl, (x * 30 + 75) & 0xFF))
                    else:
                        row.extend((r, g, bl))
                orig_rows.append(bytes(row))
            encoded = _encode_png(8, 10, orig_rows, color_type=ct, filter_types=[0, 1, 2, 3, 4])
            dw, dh, dbpp, dec_rows = decode_png_rgb_rows(encoded)
            rt_ok = rt_ok and dw == 8 and dh == 10 and dbpp == bpp and [bytes(r) for r in dec_rows] == orig_rows
        cases.append(
            {
                "case": "bonus-png-filter-0-to-4-roundtrip",
                "ok": rt_ok,
                "expectedExitCode": 0,
                "actualExitCode": 0 if rt_ok else 20,
                "expectedFailId": None,
            }
        )

        # Blank two-tone near-background 1280x800 RGBA PNG (mimics empty Firefox workspace) -> Fail
        w_t, h_t = 1280, 800
        bg_row = bytes([244, 245, 247, 255]) * w_t
        card_row = bytes([244, 245, 247, 255]) * 300 + bytes([255, 255, 255, 255]) * 680 + bytes([244, 245, 247, 255]) * 300
        blank_rows = [card_row if 120 <= y < 700 else bg_row for y in range(h_t)]
        p_blank = ptmp / "blank.png"
        p_blank.write_bytes(_encode_png(w_t, h_t, blank_rows, color_type=6))
        r_blank = analyze_png_workspace(p_blank)
        cases.append(
            {
                "case": "bonus-png-blank-workspace-fails",
                "ok": r_blank["status"] == "Fail",
                "expectedExitCode": 20,
                "actualExitCode": 20 if r_blank["status"] == "Fail" else 0,
                "expectedFailId": "browser-dom-smoke",
                "nonBgRatio": r_blank.get("nonBgRatio"),
                "distinctBuckets": r_blank.get("distinctBuckets"),
            }
        )

        # Fully transparent 1280x800 RGBA PNG -> Fail
        trans_row = bytes([0, 0, 0, 0]) * w_t
        p_trans = ptmp / "transparent.png"
        p_trans.write_bytes(_encode_png(w_t, h_t, [trans_row] * h_t, color_type=6))
        r_trans = analyze_png_workspace(p_trans)
        cases.append(
            {
                "case": "bonus-png-transparent-workspace-fails",
                "ok": r_trans["status"] == "Fail",
                "expectedExitCode": 20,
                "actualExitCode": 20 if r_trans["status"] == "Fail" else 0,
                "expectedFailId": "browser-dom-smoke",
            }
        )

        # Rich multi-color 1280x800 RGBA PNG (8 distinct color blocks in workspace crop) -> Pass
        palette = [
            (20, 30, 45, 255),
            (0, 113, 227, 255),
            (52, 199, 89, 255),
            (255, 149, 0, 255),
            (255, 59, 48, 255),
            (110, 120, 135, 255),
            (190, 205, 220, 255),
            (88, 86, 214, 255),
        ]
        stripe_row = bytearray(bytes([255, 255, 255, 255]) * w_t)
        for bi, rgba in enumerate(palette):
            sx = 340 + bi * 90
            stripe_row[sx * 4 : (sx + 70) * 4] = bytes(rgba) * 70
        stripe_bytes = bytes(stripe_row)
        white_row = bytes([255, 255, 255, 255]) * w_t
        rich_rows = [stripe_bytes if 180 <= y < 480 else white_row for y in range(h_t)]
        p_rich = ptmp / "rich.png"
        p_rich.write_bytes(_encode_png(w_t, h_t, rich_rows, color_type=6))
        r_rich = analyze_png_workspace(p_rich)
        cases.append(
            {
                "case": "bonus-png-rich-workspace-passes",
                "ok": r_rich["status"] == "Pass",
                "expectedExitCode": 0,
                "actualExitCode": 0 if r_rich["status"] == "Pass" else 20,
                "expectedFailId": None,
                "nonBgRatio": r_rich.get("nonBgRatio"),
                "distinctBuckets": r_rich.get("distinctBuckets"),
            }
        )

        # Unsupported/corrupt PNGs must fail honestly (no false pass)
        p_bad_sig = ptmp / "bad-sig.png"
        p_bad_sig.write_bytes(b"NOT_A_PNG" * 200)
        p_inter = ptmp / "interlaced.png"
        p_inter.write_bytes(_encode_png(w_t, 10, [bytes([10, 20, 30, 255]) * w_t] * 10, color_type=6, interlace=1))
        p_pal = ptmp / "palette.png"
        pal_ihdr = struct.pack(">IIBBBBB", 1280, 800, 8, 3, 0, 0, 0)
        p_pal.write_bytes(PNG_SIGNATURE + _png_chunk(b"IHDR", pal_ihdr) + _png_chunk(b"IDAT", zlib.compress(b"\x00")) + _png_chunk(b"IEND", b""))
        bad_ok = (
            analyze_png_workspace(p_bad_sig)["status"] == "Fail"
            and analyze_png_workspace(p_inter)["status"] == "Fail"
            and analyze_png_workspace(p_pal)["status"] == "Fail"
        )
        cases.append(
            {
                "case": "bonus-png-corrupt-and-unsupported-fail",
                "ok": bad_ok,
                "expectedExitCode": 20,
                "actualExitCode": 20 if bad_ok else 0,
                "expectedFailId": "browser-dom-smoke",
            }
        )

    # Wave 1 tightened QA validator unit tests (pure-Python, exact production helpers)
    def _must_fail(fn: Any) -> tuple[bool, str]:
        try:
            fn()
            return False, "expected CheckFailure but passed"
        except CheckFailure as exc:
            return True, str(exc)

    def _must_pass(fn: Any) -> tuple[bool, str]:
        try:
            fn()
            return True, ""
        except CheckFailure as exc:
            return False, str(exc)

    def _bar(
        raw_now: Any,
        *,
        inline_t: str = "",
        comp_t: str = "",
        style_attr: str = "",
        raw_min: Any = "0",
        raw_max: Any = "100",
        inline_w: str = "",
        inline_h: str = "",
        trans_prop: str = "transform",
    ) -> dict[str, Any]:
        return {
            "label": "unit-bar",
            "ariaValueNow": raw_now,
            "ariaValueMin": raw_min,
            "ariaValueMax": raw_max,
            "nodes": [
                {"isRoot": True, "transitionProperty": "none"},
                {
                    "isRoot": False,
                    "inlineTransform": inline_t,
                    "inlineStyleAttr": style_attr,
                    "computedTransform": comp_t,
                    "inlineWidth": inline_w,
                    "inlineHeight": inline_h,
                    "transitionProperty": trans_prop,
                },
            ],
        }

    # Progressbar scaleX <-> aria-valuenow consistency tests
    ok_pb_match, msg_pb_match = _must_pass(
        lambda: validate_progressbars(
            [
                _bar("75", inline_t="scaleX(0.7500)", comp_t="matrix(0.75, 0, 0, 1, 0, 0)"),
                _bar(
                    "85",
                    raw_min="10",
                    raw_max="110",
                    style_attr="transform: scaleX(0.75);",
                    comp_t="matrix3d(0.75, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)",
                ),
                _bar("35", inline_t="scaleX(0.3450)", comp_t="matrix(0.345, 0, 0, 1, 0, 0)"),
            ],
            "selftest-pb-match",
            min_count=3,
        )
    )
    cases.append(
        {
            "case": "bonus-progressbar-scalex-match-passes",
            "ok": ok_pb_match,
            "expectedExitCode": 0,
            "actualExitCode": 0 if ok_pb_match else 20,
            "expectedFailId": None,
            "detail": msg_pb_match,
        }
    )

    ok_pb_mis, msg_pb_mis = _must_fail(
        lambda: validate_progressbars(
            [_bar("75", inline_t="scaleX(0.35)", comp_t="matrix(0.35, 0, 0, 1, 0, 0)")],
            "selftest-pb-mismatch",
        )
    )
    cases.append(
        {
            "case": "bonus-progressbar-scalex-mismatch-fails",
            "ok": ok_pb_mis and "0.35" in msg_pb_mis and "0.75" in msg_pb_mis,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_pb_mis else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_pb_cp, msg_pb_cp = _must_fail(
        lambda: validate_progressbars(
            [_bar("75", inline_t="scaleX(0.75)", comp_t="matrix(0.35, 0, 0, 1, 0, 0)")],
            "selftest-pb-computed-mismatch",
        )
    )
    cases.append(
        {
            "case": "bonus-progressbar-computed-mismatch-fails",
            "ok": ok_pb_cp and "computed scaleX=0.35" in msg_pb_cp,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_pb_cp else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_pb_noval, msg_pb_noval = _must_fail(
        lambda: validate_progressbars(
            [_bar(None, inline_t="scaleX(0.5)", comp_t="matrix(0.5, 0, 0, 1, 0, 0)")],
            "selftest-pb-missing-valuenow",
        )
    )
    cases.append(
        {
            "case": "bonus-progressbar-missing-valuenow-fails",
            "ok": ok_pb_noval and "missing aria-valuenow" in msg_pb_noval,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_pb_noval else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_pb_wh1, msg_pb_wh1 = _must_fail(
        lambda: validate_progressbars(
            [_bar("75", inline_t="scaleX(0.75)", comp_t="matrix(0.75, 0, 0, 1, 0, 0)", inline_w="75%")],
            "selftest-pb-width-driven",
        )
    )
    ok_pb_wh2, msg_pb_wh2 = _must_fail(
        lambda: validate_progressbars(
            [_bar("75", inline_t="scaleX(0.75)", comp_t="matrix(0.75, 0, 0, 1, 0, 0)", trans_prop="width")],
            "selftest-pb-width-transition",
        )
    )
    ok_pb_wh = ok_pb_wh1 and ok_pb_wh2 and "width/height" in msg_pb_wh1 and "width/height" in msg_pb_wh2
    cases.append(
        {
            "case": "bonus-progressbar-width-driven-fails",
            "ok": ok_pb_wh,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_pb_wh else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    # Toast overlap strict enforcement tests
    ok_toast_fail, _ = _must_fail(
        lambda: validate_toast_inspection(
            {"label": "t", "visibleCount": 1, "overlapCount": 1, "overlaps": [{"toast": "x"}]},
            "selftest-toast-overlap",
            fail_on_overlap=True,
        )
    )
    cases.append(
        {
            "case": "bonus-toast-overlap-fails-when-strict",
            "ok": ok_toast_fail,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_toast_fail else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_toast_pass, msg_toast_pass = _must_pass(
        lambda: validate_toast_inspection(
            {"label": "t", "visibleCount": 0, "overlapCount": 0, "overlaps": []},
            "selftest-toast-clean",
            fail_on_overlap=True,
        )
    )
    cases.append(
        {
            "case": "bonus-toast-zero-overlap-passes",
            "ok": ok_toast_pass,
            "expectedExitCode": 0,
            "actualExitCode": 0 if ok_toast_pass else 20,
            "expectedFailId": None,
            "detail": msg_toast_pass,
        }
    )

    # PIN lock late second-half countdown tests
    ok_late_sec30, _ = _must_fail(lambda: validate_pin_lock_late(30, 216.0))
    ok_late_sec0, _ = _must_fail(lambda: validate_pin_lock_late(0, 216.0))
    ok_late_sec = ok_late_sec30 and ok_late_sec0
    cases.append(
        {
            "case": "bonus-pin-lock-late-rejects-high-seconds",
            "ok": ok_late_sec,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_late_sec else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_late_a180, _ = _must_fail(lambda: validate_pin_lock_late(24, 180.0))
    ok_late_a140, _ = _must_fail(lambda: validate_pin_lock_late(24, 140.0))
    ok_late_a359, _ = _must_fail(lambda: validate_pin_lock_late(24, 359.0))
    ok_late_rop, _ = _must_fail(
        lambda: validate_pin_lock_late(24, 216.0, right_opacity=0.4, left_opacity=1.0)
    )
    ok_late_ang = ok_late_a180 and ok_late_a140 and ok_late_a359 and ok_late_rop
    cases.append(
        {
            "case": "bonus-pin-lock-late-rejects-first-half-angle",
            "ok": ok_late_ang,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_late_ang else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_late_pass, msg_late_pass = _must_pass(
        lambda: validate_pin_lock_late(
            24, 216.0, right_opacity=0.0, left_opacity=1.0, inline_sweep_angle_deg=216.0
        )
    )
    cases.append(
        {
            "case": "bonus-pin-lock-late-valid-passes",
            "ok": ok_late_pass,
            "expectedExitCode": 0,
            "actualExitCode": 0 if ok_late_pass else 20,
            "expectedFailId": None,
            "detail": msg_late_pass,
        }
    )

    # .fp-group overflow: hidden silent-clipping tests
    ok_fp_h1, _ = _must_fail(
        lambda: validate_fp_groups_overflow(
            {"groups": [{"text": "c742", "overflow": "hidden", "overflowX": "hidden", "overflowY": "hidden"}]},
            "selftest-fp-hidden",
        )
    )
    ok_fp_h2, _ = _must_fail(
        lambda: validate_fp_groups_overflow(
            {"groups": [{"text": "c742", "overflow": "visible", "overflowX": "hidden", "overflowY": "visible"}]},
            "selftest-fp-ovx-hidden",
        )
    )
    ok_fp_hid = ok_fp_h1 and ok_fp_h2
    cases.append(
        {
            "case": "bonus-fp-group-overflow-hidden-fails",
            "ok": ok_fp_hid,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_fp_hid else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_fp_vis, msg_fp_vis = _must_pass(
        lambda: validate_fp_groups_overflow(
            {"groups": [{"text": "c742", "overflow": "visible", "overflowX": "visible", "overflowY": "visible", "scrollWidth": 60, "clientWidth": 60}]},
            "selftest-fp-visible",
        )
    )
    cases.append(
        {
            "case": "bonus-fp-group-overflow-visible-passes",
            "ok": ok_fp_vis,
            "expectedExitCode": 0,
            "actualExitCode": 0 if ok_fp_vis else 20,
            "expectedFailId": None,
            "detail": msg_fp_vis,
        }
    )

    # scroll-padding-top vs sticky topbar height tests
    ok_sp_0, _ = _must_fail(
        lambda: validate_scroll_padding_top({"scrollPaddingTop": "0px", "topbarHeightPx": 56.0}, "sp-0")
    )
    ok_sp_auto, _ = _must_fail(
        lambda: validate_scroll_padding_top({"scrollPaddingTop": "auto", "topbarHeightPx": 56.0}, "sp-auto")
    )
    ok_sp_short, _ = _must_fail(
        lambda: validate_scroll_padding_top({"scrollPaddingTop": "52px", "topbarHeightPx": 92.0}, "sp-short")
    )
    ok_sp_fail = ok_sp_0 and ok_sp_auto and ok_sp_short
    cases.append(
        {
            "case": "bonus-scroll-padding-top-too-small-fails",
            "ok": ok_sp_fail,
            "expectedExitCode": 20,
            "actualExitCode": 20 if ok_sp_fail else 0,
            "expectedFailId": "browser-dom-smoke",
        }
    )

    ok_sp_pass, msg_sp_pass = _must_pass(
        lambda: validate_scroll_padding_top({"scrollPaddingTop": "96px", "topbarHeightPx": 92.0}, "sp-ok")
    )
    cases.append(
        {
            "case": "bonus-scroll-padding-top-valid-passes",
            "ok": ok_sp_pass,
            "expectedExitCode": 0,
            "actualExitCode": 0 if ok_sp_pass else 20,
            "expectedFailId": None,
            "detail": msg_sp_pass,
        }
    )

    all_ok = all(c["ok"] for c in cases)
    summary = {
        "mode": "self-test",
        "state": "Pass" if all_ok else "Fail",
        "totalCases": len(cases),
        "passedCases": sum(1 for c in cases if c["ok"]),
        "cases": cases,
    }
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return EXIT_CODES["Pass"] if all_ok else EXIT_CODES["Fail"]


# ---------------------------------------------------------------------------
# Entrypoint
# ---------------------------------------------------------------------------


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Verify GridYard-Next UI design tokens, WCAG contrast, animations, offline URLs, tsc, and headless browser UX."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=default_repo_root(),
        help="Repository root directory (default: inferred from script location)",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=None,
        help="Directory for result.json and screenshots (default: <root>/target/phase0/t006-runs)",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run isolated negative fixture self-tests without touching the repository",
    )
    args = parser.parse_args()

    if args.self_test:
        return run_self_test()

    root = args.root.resolve()
    out_dir = (args.output_dir or (root / "target/phase0/t006-runs")).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    checks = [
        check_token_parity(root),
        check_wcag_contrast(root),
        check_compositor_and_reduced_motion(root),
        check_zero_external_urls(root),
        check_offline_tsc(root),
        check_browser_runtime(root, out_dir),
    ]

    if any(c["status"] == "Fail" for c in checks):
        state = "Fail"
    elif any(c["status"] == "Blocked" for c in checks):
        state = "Blocked"
    else:
        state = "Pass"
    exit_code = EXIT_CODES[state]

    receipt = {
        "tool": "verify_ui_design_system.py",
        "state": state,
        "exitCode": exit_code,
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "root": str(root),
        "outputDir": str(out_dir),
        "checks": checks,
    }
    result_path = out_dir / "result.json"
    write_json(result_path, receipt)

    compact = {
        "state": state,
        "exitCode": exit_code,
        "resultPath": str(result_path),
        "checks": [
            {
                "id": c["id"],
                "status": c["status"],
                "errorCount": len(c.get("errors", [])),
                "errors": c.get("errors", [])[:5],
            }
            for c in checks
        ],
    }
    print(json.dumps(compact, ensure_ascii=False, indent=2))
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
