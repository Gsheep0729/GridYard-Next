#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Linux 单运行树：继承的 flock 能力、信号转发和仅自有子孙的有界汇合。"""

from __future__ import annotations

from contextlib import contextmanager
import ctypes
import fcntl
import json
import os
from pathlib import Path
import signal
import stat
import threading
import time
import uuid

FD_ENV = "P0_SERIAL_FD"
MAX_DEPTH = 4
POLL_SECONDS = 0.05
_ACTIVE = None


class SerialBusy(RuntimeError):
    pass


def identity(pid: int) -> dict:
    text = Path(f"/proc/{pid}/stat").read_text()
    fields = text[text.rfind(")") + 2:].split()
    return {"pid": pid, "ppid": int(fields[1]), "pgid": int(fields[2]),
            "sid": int(fields[3]), "start": int(fields[19]), "state": fields[0]}


def descendants(pid: int) -> list[dict]:
    """只沿当前父子链走查；父/子退出重用时不把新 PID 纳入本轮。"""
    found = {}
    pending = [identity(pid)]
    while pending:
        parent = pending.pop()
        try:
            if identity(parent["pid"])["start"] != parent["start"]:
                continue
            tasks = list(Path(f"/proc/{parent['pid']}/task").iterdir())
        except (FileNotFoundError, ProcessLookupError):
            continue
        for task in tasks:
            try:
                children = (task / "children").read_text().split()
            except (FileNotFoundError, ProcessLookupError):
                continue
            for value in children:
                try:
                    info = identity(int(value))
                    if (info["ppid"] != parent["pid"]
                            or identity(parent["pid"])["start"] != parent["start"]):
                        continue
                except (FileNotFoundError, ProcessLookupError):
                    continue
                key = (info["pid"], info["start"])
                if key not in found:
                    found[key] = info
                    pending.append(info)
    return list(found.values())


def send(info: dict, signum: int) -> bool:
    """pidfd 固定进程身份，不能在 PID 重用后误杀别的会话。"""
    try:
        fd = os.pidfd_open(info["pid"])
        try:
            if identity(info["pid"])["start"] != info["start"]:
                return False
            signal.pidfd_send_signal(fd, signum)
            return True
        finally:
            os.close(fd)
    except (FileNotFoundError, ProcessLookupError):
        return False


def _locked_by(fd: int, owner: int) -> bool:
    info = os.fstat(fd)
    key = (os.major(info.st_dev), os.minor(info.st_dev), info.st_ino)
    for line in Path("/proc/locks").read_text().splitlines():
        fields = line.split()
        if len(fields) < 6 or fields[1:4] != ["FLOCK", "ADVISORY", "WRITE"]:
            continue
        major, minor, inode = fields[5].split(":")
        if (int(major, 16), int(minor, 16), int(inode)) == key and int(fields[4]) == owner:
            return True
    return False


def _subreaper(value: int | None = None) -> int:
    # 只改变本专用运行器，不提权、不改系统策略。恢复原值在运行树排空之后。
    libc = ctypes.CDLL(None, use_errno=True)
    previous = ctypes.c_int()
    if libc.prctl(37, ctypes.byref(previous), 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "PR_GET_CHILD_SUBREAPER")
    if value is not None and libc.prctl(36, value, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "PR_SET_CHILD_SUBREAPER")
    return previous.value


class Run:
    def __init__(self, root: Path):
        if threading.current_thread() is not threading.main_thread():
            raise RuntimeError("公共运行器仅可在专用进程主线程调用")
        if not hasattr(os, "pidfd_open") or not hasattr(signal, "pidfd_send_signal"):
            raise RuntimeError("公共生命周期需要 Linux /proc、pidfd 和 subreaper")
        self.root = root
        self.fd = -1
        self.depth = 0
        self.signal_received = None
        self.cancel_reason = None
        self.cancel_at = None
        self.forwarded = False
        self.signal_events = []
        self.sent_signals = set()
        self.adopted_exits = []
        self.errors = []
        self.group = None
        self.busy = False
        self.old_subreaper = None
        self.old_handlers = {}
        target = root / "target/phase0"
        if target.resolve() != target:
            raise ValueError("target/phase0 不得通过符号链接越界")
        target.mkdir(parents=True, exist_ok=True, mode=0o700)
        path = target / "serial.lock"
        inherited = os.environ.get(FD_ENV)
        try:
            if inherited is None:
                if descendants(os.getpid()):
                    raise RuntimeError("最外层必须是无既有子进程的专用运行器")
                self.fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
                self._check_file(path)
                try:
                    fcntl.flock(self.fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError as error:
                    raise SerialBusy("公共串行槽已占用；未运行命令") from error
                self.meta = {"schemaVersion": 1, "root": str(root), "leaseId": uuid.uuid4().hex,
                             "owner": identity(os.getpid()), "group": None}
                self._publish()
                self.old_subreaper = _subreaper(1)
            else:
                self.fd = os.dup(int(inherited))
                self._check_file(path)
                self.meta = json.loads(os.pread(self.fd, 8192, 0))
                owner = self.meta["owner"]
                if self.meta["root"] != str(root) or identity(owner["pid"])["start"] != owner["start"]:
                    raise RuntimeError("继承的锁所属运行器已变化")
                cursor = identity(os.getpid())
                while cursor["pid"] != owner["pid"] and cursor["ppid"] > 0:
                    self.depth += 1
                    if self.depth > MAX_DEPTH:
                        raise RuntimeError("嵌套进程层数超过4；不再向无关祖先走查")
                    cursor = identity(cursor["ppid"])
                group = self.meta["group"]
                if cursor["pid"] != owner["pid"] or not 1 <= self.depth <= MAX_DEPTH:
                    raise RuntimeError("继承锁必须来自仍存活的真实祖先，且嵌套深度≤4")
                if not group or os.getsid(0) != group["pid"] or os.getpgrp() != group["pid"]:
                    raise RuntimeError("继承锁进程不属于本轮运行会话/进程组")
                if not _locked_by(self.fd, owner["pid"]):
                    raise RuntimeError("继承描述符没有祖先持有的内核 flock")
                # 同一 open-file-description 可重入；另行 open 的描述符不能绕过锁。
                fcntl.flock(self.fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                self.group = group
            if self.depth:
                if descendants(os.getpid()):
                    raise RuntimeError("嵌套运行器必须在派生自身命令前进入生命周期")
                self.old_subreaper = _subreaper(1)
            for signum in (signal.SIGTERM, signal.SIGINT):
                self.old_handlers[signum] = signal.signal(signum, self._signal)
        except BaseException:
            self.close()
            raise

    def _check_file(self, path: Path) -> None:
        info = os.fstat(self.fd)
        named = path.stat(follow_symlinks=False)
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid()
                or (info.st_dev, info.st_ino) != (named.st_dev, named.st_ino)):
            raise RuntimeError("串行锁必须是本用户拥有的同一个普通文件")

    def _publish(self) -> None:
        data = json.dumps(self.meta, separators=(",", ":")).encode()
        os.pwrite(self.fd, data, 0)
        os.ftruncate(self.fd, len(data))
        os.fsync(self.fd)

    def publish_group(self, pid: int) -> None:
        if self.depth:
            raise RuntimeError("仅最外层可创建运行会话")
        self.group = identity(pid)
        if self.group["sid"] != pid or self.group["pgid"] != pid:
            raise RuntimeError("新建运行会话尚未建立")
        self.meta["group"] = self.group
        self._publish()

    def _signal(self, signum, _frame) -> None:
        if self.signal_received is None:
            self.signal_received = signum
        self.cancel(f"signal-{signum}")

    def cancel(self, reason: str) -> None:
        if self.cancel_at is None:
            self.cancel_reason = reason
            self.cancel_at = time.monotonic()

    @property
    def grace(self) -> float:
        # 30/21/15/9/3 秒：父层比子层多六秒；最外层另留三秒包装器落盘。
        return 3 + 6 * (MAX_DEPTH - self.depth) + (3 if self.depth == 0 else 0)

    def propagate(self, force: bool = False) -> None:
        if self.depth and not self.forwarded:
            self.forwarded = True
            if send(self.meta["owner"], signal.SIGTERM):
                self.signal_events.append({"pid": self.meta["owner"]["pid"], "signal": 15,
                                           "kind": "cancel-forwarded-to-ancestor"})
        signum = signal.SIGKILL if force else signal.SIGTERM
        for info in reversed(descendants(os.getpid())):
            if info["state"] == "Z":
                continue
            key = (info["pid"], info["start"], int(signum))
            if key not in self.sent_signals and send(info, signum):
                self.sent_signals.add(key)
                self.signal_events.append({"pid": info["pid"], "start": info["start"],
                                           "signal": int(signum), "kind": "owned-descendant"})

    def reap_adopted(self) -> None:
        while True:
            try:
                pid, status = os.waitpid(-1, os.WNOHANG)
            except ChildProcessError:
                return
            if not pid:
                return
            self.adopted_exits.append({"pid": pid, "waitStatus": status,
                                       "exitCode": os.waitstatus_to_exitcode(status)})

    def drain(self) -> None:
        """直接 Popen 已由调用者 wait；这里只汇合本树遗留/被收养的子孙。"""
        remaining = descendants(os.getpid())
        if remaining and self.cancel_at is None:
            self.errors.append("直属命令已退出，但仍有本轮子孙；已取消全树，不得算作通过")
            self.cancel("descendants-remain-after-command")
        while remaining:
            self.reap_adopted()
            remaining = descendants(os.getpid())
            if not remaining:
                break
            force = time.monotonic() >= self.cancel_at + self.grace
            self.propagate(force=force)
            if force:
                deadline = time.monotonic() + 2
                while time.monotonic() < deadline and descendants(os.getpid()):
                    self.propagate(force=True)
                    self.reap_adopted()
                    time.sleep(POLL_SECONDS)
                remaining = descendants(os.getpid())
                if remaining:
                    self.errors.append(f"SIGKILL 后仍未汇合的自有 PID：{[v['pid'] for v in remaining]}")
                break
            time.sleep(POLL_SECONDS)
        self.reap_adopted()

    def snapshot(self) -> dict:
        return {"ownerPid": self.meta["owner"]["pid"], "leaseId": self.meta["leaseId"],
                "depth": self.depth, "group": self.group, "signalReceived": self.signal_received,
                "cancelReason": self.cancel_reason, "graceSeconds": self.grace,
                "signalEvents": self.signal_events, "adoptedExits": self.adopted_exits,
                "cleanupErrors": self.errors}

    def close(self) -> None:
        for signum, previous in self.old_handlers.items():
            signal.signal(signum, previous)
        if self.old_subreaper is not None:
            _subreaper(self.old_subreaper)
        if self.fd >= 0:
            # 不显式 LOCK_UN：继承的同一文件描述可能仍被子层持有。
            os.close(self.fd)
            self.fd = -1


@contextmanager
def scope(root: Path):
    global _ACTIVE
    if threading.current_thread() is not threading.main_thread():
        raise RuntimeError("公共生命周期仅允许专用进程主线程重入")
    if _ACTIVE is not None:
        if _ACTIVE.root != root:
            raise ValueError("嵌套运行根目录不符")
        if _ACTIVE.busy:
            raise RuntimeError("同一运行器已有活跃命令，不能递归启动第二个命令")
        yield _ACTIVE
        return
    run = Run(root)
    _ACTIVE = run
    try:
        yield run
    finally:
        try:
            run.drain()
        finally:
            run.close()
            _ACTIVE = None
