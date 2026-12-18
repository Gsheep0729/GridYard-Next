#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Real-browser P0-B4 checks for the isolated M3a HTTPS prototype."""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import re
import select
import shutil
import signal
import socket
import ssl
import struct
import subprocess
import tempfile
import time
import traceback
from typing import Any
import urllib.request

EXIT_CODES = {"Pass": 0, "Blocked": 10, "Fail": 20, "Pivot": 30}
ACK = "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT"
MANUAL_STATES = {"Pass", "Fail", "Blocked", "NotRun"}
DEFAULT_MANUAL = "docs/phase0/workspace/prototypes/m3a-https/manual-verification.json"
RUST_PATH = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:/usr/bin:/bin"


class CheckFailure(RuntimeError):
    pass


def need(condition: bool, message: str) -> None:
    if not condition:
        raise CheckFailure(message)


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for block in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def addr(value: str) -> tuple[str, int]:
    host, colon, number = value.rpartition(":")
    need(bool(colon and host and number.isdigit()), f"invalid address {value!r}")
    return host, int(number)


def enable_child_subreaper() -> None:
    """Become the nearest child subreaper so orphaned browser grandchildren are
    reparented to this check and reaped before exit, instead of lingering as
    adopted zombies seen by the outer gate wrapper."""
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(36, 1, 0, 0, 0) != 0:
        raise CheckFailure(f"PR_SET_CHILD_SUBREAPER failed: {os.strerror(ctypes.get_errno())}")


def direct_child_pids() -> set[int]:
    pids: set[int] = set()
    for task in Path(f"/proc/{os.getpid()}/task").iterdir():
        try:
            pids.update(int(value) for value in (task / "children").read_text().split())
        except OSError:
            pass
    return pids


def reap_adopted_children(timeout: float = 5.0) -> None:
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


def env_for(root: Path, rust: bool = False) -> dict[str, str]:
    env = os.environ.copy()
    env["PATH"] = RUST_PATH
    if rust:
        env.update({"CARGO_HOME": str(root / "target/phase0/cargo-home"), "CARGO_NET_OFFLINE": "true", "CARGO_TARGET_DIR": str(root / "target/phase0/b4-m3a-build"), "CARGO_TERM_COLOR": "never"})
    return env


def browser_env(root: Path) -> dict[str, str]:
    """Browser profile stays under target/phase0; Chrome's internal scoped
    socket temp dir cannot live under the gate's deep isolated TMPDIR (UNIX
    socket path length limit), so only the child TMPDIR uses short /tmp."""
    env = env_for(root)
    env["TMPDIR"] = "/tmp"
    return env


def stop_main_process(proc: subprocess.Popen[bytes] | None, timeout: float = 15) -> None:
    """Let the browser main process terminate its own children and reap them.
    Killing the whole group at once orphans grandchildren to the gate subreaper,
    which the wrapper correctly treats as leaked descendants."""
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
    """Last-resort tree stop when a browser main process does not exit."""
    if proc is None:
        return
    pgid = proc.pid
    try:
        os.killpg(pgid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass
    deadline = time.monotonic() + 8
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
        time.sleep(0.2)
    try:
        if proc.poll() is None:
            proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(pgid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass


def build_server(root: Path, out: Path) -> Path:
    workspace = root / "docs/phase0/workspace"
    target = root / "target/phase0/b4-m3a-build"
    cargo = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo"
    argv = [cargo, "build", "--release", "--locked", "--offline", "--bins", "--manifest-path", str(workspace / "prototypes/m3a-https/Cargo.toml"), "--target-dir", str(target)]
    started = time.monotonic()
    try:
        result = subprocess.run(argv, cwd=workspace, env=env_for(root, rust=True), stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=600, check=False)
    except Exception as error:
        write_json(out / "cargo.json", {"argv": argv, "error": f"{type(error).__name__}: {error}", "exitCode": None})
        raise
    (out / "cargo.stdout.log").write_bytes(result.stdout)
    (out / "cargo.stderr.log").write_bytes(result.stderr)
    write_json(out / "cargo.json", {"argv": argv, "cwd": str(workspace), "exitCode": result.returncode, "durationSeconds": round(time.monotonic() - started, 6), "stdoutPath": str((out / "cargo.stdout.log").resolve()), "stderrPath": str((out / "cargo.stderr.log").resolve())})
    need(result.returncode == 0, f"cargo build failed; see {out / 'cargo.stderr.log'}")
    binary = target / "release/p0-m3a-server"
    need(binary.is_file() and (target / "release/p0-m3a-client").is_file(), "M3a release binaries missing")
    return binary


def wait_for(predicate: Any, seconds: float, label: str) -> Any:
    end = time.monotonic() + seconds
    last: Any = None
    while time.monotonic() < end:
        try:
            last = predicate()
            if last:
                return last
        except Exception:
            pass
        time.sleep(0.1)
    raise CheckFailure(f"timeout waiting for {label}; last={last!r}")


def parse_generation(text: str) -> int:
    match = re.search(r"generation=(\d+)", text)
    need(match is not None, f"PIN login generation missing: {text!r}")
    return int(match.group(1))


class Server:
    def __init__(self, name: str, binary: Path, root: Path, out: Path, work: Path, http_port: int):
        self.name, self.binary, self.root, self.out, self.work, self.http_port = name, binary, root, out, work, http_port
        self.proc: subprocess.Popen[bytes] | None = None
        self.ready: dict[str, Any] | None = None
        self.stdout = out / f"server-{name}.stdout.log"
        self.stderr = out / f"server-{name}.stderr.log"

    def start(self) -> None:
        self.work.parent.mkdir(parents=True, exist_ok=True)
        need(not self.work.exists(), f"server work dir exists: {self.work}")
        argv = [str(self.binary), "--work-dir", str(self.work), "--address", "127.0.0.1:0", "--http-address", f"127.0.0.1:{self.http_port}"]
        self.stdout.write_bytes(b"")
        log = self.stderr.open("ab")
        self.proc = subprocess.Popen(argv, cwd=self.root, env=env_for(self.root), stdout=subprocess.PIPE, stderr=log)
        need(self.proc.stdout is not None, "server stdout unavailable")
        end = time.monotonic() + 20
        line = b""
        while time.monotonic() < end and self.proc.poll() is None:
            if select.select([self.proc.stdout], [], [], 0.2)[0]:
                line = self.proc.stdout.readline()
                if line:
                    break
        with self.stdout.open("ab") as file:
            file.write(line)
        need(bool(line), f"server {self.name} did not become ready")
        event = json.loads(line)
        need(event.get("event") == "ready", f"unexpected server event {event}")
        path = self.work / "ready.json"
        wait_for(lambda: path.is_file(), 5, "ready.json")
        self.refresh()
        need(self.ready is not None and self.ready.get("http_enabled") is False and self.ready.get("http_address") is None, "HTTP listener enabled by default")
        self.copy(path, f"server-{self.name}-ready-initial.json")
        self.copy(self.work / "certificate.der", f"server-{self.name}-certificate.der")
        self.copy(self.work / "secrets.json", f"server-{self.name}-secrets-initial.json")

    def copy(self, source: Path, name: str) -> None:
        if source.is_file():
            shutil.copyfile(source, self.out / name)

    def refresh(self) -> dict[str, Any]:
        self.ready = json.loads((self.work / "ready.json").read_text(encoding="utf-8"))
        return self.ready

    @property
    def address(self) -> tuple[str, int]:
        need(self.ready is not None, "server not ready")
        return addr(str(self.ready["address"]))

    @property
    def origin(self) -> str:
        need(self.ready is not None, "server not ready")
        return str(self.ready["origin"])

    def secrets(self) -> dict[str, Any]:
        value = json.loads((self.work / "secrets.json").read_text(encoding="utf-8"))
        need(re.fullmatch(r"[0-9]{6}", str(value.get("pin", ""))) is not None, "invalid PIN in secrets.json")
        need(re.fullmatch(r"[a-f0-9]{64}", str(value.get("token", ""))) is not None, "invalid token in secrets.json")
        return value

    def stop(self) -> dict[str, Any]:
        if self.proc is None:
            return {"exitCode": None}
        proc = self.proc
        if proc.poll() is None:
            proc.terminate()
        try:
            remainder, _ = proc.communicate(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()
            remainder, _ = proc.communicate(timeout=5)
        with self.stdout.open("ab") as file:
            file.write(remainder)
        stopped = None
        for line in self.stdout.read_text(encoding="utf-8", errors="replace").splitlines():
            try:
                item = json.loads(line)
                if item.get("event") == "stopped":
                    stopped = item
            except json.JSONDecodeError:
                continue
        final = self.refresh()
        self.copy(self.work / "ready.json", f"server-{self.name}-ready-final.json")
        self.copy(self.work / "secrets.json", f"server-{self.name}-secrets-final.json")
        result = {"exitCode": proc.returncode, "stoppedEvent": stopped, "finalReady": final, "stdoutPath": str(self.stdout.resolve()), "stderrPath": str(self.stderr.resolve())}
        write_json(self.out / f"server-{self.name}-stop.json", result)
        need(proc.returncode == 0, f"server {self.name} exit {proc.returncode}")
        need(stopped == {"event": "stopped", "tasks": 0}, f"server {self.name} did not drain: {stopped}")
        need(final.get("stopped") is True and final.get("tasks") == 0, "final ready.json lacks stopped/tasks=0")
        self.proc = None
        return result


def tls_peer(server: Server) -> tuple[str, bytes]:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    host, number = server.address
    with socket.create_connection((host, number), timeout=5) as tcp, context.wrap_socket(tcp, server_hostname=host) as tls:
        der = tls.getpeercert(binary_form=True)
    need(bool(der), "TLS peer certificate missing")
    return sha256(der), der


def no_listener(host: str, number: int) -> bool:
    try:
        with socket.create_connection((host, number), timeout=1):
            return False
    except OSError:
        return True


def https(server: Server, method: str, path: str, body: bytes | str | None = None, *, token: str | None = None, origin: str | None = None, headers: dict[str, str] | None = None) -> tuple[int, bytes]:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    host, number = server.address
    values = {"Origin": origin or server.origin}
    if token is not None:
        values["Authorization"] = "Bearer " + token
    values.update(headers or {})
    connection = http.client.HTTPSConnection(host, number, context=context, timeout=8)
    try:
        connection.request(method, path, body=body, headers=values)
        response = connection.getresponse()
        return response.status, response.read()
    finally:
        connection.close()


class ServerSocket:
    """TLS-wrapped minimal WebSocket handshake for negative checks."""
    def __init__(self, host: str, number: int, path: str, headers: dict[str, str] | None = None):
        tcp = socket.create_connection((host, number), timeout=5)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.check_hostname = False
        context.verify_mode = ssl.CERT_NONE
        self.sock = context.wrap_socket(tcp, server_hostname=host)
        self.sock.settimeout(5)
        values = {"Host": f"{host}:{number}", "Connection": "Upgrade", "Upgrade": "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ=="}
        values.update(headers or {})
        request = f"GET {path} HTTP/1.1\r\n" + "".join(f"{key}: {value}\r\n" for key, value in values.items()) + "\r\n"
        self.sock.sendall(request.encode())
        data = bytearray()
        while b"\r\n\r\n" not in data:
            block = self.sock.recv(4096)
            need(bool(block), "WS response closed before headers")
            data.extend(block)
            need(len(data) < 65536, "WS response header too large")
        self.response = bytes(data).split(b"\r\n", 1)[0]

    def close(self) -> None:
        self.sock.close()


def ws_status(server: Server, token: str | None = None) -> int:
    host, number = server.address
    headers = {"Origin": server.origin}
    if token:
        headers["Sec-WebSocket-Protocol"] = "p0, p0-token." + token
    request = ServerSocket(host, number, "/ws", headers)
    try:
        return int(request.response.split(b" ", 2)[1])
    finally:
        request.close()


class WSClient:
    def __init__(self, url: str):
        parsed = url.split("//", 1)[1]
        host, path = parsed.split("/", 1)
        hostname, port_text = host.rsplit(":", 1)
        self.sock = socket.create_connection((hostname, int(port_text)), timeout=5)
        self.sock.settimeout(5)
        key = "dGhlIHNhbXBsZSBub25jZQ=="
        headers = f"Host: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n"
        self.sock.sendall(f"GET /{path} HTTP/1.1\r\n{headers}\r\n".encode())
        response = bytearray()
        while b"\r\n\r\n" not in response:
            response.extend(self.sock.recv(4096))
        need(bytes(response).startswith(b"HTTP/1.1 101"), f"Chrome DevTools WebSocket failed: {bytes(response[:100])!r}")

    def send_frame(self, opcode: int, payload: bytes) -> None:
        mask = os.urandom(4)
        length = len(payload)
        if length < 126:
            header = bytes((0x80 | opcode, 0x80 | length))
        elif length < 65536:
            header = bytes((0x80 | opcode, 0x80 | 126)) + struct.pack("!H", length)
        else:
            header = bytes((0x80 | opcode, 0x80 | 127)) + struct.pack("!Q", length)
        self.sock.sendall(header + mask + bytes(value ^ mask[index % 4] for index, value in enumerate(payload)))

    def recv_exact(self, size: int) -> bytes:
        result = bytearray()
        while len(result) < size:
            block = self.sock.recv(size - len(result))
            need(bool(block), "WebSocket closed during frame")
            result.extend(block)
        return bytes(result)

    def recv_frame(self) -> tuple[int, bytes]:
        first, second = self.recv_exact(2)
        length = second & 0x7f
        if length == 126:
            length = struct.unpack("!H", self.recv_exact(2))[0]
        elif length == 127:
            length = struct.unpack("!Q", self.recv_exact(8))[0]
        mask = self.recv_exact(4) if second & 0x80 else b""
        payload = self.recv_exact(length)
        if mask:
            payload = bytes(value ^ mask[index % 4] for index, value in enumerate(payload))
        return first & 0xf, payload

    def close(self) -> None:
        try:
            self.send_frame(8, b"\x03\xe8")
        except OSError:
            pass
        self.sock.close()


class CDP:
    def __init__(self, url: str):
        self.ws = WSClient(url)
        self.serial = 0

    def call(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        self.serial += 1
        serial = self.serial
        self.ws.send_frame(1, json.dumps({"id": serial, "method": method, "params": params or {}}, separators=(",", ":")).encode())
        while True:
            opcode, payload = self.ws.recv_frame()
            if opcode == 9:
                self.ws.send_frame(10, payload)
                continue
            if opcode != 1:
                continue
            response = json.loads(payload.decode())
            if response.get("id") != serial:
                continue
            need("error" not in response, f"CDP {method}: {response.get('error')}")
            return response.get("result", {})

    def evaluate(self, script: str) -> Any:
        result = self.call("Runtime.evaluate", {"expression": script, "awaitPromise": True, "returnByValue": True, "userGesture": True})
        need("exceptionDetails" not in result, f"page script exception: {result.get('exceptionDetails')}")
        remote = result.get("result", {})
        need(remote.get("subtype") != "error", f"page script error: {remote}")
        return remote.get("value")

    def close(self) -> None:
        self.ws.close()


def chrome_json(url: str) -> Any:
    import urllib.request
    with urllib.request.urlopen(url, timeout=2) as response:
        return json.loads(response.read().decode())


def page_state(evaluate: Any) -> dict[str, Any]:
    value = evaluate("""(() => ({secure:window.isSecureContext, expected:document.querySelector('#expected')?.textContent, trusted:document.querySelector('#trusted')?.value, observed:document.querySelector('#observed')?.value, trustStatus:document.querySelector('#trust-status')?.textContent, disabled:document.querySelector('#operations')?.disabled, status:document.querySelector('#status')?.textContent, pin:document.querySelector('#pin')?.value, files:document.querySelector('#file')?.files?.length || 0}))()""")
    need(isinstance(value, dict), "browser state unavailable")
    return value


def chrome_new_target(debug_port: int) -> dict[str, Any]:
    request = urllib.request.Request(f"http://127.0.0.1:{debug_port}/json/new?url=about:blank", method="PUT")
    with urllib.request.urlopen(request, timeout=3) as response:
        value = json.loads(response.read().decode())
    need(isinstance(value, dict) and value.get("webSocketDebuggerUrl"), "Chrome /json/new returned no page target")
    return value


def chrome_start(root: Path, out: Path, suffix: str) -> tuple[subprocess.Popen[bytes], tempfile.TemporaryDirectory[str], CDP, str]:
    profile = tempfile.TemporaryDirectory(dir=str(root / "target/phase0"), prefix=f"b4-chrome-{suffix}-")
    proc: subprocess.Popen[bytes] | None = None
    cdp: CDP | None = None
    try:
        debug_port = port()
        argv = ["/usr/bin/google-chrome", "--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", f"--remote-debugging-port={debug_port}", "--remote-allow-origins=*", f"--user-data-dir={profile.name}", "--ignore-certificate-errors", "--no-first-run", "--no-default-browser-check", "about:blank"]
        with (out / f"browser-{suffix}-launch.log").open("wb") as log:
            proc = subprocess.Popen(argv, env=browser_env(root), stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        end = time.monotonic() + 25
        target: dict[str, Any] | None = None
        last_error = ""
        while time.monotonic() < end and proc.poll() is None:
            try:
                targets = chrome_json(f"http://127.0.0.1:{debug_port}/json/list")
                if isinstance(targets, list):
                    target = next((item for item in targets if item.get("type") == "page" and item.get("webSocketDebuggerUrl")), None)
                    if target is not None:
                        break
                if target is None:
                    target = chrome_new_target(debug_port)
                    if target is not None:
                        break
            except Exception as error:
                last_error = f"{type(error).__name__}: {error}"
            time.sleep(0.1)
        if target is None and proc.poll() is None:
            try:
                target = chrome_new_target(debug_port)
            except Exception as error:
                last_error = f"{last_error}; {type(error).__name__}: {error}"
        need(target is not None, f"Chrome DevTools page endpoint unavailable (poll={proc.poll()}, lastError={last_error})")
        cdp = CDP(str(target["webSocketDebuggerUrl"]))
        return proc, profile, cdp, "Google Chrome " + chrome_version()
    except BaseException:
        if cdp is not None:
            try:
                cdp.close()
            except Exception:
                pass
        terminate_process_group(proc)
        profile.cleanup()
        raise


def chrome_version() -> str:
    return subprocess.run(["/usr/bin/google-chrome", "--version"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10, check=False).stdout.decode().strip()


def cleanup_profile(profile: tempfile.TemporaryDirectory[str]) -> None:
    deadline = time.monotonic() + 2.0
    while True:
        try:
            profile.cleanup()
            return
        except OSError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.05)


def chrome_stop(proc: subprocess.Popen[bytes], profile: tempfile.TemporaryDirectory[str], cdp: CDP) -> None:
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
    cleanup_profile(profile)


def chrome_navigate(cdp: CDP, url: str) -> None:
    cdp.call("Page.enable")
    cdp.call("Page.navigate", {"url": url})
    wait_for(lambda: cdp.evaluate("document.readyState === 'complete' && !!document.querySelector('#expected')"), 15, "Chrome document")


def set_value(evaluate: Any, element_id: str, value: str) -> None:
    result = evaluate("(() => { const e=document.getElementById(%s); e.value=%s; e.dispatchEvent(new Event('input',{bubbles:true})); return e.value; })()" % (json.dumps(element_id), json.dumps(value)))
    need(result == value, f"could not set #{element_id}")


def chrome_set_file(cdp: CDP, path: Path) -> None:
    cdp.call("DOM.enable")
    root_id = cdp.call("DOM.getDocument", {"depth": -1})["root"]["nodeId"]
    node_id = cdp.call("DOM.querySelector", {"nodeId": root_id, "selector": "#file"}).get("nodeId", 0)
    need(node_id != 0, "Chrome file input missing")
    cdp.call("DOM.setFileInputFiles", {"nodeId": node_id, "files": [str(path)]})
    need(page_state(cdp.evaluate)["files"] == 1, "Chrome file input did not receive file")


def chrome_positive(root: Path, out: Path, server: Server, fingerprint: str, file_path: Path, profile_tag: str = "desktop") -> dict[str, Any]:
    proc, profile, cdp, version = chrome_start(root, out, profile_tag)
    start = time.monotonic()
    try:
        chrome_navigate(cdp, server.origin + "/")
        initial = page_state(cdp.evaluate)
        need(initial["secure"] is True and initial["expected"] == fingerprint, "Chrome secure context or expected fingerprint mismatch")
        set_value(cdp.evaluate, "trusted", fingerprint)
        set_value(cdp.evaluate, "observed", fingerprint)
        cdp.evaluate("document.getElementById('verify').click()")
        wait_for(lambda: page_state(cdp.evaluate)["disabled"] is False, 5, "Chrome fingerprint verification")
        verified = page_state(cdp.evaluate)
        set_value(cdp.evaluate, "pin", str(server.secrets()["pin"]))
        cdp.evaluate("document.getElementById('login').click()")
        wait_for(lambda: "已登录 generation=" in str(page_state(cdp.evaluate)["status"]), 8, "Chrome PIN login")
        login = page_state(cdp.evaluate)
        cdp.evaluate("document.getElementById('websocket').click()")
        wait_for(lambda: "回声 p0-echo" in str(page_state(cdp.evaluate)["status"]), 8, "Chrome WebSocket echo")
        websocket = page_state(cdp.evaluate)
        before = {path.name for path in (server.work / "uploads").glob("*.bin")}
        chrome_set_file(cdp, file_path)
        cdp.evaluate("document.getElementById('upload').click()")
        wait_for(lambda: "SHA-256" in str(page_state(cdp.evaluate)["status"]), 15, "Chrome file upload")
        upload_state = page_state(cdp.evaluate)
        published = [path for path in (server.work / "uploads").glob("*.bin") if path.name not in before]
        need(len(published) == 1, f"Chrome upload published {len(published)} files")
        digest = file_sha256(file_path)
        need(file_sha256(published[0]) == digest, "Chrome upload file hash differs")
        cdp.evaluate("document.getElementById('clipboard').click()")
        time.sleep(0.2)
        clipboard = page_state(cdp.evaluate)
        result = {"version": version, "headless": True, "secureContext": initial["secure"], "fingerprint": fingerprint, "fingerprintUI": {"initial": initial, "verified": verified}, "pinLogin": {"status": login["status"], "generation": parse_generation(str(login["status"]))}, "websocket": {"status": websocket["status"], "echo": "p0-echo" in str(websocket["status"])}, "upload": {"bytes": file_path.stat().st_size, "sha256": digest, "serverFile": str(published[0]), "serverSha256": file_sha256(published[0]), "status": upload_state["status"]}, "clipboard": {"status": clipboard["status"], "accepted": clipboard["status"] == "已复制"}, "elapsedSeconds": round(time.monotonic() - start, 6), "profile": "isolated temporary profile below target/phase0"}
        need(result["websocket"]["echo"], "Chrome WS echo absent")
        return result
    finally:
        chrome_stop(proc, profile, cdp)


def chrome_negative(root: Path, out: Path, origin: str, fingerprint_a: str, fingerprint_b: str) -> dict[str, Any]:
    proc, profile, cdp, version = chrome_start(root, out, "negative-chrome")
    try:
        chrome_navigate(cdp, origin + "/")
        initial = page_state(cdp.evaluate)
        need(initial["secure"] is True and initial["expected"] == fingerprint_b, "Chrome replacement fingerprint page mismatch")
        set_value(cdp.evaluate, "trusted", fingerprint_a)
        set_value(cdp.evaluate, "observed", fingerprint_b)
        cdp.evaluate("document.getElementById('verify').click()")
        state = page_state(cdp.evaluate)
        need(state["disabled"] is True and "不匹配" in str(state["trustStatus"]), "Chrome accepted replacement certificate")
        need(state["pin"] == "", "Chrome negative flow touched PIN")
        return {"version": version, "headless": True, "expectedFingerprintA": fingerprint_a, "pageFingerprintB": fingerprint_b, "operationsDisabled": state["disabled"], "trustStatus": state["trustStatus"], "pinSubmitted": False, "uploadSubmitted": False}
    finally:
        chrome_stop(proc, profile, cdp)


def firefox_port_available(number: int) -> bool:
    with socket.socket() as sock:
        try:
            sock.bind(("127.0.0.1", number))
            return True
        except OSError:
            return False


class Marionette:
    def __init__(self, sock: socket.socket):
        self.sock, self.serial = sock, 0

    def exact(self, number: int) -> bytes:
        data = bytearray()
        while len(data) < number:
            block = self.sock.recv(number - len(data))
            need(bool(block), "Marionette socket closed")
            data.extend(block)
        return bytes(data)

    def receive(self) -> Any:
        digits = bytearray()
        while True:
            byte = self.exact(1)
            if byte == b":":
                break
            need(byte.isdigit() and len(digits) < 10, "invalid Marionette decimal length prefix")
            digits.extend(byte)
        length = int(digits.decode("ascii"))
        need(length < 50000000, "Marionette frame too large")
        return json.loads(self.exact(length).decode())

    def send(self, value: Any) -> None:
        data = json.dumps(value, separators=(",", ":")).encode()
        self.sock.sendall(str(len(data)).encode("ascii") + b":" + data)

    def handshake(self) -> None:
        result = self.receive()
        need(isinstance(result, dict) and result.get("applicationType") == "gecko", f"Marionette greeting invalid: {result}")

    def command(self, name: str, params: dict[str, Any]) -> Any:
        self.serial += 1
        serial = self.serial
        self.send([0, serial, name, params])
        result = self.receive()
        need(isinstance(result, list) and len(result) >= 4 and result[1] == serial, f"Marionette response invalid for {name}: {result}")
        if result[2] not in (None, ""):
            error = result[2]
            if isinstance(error, dict):
                raise CheckFailure(f"Marionette {name} error: {error}")
            raise CheckFailure(f"Marionette {name} error: {error} {result[3]}")
        return result[3]

    def new_session(self) -> None:
        result = self.command("WebDriver:NewSession", {"browserName": "firefox", "acceptInsecureCerts": True})
        capabilities = result.get("capabilities", {})
        need(capabilities.get("acceptInsecureCerts") is True, f"Firefox acceptInsecureCerts false: {capabilities}")

    def navigate(self, url: str) -> None:
        self.command("WebDriver:Navigate", {"url": url})
        wait_for(lambda: self.execute("return document.readyState === 'complete' && !!document.querySelector('#expected');"), 15, "Firefox page")

    def execute(self, script: str, args: list[Any] | None = None) -> Any:
        result = self.command("WebDriver:ExecuteScript", {"script": script, "args": args or []})
        if isinstance(result, dict) and set(result) == {"value"}:
            return result["value"]
        return result

    def element(self, selector: str) -> str:
        result = self.command("WebDriver:FindElement", {"using": "css selector", "value": selector})
        if isinstance(result, dict) and set(result) == {"value"}:
            result = result["value"]
        need(isinstance(result, dict), f"Firefox element result is not object: {result}")
        for key in ("element-6066-11e4-a52e-4f735466cecf", "element", "ELEMENT"):
            if key in result:
                return str(result[key])
        raise CheckFailure(f"Firefox element ID absent: {result}")

    def click(self, selector: str) -> None:
        self.command("WebDriver:ElementClick", {"id": self.element(selector)})

    def keys(self, selector: str, value: str) -> None:
        self.command("WebDriver:ElementSendKeys", {"id": self.element(selector), "text": value})

    def state(self) -> dict[str, Any]:
        result = self.execute("return (() => ({secure:window.isSecureContext, expected:document.querySelector('#expected')?.textContent, trusted:document.querySelector('#trusted')?.value, observed:document.querySelector('#observed')?.value, trustStatus:document.querySelector('#trust-status')?.textContent, disabled:document.querySelector('#operations')?.disabled, status:document.querySelector('#status')?.textContent, pin:document.querySelector('#pin')?.value, files:document.querySelector('#file')?.files?.length || 0}))();")
        need(isinstance(result, dict), "Firefox page state unavailable")
        return result

    def set(self, key: str, value: str) -> None:
        result = self.execute("const e=document.getElementById(arguments[0]); e.value=arguments[1]; e.dispatchEvent(new Event('input',{bubbles:true})); return e.value;", [key, value])
        need(result == value, f"Firefox could not fill {key}")

    def close(self) -> None:
        try:
            self.command("WebDriver:DeleteSession", {})
        except Exception:
            pass
        self.sock.close()


def firefox_start(root: Path, out: Path, tag: str) -> tuple[subprocess.Popen[bytes], tempfile.TemporaryDirectory[str], Marionette, str]:
    number = 2828
    need(firefox_port_available(number), "Firefox Marionette TCP 2828 is occupied")
    profile = tempfile.TemporaryDirectory(dir=str(root / "target/phase0"), prefix=f"b4-firefox-{tag}-")
    env = browser_env(root)
    env["MOZ_HEADLESS"] = "1"
    proc: subprocess.Popen[bytes] | None = None
    sock: socket.socket | None = None
    try:
        with (out / f"browser-{tag}-launch.log").open("wb") as log:
            proc = subprocess.Popen(["/usr/bin/firefox", "--headless", "--marionette", "--no-remote", "--profile", profile.name], env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        end = time.monotonic() + 25
        while time.monotonic() < end and proc.poll() is None:
            try:
                sock = socket.create_connection(("127.0.0.1", number), timeout=2)
                break
            except OSError:
                time.sleep(0.2)
        need(sock is not None, "Firefox Marionette endpoint unavailable")
        sock.settimeout(10)
        client = Marionette(sock)
        client.handshake()
        client.new_session()
        version = subprocess.run(["/usr/bin/firefox", "--version"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10, check=False).stdout.decode().strip()
        return proc, profile, client, version
    except BaseException:
        if sock is not None:
            sock.close()
        terminate_process_group(proc)
        profile.cleanup()
        raise


def firefox_stop(proc: subprocess.Popen[bytes], profile: tempfile.TemporaryDirectory[str], client: Marionette) -> None:
    try:
        client.command("Marionette:Quit", {"flags": ["eAttemptQuit"]})
    except Exception:
        pass
    try:
        client.close()
    except Exception:
        pass
    stop_main_process(proc)
    terminate_process_group(proc)
    cleanup_profile(profile)


def firefox_positive(root: Path, out: Path, server: Server, fingerprint: str, file_path: Path) -> dict[str, Any]:
    proc, profile, client, version = firefox_start(root, out, "desktop-firefox")
    start = time.monotonic()
    try:
        client.navigate(server.origin + "/")
        initial = client.state()
        need(initial["secure"] is True and initial["expected"] == fingerprint, "Firefox secure context or fingerprint mismatch")
        client.set("trusted", fingerprint)
        client.set("observed", fingerprint)
        client.click("#verify")
        wait_for(lambda: client.state()["disabled"] is False, 5, "Firefox fingerprint verification")
        verified = client.state()
        client.set("pin", str(server.secrets()["pin"]))
        client.click("#login")
        wait_for(lambda: "已登录 generation=" in str(client.state()["status"]), 8, "Firefox PIN login")
        login = client.state()
        client.click("#websocket")
        wait_for(lambda: "回声 p0-echo" in str(client.state()["status"]), 8, "Firefox WebSocket echo")
        websocket = client.state()
        before = {path.name for path in (server.work / "uploads").glob("*.bin")}
        client.keys("#file", str(file_path))
        need(client.state()["files"] == 1, "Firefox file upload input missing file")
        client.click("#upload")
        wait_for(lambda: "SHA-256" in str(client.state()["status"]), 15, "Firefox upload")
        upload_state = client.state()
        published = [path for path in (server.work / "uploads").glob("*.bin") if path.name not in before]
        need(len(published) == 1, f"Firefox upload published {len(published)} files")
        digest = file_sha256(file_path)
        need(file_sha256(published[0]) == digest, "Firefox uploaded file hash mismatch")
        client.click("#clipboard")
        time.sleep(0.2)
        clipboard = client.state()
        result = {"version": version, "headless": True, "acceptInsecureCerts": True, "secureContext": initial["secure"], "fingerprint": fingerprint, "fingerprintUI": {"initial": initial, "verified": verified}, "pinLogin": {"status": login["status"], "generation": parse_generation(str(login["status"]))}, "websocket": {"status": websocket["status"], "echo": "p0-echo" in str(websocket["status"])}, "upload": {"bytes": file_path.stat().st_size, "sha256": digest, "serverFile": str(published[0]), "serverSha256": file_sha256(published[0]), "status": upload_state["status"]}, "clipboard": {"status": clipboard["status"], "accepted": clipboard["status"] == "已复制"}, "elapsedSeconds": round(time.monotonic() - start, 6), "profile": "isolated temporary profile below target/phase0"}
        need(result["websocket"]["echo"], "Firefox WS echo missing")
        return result
    finally:
        firefox_stop(proc, profile, client)


def firefox_negative(root: Path, out: Path, origin: str, fingerprint_a: str, fingerprint_b: str) -> dict[str, Any]:
    proc, profile, client, version = firefox_start(root, out, "negative-firefox")
    try:
        client.navigate(origin + "/")
        initial = client.state()
        need(initial["secure"] is True and initial["expected"] == fingerprint_b, "Firefox negative fingerprint page mismatch")
        client.set("trusted", fingerprint_a)
        client.set("observed", fingerprint_b)
        client.click("#verify")
        state = client.state()
        need(state["disabled"] is True and "不匹配" in str(state["trustStatus"]), "Firefox accepted replacement certificate")
        need(state["pin"] == "", "Firefox negative flow touched PIN")
        return {"version": version, "headless": True, "expectedFingerprintA": fingerprint_a, "pageFingerprintB": fingerprint_b, "operationsDisabled": state["disabled"], "trustStatus": state["trustStatus"], "pinSubmitted": False, "uploadSubmitted": False}
    finally:
        firefox_stop(proc, profile, client)


def request_with_record(server: Server, records: list[dict[str, Any]], label: str, method: str, path: str, expected: int, body: bytes | str | None = None, **kwargs: Any) -> bytes:
    started = time.monotonic()
    status, content = https(server, method, path, body, **kwargs)
    records.append({"label": label, "status": status, "expected": expected, "elapsedSeconds": round(time.monotonic() - started, 6)})
    need(status == expected, f"{label}: expected {expected}, got {status}, body={content[:180]!r}")
    return content


def auth_http(server: Server, out: Path) -> dict[str, Any]:
    ready = server.refresh()
    host, number = server.address
    need(ready["http_enabled"] is False and ready["http_address"] is None, "initial HTTP ready fields invalid")
    need(no_listener("127.0.0.1", server.http_port), "default HTTP socket connected")
    records: list[dict[str, Any]] = []
    initial = server.secrets()
    token0, generation0 = str(initial["token"]), int(initial["generation"])
    request_with_record(server, records, "illegal Host", "GET", "/health", 403, headers={"Host": "invalid.test"})
    request_with_record(server, records, "foreign Origin", "POST", "/pin", 403, "000000", origin="https://foreign.invalid", headers={"Content-Type": "text/plain"})
    request_with_record(server, records, "missing token WebSocket", "GET", "/ws", 403, headers={"Connection": "Upgrade", "Upgrade": "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ=="})
    request_with_record(server, records, "missing token upload", "POST", "/upload", 403, b"x", headers={"Content-Type": "application/octet-stream"})
    wrong_pin = f"{(int(initial['pin']) + 1) % 1_000_000:06d}"
    attempts = []
    lock_started: float | None = None
    for index in range(1, 6):
        before = time.monotonic()
        expected = 401 if index < 5 else 423
        request_with_record(server, records, f"wrong PIN {index}", "POST", "/pin", expected, wrong_pin, headers={"Content-Type": "text/plain"})
        if index == 5:
            lock_started = time.monotonic()
        attempts.append({"attempt": index, "status": expected, "elapsedSeconds": round(time.monotonic() - before, 6)})
    need(lock_started is not None, "lock timer was not started after fifth wrong PIN")
    rotated = server.secrets()
    need(rotated["token"] != token0 and int(rotated["generation"]) == generation0 + 1, "PIN lock did not rotate token and generation")
    request_with_record(server, records, "correct PIN during lock", "POST", "/pin", 423, rotated["pin"], headers={"Content-Type": "text/plain"})
    request_with_record(server, records, "old token authorized during lock", "GET", "/authorized", 403, token=token0)
    need(ws_status(server, token0) == 403, "old-token WS upgrade was not rejected")
    time.sleep(max(0.0, lock_started + 59.90 - time.monotonic()))
    request_with_record(server, records, "correct PIN at 59.90 seconds", "POST", "/pin", 423, rotated["pin"], headers={"Content-Type": "text/plain"})
    still_locked = time.monotonic() - lock_started
    time.sleep(max(0.0, lock_started + 60.05 - time.monotonic()))
    unlock_body = request_with_record(server, records, "correct PIN after 60.05 seconds", "POST", "/pin", 200, rotated["pin"], headers={"Content-Type": "text/plain"})
    unlock_elapsed = time.monotonic() - lock_started
    login = json.loads(unlock_body)
    token1 = str(login["token"])
    need(login["generation"] == rotated["generation"] and token1 != token0, "unlock response token/generation incorrect")
    request_with_record(server, records, "old token after unlock", "GET", "/authorized", 403, token=token0)
    request_with_record(server, records, "new token after unlock", "GET", "/authorized", 204, token=token1)
    need(ws_status(server, token0) == 403, "old-token WebSocket after unlock was accepted")
    status, body = https(server, "POST", "/compat", json.dumps({"enabled": True, "acknowledgement": ""}), token=token1, headers={"Content-Type": "application/json"})
    records.append({"label": "compat without exact acknowledgement", "status": status, "expected": 403})
    need(status == 403 and no_listener("127.0.0.1", server.http_port), "unacknowledged HTTP compat was enabled")
    status, body = https(server, "POST", "/compat", json.dumps({"enabled": True, "acknowledgement": ACK}), token=token1, headers={"Content-Type": "application/json"})
    records.append({"label": "compat exact acknowledgement", "status": status, "expected": 200})
    need(status == 200, f"HTTP compat enable failed: {status} {body!r}")
    enabled = server.refresh()
    need(enabled["http_enabled"] is True and enabled["http_address"], "ready.json did not mark HTTP enabled")
    http_host, http_port = addr(enabled["http_address"])
    conn = http.client.HTTPConnection(http_host, http_port, timeout=5)
    try:
        conn.request("GET", "/health")
        response = conn.getresponse()
        health_status, health_body = response.status, response.read()
    finally:
        conn.close()
    need(health_status == 200 and health_body == b"p0-m3a-https", "HTTP health check failed")
    status, body = https(server, "POST", "/compat", json.dumps({"enabled": False, "acknowledgement": ""}), token=token1, headers={"Content-Type": "application/json"})
    records.append({"label": "compat disable", "status": status, "expected": 200})
    need(status == 200, f"HTTP compat close failed: {status} {body!r}")
    disabled = server.refresh()
    need(disabled["http_enabled"] is False and disabled["http_address"] is None and no_listener("127.0.0.1", server.http_port), "HTTP listener survived close")
    result = {"state": "Pass", "requests": records, "wrongPinAttempts": attempts, "generation": {"before": generation0, "afterLock": rotated["generation"], "unlockResponse": login["generation"]}, "tokenRotation": {"oldToken": token0, "newToken": rotated["token"], "oldTokenRejected": True}, "lock": {"durationSeconds": 60, "stillLockedAtSeconds": round(still_locked, 6), "unlockedAtSeconds": round(unlock_elapsed, 6), "timerStartedAfterFifthWrongPin": True}, "boundary": {"illegalHost": 403, "foreignOrigin": 403, "missingTokenWebSocket": 403, "missingTokenUpload": 403}, "http": {"defaultDisabled": True, "defaultConnectionRefused": True, "unconfirmedStatus": 403, "unconfirmedStillClosed": True, "confirmedStatus": 200, "address": f"{http_host}:{http_port}", "healthStatus": health_status, "healthBody": health_body.decode(), "closedStatus": 200, "closedConnectionRefused": True}}
    write_json(out / "web-auth-http-evidence.json", result)
    return result


def manual_report(root: Path, specified: Path | None) -> tuple[dict[str, str], dict[str, Any], str | None]:
    path = specified if specified is not None else root / DEFAULT_MANUAL
    if not path.is_absolute():
        path = root / path
    if not path.is_file():
        return {"androidChrome": "NotRun", "iosSafari": "NotRun"}, {"path": str(path.resolve()), "present": False}, None
    try:
        report = json.loads(path.read_text(encoding="utf-8"))
        need(isinstance(report, dict), "manual report root must be an object")
        need(isinstance(report.get("operator"), str) and report["operator"].strip(), "manual report operator missing")
        need(isinstance(report.get("testedAt"), str) and report["testedAt"].strip(), "manual report testedAt missing")
        subitems = report.get("subitems")
        need(isinstance(subitems, dict), "manual report subitems missing")
        result: dict[str, str] = {}
        for name in ("androidChrome", "iosSafari"):
            entry = subitems.get(name)
            need(isinstance(entry, dict), f"manual report {name} entry missing")
            status = entry.get("status")
            evidence = entry.get("evidence")
            valid_evidence = isinstance(evidence, str) and bool(evidence.strip())
            valid_evidence = valid_evidence or (isinstance(evidence, list) and bool(evidence) and all(isinstance(item, str) and item.strip() for item in evidence))
            need(status in MANUAL_STATES, f"manual report {name} invalid status")
            need(valid_evidence, f"manual report {name} evidence missing")
            result[name] = status
        return result, {"path": str(path.resolve()), "present": True, "valid": True, "operator": report["operator"], "testedAt": report["testedAt"], "subitems": subitems}, None
    except Exception as error:
        return {"androidChrome": "Fail", "iosSafari": "Fail"}, {"path": str(path.resolve()), "present": True, "valid": False}, f"{type(error).__name__}: {error}"


def validate_out(root: Path, out: Path) -> Path:
    value = out.resolve()
    need(value.is_relative_to(root), "output-dir must be inside root")
    need(value.is_relative_to(root / "target/phase0") or value.is_relative_to(root / "docs/phase0/results"), "output-dir must be under target/phase0 or docs/phase0/results")
    value.mkdir(parents=True, exist_ok=True)
    return value


def git_snapshot(root: Path) -> dict[str, str | None]:
    head_res = subprocess.run(["/usr/bin/git", "--no-optional-locks", "-C", str(root), "rev-parse", "HEAD"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=15, check=False)
    branch_res = subprocess.run(["/usr/bin/git", "--no-optional-locks", "-C", str(root), "rev-parse", "--abbrev-ref", "HEAD"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=15, check=False)
    return {
        "head": head_res.stdout.strip() if head_res.returncode == 0 else None,
        "branch": branch_res.stdout.strip() if branch_res.returncode == 0 else None,
    }


def run(root: Path, out: Path, report_path: Path | None) -> tuple[dict[str, Any], int, Path]:
    root = root.resolve()
    out = validate_out(root, out)
    enable_child_subreaper()
    (root / "target/phase0").mkdir(parents=True, exist_ok=True)
    stale_failure = out / "failure-traceback.log"
    if stale_failure.is_file():
        stale_failure.unlink()
    git_before = git_snapshot(root)
    write_json(out / "git-before.json", git_before)
    phones, manual_meta, manual_error = manual_report(root, report_path)
    subitems = {"desktopChrome": "NotRun", "desktopFirefox": "NotRun", **phones}
    desktop_details: dict[str, Any] = {}
    tls_negative_details: dict[str, Any] = {}
    observed_web: dict[str, Any] = {}
    web = {"WEB-TLS-01": "NotRun", "WEB-TLS-02": "NotRun", "WEB-AUTH-01": "NotRun", "WEB-HTTP-01": "NotRun"}
    metrics: dict[str, Any] = {"manualReport": manual_meta}
    if manual_error:
        metrics["manualReportError"] = manual_error
    server_a: Server | None = None
    server_b: Server | None = None
    try:
        binary = build_server(root, out)
        with tempfile.TemporaryDirectory(dir=str(root / "target/phase0"), prefix="b4-m3a-servers-") as temporary:
            base = Path(temporary)
            server_a = Server("a", binary, root, out, base / "a", port())
            server_a.start()
            der_a = (server_a.work / "certificate.der").read_bytes()
            fingerprint_a = sha256(der_a)
            peer_a, peer_der_a = tls_peer(server_a)
            ready_a = server_a.refresh()
            need(fingerprint_a == peer_a == ready_a["fingerprint_sha256_der"], "server A certificate fingerprint disagreement")
            need(re.fullmatch(r"[0-9a-f]{64}", fingerprint_a) is not None, "fingerprint is not lowercase 64 hex")
            write_json(out / "server-a-tls-evidence.json", {"certificateSha256": fingerprint_a, "peerSha256": peer_a, "readyFingerprint": ready_a["fingerprint_sha256_der"], "certificateBytes": len(der_a), "peerDerBytes": len(peer_der_a), "ownerPanelContainsFingerprint": fingerprint_a in (server_a.work / "owner-panel.html").read_text(encoding="utf-8")})
            chrome_input = out / "desktop-chrome-upload.bin"
            firefox_input = out / "desktop-firefox-upload.bin"
            chrome_input.write_bytes(b"P0-B4 Chrome browser upload\x00\x01\x02\n")
            firefox_input.write_bytes(b"P0-B4 Firefox browser upload\x03\x04\x05\n")
            metrics["desktopChrome"] = chrome_positive(root, out, server_a, fingerprint_a, chrome_input)
            desktop_details["desktopChrome"] = metrics["desktopChrome"]
            subitems["desktopChrome"] = "Pass"
            metrics["desktopFirefox"] = firefox_positive(root, out, server_a, fingerprint_a, firefox_input)
            desktop_details["desktopFirefox"] = metrics["desktopFirefox"]
            subitems["desktopFirefox"] = "Pass"
            web["WEB-TLS-01"] = "Pass"
            metrics["tls01"] = {"fingerprint": fingerprint_a, "certificateSha256": sha256(der_a), "peerSha256": peer_a, "secureContextChrome": metrics["desktopChrome"]["secureContext"], "secureContextFirefox": metrics["desktopFirefox"]["secureContext"]}
            metrics["authHttp"] = auth_http(server_a, out)
            observed_web["WEB-AUTH-01"] = metrics["authHttp"]
            observed_web["WEB-HTTP-01"] = metrics["authHttp"]["http"]
            web["WEB-AUTH-01"] = "Pass"
            web["WEB-HTTP-01"] = "Pass"
            server_b = Server("b", binary, root, out, base / "b", port())
            server_b.start()
            der_b = (server_b.work / "certificate.der").read_bytes()
            fingerprint_b = sha256(der_b)
            peer_b, peer_der_b = tls_peer(server_b)
            need(fingerprint_b == peer_b == server_b.refresh()["fingerprint_sha256_der"], "server B certificate fingerprint disagreement")
            need(fingerprint_a != fingerprint_b, "replacement server certificate reused original fingerprint")
            secrets_b_before = server_b.secrets()
            metrics["tlsNegative"] = {}
            metrics["tlsNegative"]["desktopChrome"] = chrome_negative(root, out, server_b.origin, fingerprint_a, fingerprint_b)
            metrics["tlsNegative"]["desktopFirefox"] = firefox_negative(root, out, server_b.origin, fingerprint_a, fingerprint_b)
            secrets_b_after = server_b.secrets()
            uploads_b = list((server_b.work / "uploads").glob("*.bin"))
            need(secrets_b_before == secrets_b_after and not uploads_b, "replacement rejection consumed PIN or uploaded data")
            metrics["tlsNegative"].update({"fingerprintA": fingerprint_a, "fingerprintB": fingerprint_b, "different": True, "serverBSecretsUnchanged": True, "serverBUploads": [], "peerDerBytes": len(peer_der_b)})
            tls_negative_details.update(metrics["tlsNegative"])
            write_json(out / "web-tls-02-negative-evidence.json", metrics["tlsNegative"])
            web["WEB-TLS-02"] = "Pass"
            server_b.stop()
            server_b = None
            server_a.stop()
            server_a = None
        metrics["serverDrain"] = "Pass"
    except Exception:
        metrics["failureTraceback"] = traceback.format_exc()
        (out / "failure-traceback.log").write_text(metrics["failureTraceback"], encoding="utf-8")
        if server_b is not None:
            try:
                server_b.stop()
            except Exception:
                pass
        if server_a is not None:
            try:
                server_a.stop()
            except Exception:
                pass
    finally:
        reap_adopted_children(5.0)
    git_after = git_snapshot(root)
    write_json(out / "git-after.json", git_after)
    head_unchanged = git_before.get("head") is not None and git_before.get("head") == git_after.get("head")
    branch_unchanged = git_before.get("branch") is not None and git_before.get("branch") == git_after.get("branch")
    metrics["gitInvariance"] = {
        "headBefore": git_before.get("head"),
        "headAfter": git_after.get("head"),
        "branchBefore": git_before.get("branch"),
        "branchAfter": git_after.get("branch"),
        "headUnchanged": head_unchanged,
        "branchUnchanged": branch_unchanged,
    }
    automatic_fail = any(status != "Pass" for status in web.values()) or any(subitems[name] != "Pass" for name in ("desktopChrome", "desktopFirefox")) or not head_unchanged or not branch_unchanged
    if manual_meta.get("present") is False:
        manual_meta["subitems"] = {name: {"status": "NotRun", "evidence": "No manual phone report supplied; no real Android/iOS device available in this run."} for name in ("androidChrome", "iosSafari")}
    manual_fail = manual_error is not None or any(subitems[name] == "Fail" for name in ("androidChrome", "iosSafari"))
    manual_pass = all(subitems[name] == "Pass" for name in ("androidChrome", "iosSafari"))
    if automatic_fail or manual_fail:
        state = "Fail"
    elif not manual_pass:
        state = "Blocked"
    else:
        state = "Pass"
    metrics["subitems"] = subitems
    metrics["web"] = web
    metrics["webEvidence"] = {"WEB-TLS-01": metrics.get("tls01", {}), "WEB-TLS-02": tls_negative_details, "WEB-AUTH-01": observed_web.get("WEB-AUTH-01", {}), "WEB-HTTP-01": observed_web.get("WEB-HTTP-01", {})}
    metrics["automaticComplete"] = not automatic_fail
    metrics["manualComplete"] = manual_pass
    not_covered: list[str] = []
    if subitems["androidChrome"] != "Pass":
        not_covered.append("Android Chrome real device")
    if subitems["iosSafari"] != "Pass":
        not_covered.append("iOS Safari real device")
    not_covered.extend(["native certificate details UI human cross-check", "non-Linux platforms"])
    metrics["notCovered"] = not_covered
    result_path = out / "result.json"
    result: dict[str, Any] = {"item": "P0-B4", "state": state, "platform": f"{platform.system().lower()}/{platform.machine()}", "metrics": metrics, "evidencePaths": [], "notCovered": metrics["notCovered"]}
    evidence_paths = sorted(str(path.resolve()) for path in out.iterdir() if path.is_file() and path != result_path)
    result["evidencePaths"] = evidence_paths
    write_json(result_path, result)
    exit_code = EXIT_CODES[state]
    summary = {"directCommand": f"/usr/bin/python3 -I docs/phase0/workspace/checks/P0-B4.py --root {root} --output-dir {out}", "directExitCode": exit_code, "directState": state, "subitems": subitems, "web": web, "metricsSummary": {"fingerprintA": metrics.get("tls01", {}).get("fingerprint"), "desktopChromeVersion": metrics.get("desktopChrome", {}).get("version"), "desktopFirefoxVersion": metrics.get("desktopFirefox", {}).get("version"), "chromeUploadSha256": metrics.get("desktopChrome", {}).get("upload", {}).get("sha256"), "firefoxUploadSha256": metrics.get("desktopFirefox", {}).get("upload", {}).get("sha256"), "lock": metrics.get("authHttp", {}).get("lock"), "http": metrics.get("authHttp", {}).get("http"), "tlsNegative": tls_negative_details, "serverDrain": metrics.get("serverDrain")}, "filesChanged": ["docs/phase0/workspace/checks/P0-B4.py", "docs/phase0/workspace/prototypes/m3a-https/src/lib.rs", "docs/phase0/workspace/prototypes/m3a-https/src/server.rs"], "notes": "Chrome/Firefox are real headless desktop browsers with isolated profiles. No phone manual report is present, so phone subitems are NotRun. Server Ready gained optional stopped/tasks receipt fields to verify graceful shutdown as required.", "resultPath": str(result_path.resolve())}
    summary_path = root / "target/phase0/b4-implementation-summary.json"
    write_json(summary_path, summary)
    return result, exit_code, summary_path


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--manual-report", type=Path, default=None)
    args = parser.parse_args()
    try:
        result, code, summary = run(args.root, args.output_dir, args.manual_report)
        print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
        print(json.dumps({"implementationSummary": str(summary.resolve()), "exitCode": code}, ensure_ascii=False, separators=(",", ":")))
        return code
    except Exception as error:
        traceback.print_exc()
        print(f"{type(error).__name__}: {error}", file=os.sys.stderr)
        return EXIT_CODES["Fail"]


if __name__ == "__main__":
    raise SystemExit(main())
