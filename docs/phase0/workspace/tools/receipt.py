#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""公共逐命令收据：先落命令，再执行；共享运行树、取消汇合与完整二进制输出。"""

from __future__ import annotations

import argparse
from contextlib import ExitStack
from datetime import datetime, timezone
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import threading
import time
import uuid

sys.dont_write_bytecode = True
ROOT = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next")
TOOLS = Path(__file__).resolve().parent
SECRET_OPTION = re.compile(r"^--?(?:pin|password|passwd|token|secret|private[-_]key|authorization)(?:=|$)", re.I)


def load(name: str):
    # 同一进程中的 receipt/with_env/gate 必须共享同一个 runtime 实例。
    key = f"_gridyard_phase0_{name}"
    if key not in sys.modules:
        spec = importlib.util.spec_from_file_location(key, TOOLS / f"{name}.py")
        if spec is None or spec.loader is None:
            raise RuntimeError(f"公共源码不存在：{name}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[key] = module
        try:
            # 只编译当前源码，不读取或删除既有 pyc；证据指纹对应实际执行字节。
            source = TOOLS / f"{name}.py"
            exec(compile(source.read_bytes(), str(source), "exec"), module.__dict__)
        except BaseException:
            del sys.modules[key]
            raise
    return sys.modules[key]


def now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="microseconds")


def checked_root(value: str | Path) -> Path:
    root = Path(value).resolve(strict=True)
    if root != ROOT or not (root / ".git").is_dir():
        raise ValueError("只允许授权的新仓")
    return root


def within(path: Path, parent: Path) -> Path:
    resolved = path.resolve()
    if not resolved.is_relative_to(parent.resolve()):
        raise ValueError(f"路径越出允许目录：{path}")
    return resolved


def write_json(path: Path, value: object) -> None:
    with path.open("x", encoding="utf-8") as stream:
        os.chmod(path, 0o600)
        json.dump(value, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())


def write_text(path: Path, value: str) -> None:
    with path.open("x", encoding="utf-8") as stream:
        os.chmod(path, 0o600)
        stream.write(value)
        stream.flush()
        os.fsync(stream.fileno())


def new_directory(root: Path, label: str, parent: Path | None = None) -> Path:
    base = root / "docs/phase0/results"
    if base.resolve() != base:
        raise ValueError("results 不得通过符号链接越界")
    destination = within(parent or base, base)
    destination.mkdir(parents=True, exist_ok=True)
    slug = re.sub(r"[^A-Za-z0-9_.-]+", "-", label).strip("-.")[:64] or "command"
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    output = destination / f"{stamp}-{slug}-{uuid.uuid4().hex[:12]}"
    output.mkdir(mode=0o700)
    return output


def safe_environment(environment: dict[str, str]) -> dict[str, str]:
    policy = load("environment")
    approved = set(policy.DIRECTORIES) | set(policy.FIXED) | policy.OPTIONAL_KEYS | {"PATH", "RUSTC", "RUSTDOC"}
    recorded = {key: value for key, value in environment.items() if key in approved}
    # 代理不记值；会话总线地址/授权文件等亦只记存在，避免把凭据当普通环境落盘。
    for key in (*policy.SESSION_KEYS, *policy.PROXY_KEYS):
        if key in environment:
            recorded[key] = "[PRESENT; VALUE NOT RECORDED]"
    return recorded


def cli_code(result: dict) -> int:
    if result.get("serialBusy"):
        return 10
    if result["timedOut"]:
        return 124
    if result["interrupted"]:
        return 128 + int(result.get("signalReceived") or signal.SIGINT)
    if result["launchError"] or result["captureErrors"]:
        return 125
    code = result["exitCode"]
    return code if isinstance(code, int) and code >= 0 else 128 + abs(code or 0)


class _Capture:
    def __init__(self, source, destination: Path, secrets: tuple[bytes, ...]):
        self.source, self.destination, self.secrets = source, destination, secrets
        self.error = None
        self.stop = threading.Event()

    def run(self) -> None:
        try:
            with self.destination.open("xb") as stream:
                os.chmod(self.destination, 0o600)
                pending = b""
                retain = max((len(value) for value in self.secrets), default=1) - 1
                while not self.stop.is_set():
                    if not select.select([self.source], [], [], 0.05)[0]:
                        continue
                    block = os.read(self.source.fileno(), 65536)
                    if not block:
                        break
                    pending += block
                    boundary = max(0, len(pending) - retain)
                    changed = True
                    while changed:
                        changed = False
                        for secret in self.secrets:
                            start = pending.find(secret)
                            while start >= 0:
                                if start < boundary < start + len(secret):
                                    boundary = start
                                    changed = True
                                start = pending.find(secret, start + 1)
                    ready, pending = pending[:boundary], pending[boundary:]
                    for secret in self.secrets:
                        ready = ready.replace(secret, b"[REDACTED]")
                    stream.write(ready)
                    stream.flush()
                for secret in self.secrets:
                    pending = pending.replace(secret, b"[REDACTED]")
                stream.write(pending)
                stream.flush()
                os.fsync(stream.fileno())
        except Exception as error:
            self.error = f"{type(error).__name__}: {error}"
        finally:
            self.source.close()


def _execute(run, argv: list[str], working: Path, environment: dict[str, str],
             stdout: Path, stderr: Path, timeout: float, sensitive_values: tuple[str, ...]) -> dict:
    runtime = load("runtime")
    if run.busy:
        raise RuntimeError("同一运行器不得并行或递归启动两个命令")
    run.busy = True
    child = None
    captures, threads = [], []
    timed_out = False
    exit_code = None
    launch_error = None
    errors = []
    ready_read = ready_write = release_read = release_write = -1
    deadline = time.monotonic() + timeout
    try:
        if run.cancel_at is not None:
            raise RuntimeError("运行树已经取消，不再启动新命令")
        ready_read, ready_write = os.pipe()
        release_read, release_write = os.pipe()
        child_env = dict(environment)
        child_env[runtime.FD_ENV] = str(run.fd)
        if "LC_CTYPE" not in child_env:
            child_env["P0_DROP_PYTHON_LC_CTYPE"] = "1"
        launcher = ["/usr/bin/python3", "-I", str(TOOLS / "exec_child.py"),
                    str(ready_write), str(release_read), *argv]
        write_json(stdout.parent / "launch.json", {
            "argv": launcher, "execArgv": argv, "cwd": str(working), "startedAt": now(),
            "passFds": [run.fd, ready_write, release_read],
            "startNewSession": run.depth == 0, "lockOwnerPid": run.meta["owner"]["pid"],
        })
        child = subprocess.Popen(launcher, cwd=working, env=child_env, stdin=subprocess.DEVNULL,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 pass_fds=(run.fd, ready_write, release_read),
                                 start_new_session=run.depth == 0)
        os.close(ready_write)
        ready_write = -1
        os.close(release_read)
        release_read = -1
        secrets = tuple(value.encode() for value in sensitive_values if value)
        for source, path in ((child.stdout, stdout), (child.stderr, stderr)):
            capture = _Capture(source, path, secrets)
            thread = threading.Thread(target=capture.run, daemon=True)
            captures.append(capture)
            threads.append(thread)
            thread.start()
        # 原命令尚未执行；会话登记完成后才解开屏障，避免极短命令的归属竞态。
        if not select.select([ready_read], [], [], 2)[0] or os.read(ready_read, 1) != b"R":
            raise RuntimeError("子命令启动屏障未就绪")
        if run.depth == 0:
            run.publish_group(child.pid)
        if run.cancel_at is not None:
            raise RuntimeError("启动屏障期间已取消，不放行原始命令")
        os.write(release_write, b"G")
        os.close(release_write)
        release_write = -1
        sent_at = 0.0
        while True:
            exit_code = child.poll()
            if exit_code is not None:
                break
            tick = time.monotonic()
            if tick >= deadline and not timed_out:
                timed_out = True
                run.cancel("timeout")
            if run.cancel_at is not None:
                force = tick >= run.cancel_at + run.grace
                if tick - sent_at >= 0.2 or force:
                    run.propagate(force=force)
                    sent_at = tick
                if force:
                    try:
                        exit_code = child.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        errors.append("直属子进程在 SIGKILL 后仍未汇合；不得算通过")
                    break
            time.sleep(runtime.POLL_SECONDS)
    except (Exception, KeyboardInterrupt) as error:
        if isinstance(error, KeyboardInterrupt):
            run.signal_received = int(signal.SIGINT)
        launch_error = f"{type(error).__name__}: {error}"
        run.cancel("keyboard-interrupt" if isinstance(error, KeyboardInterrupt) else "launch-or-supervision-error")
        if child is not None and child.poll() is None:
            run.propagate()
            try:
                exit_code = child.wait(timeout=max(0, run.cancel_at + run.grace - time.monotonic()))
            except subprocess.TimeoutExpired:
                run.propagate(force=True)
                try:
                    exit_code = child.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    errors.append("启动失败后的子进程仍未汇合")
    finally:
        try:
            for fd in (ready_read, ready_write, release_read, release_write):
                if fd >= 0:
                    os.close(fd)
            if child is not None and exit_code is not None:
                # 正常路径也不容许后代脱离直属命令而在后台继续。
                run.drain()
            for thread in threads:
                thread.join(timeout=0.2)
            if any(thread.is_alive() for thread in threads):
                errors.append("子孙仍持有输出管道；已停止采集，日志可能不完整")
                for capture in captures:
                    capture.stop.set()
                for thread in threads:
                    thread.join(timeout=1)
            errors.extend(capture.error for capture in captures if capture.error)
            errors.extend(run.errors)
            for path in (stdout, stderr):
                if not path.exists():
                    write_text(path, (launch_error or "未启动") + "\n" if path == stderr else "")
        finally:
            run.busy = False
    return {"exitCode": exit_code, "timedOut": timed_out,
            "interrupted": run.signal_received is not None,
            "signalReceived": run.signal_received, "launchError": launch_error,
            "captureErrors": errors, "lifecycle": run.snapshot(), "serialBusy": False}


def _run_command_locked(*, root: Path, argv: list[str], cwd: Path, label: str,
                        timeout: float, env: dict[str, str] | None,
                        parent: str | Path | None, sensitive_values: tuple[str, ...],
                        run, scope_error: BaseException | None) -> dict:
    policy, runtime = load("environment"), load("runtime")
    output = new_directory(root, label, Path(parent) if parent else None)
    stdout, stderr = output / "stdout.log", output / "stderr.log"
    started, clock = now(), time.monotonic()
    command_record = {"schemaVersion": 2, "argv": argv, "cwd": str(cwd),
                      "environment": {}, "environmentState": "not-constructed",
                      "startedAt": started, "timeoutSeconds": timeout,
                      "stdoutPath": str(stdout), "stderrPath": str(stderr),
                      "redaction": "explicit-and-proxy-sensitive-values"}
    result = {"exitCode": None, "timedOut": False, "interrupted": False, "signalReceived": None,
              "launchError": None, "captureErrors": [], "serialBusy": False, "lifecycle": None}
    try:
        if scope_error is not None:
            raise scope_error
        if run is None:
            raise RuntimeError("缺少已取得的公共生命周期")
        if run.cancel_at is not None:
            raise RuntimeError("运行树已经取消，不再初始化或启动命令")
        # 目录初始化也在串行锁内；锁忙时不创建/修改隔离 HOME 或缓存。
        environment = policy.isolated_environment(root) if env is None else dict(env)
        command_record["environmentState"] = "rejected-before-launch"
        command_record["environmentVariableNames"] = sorted(environment)
        sensitive_values = tuple(dict.fromkeys((*sensitive_values, *policy.credential_values(environment))))
        if any(secret and any(secret in value for value in argv) for secret in sensitive_values):
            raise ValueError("代理或显式敏感值禁止进入原始 argv")
        provenance = policy.validate_environment(root, cwd, environment)
        recorded = safe_environment(environment)
        if any(secret and any(secret in value for value in recorded.values()) for secret in sensitive_values):
            raise ValueError("敏感值禁止进入环境收据")
        command_record.update(environment=recorded, environmentState="validated")
        write_json(output / "command.json", command_record)
        write_json(output / "provenance.json", provenance)
        result = _execute(run, argv, cwd, environment, stdout, stderr, timeout, sensitive_values)
    except (Exception, KeyboardInterrupt) as error:
        result["serialBusy"] = isinstance(error, runtime.SerialBusy)
        result["launchError"] = f"{type(error).__name__}: {error}"
        if isinstance(error, KeyboardInterrupt):
            result.update(interrupted=True, signalReceived=int(signal.SIGINT))
            if run is not None:
                run.signal_received = int(signal.SIGINT)
                run.cancel("keyboard-interrupt")
    if run is not None:
        # 在 exit 落盘前排空；scope 的最后防线不能代替本层可见的清理结果。
        run.drain()
        result["captureErrors"] = list(dict.fromkeys([*result["captureErrors"], *run.errors]))
        result.update(lifecycle=run.snapshot(), interrupted=run.signal_received is not None,
                      signalReceived=run.signal_received)
    if not (output / "command.json").exists():
        write_json(output / "command.json", command_record)
    if not stdout.exists():
        write_text(stdout, "")
    if not stderr.exists():
        write_text(stderr, (result["launchError"] or "未启动") + "\n")
    result.update({"schemaVersion": 2, "argv": argv, "cwd": str(cwd), "startedAt": started,
                   "endedAt": now(), "durationSeconds": round(time.monotonic() - clock, 6),
                   "receiptDirectory": str(output), "stdoutPath": str(stdout), "stderrPath": str(stderr)})
    # 锁与信号处理保持到成功/拒绝收据 fsync；不在无锁路径执行命令。
    write_json(output / "exit.json", result)
    return result


def run_command(*, root: str | Path, argv: list[str], cwd: str | Path,
                label: str, timeout: float = 120, env: dict[str, str] | None = None,
                parent: str | Path | None = None, sensitive_values: tuple[str, ...] = ()) -> dict:
    repository = checked_root(root)
    working = within(Path(cwd), repository)
    if not working.is_dir() or not argv or not all(isinstance(v, str) and "\0" not in v for v in argv) or not argv[0]:
        raise ValueError("cwd 或原始 argv 不合法")
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError("timeout 必须为有限正数")
    if any(SECRET_OPTION.match(v) for v in argv):
        raise ValueError("敏感参数禁止进入 argv；使用隔离私有文件")
    policy, runtime = load("environment"), load("runtime")
    sensitive_values = tuple(dict.fromkeys((*sensitive_values,
                            *policy.credential_values(dict(os.environ)),
                            *(policy.credential_values(env) if env is not None else ()))))
    if any(secret and any(secret in value for value in argv) for secret in sensitive_values):
        raise ValueError("敏感值禁止进入原始 argv")
    policy.validate_argv(argv)
    with ExitStack() as stack:
        run, scope_error = None, None
        try:
            run = stack.enter_context(runtime.scope(repository))
        except (Exception, KeyboardInterrupt) as error:
            # 失败只生成拒绝收据；绝不伪造已取得的锁能力或重试执行。
            scope_error = error
        return _run_command_locked(root=repository, argv=argv, cwd=working, label=label,
                                   timeout=timeout, env=env, parent=parent,
                                   sensitive_values=sensitive_values, run=run, scope_error=scope_error)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True)
    parser.add_argument("--label", required=True)
    parser.add_argument("--cwd", required=True)
    parser.add_argument("--parent")
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("argv", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    argv = args.argv[1:] if args.argv[:1] == ["--"] else args.argv
    result = run_command(root=args.root, argv=argv, cwd=args.cwd, label=args.label,
                         timeout=args.timeout, parent=args.parent)
    print(json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False))
    return cli_code(result)


if __name__ == "__main__":
    raise SystemExit(main())
