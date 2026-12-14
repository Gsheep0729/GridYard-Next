#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
import argparse, json, os, platform, shutil, subprocess, traceback
from pathlib import Path

def run(root, out):
    env = {k:v for k,v in os.environ.items() if k in ('DISPLAY','WAYLAND_DISPLAY','XDG_SESSION_TYPE','XDG_CURRENT_DESKTOP','DBUS_SESSION_BUS_ADDRESS','GTK_IM_MODULE','QT_IM_MODULE','XMODIFIERS')}
    tools = {name: shutil.which(name) for name in ('fcitx5','ibus','gnome-shell','kwin_x11','kwin_wayland','dpkg-deb','rpmbuild','appimagetool')}
    state = {'env':env,'tools':tools,'desktopTauriSource':False,'x11':env.get('XDG_SESSION_TYPE') == 'x11','wayland':bool(env.get('WAYLAND_DISPLAY'))}
    (out/'host-inventory.json').write_text(json.dumps(state, indent=2, ensure_ascii=False)+'\n')
    if not state['desktopTauriSource']:
        raise RuntimeError('apps/desktop-tauri contains only .gitkeep; no Tauri host to test')

if __name__ == '__main__':
    p=argparse.ArgumentParser();p.add_argument('--root',type=Path,required=True);p.add_argument('--output-dir',type=Path,required=True);a=p.parse_args()
    try:
        run(a.root,a.output_dir);state,code='Pass',0
    except Exception:
        traceback.print_exc();state,code='Blocked',10
    print(json.dumps({'item':'P0-B1','state':state,'platform':f'{platform.system().lower()}/{platform.machine()}','metrics':{'reason':'Tauri 2 Linux host source absent; environment inventory recorded'},'evidencePaths':[str(p) for p in a.output_dir.glob('*')],'notCovered':['X11/Wayland IME behavior','ksni tray','Nautilus/Dolphin drag and drop','deb/rpm/AppImage clean machine packaging']}))
    raise SystemExit(code)
