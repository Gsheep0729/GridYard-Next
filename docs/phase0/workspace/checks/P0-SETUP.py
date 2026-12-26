#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""独立 P0-SETUP：直接调用，不经已持串行锁的公共 gate。

--safety-only 只做有界小负载进程/日志/环境/锁负向测试，不调用 gate main/body。
完整模式先跑同一安全集，再核独立批准指纹、真实 Rust 编译/运行和 TS typecheck。
允许小负载测试的指纹不等于批准运行指纹；没有自动学习、兼容 shim 或 mock Pass。
本轮只准备脚本及静态检查，实际 safety/smoke 由工作流随后执行。
"""
from __future__ import annotations

import argparse
import ast
import ctypes
from datetime import datetime, timezone
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import signal
import stat
import subprocess
import sys
import time
import tomllib
import uuid
from urllib.parse import urlsplit

sys.dont_write_bytecode = True
ROOT = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next")
WORKSPACE = ROOT / "docs/phase0/workspace"
TOOLS = WORKSPACE / "tools"
SELF = WORKSPACE / "checks/P0-SETUP.py"
PYTHON = "/usr/bin/python3"
CODES = {"Pass": 0, "Blocked": 10, "Fail": 20}
BASELINES = {
    "AGENTS.md": "01a97ba81c4b5c0fde387a3451e04e3753261053600c574c13b6d538aa22510c",
    "docs/adr/ADR-001-architecture.md": "e43cf5336e2a34cb0a15b481df43eb23977726b123bbc402b66063bd3423f9cd",
    "docs/phase0/phase0-verification-and-survey.md": "46815bc150cdc133aa2678fdfd63df241b1ebee58df5d3031edb17deb6e01cdf",
    "docs/reviews/B1-B6-closure-matrix.md": "218e638aad5b33cd716684cf79d582856ad57100c7c18b54a4460bd8694a0996",
    "tests/e2e-oracle/README.md": "2a858df2f4656c23f05a1325a794fa24d28b95b0e750970b2359c8bfae01df33",
    "THIRD_PARTY_NOTICES.md": "0357c7869126149c0363bbc48cd2fea053756ae64d259acb47eaca41e9066930",
}
# 仅对此次实际读过的候选源码允许有界负向测试；变更后必须再次独立复核。
TESTABLE_SOURCE_SHA256 = {
    "disk_budget.py": "443a96cac1660d7a216fc0203b3155a112afa6a9915331b7a0f9e5e30f26309d",
    "environment.py": "583bfd4f7a1a417ecd6b75f2762456d0d8b213d1195de1fdb0a927394dd7d7ca",
    "exec_child.py": "9b855c3d752e110e21695dc7ce7fecbabc4810e75916bceb2ff456db26a65af6",
    "receipt.py": "7ac432e148a0572815efcdef5d81f787ff6f73155dab10d3bce6e9863b559926",
    "run_gate.py": "fadae18dd9df8d61fdbe53e4584b8ac3bab5804d17c1de61d127164154865222",
    "runtime.py": "e24b82e2d77e99a03017b6508686caac8a0131904fe74e9a3573bb20b069494e",
    "tool-paths.json": "c673314e12ce74834adb7bd79fcc462ff4c7d438bc4a1c7d6c60d6affc36b887",
    "tool-pins.json": "12936ceb7fabfb8f8fe8e0366f441f9c3a7f1fa38ccaffe978a88bca2d12beef",
    "with_env.py": "92e317f60f624a77f077d5aba857ba00cb7e50d024cb572c84d4c12a3cc51284",
}
# 实测前不信任新增 build.rs、manifest 或 TS 文件；这些值来自逐文件独立审读。
REVIEWED_INPUT_SHA256 = {
    ".cargo/config.toml": "0663defe00c7c8d48e62cd2d93eeea2d110f512433532eb1b349ac258cd28bc3",
    "Cargo.lock": "5770be7b262af2b53686336312aee348840301a88a8e13e939b6fac07bb789a6",
    "Cargo.toml": "c11e29576dd3810339bd9a8d90ac4b8dde2598deefdb097afa80cb174fe2fcef",
    "frontend/index.html": "3b14075dda559503fcf5acd759b3ecb4c457f20904230ff9838a07cd8e18ca0b",
    "frontend/package-lock.json": "6f00160086f042546916e3b239035d0346b51aab3524f3b8a09308a49d37c2ba",
    "frontend/package.json": "4e9394e3c087a6dbed26e7d410a85d1ed4e2da629c6def4760fe30c208af4647",
    "frontend/src/main.ts": "d1e16ae5321848bbdc78f1ef820bc89b50c093d5b1d93c2cde2e690ee4a397d9",
    "frontend/tsconfig.json": "8506ca174fb838224b605a0b201fbf1162460b8f3169812914522cf87a7b043d",
    "p0-smoke/Cargo.toml": "16737915ead7696acfa03b055b6dab0bbd5b7dc310fe65ac6d6d59accee5cbb3",
    "p0-smoke/src/main.rs": "0e7600cb4ee4618f4804352c5a001029bf2da882205bc68ba7983526c4bfc3de",
}
# npm锁/40字节入口不等于实际编译器闭包；固定已读启动链和本机已安装编译器字节。
TS_EXECUTION_SHA256 = {
    "typescript/bin/tsc": "2219f428a7e55aaf1f7ad85b9b0f0cf5078aeb76ccc9a7c6036c92d48f492ffd",
    "typescript/package.json": "3722b30210616a13a3213ded11575ba6b2dbab10c32a5ef67afca8513e27017e",
    "typescript/lib/tsc.js": "cbdfbf11c26ed00dfc073155e316a42d6d6d8a387be61006b82fa9aa93ac572e",
    "typescript/lib/getExePath.js": "96c10fd3a18e165d7323de8e314ac8d755ad96811f9fbc304a5b3ba4e05285cc",
    "@typescript/typescript-linux-x64/package.json": "d229521d1ab1d09e60eeb887c8be8e9454a1ea184fe801dcbfa276da3c569cf7",
    "@typescript/typescript-linux-x64/lib/tsc": "4f2de678286401759b3fb4475bafe35b8f32b4b3a07d92642bbf37eadc9b34a4",
}
# 独立签收：20261213T010041918754Z-P0-SETUP-safety-73d8aa4cbca6，18项Pass/exit0。
# 仅批准以下同字节候选执行完整setup，不代表完整setup已通过；变更不得自动更新。
APPROVED_RUNTIME_SHA256: dict[str, str] = {
    "disk_budget.py": "443a96cac1660d7a216fc0203b3155a112afa6a9915331b7a0f9e5e30f26309d",
    "environment.py": "583bfd4f7a1a417ecd6b75f2762456d0d8b213d1195de1fdb0a927394dd7d7ca",
    "exec_child.py": "9b855c3d752e110e21695dc7ce7fecbabc4810e75916bceb2ff456db26a65af6",
    "receipt.py": "7ac432e148a0572815efcdef5d81f787ff6f73155dab10d3bce6e9863b559926",
    "run_gate.py": "fadae18dd9df8d61fdbe53e4584b8ac3bab5804d17c1de61d127164154865222",
    "runtime.py": "e24b82e2d77e99a03017b6508686caac8a0131904fe74e9a3573bb20b069494e",
    "tool-paths.json": "c673314e12ce74834adb7bd79fcc462ff4c7d438bc4a1c7d6c60d6affc36b887",
    "tool-pins.json": "12936ceb7fabfb8f8fe8e0366f441f9c3a7f1fa38ccaffe978a88bca2d12beef",
    "with_env.py": "92e317f60f624a77f077d5aba857ba00cb7e50d024cb572c84d4c12a3cc51284",
}
CLEAN_ENV = {
    "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "TZ": "UTC",
    "PYTHONDONTWRITEBYTECODE": "1", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_OPTIONAL_LOCKS": "0",
}
NOT_COVERED = [
    "安全小负载不是 M1/M2/M3/B1/B4/B5 或 Phase 0 全部签收，不启动专项/业务网络/大文件",
    "safety-only 的 gate 探针只证明实际 loader/runtime 共享锁层，不证明 gate 端到端成功",
    "未测浏览器、IME、托盘、拖拽、打包、干净机及缺失平台；缺依赖不是 Pivot",
    "不读 docs/specs 正文，只检查 Git 变化元数据；Oracle 不改；不读取旧仓源码",
    "受控注入不等于恶意代码沙箱；外部 SIGKILL、掉电、不可中断内核 I/O 不承诺完整收据",
]


class Verdict(Exception):
    def __init__(self, state: str, message: str):
        super().__init__(message)
        self.state = state


def require(condition: bool, message: str, state: str = "Fail") -> None:
    if not condition:
        raise Verdict(state, message)


def now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="microseconds")


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path: Path, value: object) -> None:
    with path.open("x", encoding="utf-8") as stream:
        os.chmod(path, 0o600)
        json.dump(value, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())


def text_file(path: Path, text: str) -> None:
    with path.open("x", encoding="utf-8") as stream:
        os.chmod(path, 0o600)
        stream.write(text)
        stream.flush()
        os.fsync(stream.fileno())


def identity(pid: int) -> dict | None:
    try:
        text = Path(f"/proc/{pid}/stat").read_text()
        fields = text[text.rfind(")") + 2:].split()
        return {"pid": pid, "start": int(fields[19]), "ppid": int(fields[1]),
                "pgid": int(fields[2]), "sid": int(fields[3]), "state": fields[0]}
    except (FileNotFoundError, ProcessLookupError):
        return None


def same_process(info: dict) -> dict | None:
    current = identity(info["pid"])
    return current if current and current["start"] == info["start"] else None


def children(root_pid: int) -> dict[tuple[int, int], dict]:
    # 只沿自有 children 链走，并复核 parent/start 与实时 ppid，不能接管重用的 PID。
    found = {}
    root = identity(root_pid)
    pending = [root] if root is not None else []
    while pending:
        parent = pending.pop()
        try:
            if same_process(parent) is None:
                continue
            tasks = list(Path(f"/proc/{parent['pid']}/task").iterdir())
        except (FileNotFoundError, ProcessLookupError):
            continue
        for task in tasks:
            try:
                values = (task / "children").read_text().split()
            except (FileNotFoundError, ProcessLookupError):
                continue
            for value in values:
                info = identity(int(value))
                if info is None or info["ppid"] != parent["pid"] or same_process(parent) is None:
                    continue
                key = info["pid"], info["start"]
                if key not in found:
                    found[key] = info
                    pending.append(info)
    return found


def signal_owned(info: dict, signum: int, owned: dict) -> bool:
    # 两次启动身份核对 + pidfd；PID 重用不当作原进程，更不能向它发送信号。
    key = info["pid"], info["start"]
    require(key in owned, "拒绝向未观察为自有子孙的 PID 发信号")
    try:
        fd = os.pidfd_open(info["pid"])
        try:
            if same_process(info) is None:
                return False
            signal.pidfd_send_signal(fd, signum)
            return True
        finally:
            os.close(fd)
    except (FileNotFoundError, ProcessLookupError):
        return False


def subreaper(value: int) -> int:
    libc = ctypes.CDLL(None, use_errno=True)
    old = ctypes.c_int()
    require(libc.prctl(37, ctypes.byref(old), 0, 0, 0) == 0, "无法读取独立 subreaper 状态", "Blocked")
    require(libc.prctl(36, value, 0, 0, 0) == 0, "无法设置独立 subreaper", "Blocked")
    return old.value


def snapshot() -> dict:
    sources = {}
    for path in sorted(WORKSPACE.rglob("*")):
        require(not path.is_symlink(), f"workspace 符号链接需独立复核：{path}")
        if path.is_file():
            sources[str(path.relative_to(WORKSPACE))] = digest(path)
    product = []
    for name in ("crates", "apps"):
        require((ROOT / name).is_dir() and not (ROOT / name).is_symlink(), "产品目录异常")
        for path in sorted((ROOT / name).rglob("*")):
            require(not path.is_symlink(), "产品目录不允许符号链接")
            if path.is_file():
                require(path.name == ".gitkeep" and path.stat().st_size == 0, f"出现 Phase 1 源码：{path}")
                product.append(str(path.relative_to(ROOT)))
    for name in ("Cargo.toml", "Cargo.lock", "package.json"):
        require(not (ROOT / name).exists(), f"根目录出现未授权 manifest：{name}")
    return {"sources": sources, "baselines": {name: digest(ROOT / name) for name in BASELINES},
            "productPlaceholders": product}


def load_public(name: str):
    # 只在受独立监护的子进程中使用，不在监护者中安装公共信号或锁处理。
    key = f"_p0_independent_probe_{name}"
    spec = importlib.util.spec_from_file_location(key, TOOLS / f"{name}.py")
    require(spec is not None and spec.loader is not None, f"公共模块缺失：{name}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[key] = module
    try:
        source = TOOLS / f"{name}.py"
        exec(compile(source.read_bytes(), str(source), "exec"), module.__dict__)
    except BaseException:
        del sys.modules[key]
        raise
    return module


def worker_argv(role: str, case: Path) -> list[str]:
    return [PYTHON, "-I", str(SELF), "--root", str(ROOT), "--output-dir", str(case), "--_worker", role]


def public_argv(entry: str, case: Path, argv: list[str], timeout: float) -> list[str]:
    result = [PYTHON, "-I", str(TOOLS / entry), "--root", str(ROOT), "--label", "independent-safety",
              "--cwd", str(WORKSPACE), "--parent", str(case / "public"), "--timeout", str(timeout), "--", *argv]
    return result


def worker(role: str, case: Path) -> int:
    # 这些都是固定的小负载探针；无任意 shell/远端目标或通用命令执行入口。
    plan = json.loads((case / "plan.json").read_text())
    if role in ("leaf", "sleeper"):
        if role == "sleeper":
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            save(case / "sleeper-ready.json", identity(os.getpid()))
            time.sleep(50)
            return 0
        child = subprocess.Popen(worker_argv("sleeper", case), env=dict(CLEAN_ENV), start_new_session=True)
        save(case / "leaf-ready.json", {"self": identity(os.getpid()), "child": identity(child.pid)})
        # 叶任务有50秒硬上限，故障时由独立外层更早回收；不制造无界后台负载。
        try:
            return child.wait(timeout=50)
        except subprocess.TimeoutExpired:
            return 21
    if role == "canary":
        stop = [False]
        signal.signal(signal.SIGTERM, lambda *_: stop.__setitem__(0, True))
        save(case / "canary-ready.json", identity(os.getpid()))
        deadline = time.monotonic() + 480
        while not stop[0] and time.monotonic() < deadline:
            time.sleep(0.05)
        return 0

    if role in ("holder", "contender"):
        entry = load_public(plan["loader"])
        receipt = entry.load_receipt()
        runtime = receipt.load("runtime")
        try:
            with runtime.scope(ROOT) as run:
                save(case / "lock-acquired.json", {"identity": identity(os.getpid()), "lifecycle": run.snapshot()})
                if role == "holder":
                    deadline = time.monotonic() + 16
                    while run.cancel_at is None and time.monotonic() < deadline:
                        time.sleep(0.05)
        except runtime.SerialBusy:
            save(case / "lock-denied.json", {"reason": "SerialBusy", "identity": identity(os.getpid())})
            return 10
        return 0

    if role in ("fd-parent", "fd-child"):
        runtime = load_public("receipt").load("runtime")
        if role == "fd-child":
            fd = int(os.environ.pop("P0_TEST_BARRIER_FD"))
            require(os.read(fd, 1) == b"G", "独立锁探针屏障失败")
            os.close(fd)
            try:
                with runtime.scope(ROOT):
                    save(case / "fd-child-acquired.json", identity(os.getpid()))
            except (RuntimeError, BlockingIOError, ValueError) as error:
                save(case / "fd-child-denied.json", {"error": f"{type(error).__name__}: {error}"})
                return 10
            return 0
        with runtime.scope(ROOT) as run:
            with runtime.scope(ROOT) as nested:
                require(nested is run, "同进程合法嵌套 scope 并未重入")
            read_fd, write_fd = os.pipe()
            fake = os.open(ROOT / "target/phase0/serial.lock", os.O_RDWR | os.O_NOFOLLOW)
            passed = fake if plan["forged"] else run.fd
            env = dict(CLEAN_ENV, P0_SERIAL_FD=str(passed), P0_TEST_BARRIER_FD=str(read_fd))
            try:
                child = subprocess.Popen(worker_argv("fd-child", case), env=env, pass_fds=(passed, read_fd),
                                         start_new_session=True)
                run.publish_group(child.pid)
                os.write(write_fd, b"G")
                os.close(write_fd)
                write_fd = -1
                code = child.wait(timeout=5)
                save(case / "fd-parent-result.json", {"child": child.pid, "exitCode": code,
                     "forged": plan["forged"], "lifecycle": run.snapshot()})
                return code
            finally:
                os.close(read_fd)
                os.close(fake)
                if write_fd >= 0:
                    os.close(write_fd)

    receipt = load_public("receipt")
    if role == "nested":
        save(case / "nested-ready.json", identity(os.getpid()))
        raw = receipt.run_command(root=ROOT, argv=worker_argv("leaf", case), cwd=WORKSPACE,
            label="independent-inner", parent=case / "public", timeout=plan["innerTimeout"])
    elif role == "keyboard":
        # 真正的 Python KeyboardInterrupt，而不只把 SIGINT 当异常的替代证据。
        def interrupt(_signum, _frame):
            raise KeyboardInterrupt("independent-controlled-SIGUSR1")
        with receipt.load("runtime").scope(ROOT):
            signal.signal(signal.SIGUSR1, interrupt)
            raw = receipt.run_command(root=ROOT, argv=worker_argv("nested", case), cwd=WORKSPACE,
                label="independent-outer-keyboard", parent=case / "public", timeout=90)
    elif role == "nested-normal":
        raw = receipt.run_command(root=ROOT, argv=[PYTHON, "-I", "-c", "print('legal-nested-ok')"],
            cwd=WORKSPACE, label="independent-inner-normal", parent=case / "public", timeout=8)
    elif role == "command":
        raw = receipt.run_command(root=ROOT, argv=plan["argv"], cwd=Path(plan["cwd"]),
            label="independent-command", parent=case / "public", timeout=plan["publicTimeout"])
    elif role == "cache-import-equivalence":
        # 必须真实测试公共 loader 是否读入陈旧 pyc；不删除或篡改他人缓存。
        loaded = load_public("with_env").load_receipt()
        require(loaded is load_public("run_gate").load_receipt(), "两个真实入口没有共享receipt实例")
        import types
        direct = types.ModuleType("_p0_direct_source_receipt")
        direct.__file__ = str(TOOLS / "receipt.py")
        exec(compile((TOOLS / "receipt.py").read_bytes(), str(TOOLS / "receipt.py"), "exec"), direct.__dict__)
        # 直接编译的是实际公共源码，不添加接口或改写分支；仅在受控子进程比较代码对象。
        for name in ("main", "_run_command_locked", "run_command"):
            first, second = getattr(loaded, name).__code__, getattr(direct, name).__code__
            require(first == second, f"公共loader执行的{name}与当前源码代码对象不一致")
        save(case / "cache-import-equivalent.json", {"equivalent": True, "hasRunCommand": True,
             "sharedReceiptInstance": True})
        return 0
    elif role == "host-injection":
        # 注入发生在可信 Python 启动后，绝不让待验 loader 先控制外层监护解释器。
        os.environ.update(plan["injections"])
        entry = load_public("with_env")
        argv = public_argv("with_env.py", case, plan["argv"], 10)
        sys.argv = argv[2:]
        return entry.main()
    elif role == "explicit-injection":
        policy = receipt.load("environment")
        results = []
        for key, value in plan["injections"].items():
            env = policy.isolated_environment(ROOT)
            env[key] = value
            raw = receipt.run_command(root=ROOT, argv=plan["argv"], cwd=WORKSPACE,
                label=f"reject-{key}", parent=case / "public", timeout=5, env=env)
            message = str(raw.get("launchError"))
            require(raw.get("exitCode") is None and key in message
                    and ("环境变量名" in message or "固定项变化" in message),
                    f"未在启动前拒绝显式注入：{key}")
            require(receipt.cli_code(raw) == 125 and not raw.get("serialBusy")
                    and not raw.get("timedOut") and not raw.get("interrupted")
                    and not raw.get("captureErrors"), "拒绝类公共退出语义变化")
            require(not (Path(raw["receiptDirectory"]) / "launch.json").exists(), "拒绝前已创建子命令")
            results.append({"key": key, "refused": True, "publicCliCode": receipt.cli_code(raw),
                            "receiptDirectory": raw["receiptDirectory"]})
        save(case / "injection-results.json", results)
        return 0
    elif role == "config-injection":
        raw = receipt.run_command(root=ROOT, argv=plan["argv"], cwd=Path(plan["cwd"]),
            label="reject-config", parent=case / "public", timeout=5)
        require(raw.get("exitCode") is None and "配置" in str(raw.get("launchError"))
                and str(Path(plan["cwd"]) / ".cargo/config.toml") in str(raw.get("launchError")),
                "未由本次cwd Cargo配置在启动前拒绝，不能把无关祖先配置错误算通过")
        require(receipt.cli_code(raw) == 125 and not raw.get("serialBusy")
                and not raw.get("timedOut") and not raw.get("interrupted")
                and not raw.get("captureErrors"), "配置拒绝必须保留公共125，不能伪造子命令exit0")
        require(not (Path(raw["receiptDirectory"]) / "launch.json").exists(), "配置拒绝前已创建子命令")
        save(case / "config-denied.json", {"launchError": raw["launchError"], "publicCliCode": 125,
             "childExitCode": None, "receiptDirectory": raw["receiptDirectory"]})
        # 0 是独立断言成立，不是改写公共125；完整原始公共收据仍保留真实拒绝。
        return 0
    elif role == "scope-refusal":
        import threading
        runtime = receipt.load("runtime")
        results = []
        with runtime.scope(ROOT) as run:
            def attempt():
                try:
                    with runtime.scope(ROOT):
                        pass
                except RuntimeError as error:
                    results.append({"case": "non-main-thread", "error": str(error)})
                else:
                    results.append({"case": "non-main-thread", "unexpectedAcquired": True})
            thread = threading.Thread(target=attempt, daemon=True)
            thread.start()
            thread.join(timeout=2)
            require(not thread.is_alive() and len(results) == 1 and "主线程" in results[0].get("error", ""),
                    "非主线程重入未被拒绝或死锁")
            run.busy = True
            try:
                try:
                    with runtime.scope(ROOT):
                        pass
                except RuntimeError as error:
                    require("活跃命令" in str(error), "忙重入拒绝归因不符")
                    results.append({"case": "active-command-scope", "error": str(error)})
                else:
                    raise Verdict("Fail", "活跃命令scope允许同进程重入")
            finally:
                run.busy = False
        save(case / "scope-refusal.json", results)
        return 0
    elif role == "argv-injection":
        results = []
        cargo = json.loads((TOOLS / "tool-paths.json").read_text())["cargo"]
        for suffix in (["--config", 'build.rustc-wrapper="unapproved"'],
                       ["--config=net.offline=true"], ["--registry=unapproved"]):
            try:
                receipt.run_command(root=ROOT, argv=[cargo, "--version", *suffix], cwd=WORKSPACE,
                    label="reject-argv", parent=case / "public", timeout=5)
            except ValueError as error:
                require("Cargo" in str(error), "命令覆盖未由 Cargo 策略拒绝")
                results.append({"suffix": suffix, "error": str(error)})
            else:
                raise Verdict("Fail", "Cargo 调用方配置/源覆盖未在启动前拒绝")
        save(case / "argv-denied.json", results)
        return 0
    else:
        raise Verdict("Fail", f"未知独立工作角色：{role}")
    print(json.dumps(raw, ensure_ascii=False, separators=(",", ":"), allow_nan=False), flush=True)
    return receipt.cli_code(raw)


class Supervisor:
    """不依赖公共 receipt/runtime 的外层收据和看门狗；同一时间仅一条被测运行树。"""
    def __init__(self, output: Path):
        self.output = output
        self.stop_signal = None
        self.started = time.monotonic()
        self.active = {}
        self.commands = []
        self.previous_handlers = {}
        self.old_subreaper = None

    def install(self) -> None:
        require(sys.platform == "linux" and hasattr(os, "pidfd_open")
                and hasattr(signal, "pidfd_send_signal"), "独立安全测试需要 Linux pidfd/proc", "Blocked")
        require(not children(os.getpid()), "独立外层必须无既有子进程；不接管别的会话", "Blocked")
        self.old_subreaper = subreaper(1)
        for signum in (signal.SIGTERM, signal.SIGINT):
            self.previous_handlers[signum] = signal.signal(signum, self.on_signal)

    def on_signal(self, signum, _frame) -> None:
        self.stop_signal = self.stop_signal or signum

    def case(self, label: str, **plan) -> Path:
        require(self.stop_signal is None, "独立外层已中断，不继续启动测试")
        case = self.output / f"{len(list(self.output.glob('*-case-*'))):02d}-case-{label}-{uuid.uuid4().hex[:6]}"
        # 文件名固定前缀便于列证，但每次只新建；不会覆盖上次运行或测试作者成果。
        case.mkdir(mode=0o700)
        (case / "public").mkdir(mode=0o700)
        save(case / "plan.json", plan)
        return case

    def observe(self, handle: dict) -> None:
        current = {key: value for key, value in children(os.getpid()).items() if key not in handle["baseline"]}
        # baseline 中的持锁探针本身及其树不属于 contender；不能因有意锁争用接管它们。
        for key, info in current.items():
            chain = info
            excluded = False
            seen = set()
            while chain and chain["ppid"] != os.getpid() and chain["ppid"] not in seen:
                seen.add(chain["ppid"])
                parent = identity(chain["ppid"])
                if parent and (parent["pid"], parent["start"]) in handle["baseline"]:
                    excluded = True
                    break
                chain = parent
            if not excluded:
                handle["owned"][key] = info
        shape = sorted((key, value["ppid"], value["state"]) for key, value in current.items())
        if shape != handle.get("lastShape"):
            handle["events"].append({"at": now(), "processes": list(current.values())})
            handle["lastShape"] = shape

    def start(self, case: Path, argv: list[str], *, name: str = "command", cwd: Path = WORKSPACE) -> dict:
        require(self.stop_signal is None, "外层中断后不启动新命令")
        require(not self.active, "禁止并行启动被测运行树")
        baseline = children(os.getpid())
        for existing in (case / f"{name}.json", case / f"{name}-exit.json"):
            require(not existing.exists(), "独立收据已存在，不覆盖")
        record = {"argv": argv, "cwd": str(cwd), "environment": CLEAN_ENV, "startedAt": now(),
                  "kind": "independent-supervisor-not-public-receipt", "maximumSafetyDeadlineSeconds": 48,
                  "watchdogPolicy": "finish() may set a shorter safety deadline; full smoke build may use timeout+40"}
        save(case / f"{name}.json", record)
        out = (case / f"{name}-stdout.log").open("xb")
        err = (case / f"{name}-stderr.log").open("xb")
        os.chmod(out.name, 0o600)
        os.chmod(err.name, 0o600)
        try:
            process = subprocess.Popen(argv, cwd=cwd, env=dict(CLEAN_ENV), stdin=subprocess.DEVNULL,
                                       stdout=out, stderr=err, start_new_session=True)
        except BaseException as error:
            message = f"{type(error).__name__}: {error}"
            err.write((message + "\n").encode())
            for stream in (out, err):
                stream.flush()
                os.fsync(stream.fileno())
                stream.close()
            save(case / f"{name}-exit.json", {"argv": argv, "cwd": str(cwd), "exitCode": None,
                 "startedAt": record["startedAt"], "endedAt": now(), "launchError": message,
                 "problem": "independent-launch-failed-no-child-exit-to-report"})
            raise
        info = identity(process.pid)
        if info is None:
            # 极短失败也记录实际退出；绝不对不明身份PID发信号。
            code = process.wait(timeout=1)
            out.close()
            err.close()
            save(case / f"{name}-exit.json", {"argv": argv, "exitCode": code, "endedAt": now(),
                 "problem": "identity-unavailable-before-supervision", "startedAt": record["startedAt"]})
            raise Verdict("Fail", "启动后无法记录受测PID身份，原始日志保留")
        handle = {"process": process, "case": case, "name": name, "out": out, "err": err,
                  "baseline": baseline, "owned": {(info["pid"], info["start"]): info},
                  "root": info, "events": [], "started": time.monotonic(), "record": record,
                  "rescue": False, "sent": [], "reapedBySupervisor": []}
        self.active[process.pid] = handle
        return handle

    def wait_ready(self, handle: dict, filename: str, timeout: float = 12) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.stop_signal is None:
            self.observe(handle)
            path = handle["case"] / filename
            if path.is_file():
                try:
                    json.loads(path.read_text())
                    return True
                except (ValueError, OSError):
                    pass
            if handle["process"].poll() is not None:
                return False
            time.sleep(0.02)
        return False

    def cleanup(self, handle: dict) -> None:
        handle["rescue"] = True
        # 只处理本次树中实际记录过的启动身份；保留 baseline（例如自有 canary）不动。
        for signum, seconds in ((signal.SIGTERM, 1.5), (signal.SIGKILL, 2.5)):
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                self.observe(handle)
                live = [info for info in handle["owned"].values() if same_process(info)]
                if not live:
                    return
                for info in reversed(live):
                    if signal_owned(info, signum, handle["owned"]):
                        handle["sent"].append({"pid": info["pid"], "start": info["start"], "signal": int(signum)})
                handle["process"].poll()
                self.reap_owned(handle)
                time.sleep(0.02)

    def reap_owned(self, handle: dict) -> None:
        # Popen 自己 wait 直属 PID；只收养本次记录过且已重新挂到本外层的子孙。
        for info in handle["owned"].values():
            current = same_process(info)
            if current and current["ppid"] == os.getpid() and info["pid"] != handle["process"].pid:
                try:
                    pid, status = os.waitpid(info["pid"], os.WNOHANG)
                    if pid:
                        handle["reapedBySupervisor"].append({"pid": pid, "start": info["start"],
                            "waitStatus": status, "exitCode": os.waitstatus_to_exitcode(status)})
                except ChildProcessError:
                    pass

    def finish(self, handle: dict, *, timeout: float = 48) -> dict:
        process = handle["process"]
        problem = None
        try:
            while process.poll() is None:
                self.observe(handle)
                if (self.stop_signal is not None or time.monotonic() > handle["started"] + timeout
                        or time.monotonic() > self.started + 900):
                    problem = "independent-watchdog-or-interrupt"
                    self.cleanup(handle)
                    break
                time.sleep(0.02)
            # 退出不等于回收：给公共运行器极短的 /proc 可见性收敛时间，不由外层悄悄代劳。
            self.observe(handle)
            deadline = time.monotonic() + 0.4
            remaining = [info for info in handle["owned"].values() if same_process(info)]
            while remaining and time.monotonic() < deadline:
                process.poll()
                self.observe(handle)
                remaining = [info for info in handle["owned"].values() if same_process(info)]
                time.sleep(0.02)
            if remaining:
                problem = problem or "public-returned-with-live-or-zombie-owned-processes"
                self.cleanup(handle)
            code = process.wait(timeout=2)
        except BaseException as error:
            problem = f"independent-supervision-error: {type(error).__name__}: {error}"
            self.cleanup(handle)
            try:
                code = process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                code = None
        finally:
            self.reap_owned(handle)
            for stream in (handle["out"], handle["err"]):
                stream.flush()
                os.fsync(stream.fileno())
                stream.close()
            self.active.pop(process.pid, None)
        still_present = [current for info in handle["owned"].values() if (current := same_process(info)) is not None]
        result = {"argv": handle["record"]["argv"], "cwd": handle["record"]["cwd"],
                  "startedAt": handle["record"]["startedAt"], "endedAt": now(), "exitCode": code,
                  "durationSeconds": round(time.monotonic() - handle["started"], 6),
                  "actualWatchdogTimeoutSeconds": timeout,
                  "rootIdentity": handle["root"], "observedOwnedIdentities": list(handle["owned"].values()),
                  "processObservations": handle["events"], "remainingSameIdentity": still_present,
                  "independentRescueUsed": handle["rescue"], "independentSignals": handle["sent"],
                  "reapedByIndependentSupervisor": handle["reapedBySupervisor"], "problem": problem,
                  "stdoutPath": str(handle["case"] / f"{handle['name']}-stdout.log"),
                  "stderrPath": str(handle["case"] / f"{handle['name']}-stderr.log")}
        save(handle["case"] / f"{handle['name']}-exit.json", result)
        self.commands.append(result)
        require(not still_present, "独立 SIGKILL 后仍有自有 PID；停止整个验收，不再启动负载")
        return result

    def command(self, case: Path, argv: list[str], *, timeout: float = 48, cwd: Path = WORKSPACE) -> dict:
        return self.finish(self.start(case, argv, cwd=cwd), timeout=timeout)

    def close(self) -> None:
        for handle in list(self.active.values()):
            self.cleanup(handle)
            self.finish(handle, timeout=0)
        for signum, previous in self.previous_handlers.items():
            signal.signal(signum, previous)
        if self.old_subreaper is not None:
            subreaper(self.old_subreaper)


def assert_clean(raw: dict, expected: int | tuple[int, ...] = 0) -> None:
    choices = (expected,) if isinstance(expected, int) else expected
    require(raw["exitCode"] in choices, f"真实退出码不符：{raw['exitCode']}，见 {raw['stderrPath']}")
    require(not raw["problem"] and not raw["independentRescueUsed"]
            and not raw["reapedByIndependentSupervisor"] and not raw["remainingSameIdentity"],
            f"公共运行器未自行完整回收；独立监护不能替它凑 Pass：{raw['stderrPath']}")


def receipts(case: Path, minimum: int) -> list[dict]:
    records = []
    for command in sorted((case / "public").rglob("command.json")):
        directory = command.parent
        require(all((directory / name).is_file() for name in ("stdout.log", "stderr.log", "exit.json")),
                f"逐层真实收据不齐：{directory}")
        start = json.loads(command.read_text())
        end = json.loads((directory / "exit.json").read_text())
        require(start["argv"] == end["argv"] and start["cwd"] == end["cwd"], "收据 argv/cwd 不一致")
        require(start["startedAt"] == end["startedAt"] and bool(end["endedAt"]), "收据时间不完整")
        require(datetime.fromisoformat(end["endedAt"]) >= datetime.fromisoformat(start["startedAt"])
                and isinstance(end.get("durationSeconds"), (int, float)) and end["durationSeconds"] >= 0,
                "收据时间顺序/时长不合法")
        require(directory.stat().st_mode & 0o777 == 0o700, "公共收据目录权限不是0700")
        for name in ("command.json", "stdout.log", "stderr.log", "exit.json"):
            path = directory / name
            require(not path.is_symlink() and path.stat().st_mode & 0o777 == 0o600,
                    f"公共收据文件权限/类型不符：{path}")
        require(not end.get("captureErrors"), f"公共采集/清理有错：{directory}")
        if end.get("exitCode") is not None:
            require((directory / "launch.json").is_file() and (directory / "provenance.json").is_file(),
                    f"实际运行缺启动/来源收据：{directory}")
            require(start.get("environmentState") == "validated", "命令在环境未验证时执行")
        else:
            require(not (directory / "launch.json").exists(), "启动拒绝却存在启动记录")
        lifecycle = end.get("lifecycle")
        require(lifecycle is None or not lifecycle.get("cleanupErrors"), "逐层生命周期仍有清理错误")
        end["directory"] = str(directory)
        records.append(end)
    require(len(records) >= minimum, f"只找到{len(records)}层完整公共收据，要求至少{minimum}层")
    return records


class Acceptance:
    def __init__(self, output: Path, safety_only: bool):
        self.output, self.safety_only = output, safety_only
        self.supervisor = Supervisor(output)
        self.metrics = {"mode": "safety-only" if safety_only else "full-independent",
                        "safetyCases": [], "smokeBuild": "NotRun", "smokeRun": "NotRun", "typecheck": "NotRun"}
        self.errors = []
        self.before = None
        self.initial_head: str | None = None
        self.initial_branch: str | None = None

    def git(self, *args: str) -> bytes:
        case = self.supervisor.case("git")
        raw = self.supervisor.command(case, ["/usr/bin/git", "--no-optional-locks", "-C", str(ROOT), *args],
                                      cwd=ROOT, timeout=15)
        assert_clean(raw)
        return Path(raw["stdoutPath"]).read_bytes()

    def boundaries(self) -> None:
        head = self.git("rev-parse", "HEAD").decode().strip()
        branch = self.git("branch", "--show-current").decode().strip()
        if self.initial_head is None:
            self.initial_head = head
            self.initial_branch = branch
        else:
            require(head == self.initial_head, "HEAD 变化，需重新独立复核")
            require(branch == self.initial_branch, "分支变化，需重新独立复核")
        require(not self.git("diff", "--cached", "--name-status"), "暂存区非空；不修改或清理索引")
        require(not self.git("status", "--porcelain=v1", "--untracked-files=all", "--ignored=matching",
                             "--", "docs/specs", "tests/e2e-oracle", "crates", "apps"),
                "锁定区/Oracle/产品目录有变化；只问Git元数据，未读取specs正文")

    def available_slot(self) -> None:
        path = ROOT / "target/phase0/serial.lock"
        if not path.exists():
            return
        fd = os.open(path, os.O_RDWR | os.O_NOFOLLOW)
        try:
            require(stat.S_ISREG(os.fstat(fd).st_mode), "公共锁不是普通文件")
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise Verdict("Blocked", "公共串行槽已被占用；不运行、不终止他人") from None
        finally:
            os.close(fd)

    def trial(self, name: str, function) -> None:
        require(time.monotonic() <= self.supervisor.started + 900, "安全测试总预算900秒已耗尽")
        started = now()
        try:
            function()
            result = {"name": name, "state": "Pass", "startedAt": started, "endedAt": now()}
        except Exception as error:
            message = f"{type(error).__name__}: {error}"
            self.errors.append(message)
            result = {"name": name, "state": "Fail", "reason": message, "startedAt": started, "endedAt": now()}
        self.metrics["safetyCases"].append(result)
        save(self.output / f"trial-{len(self.metrics['safetyCases']):02d}.json", result)
        require(self.supervisor.stop_signal is None, "独立验收外层收到中断；停止后续测试")
        require(not children(os.getpid()), "独立用例后仍有子孙，不能启动下一用例")

    def raw_logs(self, entry: str) -> None:
        case = self.supervisor.case(f"raw-{entry}")
        out = b"p0-stdout\x00\xff\r\n" * 12000
        err = b"p0-stderr\x00\xfe\r\n" * 12000
        code = ("import sys; sys.stdout.buffer.write(b'p0-stdout\\x00\\xff\\r\\n'*12000); "
                "sys.stderr.buffer.write(b'p0-stderr\\x00\\xfe\\r\\n'*12000); sys.exit(7)")
        raw = self.supervisor.command(case, public_argv(entry, case, [PYTHON, "-I", "-c", code], 10))
        assert_clean(raw, 7)
        records = receipts(case, 1)
        require(len(records) == 1 and records[0]["exitCode"] == 7, "公共层未保留真实退出7")
        directory = Path(records[0]["directory"])
        require((directory / "stdout.log").read_bytes() == out and (directory / "stderr.log").read_bytes() == err,
                "二进制 stdout/stderr 截断或改变")

    def lifecycle(self, kind: str) -> None:
        import traceback

        # 同一独立外层的另一个自有 session 是不应被公共取消触及的 canary。
        # 它不是别的会话的真实进程；被测树外的进程一律不终止。
        canary_case = self.supervisor.case("outside-tree-canary")
        canary = self.supervisor.start(canary_case, worker_argv("canary", canary_case), name="canary")
        ready_matched = False
        lifecycle_error = shutdown_error = None
        outcome = {"kind": kind, "lifecycleFailure": None, "canaryShutdownFailure": None}
        try:
            ready = self.supervisor.wait_ready(canary, "canary-ready.json", 3)
            self.supervisor.active.pop(canary["process"].pid)
            require(ready, "独立 canary 未就绪")
            ready_identity = json.loads((canary_case / "canary-ready.json").read_text())
            current = same_process(canary["root"])
            require(all(ready_identity[key] == canary["root"][key] for key in ("pid", "start"))
                    and current is not None and current["state"] != "Z", "canary 就绪身份不符或已退出")
            ready_matched = True
            self._lifecycle(kind)
            current = same_process(canary["root"])
            require(current is not None and current["state"] != "Z",
                    "公共取消错误终止了不属于其树的 canary")
            save(canary_case / "survived.json", {"identity": current, "at": now(),
                 "after": kind, "survivedPublicCancellation": True})
        except BaseException as error:
            lifecycle_error = error
            outcome["lifecycleFailure"] = {"type": type(error).__name__, "message": str(error),
                                           "traceback": traceback.format_exc()}
        finally:
            self.supervisor.active[canary["process"].pid] = canary
            # 只给独立 canary 从收尾开始再留3秒；原始启动时间及公共命令时限均不变。
            shutdown_clock = time.monotonic()
            timeout_from_start = shutdown_clock - canary["started"] + 3
            expected_stop = {"startedAt": now(), "normalShutdownBudgetSeconds": 3,
                             "timeoutFromCommandStartSeconds": timeout_from_start,
                             "readyIdentityMatched": ready_matched, "identity": canary["root"],
                             "signal": int(signal.SIGTERM), "signalSent": False}
            try:
                try:
                    current = same_process(canary["root"])
                    if ready_matched and current is not None and current["state"] != "Z":
                        expected_stop["signalSent"] = signal_owned(
                            canary["root"], signal.SIGTERM, canary["owned"])
                    # 预期正常终止与 cleanup() 救援信号分开记；正常路径只发这一次TERM。
                    save(canary_case / "canary-normal-stop.json", expected_stop)
                finally:
                    raw = self.supervisor.finish(canary, timeout=timeout_from_start)
                require(expected_stop["signalSent"] and raw["exitCode"] == 0,
                        f"独立 canary 未经预期TERM正常退出：{raw['stderrPath']}")
                require(not raw["problem"] and not raw["independentRescueUsed"]
                        and not raw["independentSignals"] and not raw["reapedByIndependentSupervisor"]
                        and not raw["remainingSameIdentity"],
                        f"独立 canary 收尾需救援或有遗留，不能通过：{raw['stderrPath']}")
                require({(info["pid"], info["start"]) for info in raw["observedOwnedIdentities"]}
                        == {(canary["root"]["pid"], canary["root"]["start"])},
                        "独立 canary 收尾观察到额外子孙，不能充当公共树回收")
                outcome["canaryNormalShutdown"] = {"exitCode": raw["exitCode"],
                    "directChildWaitCompleted": True, "receipt": str(canary_case / "canary-exit.json")}
            except BaseException as error:
                shutdown_error = error
                outcome["canaryShutdownFailure"] = {"type": type(error).__name__, "message": str(error),
                                                     "traceback": traceback.format_exc()}
            save(canary_case / "lifecycle-outcome.json", outcome)
        # 两处失败分别留原始 traceback；收尾失败不得覆盖公共生命周期的首个异常。
        if lifecycle_error is not None and shutdown_error is not None:
            raise BaseExceptionGroup(f"公共生命周期与独立canary收尾均失败：{canary_case}/lifecycle-outcome.json",
                                     [lifecycle_error, shutdown_error])
        if lifecycle_error is not None:
            raise lifecycle_error
        if shutdown_error is not None:
            raise shutdown_error

    def _lifecycle(self, kind: str) -> None:
        case = self.supervisor.case(kind, innerTimeout=6 if kind == "inner-timeout" else 90)
        command = worker_argv("keyboard", case) if kind == "keyboard" else public_argv(
            "receipt.py", case, worker_argv("nested", case), 6 if kind == "outer-timeout" else 90)
        handle = self.supervisor.start(case, command)
        ready = self.supervisor.wait_ready(handle, "sleeper-ready.json")
        sent = False
        if ready and kind in ("sigterm", "sigint", "keyboard"):
            signum = {"sigterm": signal.SIGTERM, "sigint": signal.SIGINT, "keyboard": signal.SIGUSR1}[kind]
            sent = signal_owned(handle["root"], signum, handle["owned"])
        save(case / "trigger.json", {"kind": kind, "ready": ready, "signalSent": sent, "at": now()})
        raw = self.supervisor.finish(handle)
        assert_clean(raw, {"outer-timeout": 124, "inner-timeout": 143, "sigterm": 143,
                           "sigint": 130, "keyboard": 130}[kind])
        require(ready, "未实际建立嵌套孙进程，不能把早期失败当作清理通过")
        records = receipts(case, 2)
        require(len(records) == 2, "嵌套必须有且只有外层/内层两组逐命令收据")
        require(any(record.get("lifecycle", {}).get("depth") == 0 for record in records)
                and any(record.get("lifecycle", {}).get("depth") == 1 for record in records), "嵌套归属深度不符")
        if kind.endswith("timeout"):
            require(any(record.get("timedOut") for record in records), "超时未记真实 timedOut")
        else:
            require(sent and any(record.get("interrupted") for record in records), "信号未传播/未记录")
        sleeper = json.loads((case / "sleeper-ready.json").read_text())
        leaf = json.loads((case / "leaf-ready.json").read_text())["self"]
        require(sleeper["sid"] == sleeper["pid"], "没有实际创建自行 setsid 的孙进程")
        require(all(same_process(info) is None for info in (sleeper, leaf)), "逐PID/start身份仍存活或为僵尸")
        observed = {(info["pid"], info["start"]) for info in raw["observedOwnedIdentities"]}
        require(all((info["pid"], info["start"]) in observed for info in (sleeper, leaf)),
                "仅凭worker自报不够：外层未独立观察到leaf/sleeper的真实启动身份")
        require(all(not record.get("launchError") or kind == "keyboard"
                    and "KeyboardInterrupt" in str(record["launchError"]) for record in records),
                "嵌套存在未预期启动/监督错误")
        adopted = [entry for record in records for entry in record["lifecycle"].get("adoptedExits", [])]
        require(any(entry["pid"] == sleeper["pid"] and isinstance(entry.get("waitStatus"), int)
                    and entry.get("exitCode") == -int(signal.SIGKILL) for entry in adopted),
                "忽略TERM的setsid孙进程缺公共层真实SIGKILL/wait回收收据")
        save(case / "assertions.json", {"state": "Pass", "receipts": [v["directory"] for v in records],
             "sleeperIdentity": sleeper, "leafIdentity": leaf, "publicRecoveredAllWithoutRescue": True,
             "independentlyObservedStartIdentities": True, "sleeperAdoptedWaitRecorded": True})

    def nested_normal(self) -> None:
        case = self.supervisor.case("normal-nested-public-command")
        raw = self.supervisor.command(case, public_argv("with_env.py", case,
                                      worker_argv("nested-normal", case), 12), timeout=18)
        assert_clean(raw)
        records = receipts(case, 2)
        require(len(records) == 2 and all(record.get("exitCode") == 0 for record in records),
                "真实公共命令合法嵌套失败或自死锁")
        require(any((Path(record["directory"]) / "stdout.log").read_bytes() == b"legal-nested-ok\n"
                    for record in records), "内层真实命令未运行")

    def fd_case(self, forged: bool) -> None:
        case = self.supervisor.case("forged-fd" if forged else "legal-fd-nesting", forged=forged)
        raw = self.supervisor.command(case, worker_argv("fd-parent", case), timeout=15)
        assert_clean(raw, 10 if forged else 0)
        require((case / ("fd-child-denied.json" if forged else "fd-child-acquired.json")).is_file(),
                "缺少实际继承FD判定证据")
        require(not forged or not (case / "fd-child-acquired.json").exists(), "另行open的伪造FD绕过锁")

    def lock_case(self, holder_loader: str, contender_loader: str, actual_with_env: bool = False,
                  actual_gate: bool = False) -> None:
        case = self.supervisor.case("shared-lock", loader=holder_loader)
        holder = self.supervisor.start(case, worker_argv("holder", case), name="holder")
        ready = self.supervisor.wait_ready(holder, "lock-acquired.json", 5)
        raw = None
        try:
            require(ready, "锁持有探针未取得实际串行槽")
            rival = case / "rival"
            rival.mkdir(mode=0o700)
            (rival / "public").mkdir(mode=0o700)
            save(rival / "plan.json", {"loader": contender_loader})
            if actual_gate:
                argv = [PYTHON, "-I", str(TOOLS / "run_gate.py"), "--root", str(ROOT),
                        "--item", "P0-SETUP", "--attempt", "1"]
            elif actual_with_env:
                marker = rival / "unexpected-execution"
                code = f"from pathlib import Path; Path({str(marker)!r}).write_text('executed')"
                argv = public_argv("with_env.py", rival, [PYTHON, "-I", "-c", code], 5)
            else:
                argv = worker_argv("contender", rival)
            # 唯一有意并发是共享锁负向探针；不允许两个真实负载同时工作。
            self.supervisor.active.pop(holder["process"].pid)
            try:
                handle = self.supervisor.start(rival, argv)
                raw = self.supervisor.finish(handle, timeout=5)
            finally:
                self.supervisor.active[holder["process"].pid] = holder
            assert_clean(raw, 10)
            require(not (rival / "unexpected-execution").exists(), "串行槽忙时执行了真实命令")
            if actual_gate:
                result = json.loads(Path(raw["stdoutPath"]).read_text().strip().splitlines()[-1])
                require(result["state"] == "Blocked" and result["metrics"].get("reason") == "serial-slot-busy",
                        "实际 gate 未在忙槽拒绝；不能把检查自身Fail当互斥成功")
                require(all(Path(p).exists() for p in result["evidencePaths"]), "实际 gate 的忙槽收据不齐")
            elif actual_with_env:
                records = receipts(rival, 1)
                require(len(records) == 1 and records[0].get("serialBusy") is True
                        and records[0].get("exitCode") is None and records[0].get("launchError"),
                        "真实with_env未保留忙锁拒绝收据，不能只凭CLI退出10签收")
            else:
                require((rival / "lock-denied.json").is_file(), "共享锁没有实际拒绝证据")
        finally:
            signal_owned(holder["root"], signal.SIGTERM, holder["owned"])
            ended = self.supervisor.finish(holder, timeout=5)
            assert_clean(ended)

    def injection(self, role: str) -> None:
        case = self.supervisor.case(role)
        injected = case / "injected-code-ran"
        ran = case / "normal-command-ran"
        payload = case / "payload.cjs"
        text_file(payload, f"require('fs').writeFileSync({json.dumps(str(injected))}, 'unexpected');\n")
        wrapper = case / "wrapper.sh"
        text_file(wrapper, f"#!/bin/sh\n/usr/bin/touch {str(injected)}\nexit 99\n")
        os.chmod(wrapper, 0o700)
        injections = {"RUSTC_WRAPPER": str(wrapper), "RUSTC_WORKSPACE_WRAPPER": str(wrapper),
                      "RUSTFLAGS": "--cfg=unapproved", "CARGO_ENCODED_RUSTFLAGS": "--cfg=unapproved",
                      "CARGO_SOURCE_CRATES_IO_REPLACE_WITH": "unapproved", "CARGO_HOME": str(case / "fake-home"),
                      "NODE_OPTIONS": f"--require={payload}", "NODE_PATH": str(case),
                      "LD_PRELOAD": str(case / "not-a-library.so"), "PYTHONPATH": str(case),
                      "BASH_ENV": str(wrapper), "CC": str(wrapper)}
        config = json.loads((TOOLS / "tool-paths.json").read_text())
        if role == "host-injection":
            js = ("const fs=require('fs'); fs.writeFileSync(" + json.dumps(str(ran))
                  + ", JSON.stringify(process.env));")
            argv = [config["node"], "-e", js]
        else:
            code = f"from pathlib import Path; Path({str(ran)!r}).write_text('unexpected')"
            argv = [PYTHON, "-I", "-c", code]
        # plan 在创建case时已写，额外请求只写新文件，worker固定读取最终plan输入文件名。
        request = {"argv": argv, "injections": injections}
        save(case / "injection-plan.json", request)
        # 不覆盖 plan.json：派生一个专属worker目录，证据仍属于本用例。
        target = case / "probe"
        target.mkdir(mode=0o700)
        (target / "public").mkdir(mode=0o700)
        save(target / "plan.json", request)
        raw = self.supervisor.command(target, worker_argv(role, target))
        assert_clean(raw)
        require(not injected.exists(), "受控注入代码实际执行")
        if role == "host-injection":
            require(ran.is_file(), "正常受控 Node 命令未运行，不能用早期失败冒充注入隔离")
            observed = json.loads(ran.read_text())
            require(not (set(injections) - {"CARGO_HOME"}) & set(observed), "子命令继承了未批准注入变量")
            require(observed.get("CARGO_HOME") == str(ROOT / "target/phase0/cargo-home"), "隔离 CARGO_HOME 被改")
            receipts(target, 1)
        else:
            require(not ran.exists(), "显式注入在拒绝之前启动了子命令")
            results = json.loads((target / "injection-results.json").read_text())
            require(len(results) == len(injections), "显式注入用例被跳过")
            receipts(target, len(injections))

    def configuration(self) -> None:
        case = self.supervisor.case("cwd-config-injection")
        cwd = case / "unapproved-config"
        (cwd / ".cargo").mkdir(parents=True, mode=0o700)
        marker = case / "unexpected-execution"
        text_file(cwd / ".cargo/config.toml", '[build]\nrustc-wrapper = "/not-approved"\n')
        probe = case / "probe"
        probe.mkdir(mode=0o700)
        (probe / "public").mkdir(mode=0o700)
        save(probe / "plan.json", {"cwd": str(cwd), "argv": [PYTHON, "-I", "-c",
             f"from pathlib import Path; Path({str(marker)!r}).write_text('unexpected')"]})
        raw = self.supervisor.command(probe, worker_argv("config-injection", probe))
        assert_clean(raw)
        require(not marker.exists(), "未批准的cwd Cargo配置未阻断真实命令")
        receipts(probe, 1)
        extra = self.supervisor.case("argv-config-injection")
        assert_clean(self.supervisor.command(extra, worker_argv("argv-injection", extra)))

    def safety(self) -> None:
        def cache_equivalence():
            case = self.supervisor.case("cache-import-equivalence")
            assert_clean(self.supervisor.command(case, worker_argv("cache-import-equivalence", case), timeout=8))
        self.trial("public-loader-bytecode-matches-current-source", cache_equivalence)
        self.trial("receipt-cli-real-binary-logs-exit7", lambda: self.raw_logs("receipt.py"))
        self.trial("with-env-cli-real-binary-logs-exit7", lambda: self.raw_logs("with_env.py"))
        self.trial("actual-public-command-nested-no-deadlock", self.nested_normal)
        for kind in ("outer-timeout", "inner-timeout", "sigterm", "sigint", "keyboard"):
            self.trial(kind, lambda kind=kind: self.lifecycle(kind))
        self.trial("gate-loader-vs-with-env-loader-lock", lambda: self.lock_case("run_gate", "with_env"))
        self.trial("with-env-loader-vs-gate-loader-lock", lambda: self.lock_case("with_env", "run_gate"))
        self.trial("actual-with-env-respects-gate-loader-lock", lambda: self.lock_case("run_gate", "with_env", True))
        self.trial("legal-inherited-fd-and-same-process-nesting", lambda: self.fd_case(False))
        self.trial("forged-reopened-fd-refused", lambda: self.fd_case(True))
        def scope_refusal():
            case = self.supervisor.case("scope-refusal")
            assert_clean(self.supervisor.command(case, worker_argv("scope-refusal", case), timeout=6))
        self.trial("non-main-and-active-scope-reentry-refused", scope_refusal)
        self.trial("host-injection-stripped-before-real-node", lambda: self.injection("host-injection"))
        self.trial("explicit-injection-refused-before-command", lambda: self.injection("explicit-injection"))
        self.trial("cargo-cwd-and-argv-config-refused", self.configuration)
        self.metrics["safetyState"] = "Fail" if self.errors else "Pass"

    def public_command(self, label: str, argv: list[str], cwd: Path = WORKSPACE, timeout: float = 60,
                       allowed_exits: tuple[int, ...] = (0,)) -> dict:
        case = self.supervisor.case(label, argv=argv, cwd=str(cwd), publicTimeout=timeout)
        raw = self.supervisor.command(case, worker_argv("command", case), timeout=timeout + 40)
        assert_clean(raw, allowed_exits)
        records = receipts(case, 1)
        require(len(records) == 1 and records[0]["argv"] == argv and records[0]["exitCode"] in allowed_exits,
                "完整模式公共命令真实退出/argv不符，不能把编译失败伪标Blocked")
        require(not records[0].get("launchError") and not records[0].get("timedOut")
                and not records[0].get("interrupted"), "完整模式命令没有正常结束")
        return records[0]

    def full(self) -> None:
        # 不在 safety-only 运行公共 gate；这里只以忙锁拒绝核真实入口接线，绝不触发专项。
        self.lock_case("with_env", "run_gate", actual_gate=True)
        self.lock_case("run_gate", "with_env", actual_with_env=True)
        observed = {name: digest(TOOLS / name) for name in TESTABLE_SOURCE_SHA256}
        require(bool(APPROVED_RUNTIME_SHA256) and observed == APPROVED_RUNTIME_SHA256,
                "完整运行保险闸未获独立批准；安全负向Pass/文件变化均不会自动填写批准指纹")
        conf = json.loads((TOOLS / "tool-paths.json").read_text())
        pins = json.loads((TOOLS / "tool-pins.json").read_text())
        for name, record in pins["tools"].items():
            path = Path(record["path"])
            require(path.is_file() and os.access(path, os.X_OK), f"必需工具不可用：{name}", "Blocked")
            require(str(path.resolve()) == record["resolvedPath"] and digest(path) == record["sha256"],
                    f"工具来源指纹不符：{name}")
        ts_base = ROOT / "target/phase0/tool-installs/typescript/node_modules"
        for name, expected in TS_EXECUTION_SHA256.items():
            path = ts_base / name
            require(path.is_file() and path.resolve() == path and digest(path) == expected,
                    f"TypeScript实际执行闭包变化，不能仅凭bin入口/锁文件放行：{name}")
        self.metrics["typescriptExecutionClosure"] = dict(TS_EXECUTION_SHA256)
        versions = (("rustc", [conf["rustc"], "-vV"], "rustc 1.100.1 "),
                    ("cargo", [conf["cargo"], "-Vv"], "cargo 1.100.1 "),
                    ("node", [conf["node"], "--version"], "v22.18.0\n"),
                    ("npm", [conf["node"], conf["npm"], "--version"], "10.9.3\n"),
                    ("typescript", [conf["node"], conf["typescript"], "--version"], "Version 7.0.2\n"))
        self.metrics["toolVersions"] = {}
        for name, argv, prefix in versions:
            raw = self.public_command(f"{name}-version", argv)
            text = Path(raw["stdoutPath"]).read_text()
            require(text.startswith(prefix), f"工具实际版本不符：{name}")
            self.metrics["toolVersions"][name] = text
        # 非 smoke 必需的 cargo-deny/fmt/clippy 只诚实记录，不阻断无依赖编译运行。
        self.metrics["optionalToolsNotRun"] = {name: conf.get(name) for name in ("cargoDeny", "rustfmt", "clippy")}
        lock = ROOT / "target/phase0/tool-installs/typescript/package-lock.json"
        require(digest(lock) == pins["typescriptLockSha256"], "TypeScript 来源锁变化")
        for name, record in json.loads(lock.read_text())["packages"].items():
            if name:
                url = urlsplit(record.get("resolved", ""))
                require(url.scheme == "https" and url.netloc == "registry.npmjs.org"
                        and bool(record.get("integrity")) and record.get("license") == "Apache-2.0",
                        "TypeScript 工具依赖来源/完整性/许可登记不符；不等于完整B5扫描")
        manifest = tomllib.loads((WORKSPACE / "Cargo.toml").read_text())
        require(manifest["workspace"]["members"] == ["p0-smoke"], "最小 workspace 成员变化")
        require(manifest["workspace"]["package"]["license"] == "MIT OR Apache-2.0", "原创双许可不符")
        require(manifest["workspace"]["lints"]["rust"]["unsafe_code"] == "forbid", "缺 unsafe 禁令")
        require(all(manifest["workspace"]["lints"]["clippy"].get(key) == "deny"
                    for key in ("unwrap_used", "expect_used", "panic")), "Clippy 禁令配置不符（配置不等于运行）")
        smoke = tomllib.loads((WORKSPACE / "p0-smoke/Cargo.toml").read_text())
        require(smoke.get("dependencies") == {} and smoke.get("lints", {}).get("workspace") is True,
                "smoke 不再是无依赖探针")
        require("#![forbid(unsafe_code)]" in (WORKSPACE / "p0-smoke/src/main.rs").read_text(), "smoke缺unsafe禁令")
        options = json.loads((WORKSPACE / "frontend/tsconfig.json").read_text())["compilerOptions"]
        require(options.get("strict") is True and options.get("noUncheckedIndexedAccess") is True,
                "TS strict/noUncheckedIndexedAccess 未开启")
        raw = self.public_command("disk-budget", [PYTHON, "-I", str(TOOLS / "disk_budget.py"), "--root", str(ROOT),
            "--payload-bytes", "3221225472", "--full-files", "4", "--partial-files", "2", "--partial-bytes",
            "1610612736", "--build-reserve-bytes", "10737418240", "--safety-reserve-bytes", "5368709120"],
            allowed_exits=(0, 1))
        budget = json.loads(Path(raw["stdoutPath"]).read_text())
        require(budget["payloadBytes"] == 3221225472 and budget["requiredFreeBytes"] == 32212254720,
                "负载预算被缩减")
        require(budget["budgetFitsAtObservation"], "空间不足，不缩负载凑Pass", "Blocked")
        self.metrics["diskBudgetOnlyNotLoad"] = budget
        require(Path("/usr/bin/cc").is_file(), "本地链接器cc缺失", "Blocked")
        common = ["--offline", "--locked", "--manifest-path", str(WORKSPACE / "Cargo.toml")]
        raw = self.public_command("cargo-metadata", [conf["cargo"], "metadata", *common,
                                                   "--no-deps", "--format-version", "1"])
        metadata = json.loads(Path(raw["stdoutPath"]).read_text())
        require(metadata["workspace_root"] == str(WORKSPACE) and len(metadata["packages"]) == 1
                and not metadata["packages"][0]["dependencies"], "Cargo manifest/lock/依赖闭包不符")
        target = ROOT / "target/phase0/setup-smoke" / self.output.name
        require(target.resolve().is_relative_to(ROOT / "target/phase0") and not target.exists(), "不复用旧二进制")
        raw = self.public_command("cargo-build", [conf["cargo"], "build", *common, "-p", "p0-smoke",
            "--target-dir", str(target), "--message-format=json-render-diagnostics"], timeout=180)
        self.metrics["smokeBuild"] = {"exitCode": raw["exitCode"], "receiptDirectory": raw["directory"]}
        values = [json.loads(line) for line in Path(raw["stdoutPath"]).read_text().splitlines() if line.strip()]
        artifacts = [Path(value["executable"]) for value in values if value.get("reason") == "compiler-artifact"
                     and value.get("executable") and value.get("target", {}).get("name") == "p0-smoke"]
        require(len(artifacts) == 1 and artifacts[0].is_file()
                and artifacts[0].resolve().is_relative_to(target), "本次编译无唯一可执行产物")
        raw = self.public_command("smoke-run", [str(artifacts[0])], timeout=15)
        require(Path(raw["stdoutPath"]).read_bytes() == b'{"probe":"p0-smoke","scope":"toolchain-only"}\n'
                and Path(raw["stderrPath"]).read_bytes() == b"", "真实smoke输出不符")
        self.metrics["smokeRun"] = {"exitCode": raw["exitCode"], "artifactSha256": digest(artifacts[0])}
        raw = self.public_command("typescript-typecheck", [conf["node"], conf["typescript"], "--project",
            str(WORKSPACE / "frontend/tsconfig.json"), "--noEmit"], cwd=WORKSPACE / "frontend")
        self.metrics["typecheck"] = {"exitCode": raw["exitCode"], "receiptDirectory": raw["directory"]}

    def execute(self) -> None:
        require("P0_SERIAL_FD" not in os.environ, "调度错误：须直接调用独立脚本，不能在持锁公共gate内重跑互斥集")
        self.supervisor.install()
        self.boundaries()
        self.available_slot()
        self.before = snapshot()
        save(self.output / "source-before.json", self.before)
        require(self.before["baselines"] == BASELINES, "核心基线变化，禁止自动更新预期")
        observed = {name: digest(TOOLS / name) for name in TESTABLE_SOURCE_SHA256}
        require(observed == TESTABLE_SOURCE_SHA256, "候选源码已变化，未获有界测试独立复核，不自动批准")
        actual_tools = {path.name for path in TOOLS.iterdir() if path.is_file()}
        require(actual_tools == set(TESTABLE_SOURCE_SHA256), "新增/遗漏公共工具文件须先独立审读")
        inputs = {name: value for name, value in self.before["sources"].items()
                  if not name.startswith(("tools/", "checks/", "prototypes/")) and name != "README.md"}
        require(inputs == REVIEWED_INPUT_SHA256, "Cargo/TS输入变化或出现新增build.rs等未审代码，禁止运行")
        for path in TOOLS.glob("*.py"):
            ast.parse(path.read_text(), filename=str(path))
        self.safety()
        require(not self.errors, f"安全集真实失败 {len(self.errors)} 项；后续smoke保持NotRun")
        if not self.safety_only:
            self.full()
        self.boundaries()
        after = snapshot()
        save(self.output / "source-after.json", after)
        require(after == self.before, "验收期间源码/基线/产品占位变化")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--safety-only", action="store_true")
    parser.add_argument("--root", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--_worker", choices=("leaf", "sleeper", "canary", "holder", "contender", "fd-parent",
                        "fd-child", "nested", "nested-normal", "keyboard", "command", "host-injection", "explicit-injection",
                        "config-injection", "argv-injection", "cache-import-equivalence", "scope-refusal"),
                        help=argparse.SUPPRESS)
    args = parser.parse_args()
    require(Path(args.root).resolve() == ROOT and ROOT.resolve() == ROOT, "仅授权新仓")
    # 历史外层cwd在旧仓的收据保留，但本次及后续入口不能继续在旧仓启动。
    require(Path.cwd().resolve().is_relative_to(ROOT), "请从新仓目录直接启动，禁止旧仓/仓外cwd")
    base = Path(args.output_dir)
    require(base.is_absolute() and base.resolve() == base
            and base.is_relative_to(ROOT / "docs/phase0/results"), "output-dir须在新仓results内且无符号链接")
    if args._worker:
        require(base.is_dir() and (base / "plan.json").is_file(), "独立worker缺专属计划")
        return worker(args._worker, base)
    # 写前只读 Git 状态核对；不导入或执行待验公共模块，不向旧仓/锁定规格读写。
    pre_argv = ["/usr/bin/git", "--no-optional-locks", "-C", str(ROOT), "status", "--short", "--branch"]
    pre_started, pre_clock = now(), time.monotonic()
    pre = subprocess.run(pre_argv, cwd=ROOT, env=dict(CLEAN_ENV), capture_output=True, timeout=10)
    pre_record = {"argv": pre_argv, "cwd": str(ROOT), "environment": CLEAN_ENV,
                  "startedAt": pre_started, "endedAt": now(), "exitCode": pre.returncode,
                  "durationSeconds": round(time.monotonic() - pre_clock, 6)}
    require(pre.returncode == 0, "写前新仓状态核对失败")
    base.mkdir(parents=True, exist_ok=True, mode=0o700)
    output = base / (datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
                     + ("-P0-SETUP-safety-" if args.safety_only else "-P0-SETUP-full-") + uuid.uuid4().hex[:12])
    output.mkdir(mode=0o700)
    save(output / "prewrite-git.json", pre_record)
    for name, data in (("prewrite-git-stdout.log", pre.stdout), ("prewrite-git-stderr.log", pre.stderr)):
        with (output / name).open("xb") as stream:
            os.chmod(stream.name, 0o600)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
    started, clock = now(), time.monotonic()
    save(output / "command.json", {"argv": list(sys.orig_argv), "cwd": str(Path.cwd()), "startedAt": started,
         "kind": "independent-acceptance-not-public-gate", "environment": {"policy": "clean-child-allowlist"}})
    check = Acceptance(output, args.safety_only)
    state = "Fail"
    try:
        check.execute()
        state = "Pass"
    except Verdict as error:
        state = error.state
        check.metrics["reason"] = str(error)
    except Exception as error:
        check.metrics["reason"] = f"未分类失败，不伪标缺环境：{type(error).__name__}: {error}"
    finally:
        try:
            check.supervisor.close()
        except Exception as error:
            state = "Fail"
            check.metrics["cleanupError"] = f"{type(error).__name__}: {error}"
        # 即便安全集失败也保存执行后指纹；没有执行的命令不填占位退出码。
        if check.before is not None and not (output / "source-after.json").exists():
            try:
                after = snapshot()
                save(output / "source-after.json", after)
                if after != check.before:
                    state = "Fail"
                    check.metrics["sourceChangedDuringTest"] = True
            except Exception as error:
                state = "Fail"
                check.metrics["postflightError"] = str(error)
    check.metrics["independentCommandsExecuted"] = len(check.supervisor.commands)
    check.metrics["allSafetyFailures"] = check.errors
    result = {"item": "P0-SETUP", "state": state, "platform": f"{sys.platform}/{platform.machine()}",
              "metrics": check.metrics, "evidencePaths": [str(SELF), str(output)], "notCovered": list(NOT_COVERED)}
    if args.safety_only:
        result["notCovered"].append("仅安全小负载结果；完整P0-SETUP、Rust编译运行和TS检查未执行，不能签收整个setup")
    save(output / "result.json", result)
    compact = json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    text_file(output / "stdout.log", compact + "\n")
    text_file(output / "stderr.log", "")
    save(output / "exit.json", {"argv": list(sys.orig_argv), "startedAt": started, "endedAt": now(),
         "durationSeconds": round(time.monotonic() - clock, 6), "exitCode": CODES[state],
         "kind": "actual-independent-acceptance-exit-not-public-gate"})
    print(compact)
    return CODES[state]


if __name__ == "__main__":
    raise SystemExit(main())
