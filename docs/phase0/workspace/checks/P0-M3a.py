#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Linux loopback acceptance. Invoke via tools/run_gate.py for isolated builds."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import re
import select
import socket
import ssl
import subprocess
import tempfile
import time
import traceback


def need(ok, label):
    if not ok:
        raise ValueError(label)


def rss(pid):
    text = Path(f'/proc/{pid}/status').read_text()
    return {name: int(value) for name, value in re.findall(r'(VmRSS|VmHWM):\s+(\d+) kB', text)}


def handles(pid, directory):
    result = []
    for fd in Path(f'/proc/{pid}/fd').iterdir():
        try:
            name = os.readlink(fd)
        except FileNotFoundError:
            continue
        if name.startswith(str(directory) + '/'):
            result.append(name)
    return result


def build(root, out, metrics):
    workspace = root / 'docs/phase0/workspace'
    target = root / 'target/phase0/m3a-build-dev'
    cmd = ['cargo', 'build', '--release', '--locked', '--offline', '--bins', '--manifest-path',
           'prototypes/m3a-https/Cargo.toml', '--target-dir', str(target)]
    with (out / 'build.log').open('x') as log:
        code = subprocess.call(cmd, cwd=workspace, stdout=log, stderr=subprocess.STDOUT, timeout=600)
    metrics['build'] = dict(argv=cmd, exitCode=code, cwd=str(workspace))
    need(code == 0, 'cargo build')
    return target / 'release'


def transfer(root, out, binaries, work, server, fingerprint, token, metrics, mode):
    uploads = work / 'uploads'
    cmd = [str(binaries / 'p0-m3a-client'), '--ready', str(work / 'ready.json'),
           '--fingerprint', fingerprint, '--mode', mode]
    record = metrics[mode] = dict(argv=cmd)
    start = time.monotonic()
    record['baselineKiB'] = rss(server.pid)
    with (out / f'{mode}.stderr.log').open('x') as log, subprocess.Popen(
            cmd, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log) as client:
        try:
            client.stdin.write((token + '\n').encode())
            client.stdin.flush()
            need(select.select([client.stdout], [], [], 300)[0], 'client output timeout')
            raw = client.stdout.readline()
            (out / f'{mode}.stdout.log').write_bytes(raw)
            data = json.loads(raw)
            record.update(bytes=data['bytes'], sha256=data['sha256'])
            if mode == 'cut':
                need(data['bytes'] == 1_500_000_000, 'half size')
                parts = list(uploads.glob('*.part'))
                need(len(parts) == 1, 'expected one partial file')
                part = parts[0]
                deadline = time.monotonic() + 5
                while part.stat().st_size != data['bytes'] and time.monotonic() < deadline:
                    time.sleep(.001)
                record.update(openBefore=handles(server.pid, uploads), sizeBefore=part.stat().st_size)
                need(str(part) in record['openBefore'] and record['sizeBefore'] == data['bytes'], 'cut precondition')
                cut = time.monotonic_ns()
                client.stdin.write(b'disconnect\n')
                client.stdin.flush()
                while any(uploads.iterdir()) or handles(server.pid, uploads):
                    need(time.monotonic_ns() - cut < 500_000_000, 'cleanup timeout')
                    time.sleep(.001)
                record.update(cutNs=cut, cleanNs=time.monotonic_ns(), openAfter=handles(server.pid, uploads))
                record['cleanupMs'] = (record['cleanNs'] - cut) / 1e6
                need(record['cleanupMs'] <= 500 and server.poll() is None, 'cleanup')
            else:
                peak = rss(server.pid)['VmHWM']
                delta = peak - record['baselineKiB']['VmRSS']
                record.update(peakKiB=peak, deltaKiB=delta)
                need(0 <= delta <= 65536, 'peak RSS')
                files = list(uploads.iterdir())
                need(len(files) == 1 and files[0].suffix == '.bin', 'published file')
                path = files[0]
                need(path.stat().st_size == data['bytes'] == 3_000_000_000, 'full size')
                with path.open('rb') as source:
                    record['diskSHA256'] = hashlib.file_digest(source, 'sha256').hexdigest()
                block = bytes((i * 31 ^ (i >> 7)) & 255 for i in range(65536)) * 16
                expected = hashlib.sha256()
                count, last = divmod(data['bytes'], len(block))
                for _ in range(count):
                    expected.update(block)
                expected.update(block[:last])
                record['expectedSHA256'] = expected.hexdigest()
                need(expected.hexdigest() == record['diskSHA256'] == data['sha256'] == data['server']['sha256'], 'SHA256')
                path.unlink()
            need(client.wait(timeout=10) == 0, 'client exit')
        finally:
            if client.poll() is None:
                client.kill()
            record.update(exitCode=client.wait(), elapsedSec=time.monotonic() - start)


def verify(root, out, binaries, work, server, http_port, metrics):
    ready = json.loads((work / 'ready.json').read_text())
    host = ready['host']
    port = int(host.split(':')[1])
    origin = f'https://{host}'
    cert = (work / 'certificate.der').read_bytes()
    fingerprint = hashlib.sha256(cert).hexdigest()
    need(ready['pid'] == server.pid and host == f'127.0.0.1:{port}', 'local server')
    need(fingerprint == ready['fingerprint_sha256_der'] and fingerprint in (work / 'owner-panel.html').read_text(), 'owner DER')
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.load_verify_locations(cadata=cert)
    with socket.create_connection(('127.0.0.1', port), timeout=5) as tcp, ctx.wrap_socket(tcp, server_hostname='127.0.0.1') as tls:
        need(tls.getpeercert(True) == cert, 'peer DER')
        peer = tls.getpeercert()
        need(peer['subject'] == peer['issuer'], 'self signed')
        metrics.update(tls=tls.version(), peerSHA256=fingerprint)
    metrics['requests'] = []

    def request(label, path, status, body=None, token=None, headers=None, ws=False):
        h = {'Origin': origin}
        if token:
            h['Authorization'] = 'Bearer ' + token
        if ws:
            h.update({'Connection': 'Upgrade', 'Upgrade': 'websocket', 'Sec-WebSocket-Version': '13',
                      'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ=='})
        h.update(headers or {})
        conn = http.client.HTTPSConnection('127.0.0.1', port, context=ctx, timeout=5)
        try:
            conn.request('GET' if body is None else 'POST', path, body, h)
            response = conn.getresponse()
            metrics['requests'].append([label, response.status, time.monotonic_ns()])
            need(response.status == status, f'{label}: {response.status}')
            if status == 101:
                need(response.getheader('Sec-WebSocket-Protocol') == 'p0', 'WS protocol')
            return response.read()
        finally:
            conn.close()

    def secrets():
        value = json.loads((work / 'secrets.json').read_text())
        need(re.fullmatch('[0-9]{6}', value['pin']), 'PIN format')
        return value

    def disabled():
        try:
            with socket.create_connection(('127.0.0.1', http_port), timeout=2):
                raise ValueError('HTTP listening')
        except ConnectionRefusedError:
            return True

    need(not ready['http_enabled'] and ready['http_address'] is None, 'HTTP default')
    metrics['defaultRefused'] = disabled()
    stalled = socket.create_connection(('127.0.0.1', port), timeout=5)
    try:
        time.sleep(0.05)
        hol_start = time.monotonic()
        hol_body = request('tls-hol-health', '/health', 200)
        hol_elapsed = time.monotonic() - hol_start
    finally:
        stalled.close()
    need(hol_body == b'p0-m3a-https' and hol_elapsed < 1.0, f'TLS HoL blocked: {hol_elapsed:.3f}s')
    metrics['tlsHolCheck'] = 'Pass'
    metrics['tlsHolElapsedSec'] = round(hol_elapsed, 6)
    need(fingerprint.encode() in request('panel', '/', 200), 'panel fingerprint')
    request('script', '/panel.js', 200)
    request('invalid host', '/health', 403, headers={'Host': 'invalid.test'})
    request('foreign origin', '/pin', 403, 'invalid', headers={'Origin': 'https://invalid.test'})
    request('WS missing token', '/ws', 403, ws=True)
    request('missing upload token', '/upload', 403, 'invalid')
    request('malformed PIN', '/pin', 400, 'abc')
    first = secrets()
    login = json.loads(request('login', '/pin', 200, first['pin']))
    old = login['token']
    request('authorized', '/authorized', 204, token=old)
    request('WS authorized', '/ws', 101, headers={'Sec-WebSocket-Protocol': 'p0, p0-token.' + old}, ws=True)
    request('PIN consumed', '/pin', 401, first['pin'])
    current = secrets()
    request('reset consecutive errors', '/pin', 200, current['pin'])
    current = secrets()
    wrong = f"{(int(current['pin']) + 1) % 1000000:06d}"
    for n in range(1, 6):
        request(f'wrong PIN {n}', '/pin', 401 if n < 5 else 423, wrong)
    start = time.monotonic()
    fresh = secrets()
    need(fresh['token'] != old and fresh['generation'] == login['generation'] + 1, 'rotation')
    metrics.update(generations=[login['generation'], fresh['generation']], rotated=True)
    request('locked correct PIN', '/pin', 423, fresh['pin'])
    request('revoked during lock', '/authorized', 403, token=old)
    time.sleep(max(0, start + 59.90 - time.monotonic()))
    request('still locked', '/pin', 423, fresh['pin'])
    metrics['stillLockedSec'] = time.monotonic() - start
    time.sleep(max(0, start + 60.05 - time.monotonic()))
    new = json.loads(request('unlock', '/pin', 200, fresh['pin']))
    metrics['unlockedSec'] = time.monotonic() - start
    token = new['token']
    need(token != old and new['generation'] == fresh['generation'], 'new login')
    request('revoked after lock', '/authorized', 403, token=old)
    request('WS revoked', '/ws', 403, ws=True, headers={'Sec-WebSocket-Protocol': 'p0, p0-token.' + old})

    def compat(enabled, ack, status):
        return request(f'HTTP enable={enabled} ack={bool(ack)}', '/compat', status,
                       json.dumps(dict(enabled=enabled, acknowledgement=ack)), token, {'Content-Type': 'application/json'})

    compat(True, '', 403)
    metrics['unconfirmedRefused'] = disabled()
    compat(True, 'I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT', 200)
    conn = http.client.HTTPConnection('127.0.0.1', http_port, timeout=3)
    conn.request('GET', '/health')
    need(conn.getresponse().read() == b'p0-m3a-https', 'HTTP health')
    conn.close()
    compat(False, '', 200)
    metrics['closedRefused'] = disabled()
    for mode in ('full', 'cut'):
        transfer(root, out, binaries, work, server, fingerprint, token, metrics, mode)


def run(root, out, metrics):
    binaries = build(root, out, metrics)
    with tempfile.TemporaryDirectory(dir=root / 'target/phase0', prefix='m3a-') as directory:
        work = Path(directory) / 'server'
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        cmd = [str(binaries / 'p0-m3a-server'), '--work-dir', str(work), '--http-address', f'127.0.0.1:{port}']
        metrics['server'] = dict(argv=cmd, cwd=str(root))
        with (out / 'server.stderr.log').open('x') as log, subprocess.Popen(
                cmd, cwd=root, stdout=subprocess.PIPE, stderr=log) as server:
            try:
                need(select.select([server.stdout], [], [], 10)[0], 'server ready timeout')
                ready = server.stdout.readline()
                (out / 'server.stdout.log').write_bytes(ready)
                need(json.loads(ready)['event'] == 'ready', 'server startup')
                verify(root, out, binaries, work, server, port, metrics)
            finally:
                server.terminate()
                try:
                    rest = server.communicate(timeout=12)[0]
                except subprocess.TimeoutExpired:
                    server.kill()
                    rest = server.communicate()[0]
                with (out / 'server.stdout.log').open('ab') as raw:
                    raw.write(rest)
                metrics['server']['exitCode'] = server.returncode
            need(server.returncode == 0 and json.loads(rest) == {'event': 'stopped', 'tasks': 0}, 'server drain')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--output-dir', type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    metrics = {}
    try:
        run(args.root, args.output_dir, metrics)
        state, code = 'Pass', 0
    except Exception:
        traceback.print_exc()
        state, code = 'Fail', 20
    print(json.dumps(dict(item='P0-M3a', state=state, metrics=metrics, platform=f'{platform.system().lower()}/{platform.machine()}',
                          evidencePaths=[str(p) for p in args.output_dir.glob('*.log')],
                          notCovered=['真实浏览器及手机 B4', '非 Linux 平台与校园实网', '桌面 GUI 红字交互'])))
    raise SystemExit(code)
