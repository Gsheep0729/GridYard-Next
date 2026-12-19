#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Self-contained stdlib preview server & automated QA verifier for desktop-tauri-ui-preview."""
from __future__ import annotations

import argparse
import base64
import ctypes
import hashlib
import http.server
import json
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
SVG_NS_EXEMPTION = "http://www.w3.org/2000/svg"
WS_MAGIC = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

KIT_WHITELIST = frozenset(
    {
        "conn_tier_badge.js",
        "fingerprint_grid.js",
        "ime_guard.js",
        "ipc_schemas.js",
        "modal_sheet.js",
        "pin_input.js",
        "toast_queue.js",
        "transfer_reducer.js",
        "trust_state_view.js",
    }
)
DIST_WHITELIST = frozenset({"desktop.js", "bridge.js", "icons.js"})
URL_SCAN_EXTS = frozenset({".html", ".htm", ".css", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".svg"})
JS_TS_EXTS = frozenset({".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"})
MARKUP_STYLE_EXTS = frozenset({".html", ".htm", ".css", ".svg"})

ALLOWED_ANIM_PROPS = frozenset({"transform", "opacity", "clip-path", "none"})
ALLOWED_KEYFRAME_PROPS = frozenset({"transform", "opacity", "clip-path"})
IGNORED_KEYFRAME_META_PROPS = frozenset({"animation-timing-function", "transition-timing-function"})
TIMING_KEYWORDS = frozenset(
    {"ease", "ease-in", "ease-out", "ease-in-out", "linear", "step-start", "step-end"}
)
TRANSITION_BEHAVIOR_KEYWORDS = frozenset({"normal", "allow-discrete"})
CSS_GLOBAL_KEYWORDS = frozenset({"inherit", "initial", "unset", "revert", "revert-layer"})

FORBIDDEN_FS_OVERWRITE_PHRASES = (
    "强制覆盖",
    "忽略继续",
    "仍然写入",
    "强行覆盖",
    "force overwrite",
    "ignore and continue",
)
REQUIRED_FS_SAFE_BUTTONS = ("更换本地目录", "取消")
REQUIRED_BACKUP_ISOLATION_TERMS = ("私钥", "身份密钥", "trust_pins.json")
IME_REQUIRED_REASONS = ("composing", "isComposing", "keyCode229", "graceWindow")

PROGRESS_SCALE_TOLERANCE = 0.005
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
MAX_PNG_DIM = 8192

EXPECTED_SCREENSHOTS = (
    "desktop-peers-light.png",
    "desktop-peers-dark.png",
    "desktop-transfers-12c10-light.png",
    "desktop-chat-dec016-light.png",
    "desktop-portal-light.png",
    "desktop-backup-light.png",
    "desktop-settings-solid.png",
    "desktop-unsupported-fs-modal.png",
    "desktop-firefox-smoke.png",
)


class CheckFailure(RuntimeError):
    """Raised when a browser or runtime check assertion fails."""


def default_repo_root() -> Path:
    return Path(__file__).resolve().parents[4]


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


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
        time.sleep(0.05)
    raise CheckFailure(f"timeout waiting for {label} (last={last_value!r}, error={last_error})")


# ---------------------------------------------------------------------------
# Process Hygiene (Linux subreaper + process group teardown)
# ---------------------------------------------------------------------------


def enable_child_subreaper() -> bool:
    if platform.system().lower() != "linux":
        return False
    try:
        libc = ctypes.CDLL(None)
        return libc.prctl(36, 1, 0, 0, 0) == 0
    except Exception:
        return False


def direct_child_pids() -> list[int]:
    children_path = Path(f"/proc/{os.getpid()}/task/{os.getpid()}/children")
    if not children_path.is_file():
        return []
    try:
        return [int(tok) for tok in children_path.read_text(encoding="ascii").split() if tok.isdigit()]
    except Exception:
        return []


def reap_adopted_children() -> None:
    for pid in direct_child_pids():
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
    deadline = time.monotonic() + 1.5
    while time.monotonic() < deadline:
        try:
            pid, _ = os.waitpid(-1, os.WNOHANG)
            if pid == 0:
                break
        except ChildProcessError:
            return
        except OSError:
            break
    for pid in direct_child_pids():
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass
    while True:
        try:
            pid, _ = os.waitpid(-1, os.WNOHANG)
            if pid == 0:
                break
        except (ChildProcessError, OSError):
            break


def browser_env() -> dict[str, str]:
    env = dict(os.environ)
    env.setdefault("HOME", tempfile.gettempdir())
    return env


def stop_main_process(proc: subprocess.Popen[bytes] | None, timeout: float = 5.0) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        proc.terminate()
    except OSError:
        return
    try:
        proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
            proc.wait(timeout=3.0)
        except OSError:
            pass


def terminate_process_group(proc: subprocess.Popen[bytes] | None) -> None:
    if proc is None:
        return
    if os.name == "posix":
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                pgid = os.getpgid(proc.pid)
                os.killpg(pgid, sig)
            except OSError:
                break
            if sig == signal.SIGTERM:
                deadline = time.monotonic() + 1.2
                while time.monotonic() < deadline and proc.poll() is None:
                    time.sleep(0.05)
                if proc.poll() is not None:
                    break
    stop_main_process(proc, timeout=2.0)


def cleanup_dir(tmp: tempfile.TemporaryDirectory[str] | None) -> None:
    if tmp is None:
        return
    try:
        tmp.cleanup()
    except Exception:
        shutil.rmtree(tmp.name, ignore_errors=True)


# ---------------------------------------------------------------------------
# Security Helpers: Allowlist Routing, Host, Fetch-Site
# ---------------------------------------------------------------------------


def is_safe_path_token(raw: str) -> bool:
    if not raw or "\x00" in raw or "\\" in raw:
        return False
    decoded = raw
    for _ in range(3):
        nxt = urllib.parse.unquote(decoded)
        if nxt == decoded:
            break
        decoded = nxt
    if "\x00" in decoded or "\\" in decoded:
        return False
    if ".." in decoded.split("/"):
        return False
    return True


def resolve_desktop_asset(root: Path, raw_path: str) -> tuple[int, Path | None, str]:
    """Strictly whitelist static mappings; never allow traversal or unmapped paths."""
    if not is_safe_path_token(raw_path):
        return 403, None, "text/plain; charset=utf-8"
    parsed_path = urllib.parse.unquote(raw_path.split("?", 1)[0])
    if "\x00" in parsed_path or "\\" in parsed_path or ".." in parsed_path.split("/"):
        return 403, None, "text/plain; charset=utf-8"

    preview_dir = (root / "docs/phase0/workspace/prototypes/desktop-tauri-ui-preview").resolve()
    kit_dir = (root / "docs/phase0/workspace/prototypes/ui-design-system-lab/dist/components").resolve()
    tokens_css = (root / "docs/design/tokens.css").resolve()

    target: Path | None = None
    allowed_base: Path | None = None
    ctype = "application/octet-stream"

    if parsed_path in ("/", "/index.html"):
        target = preview_dir / "index.html"
        allowed_base = preview_dir
        ctype = "text/html; charset=utf-8"
    elif parsed_path == "/styles.css":
        target = preview_dir / "styles.css"
        allowed_base = preview_dir
        ctype = "text/css; charset=utf-8"
    elif parsed_path == "/design/tokens.css":
        target = tokens_css
        allowed_base = tokens_css.parent
        ctype = "text/css; charset=utf-8"
    elif parsed_path.startswith("/dist/"):
        name = parsed_path[len("/dist/") :]
        if "/" in name or name not in DIST_WHITELIST:
            return 404, None, "text/plain; charset=utf-8"
        target = preview_dir / "dist" / name
        allowed_base = preview_dir / "dist"
        ctype = "application/javascript; charset=utf-8"
    elif parsed_path.startswith("/kit/"):
        name = parsed_path[len("/kit/") :]
        if "/" in name or name not in KIT_WHITELIST:
            return 403, None, "text/plain; charset=utf-8"
        target = kit_dir / name
        allowed_base = kit_dir
        ctype = "application/javascript; charset=utf-8"
    else:
        return 404, None, "text/plain; charset=utf-8"

    try:
        resolved = target.resolve(strict=True)
        resolved.relative_to(allowed_base.resolve(strict=True))
    except Exception:
        return 404, None, "text/plain; charset=utf-8"
    if not resolved.is_file():
        return 404, None, "text/plain; charset=utf-8"
    return 200, resolved, ctype


def is_allowed_host(host_header: str | None, port: int) -> bool:
    if not host_header:
        return False
    h = host_header.strip().lower()
    return h in (f"127.0.0.1:{port}", f"localhost:{port}")


def is_allowed_fetch_site(fetch_site: str | None, fetch_mode: str | None) -> bool:
    if not fetch_site:
        return True
    s = fetch_site.strip().lower()
    if s in ("same-origin", "same-site", "none"):
        return True
    if s == "cross-site" and (fetch_mode or "").strip().lower() == "navigate":
        return True
    return False


# ---------------------------------------------------------------------------
# Built-in Allowlist Static HTTP Server (Zero External Deps, Zero 429)
# ---------------------------------------------------------------------------


class DesktopPreviewServer:
    def __init__(self, root: Path) -> None:
        self.root = root.resolve()
        self.port = free_port()
        self._httpd: http.server.ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None
        self.served_statuses: list[int] = []
        self._lock = threading.Lock()

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def start(self) -> None:
        owner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, _format: str, *_args: Any) -> None:
                return

            def _record_and_send(self, status: int, body: bytes, ctype: str, head_only: bool = False) -> None:
                assert status != 429, "HTTP 429 is strictly forbidden in desktop preview server"
                with owner._lock:
                    owner.served_statuses.append(status)
                self.send_response(status)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-store")
                self.send_header("X-Content-Type-Options", "nosniff")
                self.send_header("Referrer-Policy", "no-referrer")
                self.send_header("Connection", "close")
                self.end_headers()
                if not head_only and body:
                    self.wfile.write(body)

            def _serve(self, head_only: bool) -> None:
                if not is_allowed_host(self.headers.get("Host"), owner.port):
                    self._record_and_send(403, b"forbidden host", "text/plain; charset=utf-8", head_only)
                    return
                if not is_allowed_fetch_site(
                    self.headers.get("Sec-Fetch-Site"),
                    self.headers.get("Sec-Fetch-Mode"),
                ):
                    self._record_and_send(403, b"forbidden fetch site", "text/plain; charset=utf-8", head_only)
                    return
                status, resolved, ctype = resolve_desktop_asset(owner.root, self.path)
                if status != 200 or resolved is None:
                    self._record_and_send(status, b"not allowed", ctype, head_only)
                    return
                self._record_and_send(200, resolved.read_bytes(), ctype, head_only)

            def do_GET(self) -> None:
                self._serve(head_only=False)

            def do_HEAD(self) -> None:
                self._serve(head_only=True)

        class ReusableServer(http.server.ThreadingHTTPServer):
            allow_reuse_address = True
            daemon_threads = True

        self._httpd = ReusableServer(("127.0.0.1", self.port), Handler)
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()

    def stop(self) -> None:
        if self._httpd is not None:
            try:
                self._httpd.shutdown()
            except Exception:
                pass
            try:
                self._httpd.server_close()
            except Exception:
                pass
            self._httpd = None
        if self._thread is not None:
            self._thread.join(timeout=3.0)
            self._thread = None


# ---------------------------------------------------------------------------
# Minimal RFC 6455 WebSocket + CDP Client
# ---------------------------------------------------------------------------


def compute_ws_accept(sec_ws_key: str) -> str:
    digest = hashlib.sha1((sec_ws_key.strip() + WS_MAGIC).encode("ascii")).digest()
    return base64.b64encode(digest).decode("ascii")


def encode_ws_frame(opcode: int, payload: bytes, *, masked: bool = True) -> bytes:
    header = bytearray([0x80 | (opcode & 0x0F)])
    n = len(payload)
    mask_bit = 0x80 if masked else 0x00
    if n < 126:
        header.append(mask_bit | n)
    elif n < 65536:
        header.append(mask_bit | 126)
        header.extend(struct.pack("!H", n))
    else:
        header.append(mask_bit | 127)
        header.extend(struct.pack("!Q", n))
    if not masked:
        return bytes(header) + payload
    mask = os.urandom(4)
    header.extend(mask)
    masked_payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
    return bytes(header) + masked_payload


class WSClient:
    def __init__(self, url: str) -> None:
        parsed = urllib.parse.urlparse(url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or 80
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"
        self.sock = socket.create_connection((host, port), timeout=15)
        self.sock.settimeout(30)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii")
        self.sock.sendall(req)
        buf = bytearray()
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise CheckFailure("WebSocket handshake closed early")
            buf.extend(chunk)
        head_end = buf.index(b"\r\n\r\n") + 4
        head_text = buf[:head_end].decode("latin-1", errors="replace")
        if " 101 " not in head_text.splitlines()[0]:
            raise CheckFailure(f"WebSocket handshake failed: {head_text.splitlines()[0]}")
        expected = compute_ws_accept(key)
        if expected.lower() not in head_text.lower():
            raise CheckFailure("WebSocket Sec-WebSocket-Accept mismatch")
        self._leftover = bytes(buf[head_end:])

    def send_frame(self, opcode: int, payload: bytes) -> None:
        self.sock.sendall(encode_ws_frame(opcode, payload, masked=True))

    def _recv_exact(self, n: int) -> bytes:
        out = bytearray()
        if self._leftover:
            take = min(n, len(self._leftover))
            out.extend(self._leftover[:take])
            self._leftover = self._leftover[take:]
        while len(out) < n:
            chunk = self.sock.recv(max(4096, n - len(out)))
            if not chunk:
                raise CheckFailure("WebSocket EOF")
            out.extend(chunk)
        if len(out) > n:
            self._leftover = bytes(out[n:]) + self._leftover
            del out[n:]
        return bytes(out)

    def recv_message(self) -> str:
        fragments: list[bytes] = []
        while True:
            b1, b2 = self._recv_exact(2)
            fin = (b1 & 0x80) != 0
            opcode = b1 & 0x0F
            masked = (b2 & 0x80) != 0
            length = b2 & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._recv_exact(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._recv_exact(8))[0]
            mask = self._recv_exact(4) if masked else b""
            data = self._recv_exact(length)
            if masked:
                data = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
            if opcode == 0x9:
                self.send_frame(0xA, data)
                continue
            if opcode == 0x8:
                raise CheckFailure("WebSocket closed by browser")
            if opcode in (0x1, 0x0):
                fragments.append(data)
                if fin:
                    return b"".join(fragments).decode("utf-8")

    def close(self) -> None:
        try:
            self.send_frame(0x8, b"")
        except Exception:
            pass
        try:
            self.sock.close()
        except Exception:
            pass


class CDPClient:
    def __init__(self, ws_url: str, allowed_origin: str) -> None:
        self.ws = WSClient(ws_url)
        self.serial = 0
        self.allowed_origin = allowed_origin
        self.ws_origin = allowed_origin.replace("http://", "ws://").replace("https://", "wss://")
        self.console_errors: list[str] = []
        self.console_warnings: list[str] = []
        self.page_exceptions: list[str] = []
        self.log_errors: list[str] = []
        self.failed_requests: list[str] = []
        self.external_requests: list[str] = []

    def _handle_event(self, event: dict[str, Any]) -> None:
        method = str(event.get("method", ""))
        params = event.get("params") or {}
        if method == "Runtime.consoleAPICalled":
            ctype = params.get("type")
            args = [str(a.get("value", a.get("description", ""))) for a in params.get("args", [])]
            msg = " ".join(args)
            if ctype == "error":
                self.console_errors.append(msg)
            elif ctype == "warning":
                self.console_warnings.append(msg)
        elif method == "Runtime.exceptionThrown":
            details = params.get("exceptionDetails") or {}
            text = str(details.get("text", "exception"))
            desc = str((details.get("exception") or {}).get("description", ""))
            self.page_exceptions.append(f"{text}: {desc}".strip(": "))
        elif method == "Log.entryAdded":
            entry = params.get("entry") or {}
            if entry.get("level") == "error":
                self.log_errors.append(f"{entry.get('source', '')}: {entry.get('text', '')} ({entry.get('url', '')})")
        elif method == "Network.requestWillBeSent":
            url = str((params.get("request") or {}).get("url", ""))
            if url and not (
                url.startswith(self.allowed_origin + "/")
                or url == self.allowed_origin
                or url.startswith(self.ws_origin + "/")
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
            if not params.get("canceled"):
                self.failed_requests.append(f"loadingFailed: {params.get('errorText', '')}")

    def call(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        self.serial += 1
        req_id = self.serial
        payload = json.dumps({"id": req_id, "method": method, "params": params or {}}, separators=(",", ":")).encode("utf-8")
        self.ws.send_frame(0x1, payload)
        while True:
            msg = json.loads(self.ws.recv_message())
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

    def set_viewport(self, width: int, height: int) -> None:
        self.call(
            "Emulation.setDeviceMetricsOverride",
            {"width": width, "height": height, "deviceScaleFactor": 1, "mobile": False},
        )

    def screenshot(self, path: Path) -> int:
        time.sleep(0.22)
        self.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
        res = self.call("Page.captureScreenshot", {"format": "png", "fromSurface": True})
        data = base64.b64decode(res["data"])
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return len(data)

    def press_key(self, key: str, code: str, vk: int, *, shift: bool = False) -> None:
        mods = 8 if shift else 0
        for ev_type in ("keyDown", "keyUp"):
            self.call(
                "Input.dispatchKeyEvent",
                {
                    "type": ev_type,
                    "key": key,
                    "code": code,
                    "windowsVirtualKeyCode": vk,
                    "nativeVirtualKeyCode": vk,
                    "modifiers": mods,
                },
            )

    def mouse_click(self, x: float, y: float) -> None:
        self.call("Input.dispatchMouseEvent", {"type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1})
        self.call("Input.dispatchMouseEvent", {"type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1})

    def close(self) -> None:
        self.ws.close()


# ---------------------------------------------------------------------------
# Pure Static Scanners & Policy Validators (Tested by --self-test)
# ---------------------------------------------------------------------------


def strip_css_comments(text: str) -> str:
    return re.sub(r"/\*.*?\*/", "", text, flags=re.S)


def strip_js_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return re.sub(r"(?<!:)//[^\n]*", "", text)


def scan_file_for_urls(text: str, rel: str, ext: str) -> tuple[list[str], list[str]]:
    errors: list[str] = []
    exemptions: list[str] = []
    for match in re.finditer(r"https?://[^\s\"'`<>()\\]+", text, flags=re.I):
        url = match.group(0).rstrip(";,")
        line_no = text.count("\n", 0, match.start()) + 1
        if url == SVG_NS_EXEMPTION:
            exemptions.append(f"{rel}:{line_no}: {url}")
        else:
            errors.append(f"{rel}:{line_no}: forbidden external URL {url!r}")
    if ext == ".css":
        css_nc = strip_css_comments(text)
        for match in re.finditer(r"""@import\s+(?:url\(\s*)?['"]?(https?:|//)[^'")\s;]+""", css_nc, flags=re.I):
            line_no = css_nc.count("\n", 0, match.start()) + 1
            errors.append(f"{rel}:{line_no}: forbidden external @import {match.group(0)!r}")
    if ext in MARKUP_STYLE_EXTS:
        scan_text = strip_css_comments(text) if ext == ".css" else text
        for match in re.finditer(
            r"""(?:url\(\s*['"]?|src\s*=\s*['"]?|href\s*=\s*['"]?|@import\s+['"]?|["'])(//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+(?:[/?#][^'"\s)>]*)?)""",
            scan_text,
            flags=re.I,
        ):
            line_no = scan_text.count("\n", 0, match.start()) + 1
            errors.append(f"{rel}:{line_no}: forbidden protocol-relative URL {match.group(1)!r}")
    elif ext in JS_TS_EXTS:
        for match in re.finditer(r"""['"`](//[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+[^'"`]*)['"`]""", text):
            line_no = text.count("\n", 0, match.start()) + 1
            errors.append(f"{rel}:{line_no}: forbidden protocol-relative URL {match.group(1)!r}")
    return errors, exemptions


def scan_ts_source(text: str, rel: str) -> list[str]:
    errors: list[str] = []
    if "@ts-ignore" in text:
        errors.append(f"{rel}: forbidden @ts-ignore")
    if "@ts-expect-error" in text:
        errors.append(f"{rel}: forbidden @ts-expect-error")
    cleaned = strip_js_comments(text)
    patterns = (
        ("': any'", re.compile(r":\s*any\b")),
        ("'as any'", re.compile(r"\bas\s+any\b")),
        ("'<any>'", re.compile(r"<\s*any\s*>")),
        ("'any[]'", re.compile(r"\bany\s*\[\s*\]")),
        ("generic any", re.compile(r"\b(?:Array|ReadonlyArray|Promise|Set|Record|Map)\s*<[^>]*\bany\b[^>]*>")),
        ("innerHTML", re.compile(r"\.innerHTML\b")),
        ("outerHTML", re.compile(r"\.outerHTML\b")),
        ("insertAdjacentHTML", re.compile(r"\binsertAdjacentHTML\s*\(")),
    )
    for label, pat in patterns:
        for match in pat.finditer(cleaned):
            line_no = cleaned.count("\n", 0, match.start()) + 1
            errors.append(f"{rel}:{line_no}: forbidden TypeScript {label}")
    return errors


def classify_transition_token(token: str) -> str:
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


def scan_css_rules(css_text: str, rel: str) -> list[str]:
    errors: list[str] = []
    nc = strip_css_comments(css_text)
    if re.search(r"--gy-raw-[a-z0-9-]+", nc, flags=re.I):
        errors.append(f"{rel}: forbidden direct reference to --gy-raw-*")
    if re.search(r"#[0-9a-fA-F]{3,8}\b", nc):
        errors.append(f"{rel}: forbidden bare hex color literal")
    if re.search(r"\b(?:rgba?|hsla?)\s*\(", nc, flags=re.I):
        errors.append(f"{rel}: forbidden bare rgb/rgba/hsl color literal")
    if "prefers-reduced-motion" not in nc:
        errors.append(f"{rel}: missing @media (prefers-reduced-motion: reduce)")
    if 'data-reduced-motion="true"' not in nc:
        errors.append(f"{rel}: missing [data-reduced-motion=\"true\"] hook")
    if "scroll-padding-top" not in nc:
        errors.append(f"{rel}: missing scroll-padding-top")
    if not re.search(r"overflow-x\s*:\s*clip\b", nc, flags=re.I):
        errors.append(f"{rel}: missing overflow-x: clip")

    for match in re.finditer(r"(?<!-)\btransition\s*:\s*([^;}{]+)", nc, flags=re.I):
        val = match.group(1).strip()
        for part in val.split(","):
            tokens = part.strip().split()
            found_prop = False
            for tok in tokens:
                kind = classify_transition_token(tok)
                if kind == "forbidden-all":
                    found_prop = True
                    errors.append(f"{rel}: forbidden transition: all ({val!r})")
                elif kind == "allowed":
                    found_prop = True
                elif kind == "property":
                    found_prop = True
                    if tok.lower() not in ALLOWED_ANIM_PROPS:
                        errors.append(f"{rel}: non-compositor transition property {tok!r} in {val!r}")
            if part.strip() and part.strip().lower() not in CSS_GLOBAL_KEYWORDS and not found_prop:
                errors.append(f"{rel}: transition omits property: {val!r}")

    for match in re.finditer(r"\btransition-property\s*:\s*([^;}{]+)", nc, flags=re.I):
        for tok in match.group(1).split(","):
            t = tok.strip().lower()
            if t and t not in CSS_GLOBAL_KEYWORDS and t not in ALLOWED_ANIM_PROPS:
                errors.append(f"{rel}: forbidden transition-property {t!r}")

    pos = 0
    while True:
        km = re.search(r"@keyframes\s+[^{]+\{", nc[pos:], flags=re.I)
        if not km:
            break
        start = pos + km.end()
        depth = 1
        i = start
        while i < len(nc) and depth > 0:
            if nc[i] == "{":
                depth += 1
            elif nc[i] == "}":
                depth -= 1
            i += 1
        body = nc[start : i - 1]
        for pm in re.finditer(r"([a-z-]+)\s*:", body, flags=re.I):
            prop = pm.group(1).lower()
            if prop in IGNORED_KEYFRAME_META_PROPS:
                continue
            if prop not in ALLOWED_KEYFRAME_PROPS:
                errors.append(f"{rel}: non-compositor @keyframes property {prop!r}")
        pos = i
    return errors


def check_all_9_kit_imports(index_html: str, ts_sources: dict[str, str]) -> tuple[bool, list[str]]:
    missing: list[str] = []
    combined_ts = "\n".join(ts_sources.values())
    for mod in sorted(KIT_WHITELIST):
        if f'"/kit/{mod}"' not in index_html:
            missing.append(f"importmap missing /kit/{mod}")
        if f'@gy-kit/{mod}' not in combined_ts:
            missing.append(f"TS sources do not import @gy-kit/{mod}")
    return len(missing) == 0, missing


def validate_progressbar_record(rec: dict[str, Any], *, tolerance: float = PROGRESS_SCALE_TOLERANCE) -> tuple[bool, str]:
    now = rec.get("ariaValueNow")
    sx = rec.get("scaleX")
    if not isinstance(now, (int, float)) or not isinstance(sx, (int, float)):
        return False, "missing numeric ariaValueNow/scaleX"
    diff = abs(float(sx) - float(now) / 100.0)
    if diff > tolerance:
        return False, f"scaleX {sx} deviates from ariaValueNow/100 ({now / 100.0}) by {diff:.5f} > {tolerance}"
    return True, f"delta={diff:.5f}"


def validate_fold_12_choose_10(collapsed_count: int, fold_text: str, expanded_count: int, collapsed_label: str) -> tuple[bool, str]:
    if collapsed_count != 10:
        return False, f"expected 10 visible items when collapsed, got {collapsed_count}"
    if "2" not in fold_text or "展开" not in fold_text:
        return False, f"expected fold summary bar to mention 2 hidden items, got {fold_text!r}"
    if expanded_count != 12:
        return False, f"expected 12 visible items when expanded, got {expanded_count}"
    if "收起" not in collapsed_label:
        return False, f"expected collapse toggle text after expand, got {collapsed_label!r}"
    return True, "12-choose-10 ok"


def validate_dec016_record(rec: dict[str, Any]) -> tuple[bool, str]:
    draft = str(rec.get("draftOriginal", ""))
    if not draft:
        return False, "empty test draft"
    for key in ("tier2", "tier3"):
        snap = rec.get(key)
        if not isinstance(snap, dict):
            return False, f"missing {key} snapshot"
        if snap.get("sendDisabled") is not True:
            return False, f"{key}: send button must be disabled"
        if snap.get("bannerVisible") is not True:
            return False, f"{key}: DEC-016 banner must be visible"
        if snap.get("draftValue") != draft:
            return False, f"{key}: draft lost ({snap.get('draftValue')!r} != {draft!r})"
    t0 = rec.get("tier0Restored")
    if not isinstance(t0, dict):
        return False, "missing tier0Restored snapshot"
    if t0.get("sendDisabled") is not False:
        return False, "tier0Restored: send button should be re-enabled"
    if t0.get("draftValue") != draft:
        return False, f"tier0Restored: draft lost ({t0.get('draftValue')!r} != {draft!r})"
    return True, "DEC-016 ok"


def validate_ime_4_layer_record(rec: dict[str, Any]) -> tuple[bool, str]:
    reasons = rec.get("reasons")
    if not isinstance(reasons, dict):
        return False, "missing IME reasons dict"
    for r in IME_REQUIRED_REASONS:
        if int(reasons.get(r, 0)) < 1:
            return False, f"IME guard reason {r!r} was not triggered"
    if int(rec.get("blockedTotal", 0)) < 4:
        return False, f"expected blockedTotal >= 4, got {rec.get('blockedTotal')}"
    if rec.get("msgsDuringIme") != rec.get("msgsBeforeIme"):
        return False, "IME Enter leaked a chat message"
    if int(rec.get("msgsAfterNormalEnter", 0)) != int(rec.get("msgsBeforeIme", 0)) + 1:
        return False, "normal Enter after grace window did not send message"
    return True, "IME 4-layer ok"


def validate_unsupported_fs_modal(rec: dict[str, Any]) -> tuple[bool, str]:
    if rec.get("role") != "alertdialog":
        return False, f"expected role=alertdialog, got {rec.get('role')!r}"
    text = str(rec.get("text", "")).lower()
    for bad in FORBIDDEN_FS_OVERWRITE_PHRASES:
        if bad.lower() in text:
            return False, f"forbidden force-overwrite phrase found: {bad!r}"
    for req in REQUIRED_FS_SAFE_BUTTONS:
        if req not in str(rec.get("text", "")):
            return False, f"missing safe action label: {req!r}"
    if rec.get("trapCounts") != [0, 1, 0]:
        return False, f"expected modal trap listener sequence [0, 1, 0], got {rec.get('trapCounts')!r}"
    if rec.get("backdropClosed") is not False:
        return False, "alertdialog must not close on backdrop click"
    if rec.get("focusAfterClose") != "btn-trigger-fs-block":
        return False, f"expected focus restored to trigger, got {rec.get('focusAfterClose')!r}"
    return True, "DiskPublishUnsupportedFs modal ok"


def validate_bridge_stats(stats: dict[str, Any]) -> tuple[bool, str]:
    if int(stats.get("commandsAccepted", 0)) <= 0:
        return False, "commandsAccepted must be > 0"
    if int(stats.get("commandsRejected", 0)) < 1:
        return False, "commandsRejected must be >= 1"
    if int(stats.get("eventsAccepted", 0)) <= 0:
        return False, "eventsAccepted must be > 0"
    if int(stats.get("staleGenerationDropped", 0)) < 1:
        return False, "staleGenerationDropped must be >= 1"
    return True, "bridge stats ok"


def validate_backup_isolation_text(text: str) -> tuple[bool, str]:
    for term in REQUIRED_BACKUP_ISOLATION_TERMS:
        if term not in text:
            return False, f"backup isolation text missing {term!r}"
    return True, "backup isolation ok"


def is_allowed_pin_http_status(status: int) -> bool:
    return status in (200, 401, 423)


# ---------------------------------------------------------------------------
# Pure Stdlib PNG Decoder & Non-Blank Smoke Analyzer
# ---------------------------------------------------------------------------


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def decode_png_rgb_rows(data: bytes) -> tuple[int, int, int, list[bytearray]]:
    if len(data) < 8 or data[:8] != PNG_SIGNATURE:
        raise ValueError("invalid PNG signature")
    pos = 8
    width = height = bit_depth = color_type = compression = filter_method = interlace = -1
    saw_ihdr = saw_iend = False
    idat = bytearray()
    while pos < len(data):
        length, ctype = struct.unpack(">I4s", data[pos : pos + 8])
        payload = data[pos + 8 : pos + 8 + length]
        expected_crc = struct.unpack(">I", data[pos + 8 + length : pos + 12 + length])[0]
        actual_crc = zlib.crc32(payload, zlib.crc32(ctype)) & 0xFFFFFFFF
        if actual_crc != expected_crc:
            raise ValueError(f"CRC mismatch in {ctype!r}")
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, compression, filter_method, interlace = struct.unpack(">IIBBBBB", payload)
            saw_ihdr = True
        elif ctype == b"IDAT":
            idat.extend(payload)
        elif ctype == b"IEND":
            saw_iend = True
            break
    if not saw_ihdr or not saw_iend or not idat:
        raise ValueError("incomplete PNG stream")
    if width <= 0 or height <= 0 or width > MAX_PNG_DIM or height > MAX_PNG_DIM:
        raise ValueError(f"bad PNG dims {width}x{height}")
    if bit_depth != 8 or color_type not in (2, 6) or compression != 0 or filter_method != 0 or interlace != 0:
        raise ValueError("unsupported PNG encoding")
    bpp = 3 if color_type == 2 else 4
    stride = width * bpp
    raw = zlib.decompress(bytes(idat))
    if len(raw) != height * (1 + stride):
        raise ValueError("decompressed PNG size mismatch")
    rows: list[bytearray] = []
    prev = bytearray(stride)
    off = 0
    for _ in range(height):
        ftype = raw[off]
        off += 1
        row = bytearray(raw[off : off + stride])
        off += stride
        if ftype == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth(a, b, c)) & 0xFF
        elif ftype != 0:
            raise ValueError(f"bad filter {ftype}")
        rows.append(row)
        prev = row
    return width, height, bpp, rows


def analyze_png_non_blank(shot_path: Path) -> dict[str, Any]:
    data = shot_path.read_bytes()
    width, height, bpp, rows = decode_png_rgb_rows(data)
    if width < 1000 or height < 600:
        return {"status": "Fail", "width": width, "height": height, "error": "PNG smaller than desktop viewport"}
    exact: dict[tuple[int, int, int], int] = {}
    buckets: set[tuple[int, int, int]] = set()
    transparent = 0
    total = 0
    for y in range(40, min(height, 760), 8):
        row = rows[y]
        for x in range(40, min(width, 1240), 8):
            idx = x * bpp
            if bpp == 4 and row[idx + 3] == 0:
                transparent += 1
                rgb = (255, 255, 255)
            else:
                rgb = (row[idx], row[idx + 1], row[idx + 2])
            exact[rgb] = exact.get(rgb, 0) + 1
            buckets.add((rgb[0] // 16, rgb[1] // 16, rgb[2] // 16))
            total += 1
    dom_rgb, dom_count = max(exact.items(), key=lambda kv: kv[1])
    non_bg = sum(
        count for rgb, count in exact.items()
        if max(abs(rgb[0] - dom_rgb[0]), abs(rgb[1] - dom_rgb[1]), abs(rgb[2] - dom_rgb[2])) > 10
    )
    non_bg_ratio = non_bg / max(1, total)
    ok = non_bg_ratio >= 0.03 and len(buckets) >= 6 and (transparent / max(1, total)) < 0.9
    return {
        "status": "Pass" if ok else "Fail",
        "width": width,
        "height": height,
        "sampledPixels": total,
        "dominantRgb": list(dom_rgb),
        "dominantShare": round(dom_count / max(1, total), 6),
        "nonBgRatio": round(non_bg_ratio, 6),
        "distinctBuckets": len(buckets),
        "transparentRatio": round(transparent / max(1, total), 6),
    }


# ---------------------------------------------------------------------------
# Browser Launchers
# ---------------------------------------------------------------------------


def find_chrome_binary() -> Path | None:
    for cand in ("/usr/bin/google-chrome", shutil.which("google-chrome"), shutil.which("chromium")):
        if cand and Path(cand).is_file():
            return Path(cand)
    return None


def find_firefox_binary() -> Path | None:
    for cand in ("/usr/bin/firefox", shutil.which("firefox")):
        if cand and Path(cand).is_file():
            return Path(cand)
    return None


def chrome_json(url: str) -> Any:
    with urllib.request.urlopen(url, timeout=2.5) as resp:
        return json.loads(resp.read().decode("utf-8"))


def start_chrome(chrome_bin: Path, out_dir: Path, allowed_origin: str) -> tuple[subprocess.Popen[bytes], tempfile.TemporaryDirectory[str], CDPClient, str]:
    profile = tempfile.TemporaryDirectory(dir=str(out_dir), prefix="desktop-qa-chrome-")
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
        with (out_dir / "chrome-launch.log").open("wb") as log:
            proc = subprocess.Popen(argv, env=browser_env(), stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        deadline = time.monotonic() + 25.0
        target: dict[str, Any] | None = None
        while time.monotonic() < deadline and proc.poll() is None:
            try:
                targets = chrome_json(f"http://127.0.0.1:{debug_port}/json/list")
                if isinstance(targets, list):
                    target = next((t for t in targets if t.get("type") == "page" and t.get("webSocketDebuggerUrl")), None)
                if target is None:
                    req = urllib.request.Request(f"http://127.0.0.1:{debug_port}/json/new?url=about:blank", method="PUT")
                    with urllib.request.urlopen(req, timeout=3.0) as resp:
                        target = json.loads(resp.read().decode("utf-8"))
                if target is not None:
                    break
            except Exception:
                pass
            time.sleep(0.1)
        if not target:
            raise CheckFailure("Chrome CDP endpoint unavailable")
        cdp = CDPClient(str(target["webSocketDebuggerUrl"]), allowed_origin)
        ver = subprocess.run([str(chrome_bin), "--version"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10, check=False).stdout.decode("utf-8", errors="replace").strip()
        return proc, profile, cdp, ver
    except BaseException:
        if cdp is not None:
            cdp.close()
        terminate_process_group(proc)
        cleanup_dir(profile)
        raise


def stop_chrome(proc: subprocess.Popen[bytes], profile: tempfile.TemporaryDirectory[str], cdp: CDPClient) -> None:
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


def run_firefox_smoke(firefox_bin: Path, out_dir: Path, url: str) -> dict[str, Any]:
    profile = tempfile.TemporaryDirectory(dir=str(out_dir), prefix="desktop-qa-ff-")
    shot = out_dir / "screenshots/desktop-firefox-smoke.png"
    shot.parent.mkdir(parents=True, exist_ok=True)
    proc: subprocess.Popen[bytes] | None = None
    try:
        env = browser_env()
        env["MOZ_HEADLESS"] = "1"
        ver = subprocess.run([str(firefox_bin), "--version"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10, check=False).stdout.decode("utf-8", errors="replace").strip()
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
        with (out_dir / "firefox-smoke.log").open("wb") as log:
            proc = subprocess.Popen(argv, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            rc = proc.wait(timeout=35)
        except subprocess.TimeoutExpired:
            terminate_process_group(proc)
            return {"status": "Fail", "version": ver, "error": "Firefox screenshot timed out"}
        size = shot.stat().st_size if shot.is_file() else 0
        if rc != 0 or size <= 1024:
            return {"status": "Fail", "version": ver, "exitCode": rc, "bytes": size, "error": "Firefox screenshot too small or failed"}
        px = analyze_png_non_blank(shot)
        return {
            "status": px["status"],
            "version": ver,
            "exitCode": rc,
            "screenshot": str(shot),
            "bytes": size,
            "pixelCheck": px,
        }
    finally:
        stop_main_process(proc, timeout=8.0)
        terminate_process_group(proc)
        cleanup_dir(profile)


# ---------------------------------------------------------------------------
# Self-Test Suite (Pure Unit Tests — Zero Browser Required, >= 35 assertions)
# ---------------------------------------------------------------------------


def run_self_test(root: Path) -> int:
    passed = 0
    failed: list[str] = []

    def check(name: str, cond: bool, detail: str = "") -> None:
        nonlocal passed
        if cond:
            passed += 1
        else:
            failed.append(f"{name}: {detail}")

    # 1. Path traversal & allowlist routing
    check("path-safe-root", is_safe_path_token("/index.html"))
    check("path-block-dotdot", not is_safe_path_token("/kit/../../README.md"))
    check("path-block-enc-dotdot", not is_safe_path_token("/kit/%2e%2e/secret.js"))
    check("path-block-dbl-enc", not is_safe_path_token("/kit/%252e%252e/secret.js"))
    check("path-block-backslash", not is_safe_path_token("/kit/..\\secret.js"))
    check("path-block-nul", not is_safe_path_token("/kit/a%00b.js"))

    s_ok, p_ok, _ = resolve_desktop_asset(root, "/kit/ipc_schemas.js")
    check("route-kit-ipc-schemas", s_ok == 200 and p_ok is not None, f"status={s_ok}")
    s_bad, _, _ = resolve_desktop_asset(root, "/kit/evil.js")
    check("route-kit-evil-403", s_bad == 403, f"status={s_bad}")
    s_trav, _, _ = resolve_desktop_asset(root, "/kit/..%2f..%2fCargo.toml")
    check("route-kit-traversal-403", s_trav == 403, f"status={s_trav}")
    s_tok, _, _ = resolve_desktop_asset(root, "/design/tokens.css")
    check("route-tokens-css-200", s_tok == 200, f"status={s_tok}")
    s_unmap, _, _ = resolve_desktop_asset(root, "/src/desktop.ts")
    check("route-src-unmapped-404", s_unmap == 404, f"status={s_unmap}")

    # 2. Host & Fetch-Site security
    check("host-127-ok", is_allowed_host("127.0.0.1:8080", 8080))
    check("host-localhost-ok", is_allowed_host("localhost:8080", 8080))
    check("host-evil-deny", not is_allowed_host("evil.example:8080", 8080))
    check("host-wrong-port-deny", not is_allowed_host("127.0.0.1:9999", 8080))
    check("fetch-same-origin-ok", is_allowed_fetch_site("same-origin", "cors"))
    check("fetch-cross-nav-ok", is_allowed_fetch_site("cross-site", "navigate"))
    check("fetch-cross-script-deny", not is_allowed_fetch_site("cross-site", "script"))

    # 3. URL scanner
    e_svg, ex_svg = scan_file_for_urls('const NS = "http://www.w3.org/2000/svg";', "a.ts", ".ts")
    check("url-svg-ns-exempt", len(e_svg) == 0 and len(ex_svg) == 1)
    e_ext, _ = scan_file_for_urls('fetch("https://cdn.example.com/app.js");', "a.ts", ".ts")
    check("url-https-blocked", len(e_ext) == 1)
    e_pr, _ = scan_file_for_urls('<script src="//cdn.example.com/x.js"></script>', "a.html", ".html")
    check("url-proto-rel-blocked", len(e_pr) == 1)
    e_css_imp, _ = scan_file_for_urls('@import url("https://fonts.example.com/a.css");', "a.css", ".css")
    check("url-css-import-blocked", len(e_css_imp) >= 1 and any("@import" in e for e in e_css_imp))

    # 4. TS safety scanner
    check("ts-clean-ok", len(scan_ts_source("const x: number = 1;\nel.textContent = String(x);", "ok.ts")) == 0)
    check("ts-any-blocked", len(scan_ts_source("const x: any = 1;", "bad.ts")) == 1)
    check("ts-as-any-blocked", len(scan_ts_source("const y = x as any;", "bad.ts")) == 1)
    check("ts-ignore-blocked", len(scan_ts_source("// @ts-ignore\nconst z = 1;", "bad.ts")) == 1)
    check("ts-innerhtml-blocked", len(scan_ts_source("el.innerHTML = s;", "bad.ts")) == 1)
    check("ts-outerhtml-blocked", len(scan_ts_source("el.outerHTML = s;", "bad.ts")) == 1)

    # 5. CSS scanner
    good_css = (
        "body { overflow-x: clip; scroll-padding-top: 20px; color: var(--gy-text-primary); }\n"
        ".b { transition: transform var(--gy-dur-fast) var(--gy-ease-standard); }\n"
        "@keyframes k { from { opacity: 0; transform: scale(0.96); } to { opacity: 1; transform: scale(1); } }\n"
        ':root[data-reduced-motion="true"] .b { transition-property: opacity; }\n'
        "@media (prefers-reduced-motion: reduce) { .b { transition-property: opacity; } }\n"
    )
    check("css-good-ok", len(scan_css_rules(good_css, "good.css")) == 0, str(scan_css_rules(good_css, "good.css")))
    check("css-raw-blocked", any("--gy-raw-" in e for e in scan_css_rules(good_css + "a{color:var(--gy-raw-slate-0);}", "b.css")))
    check("css-hex-blocked", any("hex" in e for e in scan_css_rules(good_css + "a{color:#fff;}", "b.css")))
    check("css-all-blocked", any("transition: all" in e for e in scan_css_rules(good_css + "a{transition: all 150ms;}", "b.css")))
    check("css-width-anim-blocked", any("width" in e for e in scan_css_rules(good_css + "a{transition: width 200ms;}", "b.css")))
    check("css-kf-bg-blocked", any("background-color" in e for e in scan_css_rules(good_css + "@keyframes z{from{background-color:var(--gy-bg-canvas);}}", "b.css")))

    # 6. 9/9 kit import check
    fake_map = "\n".join(f'"{m}": "/kit/{m}"' for m in sorted(KIT_WHITELIST))
    fake_ts = {"a.ts": "\n".join(f'import {{}} from "@gy-kit/{m}";' for m in sorted(KIT_WHITELIST))}
    ok9, _ = check_all_9_kit_imports(fake_map, fake_ts)
    check("kit-9-all-present", ok9)
    ok8, miss8 = check_all_9_kit_imports(fake_map.replace('"/kit/ipc_schemas.js"', '"/kit/nope.js"'), fake_ts)
    check("kit-missing-ipc-detected", not ok8 and len(miss8) >= 1)

    # 7. Domain semantics validators (pos + neg)
    check("progress-ok", validate_progressbar_record({"ariaValueNow": 78, "scaleX": 0.78})[0])
    check("progress-drift-fail", not validate_progressbar_record({"ariaValueNow": 78, "scaleX": 0.70})[0])
    check("fold-12c10-ok", validate_fold_12_choose_10(10, "展开其余 2 项", 12, "收起至前 10 项")[0])
    check("fold-bad-count-fail", not validate_fold_12_choose_10(12, "展开其余 2 项", 12, "收起")[0])
    check(
        "dec016-ok",
        validate_dec016_record({
            "draftOriginal": "hi",
            "tier2": {"sendDisabled": True, "bannerVisible": True, "draftValue": "hi"},
            "tier3": {"sendDisabled": True, "bannerVisible": True, "draftValue": "hi"},
            "tier0Restored": {"sendDisabled": False, "draftValue": "hi"},
        })[0],
    )
    check(
        "dec016-draft-wiped-fail",
        not validate_dec016_record({
            "draftOriginal": "hi",
            "tier2": {"sendDisabled": True, "bannerVisible": True, "draftValue": ""},
            "tier3": {"sendDisabled": True, "bannerVisible": True, "draftValue": "hi"},
            "tier0Restored": {"sendDisabled": False, "draftValue": "hi"},
        })[0],
    )
    check(
        "ime-4layer-ok",
        validate_ime_4_layer_record({
            "reasons": {"composing": 1, "isComposing": 1, "keyCode229": 1, "graceWindow": 1},
            "blockedTotal": 4,
            "msgsBeforeIme": 2,
            "msgsDuringIme": 2,
            "msgsAfterNormalEnter": 3,
        })[0],
    )
    check(
        "ime-missing-229-fail",
        not validate_ime_4_layer_record({
            "reasons": {"composing": 1, "isComposing": 1, "keyCode229": 0, "graceWindow": 1},
            "blockedTotal": 3,
            "msgsBeforeIme": 2,
            "msgsDuringIme": 2,
            "msgsAfterNormalEnter": 3,
        })[0],
    )
    check(
        "fs-modal-ok",
        validate_unsupported_fs_modal({
            "role": "alertdialog",
            "text": "目标文件系统不支持 更换本地目录 取消",
            "trapCounts": [0, 1, 0],
            "backdropClosed": False,
            "focusAfterClose": "btn-trigger-fs-block",
        })[0],
    )
    check(
        "fs-modal-overwrite-fail",
        not validate_unsupported_fs_modal({
            "role": "alertdialog",
            "text": "强制覆盖 更换本地目录 取消",
            "trapCounts": [0, 1, 0],
            "backdropClosed": False,
            "focusAfterClose": "btn-trigger-fs-block",
        })[0],
    )
    check(
        "bridge-stats-ok",
        validate_bridge_stats({"commandsAccepted": 3, "commandsRejected": 1, "eventsAccepted": 4, "staleGenerationDropped": 1})[0],
    )
    check(
        "bridge-stats-fail",
        not validate_bridge_stats({"commandsAccepted": 0, "commandsRejected": 1, "eventsAccepted": 4, "staleGenerationDropped": 1})[0],
    )
    check("backup-iso-ok", validate_backup_isolation_text("本机私钥、身份密钥与 trust_pins.json 物理隔离")[0])
    check("backup-iso-missing-fail", not validate_backup_isolation_text("仅排除本机私钥")[0])
    check("pin-status-423-ok", is_allowed_pin_http_status(423))
    check("pin-status-429-deny", not is_allowed_pin_http_status(429))

    # 8. Real workspace static check hook inside self-test
    check("kit-count-is-9", len(KIT_WHITELIST) == 9, f"count={len(KIT_WHITELIST)}")

    if failed:
        print(f"SELFTEST FAIL: {passed}/{passed + len(failed)}")
        for item in failed:
            print(f"  - {item}")
        return EXIT_CODES["Fail"]
    print(f"SELFTEST PASS: {passed}/{passed}")
    return EXIT_CODES["Pass"]


# ---------------------------------------------------------------------------
# Full Static + Live HTTP Security + Chrome CDP E2E + Firefox Smoke
# ---------------------------------------------------------------------------


def run_static_checks(root: Path) -> dict[str, Any]:
    preview_dir = root / "docs/phase0/workspace/prototypes/desktop-tauri-ui-preview"
    url_errors: list[str] = []
    exemptions: list[str] = []
    ts_errors: list[str] = []
    css_errors: list[str] = []
    ts_sources: dict[str, str] = {}
    index_html = ""

    for p in sorted(preview_dir.rglob("*")):
        if not p.is_file() or "node_modules" in p.parts:
            continue
        rel = str(p.relative_to(root))
        ext = p.suffix.lower()
        content = p.read_text(encoding="utf-8", errors="replace")
        if p.name == "index.html":
            index_html = content
        if ext in URL_SCAN_EXTS:
            e, ex = scan_file_for_urls(content, rel, ext)
            url_errors.extend(e)
            exemptions.extend(ex)
        if ext == ".ts":
            ts_sources[rel] = content
            ts_errors.extend(scan_ts_source(content, rel))
        if ext == ".css":
            css_errors.extend(scan_css_rules(content, rel))

    kit_ok, kit_missing = check_all_9_kit_imports(index_html, ts_sources)
    errors = url_errors + ts_errors + css_errors + kit_missing
    return {
        "status": "Pass" if not errors else "Fail",
        "kit9Ok": kit_ok,
        "kitMissing": kit_missing,
        "exemptions": exemptions,
        "urlErrors": url_errors,
        "tsErrors": ts_errors,
        "cssErrors": css_errors,
    }


def run_live_http_security_probes(server: DesktopPreviewServer) -> dict[str, Any]:
    def raw_request(method: str, path: str, headers: dict[str, str]) -> int:
        with socket.create_connection(("127.0.0.1", server.port), timeout=5) as sock:
            hdrs = "".join(f"{k}: {v}\r\n" for k, v in headers.items())
            sock.sendall(f"{method} {path} HTTP/1.1\r\n{hdrs}Connection: close\r\n\r\n".encode("ascii"))
            data = sock.recv(512).decode("latin-1", errors="replace")
        m = re.match(r"HTTP/1\.[01]\s+(\d{3})", data)
        return int(m.group(1)) if m else 0

    host = f"127.0.0.1:{server.port}"
    probes = {
        "index_200": raw_request("GET", "/", {"Host": host}),
        "tokens_200": raw_request("GET", "/design/tokens.css", {"Host": host}),
        "kit_ipc_schemas_200": raw_request("GET", "/kit/ipc_schemas.js", {"Host": host}),
        "traversal_kit_403": raw_request("GET", "/kit/..%2f..%2fREADME.md", {"Host": host}),
        "unwhitelisted_kit_403": raw_request("GET", "/kit/evil.js", {"Host": host}),
        "bad_host_403": raw_request("GET", "/", {"Host": "evil.example:9999"}),
        "cross_site_script_403": raw_request("GET", "/dist/desktop.js", {"Host": host, "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "cors"}),
        "cross_site_nav_200": raw_request("GET", "/", {"Host": host, "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate"}),
    }
    expected = {
        "index_200": 200,
        "tokens_200": 200,
        "kit_ipc_schemas_200": 200,
        "traversal_kit_403": 403,
        "unwhitelisted_kit_403": 403,
        "bad_host_403": 403,
        "cross_site_script_403": 403,
        "cross_site_nav_200": 200,
    }
    ok = probes == expected and 429 not in server.served_statuses
    return {"status": "Pass" if ok else "Fail", "probes": probes, "expected": expected, "saw429": 429 in server.served_statuses}


def wait_for_selector(cdp: CDPClient, selector: str, timeout: float = 10.0) -> None:
    js_sel = json.dumps(selector)
    wait_for(lambda: bool(cdp.evaluate(f"Boolean(document.querySelector({js_sel}))")), timeout, f"selector {selector}")


def click_id(cdp: CDPClient, element_id: str) -> None:
    wait_for_selector(cdp, f"#{element_id}")
    res = cdp.evaluate(f"""(() => {{
        const el = document.getElementById({json.dumps(element_id)});
        if (!el) return false;
        el.click();
        return true;
    }})()""")
    if not res:
        raise CheckFailure(f"failed clicking #{element_id}")


def check_view_overflow(cdp: CDPClient, view_id: str) -> dict[str, Any]:
    return cdp.evaluate(f"""(() => {{
        const doc = document.documentElement;
        const bodyStyle = getComputedStyle(document.body);
        return {{
            view: {json.dumps(view_id)},
            scrollWidth: doc.scrollWidth,
            clientWidth: doc.clientWidth,
            overflowXOk: doc.scrollWidth <= doc.clientWidth,
            bodyOverflowX: bodyStyle.overflowX,
        }};
    }})()""")


def run_chrome_e2e(chrome_bin: Path, out_dir: Path, server: DesktopPreviewServer) -> dict[str, Any]:
    shots_dir = out_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    proc, profile, cdp, chrome_ver = start_chrome(chrome_bin, out_dir, server.origin)
    screenshots: dict[str, dict[str, Any]] = {}
    overflow_checks: list[dict[str, Any]] = []

    try:
        cdp.call("Page.enable")
        cdp.call("Runtime.enable")
        cdp.call("Network.enable")
        cdp.call("Log.enable")
        cdp.set_viewport(1280, 800)
        cdp.call("Page.navigate", {"url": server.origin + "/"})
        wait_for_selector(cdp, "#app-shell[data-active-view='peers']")
        time.sleep(0.25)

        # ---- View 1: Peers (Light + Dark + Mismatch Diff + Trust Guard) ----
        ov1 = check_view_overflow(cdp, "peers")
        overflow_checks.append(ov1)
        if not ov1["overflowXOk"] or ov1["bodyOverflowX"] != "clip":
            raise CheckFailure(f"peers overflow/clip failed: {ov1}")

        # Verify unchecked OOB keeps confirm disabled
        trust_guard_unchecked = cdp.evaluate("Boolean(document.getElementById('btn-confirm-trust')?.disabled)")
        if not trust_guard_unchecked:
            raise CheckFailure("confirm trust button must stay disabled before OOB checkbox")

        shot_path = shots_dir / "desktop-peers-light.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        # Toggle mismatch comparison and dark mode
        click_id(cdp, "btn-toggle-fp-diff")
        diff_cells = int(cdp.evaluate("document.querySelectorAll('.fp-cell.is-diff').length"))
        if diff_cells < 1:
            raise CheckFailure("expected mismatch [≠] cells after toggling fingerprint compare")
        click_id(cdp, "btn-theme-toggle")
        wait_for(lambda: cdp.evaluate("document.documentElement.getAttribute('data-theme')") == "dark", 5.0, "dark theme")
        shot_path = shots_dir / "desktop-peers-dark.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        # Test explicit OOB trust confirm command + restore light theme
        cdp.evaluate("""(() => {
            const chk = document.getElementById('chk-oob-confirm');
            if (chk) { chk.checked = true; chk.dispatchEvent(new Event('change', { bubbles: true })); }
        })()""")
        click_id(cdp, "btn-confirm-trust")
        click_id(cdp, "btn-peer-probe")
        click_id(cdp, "btn-theme-toggle")
        wait_for(lambda: cdp.evaluate("document.documentElement.getAttribute('data-theme')") == "light", 5.0, "light theme")

        # ---- View 2: Transfers (12-choose-10 fold + scaleX precision) ----
        click_id(cdp, "nav-transfers")
        wait_for_selector(cdp, "#transfer-items-list")
        ov2 = check_view_overflow(cdp, "transfers")
        overflow_checks.append(ov2)
        if not ov2["overflowXOk"]:
            raise CheckFailure(f"transfers horizontal overflow: {ov2}")

        collapsed_info = cdp.evaluate("""(() => {
            const items = document.querySelectorAll('[data-transfer-item]').length;
            const foldBtn = document.getElementById('btn-toggle-fold');
            const bars = Array.from(document.querySelectorAll('[role="progressbar"]')).map((track) => {
                const fill = track.querySelector('.progress-fill');
                const t = fill ? getComputedStyle(fill).transform : 'none';
                let scaleX = 1;
                const m = /^matrix\\(([^,]+),/.exec(t);
                if (m) scaleX = parseFloat(m[1]);
                else if (t === 'none') scaleX = 1;
                return {
                    ariaValueNow: Number(track.getAttribute('aria-valuenow')),
                    scaleX,
                };
            });
            return { items, foldText: foldBtn ? foldBtn.textContent.trim() : '', bars };
        })()""")
        for bar in collapsed_info["bars"]:
            ok_b, msg_b = validate_progressbar_record(bar)
            if not ok_b:
                raise CheckFailure(f"transfer progress bar failed: {msg_b} ({bar})")

        shot_path = shots_dir / "desktop-transfers-12c10-light.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        click_id(cdp, "btn-toggle-fold")
        expanded_info = cdp.evaluate("""(() => ({
            items: document.querySelectorAll('[data-transfer-item]').length,
            foldText: (document.getElementById('btn-toggle-fold')?.textContent || '').trim(),
        }))()""")
        ok_f, msg_f = validate_fold_12_choose_10(
            int(collapsed_info["items"]),
            str(collapsed_info["foldText"]),
            int(expanded_info["items"]),
            str(expanded_info["foldText"]),
        )
        if not ok_f:
            raise CheckFailure(msg_f)

        # ---- View 3: Direct Chat (DEC-016 Tier >= 2 draft retention + 4-layer IME) ----
        click_id(cdp, "nav-chat")
        wait_for_selector(cdp, "#chat-draft")
        ov3 = check_view_overflow(cdp, "chat")
        overflow_checks.append(ov3)
        if not ov3["overflowXOk"]:
            raise CheckFailure(f"chat horizontal overflow: {ov3}")

        draft_text = "DEC-016 草稿保留验证：这段直连消息不能丢失"
        cdp.evaluate(f"""(() => {{
            const box = document.getElementById('chat-draft');
            box.value = {json.dumps(draft_text)};
            box.dispatchEvent(new Event('input', {{ bubbles: true }}));
        }})()""")

        def read_chat_snap() -> dict[str, Any]:
            return cdp.evaluate("""(() => ({
                sendDisabled: Boolean(document.getElementById('btn-chat-send')?.disabled),
                bannerVisible: Boolean(document.querySelector('[data-dec016-banner]')),
                draftValue: document.getElementById('chat-draft')?.value ?? '',
            }))()""")

        cdp.evaluate("document.querySelector('[data-chat-tier-btn=\"2\"]').click()")
        t2_snap = read_chat_snap()
        shot_path = shots_dir / "desktop-chat-dec016-light.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        cdp.evaluate("document.querySelector('[data-chat-tier-btn=\"3\"]').click()")
        t3_snap = read_chat_snap()

        cdp.evaluate("document.querySelector('[data-chat-tier-btn=\"0\"]').click()")
        t0_snap = read_chat_snap()

        dec_rec = {
            "draftOriginal": draft_text,
            "tier2": t2_snap,
            "tier3": t3_snap,
            "tier0Restored": t0_snap,
        }
        ok_d, msg_d = validate_dec016_record(dec_rec)
        if not ok_d:
            raise CheckFailure(msg_d)

        # 4-layer IME guard real DOM event test
        ime_res = cdp.evaluate("""(() => new Promise((resolve) => {
            const box = document.getElementById('chat-draft');
            box.focus();
            const msgsBeforeIme = document.querySelectorAll('[data-chat-msg-id]').length;
            // 1) composing (after compositionstart)
            box.dispatchEvent(new Event('compositionstart', { bubbles: true }));
            box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
            // 2) compositionend then isComposing: true
            box.dispatchEvent(new Event('compositionend', { bubbles: true }));
            const evIso = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
            Object.defineProperty(evIso, 'isComposing', { value: true });
            box.dispatchEvent(evIso);
            // 3) keyCode === 229
            const ev229 = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
            Object.defineProperty(ev229, 'keyCode', { value: 229 });
            box.dispatchEvent(ev229);
            // 4) graceWindow right after compositionend
            box.dispatchEvent(new Event('compositionend', { bubbles: true }));
            box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));

            const msgsDuringIme = document.querySelectorAll('[data-chat-msg-id]').length;
            const blockedTotal = Number(document.getElementById('ime-blocked-count')?.textContent || '0');
            const bdText = document.getElementById('ime-reason-breakdown')?.textContent || '';
            const reasons = {};
            for (const key of ['composing', 'isComposing', 'keyCode229', 'graceWindow']) {
                const m = new RegExp(key + '=(\\\\d+)').exec(bdText);
                reasons[key] = m ? Number(m[1]) : 0;
            }
            // Wait past 80ms grace window, then normal Enter must send message
            setTimeout(() => {
                const liveBox = document.getElementById('chat-draft');
                liveBox.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
                const msgsAfterNormalEnter = document.querySelectorAll('[data-chat-msg-id]').length;
                resolve({ msgsBeforeIme, msgsDuringIme, msgsAfterNormalEnter, blockedTotal, reasons });
            }, 140);
        }))()""")
        ok_i, msg_i = validate_ime_4_layer_record(ime_res)
        if not ok_i:
            raise CheckFailure(f"{msg_i}: {ime_res}")

        # ---- View 4: Web Portal (HTTPS default, 423 Locked, HTTP compat modal trap) ----
        click_id(cdp, "nav-portal")
        wait_for_selector(cdp, "#btn-preview-423")
        ov4 = check_view_overflow(cdp, "portal")
        overflow_checks.append(ov4)
        if not ov4["overflowXOk"]:
            raise CheckFailure(f"portal horizontal overflow: {ov4}")

        click_id(cdp, "btn-preview-423")
        wait_for_selector(cdp, "#portal-lock-seconds")
        portal_info = cdp.evaluate("""(() => ({
            lockLabel: (document.getElementById('portal-lock-seconds')?.textContent || '').trim(),
            pageHas429: /\\b429\\b/.test(document.body.innerText),
            pageHas423: document.body.innerText.includes('423 Locked'),
        }))()""")
        if not portal_info["pageHas423"] or portal_info["pageHas429"] or not re.fullmatch(r"\d+s", portal_info["lockLabel"]):
            raise CheckFailure(f"portal 423 locked state invalid: {portal_info}")

        shot_path = shots_dir / "desktop-portal-light.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        # Verify HTTP compat alertdialog trap opens/closes cleanly
        click_id(cdp, "btn-open-http-compat")
        wait_for_selector(cdp, "#modal-http-compat[role='alertdialog']")
        if cdp.evaluate("document.documentElement.dataset.modalTrapCount") != "1":
            raise CheckFailure("HTTP compat modal did not attach document trap")
        cdp.press_key("Escape", "Escape", 27)
        wait_for(lambda: not cdp.evaluate("Boolean(document.getElementById('modal-http-compat'))"), 4.0, "http modal close")
        if cdp.evaluate("document.documentElement.dataset.modalTrapCount") != "0":
            raise CheckFailure("HTTP compat modal leaked document trap listener")

        # ---- View 5: Backup & Physical Isolation ----
        click_id(cdp, "nav-backup")
        wait_for_selector(cdp, "#btn-export-backup")
        ov5 = check_view_overflow(cdp, "backup")
        overflow_checks.append(ov5)
        if not ov5["overflowXOk"]:
            raise CheckFailure(f"backup horizontal overflow: {ov5}")

        iso_text = str(cdp.evaluate("document.getElementById('desktop-main')?.innerText || ''"))
        ok_iso, msg_iso = validate_backup_isolation_text(iso_text)
        if not ok_iso:
            raise CheckFailure(msg_iso)

        click_id(cdp, "btn-test-bad-backup")
        bad_backup_text = str(cdp.evaluate("document.getElementById('backup-status-text')?.textContent || ''"))
        if "forbidden_secret_field" not in bad_backup_text:
            raise CheckFailure(f"tainted backup manifest was not rejected: {bad_backup_text!r}")

        click_id(cdp, "btn-export-backup")
        good_backup_text = str(cdp.evaluate("document.getElementById('backup-status-text')?.textContent || ''"))
        if "校验通过" not in good_backup_text:
            raise CheckFailure(f"clean backup manifest failed: {good_backup_text!r}")

        shot_path = shots_dir / "desktop-backup-light.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        # ---- View 6: Settings (3-tier material + solid DMABUF + bridge drills + UnsupportedFS modal) ----
        click_id(cdp, "nav-settings")
        wait_for_selector(cdp, "#btn-trigger-fs-block")
        ov6 = check_view_overflow(cdp, "settings")
        overflow_checks.append(ov6)
        if not ov6["overflowXOk"]:
            raise CheckFailure(f"settings horizontal overflow: {ov6}")

        # Verify glass -> balanced -> solid
        for mat in ("glass", "balanced", "solid"):
            cdp.evaluate(f"document.querySelector('[data-settings-material=\"{mat}\"]').click()")
            actual_mat = cdp.evaluate("document.documentElement.getAttribute('data-material')")
            if actual_mat != mat:
                raise CheckFailure(f"expected data-material={mat}, got {actual_mat}")
        solid_filters = cdp.evaluate("""(() => ({
            sidebar: getComputedStyle(document.querySelector('.desktop-sidebar')).backdropFilter,
            topbar: getComputedStyle(document.querySelector('.desktop-topbar')).backdropFilter,
        }))()""")
        if solid_filters["sidebar"] != "none" or solid_filters["topbar"] != "none":
            raise CheckFailure(f"solid mode must disable backdrop-filter: {solid_filters}")

        # Bridge diagnostics drills
        click_id(cdp, "btn-test-bad-cmd")
        click_id(cdp, "btn-test-stale-evt")
        bridge_stats = cdp.evaluate("""(() => ({
            commandsAccepted: Number(document.getElementById('stat-cmd-ok')?.textContent || '0'),
            commandsRejected: Number(document.getElementById('stat-cmd-rej')?.textContent || '0'),
            eventsAccepted: Number(document.getElementById('stat-evt-ok')?.textContent || '0'),
            eventsRejected: Number(document.getElementById('stat-evt-rej')?.textContent || '0'),
            staleGenerationDropped: Number(document.getElementById('stat-stale-drop')?.textContent || '0'),
        }))()""")
        ok_br, msg_br = validate_bridge_stats(bridge_stats)
        if not ok_br:
            raise CheckFailure(f"{msg_br}: {bridge_stats}")

        shot_path = shots_dir / "desktop-settings-solid.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        # Trigger DiskPublishUnsupportedFs alertdialog & verify document-level focus trap 0->1->0
        trap_before = int(cdp.evaluate("Number(document.documentElement.dataset.modalTrapCount || '0')"))
        click_id(cdp, "btn-trigger-fs-block")
        wait_for_selector(cdp, "#modal-fs-blocked")
        trap_open = int(cdp.evaluate("Number(document.documentElement.dataset.modalTrapCount || '0')"))
        modal_meta = cdp.evaluate("""(() => {
            const el = document.getElementById('modal-fs-blocked');
            return {
                role: el?.getAttribute('role') || '',
                text: el?.innerText || '',
                initialFocus: document.activeElement?.id || '',
            };
        })()""")

        shot_path = shots_dir / "desktop-unsupported-fs-modal.png"
        cdp.screenshot(shot_path)
        screenshots[shot_path.name] = {"path": str(shot_path), "pixelCheck": analyze_png_non_blank(shot_path)}

        # Test Tab / Shift+Tab wrap inside modal
        cdp.press_key("Tab", "Tab", 9)
        focus_after_tab = str(cdp.evaluate("document.activeElement?.id || ''"))
        cdp.press_key("Tab", "Tab", 9, shift=True)
        focus_after_shift_tab = str(cdp.evaluate("document.activeElement?.id || ''"))
        if focus_after_tab != "btn-fs-cancel" or focus_after_shift_tab != "btn-fs-change-dir":
            raise CheckFailure(
                f"alertdialog focus trap failed: initial={modal_meta['initialFocus']} tab={focus_after_tab} shiftTab={focus_after_shift_tab}"
            )

        # Backdrop click must NOT dismiss alertdialog
        cdp.mouse_click(12, 12)
        time.sleep(0.1)
        backdrop_closed = not bool(cdp.evaluate("Boolean(document.getElementById('modal-fs-blocked'))"))

        # Escape MUST close and restore focus + detach document trap listener
        cdp.press_key("Escape", "Escape", 27)
        wait_for(lambda: not cdp.evaluate("Boolean(document.getElementById('modal-fs-blocked'))"), 4.0, "fs modal escape")
        trap_after = int(cdp.evaluate("Number(document.documentElement.dataset.modalTrapCount || '0')"))
        focus_after_close = str(cdp.evaluate("document.activeElement?.id || ''"))

        fs_modal_rec = {
            "role": modal_meta["role"],
            "text": modal_meta["text"],
            "trapCounts": [trap_before, trap_open, trap_after],
            "backdropClosed": backdrop_closed,
            "focusAfterClose": focus_after_close,
        }
        ok_fs, msg_fs = validate_unsupported_fs_modal(fs_modal_rec)
        if not ok_fs:
            raise CheckFailure(f"{msg_fs}: {fs_modal_rec}")

        runtime_errors = {
            "consoleErrors": cdp.console_errors,
            "consoleWarnings": cdp.console_warnings,
            "pageExceptions": cdp.page_exceptions,
            "logErrors": cdp.log_errors,
            "failedRequests": cdp.failed_requests,
            "externalRequests": cdp.external_requests,
        }
        has_runtime_err = any(len(v) > 0 for v in runtime_errors.values())
        shot_failures = [name for name, info in screenshots.items() if info["pixelCheck"]["status"] != "Pass"]
        status = "Pass" if (not has_runtime_err and not shot_failures) else "Fail"

        return {
            "status": status,
            "browserVersion": chrome_ver,
            "overflowChecks": overflow_checks,
            "diffCellsOnMismatch": diff_cells,
            "transferFold": {"collapsedItems": collapsed_info["items"], "expandedItems": expanded_info["items"]},
            "dec016": dec_rec,
            "imeGuard": ime_res,
            "portal423": portal_info,
            "solidFilters": solid_filters,
            "bridgeStats": bridge_stats,
            "unsupportedFsModal": {
                "role": modal_meta["role"],
                "trapCounts": fs_modal_rec["trapCounts"],
                "backdropClosed": backdrop_closed,
                "focusAfterTab": focus_after_tab,
                "focusAfterShiftTab": focus_after_shift_tab,
                "focusAfterClose": focus_after_close,
            },
            "runtimeErrors": runtime_errors,
            "screenshotFailures": shot_failures,
            "screenshots": screenshots,
        }
    finally:
        stop_chrome(proc, profile, cdp)


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify desktop-tauri-ui-preview (stdlib only).")
    parser.add_argument("--self-test", action="store_true", help="Run pure unit tests (no browser).")
    parser.add_argument("--root", type=Path, default=None, help="Repository root path.")
    parser.add_argument("--output-dir", type=Path, default=None, help="Output directory for result.json and screenshots.")
    args = parser.parse_args()

    root = (args.root or default_repo_root()).resolve()
    if args.self_test:
        return run_self_test(root)

    if args.output_dir is None:
        parser.error("--output-dir is required unless --self-test is used")
    out_dir = args.output_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    enable_child_subreaper()
    result: dict[str, Any] = {
        "schemaVersion": 1,
        "target": "desktop-tauri-ui-preview",
        "root": str(root),
        "outputDir": str(out_dir),
    }

    server = DesktopPreviewServer(root)
    overall_ok = False
    try:
        static_res = run_static_checks(root)
        result["staticChecks"] = static_res
        if static_res["status"] != "Pass":
            raise CheckFailure(f"Static checks failed: {static_res}")

        chrome_bin = find_chrome_binary()
        firefox_bin = find_firefox_binary()
        if chrome_bin is None:
            raise CheckFailure("Chrome/Chromium binary not found")
        if firefox_bin is None:
            raise CheckFailure("Firefox binary not found")

        server.start()
        http_res = run_live_http_security_probes(server)
        result["httpSecurityProbes"] = http_res
        if http_res["status"] != "Pass":
            raise CheckFailure(f"HTTP security probes failed: {http_res}")

        chrome_res = run_chrome_e2e(chrome_bin, out_dir, server)
        result["chromeE2E"] = chrome_res
        if chrome_res["status"] != "Pass":
            raise CheckFailure(f"Chrome E2E failed: {chrome_res.get('runtimeErrors')} shots={chrome_res.get('screenshotFailures')}")

        ff_res = run_firefox_smoke(firefox_bin, out_dir, server.origin + "/")
        result["firefoxSmoke"] = ff_res
        if ff_res["status"] != "Pass":
            raise CheckFailure(f"Firefox smoke failed: {ff_res}")

        all_shots = list(chrome_res["screenshots"].keys()) + [Path(ff_res["screenshot"]).name]
        missing_shots = [s for s in EXPECTED_SCREENSHOTS if s not in all_shots]
        result["expectedScreenshots"] = list(EXPECTED_SCREENSHOTS)
        result["missingScreenshots"] = missing_shots
        if missing_shots:
            raise CheckFailure(f"Missing expected screenshots: {missing_shots}")

        overall_ok = True
        result["status"] = "Pass"
    except Exception as exc:
        result["status"] = "Fail"
        result["error"] = f"{type(exc).__name__}: {exc}"
        result["traceback"] = traceback.format_exc()
    finally:
        server.stop()
        reap_adopted_children()
        write_json(out_dir / "result.json", result)

    if overall_ok:
        print(f"PASS: desktop-tauri-ui-preview verified -> {out_dir / 'result.json'}")
        return EXIT_CODES["Pass"]
    print(f"FAIL: {result.get('error')} -> {out_dir / 'result.json'}", file=sys.stderr)
    return EXIT_CODES["Fail"]


if __name__ == "__main__":
    raise SystemExit(main())
