#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Black-box adversarial hardening check (P0-M9) against read-only m3a-https."""
import argparse
import base64
import datetime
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
import sys
import tempfile
import threading
import time
import traceback


ACK_TEXT = 'I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT'
WS_GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'
TOOLCHAIN_BIN = '/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin'
DEFAULT_OUTPUT_REL = Path('target/phase0/t004-runs/m9')


def need(ok, message):
    if not ok:
        raise AssertionError(message)


def sha256_file(path):
    with path.open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()


def read_proc_fd_count(pid):
    try:
        return sum(1 for _ in Path(f'/proc/{pid}/fd').iterdir())
    except FileNotFoundError:
        return 0


def read_proc_rss_kib(pid):
    try:
        text = Path(f'/proc/{pid}/status').read_text()
    except FileNotFoundError:
        return {}
    return {name: int(value) for name, value in re.findall(r'(VmRSS|VmHWM):\s+(\d+) kB', text)}


def open_handles_in(pid, directory):
    prefix = str(directory.resolve()) + '/'
    found = []
    try:
        entries = list(Path(f'/proc/{pid}/fd').iterdir())
    except FileNotFoundError:
        return found
    for fd in entries:
        try:
            target = os.readlink(fd)
        except OSError:
            continue
        if target.startswith(prefix) or target.startswith(str(directory) + '/'):
            found.append(target)
    return found


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def free_loopback_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def abort_socket_rst(sock):
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack('ii', 1, 0))
    except OSError:
        pass
    try:
        sock.close()
    except OSError:
        pass


def resolve_or_build_server(root, output_dir):
    proto_dir = root / 'docs/phase0/workspace/prototypes/m3a-https'
    tracked_sources = [
        proto_dir / 'Cargo.toml',
        proto_dir / 'Cargo.lock',
        proto_dir / 'panel.html',
        proto_dir / 'panel.js',
        proto_dir / 'src/lib.rs',
        proto_dir / 'src/server.rs',
        proto_dir / 'src/client.rs',
    ]
    newest_source_mtime = max(p.stat().st_mtime for p in tracked_sources if p.exists())
    candidates = [
        root / 'target/phase0/targets/m9-m3a/release/p0-m3a-server',
        root / 'target/phase0/b4-m3a-build/release/p0-m3a-server',
        root / 'target/phase0/m3a-build-dev/release/p0-m3a-server',
    ]
    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            if candidate.stat().st_mtime >= newest_source_mtime:
                return candidate, 'existing-up-to-date', sha256_file(candidate), None

    target_dir = root / 'target/phase0/targets/m9-m3a'
    cargo_home = root / 'target/phase0/cargo-home'
    target_dir.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env['PATH'] = f"{TOOLCHAIN_BIN}:{env.get('PATH', '')}"
    env['CARGO_HOME'] = str(cargo_home)
    env['CARGO_TARGET_DIR'] = str(target_dir)
    cmd = [
        'cargo',
        'build',
        '--release',
        '--locked',
        '--offline',
        '--bin',
        'p0-m3a-server',
        '--manifest-path',
        str(proto_dir / 'Cargo.toml'),
    ]
    build_log = output_dir / 'build.log'
    with build_log.open('w') as log:
        proc = subprocess.run(cmd, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=600)
    build_info = dict(argv=cmd, exitCode=proc.returncode, logPath=str(build_log))
    need(proc.returncode == 0, f'offline cargo build failed with exit {proc.returncode}')
    binary = target_dir / 'release/p0-m3a-server'
    need(binary.is_file() and os.access(binary, os.X_OK), 'built p0-m3a-server missing')
    return binary, 'built-offline', sha256_file(binary), build_info


class ManagedServer:
    def __init__(self, root, output_dir, binary, label, registry, http_port=None):
        self.root = root.resolve()
        self.output_dir = output_dir.resolve()
        self.binary = binary.resolve()
        self.label = label
        self.registry = registry
        self.http_port = http_port if http_port is not None else free_loopback_port()
        phase0_root = (self.root / 'target/phase0').resolve()
        base_parent = self.output_dir if self.output_dir.is_relative_to(phase0_root) else phase0_root
        base_parent.mkdir(parents=True, exist_ok=True)
        self.run_dir = Path(tempfile.mkdtemp(dir=base_parent, prefix=f'work-{label}-'))
        self.work_dir = self.run_dir / 'server'
        self.stdout_log = self.output_dir / f'{label}.server.stdout.log'
        self.stderr_log = self.output_dir / f'{label}.server.stderr.log'
        self.proc = None
        self.stderr_handle = None
        self.ready = None
        self.host = None
        self.port = None
        self.origin = None
        self.cert = None
        self.fingerprint = None
        self.ctx = None
        self.record = dict(label=label, httpPort=self.http_port)

    def __enter__(self):
        cmd = [
            str(self.binary),
            '--work-dir',
            str(self.work_dir),
            '--http-address',
            f'127.0.0.1:{self.http_port}',
        ]
        self.record['argv'] = cmd
        self.stderr_handle = self.stderr_log.open('w')
        self.proc = subprocess.Popen(
            cmd,
            cwd=self.root,
            stdout=subprocess.PIPE,
            stderr=self.stderr_handle,
        )
        self.record['pid'] = self.proc.pid
        self.registry.append(self.record)
        try:
            need(select.select([self.proc.stdout], [], [], 10)[0], f'{self.label}: server ready timeout')
            ready_line = self.proc.stdout.readline()
            self.stdout_log.write_bytes(ready_line)
            event = json.loads(ready_line)
            need(event.get('event') == 'ready', f'{self.label}: unexpected ready event {event}')
            self.ready = json.loads((self.work_dir / 'ready.json').read_text())
            need(self.ready['pid'] == self.proc.pid, f'{self.label}: pid mismatch')
            self.host = self.ready['host']
            self.port = int(self.host.split(':')[1])
            self.origin = self.ready['origin']
            self.cert = (self.work_dir / 'certificate.der').read_bytes()
            self.fingerprint = hashlib.sha256(self.cert).hexdigest()
            need(self.fingerprint == self.ready['fingerprint_sha256_der'], f'{self.label}: cert fingerprint mismatch')
            self.ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
            self.ctx.load_verify_locations(cadata=self.cert)
            self.record.update(address=self.host, origin=self.origin)
            return self
        except Exception:
            self.stop(strict=False)
            raise

    def __exit__(self, exc_type, exc, tb):
        self.stop(strict=(exc_type is None))
        return False

    def secrets(self):
        data = json.loads((self.work_dir / 'secrets.json').read_text())
        need(re.fullmatch(r'[0-9]{6}', data['pin']) is not None, f'{self.label}: malformed secrets.json pin')
        return data

    def ready_json(self):
        return json.loads((self.work_dir / 'ready.json').read_text())

    def stop(self, strict=True):
        if self.proc is None:
            return
        start = time.monotonic()
        rest = b''
        timed_out = False
        try:
            if self.proc.poll() is None:
                self.proc.send_signal(signal.SIGTERM)
                try:
                    rest = self.proc.communicate(timeout=12)[0]
                except subprocess.TimeoutExpired:
                    timed_out = True
                    self.proc.kill()
                    rest = self.proc.communicate()[0]
            else:
                rest = self.proc.stdout.read() if self.proc.stdout else b''
        finally:
            if self.stderr_handle is not None:
                self.stderr_handle.close()
                self.stderr_handle = None
        elapsed_ms = round((time.monotonic() - start) * 1000, 3)
        if rest:
            with self.stdout_log.open('ab') as handle:
                handle.write(rest)
        stopped_event = None
        if rest.strip():
            try:
                stopped_event = json.loads(rest.strip().splitlines()[-1])
            except json.JSONDecodeError:
                stopped_event = dict(raw=rest.decode('utf-8', errors='replace'))
        ready_after = None
        ready_file = self.work_dir / 'ready.json'
        if ready_file.is_file():
            try:
                ready_after = json.loads(ready_file.read_text())
            except json.JSONDecodeError:
                ready_after = None
        alive_after = pid_alive(self.proc.pid)
        self.record.update(
            exitCode=self.proc.returncode,
            stopTimedOut=timed_out,
            stopElapsedMs=elapsed_ms,
            stopEvent=stopped_event,
            readyStopped=ready_after.get('stopped') if isinstance(ready_after, dict) else None,
            readyTasks=ready_after.get('tasks') if isinstance(ready_after, dict) else None,
            aliveAfterStop=alive_after,
            cleanStop=(
                not timed_out
                and self.proc.returncode == 0
                and stopped_event == {'event': 'stopped', 'tasks': 0}
                and isinstance(ready_after, dict)
                and ready_after.get('stopped') is True
                and ready_after.get('tasks') == 0
                and not alive_after
            ),
        )
        shutil.rmtree(self.run_dir, ignore_errors=True)
        self.proc = None
        if strict:
            need(self.record['cleanStop'], f'{self.label}: unclean stop: {self.record}')


def https_request(server, method, path, body=None, token=None, headers=None, timeout=5.0):
    hdrs = {'Origin': server.origin}
    if token is not None:
        hdrs['Authorization'] = f'Bearer {token}'
    if headers:
        hdrs.update(headers)
    payload = body.encode('utf-8') if isinstance(body, str) else body
    start = time.monotonic()
    conn = http.client.HTTPSConnection('127.0.0.1', server.port, context=server.ctx, timeout=timeout)
    try:
        conn.request(method, path, payload, hdrs)
        resp = conn.getresponse()
        data = resp.read()
        elapsed_ms = round((time.monotonic() - start) * 1000, 3)
        return dict(
            status=resp.status,
            headers={k.lower(): v for k, v in resp.getheaders()},
            body=data,
            elapsedMs=elapsed_ms,
        )
    finally:
        conn.close()


def login_with_pin(server, pin):
    resp = https_request(server, 'POST', '/pin', body=pin)
    need(resp['status'] == 200, f'expected login 200, got {resp["status"]}')
    data = json.loads(resp['body'])
    return data['token'], data['generation']


def parse_http_head(raw_head):
    lines = raw_head.split(b'\r\n')
    status_line = lines[0].decode('latin-1', errors='replace') if lines else ''
    match = re.match(r'^HTTP/\d+\.\d+\s+(\d{3})(?:\s|$)', status_line)
    status = int(match.group(1)) if match else None
    headers = []
    for line in lines[1:]:
        if b':' in line:
            name, value = line.split(b':', 1)
            headers.append((name.decode('latin-1').strip().lower(), value.decode('latin-1').strip()))
    return status, status_line, headers


def raw_tls_exchange(server, raw_bytes, timeout=5.0, keep_open=False):
    start = time.monotonic()
    tcp = None
    tls = None
    try:
        tcp = socket.create_connection(('127.0.0.1', server.port), timeout=timeout)
        tls = server.ctx.wrap_socket(tcp, server_hostname='127.0.0.1')
        tls.settimeout(timeout)
        tls.sendall(raw_bytes)
        buf = bytearray()
        while b'\r\n\r\n' not in buf and len(buf) < 65536:
            chunk = tls.recv(4096)
            if not chunk:
                break
            buf.extend(chunk)
        if b'\r\n\r\n' not in buf:
            elapsed_ms = round((time.monotonic() - start) * 1000, 3)
            if not keep_open:
                tls.close()
                tls = None
            return dict(
                status=None,
                statusLine='',
                headers=[],
                body=bytes(buf),
                eofWithoutResponse=(len(buf) == 0),
                error=None,
                elapsedMs=elapsed_ms,
                socket=tls if keep_open else None,
            )
        sep = buf.index(b'\r\n\r\n')
        head = bytes(buf[:sep])
        rest = bytes(buf[sep + 4:])
        status, status_line, headers = parse_http_head(head)
        content_len = None
        for k, v in headers:
            if k == 'content-length':
                try:
                    content_len = int(v)
                except ValueError:
                    pass
        if not keep_open and status not in (101, 204):
            body_buf = bytearray(rest)
            if content_len is not None:
                while len(body_buf) < content_len:
                    chunk = tls.recv(4096)
                    if not chunk:
                        break
                    body_buf.extend(chunk)
            elif content_len is None and not any(k == 'transfer-encoding' for k, _ in headers):
                tls.settimeout(0.25)
                while len(body_buf) < 65536:
                    try:
                        chunk = tls.recv(4096)
                    except (TimeoutError, socket.timeout):
                        break
                    if not chunk:
                        break
                    body_buf.extend(chunk)
            rest = bytes(body_buf)
        elapsed_ms = round((time.monotonic() - start) * 1000, 3)
        if not keep_open:
            tls.close()
            tls = None
        return dict(
            status=status,
            statusLine=status_line,
            headers=headers,
            body=rest,
            eofWithoutResponse=False,
            error=None,
            elapsedMs=elapsed_ms,
            socket=tls if keep_open else None,
        )
    except Exception as exc:
        elapsed_ms = round((time.monotonic() - start) * 1000, 3)
        if tls is not None:
            try:
                tls.close()
            except OSError:
                pass
        elif tcp is not None:
            try:
                tcp.close()
            except OSError:
                pass
        return dict(
            status=None,
            statusLine='',
            headers=[],
            body=b'',
            eofWithoutResponse=False,
            error=f'{type(exc).__name__}: {exc}',
            elapsedMs=elapsed_ms,
            socket=None,
        )


def ws_connect(server, token, include_origin=True, timeout=5.0):
    key = base64.b64encode(os.urandom(16)).decode('ascii')
    expected_accept = base64.b64encode(hashlib.sha1((key + WS_GUID).encode('ascii')).digest()).decode('ascii')
    lines = [
        'GET /ws HTTP/1.1',
        f'Host: {server.host}',
    ]
    if include_origin:
        lines.append(f'Origin: {server.origin}')
    lines.extend([
        'Connection: Upgrade',
        'Upgrade: websocket',
        'Sec-WebSocket-Version: 13',
        f'Sec-WebSocket-Key: {key}',
        f'Sec-WebSocket-Protocol: p0, p0-token.{token}',
        '',
        '',
    ])
    raw = '\r\n'.join(lines).encode('latin-1')
    res = raw_tls_exchange(server, raw, timeout=timeout, keep_open=True)
    if res['status'] != 101 and res['socket'] is not None:
        res['socket'].close()
        res['socket'] = None
    if res['status'] == 101:
        hdr_map = dict(res['headers'])
        res['validAccept'] = hdr_map.get('sec-websocket-accept') == expected_accept
        res['selectedProtocol'] = hdr_map.get('sec-websocket-protocol')
    return res


def ws_send_text(sock, text):
    payload = text.encode('utf-8')
    mask = os.urandom(4)
    header = bytearray([0x81])
    length = len(payload)
    if length < 126:
        header.append(0x80 | length)
    elif length < 65536:
        header.append(0x80 | 126)
        header.extend(struct.pack('!H', length))
    else:
        header.append(0x80 | 127)
        header.extend(struct.pack('!Q', length))
    header.extend(mask)
    masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
    sock.sendall(bytes(header) + masked)


class WsReader:
    def __init__(self, sock, initial=b''):
        self.sock = sock
        self.buf = bytearray(initial)

    def read_exact(self, n, timeout=2.0):
        deadline = time.monotonic() + timeout
        while len(self.buf) < n:
            remain = deadline - time.monotonic()
            if remain <= 0:
                raise TimeoutError('ws read timeout')
            self.sock.settimeout(remain)
            chunk = self.sock.recv(max(4096, n - len(self.buf)))
            if not chunk:
                return None
            self.buf.extend(chunk)
        out = bytes(self.buf[:n])
        del self.buf[:n]
        return out

    def recv_frame(self, timeout=2.0):
        head = self.read_exact(2, timeout=timeout)
        if head is None:
            return ('eof', None)
        opcode = head[0] & 0x0F
        masked = (head[1] & 0x80) != 0
        length = head[1] & 0x7F
        if length == 126:
            ext = self.read_exact(2, timeout=timeout)
            if ext is None:
                return ('eof', None)
            length = struct.unpack('!H', ext)[0]
        elif length == 127:
            ext = self.read_exact(8, timeout=timeout)
            if ext is None:
                return ('eof', None)
            length = struct.unpack('!Q', ext)[0]
        mask = self.read_exact(4, timeout=timeout) if masked else None
        if masked and mask is None:
            return ('eof', None)
        payload = self.read_exact(length, timeout=timeout) if length else b''
        if payload is None:
            return ('eof', None)
        if mask is not None:
            payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        if opcode == 0x1:
            return ('text', payload.decode('utf-8', errors='replace'))
        if opcode == 0x8:
            code = struct.unpack('!H', payload[:2])[0] if len(payload) >= 2 else None
            return ('close', code)
        if opcode == 0x9:
            return ('ping', payload)
        if opcode == 0xA:
            return ('pong', payload)
        return (f'opcode_{opcode}', payload)


def case_concurrent_wrong_pin_race(root, output_dir, binary, servers):
    case = dict(name='concurrent_wrong_pin_race', state='Fail')
    with ManagedServer(root, output_dir, binary, 'c1-pin-race', servers) as srv:
        initial = srv.secrets()
        old_token, gen_before = login_with_pin(srv, initial['pin'])
        auth_before = https_request(srv, 'GET', '/authorized', token=old_token)
        need(auth_before['status'] == 204, f'pre-race authorized expected 204, got {auth_before["status"]}')

        current = srv.secrets()
        wrong_pin = f"{(int(current['pin']) + 1) % 1000000:06d}"
        req_bytes = (
            f'POST /pin HTTP/1.1\r\n'
            f'Host: {srv.host}\r\n'
            f'Origin: {srv.origin}\r\n'
            f'Content-Type: text/plain\r\n'
            f'Content-Length: 6\r\n'
            f'Connection: close\r\n\r\n'
            f'{wrong_pin}'
        ).encode('latin-1')

        barrier = threading.Barrier(10, timeout=5.0)
        results = [None] * 10
        pre_socks = []
        try:
            for _ in range(10):
                tcp = socket.create_connection(('127.0.0.1', srv.port), timeout=5.0)
                tls = srv.ctx.wrap_socket(tcp, server_hostname='127.0.0.1')
                tls.settimeout(5.0)
                pre_socks.append(tls)

            def worker(idx, tls_sock):
                start = None
                try:
                    barrier.wait()
                    start = time.monotonic()
                    tls_sock.sendall(req_bytes)
                    buf = bytearray()
                    while b'\r\n\r\n' not in buf and len(buf) < 16384:
                        chunk = tls_sock.recv(4096)
                        if not chunk:
                            break
                        buf.extend(chunk)
                    elapsed_ms = round((time.monotonic() - start) * 1000, 3)
                    status = parse_http_head(bytes(buf))[0] if buf else None
                    results[idx] = dict(index=idx, status=status, elapsedMs=elapsed_ms, error=None)
                except Exception as exc:
                    elapsed_ms = round((time.monotonic() - (start or time.monotonic())) * 1000, 3)
                    results[idx] = dict(index=idx, status=None, elapsedMs=elapsed_ms, error=f'{type(exc).__name__}: {exc}')
                finally:
                    try:
                        tls_sock.close()
                    except OSError:
                        pass

            threads = [threading.Thread(target=worker, args=(i, pre_socks[i])) for i in range(10)]
            for t in threads:
                t.start()
            for t in threads:
                t.join(timeout=10.0)
        finally:
            for s in pre_socks:
                try:
                    s.close()
                except OSError:
                    pass

        statuses = [r['status'] for r in results]
        count_401 = statuses.count(401)
        count_423 = statuses.count(423)
        count_500 = statuses.count(500)
        errors = [r for r in results if r['error'] is not None or r['status'] not in (401, 423)]

        after = srv.secrets()
        eleventh = https_request(srv, 'POST', '/pin', body=after['pin'])
        old_token_after = https_request(srv, 'GET', '/authorized', token=old_token)
        alive = srv.proc.poll() is None

        case.update(
            genBefore=gen_before,
            genAfter=after['generation'],
            tokenRotated=(after['token'] != old_token),
            concurrentStatuses=statuses,
            count401=count_401,
            count423=count_423,
            count500=count_500,
            errorCount=len(errors),
            timingsMs=[r['elapsedMs'] for r in results],
            eleventhValidPinStatus=eleventh['status'],
            oldTokenAfterLockStatus=old_token_after['status'],
            serverAlive=alive,
        )
        ok = (
            alive
            and count_500 == 0
            and len(errors) == 0
            and count_401 == 4
            and count_423 == 6
            and after['generation'] == gen_before + 1
            and after['token'] != old_token
            and eleventh['status'] == 423
            and old_token_after['status'] == 403
        )
        if not ok:
            case['failures'] = dict(
                results=results,
                eleventhValidPinStatus=eleventh['status'],
                oldTokenAfterLockStatus=old_token_after['status'],
            )
        case['state'] = 'Pass' if ok else 'Fail'
    return case


def case_host_origin_and_header_smuggling(root, output_dir, binary, servers):
    case = dict(name='host_origin_and_header_smuggling', state='Fail')
    with ManagedServer(root, output_dir, binary, 'c2-headers', servers) as srv:
        initial = srv.secrets()
        valid_pin = initial['pin']
        gen_before = initial['generation']
        wrong_pin = f"{(int(valid_pin) + 1) % 1000000:06d}"

        probes = [
            (
                'forged_host_pin',
                f'POST /pin HTTP/1.1\r\nHost: evil.invalid\r\nOrigin: {srv.origin}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'forged_host_health',
                'GET /health HTTP/1.1\r\nHost: evil.invalid\r\nConnection: close\r\n\r\n',
                (400, 403),
            ),
            (
                'forged_origin_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: https://evil.invalid\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'null_origin_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: null\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'missing_origin_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'forged_origin_wrong_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: https://evil.invalid\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{wrong_pin}',
                (400, 403),
            ),
            (
                'dual_host_distinct_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nHost: evil.invalid\r\nOrigin: {srv.origin}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'dual_host_same_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nHost: {srv.host}\r\nOrigin: {srv.origin}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'dual_origin_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: {srv.origin}\r\nOrigin: https://evil.invalid\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'crlf_request_line_split_pin',
                f'POST /pin\r\nX-Smuggled: 1 HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: {srv.origin}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'bare_cr_request_line',
                f'GET /health\rX-Smuggled: 1 HTTP/1.1\r\nHost: {srv.host}\r\nConnection: close\r\n\r\n',
                (400, 403),
            ),
            (
                'bare_lf_request_line',
                f'GET /health\nX-Smuggled: 1 HTTP/1.1\r\nHost: {srv.host}\r\nConnection: close\r\n\r\n',
                (400, 403),
            ),
            (
                'dual_cl_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: {srv.origin}\r\nContent-Length: 6\r\nContent-Length: 5\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'te_cl_get_health',
                f'GET /health HTTP/1.1\r\nHost: {srv.host}\r\nContent-Length: 6\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n',
                (400, 403),
            ),
            (
                'te_cl_smuggle_pin',
                f'POST /pin HTTP/1.1\r\nHost: {srv.host}\r\nOrigin: {srv.origin}\r\nContent-Length: 6\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{valid_pin}',
                (400, 403),
            ),
            (
                'ws_missing_origin_dummy_token',
                (
                    f'GET /ws HTTP/1.1\r\nHost: {srv.host}\r\nConnection: Upgrade\r\n'
                    f'Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n'
                    f'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n'
                    f'Sec-WebSocket-Protocol: p0, p0-token.dummy\r\n\r\n'
                ),
                (400, 403),
            ),
        ]

        probe_records = []
        all_probes_ok = True
        for name, raw_req, allowed in probes:
            res = raw_tls_exchange(srv, raw_req.encode('latin-1'), timeout=5.0)
            ok = res['status'] in allowed
            if not ok:
                all_probes_ok = False
            rec = dict(
                probe=name,
                expected=list(allowed),
                status=res['status'],
                statusLine=res['statusLine'],
                elapsedMs=res['elapsedMs'],
                error=res['error'],
                passed=ok,
            )
            if not ok:
                rec['reproRequest'] = raw_req.replace(valid_pin, '<VALID_PIN>').replace(wrong_pin, '<WRONG_PIN>')
            probe_records.append(rec)

        after_probes = srv.secrets()
        pin_unchanged = (after_probes['pin'] == valid_pin and after_probes['generation'] == gen_before)

        health = https_request(srv, 'GET', '/health')
        login_resp = https_request(srv, 'POST', '/pin', body=valid_pin)
        login_ok = (login_resp['status'] == 200)
        ws_missing_origin_valid_token = None
        pin_consumed_after_legit = False
        te_cl_complete_chunk = None
        if login_ok:
            login_json = json.loads(login_resp['body'])
            token = login_json['token']
            post_login_pin = srv.secrets()['pin']
            pin_consumed_after_legit = (post_login_pin != valid_pin)
            ws_res = ws_connect(srv, token, include_origin=False)
            ws_missing_origin_valid_token = dict(
                status=ws_res['status'],
                statusLine=ws_res['statusLine'],
                elapsedMs=ws_res['elapsedMs'],
                passed=ws_res['status'] in (400, 403),
            )
            if ws_res['socket'] is not None:
                ws_res['socket'].close()

            # Prove whether ambiguous Transfer-Encoding + Content-Length is accepted & consumes the fresh PIN.
            raw_te_cl_chunk = (
                f'POST /pin HTTP/1.1\r\n'
                f'Host: {srv.host}\r\n'
                f'Origin: {srv.origin}\r\n'
                f'Content-Length: 6\r\n'
                f'Transfer-Encoding: chunked\r\n'
                f'Connection: close\r\n\r\n'
                f'6\r\n{post_login_pin}\r\n0\r\n\r\n'
            )
            chunk_res = raw_tls_exchange(srv, raw_te_cl_chunk.encode('latin-1'), timeout=5.0)
            pin_after_te_cl = srv.secrets()['pin']
            chunk_ok = chunk_res['status'] in (400, 403)
            if not chunk_ok:
                all_probes_ok = False
            te_cl_complete_chunk = dict(
                probe='te_cl_complete_chunk_pin',
                expected=[400, 403],
                status=chunk_res['status'],
                statusLine=chunk_res['statusLine'],
                elapsedMs=chunk_res['elapsedMs'],
                error=chunk_res['error'],
                pinConsumedByAmbiguousRequest=(pin_after_te_cl != post_login_pin),
                passed=chunk_ok,
            )
            if not chunk_ok:
                te_cl_complete_chunk['reproRequest'] = raw_te_cl_chunk.replace(post_login_pin, '<VALID_PIN>')

        ws_valid_token_ok = bool(ws_missing_origin_valid_token and ws_missing_origin_valid_token['passed'])
        failed_probes = [p['probe'] for p in probe_records if not p['passed']]
        if te_cl_complete_chunk and not te_cl_complete_chunk['passed']:
            failed_probes.append(te_cl_complete_chunk['probe'])
        core_probes_ok = all(
            p['passed'] for p in probe_records if not p['probe'].startswith('te_cl_')
        ) and ws_valid_token_ok and pin_unchanged and login_ok and pin_consumed_after_legit
        findings = []
        if any(name.startswith('te_cl_') for name in failed_probes):
            findings.append(dict(
                id='M3A-HTTP-TE-CL-001',
                severity='medium',
                category='RFC 9112 §6.3 ambiguous Transfer-Encoding + Content-Length & missing HTTP body-read timeout',
                affectedProbes=[name for name in failed_probes if name.startswith('te_cl_')],
                summary=(
                    'm3a-https boundary() accepts requests with both Content-Length and Transfer-Encoding: chunked '
                    'instead of rejecting with 400 Bad Request, ignores CL in favor of chunked decoding (hyper default), '
                    'accepts complete chunked POST /pin with 200 OK (consuming PIN), accepts GET /health with 200 OK, '
                    'and hangs past client timeout on incomplete chunked body (no HTTP body-read timeout).'
                ),
            ))
        case.update(
            probes=probe_records,
            coreSpecifiedProbesPassed=core_probes_ok,
            pinUnchangedBeforeLegitLogin=pin_unchanged,
            healthStatus=health['status'],
            healthSecurityHeaders=dict(
                cacheControl=health['headers'].get('cache-control'),
                xContentTypeOptions=health['headers'].get('x-content-type-options'),
            ),
            legitLoginStatus=login_resp['status'],
            pinConsumedAfterLegitLogin=pin_consumed_after_legit,
            wsMissingOriginWithValidToken=ws_missing_origin_valid_token,
            teClCompleteChunkPin=te_cl_complete_chunk,
            securityFindings=findings,
            serverAlive=(srv.proc.poll() is None),
        )
        ok = (
            all_probes_ok
            and pin_unchanged
            and health['status'] == 200
            and login_ok
            and pin_consumed_after_legit
            and ws_valid_token_ok
            and srv.proc.poll() is None
        )
        case['state'] = 'Pass' if ok else 'Fail'
    return case


def attempt_health_expect_shed(server, timeout=2.0):
    start = time.monotonic()
    try:
        resp = https_request(server, 'GET', '/health', timeout=timeout)
        elapsed_ms = round((time.monotonic() - start) * 1000, 3)
        return dict(shed=False, status=resp['status'], error=None, elapsedMs=elapsed_ms)
    except Exception as exc:
        elapsed_ms = round((time.monotonic() - start) * 1000, 3)
        return dict(shed=True, status=None, error=f'{type(exc).__name__}: {exc}', elapsedMs=elapsed_ms)


def recover_health(server, budget_sec=1.0):
    start = time.monotonic()
    attempts = 0
    last_err = None
    first_ok = None
    while time.monotonic() - start < budget_sec:
        attempts += 1
        try:
            resp = https_request(server, 'GET', '/health', timeout=1.0)
            elapsed_ms = round((time.monotonic() - start) * 1000, 3)
            if first_ok is None:
                first_ok = (resp['status'] == 200)
            if resp['status'] == 200 and resp['body'] == b'p0-m3a-https':
                return dict(ok=True, status=200, attempts=attempts, firstAttemptOk=first_ok, elapsedMs=elapsed_ms, error=None)
            last_err = f'status={resp["status"]} body={resp["body"]!r}'
        except Exception as exc:
            if first_ok is None:
                first_ok = False
            last_err = f'{type(exc).__name__}: {exc}'
        time.sleep(0.01)
    return dict(
        ok=False,
        status=None,
        attempts=attempts,
        firstAttemptOk=first_ok,
        elapsedMs=round((time.monotonic() - start) * 1000, 3),
        error=last_err,
    )


def case_tls_semaphore_hol_isolation(root, output_dir, binary, servers):
    case = dict(name='tls_semaphore_hol_isolation', state='Fail')
    with ManagedServer(root, output_dir, binary, 'c3-tls-hol', servers) as srv:
        base_health = https_request(srv, 'GET', '/health')
        need(base_health['status'] == 200, 'baseline health failed')
        time.sleep(0.05)
        fd_before = read_proc_fd_count(srv.proc.pid)
        rss_before = read_proc_rss_kib(srv.proc.pid)

        stalled = []
        try:
            for _ in range(15):
                stalled.append(socket.create_connection(('127.0.0.1', srv.port), timeout=5.0))
            time.sleep(0.08)
            health_15 = https_request(srv, 'GET', '/health', timeout=2.0)

            stalled.append(socket.create_connection(('127.0.0.1', srv.port), timeout=5.0))
            time.sleep(0.10)
            fd_at_16 = read_proc_fd_count(srv.proc.pid)
            rss_at_16 = read_proc_rss_kib(srv.proc.pid)
            probe_17th = attempt_health_expect_shed(srv, timeout=2.0)
            alive_during_16 = (srv.proc.poll() is None)
        finally:
            for s in stalled:
                try:
                    s.close()
                except OSError:
                    pass
            stalled.clear()

        recovery_after_close = recover_health(srv, budget_sec=1.0)

        # Verify 5s handshake timeout evicts stalled peers even if client keeps sockets open.
        stalled_timeout = []
        try:
            for _ in range(16):
                stalled_timeout.append(socket.create_connection(('127.0.0.1', srv.port), timeout=5.0))
            t0 = time.monotonic()
            time.sleep(0.10)
            shed_before_timeout = attempt_health_expect_shed(srv, timeout=2.0)
            remain = max(0.0, 5.25 - (time.monotonic() - t0))
            time.sleep(remain)
            recovery_while_open = recover_health(srv, budget_sec=1.5)
            recovery_while_open['waitSec'] = round(time.monotonic() - t0, 3)
        finally:
            for s in stalled_timeout:
                try:
                    s.close()
                except OSError:
                    pass
            stalled_timeout.clear()

        deadline = time.monotonic() + 0.5
        fd_after = read_proc_fd_count(srv.proc.pid)
        while fd_after > fd_before + 2 and time.monotonic() < deadline:
            time.sleep(0.02)
            fd_after = read_proc_fd_count(srv.proc.pid)
        rss_after = read_proc_rss_kib(srv.proc.pid)
        alive_after = (srv.proc.poll() is None)

        case.update(
            baselineHealthStatus=base_health['status'],
            baselineHealthMs=base_health['elapsedMs'],
            healthWith15Stalled=dict(status=health_15['status'], elapsedMs=health_15['elapsedMs']),
            probe17thWith16Stalled=probe_17th,
            aliveDuring16Stalled=alive_during_16,
            recoveryAfterClose=recovery_after_close,
            timeoutEviction=dict(
                shedBeforeTimeout=shed_before_timeout,
                recoveryWhileSocketsStillOpen=recovery_while_open,
            ),
            fdCount=dict(before=fd_before, at16Stalled=fd_at_16, after=fd_after, delta=fd_after - fd_before),
            rssKiB=dict(before=rss_before, at16Stalled=rss_at_16, after=rss_after),
            serverAlive=alive_after,
        )
        ok = (
            health_15['status'] == 200
            and health_15['elapsedMs'] < 1000
            and probe_17th['shed']
            and probe_17th['elapsedMs'] < 1000
            and alive_during_16
            and recovery_after_close['ok']
            and recovery_after_close['elapsedMs'] < 1000
            and shed_before_timeout['shed']
            and shed_before_timeout['elapsedMs'] < 1000
            and recovery_while_open['ok']
            and fd_after <= fd_before + 2
            and alive_after
        )
        case['state'] = 'Pass' if ok else 'Fail'
    return case


def case_ws_rapid_abort_and_generation_kick(root, output_dir, binary, servers):
    case = dict(name='ws_rapid_abort_and_generation_kick', state='Fail')
    with ManagedServer(root, output_dir, binary, 'c4-ws-kick', servers) as srv:
        initial = srv.secrets()
        old_token, gen_before = login_with_pin(srv, initial['pin'])

        rapid_cycles = 20
        rapid_ok = 0
        rapid_failures = []
        rapid_start = time.monotonic()
        for i in range(rapid_cycles):
            res = ws_connect(srv, old_token, include_origin=True, timeout=5.0)
            if res['status'] != 101 or not res.get('validAccept') or res.get('selectedProtocol') != 'p0':
                rapid_failures.append(dict(cycle=i, stage='upgrade', status=res['status'], error=res['error']))
                if res['socket'] is not None:
                    abort_socket_rst(res['socket'])
                continue
            sock = res['socket']
            try:
                if i % 2 == 1:
                    reader = WsReader(sock, initial=res['body'])
                    payload = f'probe-{i}'
                    ws_send_text(sock, payload)
                    kind, value = reader.recv_frame(timeout=2.0)
                    if kind != 'text' or value != payload:
                        rapid_failures.append(dict(cycle=i, stage='echo', kind=kind, value=repr(value)))
                        continue
                rapid_ok += 1
            except Exception as exc:
                rapid_failures.append(dict(cycle=i, stage='echo', error=f'{type(exc).__name__}: {exc}'))
            finally:
                abort_socket_rst(sock)
        rapid_elapsed_ms = round((time.monotonic() - rapid_start) * 1000, 3)

        active = ws_connect(srv, old_token, include_origin=True, timeout=5.0)
        need(active['status'] == 101 and active.get('validAccept'), f'persistent WS upgrade failed: {active["status"]}')
        active_sock = active['socket']
        try:
            reader = WsReader(active_sock, initial=active['body'])
            ws_send_text(active_sock, 'before-rotation')
            kind, value = reader.recv_frame(timeout=2.0)
            need(kind == 'text' and value == 'before-rotation', f'persistent WS pre-rotation echo failed: {kind} {value!r}')

            current = srv.secrets()
            wrong_pin = f"{(int(current['pin']) + 1) % 1000000:06d}"
            rotation_statuses = []
            kick_start = None
            for idx in range(5):
                if idx == 4:
                    kick_start = time.monotonic()
                resp = https_request(srv, 'POST', '/pin', body=wrong_pin)
                rotation_statuses.append(resp['status'])

            rotated = srv.secrets()
            gen_after = rotated['generation']
            fresh_token = rotated['token']

            kick_frames = []
            kicked = False
            while time.monotonic() - kick_start < 2.0:
                try:
                    kind, value = reader.recv_frame(timeout=1.5)
                except (ConnectionResetError, BrokenPipeError, ssl.SSLError) as exc:
                    kick_frames.append(dict(kind='reset', detail=f'{type(exc).__name__}: {exc}'))
                    kicked = True
                    break
                except TimeoutError:
                    kick_frames.append(dict(kind='timeout', detail=None))
                    break
                kick_frames.append(dict(kind=kind, detail=value))
                if kind in ('close', 'eof'):
                    kicked = True
                    break
            kick_elapsed_ms = round((time.monotonic() - kick_start) * 1000, 3)
        finally:
            try:
                active_sock.close()
            except OSError:
                pass

        old_ws_retry = ws_connect(srv, old_token, include_origin=True, timeout=5.0)
        if old_ws_retry['socket'] is not None:
            old_ws_retry['socket'].close()
        old_auth_retry = https_request(srv, 'GET', '/authorized', token=old_token)
        fresh_ws_while_locked = ws_connect(srv, fresh_token, include_origin=True, timeout=5.0)
        if fresh_ws_while_locked['socket'] is not None:
            fresh_ws_while_locked['socket'].close()

        case.update(
            rapidAbortCycles=rapid_cycles,
            rapidAbortSucceeded=rapid_ok,
            rapidAbortElapsedMs=rapid_elapsed_ms,
            rapidAbortFailures=rapid_failures,
            rotationStatuses=rotation_statuses,
            genBefore=gen_before,
            genAfter=gen_after,
            tokenRotated=(fresh_token != old_token),
            activeOldWsKicked=kicked,
            kickElapsedMs=kick_elapsed_ms,
            kickEvents=kick_frames,
            oldTokenNewWsStatus=old_ws_retry['status'],
            oldTokenAuthorizedStatus=old_auth_retry['status'],
            freshTokenWsWhileLockedStatus=fresh_ws_while_locked['status'],
            serverAlive=(srv.proc.poll() is None),
        )
        ok = (
            rapid_ok == rapid_cycles
            and not rapid_failures
            and rotation_statuses == [401, 401, 401, 401, 423]
            and gen_after == gen_before + 1
            and fresh_token != old_token
            and kicked
            and kick_elapsed_ms <= 1000
            and old_ws_retry['status'] == 403
            and old_auth_retry['status'] == 403
            and fresh_ws_while_locked['status'] == 403
            and srv.proc.poll() is None
        )
        case['state'] = 'Pass' if ok else 'Fail'
    return case


def check_tcp_refused(port, timeout=1.5):
    start = time.monotonic()
    try:
        with socket.create_connection(('127.0.0.1', port), timeout=timeout):
            return dict(refused=False, error=None, elapsedMs=round((time.monotonic() - start) * 1000, 3))
    except ConnectionRefusedError:
        return dict(refused=True, error='ConnectionRefusedError', elapsedMs=round((time.monotonic() - start) * 1000, 3))
    except OSError as exc:
        return dict(refused=False, error=f'{type(exc).__name__}: {exc}', elapsedMs=round((time.monotonic() - start) * 1000, 3))


def case_http_compat_ack_and_immediate_close(root, output_dir, binary, servers):
    case = dict(name='http_compat_ack_and_immediate_close', state='Fail')
    http_port = free_loopback_port()
    with ManagedServer(root, output_dir, binary, 'c5-http-compat', servers, http_port=http_port) as srv:
        ready_initial = srv.ready_json()
        default_closed = check_tcp_refused(http_port)

        token, _ = login_with_pin(srv, srv.secrets()['pin'])

        def call_compat(enabled, ack, use_token=True):
            body = json.dumps(dict(enabled=enabled, acknowledgement=ack))
            return https_request(
                srv,
                'POST',
                '/compat',
                body=body,
                token=(token if use_token else None),
                headers={'Content-Type': 'application/json'},
            )

        no_auth = call_compat(True, ACK_TEXT, use_token=False)
        refused_no_auth = check_tcp_refused(http_port)
        empty_ack = call_compat(True, '')
        refused_empty_ack = check_tcp_refused(http_port)
        wrong_ack = call_compat(True, 'WRONG_ACK')
        refused_wrong_ack = check_tcp_refused(http_port)
        lower_ack = call_compat(True, ACK_TEXT.lower())
        refused_lower_ack = check_tcp_refused(http_port)

        enable_ok = call_compat(True, ACK_TEXT)
        enable_json = json.loads(enable_ok['body']) if enable_ok['status'] == 200 else None
        ready_enabled = srv.ready_json()

        http_health_status = None
        http_health_body = b''
        http_compat_on_plain_status = None
        if enable_ok['status'] == 200:
            conn = http.client.HTTPConnection('127.0.0.1', http_port, timeout=3.0)
            try:
                conn.request('GET', '/health', headers={'Host': f'127.0.0.1:{http_port}'})
                resp = conn.getresponse()
                http_health_status = resp.status
                http_health_body = resp.read()
            finally:
                conn.close()
            conn = http.client.HTTPConnection('127.0.0.1', http_port, timeout=3.0)
            try:
                conn.request(
                    'POST',
                    '/compat',
                    json.dumps(dict(enabled=True, acknowledgement=ACK_TEXT)),
                    {
                        'Host': f'127.0.0.1:{http_port}',
                        'Origin': f'http://127.0.0.1:{http_port}',
                        'Authorization': f'Bearer {token}',
                        'Content-Type': 'application/json',
                    },
                )
                resp = conn.getresponse()
                http_compat_on_plain_status = resp.status
                resp.read()
            finally:
                conn.close()

        disable_ok = call_compat(False, '')
        immediate_close_refused = check_tcp_refused(http_port)
        disable_json = json.loads(disable_ok['body']) if disable_ok['status'] == 200 else None
        ready_disabled = srv.ready_json()

        case.update(
            httpPort=http_port,
            defaultReadyEnabled=ready_initial.get('http_enabled'),
            defaultReadyAddress=ready_initial.get('http_address'),
            defaultRefused=default_closed,
            noAuthStatus=no_auth['status'],
            refusedAfterNoAuth=refused_no_auth['refused'],
            emptyAckStatus=empty_ack['status'],
            refusedAfterEmptyAck=refused_empty_ack['refused'],
            wrongAckStatus=wrong_ack['status'],
            refusedAfterWrongAck=refused_wrong_ack['refused'],
            lowercaseAckStatus=lower_ack['status'],
            refusedAfterLowercaseAck=refused_lower_ack['refused'],
            enableStatus=enable_ok['status'],
            enableElapsedMs=enable_ok['elapsedMs'],
            enableBody=enable_json,
            readyEnabled=ready_enabled.get('http_enabled'),
            plainHttpHealthStatus=http_health_status,
            plainHttpHealthBody=http_health_body.decode('utf-8', errors='replace'),
            plainHttpCompatRouteStatus=http_compat_on_plain_status,
            disableStatus=disable_ok['status'],
            disableElapsedMs=disable_ok['elapsedMs'],
            disableBody=disable_json,
            immediateCloseRefused=immediate_close_refused,
            readyDisabled=ready_disabled.get('http_enabled'),
            readyDisabledAddress=ready_disabled.get('http_address'),
            serverAlive=(srv.proc.poll() is None),
        )
        expected_addr = f'127.0.0.1:{http_port}'
        ok = (
            ready_initial.get('http_enabled') is False
            and ready_initial.get('http_address') is None
            and default_closed['refused']
            and no_auth['status'] == 403
            and refused_no_auth['refused']
            and empty_ack['status'] == 403
            and refused_empty_ack['refused']
            and wrong_ack['status'] == 403
            and refused_wrong_ack['refused']
            and lower_ack['status'] == 403
            and refused_lower_ack['refused']
            and enable_ok['status'] == 200
            and enable_json == {'enabled': True, 'http_address': expected_addr}
            and ready_enabled.get('http_enabled') is True
            and http_health_status == 200
            and http_health_body == b'p0-m3a-https'
            and http_compat_on_plain_status == 404
            and disable_ok['status'] == 200
            and disable_json == {'enabled': False, 'http_address': None}
            and immediate_close_refused['refused']
            and ready_disabled.get('http_enabled') is False
            and ready_disabled.get('http_address') is None
            and srv.proc.poll() is None
        )
        case['state'] = 'Pass' if ok else 'Fail'
    return case


def case_abrupt_upload_cleanup_and_clean_stop(root, output_dir, binary, servers):
    case = dict(name='abrupt_upload_cleanup_and_clean_stop', state='Fail')
    declared_len = 128 * 1024 * 1024
    send_target = 32 * 1024 * 1024
    chunk = bytes((i * 31 ^ (i >> 7)) & 255 for i in range(65536))

    with ManagedServer(root, output_dir, binary, 'c6-upload-abort', servers) as srv:
        server_rec = srv.record
        uploads = srv.work_dir / 'uploads'
        token, _ = login_with_pin(srv, srv.secrets()['pin'])

        tcp = socket.create_connection(('127.0.0.1', srv.port), timeout=5.0)
        tls = srv.ctx.wrap_socket(tcp, server_hostname='127.0.0.1')
        tls.settimeout(10.0)
        header = (
            f'POST /upload HTTP/1.1\r\n'
            f'Host: {srv.host}\r\n'
            f'Origin: {srv.origin}\r\n'
            f'Authorization: Bearer {token}\r\n'
            f'Content-Type: application/octet-stream\r\n'
            f'Content-Length: {declared_len}\r\n'
            f'Connection: close\r\n\r\n'
        ).encode('latin-1')
        tls.sendall(header)
        sent = 0
        while sent < send_target:
            tls.sendall(chunk)
            sent += len(chunk)

        deadline = time.monotonic() + 5.0
        part_path = None
        size_before = 0
        open_before = []
        while time.monotonic() < deadline:
            parts = list(uploads.glob('*.part'))
            if len(parts) == 1:
                part_path = parts[0]
                size_before = part_path.stat().st_size
                open_before = open_handles_in(srv.proc.pid, uploads)
                if size_before == send_target and any(str(part_path) == p or p.endswith('/' + part_path.name) for p in open_before):
                    break
            time.sleep(0.002)

        need(
            part_path is not None and size_before == send_target and len(open_before) >= 1,
            f'upload precondition failed: part={part_path} size={size_before} open={open_before}',
        )

        abort_ns = time.monotonic_ns()
        abort_socket_rst(tls)
        files_after = []
        open_after = []
        cleanup_ns = None
        while True:
            files_after = [p.name for p in uploads.iterdir()]
            open_after = open_handles_in(srv.proc.pid, uploads)
            if not files_after and not open_after:
                cleanup_ns = time.monotonic_ns()
                break
            if time.monotonic_ns() - abort_ns > 500_000_000:
                cleanup_ns = time.monotonic_ns()
                break
            time.sleep(0.001)
        cleanup_ms = round((cleanup_ns - abort_ns) / 1e6, 3)

        health_after = https_request(srv, 'GET', '/health', timeout=2.0)
        alive_before_stop = (srv.proc.poll() is None)

    stop_ok = bool(server_rec.get('cleanStop'))
    case.update(
        declaredBytes=declared_len,
        bytesSentBeforeAbort=sent,
        partFileBefore=part_path.name,
        partSizeBefore=size_before,
        openHandlesBeforeCount=len(open_before),
        cleanupMs=cleanup_ms,
        filesAfter=files_after,
        openHandlesAfterCount=len(open_after),
        healthAfterAbortStatus=health_after['status'],
        serverAliveBeforeStop=alive_before_stop,
        cleanStop=dict(
            ok=stop_ok,
            exitCode=server_rec.get('exitCode'),
            stopEvent=server_rec.get('stopEvent'),
            readyStopped=server_rec.get('readyStopped'),
            readyTasks=server_rec.get('readyTasks'),
            stopElapsedMs=server_rec.get('stopElapsedMs'),
            aliveAfterStop=server_rec.get('aliveAfterStop'),
        ),
    )
    ok = (
        cleanup_ms <= 500.0
        and files_after == []
        and open_after == []
        and health_after['status'] == 200
        and alive_before_stop
        and stop_ok
    )
    case['state'] = 'Pass' if ok else 'Fail'
    return case


def main():
    parser = argparse.ArgumentParser(description='P0-M9 black-box adversarial check for m3a-https')
    parser.add_argument('--root', type=Path, required=True, help='Repository root path')
    parser.add_argument('--output-dir', type=Path, default=None, help='Output directory for logs and result.json')
    args = parser.parse_args()

    os.umask(0o077)
    root = args.root.resolve()
    output_dir = (args.output_dir if args.output_dir is not None else (root / DEFAULT_OUTPUT_REL)).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    run_start = time.monotonic()
    started_at = datetime.datetime.now(datetime.timezone.utc).isoformat()
    servers = []
    cases = {}
    binary_path = None
    binary_source = None
    binary_sha256 = None
    build_info = None
    fatal_error = None

    case_runners = [
        ('concurrent_wrong_pin_race', case_concurrent_wrong_pin_race),
        ('host_origin_and_header_smuggling', case_host_origin_and_header_smuggling),
        ('tls_semaphore_hol_isolation', case_tls_semaphore_hol_isolation),
        ('ws_rapid_abort_and_generation_kick', case_ws_rapid_abort_and_generation_kick),
        ('http_compat_ack_and_immediate_close', case_http_compat_ack_and_immediate_close),
        ('abrupt_upload_cleanup_and_clean_stop', case_abrupt_upload_cleanup_and_clean_stop),
    ]

    try:
        binary, binary_source, binary_sha256, build_info = resolve_or_build_server(root, output_dir)
        binary_path = str(binary)
        for name, fn in case_runners:
            t0 = time.monotonic()
            try:
                res = fn(root, output_dir, binary, servers)
                res['durationMs'] = round((time.monotonic() - t0) * 1000, 3)
                cases[name] = res
            except Exception as exc:
                cases[name] = dict(
                    name=name,
                    state='Fail',
                    durationMs=round((time.monotonic() - t0) * 1000, 3),
                    error=f'{type(exc).__name__}: {exc}',
                    traceback=traceback.format_exc(),
                )
    except Exception as exc:
        fatal_error = f'{type(exc).__name__}: {exc}'
        traceback.print_exc()

    lingering = [s['pid'] for s in servers if 'pid' in s and pid_alive(s['pid'])]
    all_clean_stops = all(bool(s.get('cleanStop')) for s in servers)
    all_cases_pass = (
        fatal_error is None
        and len(cases) == 6
        and all(c.get('state') == 'Pass' for c in cases.values())
        and not lingering
        and all_clean_stops
    )
    state = 'Pass' if all_cases_pass else 'Fail'
    exit_code = 0 if all_cases_pass else 20

    all_findings = []
    for c in cases.values():
        all_findings.extend(c.get('securityFindings', []))
    report = dict(
        gate='P0-M9',
        item='P0-M9',
        state=state,
        exitCode=exit_code,
        binaryPath=binary_path,
        binarySource=binary_source,
        binarySha256=binary_sha256,
        build=build_info,
        platform=f'{platform.system().lower()}/{platform.machine()}',
        timestampUtc=started_at,
        durationSec=round(time.monotonic() - run_start, 3),
        cases=cases,
        securityFindings=all_findings,
        servers=servers,
        allCleanStops=all_clean_stops,
        lingeringPids=lingering,
        fatalError=fatal_error,
        notCovered=[
            '真实浏览器与移动端 TLS/WebSocket 交互（B4）',
            'Windows/macOS 平台及校园实网条件',
            '60 秒锁定到期解锁全周期（已由 P0-M3a 覆盖）',
            '3 GiB 满载流式上传 RSS 压测（已由 P0-M3a 覆盖）',
        ],
    )
    result_path = output_dir / 'result.json'
    result_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n')
    print(json.dumps(report, ensure_ascii=False))
    raise SystemExit(exit_code)


if __name__ == '__main__':
    main()
