#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
import argparse, json, platform, traceback
from pathlib import Path

def main(root, out):
    inventory = {'browserBackends': ['iab'], 'target': 'https://127.0.0.1:37623/', 'observed': 'ERR_CERT_AUTHORITY_INVALID', 'realChrome': False, 'realFirefox': False, 'phone': False}
    (out/'browser-inventory.json').write_text(json.dumps(inventory, indent=2)+'\n')
    raise RuntimeError('only IAB available; self-signed HTTPS rejected before fingerprint/PIN UI')

if __name__ == '__main__':
    p=argparse.ArgumentParser();p.add_argument('--root',type=Path,required=True);p.add_argument('--output-dir',type=Path,required=True);a=p.parse_args()
    try: main(a.root,a.output_dir);state,code='Pass',0
    except Exception: traceback.print_exc();state,code='Blocked',10
    print(json.dumps({'item':'P0-B4','state':state,'platform':f'{platform.system().lower()}/{platform.machine()}','metrics':{'reason':'only IAB available; ERR_CERT_AUTHORITY_INVALID before fingerprint/PIN'},'evidencePaths':[str(p) for p in a.output_dir.glob('*')],'notCovered':['Android Chrome','iOS Safari','desktop Chrome','desktop Firefox','certificate replacement on real browser']}))
    raise SystemExit(code)
