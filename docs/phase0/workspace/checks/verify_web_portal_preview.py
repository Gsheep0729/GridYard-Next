#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Self-contained stdlib preview server & automated QA verifier for web-portal-ui-preview."""
from __future__ import annotations

import argparse
import base64
import ctypes
import hashlib
import http.server
import json
import math
import os
from pathlib import Path
import platform
import re
import secrets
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
import urllib.error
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
        "modal_sheet.js",
        "pin_input.js",
        "toast_queue.js",
        "transfer_reducer.js",
        "trust_state_view.js",
    }
)
DIST_WHITELIST = frozenset({"portal.js", "icons.js"})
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

PIN_MAX_ATTEMPTS = 5
PIN_LOCK_DURATION_MS = 60_000
MAX_JSON_BODY_BYTES = 2 * 1024 * 1024
MAX_CHUNK_BYTES = 256 * 1024
MAX_UPLOAD_BYTES = 16 * 1024 * 1024
MAX_WS_FRAME_BYTES = 64 * 1024
PROGRESS_SCALE_TOLERANCE = 0.006
SAMPLE_FINGERPRINT = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
SAMPLE_MISMATCH_FP = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f0cafe"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
MAX_PNG_DIM = 8192

EXPECTED_SCREENSHOTS = (
    "portal-mobile-pin.png",
    "portal-mobile-locked.png",
    "portal-mobile-uploading.png",
    "portal-mobile-aborted-cleaned.png",
    "portal-desktop-upload.png",
    "portal-desktop-http-alertdialog.png",
    "portal-desktop-dec016-relay.png",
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
        return libc.prctl(36, 1, 0, 0, 0) == 0  # PR_SET_CHILD_SUBREAPER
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
# Security Helpers: Path Traversal, Host/Origin, RFC 6455 Framing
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


def resolve_preview_asset(root: Path, raw_path: str) -> tuple[int, Path | None, str]:
    """Strictly whitelist static mappings; never allow traversal or unmapped paths."""
    if not is_safe_path_token(raw_path):
        return 403, None, "text/plain; charset=utf-8"
    parsed_path = urllib.parse.unquote(raw_path.split("?", 1)[0])
    if "\x00" in parsed_path or "\\" in parsed_path or ".." in parsed_path.split("/"):
        return 403, None, "text/plain; charset=utf-8"

    preview_dir = (root / "docs/phase0/workspace/prototypes/web-portal-ui-preview").resolve()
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


def is_allowed_origin(origin_header: str | None, port: int, *, require_present: bool = False) -> bool:
    if origin_header is None or origin_header.strip() == "":
        return not require_present
    o = origin_header.strip().lower()
    return o in (f"http://127.0.0.1:{port}", f"http://localhost:{port}")


def is_allowed_fetch_site(sec_fetch_site: str | None) -> bool:
    if not sec_fetch_site:
        return True
    return sec_fetch_site.strip().lower() in ("same-origin", "none")


def compute_ws_accept(sec_ws_key: str) -> str:
    digest = hashlib.sha1((sec_ws_key.strip() + WS_MAGIC).encode("ascii")).digest()
    return base64.b64encode(digest).decode("ascii")


def encode_ws_frame(opcode: int, payload: bytes, *, masked: bool = False) -> bytes:
    length = len(payload)
    mask_bit = 0x80 if masked else 0x00
    if length < 126:
        header = bytes((0x80 | opcode, mask_bit | length))
    elif length < 65536:
        header = bytes((0x80 | opcode, mask_bit | 126)) + struct.pack("!H", length)
    else:
        header = bytes((0x80 | opcode, mask_bit | 127)) + struct.pack("!Q", length)
    if masked:
        mask = os.urandom(4)
        body = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
        return header + mask + body
    return header + payload


def decode_ws_frame_bytes(data: bytes) -> tuple[bool, int, bool, bytes, int]:
    """Decode one RFC 6455 frame from bytes; returns (fin, opcode, masked, payload, consumed)."""
    if len(data) < 2:
        raise ValueError("incomplete WS frame header")
    b0, b1 = data[0], data[1]
    fin = bool(b0 & 0x80)
    opcode = b0 & 0x0F
    is_masked = bool(b1 & 0x80)
    length = b1 & 0x7F
    pos = 2
    if length == 126:
        if len(data) < pos + 2:
            raise ValueError("incomplete 16-bit WS length")
        length = struct.unpack("!H", data[pos : pos + 2])[0]
        pos += 2
    elif length == 127:
        if len(data) < pos + 8:
            raise ValueError("incomplete 64-bit WS length")
        length = struct.unpack("!Q", data[pos : pos + 8])[0]
        pos += 8
    mask = b""
    if is_masked:
        if len(data) < pos + 4:
            raise ValueError("incomplete WS mask")
        mask = data[pos : pos + 4]
        pos += 4
    if length > MAX_WS_FRAME_BYTES:
        raise ValueError(f"WS frame too large: {length}")
    if len(data) < pos + length:
        raise ValueError("incomplete WS payload")
    payload = data[pos : pos + length]
    if is_masked:
        payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
    return fin, opcode, is_masked, payload, pos + length


def sanitize_upload_id(raw: str) -> str | None:
    if not isinstance(raw, str):
        return None
    cleaned = raw.strip()
    if not re.fullmatch(r"[A-Za-z0-9_-]{3,80}", cleaned):
        return None
    return cleaned


def sanitize_filename(raw: str) -> str:
    base = Path(str(raw)).name
    safe = re.sub(r"[^A-Za-z0-9._-]", "_", base).strip("._")
    return safe[:80] if safe else "upload.bin"


# ---------------------------------------------------------------------------
# Mock Backend State (Thread-Safe, Monotonic Clock Offset for Test Hooks)
# ---------------------------------------------------------------------------


class MockPortalBackend:
    def __init__(self, upload_dir: Path, *, initial_pin: str | None = None) -> None:
        self._lock = threading.Lock()
        self.upload_dir = upload_dir.resolve()
        self.upload_dir.mkdir(parents=True, exist_ok=True)
        self._clock_offset_ms = 0
        self._mock_pin = (
            initial_pin if (initial_pin and re.fullmatch(r"[0-9]{6}", initial_pin)) else self._gen_pin()
        )
        self._failed_attempts = 0
        self._locked_until_ms: int | None = None
        self._session_token: str | None = None
        self._verified = False
        self._uploads: dict[str, dict[str, Any]] = {}

    @staticmethod
    def _gen_pin() -> str:
        return f"{secrets.randbelow(1_000_000):06d}"

    def now_ms(self) -> int:
        return int(time.time() * 1000) + self._clock_offset_ms

    def advance_clock_ms(self, delta_ms: int) -> int:
        with self._lock:
            self._clock_offset_ms += int(delta_ms)
            self._expire_lock_locked(self.now_ms())
            return self.now_ms()

    def _expire_lock_locked(self, now: int) -> None:
        if self._locked_until_ms is not None and now >= self._locked_until_ms:
            self._locked_until_ms = None
            self._failed_attempts = 0

    def _pin_snapshot_locked(self, now: int, *, include_mock_pin: bool = True) -> dict[str, Any]:
        self._expire_lock_locked(now)
        locked = self._locked_until_ms is not None and self._locked_until_ms > now
        snap: dict[str, Any] = {
            "locked": locked,
            "failedAttempts": self._failed_attempts,
            "remainingAttempts": 0 if locked else max(0, PIN_MAX_ATTEMPTS - self._failed_attempts),
            "unlockAtMs": self._locked_until_ms if locked else None,
            "serverNowMs": now,
            "verified": self._verified and not locked,
        }
        if include_mock_pin:
            snap["mockPin"] = self._mock_pin
        return snap

    def get_meta(self) -> dict[str, Any]:
        with self._lock:
            now = self.now_ms()
            data = self._pin_snapshot_locked(now, include_mock_pin=True)
            data.update(
                {
                    "previewOnly": True,
                    "certFingerprintSha256": SAMPLE_FINGERPRINT,
                    "mismatchSampleFingerprint": SAMPLE_MISMATCH_FP,
                    "maxChunkBytes": MAX_CHUNK_BYTES,
                    "maxUploadBytes": MAX_UPLOAD_BYTES,
                }
            )
            return data

    def rotate_pin(self) -> dict[str, Any]:
        with self._lock:
            now = self.now_ms()
            self._expire_lock_locked(now)
            self._mock_pin = self._gen_pin()
            self._session_token = None
            self._verified = False
            if self._locked_until_ms is None:
                self._failed_attempts = 0
            return self._pin_snapshot_locked(now, include_mock_pin=True)

    def verify_pin(self, raw_pin: str) -> tuple[int, dict[str, Any]]:
        with self._lock:
            now = self.now_ms()
            self._expire_lock_locked(now)
            if self._locked_until_ms is not None and self._locked_until_ms > now:
                snap = self._pin_snapshot_locked(now, include_mock_pin=False)
                snap["ok"] = False
                snap["error"] = "locked"
                return 423, snap
            cleaned = raw_pin.strip() if isinstance(raw_pin, str) else ""
            if not re.fullmatch(r"[0-9]{6}", cleaned):
                snap = self._pin_snapshot_locked(now, include_mock_pin=False)
                snap["ok"] = False
                snap["error"] = "invalid_format"
                return 400, snap
            if secrets.compare_digest(cleaned, self._mock_pin):
                self._failed_attempts = 0
                self._locked_until_ms = None
                self._verified = True
                self._session_token = secrets.token_urlsafe(24)
                snap = self._pin_snapshot_locked(now, include_mock_pin=False)
                snap["ok"] = True
                snap["sessionToken"] = self._session_token
                return 200, snap

            self._failed_attempts += 1
            if self._failed_attempts >= PIN_MAX_ATTEMPTS:
                self._locked_until_ms = now + PIN_LOCK_DURATION_MS
                self._session_token = None
                self._verified = False
                self._mock_pin = self._gen_pin()
                snap = self._pin_snapshot_locked(now, include_mock_pin=True)
                snap["ok"] = False
                snap["rotated"] = True
                snap["error"] = "locked"
                return 423, snap
            snap = self._pin_snapshot_locked(now, include_mock_pin=False)
            snap["ok"] = False
            snap["error"] = "wrong_pin"
            return 401, snap

    def _is_authorized_locked(self, token: str | None) -> bool:
        if not self._verified or not self._session_token:
            return False
        if not token:
            return False
        return secrets.compare_digest(token, self._session_token)

    def remaining_part_files(self) -> int:
        return sum(1 for p in self.upload_dir.glob("*.part") if p.is_file())

    def handle_upload_chunk(self, payload: dict[str, Any], token: str | None) -> tuple[int, dict[str, Any]]:
        with self._lock:
            self._expire_lock_locked(self.now_ms())
            if not self._is_authorized_locked(token):
                return 401, {"ok": False, "error": "unauthorized"}
            upload_id = sanitize_upload_id(str(payload.get("uploadId", "")))
            if not upload_id:
                return 400, {"ok": False, "error": "invalid_upload_id"}
            chunk_index = payload.get("chunkIndex")
            total_chunks = payload.get("totalChunks")
            total_bytes = payload.get("totalBytes")
            data_b64 = payload.get("dataBase64")
            if (
                not isinstance(chunk_index, int)
                or not isinstance(total_chunks, int)
                or not isinstance(total_bytes, int)
                or isinstance(chunk_index, bool)
                or isinstance(total_chunks, bool)
                or isinstance(total_bytes, bool)
                or total_chunks <= 0
                or chunk_index < 0
                or chunk_index >= total_chunks
                or total_bytes <= 0
                or total_bytes > MAX_UPLOAD_BYTES
                or not isinstance(data_b64, str)
            ):
                return 400, {"ok": False, "error": "invalid_chunk_params"}
            try:
                raw = base64.b64decode(data_b64, validate=True)
            except Exception:
                return 400, {"ok": False, "error": "invalid_base64"}
            if len(raw) > MAX_CHUNK_BYTES:
                return 413, {"ok": False, "error": "chunk_too_large"}

            part_path = (self.upload_dir / f"{upload_id}.part").resolve()
            part_path.relative_to(self.upload_dir)
            meta = self._uploads.get(upload_id)
            if meta is None:
                meta = {
                    "fileName": sanitize_filename(str(payload.get("fileName", "upload.bin"))),
                    "totalBytes": total_bytes,
                    "bytesWritten": 0,
                    "partPath": part_path,
                    "aborted": False,
                }
                self._uploads[upload_id] = meta
            if meta["aborted"]:
                return 409, {"ok": False, "error": "upload_aborted"}
            if meta["bytesWritten"] + len(raw) > MAX_UPLOAD_BYTES:
                return 413, {"ok": False, "error": "upload_too_large"}

            with part_path.open("ab") as fh:
                fh.write(raw)
            meta["bytesWritten"] += len(raw)
            written = int(meta["bytesWritten"])
            ratio = min(1.0, written / max(1, int(meta["totalBytes"])))
            completed = chunk_index + 1 >= total_chunks
            resp: dict[str, Any] = {
                "ok": True,
                "uploadId": upload_id,
                "chunkIndex": chunk_index,
                "totalChunks": total_chunks,
                "bytesWritten": written,
                "totalBytes": int(meta["totalBytes"]),
                "ratio": round(ratio, 4),
                "completed": completed,
            }
            if completed:
                if part_path.exists():
                    part_path.unlink()
                resp["partCleaned"] = not part_path.exists()
                resp["remainingPartFiles"] = self.remaining_part_files()
                self._uploads.pop(upload_id, None)
            else:
                resp["partFileExists"] = part_path.is_file()
            return 200, resp

    def handle_upload_abort(self, payload: dict[str, Any], token: str | None) -> tuple[int, dict[str, Any]]:
        with self._lock:
            if not self._is_authorized_locked(token):
                return 401, {"aborted": False, "partCleaned": False, "bytesWritten": 0, "remainingPartFiles": self.remaining_part_files()}
            upload_id = sanitize_upload_id(str(payload.get("uploadId", "")))
            if not upload_id:
                return 400, {"aborted": False, "partCleaned": False, "bytesWritten": 0, "remainingPartFiles": self.remaining_part_files()}
            part_path = (self.upload_dir / f"{upload_id}.part").resolve()
            part_path.relative_to(self.upload_dir)
            meta = self._uploads.get(upload_id)
            bytes_written = int(meta["bytesWritten"]) if meta else (part_path.stat().st_size if part_path.is_file() else 0)
            if part_path.exists():
                part_path.unlink()
            if meta is not None:
                meta["aborted"] = True
            return 200, {
                "aborted": True,
                "partCleaned": not part_path.exists(),
                "bytesWritten": bytes_written,
                "remainingPartFiles": self.remaining_part_files(),
            }


# ---------------------------------------------------------------------------
# Embedded HTTP + Pure stdlib RFC 6455 WebSocket Server
# ---------------------------------------------------------------------------


class PortalPreviewServer:
    def __init__(self, root: Path) -> None:
        self.root = root.resolve()
        self.temp_dir = tempfile.TemporaryDirectory(prefix="gy-portal-preview-")
        self.backend = MockPortalBackend(Path(self.temp_dir.name) / "uploads")
        self.port = 0
        self.httpd: http.server.ThreadingHTTPServer | None = None
        self.thread: threading.Thread | None = None

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def start(self) -> None:
        owner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
                return

            def _send_bytes(self, status: int, body: bytes, ctype: str, *, cache: str = "no-store") -> None:
                self.send_response(status)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", cache)
                self.send_header("X-Content-Type-Options", "nosniff")
                self.end_headers()
                if self.command != "HEAD":
                    self.wfile.write(body)

            def _send_json(self, status: int, obj: dict[str, Any]) -> None:
                raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
                self._send_bytes(status, raw, "application/json; charset=utf-8")

            def _check_host_and_origin(self, *, is_mutating: bool, is_ws: bool = False, is_api: bool = False, is_nav_doc: bool = False) -> bool:
                if not is_allowed_host(self.headers.get("Host"), owner.port):
                    self._send_json(403, {"error": "forbidden_host"})
                    return False
                sec_fetch_site = self.headers.get("Sec-Fetch-Site")
                sec_fetch_mode = (self.headers.get("Sec-Fetch-Mode") or "").strip().lower()
                is_top_level_get_nav = (
                    is_nav_doc
                    and not is_mutating
                    and not is_ws
                    and not is_api
                    and sec_fetch_mode in ("", "navigate")
                )
                if not is_top_level_get_nav and not is_allowed_fetch_site(sec_fetch_site):
                    self._send_json(403, {"error": "forbidden_fetch_site"})
                    return False
                if is_mutating or is_ws or is_api:
                    if not is_allowed_origin(self.headers.get("Origin"), owner.port, require_present=False):
                        self._send_json(403, {"error": "forbidden_origin"})
                        return False
                return True

            def _read_json_body(self) -> dict[str, Any] | None:
                cl = self.headers.get("Content-Length")
                if cl is None:
                    return {}
                try:
                    n = int(cl)
                except ValueError:
                    self._send_json(400, {"error": "invalid_content_length"})
                    return None
                if n < 0 or n > MAX_JSON_BODY_BYTES:
                    self._send_json(413, {"error": "body_too_large"})
                    return None
                raw = self.rfile.read(n) if n > 0 else b"{}"
                try:
                    obj = json.loads(raw.decode("utf-8"))
                except Exception:
                    self._send_json(400, {"error": "invalid_json"})
                    return None
                if not isinstance(obj, dict):
                    self._send_json(400, {"error": "json_object_required"})
                    return None
                return obj

            def _handle_ws_echo(self) -> None:
                if not self._check_host_and_origin(is_mutating=False, is_ws=True):
                    return
                upgrade = (self.headers.get("Upgrade") or "").lower()
                ws_key = self.headers.get("Sec-WebSocket-Key") or ""
                ws_ver = (self.headers.get("Sec-WebSocket-Version") or "").strip()
                if upgrade != "websocket" or not ws_key or ws_ver != "13":
                    self._send_json(400, {"error": "invalid_ws_upgrade"})
                    return
                accept = compute_ws_accept(ws_key)
                resp = (
                    "HTTP/1.1 101 Switching Protocols\r\n"
                    "Upgrade: websocket\r\n"
                    "Connection: Upgrade\r\n"
                    f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
                )
                self.connection.sendall(resp.encode("ascii"))
                self.connection.settimeout(30.0)
                buf = bytearray()
                try:
                    while True:
                        while True:
                            try:
                                fin, opcode, is_masked, payload, consumed = decode_ws_frame_bytes(bytes(buf))
                                del buf[:consumed]
                                break
                            except ValueError as exc:
                                if "too large" in str(exc):
                                    self.connection.sendall(encode_ws_frame(0x8, b"\x03\xf1"))
                                    return
                                chunk = self.connection.recv(4096)
                                if not chunk:
                                    return
                                buf.extend(chunk)
                                if len(buf) > MAX_WS_FRAME_BYTES + 16:
                                    return
                        if not is_masked:
                            self.connection.sendall(encode_ws_frame(0x8, b"\x03\xea"))
                            return
                        if opcode == 0x8:  # close
                            self.connection.sendall(encode_ws_frame(0x8, b"\x03\xe8"))
                            return
                        if opcode == 0x9:  # ping -> pong
                            self.connection.sendall(encode_ws_frame(0xA, payload))
                            continue
                        if opcode == 0xA:
                            continue
                        if fin and opcode == 0x1:
                            text = payload.decode("utf-8", errors="replace")
                            echo_obj = {
                                "type": "echo",
                                "payload": text,
                                "serverNowMs": owner.backend.now_ms(),
                            }
                            try:
                                parsed = json.loads(text)
                                if isinstance(parsed, dict) and isinstance(parsed.get("text"), str):
                                    echo_obj["payload"] = parsed["text"]
                            except Exception:
                                pass
                            out = json.dumps(echo_obj, ensure_ascii=False).encode("utf-8")
                            self.connection.sendall(encode_ws_frame(0x1, out))
                except (OSError, TimeoutError):
                    return
                finally:
                    self.close_connection = True

            def do_GET(self) -> None:  # noqa: N802
                route = self.path.split("?", 1)[0]
                if route == "/ws/echo":
                    self._handle_ws_echo()
                    return
                if route in ("/api/mock/meta", "/api/pin/status"):
                    if not self._check_host_and_origin(is_mutating=False, is_api=True):
                        return
                    self._send_json(200, owner.backend.get_meta())
                    return
                if not self._check_host_and_origin(is_mutating=False, is_nav_doc=(route in ("/", "/index.html"))):
                    return
                status, resolved, ctype = resolve_preview_asset(owner.root, self.path)
                if status != 200 or resolved is None:
                    self._send_bytes(status, b"not available", "text/plain; charset=utf-8")
                    return
                self._send_bytes(200, resolved.read_bytes(), ctype)

            def do_HEAD(self) -> None:  # noqa: N802
                self.do_GET()

            def do_POST(self) -> None:  # noqa: N802
                if not self._check_host_and_origin(is_mutating=True):
                    return
                route = self.path.split("?", 1)[0]
                body = self._read_json_body()
                if body is None:
                    return
                token = self.headers.get("X-GridYard-Session")
                if route == "/api/pin/verify":
                    st, resp = owner.backend.verify_pin(str(body.get("pin", "")))
                    self._send_json(st, resp)
                    return
                if route == "/api/mock/pin/rotate":
                    self._send_json(200, owner.backend.rotate_pin())
                    return
                if route == "/api/upload/chunk":
                    st, resp = owner.backend.handle_upload_chunk(body, token)
                    self._send_json(st, resp)
                    return
                if route == "/api/upload/abort":
                    st, resp = owner.backend.handle_upload_abort(body, token)
                    self._send_json(st, resp)
                    return
                self._send_json(404, {"error": "not_found"})

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.httpd.daemon_threads = True
        self.port = int(self.httpd.server_address[1])
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def stop(self) -> None:
        if self.httpd is not None:
            try:
                self.httpd.shutdown()
            except Exception:
                pass
            try:
                self.httpd.server_close()
            except Exception:
                pass
            self.httpd = None
        if self.thread is not None:
            self.thread.join(timeout=2.0)
            self.thread = None
        cleanup_dir(self.temp_dir)


# ---------------------------------------------------------------------------
# Minimal RFC 6455 Client for CDP
# ---------------------------------------------------------------------------


class WSClient:
    def __init__(self, url: str) -> None:
        parsed = urllib.parse.urlsplit(url)
        host = parsed.hostname or "127.0.0.1"
        port_num = parsed.port or 80
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"
        self.sock = socket.create_connection((host, port_num), timeout=10)
        self.sock.settimeout(12)
        ws_key = base64.b64encode(os.urandom(16)).decode("ascii")
        expected = compute_ws_accept(ws_key)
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
                raise CheckFailure("WS handshake closed")
            buf.extend(chunk)
        header_bytes, rest = bytes(buf).split(b"\r\n\r\n", 1)
        self._rx = bytearray(rest)
        lines = header_bytes.decode("latin-1").split("\r\n")
        if not lines[0].startswith("HTTP/1.1 101"):
            raise CheckFailure(f"WS handshake failed: {lines[0]!r}")
        headers: dict[str, str] = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers[k.strip().lower()] = v.strip()
        if headers.get("sec-websocket-accept") != expected:
            raise CheckFailure("WS Sec-WebSocket-Accept mismatch")

    def send_frame(self, opcode: int, payload: bytes) -> None:
        self.sock.sendall(encode_ws_frame(opcode, payload, masked=True))

    def _recv_exact(self, n: int) -> bytes:
        while len(self._rx) < n:
            chunk = self.sock.recv(max(4096, n - len(self._rx)))
            if not chunk:
                raise CheckFailure("WS closed mid-frame")
            self._rx.extend(chunk)
        out = bytes(self._rx[:n])
        del self._rx[:n]
        return out

    def recv_message(self) -> str:
        msg_opcode: int | None = None
        chunks: list[bytes] = []
        while True:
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
            if opcode == 0x9:
                self.send_frame(0xA, payload)
                continue
            if opcode == 0xA:
                continue
            if opcode == 0x8:
                raise CheckFailure("WS closed by peer")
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
        self.ws_origin = allowed_origin.replace("http://", "ws://").replace("https://", "wss://")
        self.allow_expected_pin_reject = False
        self.expected_pin_reject_count = 0
        self.expected_pin_reject_statuses: list[int] = []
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
                url = str(entry.get("url", ""))
                text = str(entry.get("text", ""))
                if (
                    self.allow_expected_pin_reject
                    and url.endswith("/api/pin/verify")
                    and ("status of 401" in text or "status of 423" in text)
                ):
                    self.expected_pin_reject_count += 1
                    return
                self.log_errors.append(f"{entry.get('source', '')}: {text} ({url})")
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
                if self.allow_expected_pin_reject and url.endswith("/api/pin/verify") and is_expected_pin_reject_status(status):
                    self.expected_pin_reject_statuses.append(status)
                    return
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

    def evaluate(self, expression: str, *, include_command_line_api: bool = False) -> Any:
        result = self.call(
            "Runtime.evaluate",
            {
                "expression": expression,
                "awaitPromise": True,
                "returnByValue": True,
                "userGesture": True,
                "includeCommandLineAPI": include_command_line_api,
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
            {"width": width, "height": height, "deviceScaleFactor": 1, "mobile": mobile},
        )

    def screenshot(self, path: Path) -> int:
        time.sleep(0.16)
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


# ---------------------------------------------------------------------------
# Static Scanners (URLs, TS any/@ts-ignore, CSS tokens & compositor-only)
# ---------------------------------------------------------------------------


def strip_css_comments(text: str) -> str:
    return re.sub(r"/\*.*?\*/", "", text, flags=re.S)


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


def strip_js_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return re.sub(r"(?<!:)//[^\n]*", "", text)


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

    # Check transitions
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

    # Check @keyframes bodies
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


def validate_progressbar_record(rec: dict[str, Any], *, tolerance: float = PROGRESS_SCALE_TOLERANCE) -> tuple[bool, str]:
    now = rec.get("ariaValueNow")
    if not isinstance(now, (int, float)) or isinstance(now, bool) or not math.isfinite(float(now)):
        return False, f"invalid aria-valuenow: {now!r}"
    expected = float(now) / 100.0
    scale_x = rec.get("scaleX")
    if not isinstance(scale_x, (int, float)) or isinstance(scale_x, bool) or not math.isfinite(float(scale_x)):
        return False, f"invalid scaleX: {scale_x!r}"
    delta = abs(float(scale_x) - expected)
    if delta > tolerance:
        return False, f"scaleX={scale_x} diverges from aria-valuenow/100={expected} by {delta:.5f} > {tolerance}"
    if rec.get("inlineWidth") or rec.get("inlineHeight"):
        return False, f"forbidden inline width/height on progress fill: width={rec.get('inlineWidth')!r} height={rec.get('inlineHeight')!r}"
    bad_trans = str(rec.get("transitionProperty") or "").lower()
    raw_dur = str(rec.get("transitionDuration") or "0s").lower()
    durs = []
    for tok in raw_dur.split(","):
        m = re.fullmatch(r"\s*([0-9]*\.?[0-9]+)(ms|s)\s*", tok)
        if m:
            val = float(m.group(1)) * (0.001 if m.group(2) == "ms" else 1.0)
            durs.append(val)
    has_active_dur = any(d > 0.0 for d in durs)
    if has_active_dur and any(p in bad_trans for p in ("width", "height", "all")):
        return False, f"forbidden progress transition-property={bad_trans!r} duration={raw_dur!r}"
    return True, f"delta={delta:.5f}"


def is_expected_pin_reject_status(status: int) -> bool:
    return status in (401, 423)


def classify_abort_cleanup(part_cleaned: bool, remaining_part_files: int) -> bool:
    return bool(part_cleaned) and not isinstance(remaining_part_files, bool) and remaining_part_files == 0


def has_duplicate_toasts(items: list[dict[str, str]]) -> bool:
    seen: set[tuple[str, str]] = set()
    for item in items:
        key = (str(item.get("tone", "")), str(item.get("message", "")).strip())
        if key in seen:
            return True
        seen.add(key)
    return False


def rects_overlap(a: dict[str, float], b: dict[str, float]) -> bool:
    return (
        a["left"] < b["right"] - 0.5
        and a["right"] > b["left"] + 0.5
        and a["top"] < b["bottom"] - 0.5
        and a["bottom"] > b["top"] + 0.5
    )


def check_toast_rects_no_overlap(
    toast_rects: list[dict[str, float]],
    target_rects: list[dict[str, float]],
) -> tuple[bool, str]:
    for ti, tr in enumerate(toast_rects):
        for bi, br in enumerate(target_rects):
            if rects_overlap(tr, br):
                return False, f"toast[{ti}]={tr} overlaps target[{bi}]={br}"
    return True, "no_overlap"


def validate_countdown_ring_label(text: str, expected_sec: int) -> tuple[bool, str]:
    if isinstance(expected_sec, bool) or expected_sec < 0:
        return False, f"invalid expected_sec: {expected_sec!r}"
    cleaned = text.strip()
    expected = f"{expected_sec}s"
    if cleaned != expected:
        return False, f"expected {expected!r}, got {cleaned!r}"
    return True, cleaned


def validate_metrics_grid_2_plus_1(cell_rects: list[dict[str, float]], grid_width: float) -> tuple[bool, str]:
    if len(cell_rects) != 3:
        return False, f"expected 3 metric cells, got {len(cell_rects)}"
    c0, c1, c2 = cell_rects
    if abs(c0["top"] - c1["top"]) > 2.0:
        return False, f"first two cells not on same row: c0.top={c0['top']} c1.top={c1['top']}"
    if c0["right"] > c1["left"] + 2.0:
        return False, f"first two cells overlap horizontally: c0.right={c0['right']} c1.left={c1['left']}"
    row1_bottom = max(c0["bottom"], c1["bottom"])
    if c2["top"] < row1_bottom - 1.0:
        return False, f"third cell not below row 1: c2.top={c2['top']} row1_bottom={row1_bottom}"
    if abs(c2["width"] - grid_width) > 4.0:
        return False, f"third cell not full width: c2.width={c2['width']} grid_width={grid_width}"
    return True, f"row1_y={c0['top']:.1f} c2_w={c2['width']:.1f}/{grid_width:.1f}"


def check_portal_polish_css(css_text: str) -> list[str]:
    nc = strip_css_comments(css_text)
    errs: list[str] = []
    if not re.search(r"\bbody\s*\{[^}]*overflow-x\s*:\s*clip\b", nc, flags=re.S):
        errs.append("body must declare overflow-x: clip")
    if re.search(r"\bbody\s*\{[^}]*overflow-x\s*:\s*hidden\b", nc, flags=re.S):
        errs.append("body must not declare overflow-x: hidden")
    if not re.search(r"\.byte-unit\s*\{[^}]*white-space\s*:\s*nowrap\b", nc, flags=re.S):
        errs.append(".byte-unit must declare white-space: nowrap")
    if not re.search(r"\.metrics-grid\s+\.metric-cell:nth-child\(3\)\s*\{[^}]*grid-column\s*:\s*1\s*/\s*-1\b", nc, flags=re.S):
        errs.append(".metrics-grid .metric-cell:nth-child(3) must span grid-column: 1 / -1")
    if not re.search(r"\.step-tablist\s*\{[^}]*padding-block\s*:\s*(?:var\(--gy-space-2\)|[678]px)(?=\s|;|\}|$)", nc, flags=re.S):
        errs.append(".step-tablist narrow rule must set padding-block to 6-8px (var(--gy-space-2))")
    return errs


def check_portal_polish_ts(ts_text: str) -> list[str]:
    nc = strip_js_comments(ts_text)
    errs: list[str] = []
    if "partCleaned &&" not in nc or "remainingPartFiles === 0" not in nc:
        errs.append("abort cleanup copy must branch on partCleaned && remainingPartFiles === 0")
    if 'document.addEventListener("keydown"' not in nc or 'document.removeEventListener("keydown"' not in nc:
        errs.append("alertdialog focus trap must attach/detach keydown listener on document")
    if 'dialog.addEventListener("keydown"' in nc:
        errs.append("alertdialog keydown listener must not be attached only on dialog node")
    if "fp-oob-check" not in nc:
        errs.append("Step 1 must render explicit out-of-band fingerprint checkbox #fp-oob-check")
    if "resp.status === 423" not in nc:
        errs.append("submitPin must explicitly recognize HTTP 423 Locked")
    return errs


# ---------------------------------------------------------------------------
# Pure stdlib PNG Decoder & Non-Blank Smoke Check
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
        return {"status": "Fail", "width": width, "height": height, "error": "PNG smaller than desktop smoke size"}
    exact: dict[tuple[int, int, int], int] = {}
    buckets: set[tuple[int, int, int]] = set()
    transparent = 0
    total = 0
    for y in range(60, min(height, 760), 8):
        row = rows[y]
        for x in range(40, min(width, 1240), 8):
            idx = x * bpp
            if bpp == 4:
                a = row[idx + 3]
                if a == 0:
                    transparent += 1
                    rgb = (255, 255, 255)
                else:
                    rgb = (row[idx], row[idx + 1], row[idx + 2])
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
    profile = tempfile.TemporaryDirectory(dir=str(out_dir), prefix="portal-qa-chrome-")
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
    profile = tempfile.TemporaryDirectory(dir=str(out_dir), prefix="portal-qa-ff-")
    shot = out_dir / "screenshots/portal-firefox-smoke.png"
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
# Self-Test Suite (Pure Unit Tests — Zero Browser Required)
# ---------------------------------------------------------------------------


def run_self_test(root: Path) -> dict[str, Any]:
    cases: list[dict[str, Any]] = []

    def check(name: str, ok: bool, detail: str = "") -> None:
        cases.append({"name": name, "status": "Pass" if ok else "Fail", "detail": detail})

    # 1. Path traversal defense
    s_ok, p_ok, _ = resolve_preview_asset(root, "/kit/pin_input.js")
    check("path_allow_kit_whitelisted", s_ok == 200 and p_ok is not None, f"status={s_ok}")
    s_tok, p_tok, _ = resolve_preview_asset(root, "/design/tokens.css")
    check("path_allow_tokens_css", s_tok == 200 and p_tok is not None, f"status={s_tok}")
    for bad in (
        "/kit/../README.md",
        "/kit/%2e%2e/README.md",
        "/kit/%252e%252e/README.md",
        "/kit/evil.js",
        "/kit/pin_input.js\\..\\x",
        "/dist/../src/portal.ts",
        "/design/tokens.json",
    ):
        st, _p, _c = resolve_preview_asset(root, bad)
        check(f"path_reject:{bad}", st in (403, 404), f"status={st}")

    # 2. Host/Origin/Fetch-Site
    check("host_allow_loopback", is_allowed_host("127.0.0.1:8123", 8123))
    check("host_reject_evil", not is_allowed_host("evil.example:8123", 8123))
    check("origin_allow_same", is_allowed_origin("http://127.0.0.1:8123", 8123, require_present=True))
    check("origin_reject_cross", not is_allowed_origin("https://evil.example", 8123))
    check("fetch_site_reject_cross", not is_allowed_fetch_site("cross-site"))

    # 3. PIN 5-failures -> 60s lock (423 Locked, never 429) + rotate preserves lock + advance unlocks
    with tempfile.TemporaryDirectory(prefix="gy-selftest-pin-") as td:
        be = MockPortalBackend(Path(td), initial_pin="135790")
        statuses = []
        for _ in range(5):
            st, body = be.verify_pin("000000")
            statuses.append((st, body.get("locked")))
        check(
            "pin_5_wrong_locks_60s",
            statuses[:4] == [(401, False)] * 4 and statuses[4] == (423, True) and all(s != 429 for s, _ in statuses),
            str(statuses),
        )
        rot = be.rotate_pin()
        check("pin_rotate_preserves_lock", rot["locked"] is True, str(rot))
        st_during, _ = be.verify_pin(rot["mockPin"])
        check("pin_locked_rejects_even_valid_pin", st_during == 423, f"status={st_during}")
        be.advance_clock_ms(60_500)
        st_after, body_after = be.verify_pin(rot["mockPin"])
        check("pin_unlocks_after_60s", st_after == 200 and body_after.get("ok") is True, f"status={st_after}")
    check(
        "pin_reject_matcher_423_only",
        is_expected_pin_reject_status(401)
        and is_expected_pin_reject_status(423)
        and not is_expected_pin_reject_status(429)
        and not is_expected_pin_reject_status(500),
    )

    # 4. Upload chunk + abort cleans .part and leaves 0 remaining
    with tempfile.TemporaryDirectory(prefix="gy-selftest-up-") as td:
        up_dir = Path(td)
        be = MockPortalBackend(up_dir, initial_pin="246810")
        _, auth = be.verify_pin("246810")
        tok = auth["sessionToken"]
        chunk = base64.b64encode(b"x" * 1024).decode("ascii")
        st1, r1 = be.handle_upload_chunk(
            {"uploadId": "u-test-1", "fileName": "../../evil.bin", "chunkIndex": 0, "totalChunks": 2, "totalBytes": 2048, "dataBase64": chunk},
            tok,
        )
        check("upload_chunk_creates_part", st1 == 200 and r1.get("partFileExists") is True and be.remaining_part_files() == 1, str(r1))
        st_bad_id, _ = be.handle_upload_chunk(
            {"uploadId": "../escape", "fileName": "a.bin", "chunkIndex": 0, "totalChunks": 1, "totalBytes": 10, "dataBase64": chunk},
            tok,
        )
        check("upload_rejects_traversal_id", st_bad_id == 400, f"status={st_bad_id}")
        st_ab, r_ab = be.handle_upload_abort({"uploadId": "u-test-1"}, tok)
        check(
            "upload_abort_cleans_part",
            st_ab == 200 and r_ab.get("aborted") is True and r_ab.get("partCleaned") is True and r_ab.get("remainingPartFiles") == 0 and r_ab.get("bytesWritten") == 1024,
            str(r_ab),
        )

    # 5. RFC 6455 accept key & masked frame decode (short + 16-bit extended)
    rfc_accept = compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ==")
    check("ws_rfc6455_accept_vector", rfc_accept == "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=", rfc_accept)
    short_frame = encode_ws_frame(0x1, b"hello", masked=True)
    fin, op, masked, payload, consumed = decode_ws_frame_bytes(short_frame)
    check("ws_decode_short_masked", fin and op == 1 and masked and payload == b"hello" and consumed == len(short_frame))
    big_msg = b"A" * 300
    ext_frame = encode_ws_frame(0x1, big_msg, masked=True)
    fin2, op2, masked2, payload2, consumed2 = decode_ws_frame_bytes(ext_frame)
    check("ws_decode_ext16_masked", fin2 and op2 == 1 and masked2 and payload2 == big_msg and consumed2 == len(ext_frame))

    # 6. Zero-external-URL scanner positive & negative cases
    e_ok, ex_ok = scan_file_for_urls('<svg xmlns="http://www.w3.org/2000/svg"></svg>', "ok.html", ".html")
    check("url_scan_allows_svg_ns", len(e_ok) == 0 and len(ex_ok) == 1)
    for label, sample, ext in (
        ("http_ext", '<script src="https://cdn.example.com/a.js"></script>', ".html"),
        ("proto_rel", '@import url("//cdn.example.com/a.css");', ".css"),
        ("spoof_svg_ns", 'const x = "http://www.w3.org/2000/svg/evil";', ".ts"),
    ):
        errs, _ = scan_file_for_urls(sample, f"{label}{ext}", ext)
        check(f"url_scan_rejects:{label}", len(errs) >= 1, str(errs))

    # 7. scaleX <-> aria-valuenow validator positive & negative cases
    ok_pb, d_pb = validate_progressbar_record({"ariaValueNow": 50, "scaleX": 0.5, "inlineWidth": "", "inlineHeight": "", "transitionProperty": "none"})
    check("progress_accepts_exact_scaleX", ok_pb, d_pb)
    bad_drift, d_drift = validate_progressbar_record({"ariaValueNow": 50, "scaleX": 0.62, "inlineWidth": "", "inlineHeight": "", "transitionProperty": "none"})
    check("progress_rejects_drift", not bad_drift, d_drift)
    bad_w, d_w = validate_progressbar_record({"ariaValueNow": 50, "scaleX": 0.5, "inlineWidth": "50%", "inlineHeight": "", "transitionProperty": "none"})
    check("progress_rejects_inline_width", not bad_w, d_w)
    bad_tr, d_tr = validate_progressbar_record({"ariaValueNow": 50, "scaleX": 0.5, "inlineWidth": "", "inlineHeight": "", "transitionProperty": "width", "transitionDuration": "150ms"})
    check("progress_rejects_width_transition", not bad_tr, d_tr)
    ok_zero_all, d_za = validate_progressbar_record({"ariaValueNow": 50, "scaleX": 0.5, "inlineWidth": "", "inlineHeight": "", "transitionProperty": "all", "transitionDuration": "0s"})
    check("progress_accepts_zero_duration_default", ok_zero_all, d_za)

    # 8. CSS static rule scanner positive & negative cases
    good_css = ':root[data-reduced-motion="true"]{} @media (prefers-reduced-motion: reduce){} html{scroll-padding-top:64px;} .a{transition: transform 150ms ease, opacity 120ms linear;} @keyframes k{from{opacity:0;}to{opacity:1;}}'
    check("css_scan_accepts_valid", len(scan_css_rules(good_css, "good.css")) == 0)
    bad_css = ':root[data-reduced-motion="true"]{} @media (prefers-reduced-motion: reduce){} html{scroll-padding-top:64px;} .a{transition: all 150ms ease; color: #fff;} @keyframes k{from{height:0;}to{height:10px;}}'
    bad_errs = scan_css_rules(bad_css, "bad.css")
    check("css_scan_rejects_violations", len(bad_errs) >= 3, str(bad_errs))

    # 9. Abort cleanup branch (requires partCleaned && remainingPartFiles === 0)
    check("abort_cleanup_true_zero_is_clean", classify_abort_cleanup(True, 0))
    check("abort_cleanup_true_nonzero_not_clean", not classify_abort_cleanup(True, 1))
    check("abort_cleanup_false_zero_not_clean", not classify_abort_cleanup(False, 0))
    check("abort_cleanup_false_nonzero_not_clean", not classify_abort_cleanup(False, 2))

    # 10. Toast dedup & overlap validators
    check("toast_dedup_accepts_distinct", not has_duplicate_toasts([{"tone": "info", "message": "a"}, {"tone": "success", "message": "a"}]))
    check("toast_dedup_rejects_duplicate", has_duplicate_toasts([{"tone": "success", "message": "dup"}, {"tone": "success", "message": "dup"}]))
    ok_ov, d_ov = check_toast_rects_no_overlap(
        [{"left": 12, "right": 378, "top": 780, "bottom": 820}],
        [{"left": 12, "right": 378, "top": 420, "bottom": 500}],
    )
    check("toast_overlap_accepts_clear", ok_ov, d_ov)
    bad_ov, d_bov = check_toast_rects_no_overlap(
        [{"left": 12, "right": 378, "top": 470, "bottom": 520}],
        [{"left": 12, "right": 378, "top": 420, "bottom": 500}],
    )
    check("toast_overlap_rejects_hit", not bad_ov, d_bov)

    # 11. Countdown ring 's' unit validator
    check("countdown_label_accepts_23s", validate_countdown_ring_label("23s", 23)[0])
    check("countdown_label_rejects_missing_unit", not validate_countdown_ring_label("23", 23)[0])
    check("countdown_label_rejects_mismatch", not validate_countdown_ring_label("22s", 23)[0])

    # 12. 390px 2+1 metrics grid validator
    ok_m21, d_m21 = validate_metrics_grid_2_plus_1(
        [
            {"left": 0, "right": 146, "top": 0, "bottom": 60, "width": 146},
            {"left": 154, "right": 300, "top": 0, "bottom": 60, "width": 146},
            {"left": 0, "right": 300, "top": 68, "bottom": 128, "width": 300},
        ],
        300.0,
    )
    check("metrics_2plus1_accepts_valid", ok_m21, d_m21)
    bad_m21_hole, d_mh = validate_metrics_grid_2_plus_1(
        [
            {"left": 0, "right": 146, "top": 0, "bottom": 60, "width": 146},
            {"left": 154, "right": 300, "top": 0, "bottom": 60, "width": 146},
            {"left": 0, "right": 146, "top": 68, "bottom": 128, "width": 146},
        ],
        300.0,
    )
    check("metrics_2plus1_rejects_orphan_half_cell", not bad_m21_hole, d_mh)
    bad_m21_row, d_mr = validate_metrics_grid_2_plus_1(
        [
            {"left": 0, "right": 95, "top": 0, "bottom": 60, "width": 95},
            {"left": 103, "right": 198, "top": 0, "bottom": 60, "width": 95},
            {"left": 206, "right": 300, "top": 0, "bottom": 60, "width": 94},
        ],
        300.0,
    )
    check("metrics_2plus1_rejects_single_row", not bad_m21_row, d_mr)

    # 13. Polish CSS & TS contract scanners positive/negative
    good_polish_css = "body { overflow-x: clip; } .byte-unit { white-space: nowrap; } .metrics-grid .metric-cell:nth-child(3) { grid-column: 1 / -1; } @media (max-width: 600px) { .step-tablist { padding-block: var(--gy-space-2); } }"
    check("polish_css_accepts_valid", len(check_portal_polish_css(good_polish_css)) == 0)
    bad_polish_css = "body { overflow-x: hidden; } .byte-unit { white-space: normal; }"
    check("polish_css_rejects_hidden_and_missing", len(check_portal_polish_css(bad_polish_css)) >= 4)
    good_polish_ts = 'const ok = a.partCleaned && a.remainingPartFiles === 0; document.addEventListener("keydown", fn); document.removeEventListener("keydown", fn); const id = "fp-oob-check"; if (resp.status === 423) {}'
    check("polish_ts_accepts_valid", len(check_portal_polish_ts(good_polish_ts)) == 0)
    bad_polish_ts = 'dialog.addEventListener("keydown", fn); const old = 429;'
    check("polish_ts_rejects_dialog_trap_and_missing", len(check_portal_polish_ts(bad_polish_ts)) >= 4)

    passed = all(c["status"] == "Pass" for c in cases)
    return {
        "suite": "web-portal-ui-preview-self-test",
        "status": "Pass" if passed else "Fail",
        "totalCases": len(cases),
        "failedCount": sum(1 for c in cases if c["status"] != "Pass"),
        "cases": cases,
    }


# ---------------------------------------------------------------------------
# Full Static + Live Security + Chrome CDP + Firefox Smoke Verification
# ---------------------------------------------------------------------------


def run_static_checks(root: Path) -> dict[str, Any]:
    preview_dir = root / "docs/phase0/workspace/prototypes/web-portal-ui-preview"
    url_errors: list[str] = []
    exemptions: list[str] = []
    ts_errors: list[str] = []
    css_errors: list[str] = []

    for p in sorted(preview_dir.rglob("*")):
        if not p.is_file() or "node_modules" in p.parts:
            continue
        rel = str(p.relative_to(root))
        ext = p.suffix.lower()
        content = p.read_text(encoding="utf-8", errors="replace")
        if ext in URL_SCAN_EXTS:
            e, ex = scan_file_for_urls(content, rel, ext)
            url_errors.extend(e)
            exemptions.extend(ex)
        if ext == ".ts":
            ts_errors.extend(scan_ts_source(content, rel))
            if rel.endswith("src/portal.ts"):
                ts_errors.extend(f"{rel}: {err}" for err in check_portal_polish_ts(content))
        if ext == ".css":
            css_errors.extend(scan_css_rules(content, rel))
            if rel.endswith("styles.css"):
                css_errors.extend(f"{rel}: {err}" for err in check_portal_polish_css(content))

    errors = url_errors + ts_errors + css_errors
    return {
        "status": "Pass" if not errors else "Fail",
        "exemptions": exemptions,
        "urlErrors": url_errors,
        "tsErrors": ts_errors,
        "cssErrors": css_errors,
    }


def run_live_http_security_probes(server: PortalPreviewServer) -> dict[str, Any]:
    def raw_request(method: str, path: str, headers: dict[str, str]) -> int:
        with socket.create_connection(("127.0.0.1", server.port), timeout=5) as sock:
            hdrs = "".join(f"{k}: {v}\r\n" for k, v in headers.items())
            sock.sendall(f"{method} {path} HTTP/1.1\r\n{hdrs}Connection: close\r\n\r\n".encode("ascii"))
            data = sock.recv(512).decode("latin-1", errors="replace")
        m = re.match(r"HTTP/1\.[01]\s+(\d{3})", data)
        return int(m.group(1)) if m else 0

    probes = {
        "traversal_kit": raw_request("GET", "/kit/..%2f..%2fREADME.md", {"Host": f"127.0.0.1:{server.port}"}),
        "unwhitelisted_kit": raw_request("GET", "/kit/evil.js", {"Host": f"127.0.0.1:{server.port}"}),
        "bad_host": raw_request("GET", "/api/mock/meta", {"Host": "evil.example:9999"}),
        "bad_origin_post": raw_request(
            "POST",
            "/api/pin/verify",
            {"Host": f"127.0.0.1:{server.port}", "Origin": "https://evil.example", "Content-Length": "0"},
        ),
        "cross_site_api_meta": raw_request(
            "GET",
            "/api/mock/meta",
            {"Host": f"127.0.0.1:{server.port}", "Sec-Fetch-Site": "cross-site"},
        ),
        "cross_site_top_nav_allowed": raw_request(
            "GET",
            "/",
            {"Host": f"127.0.0.1:{server.port}", "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate"},
        ),
        "cross_site_ws": raw_request(
            "GET",
            "/ws/echo",
            {
                "Host": f"127.0.0.1:{server.port}",
                "Origin": "https://evil.example",
                "Upgrade": "websocket",
                "Connection": "Upgrade",
                "Sec-WebSocket-Version": "13",
                "Sec-WebSocket-Key": base64.b64encode(b"0123456789abcdef").decode("ascii"),
            },
        ),
    }
    ok = (
        probes["traversal_kit"] in (403, 404)
        and probes["unwhitelisted_kit"] == 403
        and probes["bad_host"] == 403
        and probes["bad_origin_post"] == 403
        and probes["cross_site_api_meta"] == 403
        and probes["cross_site_top_nav_allowed"] == 200
        and probes["cross_site_ws"] == 403
    )
    return {"status": "Pass" if ok else "Fail", "statuses": probes}


def wait_for_selector(cdp: CDPClient, selector: str, timeout: float = 8.0) -> None:
    wait_for(
        lambda: cdp.evaluate(f"Boolean(document.querySelector({json.dumps(selector)}))"),
        timeout,
        f"selector {selector}",
    )


def check_overflow_and_touch(cdp: CDPClient, label: str, *, check_touch: bool) -> dict[str, Any]:
    info = cdp.evaluate(
        """(() => {
            const doc = document.documentElement;
            const overflow = { scrollWidth: doc.scrollWidth, clientWidth: doc.clientWidth };
            const smallTargets = [];
            if (%s) {
                const els = document.querySelectorAll('button, [role="tab"], input.pin-cell, label.file-picker-label');
                for (const el of els) {
                    if (!(el instanceof HTMLElement)) continue;
                    const st = getComputedStyle(el);
                    if (st.display === 'none' || st.visibility === 'hidden') continue;
                    const r = el.getBoundingClientRect();
                    if (r.width === 0 && r.height === 0) continue;
                    if (r.width < 43.5 || r.height < 43.5) {
                        smallTargets.push({ id: el.id, cls: el.className, text: (el.textContent || '').trim().slice(0, 24), w: Math.round(r.width * 10) / 10, h: Math.round(r.height * 10) / 10 });
                    }
                }
            }
            return { overflow, smallTargets };
        })()"""
        % ("true" if check_touch else "false")
    )
    ov = info["overflow"]
    if ov["scrollWidth"] > ov["clientWidth"]:
        raise CheckFailure(f"{label}: horizontal overflow {ov}")
    if check_touch and info["smallTargets"]:
        raise CheckFailure(f"{label}: mobile touch targets <44px: {info['smallTargets']}")
    return info


def run_chrome_e2e(server: PortalPreviewServer, out_dir: Path, chrome_bin: Path) -> dict[str, Any]:
    shots_dir = out_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    proc, profile, cdp, version = start_chrome(chrome_bin, out_dir, server.origin)
    metrics: dict[str, Any] = {"chromeVersion": version, "screenshots": {}}
    try:
        cdp.call("Page.enable")
        cdp.call("Runtime.enable")
        cdp.call("Network.enable")
        cdp.call("Log.enable")
        cdp.call("Network.setCacheDisabled", {"cacheDisabled": True})

        # ---- Phase A: Mobile 390x844 ----
        cdp.set_viewport(390, 844, mobile=True)
        cdp.call("Page.navigate", {"url": server.origin + "/"})
        wait_for_selector(cdp, '[data-fingerprint-raw]')
        wait_for(
            lambda: cdp.evaluate("Boolean(document.querySelector('[data-trust-state]'))"),
            8.0,
            "initial render",
        )
        time.sleep(0.2)

        # 1. Full 64-hex fingerprint zero truncation & no overflow:hidden
        fp_info = cdp.evaluate(
            """(() => {
                const m = document.querySelector('[data-fingerprint-raw]');
                if (!m) return null;
                const raw = m.getAttribute('data-fingerprint-raw') || '';
                const rows = Array.from(m.querySelectorAll('.fp-row')).length;
                const groups = Array.from(m.querySelectorAll('.fp-group'));
                const joined = groups.map(g => (g.textContent || '').replace(/[^0-9a-f]/gi, '')).join('');
                const badOv = [];
                for (const node of [m, ...m.querySelectorAll('.fp-row, .fp-group')]) {
                    const cs = getComputedStyle(node);
                    if (cs.overflow === 'hidden' || cs.overflowX === 'hidden' || cs.textOverflow === 'ellipsis') {
                        badOv.push({ cls: node.className, overflow: cs.overflow, textOverflow: cs.textOverflow });
                    }
                }
                return { raw, rows, groupCount: groups.length, joined, badOv };
            })()"""
        )
        if not fp_info or not re.fullmatch(r"[0-9a-f]{64}", fp_info["raw"]):
            raise CheckFailure(f"invalid fingerprint raw: {fp_info}")
        if fp_info["rows"] != 4 or fp_info["groupCount"] != 16 or fp_info["joined"] != fp_info["raw"]:
            raise CheckFailure(f"fingerprint 4x4 mismatch: {fp_info}")
        if fp_info["badOv"]:
            raise CheckFailure(f"fingerprint overflow/ellipsis violation: {fp_info['badOv']}")
        metrics["fingerprintCheck"] = fp_info
        metrics["mobileStep1Overflow"] = check_overflow_and_touch(cdp, "mobile-step1", check_touch=True)

        # 2. Check reduced-motion preserves --gy-dur-countdown: 60000ms
        cd_dur = cdp.evaluate(
            """(() => {
                document.documentElement.setAttribute('data-reduced-motion', 'true');
                const val = getComputedStyle(document.documentElement).getPropertyValue('--gy-dur-countdown').trim();
                document.documentElement.setAttribute('data-reduced-motion', 'false');
                return val;
            })()"""
        )
        if cd_dur != "60000ms":
            raise CheckFailure(f"reduced-motion altered --gy-dur-countdown: {cd_dur!r}")
        metrics["reducedMotionCountdownDur"] = cd_dur

        # 2.5 Check body overflow-x: clip, narrow nav padding-block 6-8px, toast dedup, and Step 1 OOB checkbox gate
        mobile_polish = cdp.evaluate(
            """(() => {
                const bodyOvX = getComputedStyle(document.body).overflowX;
                const tablist = document.querySelector('.step-tablist');
                const tcs = tablist ? getComputedStyle(tablist) : null;
                const oob = document.getElementById('fp-oob-check');
                const confirmBtn = document.getElementById('fp-confirm-btn');
                return {
                    bodyOvX,
                    navPadTop: tcs ? parseFloat(tcs.paddingTop) : -1,
                    navPadBottom: tcs ? parseFloat(tcs.paddingBottom) : -1,
                    oobChecked: Boolean(oob?.checked),
                    confirmDisabled: Boolean(confirmBtn?.disabled),
                    confirmAriaDisabled: confirmBtn?.getAttribute('aria-disabled') || '',
                };
            })()"""
        )
        if mobile_polish["bodyOvX"] != "clip":
            raise CheckFailure(f"body overflow-x must be clip, got {mobile_polish['bodyOvX']!r}")
        if not (6.0 <= mobile_polish["navPadTop"] <= 8.0 and 6.0 <= mobile_polish["navPadBottom"] <= 8.0):
            raise CheckFailure(f"mobile nav padding-block out of 6-8px range: {mobile_polish}")
        if mobile_polish["oobChecked"] or not mobile_polish["confirmDisabled"] or mobile_polish["confirmAriaDisabled"] != "true":
            raise CheckFailure(f"Step 1 OOB gate must block confirm before check: {mobile_polish}")
        metrics["mobilePolish"] = mobile_polish

        # Toast deduplication: clicking copy twice quickly keeps only 1 identical toast
        toast_dup_check = cdp.evaluate(
            """(() => {
                const copyBtn = document.querySelector('button[aria-label="复制 64 位完整 SHA-256 指纹"]');
                copyBtn.click();
                copyBtn.click();
                return Array.from(document.querySelectorAll('#toast-region .toast-item')).map(n => ({
                    tone: n.className,
                    message: (n.textContent || '').trim(),
                }));
            })()"""
        )
        if len(toast_dup_check) != 1 or has_duplicate_toasts(toast_dup_check):
            raise CheckFailure(f"toast deduplication failed: {toast_dup_check}")
        metrics["toastDedupCheck"] = toast_dup_check

        # Verify Step 2 unlock button is gated while Step 1 fingerprint is unconfirmed
        cdp.evaluate("document.getElementById('tab-pin').click()")
        wait_for_selector(cdp, "#panel-pin")
        gate_check = cdp.evaluate(
            """(() => ({
                submitDisabled: Boolean(document.getElementById('pin-submit-btn')?.disabled),
                gateNotice: Boolean(document.querySelector('[data-pin-fp-gate="blocked"]')),
            }))()"""
        )
        if not gate_check["submitDisabled"] or not gate_check["gateNotice"]:
            raise CheckFailure(f"Step 2 must block PIN submit before Step 1 OOB check: {gate_check}")
        metrics["pinPreConfirmGate"] = gate_check

        # Go back to Step 1, test mismatch demo keeps OOB checkbox disabled & unchecked, then confirm OOB checkbox -> Step 2
        cdp.evaluate("document.getElementById('tab-fingerprint').click()")
        wait_for_selector(cdp, "#fp-oob-check")
        mismatch_gate = cdp.evaluate(
            """(() => {
                const btn = Array.from(document.querySelectorAll('#panel-fingerprint button')).find(b => (b.textContent || '').includes('预览错配对比'));
                btn.click();
                const oob = document.getElementById('fp-oob-check');
                const confirmBtn = document.getElementById('fp-confirm-btn');
                const state = { oobDisabled: Boolean(oob?.disabled), oobChecked: Boolean(oob?.checked), confirmDisabled: Boolean(confirmBtn?.disabled) };
                btn.click();
                return state;
            })()"""
        )
        if not mismatch_gate["oobDisabled"] or mismatch_gate["oobChecked"] or not mismatch_gate["confirmDisabled"]:
            raise CheckFailure(f"mismatch demo must lock OOB checkbox and confirm: {mismatch_gate}")
        cdp.evaluate("document.getElementById('fp-oob-check').click()")
        wait_for(lambda: cdp.evaluate("!document.getElementById('fp-confirm-btn')?.disabled"), 4.0, "fp confirm enabled after OOB check")
        cdp.evaluate("document.getElementById('fp-confirm-btn').click()")
        wait_for_selector(cdp, "#panel-pin")
        wait_for(lambda: cdp.evaluate("(document.querySelector('[data-mock-pin]')?.getAttribute('data-mock-pin') || '').length === 6"), 8.0, "mock pin fetched")
        # Verify toast cleared on step switch
        toast_after_switch = cdp.evaluate("document.querySelectorAll('#toast-region .toast-item').length")
        if toast_after_switch != 0:
            raise CheckFailure(f"toast not cleared on step switch: count={toast_after_switch}")

        metrics["mobileStep2Overflow"] = check_overflow_and_touch(cdp, "mobile-step2", check_touch=True)
        metrics["screenshots"]["portal-mobile-pin.png"] = cdp.screenshot(shots_dir / "portal-mobile-pin.png")

        # Test paste cleaning "482-910" + Backspace jump back
        paste_res = cdp.evaluate(
            """(() => {
                const c0 = document.getElementById('pin-cell-0');
                c0.focus();
                const dt = new DataTransfer();
                dt.setData('text/plain', '482-910');
                c0.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
                return Array.from({ length: 6 }, (_, i) => document.getElementById('pin-cell-' + i).value).join('');
            })()"""
        )
        if paste_res != "482910":
            raise CheckFailure(f"PIN paste cleaning failed: got {paste_res!r}")

        # Trigger 5 wrong PINs -> 60s lock (HTTP 423 Locked, never 429)
        cdp.expected_pin_reject_statuses.clear()
        cdp.allow_expected_pin_reject = True
        mock_pin = cdp.evaluate("document.querySelector('[data-mock-pin]')?.getAttribute('data-mock-pin') || ''")
        wrong_pin = "000000" if mock_pin != "000000" else "999999"
        for attempt in range(5):
            cdp.evaluate(
                """((pin) => {
                    const c0 = document.getElementById('pin-cell-0');
                    const dt = new DataTransfer();
                    dt.setData('text/plain', pin);
                    c0.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
                    document.getElementById('pin-submit-btn').click();
                })(%s)"""
                % json.dumps(wrong_pin)
            )
            if attempt < 4:
                wait_for(lambda a=attempt: cdp.evaluate(f"(document.querySelector('.status-line')?.textContent || '').includes('还可以尝试 {4 - a}')"), 5.0, f"wrong attempt {attempt+1}")
            else:
                wait_for(lambda: cdp.evaluate("Boolean(document.querySelector('[data-pin-locked=\"true\"]'))"), 5.0, "PIN locked after 5 fails")
        cdp.allow_expected_pin_reject = False
        if cdp.expected_pin_reject_statuses != [401, 401, 401, 401, 423]:
            raise CheckFailure(f"expected [401,401,401,401,423] for 5 wrong PINs, got {cdp.expected_pin_reject_statuses}")
        metrics["pinLockHttpStatuses"] = list(cdp.expected_pin_reject_statuses)

        # Reload page and verify lockout CANNOT be bypassed!
        cdp.call("Page.reload", {"ignoreCache": True})
        wait_for_selector(cdp, "#tab-pin")
        cdp.evaluate("document.getElementById('tab-pin').click()")
        wait_for_selector(cdp, '[data-pin-locked="true"]')
        lock_reload = cdp.evaluate(
            """(() => {
                const secEl = document.querySelector('[data-pin-countdown-sec]');
                const ringEl = document.querySelector('[data-pin-countdown-ring]');
                const sec = Number(secEl?.getAttribute('data-seconds'));
                const label = (secEl?.textContent || '').trim();
                const ringRole = ringEl?.getAttribute('role') || '';
                const ringAria = ringEl?.getAttribute('aria-label') || '';
                const disabledCount = Array.from({ length: 6 }, (_, i) => document.getElementById('pin-cell-' + i)?.disabled).filter(Boolean).length;
                return { sec, label, ringRole, ringAria, disabledCount };
            })()"""
        )
        ok_cd1, d_cd1 = validate_countdown_ring_label(lock_reload["label"], lock_reload["sec"])
        if (
            lock_reload["disabledCount"] != 6
            or not (0 < lock_reload["sec"] <= 60)
            or not ok_cd1
            or lock_reload["ringRole"] != "timer"
            or f"{lock_reload['sec']} 秒" not in lock_reload["ringAria"]
        ):
            raise CheckFailure(f"reload bypassed PIN lock or bad countdown ring label: {lock_reload} ({d_cd1})")
        metrics["pinLockAfterReload"] = lock_reload
        metrics["screenshots"]["portal-mobile-locked.png"] = cdp.screenshot(shots_dir / "portal-mobile-locked.png")

        # Verify latter-half countdown ring (advance backend clock 36s + reload)
        server.backend.advance_clock_ms(36_000)
        cdp.call("Page.reload", {"ignoreCache": True})
        wait_for_selector(cdp, "#tab-pin")
        cdp.evaluate("document.getElementById('tab-pin').click()")
        wait_for_selector(cdp, '[data-pin-locked="true"]')
        wait_for(
            lambda: cdp.evaluate("Number(document.querySelector('[data-pin-countdown-sec]')?.getAttribute('data-seconds') || '99') <= 30"),
            5.0,
            "server sync updates late countdown ring <=30s",
        )
        late_ring = cdp.evaluate(
            """(() => {
                const secEl = document.querySelector('[data-pin-countdown-sec]');
                const ringEl = document.querySelector('[data-pin-countdown-ring]');
                const sec = Number(secEl?.getAttribute('data-seconds'));
                const label = (secEl?.textContent || '').trim();
                const ringAria = ringEl?.getAttribute('aria-label') || '';
                const rArc = document.querySelector("[data-ring-arc='right']");
                const lArc = document.querySelector("[data-ring-arc='left']");
                const rOp = rArc ? Number(getComputedStyle(rArc).opacity) : -1;
                const lOp = lArc ? Number(getComputedStyle(lArc).opacity) : -1;
                const m = (lArc?.style.transform || '').match(/rotate\\(([0-9.]+)deg\\)/);
                const lDeg = m ? Number(m[1]) : -1;
                return { sec, label, ringAria, rOp, lOp, lDeg, sweepDeg: 180 + lDeg };
            })()"""
        )
        ok_cd2, d_cd2 = validate_countdown_ring_label(late_ring["label"], late_ring["sec"])
        if (
            not (0 < late_ring["sec"] <= 30)
            or not ok_cd2
            or f"{late_ring['sec']} 秒" not in late_ring["ringAria"]
            or late_ring["rOp"] > 0.05
            or late_ring["lOp"] <= 0.5
            or not (180 < late_ring["sweepDeg"] < 359)
        ):
            raise CheckFailure(f"late countdown ring invalid: {late_ring} ({d_cd2})")
        metrics["pinLockLateRing"] = late_ring

        # Advance past lock expiry (another 30s) + reload -> confirm Step 1 OOB gate again -> unlock with fresh mock PIN
        server.backend.advance_clock_ms(30_000)
        cdp.call("Page.reload", {"ignoreCache": True})
        wait_for_selector(cdp, "#tab-pin")
        cdp.evaluate("document.getElementById('tab-pin').click()")
        wait_for(lambda: cdp.evaluate("Boolean(document.getElementById('pin-cell-0') && !document.getElementById('pin-cell-0').disabled)"), 6.0, "PIN unlocked after 60s")
        if not cdp.evaluate("Boolean(document.getElementById('pin-submit-btn')?.disabled)"):
            raise CheckFailure("after reload, PIN submit must stay disabled until Step 1 OOB checkbox is confirmed")
        cdp.evaluate("document.getElementById('tab-fingerprint').click()")
        wait_for_selector(cdp, "#fp-oob-check")
        cdp.evaluate("document.getElementById('fp-oob-check').click(); document.getElementById('fp-confirm-btn').click();")
        wait_for_selector(cdp, "#panel-pin")
        wait_for(lambda: cdp.evaluate("(document.querySelector('[data-mock-pin]')?.getAttribute('data-mock-pin') || '').length === 6"), 6.0, "fresh mock pin fetched")
        fresh_pin = cdp.evaluate("document.querySelector('[data-mock-pin]')?.getAttribute('data-mock-pin') || ''")
        cdp.evaluate(
            """((pin) => {
                const c0 = document.getElementById('pin-cell-0');
                const dt = new DataTransfer();
                dt.setData('text/plain', pin);
                c0.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
                document.getElementById('pin-submit-btn').click();
            })(%s)"""
            % json.dumps(fresh_pin)
        )
        wait_for(lambda: cdp.evaluate("document.querySelector('[data-pin-state]')?.getAttribute('data-pin-state') === 'verified'"), 6.0, "PIN verified")

        # 3. Step 3: 2+1 metrics grid, KiB nowrap, chunk upload mid-flight scaleX check + abort cleanup
        cdp.evaluate("document.getElementById('tab-upload').click()")
        wait_for_selector(cdp, "#btn-start-upload")
        metrics["mobileStep3Overflow"] = check_overflow_and_touch(cdp, "mobile-step3", check_touch=True)
        m21_info = cdp.evaluate(
            """(() => {
                const grid = document.querySelector('.metrics-grid');
                const gRect = grid.getBoundingClientRect();
                const cells = Array.from(grid.querySelectorAll('.metric-cell')).map(el => {
                    const r = el.getBoundingClientRect();
                    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width };
                });
                const units = Array.from(document.querySelectorAll('.byte-unit')).map(el => ({
                    text: (el.textContent || '').trim(),
                    whiteSpace: getComputedStyle(el).whiteSpace,
                    rects: el.getClientRects().length,
                }));
                return { gridWidth: gRect.width, cells, units };
            })()"""
        )
        ok_m21, d_m21 = validate_metrics_grid_2_plus_1(m21_info["cells"], m21_info["gridWidth"])
        if not ok_m21:
            raise CheckFailure(f"mobile 390px metrics grid must be 2+1: {d_m21} ({m21_info['cells']})")
        bad_units = [u for u in m21_info["units"] if u["whiteSpace"] != "nowrap" or u["rects"] != 1]
        if not m21_info["units"] or bad_units:
            raise CheckFailure(f"byte-unit nowrap check failed: {m21_info['units']}")
        metrics["mobileMetricsGrid2Plus1"] = {"detail": d_m21, **m21_info}

        cdp.evaluate("document.getElementById('btn-start-upload').click()")
        toast_on_upload_start = cdp.evaluate("document.querySelectorAll('#toast-region .toast-item').length")
        if toast_on_upload_start != 0:
            raise CheckFailure(f"stale toast not cleared on startUpload: count={toast_on_upload_start}")
        wait_for(
            lambda: cdp.evaluate("Number(document.querySelector('[data-upload-progressbar]')?.getAttribute('aria-valuenow') || '0') >= 20"),
            6.0,
            "upload mid-flight >=20%",
        )
        pb_rec = cdp.evaluate(
            """(() => {
                const bar = document.querySelector('[data-upload-progressbar]');
                const fill = document.querySelector('[data-upload-progress-fill]');
                const rawInline = fill?.style.transform || '';
                const m = rawInline.match(/scaleX\\(([0-9.]+)\\)/);
                const comp = fill ? getComputedStyle(fill).transform : '';
                const mm = comp.match(/matrix\\(([0-9eE.+-]+),/);
                const scaleX = mm ? Number(mm[1]) : (m ? Number(m[1]) : -1);
                return {
                    ariaValueNow: Number(bar?.getAttribute('aria-valuenow')),
                    inlineScaleX: m ? Number(m[1]) : null,
                    scaleX,
                    inlineWidth: fill?.style.width || '',
                    inlineHeight: fill?.style.height || '',
                    transitionProperty: fill ? getComputedStyle(fill).transitionProperty : '',
                    transitionDuration: fill ? getComputedStyle(fill).transitionDuration : '',
                };
            })()"""
        )
        pb_ok, pb_detail = validate_progressbar_record(pb_rec)
        if not pb_ok:
            raise CheckFailure(f"mobile upload progressbar invalid: {pb_detail} ({pb_rec})")
        metrics["mobileUploadProgress"] = {**pb_rec, "detail": pb_detail}
        metrics["screenshots"]["portal-mobile-uploading.png"] = cdp.screenshot(shots_dir / "portal-mobile-uploading.png")

        # Abort mid-flight -> verify .part cleaned on BOTH UI and disk, zero toast overlap!
        cdp.evaluate("document.getElementById('btn-abort-upload').click()")
        wait_for_selector(cdp, '[data-abort-cleaned="true"]')
        abort_info = cdp.evaluate(
            """(() => {
                const el = document.querySelector('[data-abort-cleaned]');
                const er = el?.getBoundingClientRect();
                const badgeTxt = (document.querySelector('[data-upload-state]')?.textContent || '').trim();
                const toastNodes = Array.from(document.querySelectorAll('#toast-region .toast-item'));
                const toastRects = toastNodes.map(n => {
                    const r = n.getBoundingClientRect();
                    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
                });
                return {
                    cleaned: el?.getAttribute('data-abort-cleaned'),
                    rawCleaned: el?.getAttribute('data-raw-part-cleaned'),
                    remaining: Number(el?.getAttribute('data-remaining-part-files')),
                    badgeText: badgeTxt,
                    text: (el?.textContent || '').trim(),
                    bannerRect: er ? { left: er.left, right: er.right, top: er.top, bottom: er.bottom } : null,
                    toastCount: toastNodes.length,
                    toastRects,
                };
            })()"""
        )
        disk_parts = server.backend.remaining_part_files()
        ov_ok, ov_detail = check_toast_rects_no_overlap(
            abort_info["toastRects"],
            [abort_info["bannerRect"]] if abort_info["bannerRect"] else [],
        )
        if (
            abort_info["cleaned"] != "true"
            or abort_info["remaining"] != 0
            or disk_parts != 0
            or "已清理" not in abort_info["text"]
            or not ov_ok
        ):
            raise CheckFailure(f"abort cleanup failed: ui={abort_info} diskParts={disk_parts} ov={ov_detail}")
        metrics["uploadAbortCleanup"] = {**abort_info, "diskRemainingParts": disk_parts, "toastOverlapCheck": ov_detail}
        metrics["screenshots"]["portal-mobile-aborted-cleaned.png"] = cdp.screenshot(shots_dir / "portal-mobile-aborted-cleaned.png")

        # Negative runtime abort-branch checks: partCleaned=true&remaining=2 and partCleaned=false&remaining=0 must NOT say 已清理
        neg_abort_cases = cdp.evaluate(
            """(async () => {
                const origFetch = window.fetch.bind(window);
                const runCase = async (mockPayload, expectAttr) => {
                    window.fetch = async (input, init) => {
                        const url = typeof input === 'string' ? input : (input instanceof Request ? input.url : '');
                        if (url.includes('/api/upload/abort')) {
                            return new Response(JSON.stringify(mockPayload), {
                                status: 200,
                                headers: { 'Content-Type': 'application/json' },
                            });
                        }
                        return origFetch(input, init);
                    };
                    document.getElementById('btn-abort-upload').click();
                    for (let i = 0; i < 40; i += 1) {
                        const node = document.querySelector('[data-abort-cleaned]');
                        if (node && node.getAttribute('data-remaining-part-files') === String(mockPayload.remainingPartFiles)
                            && node.getAttribute('data-raw-part-cleaned') === String(mockPayload.partCleaned)) {
                            return {
                                attr: node.getAttribute('data-abort-cleaned'),
                                rawAttr: node.getAttribute('data-raw-part-cleaned'),
                                rem: Number(node.getAttribute('data-remaining-part-files')),
                                badgeText: (document.querySelector('[data-upload-state]')?.textContent || '').trim(),
                                text: (node.textContent || '').trim(),
                                expectAttr,
                            };
                        }
                        await new Promise(r => setTimeout(r, 25));
                    }
                    return null;
                };
                try {
                    const c1 = await runCase({ aborted: true, partCleaned: true, bytesWritten: 65536, remainingPartFiles: 2 }, 'false');
                    const c2 = await runCase({ aborted: true, partCleaned: false, bytesWritten: 65536, remainingPartFiles: 0 }, 'false');
                    return [c1, c2];
                } finally {
                    window.fetch = origFetch;
                }
            })()"""
        )
        for case in neg_abort_cases:
            if (
                not case
                or case["attr"] != "false"
                or case["badgeText"] != "断流待清理"
                or "已清理" in case["text"]
                or "已清理" in case["badgeText"]
                or "待清理" not in case["text"]
            ):
                raise CheckFailure(f"negative abort cleanup branch lied or failed: {case}")
        metrics["uploadAbortNegativeBranches"] = neg_abort_cases

        # ---- Phase B: Desktop 1280x800 ----
        cdp.set_viewport(1280, 800, mobile=False)
        cdp.evaluate("document.getElementById('btn-reset-upload').click()")
        time.sleep(0.15)
        metrics["desktopUploadOverflow"] = check_overflow_and_touch(cdp, "desktop-upload", check_touch=False)
        cdp.evaluate("document.getElementById('btn-start-upload').click()")
        wait_for(
            lambda: cdp.evaluate("Number(document.querySelector('[data-upload-progressbar]')?.getAttribute('aria-valuenow') || '0') >= 30"),
            6.0,
            "desktop upload >=30%",
        )
        metrics["screenshots"]["portal-desktop-upload.png"] = cdp.screenshot(shots_dir / "portal-desktop-upload.png")
        # Wait for upload to finish cleanly and verify 0 remaining .part files
        wait_for(lambda: cdp.evaluate("document.querySelector('[data-upload-state]')?.getAttribute('data-upload-state') === 'completed'"), 8.0, "desktop upload completed")
        if server.backend.remaining_part_files() != 0:
            raise CheckFailure("completed upload left .part files behind")

        # 4. HTTP compatibility alertdialog: toast clear + document-level focus trap + zero listener leak + Esc restore
        cdp.evaluate("document.getElementById('tab-fingerprint').click()")
        wait_for_selector(cdp, 'button[aria-label="复制 64 位完整 SHA-256 指纹"]')
        cdp.evaluate('document.querySelector(\'button[aria-label="复制 64 位完整 SHA-256 指纹"]\').click()')
        wait_for(lambda: cdp.evaluate("document.querySelectorAll('#toast-region .toast-item').length >= 1"), 4.0, "toast shown before modal")
        kd_before = cdp.evaluate("(getEventListeners(document).keydown || []).length", include_command_line_api=True)
        cdp.evaluate("document.getElementById('btn-open-http-compat').click()")
        wait_for_selector(cdp, '#http-compat-alertdialog[role="alertdialog"][aria-modal="true"]')
        toast_when_modal_open = cdp.evaluate("document.querySelectorAll('#toast-region .toast-item').length")
        if toast_when_modal_open != 0:
            raise CheckFailure(f"residual toast not cleared before alertdialog: count={toast_when_modal_open}")
        kd_open = cdp.evaluate("(getEventListeners(document).keydown || []).length", include_command_line_api=True)
        dlg_init = cdp.evaluate(
            """(() => {
                const dlg = document.getElementById('http-compat-alertdialog');
                const cs = getComputedStyle(dlg);
                return {
                    activeId: document.activeElement?.id || '',
                    focusTrapScope: dlg?.getAttribute('data-focus-trap') || '',
                    confirmDisabled: Boolean(document.getElementById('http-confirm-btn')?.disabled),
                    bgColor: cs.backgroundColor,
                    backdropFilter: cs.backdropFilter,
                };
            })()"""
        )
        if dlg_init["activeId"] != "http-safe-btn" or not dlg_init["confirmDisabled"] or dlg_init["focusTrapScope"] != "document":
            raise CheckFailure(f"alertdialog initial state invalid: {dlg_init}")
        if kd_before != 0 or kd_open != 1:
            raise CheckFailure(f"document keydown listener lifecycle invalid: before={kd_before} open={kd_open}")
        if "rgba(" in dlg_init["bgColor"] and dlg_init["bgColor"].endswith(", 0)"):
            raise CheckFailure(f"alertdialog background must be solid: {dlg_init}")
        # Backdrop click must NOT close
        cdp.mouse_click(12, 12)
        time.sleep(0.15)
        if not cdp.evaluate("Boolean(document.getElementById('http-compat-alertdialog'))"):
            raise CheckFailure("alertdialog closed on backdrop click")
        # Force focus to body, verify document-level Tab / Shift+Tab recapture focus into dialog!
        cdp.evaluate("document.activeElement instanceof HTMLElement && document.activeElement.blur()")
        cdp.press_key("Tab", "Tab", 9)
        tab_from_body = cdp.evaluate("document.activeElement?.id || ''")
        cdp.evaluate("document.activeElement instanceof HTMLElement && document.activeElement.blur()")
        cdp.press_key("Tab", "Tab", 9, shift=True)
        shift_from_body = cdp.evaluate("document.activeElement?.id || ''")
        if tab_from_body != "http-safe-btn" or shift_from_body != "http-risk-check":
            raise CheckFailure(
                f"document-level focus trap failed from body: tab={tab_from_body!r} shiftTab={shift_from_body!r}"
            )
        # Regular Tab / Shift+Tab cycling
        cdp.press_key("Tab", "Tab", 9)
        tab1 = cdp.evaluate("document.activeElement?.id || ''")
        cdp.press_key("Tab", "Tab", 9)
        tab2 = cdp.evaluate("document.activeElement?.id || ''")
        cdp.press_key("Tab", "Tab", 9, shift=True)
        tab3 = cdp.evaluate("document.activeElement?.id || ''")
        if {tab1, tab2, tab3} - {"http-safe-btn", "http-risk-check", "http-confirm-btn"}:
            raise CheckFailure(f"alertdialog focus escaped: {[tab1, tab2, tab3]}")
        metrics["httpAlertDialog"] = {
            **dlg_init,
            "kdBefore": kd_before,
            "kdOpen": kd_open,
            "tabFromBody": tab_from_body,
            "shiftFromBody": shift_from_body,
            "focusTrapIds": [tab1, tab2, tab3],
        }
        metrics["screenshots"]["portal-desktop-http-alertdialog.png"] = cdp.screenshot(shots_dir / "portal-desktop-http-alertdialog.png")
        # Escape from document.body closes, detaches listener, & restores focus to trigger
        cdp.evaluate("document.activeElement instanceof HTMLElement && document.activeElement.blur()")
        cdp.press_key("Escape", "Escape", 27)
        wait_for(lambda: cdp.evaluate("!document.getElementById('http-compat-alertdialog')"), 4.0, "alertdialog closed via Esc")
        kd_after_esc = cdp.evaluate("(getEventListeners(document).keydown || []).length", include_command_line_api=True)
        restored_id = cdp.evaluate("document.activeElement?.id || ''")
        if restored_id != "btn-open-http-compat":
            raise CheckFailure(f"alertdialog Esc did not restore trigger focus: got {restored_id!r}")
        if kd_after_esc != 0:
            raise CheckFailure(f"document keydown listener leaked after Esc: count={kd_after_esc}")
        metrics["httpAlertDialog"]["kdAfterEsc"] = kd_after_esc

        # Verify confirm flow shows red banner then revert cleanly & listener detached
        cdp.evaluate("document.getElementById('btn-open-http-compat').click()")
        wait_for_selector(cdp, "#http-risk-check")
        cdp.evaluate("document.getElementById('http-risk-check').click(); document.getElementById('http-confirm-btn').click();")
        wait_for_selector(cdp, '[data-http-banner="true"]')
        kd_after_confirm = cdp.evaluate("(getEventListeners(document).keydown || []).length", include_command_line_api=True)
        if kd_after_confirm != 0:
            raise CheckFailure(f"document keydown listener leaked after confirm: count={kd_after_confirm}")
        metrics["httpAlertDialog"]["kdAfterConfirm"] = kd_after_confirm
        banner_txt = cdp.evaluate("document.querySelector('[data-http-banner=\"true\"]')?.textContent || ''")
        if "HTTP 兼容档" not in banner_txt or "明文风险" not in banner_txt:
            raise CheckFailure(f"unexpected HTTP banner text: {banner_txt!r}")
        cdp.evaluate("document.querySelector('[data-http-banner=\"true\"] button').click()")
        wait_for(lambda: cdp.evaluate("!document.querySelector('[data-http-banner=\"true\"]')"), 4.0, "HTTP banner reverted")

        # 5. Step 4: WS /ws/echo round-trip + DEC-016 relay disables chat & preserves draft + IME guard
        cdp.evaluate("document.getElementById('tab-ws').click()")
        wait_for_selector(cdp, '#panel-ws')
        wait_for(lambda: cdp.evaluate("document.querySelector('[data-ws-state]')?.getAttribute('data-ws-state') === 'open'"), 8.0, "WS /ws/echo connected")
        cdp.evaluate(
            """(() => {
                const ta = document.getElementById('portal-chat-input');
                ta.value = 'hello-gridyard-echo';
                ta.dispatchEvent(new Event('input', { bubbles: true }));
                document.getElementById('btn-ws-send').click();
            })()"""
        )
        wait_for(
            lambda: cdp.evaluate("Array.from(document.querySelectorAll('[data-msg-role=\"echo\"]')).some(n => (n.textContent || '').includes('hello-gridyard-echo'))"),
            6.0,
            "WS echo reply",
        )
        # Test IME guard blocks Enter during composition
        ime_kept = cdp.evaluate(
            """(() => {
                const ta = document.getElementById('portal-chat-input');
                ta.value = '草稿保留-DEC016';
                ta.dispatchEvent(new Event('input', { bubbles: true }));
                ta.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }));
                ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, keyCode: 229, bubbles: true, cancelable: true }));
                ta.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true }));
                return ta.value;
            })()"""
        )
        if ime_kept != "草稿保留-DEC016":
            raise CheckFailure(f"IME guard failed to block Enter during composition: {ime_kept!r}")
        # Switch to Tier 2 relay -> chat disabled, draft preserved, high-contrast reason visible
        cdp.evaluate("document.querySelector('[data-tier=\"2\"]').click()")
        wait_for_selector(cdp, "#dec016-reason")
        dec_info = cdp.evaluate(
            """(() => {
                const ta = document.getElementById('portal-chat-input');
                const btn = document.getElementById('btn-ws-send');
                const reason = document.getElementById('dec016-reason');
                return {
                    taDisabled: ta.disabled,
                    btnDisabled: btn.disabled,
                    draft: ta.value,
                    reasonText: (reason?.textContent || '').trim(),
                };
            })()"""
        )
        if (
            not dec_info["taDisabled"]
            or not dec_info["btnDisabled"]
            or dec_info["draft"] != "草稿保留-DEC016"
            or "当前为中继路径，按开发期安全策略在线聊天仅限直连" not in dec_info["reasonText"]
        ):
            raise CheckFailure(f"DEC-016 relay check failed: {dec_info}")
        metrics["dec016Relay"] = dec_info
        metrics["desktopWsOverflow"] = check_overflow_and_touch(cdp, "desktop-ws", check_touch=False)
        metrics["desktopWsFoldCheck"] = cdp.evaluate(
            """(() => {
                const btn = document.getElementById('btn-ws-send');
                const panel = document.getElementById('panel-ws');
                const br = btn?.getBoundingClientRect();
                const pr = panel?.getBoundingClientRect();
                return {
                    viewportHeight: window.innerHeight,
                    btnBottom: br ? Math.round(br.bottom * 10) / 10 : -1,
                    panelBottom: pr ? Math.round(pr.bottom * 10) / 10 : -1,
                    aboveFold: br ? br.bottom <= window.innerHeight : false,
                };
            })()"""
        )
        metrics["screenshots"]["portal-desktop-dec016-relay.png"] = cdp.screenshot(shots_dir / "portal-desktop-dec016-relay.png")

        # Toggle dark theme + glass material quick sanity
        cdp.evaluate("document.querySelector('[data-toggle=\"theme\"]').click(); document.querySelector('[data-toggle=\"material\"]').click();")
        time.sleep(0.1)
        check_overflow_and_touch(cdp, "desktop-dark-glass", check_touch=False)
        theme_mat = cdp.evaluate("({ theme: document.documentElement.getAttribute('data-theme'), material: document.documentElement.getAttribute('data-material') })")
        if theme_mat != {"theme": "dark", "material": "glass"}:
            raise CheckFailure(f"theme/material toggle failed: {theme_mat}")
        metrics["darkGlassToggle"] = theme_mat

        # Final hygiene assertions
        metrics["expectedPinReject401_423Count"] = cdp.expected_pin_reject_count
        metrics["consoleErrors"] = cdp.console_errors
        metrics["consoleWarnings"] = cdp.console_warnings
        metrics["pageExceptions"] = cdp.page_exceptions
        metrics["logErrors"] = cdp.log_errors
        metrics["failedRequests"] = cdp.failed_requests
        metrics["externalRequests"] = cdp.external_requests
        if cdp.console_errors or cdp.console_warnings or cdp.page_exceptions or cdp.log_errors or cdp.failed_requests or cdp.external_requests:
            raise CheckFailure(
                f"runtime hygiene failed: consoleErrors={cdp.console_errors} consoleWarnings={cdp.console_warnings} "
                f"pageExceptions={cdp.page_exceptions} logErrors={cdp.log_errors} failed={cdp.failed_requests} ext={cdp.external_requests}"
            )
        metrics["status"] = "Pass"
        return metrics
    finally:
        stop_chrome(proc, profile, cdp)


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify GridYard-Next Web Portal UI preview.")
    parser.add_argument("--root", type=Path, default=default_repo_root())
    parser.add_argument("--output-dir", type=Path, default=None)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    enable_child_subreaper()
    root = args.root.resolve()

    if args.self_test:
        res = run_self_test(root)
        if args.output_dir is not None:
            write_json(args.output_dir / "self-test.json", res)
        print(json.dumps(res, ensure_ascii=False, indent=2))
        return EXIT_CODES[res["status"]]

    out_dir = (args.output_dir or (root / "target/phase0/t007-runs/portal-preview")).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    result: dict[str, Any] = {
        "suite": "web-portal-ui-preview",
        "root": str(root),
        "outputDir": str(out_dir),
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    }

    server = PortalPreviewServer(root)
    try:
        static_res = run_static_checks(root)
        result["staticChecks"] = static_res

        server.start()
        sec_res = run_live_http_security_probes(server)
        result["httpSecurityProbes"] = sec_res

        chrome_bin = find_chrome_binary()
        firefox_bin = find_firefox_binary()
        if chrome_bin is None:
            result["chromeE2E"] = {"status": "Blocked", "error": "Chrome/Chromium binary not found"}
        else:
            result["chromeE2E"] = run_chrome_e2e(server, out_dir, chrome_bin)

        if firefox_bin is None:
            result["firefoxSmoke"] = {"status": "Blocked", "error": "Firefox binary not found"}
        else:
            result["firefoxSmoke"] = run_firefox_smoke(firefox_bin, out_dir, server.origin + "/")

        statuses = [
            static_res["status"],
            sec_res["status"],
            result["chromeE2E"]["status"],
            result["firefoxSmoke"]["status"],
        ]
        if "Fail" in statuses:
            overall = "Fail"
        elif "Blocked" in statuses:
            overall = "Blocked"
        else:
            overall = "Pass"
        result["status"] = overall
    except Exception as exc:
        result["status"] = "Fail"
        result["error"] = f"{type(exc).__name__}: {exc}"
        result["traceback"] = traceback.format_exc(limit=8)
    finally:
        server.stop()
        reap_adopted_children()

    write_json(out_dir / "result.json", result)
    print(json.dumps({"status": result["status"], "resultJson": str(out_dir / "result.json")}, ensure_ascii=False))
    return EXIT_CODES.get(result["status"], 20)


if __name__ == "__main__":
    sys.exit(main())
