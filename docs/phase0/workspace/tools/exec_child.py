#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""先继承/登记本轮会话，收到父运行器放行字节后 exec 原始命令。"""

from __future__ import annotations

import os
from pathlib import Path
import signal
import sys


def main() -> int:
    ready_fd, release_fd = int(sys.argv[1]), int(sys.argv[2])
    argv = sys.argv[3:]
    if not argv:
        raise ValueError("缺少真实 argv")
    # 本文件只能由 receipt 以 pass_fds 启动；普通命令没有新建会话的权限开关。
    os.write(ready_fd, b"R")
    os.close(ready_fd)
    token = os.read(release_fd, 1)
    os.close(release_fd)
    if token != b"G":
        return 125
    signal.signal(signal.SIGTERM, signal.SIG_DFL)
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    # Python 启动时设置的 LC_CTYPE 不应成为未记录的子命令环境变更。
    if os.environ.pop("P0_DROP_PYTHON_LC_CTYPE", None) == "1":
        os.environ.pop("LC_CTYPE", None)
    try:
        os.execvpe(argv[0], argv, dict(os.environ))
    except OSError as error:
        print(f"exec 失败：{type(error).__name__}: {error}", file=sys.stderr, flush=True)
        return 127


if __name__ == "__main__":
    raise SystemExit(main())
