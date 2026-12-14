#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
import argparse, hashlib, json, os, platform, subprocess, traceback
from pathlib import Path

def result(root, out):
    workspace = root / 'docs/phase0/workspace'
    tools = {}
    for name in ('cargo-deny', 'npm'):
        path = subprocess.run(['sh', '-c', f'command -v {name}'], text=True, capture_output=True).stdout.strip()
        tools[name] = path or None
    (out / 'tool-inventory.json').write_text(json.dumps(tools, indent=2) + '\n')
    if not tools['cargo-deny']:
        raise RuntimeError('cargo-deny unavailable; no license scan executed')
    raise RuntimeError('npm license scanner is not configured for the frozen Phase 0 workspace')

if __name__ == '__main__':
    p = argparse.ArgumentParser(); p.add_argument('--root', type=Path, required=True); p.add_argument('--output-dir', type=Path, required=True); a = p.parse_args()
    try:
        result(a.root, a.output_dir); state, code = 'Pass', 0
    except Exception:
        traceback.print_exc(); state, code = 'Blocked', 10
    print(json.dumps({'item':'P0-B5','state':state,'platform':f'{platform.system().lower()}/{platform.machine()}','metrics':{'reason':'cargo-deny unavailable; npm license scanner unavailable'},'evidencePaths':[str(p) for p in a.output_dir.glob('*')],'notCovered':['cargo-deny licenses','npm dependency license report','full Phase 1 dependency graph']}))
    raise SystemExit(code)
