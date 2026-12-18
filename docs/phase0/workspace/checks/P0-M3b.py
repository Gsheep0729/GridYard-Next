#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M3b: a separate supervisor owns the SIGKILL and disk checks."""
import argparse
import json
import os
from pathlib import Path
import platform
import select
import signal
import subprocess
import tempfile
import traceback

HALF = 1_500_000_000
FULL = 2 * HALF


def need(value, label):
    if not value:
        raise ValueError(label)


def compare(source, dest, size):
    need(dest.stat().st_size == size, 'length')
    with source.open('rb') as left, dest.open('rb') as right:
        while block := right.read(1024 * 1024):
            need(left.read(len(block)) == block, 'file bytes')


def test(binary, root, out, work, case, record):
    source = work / 'source.bin'
    part = work / 'data.part'
    meta = work / 'data.part.meta'
    with source.open('xb') as file:
        for n in range(3000):
            file.write(n.to_bytes(4, 'little') * 250000)
    cmd = [str(binary), str(work), 'interrupt']
    record['interrupt'] = cmd
    with (out / f'{case}.stderr.log').open('x') as log, subprocess.Popen(
            cmd, cwd=root, stdout=subprocess.PIPE, stderr=log) as proc:
        try:
            need(select.select([proc.stdout], [], [], 240)[0], 'checkpoint timeout')
            line = proc.stdout.readline()
            (out / f'{case}.checkpoint.log').write_bytes(line)
            event = json.loads(line)
            need(event['event'] == 'checkpoint' and event['offset'] == HALF and event['blocks'] == 1500, 'checkpoint')
            need(proc.poll() is None, 'premature exit')
        finally:
            proc.kill()
            record['killExit'] = proc.wait(timeout=10)
    need(record['killExit'] == -signal.SIGKILL, 'SIGKILL')
    compare(source, part, HALF)
    prior = record['retained'] = json.loads(meta.read_bytes())
    old = prior['manifest']
    stamp = source.stat().st_mtime_ns
    need(prior['offset'] == HALF and old['file_size'] == FULL and old['mtime_ns'] == stamp
         and old['file_index'] == 0 and old['chunk_size'] == 1_000_000, 'retained manifest')
    if case == 'mtime':
        os.utime(source, ns=(stamp, stamp + 2_000_000_000))
    elif case == 'size':
        with source.open('ab') as file:
            file.write(b'!')
        os.utime(source, ns=(stamp, stamp))
    elif case == 'content':
        with source.open('r+b') as file:
            file.write(b'changed')
        os.utime(source, ns=(stamp, stamp + 2_000_000_000))
    elif case == 'same_mtime_content':
        with source.open('r+b') as file:
            original = file.read(7)
            file.seek(0)
            file.write(bytes(b ^ 0xFF for b in original))
        os.utime(source, ns=(stamp, stamp))
    elif case == 'ttl':
        expired = stamp - 86_401_000_000_000
        os.utime(meta, ns=(expired, expired))
    elif case == 'corrupted_meta':
        raw_meta = meta.read_bytes()
        need(len(raw_meta) > 24, 'meta too short to truncate')
        meta.write_bytes(raw_meta[:24])
    cmd = [str(binary), str(work), 'recover']
    record['recover'] = cmd
    with (out / f'{case}.stderr.log').open('a') as log:
        run = subprocess.run(cmd, cwd=root, stdout=subprocess.PIPE, stderr=log, timeout=300)
    record['exitCode'] = run.returncode
    (out / f'{case}.complete.log').write_bytes(run.stdout)
    need(run.returncode == 0, 'recover exit')
    data = record['result'] = json.loads(run.stdout)
    current = data['manifest']
    changed = case in ('mtime', 'size', 'content', 'same_mtime_content')
    if changed:
        expected = 'manifest_mismatch'
    elif case == 'ttl':
        expected = 'expired'
    elif case == 'corrupted_meta':
        expected = 'corrupted_meta'
    else:
        expected = 'resume'
    start = HALF if case == 'same' else 0
    size = source.stat().st_size
    need((old['manifest_id'] != current['manifest_id']) == changed, 'manifest_id')
    need((old['mtime_ns'] != current['mtime_ns']) == (case in ('mtime', 'content')), 'mtime change')
    need((old['file_size'] != current['file_size']) == (case == 'size'), 'size change')
    need((old['blake3_root'] != current['blake3_root']) == (case in ('content', 'size', 'same_mtime_content')), 'content change')
    if case == 'same_mtime_content':
        need(old['mtime_ns'] == current['mtime_ns'] and old['file_size'] == current['file_size']
             and old['blake3_root'] != current['blake3_root'], 'same_mtime_content boundary')
    need(data['reason'] == expected and data['start'] == start and data['bytes'] == size, 'resume decision')
    need(data['blocks'] == (size - start + 999999) // 1000000 and 0 < data['compressed'] < size - start, 'frames')
    need(data['diskRoot'] == current['blake3_root'] and not part.exists() and not meta.exists(), 'publication')
    compare(source, work / 'data.bin', size)
    record['byteEqual'] = True


def run(root, out, metrics):
    workspace = root / 'docs/phase0/workspace'
    target = root / 'target/phase0/m3b-build'
    cmd = ['cargo', 'build', '--release', '--offline', '--locked', '--manifest-path',
           'prototypes/m3b-resume/Cargo.toml', '--target-dir', str(target)]
    with (out / 'build.log').open('x') as log:
        code = subprocess.call(cmd, cwd=workspace, stdout=log, stderr=subprocess.STDOUT, timeout=900)
    metrics['build'] = dict(argv=cmd, exitCode=code, cwd=str(workspace))
    need(code == 0, 'cargo build')
    for case in ('same', 'mtime', 'size', 'content', 'same_mtime_content', 'ttl', 'corrupted_meta'):
        with tempfile.TemporaryDirectory(dir=root / 'target/phase0', prefix='m3b-case-') as directory:
            metrics[case] = {}
            test(target / 'release/p0-m3b-resume', root, out, Path(directory), case, metrics[case])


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
    print(json.dumps(dict(item='P0-M3b', state=state, metrics=metrics, platform=f'{platform.system().lower()}/{platform.machine()}',
                          evidencePaths=[str(p) for p in args.output_dir.glob('*.log')],
                          notCovered=['跨机或跨平台', '多文件配额淘汰', '非 50% 的任意时刻掉电', '产品协议与 TLS'])))
    raise SystemExit(code)
