#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M2 独立强验收（由 world.run 执行，本脚本不接受 diagnostic 替代）。

从明确的新仓 cwd 用 /usr/bin/python3 -I 调用；必填 --root / --output-dir。
只新增本项独占 results 目录与 target/phase0 下全新构建/负载目录。
逐命令直接调用已签收 receipt，不再套 gate 或持锁 scope；其 Linux pidfd /
subreaper 有界监督仅回收本轮自有子孙。所有产物和失败收据保留，不清空旧目录。
Linux 全部通过也只签本机子项；三端总门仍 Blocked/exit10，真实 Fail 优先。
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import signal
import stat
import sys
import time
import tomllib
import traceback
import types
import uuid

sys.dont_write_bytecode = True
ROOT = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next")
ITEM = "P0-M2"
WS = "docs/phase0/workspace"
PROTO = WS + "/prototypes/m2-fs-atomic"
TOOLS = WS + "/tools"
SETUP = "docs/phase0/results/20261213T013802833691Z-P0-SETUP-full-6846a34ec651/result.json"
PLATFORM = platform.system().lower() + "/" + platform.machine()
CODES = {"Pass": 0, "Blocked": 10, "Fail": 20, "Pivot": 30}
PAYLOAD = 65_536
ROUNDS = 100
GIB = 1 << 30
MIB = 1 << 20
AUDIT_SECONDS = 600
CHECK_SECONDS = 3600
TRACE_KEYS_LINUX = ("renameAttempts", "kernelRenameat2Calls", "einval", "hardLinkFallbackAttempts",
                    "kernelHardLinkCalls", "unlinkCalls", "injectedEinval", "injectedHardLinkDenials")
TRACE_KEYS_PLATFORM = ("renameAttempts", "kernelNoReplaceCalls", "einval", "hardLinkFallbackAttempts",
                       "kernelHardLinkCalls", "unlinkCalls", "injectedEinval", "injectedHardLinkDenials")
# 仅批准本次实际读过的候选；新增 build.rs/.cargo/源码或改动均须重新独立审查。
PINS = {
    PROTO + "/Cargo.toml": "958765664859f51a04a251b6c7856375cf7eb07f5f1e42c65630409a0488c8ee",
    PROTO + "/Cargo.lock": "7fe1b10e1cd7d43dc2e324d8cd468bb97bcf2d6d9f9ba9f74d18becc3560a806",
    PROTO + "/README.md": "568e85d9ee8699e5cc6a65cdc26ea3b2eaa98a545655ded8714ce9becd961be2",
    PROTO + "/DEPENDENCIES.json": "1eef1a281b3195471416105a30a2bfe1ec6fe76d32d61189406cb2ff6b041509",
    PROTO + "/fs-atomic/Cargo.toml": "58df9e541b31c5302fe22c33c84f46ec1e9c80fa535b471c17d5a8731bee6515",
    PROTO + "/fs-atomic/src/lib.rs": "ded0f403975d57f555d1d9befd6b7852b604c9099d10521783167b32b09b472f",
    PROTO + "/src/main.rs": "745b0df41f3e598860874fc202a914723d9693e0bec60a0384eef150ba7deb41",
    PROTO + "/src/harness.rs": "a28b0e081a6c6fdb261f9ea89170b11c5301821c4c9c5922739172e16417db34",
    PROTO + "/src/digest.rs": "bbb273c21ce126a6c7a8c457db3f88b663da68db2bd65801dbcaa9cb4e187a06",
    TOOLS + "/receipt.py": "7ac432e148a0572815efcdef5d81f787ff6f73155dab10d3bce6e9863b559926",
    TOOLS + "/environment.py": "583bfd4f7a1a417ecd6b75f2762456d0d8b213d1195de1fdb0a927394dd7d7ca",
    TOOLS + "/runtime.py": "e24b82e2d77e99a03017b6508686caac8a0131904fe74e9a3573bb20b069494e",
    TOOLS + "/exec_child.py": "9b855c3d752e110e21695dc7ce7fecbabc4810e75916bceb2ff456db26a65af6",
    TOOLS + "/tool-paths.json": "c673314e12ce74834adb7bd79fcc462ff4c7d438bc4a1c7d6c60d6affc36b887",
    TOOLS + "/tool-pins.json": "12936ceb7fabfb8f8fe8e0366f441f9c3a7f1fa38ccaffe978a88bca2d12beef",
}
STATIC_REVIEW = [
    {"where": PROTO + "/fs-atomic/src/lib.rs:65-124,128-222,224-358,360-476",
     "what": "Linux renameat2 flags=RENAME_NOREPLACE + EINVAL-only hard_link/unlink; Windows MoveFileExW flags=0 with bounded sharing-violation retries; macOS renamex_np RENAME_EXCL + F_FULLFSYNC and unsupported fallback; all unsupported branches fail-closed; no overwrite rename",
     "kind": "read-only-source-review; not a dynamic metric"},
    {"where": PROTO + "/src/harness.rs:122-173,174-320,321-510",
     "what": "Linux abstract Unix socket remains unchanged; Windows/macOS loopback TCP; external process spawned before eight threads; shared READY barrier, explicit joins/wait, byte and digest audit, fixed 100+100+200; one-file --report receipt",
     "kind": "read-only-source-review; not a dynamic metric"},
    {"where": PROTO + "/src/main.rs:1-20; " + PROTO + "/src/digest.rs:3,55-67; " + PROTO + "/fs-atomic/src/lib.rs:65-106",
     "what": "Business binary forbids unsafe; audited OS FFI and native thread identity stay in the sole fs-atomic crate; no new crate dependencies",
     "kind": "read-only-source-review; not a dynamic metric"},
]
BASE_NOT_COVERED = [
    "Windows/macOS report provenance is supplied by real-device operators; this Linux checker does not re-run their disk races byte-for-byte, and cross compilation is not execution evidence",
    "M2c uses the manual-approved EINVAL+deny-hard-link fault injection; an actual filesystem supporting neither primitive has not been exercised on Windows/macOS",
    "Linux kernel call counts are reconciled against fixed reviewed source and runtime trace, not an independent strace kernel trace",
    "Does not cover product path safety, power-loss durability, campus network, GUI, B5 or Phase 1; does not read/write specs or modify Oracle",
    "External SIGKILL, power loss or uninterruptible kernel I/O can prevent complete final receipt; bounded supervision does not terminate unrelated processes",
]
_STOP = None


class Failure(RuntimeError):
    pass


class Blocked(RuntimeError):
    pass


def need(condition, message):
    if not condition:
        raise Failure(message)


def now():
    return datetime.now(timezone.utc).isoformat(timespec="microseconds")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def canonical(path, parent):
    need(path.is_absolute() and path.is_relative_to(parent) and path.resolve() == path,
         f"拒绝非规范/符号链接/越界路径：{path}")
    return path


def write_bytes(path, data):
    with path.open("xb") as stream:
        os.chmod(path, 0o600)
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def write_json(path, data):
    write_bytes(path, (json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode())


def unique_pairs(values):
    result = {}
    for key, value in values:
        need(key not in result, f"JSON 重复字段：{key}")
        result[key] = value
    return result


def parse(data):
    def reject(value):
        raise Failure(f"非有限 JSON：{value}")
    return json.loads(data.decode("utf-8", errors="strict"), object_pairs_hook=unique_pairs,
                      parse_constant=reject)


def read_json(path):
    need(path.stat().st_size <= 64 * MIB, f"JSON 超过解析预算，原始日志不截断：{path}")
    return parse(path.read_bytes())


def uint(value, label, positive=False):
    need(type(value) is int and value >= (1 if positive else 0), f"无效整数 {label}：{value!r}")
    return value


def fields(actual, expected):
    need(isinstance(actual, dict), "记录不是 JSON 对象")
    for key, value in expected.items():
        observed = actual.get(key)
        need(type(observed) is type(value) and observed == value,
             f"{key} 不匹配：observed={observed!r}, expected={value!r}")


def trace(value, keys=TRACE_KEYS_LINUX):
    need(isinstance(value, dict) and set(value) == set(keys), "缺失/新增 trace 字段")
    return {key: uint(value[key], key) for key in keys}


def add_trace(left, right):
    need(set(left) == set(right), "trace schema mismatch")
    return {key: left[key] + right[key] for key in left}


def zero_trace(keys=TRACE_KEYS_LINUX):
    return dict.fromkeys(keys, 0)


def iso_ns(text):
    value = datetime.fromisoformat(text)
    need(value.tzinfo is not None, "命令收据缺时区")
    delta = value - datetime(1970, 1, 1, tzinfo=timezone.utc)
    return (delta.days * 86400 + delta.seconds) * 1_000_000_000 + delta.microseconds * 1000


def name(index):
    return "collision.bin" if index == 0 else f"collision ({index}).bin"


def on_signal(signum, _frame):
    global _STOP
    _STOP = signum


def no_cancel():
    need(_STOP is None, f"检查收到信号 {_STOP}，不再启动新命令或继续签收")


def pinned_sources(root):
    actual = {}
    for relative, expected in PINS.items():
        path = canonical(root / relative, root)
        need(path.is_file(), f"交付/公共源码缺失是 Fail，不是假缺环境：{relative}")
        actual[relative] = digest(path)
        need(actual[relative] == expected, f"已读候选指纹变化，须重审：{relative}")
    prototype = root / PROTO
    expected_files = {str(root / key) for key in PINS if key.startswith(PROTO + "/")}
    expected_dirs = {prototype / key for key in ("src", "fs-atomic", "fs-atomic/src")}
    observed = set()
    for path in prototype.rglob("*"):
        need(not path.is_symlink(), f"候选含未审符号链接：{path}")
        if path.is_dir():
            need(path in expected_dirs, f"新增未审目录：{path}")
        else:
            need(path.is_file(), f"候选非常规对象：{path}")
            observed.add(str(path))
    need(observed == expected_files, "候选新增/缺失文件（含 build.rs/.cargo），不得自动学习")
    return actual


def payload(scenario, round_id, writer, budget):
    """独立重建固定负载；hashlib 不调用作者的 SHA 实现。"""
    mask = (1 << 64) - 1
    state = 0x7a6e0913d544aa01 ^ (round_id << 24) ^ writer
    for byte in scenario.encode("ascii"):
        state = (state * 257 + byte) & mask
    data = bytearray(PAYLOAD)
    for index in range(PAYLOAD):
        if index % 4096 == 0:
            budget()
        state ^= (state << 13) & mask
        state ^= state >> 7
        state ^= (state << 17) & mask
        data[index] = state & 255
    header = f"P0-M2|{scenario}|round={round_id}|writer={writer}|bytes={PAYLOAD}\n".encode()
    data[:len(header)] = header
    return bytes(data)


class Check:
    def __init__(self, root, output, platform_reports=None):
        self.root = root
        self.started = now()
        self.clock = time.monotonic()
        self.deadline = self.clock + CHECK_SECONDS
        self.audit_deadline = None
        self.full_parent_pid = None
        self.receipt = None
        self.stderr = b""
        self.metrics = {"mode": "full-independent", "commands": [], "staticReview": STATIC_REVIEW,
                        "independentValidation": [], "failures": [],
                        "platformResults": {"linux": {"state": "NotRun"}},
                        "platformReportsDirectory": None}
        self.not_covered = list(BASE_NOT_COVERED)
        self.platform_reports = platform_reports
        self.run = canonical(output, root / "docs/phase0/results") / (
            datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ") +
            "-P0-M2-independent-" + uuid.uuid4().hex[:12])
        self.run.mkdir(mode=0o700)
        self.evidence = [str(self.run), str(root / WS / "checks/P0-M2.py")]
        # 最先持久化真实本次调用；不伪造 wrapper argv 或动态验收结果。
        write_json(self.run / "command.json", {
            "item": ITEM, "argv": list(sys.orig_argv), "cwd": os.getcwd(), "startedAt": self.started,
            "environmentVariableNames": sorted(os.environ),
            "environment": {key: os.environ[key] for key in ("LANG", "LC_ALL", "TZ",
                            "PYTHONDONTWRITEBYTECODE", "PYTHONNOUSERSITE") if key in os.environ},
            "environmentPolicy": "startup records safe locale/Python values only; each actual command uses approved receipt allowlist; proxy/session values are never copied here",
            "isolatedPython": bool(sys.flags.isolated), "stdoutPath": str(self.run / "stdout.log"),
            "stderrPath": str(self.run / "stderr.log"),
            "bounds": {"checkSeconds": CHECK_SECONDS, "buildSeconds": 300, "metadataSeconds": 60,
                       "fullSeconds": 1800, "independentAuditSeconds": AUDIT_SECONDS,
                       "publicCleanupGraceSecondsAtMost": 30,
                       "capture": "complete binary command logs; 64MiB limits parsing only, never capture"},
        })

    def budget(self):
        no_cancel()
        clock = time.monotonic()
        need(clock < self.deadline, "独立检查超过 3600 秒预算，Fail；不缩负载")
        if self.audit_deadline is not None:
            need(clock < self.audit_deadline, "独立逐字节审计超过 600 秒预算，Fail；不跳过剩余产物")

    def validate(self, label, function, *args):
        self.budget()
        try:
            value = function(*args)
            self.metrics["independentValidation"].append({"name": label, "state": "Pass"})
            return value
        except Blocked:
            raise
        except Exception as error:
            message = f"{type(error).__name__}: {error}"
            self.metrics["failures"].append({"name": label, "error": message})
            self.metrics["independentValidation"].append({"name": label, "state": "Fail", "error": message})
            return None

    def prepare(self):
        need(Path.cwd() in (self.root, self.root / WS) and sys.flags.isolated, "必须从明确新仓 cwd 用 Python -I 调用")
        self.metrics["sourceSha256Before"] = pinned_sources(self.root)
        self.self_sha = digest(Path(__file__))
        self.metrics["checkSha256"] = self.self_sha
        setup = read_json(self.root / SETUP)
        need(setup["item"] == "P0-SETUP" and setup["state"] == "Pass"
             and setup["metrics"]["safetyState"] == "Pass", "已签收公共 receipt 前提缺失；不重跑 P0-SETUP")
        self.metrics["publicReceiptAcceptanceReused"] = {"path": str(self.root / SETUP),
                                                        "sha256": digest(self.root / SETUP)}
        module = types.ModuleType("_p0_m2_reviewed_receipt")
        source = self.root / TOOLS / "receipt.py"
        module.__file__ = str(source)
        exec(compile(source.read_bytes(), str(source), "exec"), module.__dict__)
        self.receipt = module
        self.metrics["childEnvironmentPolicy"] = "approved public allowlist; Cargo always offline+locked; unchanged inherited proxy settings; no telemetry or external business control plane"
        if platform.system() != "Linux":
            raise Blocked("交付源码明确仅实现 Linux，当前宿主非 Linux；不是把源码缺失伪装为缺环境")

    def invoke(self, label, argv, timeout, cwd=None):
        global _STOP
        self.budget()
        pinned_sources(self.root)
        need(digest(Path(__file__)) == self.self_sha, "运行期间独立 check 字节改变")
        remaining = self.deadline - time.monotonic()
        need(remaining >= timeout, "剩余检查预算不足以完整执行命令，不缩负载/时限")
        record = self.receipt.run_command(root=self.root, argv=argv, cwd=cwd or self.root,
            label="P0-M2-" + label, timeout=timeout, parent=self.run)
        self.metrics["commands"].append(record)
        self.evidence.append(record["receiptDirectory"])
        if record.get("interrupted"):
            _STOP = record.get("signalReceived") or signal.SIGTERM
        return record

    def transport(self, record, allow_launch=False):
        if record.get("serialBusy"):
            raise Blocked("公共串行槽忙；已保存拒绝收据，不终止其他会话")
        need(not record.get("timedOut") and not record.get("interrupted"), f"命令超时/中断：{record['argv']}")
        need(not record.get("captureErrors"), f"日志/有界回收失败：{record.get('captureErrors')}")
        if record.get("launchError"):
            need(allow_launch, "命令启动/策略错误：" + record["launchError"])
            return
        life = record.get("lifecycle")
        need(isinstance(life, dict) and not life.get("cleanupErrors")
             and life.get("cancelReason") is None and not life.get("signalEvents"),
             "公共生命周期有取消/清理错误")
        need(type(record.get("exitCode")) is int, "没有真实进程退出码")
        saved = read_json(Path(record["receiptDirectory"]) / "exit.json")
        need(saved == record, "返回值与持久化 exit.json 不一致")
        cmd = read_json(Path(record["receiptDirectory"]) / "command.json")
        fields(cmd, {"argv": record["argv"], "cwd": record["cwd"], "environmentState": "validated"})
        need(isinstance(cmd.get("environment"), dict) and cmd["environment"], "没有已验证安全环境收据")
        for key in ("stdoutPath", "stderrPath"):
            path = canonical(Path(record[key]), self.run)
            need(path.is_file() and path.stat().st_nlink == 1, f"缺失完整二进制输出：{path}")

    def good(self, record):
        self.transport(record)
        need(record["exitCode"] == 0, f"真实命令 exit{record['exitCode']}：{record['argv']}")

    def execute(self):
        self.prepare()
        tools = read_json(self.root / TOOLS / "tool-paths.json")
        if any(not Path(tools[key]).exists() for key in ("cargo", "rustc")):
            # 公共允许列表会对任意命令先核对工具。缺 Rust 时不能先让 git/空间
            # 探针触发拒绝而把环境问题误判；先保存真实 build 与 offline 闭包调用。
            manifest = str(self.root / PROTO / "Cargo.toml")
            target = self.root / "target/phase0" / ("m2-build-" + self.run.name)
            build = self.invoke("build-missing-tool-evidence", [tools["cargo"], "build", "--offline", "--locked",
                "--release", "--manifest-path", manifest, "--target-dir", str(target),
                "--message-format=json-render-diagnostics"], 300, self.root / WS)
            self.transport(build, allow_launch=True)
            metadata = self.invoke("offline-closure-missing-tool-evidence", [tools["cargo"], "metadata",
                "--offline", "--locked", "--format-version", "1", "--manifest-path", manifest], 60, self.root / WS)
            self.transport(metadata, allow_launch=True)
            self.classify_build(build, metadata, tools)
            raise Failure("登记工具在两次真实调用间发生变化；不猜测依赖恢复，不继续负载")
        self.good(self.invoke("git-status-before", ["/usr/bin/git", "status", "--short", "--branch"], 15))
        head = self.invoke("git-head-before", ["/usr/bin/git", "rev-parse", "HEAD"], 15)
        self.good(head)
        branch = self.invoke("git-branch-before", ["/usr/bin/git", "branch", "--show-current"], 15)
        self.good(branch)
        staged = self.invoke("git-index-before", ["/usr/bin/git", "diff", "--cached", "--name-only"], 15)
        self.good(staged)
        base = canonical(self.root / "target/phase0", self.root)
        need(base.is_dir() and base.stat().st_uid == os.getuid(), "本机 target/phase0 应是已存在自有真实目录")
        target = base / ("m2-build-" + self.run.name)
        work = base / ("m2-work-" + self.run.name)
        self.metrics["targetDirectory"] = str(target)
        self.metrics["workDirectory"] = str(work)
        preflight_source = (
            'import json,os,pathlib,shutil,sys; r,t,w=map(pathlib.Path,sys.argv[1:]); '
            'need=4*1024**3; free=shutil.disk_usage(r).free; '
            'print(json.dumps({"observedFreeBytes":free,"requiredFreeBytes":need,'
            '"retainedPayloadBytes":144179200,"roundsPerRace":100,"negativeAttempts":200}),flush=True); '
            'assert r.resolve()==r and t.parent==w.parent==r/"target/phase0"; '
            'assert not t.exists() and not t.is_symlink() and not w.exists() and not w.is_symlink(); '
            'sys.exit(10) if free<need else None; t.mkdir(mode=0o700); '
            'assert t.stat().st_uid==os.getuid() and t.stat().st_mode&0o777==0o700'
        )
        preflight = self.invoke("space-new-private-target", ["/usr/bin/python3", "-I", "-c", preflight_source,
            str(self.root), str(target), str(work)], 30)
        self.transport(preflight)
        budget = read_json(Path(preflight["stdoutPath"]))
        self.metrics["diskBudgetOnlyNotLoad"] = budget
        if preflight["exitCode"] == 10 and budget["observedFreeBytes"] < 4 * GIB:
            raise Blocked("真实空间预检不足 4GiB；不缩 100+100 轮/200 次负向，不删旧产物")
        self.good(preflight)
        self.private_dir(target)
        need(not work.exists() and not work.is_symlink(), "负载目录被占用，不覆盖")
        tools = read_json(self.root / TOOLS / "tool-paths.json")
        manifest = str(self.root / PROTO / "Cargo.toml")
        # 先实际尝试构建与离线闭包，不能凭缓存/网络猜测 Blocked。
        build = self.invoke("build", [tools["cargo"], "build", "--offline", "--locked", "--release",
            "--manifest-path", manifest, "--target-dir", str(target), "--message-format=json-render-diagnostics"],
            300, self.root / WS)
        self.transport(build, allow_launch=True)
        metadata = self.invoke("offline-closure", [tools["cargo"], "metadata", "--offline", "--locked",
            "--format-version", "1", "--manifest-path", manifest], 60, self.root / WS)
        self.transport(metadata, allow_launch=True)
        self.classify_build(build, metadata, tools)
        self.validate("real-offline-closure-command", self.good, metadata)
        if metadata.get("exitCode") == 0 and not metadata.get("launchError"):
            self.validate("exact-local-two-package-closure", self.closure, read_json(Path(metadata["stdoutPath"])))
        executable = canonical(target / "release/p0-m2-fs-atomic", target)
        self.validate("fresh-release-artifact", self.built_artifact, build, executable)
        need(executable.is_file() and os.access(executable, os.X_OK), "新 target 无可运行产物，不借用作者旧二进制")
        self.metrics["artifactSha256Before"] = digest(executable)
        # 唯一完整运行，a→b→c 同一新私有上下文，不另跑 diagnostic 或缩负载。
        full = self.invoke("full-100-100-200", [str(executable), "full", "--work-dir", str(work)], 1800)
        self.validate("full-real-exit-and-owned-process-lifecycle", self.good, full)
        self.full = full
        self.work = work
        self.executable = executable
        self.audit_deadline = time.monotonic() + AUDIT_SECONDS
        self.audit_full()
        self.audit_deadline = None
        self.metrics["artifactSha256After"] = digest(executable)
        need(self.metrics["artifactSha256Before"] == self.metrics["artifactSha256After"], "运行中二进制改变")
        self.metrics["sourceSha256After"] = pinned_sources(self.root)
        if self.platform_reports is not None:
            self.validate("platform-reports", self.validate_platform_reports, self.platform_reports)
            need(not self.metrics["failures"], "invalid platform report is Fail, not Blocked")
        self.good(self.invoke("git-status-after", ["/usr/bin/git", "status", "--short", "--branch"], 15))
        for label, argv, before in (
            ("git-head-after", ["/usr/bin/git", "rev-parse", "HEAD"], head),
            ("git-branch-after", ["/usr/bin/git", "branch", "--show-current"], branch),
            ("git-index-after", ["/usr/bin/git", "diff", "--cached", "--name-only"], staged),
        ):
            after = self.invoke(label, argv, 15)
            self.good(after)
            need(Path(before["stdoutPath"]).read_bytes() == Path(after["stdoutPath"]).read_bytes(),
                 f"检查期间 {label} 改变；不自动修复")
        linux_state = "Fail" if self.metrics["failures"] else "Pass"
        self.metrics["platformResults"]["linux"] = {"state": linux_state,
            "scope": "full 100 M2a + 100 M2b + 200 M2c; independently checked retained bytes and all runtime records"}
        # 仅在本机完整实测/审计之后登记其他平台；缺平台不得提前跳过 Linux。
        if self.platform_reports is None:
            self.metrics["platformResults"].update({
                "windows": {"state": "Blocked", "reason": "missing real-device report"},
                "macos": {"state": "Blocked", "reason": "missing real-device report"}})
        self.metrics["threePlatformGate"] = "Fail" if self.metrics["failures"] else "Blocked"
        no_cancel()

    def validate_platform_report_provenance(self, report, directory, filename, platform_name):
        evidence = report.get("evidence")
        need(isinstance(evidence, dict) and set(evidence) == {"events", "files"}, "evidence schema mismatch")
        events = evidence["events"]
        need(isinstance(events, dict) and set(events) == {"counts", "sequenceSha256", "jsonlSha256", "jsonlBytes", "rawJsonl"},
             "event evidence schema mismatch")
        need(isinstance(events["counts"], dict) and events["counts"], "event counts evidence is empty")
        need(len(events["sequenceSha256"]) == 64 and len(events["jsonlSha256"]) == 64
             and all(character in "0123456789abcdef" for character in events["sequenceSha256"] + events["jsonlSha256"]),
             "event evidence hashes must be lowercase SHA-256")
        uint(events["jsonlBytes"], "event JSONL bytes", positive=True)
        raw_jsonl = events.get("rawJsonl")
        need(isinstance(raw_jsonl, str) and len(raw_jsonl.encode("utf-8")) == events["jsonlBytes"],
             "raw event JSONL must be present and byte-counted")
        raw_lines = raw_jsonl.splitlines()
        need(len(raw_lines) == 4802 and all(line.strip() for line in raw_lines),
             "raw event JSONL must contain the complete 4802-line full receipt")
        raw_hash = hashlib.sha256(raw_jsonl.encode("utf-8")).hexdigest()
        need(raw_hash == events["jsonlSha256"], "raw event JSONL hash mismatch")
        raw_sequence = "\n".join(json.loads(line).get("event", "") for line in raw_lines) + "\n"
        need(hashlib.sha256(raw_sequence.encode()).hexdigest() == events["sequenceSha256"],
             "raw event sequence hash mismatch")
        need(events["jsonlBytes"] > 0, "event JSONL evidence is empty")
        need(isinstance(evidence["files"], list) and evidence["files"], "file evidence manifest is empty")
        paths = set()
        for entry in evidence["files"]:
            need(isinstance(entry, dict) and set(entry) == {"path", "bytes", "sha256", "regularExclusive"},
                 "file evidence entry schema mismatch")
            need(isinstance(entry["path"], str) and entry["path"] not in paths
                 and not Path(entry["path"]).is_absolute()
                 and ".." not in Path(entry["path"]).parts, "unsafe/duplicate evidence path")
            paths.add(entry["path"])
            uint(entry["bytes"], "evidence file bytes")
            need(entry["bytes"] >= 0, "evidence file byte count is negative")
            need(entry["regularExclusive"] is True,
                 "evidence file is not declared regular and exclusive")
            need(isinstance(entry["sha256"], str) and len(entry["sha256"]) == 64
                 and all(character in "0123456789abcdef" for character in entry["sha256"]),
                 "evidence file hash must be lowercase SHA-256")
        provenance = report.get("provenance")
        need(isinstance(provenance, dict)
             and set(provenance) == {"deviceId", "command", "startedAtUnixNs", "endedAtUnixNs", "cryptographicBinding"},
             "provenance schema mismatch")
        need(isinstance(provenance["command"], str)
             and provenance["command"] == "full --work-dir <new> --report <new>", "provenance command mismatch")
        need(provenance["cryptographicBinding"] == "unavailable-no-trusted-key", "unexpected cryptographic binding claim")
        uint(provenance["startedAtUnixNs"], "platform start timestamp")
        uint(provenance["endedAtUnixNs"], "platform end timestamp")
        need(provenance["endedAtUnixNs"] >= provenance["startedAtUnixNs"], "platform timestamps are reversed")
        need(isinstance(provenance["deviceId"], str) and provenance["deviceId"],
             "operator must record a non-empty device identity")
        operator_statement = report.get("operatorStatement")
        need(isinstance(operator_statement, str)
             and "real device" in operator_statement
             and "cross compilation" in operator_statement
             and "self-asserted" in operator_statement
             and "no cryptographic" in operator_statement,
             "self-asserted provenance boundary statement missing")
        raw_jsonl = events["rawJsonl"]
        raw_events = [parse(line.encode("utf-8")) for line in raw_jsonl.splitlines()]
        counts = {}
        for event in raw_events:
            counts[event["event"]] = counts.get(event["event"], 0) + 1
        need(counts == events["counts"], "raw JSONL event counts differ from evidence counts")
        expected = ["config"]
        expected += (["worker-command"] + ["ready"] * 9 + ["release", "worker-wait", "worker-output"]
                     + ["artifact"] * 9 + ["round"]) * (2 * ROUNDS)
        expected += ["negative"] * (2 * ROUNDS) + ["summary"]
        need([event.get("event") for event in raw_events] == expected,
             "platform raw JSONL event sequence is incomplete or reordered")
        fields(raw_events[0], {"event": "config", "item": ITEM, "mode": "full",
                               "scope": "real-device-candidate", "roundsPerRace": ROUNDS,
                               "threads": 8, "externalProcesses": 1, "payloadBytes": PAYLOAD,
                               "sha256KnownAnswers": 3, "retention": "all rounds",
                               "workDir": report["workDir"]})
        need(raw_events[-1] == report["summary"], "raw JSONL final summary differs from report summary")
        need(raw_events[-1].get("platform") == platform_name, "raw JSONL summary platform mismatch")

    def validate_platform_reports(self, directory):
        directory = canonical(Path(directory), self.root / "target/phase0")
        need(not directory.is_symlink(), "platform report directory must not be a symlink")
        expected = {"windows.json": "windows", "macos.json": "macos"}
        if not directory.exists():
            for platform_name in expected.values():
                self.metrics["platformResults"][platform_name] = {"state": "Blocked", "reason": "missing real-device report"}
            self.metrics["platformReportsDirectory"] = str(directory)
            return
        need(directory.is_dir(), "platform report path is not a directory")
        actual = {path.name for path in directory.iterdir()}
        need(actual <= set(expected), "platform report directory contains unexpected entries")
        for filename, platform_name in expected.items():
            report_path = directory / filename
            if filename not in actual:
                self.metrics["platformResults"][platform_name] = {"state": "Blocked", "reason": "missing real-device report"}
                continue
            need(report_path.is_file() and not report_path.is_symlink() and report_path.stat().st_nlink == 1,
                 "platform report must be an exclusive regular file, not a symlink/hard-link")
            report = read_json(report_path)
            self.validate_platform_report_provenance(report, directory, filename, platform_name)
            fields(report, {"schema": 1, "item": ITEM, "platform": platform_name, "mode": "full"})
            need(report.get("scope") == "real-device-candidate", "platform report scope must identify a real-device candidate")
            summary = report.get("summary")
            fields(summary, {"event": "summary", "item": ITEM, "mode": "full", "platform": platform_name,
                             "state": "Pass", "m2aRounds": 100, "m2bRounds": 100,
                             "m2cAttempts": 200, "diskPublishUnsupportedFs": 200})
            need(summary.get("scope") == "real-device-candidate", "platform summary scope must be real-device candidate")
            need(summary.get("threePlatformGate") == "Blocked", "platform report cannot self-claim the three-platform gate")
            need(report.get("workDir") == summary.get("workDir") and isinstance(report.get("workDir"), str),
                 "report workDir does not match summary")
            audit = report.get("audit")
            fields(audit, {"m2aRounds": 100, "m2bRounds": 100, "m2cAttempts": 200,
                           "originalNameWinners": {"P0-M2a": 0, "P0-M2b": 100},
                           "retainedWriterArtifacts": 1800, "byteExactArtifacts": 1800,
                           "distinctDigestArtifacts": 1800, "remainingSources": 0,
                           "traceLegal": True, "sourceCleanup": True})
            keys = TRACE_KEYS_PLATFORM
            audit_a = trace(audit.get("m2aTrace"), keys)
            audit_b = trace(audit.get("m2bTrace"), keys)
            audit_c = trace(audit.get("m2cTrace"), keys)
            summary_a = trace(summary.get("m2aTrace"), keys)
            summary_b = trace(summary.get("m2bTrace"), keys)
            summary_c = trace(summary.get("m2cTrace"), keys)
            need((audit_a, audit_b, audit_c) == (summary_a, summary_b, summary_c),
                 "audit traces do not match reported summary traces")
            need(audit_a["renameAttempts"] == 5400 and audit_b["renameAttempts"] == 4500,
                 "platform trace totals do not match 100-round candidate counts")
            if platform_name == "windows":
                need(5400 <= audit_a["kernelNoReplaceCalls"] <= 5400 * 6
                     and 4500 <= audit_b["kernelNoReplaceCalls"] <= 4500 * 6,
                     "Windows no-replace calls exceed bounded sharing-violation retries")
            else:
                need(audit_a["kernelNoReplaceCalls"] == 5400 and audit_b["kernelNoReplaceCalls"] == 4500,
                     "macOS no-replace primitive totals do not match")
            for part in (audit_a, audit_b):
                need(part["einval"] == part["hardLinkFallbackAttempts"] == part["kernelHardLinkCalls"]
                     and part["unlinkCalls"] <= part["hardLinkFallbackAttempts"],
                     "platform fallback trace is internally inconsistent")
                need(part["injectedEinval"] == part["injectedHardLinkDenials"] == 0,
                     "platform full report claims fault injection in M2a/b")
            fields(audit_c, {"renameAttempts": 200, "kernelNoReplaceCalls": 0, "einval": 200,
                             "hardLinkFallbackAttempts": 200, "kernelHardLinkCalls": 0,
                             "unlinkCalls": 0, "injectedEinval": 200, "injectedHardLinkDenials": 200})
            need(audit.get("unsupportedFilesystem") == "not exercised on real unsupported filesystem",
                 "unsupported filesystem boundary must remain honest")
            need(isinstance(report.get("operatorStatement"), str)
                 and "real device" in report["operatorStatement"]
                 and "cross compilation" in report["operatorStatement"], "report provenance statement missing")
            self.metrics["platformResults"][platform_name] = {"state": "Pass", "report": str(directory / filename)}
        self.metrics["platformReportsDirectory"] = str(directory)
        self.not_covered.append("Windows/macOS summary and trace claims come from operator-supplied real-device JSON; this Linux host did not re-run their disk operations")

    def classify_build(self, build, metadata, tools):
        if build.get("exitCode") == 0 and not build.get("launchError"):
            return
        self.not_covered.append("真实离线 release 构建未成功；未执行 full，也没有用作者旧二进制/小诊断替代")
        b = Path(build["stderrPath"]).read_bytes().decode("utf-8", errors="replace")
        m = Path(metadata["stderrPath"]).read_bytes().decode("utf-8", errors="replace")
        missing = r"no matching package named|attempting to make an HTTP request, but --offline (?:was )?specified"
        if (build.get("exitCode") == metadata.get("exitCode") == 101
                and re.search(missing, b) and re.search(missing, m)):
            raise Blocked("真实 offline/locked 构建和 metadata 均证明依赖不可得，不换源/在线重试")
        missing_paths = [path for path in (tools["cargo"], tools["rustc"])
                         if not Path(path).exists()]
        # 公共策略在 exec 前发现登记工具缺失也留真实两条调用拒绝收据；不把任意策略错误当缺环境。
        if missing_paths and all(
            (record.get("exitCode") == 127 and "FileNotFoundError" in text)
            or ("FileNotFoundError" in (record.get("launchError") or "")
                and any(path in record["launchError"] for path in missing_paths))
            for record, text in ((build, b), (metadata, m))
        ):
            raise Blocked("实际构建/离线闭包调用都因登记 Rust 工具缺失而失败；详见真实拒绝/exec 日志")
        raise Failure(f"真实 release 构建失败 exit={build.get('exitCode')} launchError={build.get('launchError')}；语法/链接/未知错误是 Fail")

    def closure(self, metadata):
        expected = {"p0-m2-fs-atomic": self.root / PROTO / "Cargo.toml",
                    "p0-m2-fs-atomic-primitive": self.root / PROTO / "fs-atomic/Cargo.toml"}
        packages = metadata["packages"]
        need(len(packages) == 2 and {p["name"] for p in packages} == set(expected), "离线闭包不是两个原创本地包")
        for package in packages:
            fields(package, {"version": "0.1.0", "source": None,
                             "manifest_path": str(expected[package["name"]]), "license": "MIT OR Apache-2.0"})
            need(not any("custom-build" in t["kind"] or "proc-macro" in t["kind"] for t in package["targets"]),
                 "出现未审 build.rs/proc-macro")
        ids = {p["name"]: p["id"] for p in packages}
        nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
        need(set(nodes) == set(ids.values()), "实际解析图含未审包")
        need(nodes[ids["p0-m2-fs-atomic"]]["dependencies"] == [ids["p0-m2-fs-atomic-primitive"]]
             and nodes[ids["p0-m2-fs-atomic-primitive"]]["dependencies"] == [], "实际依赖关系变化")
        locked = tomllib.loads((self.root / PROTO / "Cargo.lock").read_text())["package"]
        need(len(locked) == 2 and {p["name"] for p in locked} == set(expected)
             and all(p["version"] == "0.1.0" and "source" not in p for p in locked), "lock 含未审 registry/source")
        self.metrics["actualDependencyClosure"] = {"packages": packages, "registryPackages": 0, "networkFetchesRequested": 0}

    def built_artifact(self, build, executable):
        self.good(build)
        events = self.lines(Path(build["stdoutPath"]))
        need(any(e.get("reason") == "build-finished" and e.get("success") is True for e in events), "无真实 build-finished success")
        records = [e for e in events if e.get("reason") == "compiler-artifact"
                   and e.get("target", {}).get("name") == "p0-m2-fs-atomic"]
        need(len(records) == 1, "本次二进制 compiler-artifact 数量不匹配")
        artifact = records[0]
        fields(artifact, {"executable": str(executable), "fresh": False})
        need(artifact["profile"]["opt_level"] == "3", "不是新 target 的真实 release 编译")
        info = executable.lstat()
        need(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_size > 0,
             "构建产物不是自有常规文件")
        # Cargo 正常将 release 入口与内部 out/deps 产物硬链接；不能将其误报为数据覆盖。
        # 所有同 inode 名称须完整留在本次全新私有 target，拒绝链接到作者或外部二进制。
        target = executable.parent.parent
        aliases = []
        entries = 0
        for path in target.rglob("*"):
            self.budget()
            entries += 1
            need(entries <= 10000, "本次两包构建产物超过 10000 条元数据预算")
            candidate = path.lstat()
            if (candidate.st_dev, candidate.st_ino) == (info.st_dev, info.st_ino):
                canonical(path, target)
                need(stat.S_ISREG(candidate.st_mode), "二进制别名不是常规文件")
                aliases.append(str(path))
        need(len(aliases) == info.st_nlink, "构建二进制存在本次私有 target 以外的硬链接")
        self.metrics["buildArtifact"] = artifact
        self.metrics["buildArtifactPrivateHardLinks"] = aliases

    def lines(self, path):
        need(path.stat().st_size <= 64 * MIB, f"JSONL 超过 64MiB 解析预算，原始日志仍完整：{path}")
        values = []
        for line in path.read_bytes().splitlines():
            self.budget()
            need(bool(line.strip()), "JSONL 有非预期空行")
            value = parse(line)
            need(isinstance(value, dict), "JSONL 行不是对象")
            values.append(value)
        need(bool(values), "没有 JSONL 输出")
        return values

    def private_dir(self, path):
        canonical(path, self.root / "target/phase0")
        info = path.lstat()
        need(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
             and stat.S_IMODE(info.st_mode) == 0o700, f"不是自有 0700 真实目录：{path}")

    def data_file(self, path, maximum=PAYLOAD):
        canonical(path, self.work)
        info = path.lstat()
        need(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_nlink == 1
             and stat.S_IMODE(info.st_mode) == 0o600 and info.st_size <= maximum,
             f"不是独占 0600 常规文件或超解析预算：{path}")
        return path.read_bytes(), (info.st_dev, info.st_ino)

    def audit_full(self):
        self.private_dir(self.work)
        events = self.lines(Path(self.full["stdoutPath"]))
        self.metrics["observedEventCount"] = len(events)
        self.validate("full-event-sequence-config-and-scale", self.event_sequence, events)
        groups = {}
        negatives = {}
        current = None
        for event in events:
            kind = event.get("event")
            if kind == "worker-command":
                key = (event.get("item"), event.get("round"))
                need(key not in groups, "重复 worker-command 场景/轮次")
                current = []
                groups[key] = current
            elif kind in ("negative", "summary", "config"):
                current = None
            if current is not None:
                current.append(event)
            if kind == "negative":
                key = (event.get("round"), event.get("originalExisted"))
                need(key not in negatives, "重复负向场景/轮次")
                negatives[key] = event
        self.worker_evidence = self.run / "external-workers"
        self.worker_evidence.mkdir(mode=0o700)
        self.round_audit = []
        self.negative_audit = []
        for scenario in ("P0-M2a", "P0-M2b"):
            for round_id in range(ROUNDS):
                result = self.validate(f"{scenario}-{round_id:03}-nine-party-retained-bytes",
                                       self.audit_race, scenario, round_id, groups.get((scenario, round_id)))
                if result is not None:
                    self.round_audit.append(result)
        for round_id in range(ROUNDS):
            for existed in (True, False):
                result = self.validate(f"P0-M2c-{round_id:03}-{'sentinel' if existed else 'vacant'}-fail-closed",
                                       self.audit_negative, round_id, existed, negatives.get((round_id, existed)))
                if result is not None:
                    self.negative_audit.append(result)
        write_json(self.run / "independent-rounds.json", self.round_audit)
        write_json(self.run / "independent-negative.json", self.negative_audit)
        self.evidence += [str(self.run / "independent-rounds.json"), str(self.run / "independent-negative.json"),
                          str(self.worker_evidence), str(self.work)]
        self.metrics["independentlyVerifiedCounts"] = {
            "m2aRounds": sum(r["item"] == "P0-M2a" for r in self.round_audit),
            "m2bRounds": sum(r["item"] == "P0-M2b" for r in self.round_audit),
            "m2cAttempts": len(self.negative_audit),
            "externalWorkersWaitedExit0": len(self.round_audit),
            "writerArtifactsByteAndHashVerified": sum(r["writers"] for r in self.round_audit),
            "sentinelsUnchanged": sum(r["item"] == "P0-M2a" for r in self.round_audit),
            "retainedPayloadBytesVerified": sum(r["retainedBytes"] for r in self.round_audit + self.negative_audit),
        }
        self.validate("summary-independent-recomputed-totals-and-all-directories", self.audit_summary, events)
        real_fallbacks = sum(r["trace"]["hardLinkFallbackAttempts"] for r in self.round_audit)
        self.metrics["realHardLinkFallbackAttemptsObserved"] = real_fallbacks
        if real_fallbacks == 0:
            self.not_covered.append("本次成功发布未观察到真实 EINVAL 硬链回退；不把 M2c 注入拒绝当成功硬链运行证明")

    def event_sequence(self, events):
        expected = ["config"]
        race_events = ["worker-command"] + ["ready"] * 9 + ["release", "worker-wait", "worker-output"] + ["artifact"] * 9 + ["round"]
        expected += race_events * (2 * ROUNDS) + ["negative"] * (2 * ROUNDS) + ["summary"]
        need([e.get("event") for e in events] == expected, "完整事件序列不符（必须 100a→100b→200c，不能补测/缩轮）")
        fields(events[0], {"event": "config", "item": ITEM, "mode": "full", "scope": "Linux-only",
            "roundsPerRace": ROUNDS, "threads": 8, "externalProcesses": 1, "payloadBytes": PAYLOAD,
            "sha256KnownAnswers": 3, "retention": "all rounds", "workDir": str(self.work)})
        pos = 1
        for scenario in ("P0-M2a", "P0-M2b"):
            for round_id in range(ROUNDS):
                for event in events[pos:pos + 23]:
                    if "item" in event:
                        fields(event, {"item": scenario, "round": round_id})
                pos += 23
        for round_id in range(ROUNDS):
            for existed in (True, False):
                fields(events[pos], {"item": "P0-M2c", "round": round_id, "originalExisted": existed})
                pos += 1
        need(Path(self.full["stderrPath"]).read_bytes() == b"", "原型 full 有非预期 stderr，不掩盖告警/异常")

    def audit_race(self, scenario, round_id, group):
        self.budget()
        need(group is not None and len(group) == 23, "缺完整 23 条单轮原始事件")
        need([e.get("event") for e in group] == ["worker-command"] + ["ready"] * 9 +
             ["release", "worker-wait", "worker-output"] + ["artifact"] * 9 + ["round"], "单轮事件时序错误")
        command, readies = group[0], group[1:10]
        release, waited, output = group[10:13]
        artifacts, finished = group[13:22], group[22]
        directory = self.work / f"{scenario}-{round_id:03}"
        self.private_dir(directory)
        self.private_dir(directory / "sources")
        self.private_dir(directory / "published")
        expected_entries = {"sources", "published", "release.gate", "worker-command.json", "worker.stdout.log", "worker.stderr.log"}
        expected_entries |= {f"ready-{i}.wire" for i in range(9)} | {f"done-{i}.wire" for i in range(9)}
        need({p.name for p in directory.iterdir()} == expected_entries, "单轮有缺失/额外条目")
        gate, _ = self.data_file(directory / "release.gate", 0)
        need(gate == b"", "起跑闩不是空常规文件")
        command_bytes, _ = self.data_file(directory / "worker-command.json", 64 * 1024)
        need(parse(command_bytes) == command, "原始先落盘 worker-command 与外层事件不符")
        lifecycle = self.full["lifecycle"]
        endpoint = command["argv"][3]
        match = re.fullmatch(r"p0-m2-(\d+)-(\d+)", endpoint)
        need(match is not None, "抽象 socket 端点格式不合法")
        endpoint_pid = int(match.group(1))
        if lifecycle.get("depth", 0) == 0:
            parent_pid = uint(lifecycle["group"]["pid"], "full parent pid", True)
            need(endpoint_pid == parent_pid, "抽象 socket 端点不属于本轮父进程")
        else:
            if self.full_parent_pid is None:
                disallowed = {os.getpid(), lifecycle.get("ownerPid"), lifecycle.get("group", {}).get("pid")}
                need(endpoint_pid > 0 and endpoint_pid not in disallowed, "嵌套 run_gate 下无法确认独立 full 父进程 PID")
                self.full_parent_pid = endpoint_pid
            parent_pid = self.full_parent_pid
            need(endpoint_pid == parent_pid, "抽象 socket 端点不属于同一轮 full 父进程")
        fields(command, {"event": "worker-command", "item": scenario, "round": round_id,
            "argv": [str(self.executable), "--worker", str(directory), endpoint, scenario, str(round_id), "8"],
            "cwd": str(self.root), "stdout": "worker.stdout.log", "stderr": "worker.stderr.log",
            "environmentPolicy": "inherit approved receipt environment unchanged; no values copied to child log"})
        before_spawn = uint(command["beforeSpawnUnixNs"], "before spawn", True)
        released = uint(release["releasedUnixNs"], "release time", True)
        child_pid = uint(release["externalPid"], "external pid", True)
        need(child_pid != parent_pid, "外进程不是独立 OS 进程")
        fields(release, {"item": scenario, "round": round_id, "readyBeforeRelease": 9,
                         "internalThreads": 8, "externalProcesses": 1})
        need(iso_ns(self.full["startedAt"]) <= before_spawn <= released <= iso_ns(self.full["endedAt"]),
             "worker-command/屏障时间不在本次 full 范围")
        by_writer = {}
        expected_payloads = {}
        for index, ready in enumerate(readies):
            writer = uint(ready["writer"], "ready writer")
            need(writer < 9 and writer not in by_writer, "READY writer 重复/越界")
            pid = uint(ready["pid"], "ready pid", True)
            tid = uint(ready["tid"], "ready tid", True)
            expected_payloads[writer] = payload(scenario, round_id, writer, self.budget)
            fields(ready, {"item": scenario, "round": round_id, "external": writer == 8,
                           "pid": child_pid if writer == 8 else parent_pid,
                           "sha256": sha(expected_payloads[writer])})
            need((tid == pid) if writer == 8 else (tid != pid), "缺主线程外进程/内部原生线程身份")
            wire, _ = self.data_file(directory / f"ready-{index}.wire", 4096)
            need(wire == f"READY {writer} {pid} {tid} {ready['sha256']}".encode(), "READY 原始 wire 与事件不符")
            by_writer[writer] = ready
        need(set(by_writer) == set(range(9)) and len({r["tid"] for r in readies}) == 9,
             "开始屏障必须包含 8 个不同原生线程和另 PID 的外进程")
        fields(waited, {"pid": child_pid, "exitCode": 0, "rawStatus": "ExitStatus(unix_wait_status(0))"})
        ended = uint(waited["endedUnixNs"], "external wait end", True)
        need(released <= ended <= iso_ns(self.full["endedAt"]), "外进程 wait 时间不在 release/full 之后")
        worker_stdout, _ = self.data_file(directory / "worker.stdout.log", 16 * MIB)
        worker_stderr, _ = self.data_file(directory / "worker.stderr.log", 16 * MIB)
        fields(output, {"pid": child_pid, "stdoutBytes": len(worker_stdout), "stderrBytes": len(worker_stderr),
                        "stdoutSha256": sha(worker_stdout), "stderrSha256": sha(worker_stderr)})
        need(worker_stdout == worker_stderr == b"", "成功 worker 有非预期输出；原始完整日志保留")
        seen_writers, seen_names, seen_hashes, inodes = set(), set(), set(), set()
        total = zero_trace()
        retained = 0
        for artifact in artifacts:
            self.budget()
            writer = uint(artifact["writer"], "artifact writer")
            need(writer in by_writer and writer not in seen_writers, "产物 writer 缺失/重复")
            seen_writers.add(writer)
            ready = by_writer[writer]
            actual_name = artifact["name"]
            if actual_name == "collision.bin":
                index = 0
            else:
                matched = re.fullmatch(r"collision \(([1-9][0-9]*)\)\.bin", actual_name)
                need(matched is not None, "非精确 collision (n).bin 避让名称")
                index = int(matched.group(1))
            need(index <= 9 and actual_name not in seen_names, "候选名重复/超范围")
            seen_names.add(actual_name)
            actual, inode = self.data_file(directory / "published" / actual_name)
            expected = expected_payloads[writer]
            need(actual == expected and len(actual) == PAYLOAD, "writer 内容被覆写、截断、丢失或错配")
            hashed = sha(actual)
            need(hashed not in seen_hashes and inode not in inodes, "writer 内容或 inode 不是独立完整九份")
            inodes.add(inode)
            seen_hashes.add(hashed)
            retained += len(actual)
            fields(artifact, {"item": scenario, "round": round_id, "pid": ready["pid"], "tid": ready["tid"],
                "external": writer == 8, "bytes": PAYLOAD, "sha256": hashed, "byteExact": True})
            started = uint(artifact["startUnixNs"], "publish start", True)
            stopped = uint(artifact["endUnixNs"], "publish end", True)
            need(released <= started <= stopped <= ended, "发布未在九方屏障后、wait 之前完成")
            t = trace(artifact["trace"])
            fields(t, {"renameAttempts": index + 1, "kernelRenameat2Calls": index + 1,
                       "injectedEinval": 0, "injectedHardLinkDenials": 0})
            need(t["einval"] == t["hardLinkFallbackAttempts"] == t["kernelHardLinkCalls"] <= index + 1
                 and t["unlinkCalls"] <= min(1, t["hardLinkFallbackAttempts"]), "硬链不是明确 EINVAL 分支或 unlink 计数违规")
            done, _ = self.data_file(directory / f"done-{writer}.wire", 4096)
            expected_done = f"DONE {writer} {index} {started} {stopped} " + " ".join(str(t[key]) for key in TRACE_KEYS_LINUX)
            need(done == expected_done.encode(), "DONE 原始 wire 与发布时间/trace 不符")
            total = add_trace(total, t)
        original_winners = 1 if scenario == "P0-M2b" else 0
        expected_names = {name(i) for i in (range(1, 10) if scenario == "P0-M2a" else range(9))}
        need(seen_names == expected_names and len(seen_writers) == len(seen_hashes) == 9,
             "原名赢家/九份完整避让集合不符")
        sentinel_hash = None
        if scenario == "P0-M2a":
            sentinel, inode = self.data_file(directory / "published/collision.bin")
            expected = payload("sentinel", round_id, 99, self.budget)
            need(sentinel == expected and inode not in inodes, "原名哨兵被覆盖/修改或链接错配")
            sentinel_hash = sha(sentinel)
            retained += len(sentinel)
            expected_names.add("collision.bin")
        need({p.name for p in (directory / "published").iterdir()} == expected_names, "发布目录缺失/多出文件")
        need(list((directory / "sources").iterdir()) == [], "成功发布后仍残留 source.part")
        fields(finished, {"item": scenario, "round": round_id, "state": "Pass", "readyBeforeRelease": 9,
            "releasedUnixNs": released, "externalPid": child_pid, "externalExit": 0, "joinedThreads": 8,
            "retainedDistinctWriters": 9, "originalWinners": original_winners, "remainingSources": 0,
            "sentinelSha256Before": sentinel_hash, "sentinelSha256After": sentinel_hash})
        need(trace(finished["trace"]) == total, "round trace 不等于九 writer 的独立求和")
        self.save_worker_receipt(directory, command, waited, worker_stdout, worker_stderr)
        return {"item": scenario, "round": round_id, "writers": 9, "originalWinners": original_winners,
                "sentinelSha256": sentinel_hash, "retainedBytes": retained, "trace": total,
                "externalPid": child_pid, "externalExit": 0, "sourceDirectoryEmpty": True}

    def save_worker_receipt(self, directory, command, waited, stdout, stderr):
        # 原始 worker-command 已由实现于 spawn 前落盘。这里明确是事后独立交叉核对副本，
        # 不把 beforeSpawn 时间伪装成测得的 exec 时刻，也不捏造内核 wait 状态。
        destination = self.worker_evidence / directory.name
        destination.mkdir(mode=0o700)
        outer = read_json(Path(self.full["receiptDirectory"]) / "command.json")
        write_json(destination / "command.json", {
            "origin": "independent cross-checked copy; original command persisted before spawn by prototype",
            "originalPreSpawnCommandPath": str(directory / "worker-command.json"),
            "argv": command["argv"], "cwd": command["cwd"], "environment": outer["environment"],
            "environmentPolicy": "inherits full receipt approved environment unchanged, plus public runtime descriptor; sensitive values not recorded",
            "beforeSpawnUnixNs": command["beforeSpawnUnixNs"], "exactExecTime": None,
            "stdoutPath": str(destination / "stdout.log"), "stderrPath": str(destination / "stderr.log")})
        write_bytes(destination / "stdout.log", stdout)
        write_bytes(destination / "stderr.log", stderr)
        write_json(destination / "exit.json", {"argv": command["argv"], "cwd": command["cwd"],
            "pid": waited["pid"], "endedUnixNs": waited["endedUnixNs"], "exitCode": waited["exitCode"],
            "rawStatus": waited["rawStatus"], "evidence": "full runtime worker-wait event; not independently waitpid-reaped twice"})

    def audit_negative(self, round_id, existed, event):
        need(event is not None, "缺少 M2c 真实负向记录")
        directory = self.work / f"P0-M2c-{round_id:03}-{'sentinel' if existed else 'vacant'}"
        self.private_dir(directory)
        self.private_dir(directory / "published")
        need({p.name for p in directory.iterdir()} == {"published", "writer.part"}, "M2c 额外/丢失条目")
        source, source_inode = self.data_file(directory / "writer.part")
        expected = payload("P0-M2c", round_id, int(existed), self.budget)
        need(source == expected and len(source) == PAYLOAD, "M2c 源临时内容被删除/改写")
        hashed = sha(source)
        published = directory / "published"
        target = published / "collision.bin"
        target_hash = None
        retained = len(source)
        need({p.name for p in published.iterdir()} == ({"collision.bin"} if existed else set()),
             "M2c 违规降级发布/遗漏原目标")
        if existed:
            original, inode = self.data_file(target)
            sentinel = payload("M2c-sentinel", round_id, 99, self.budget)
            need(original == sentinel and inode != source_inode, "M2c 原目标被覆盖、改变或链接错配")
            target_hash = sha(original)
            retained += len(original)
        else:
            need(not target.exists() and not target.is_symlink(), "M2c 空白目标被违规创建")
        fields(event, {"item": "P0-M2c", "round": round_id, "originalExisted": existed,
            "error": "DiskPublishUnsupportedFs", "sourceSha256Before": hashed, "sourceSha256After": hashed,
            "targetSha256Before": target_hash, "targetSha256After": target_hash,
            "retainedPublishedEntries": int(existed)})
        expected_trace = dict(zip(TRACE_KEYS_LINUX, (1, 0, 1, 1, 0, 0, 1, 1)))
        need(trace(event["trace"]) == expected_trace, "M2c 未走相同 EINVAL/硬链拒绝 fail-closed 分支或发生 unlink/真实降级")
        return {"item": "P0-M2c", "round": round_id, "originalExisted": existed,
                "error": "DiskPublishUnsupportedFs", "sourceSha256": hashed, "targetSha256": target_hash,
                "retainedBytes": retained, "trace": expected_trace}

    def audit_summary(self, events):
        counts = self.metrics["independentlyVerifiedCounts"]
        fields(counts, {"m2aRounds": 100, "m2bRounds": 100, "m2cAttempts": 200,
            "externalWorkersWaitedExit0": 200, "writerArtifactsByteAndHashVerified": 1800,
            "sentinelsUnchanged": 100, "retainedPayloadBytesVerified": 144_179_200})
        totals = {"P0-M2a": zero_trace(), "P0-M2b": zero_trace()}
        for row in self.round_audit:
            totals[row["item"]] = add_trace(totals[row["item"]], row["trace"])
        # a: sum(2..10)=54/轮；b: sum(1..9)=45/轮，所有候选都必须真实 renameat2。
        fields(totals["P0-M2a"], {"renameAttempts": 5400, "kernelRenameat2Calls": 5400,
                                  "injectedEinval": 0, "injectedHardLinkDenials": 0})
        fields(totals["P0-M2b"], {"renameAttempts": 4500, "kernelRenameat2Calls": 4500,
                                  "injectedEinval": 0, "injectedHardLinkDenials": 0})
        summary = events[-1]
        fields(summary, {"event": "summary", "item": ITEM, "mode": "full", "scope": "Linux-only", "platform": "linux", "state": "Pass",
            "threePlatformGate": "Blocked", "windows": "Blocked: real-device report required", "macos": "Blocked: real-device report required",
            "m2aRounds": 100, "m2bRounds": 100, "retainedWritersPerRace": 9, "m2cAttempts": 200,
            "diskPublishUnsupportedFs": 200, "workDir": str(self.work)})
        need(trace(summary["m2aTrace"]) == totals["P0-M2a"] and trace(summary["m2bTrace"]) == totals["P0-M2b"],
             "summary trace 与独立逐 writer 累计不符")
        expected_dirs = {f"{scenario}-{r:03}" for scenario in ("P0-M2a", "P0-M2b") for r in range(100)}
        expected_dirs |= {f"P0-M2c-{r:03}-{suffix}" for r in range(100) for suffix in ("sentinel", "vacant")}
        need({p.name for p in self.work.iterdir()} == expected_dirs, "未保留全部 400 个轮次/负向目录，或有额外产物")
        self.metrics["authorSummaryCrossCheckedNotSoleJudge"] = summary
        self.metrics["recomputedKernelTrace"] = totals
        write_json(self.run / "observed-summary.json", summary)
        self.evidence.append(str(self.run / "observed-summary.json"))

    def finish(self, state):
        failures = self.metrics["failures"]
        if failures or _STOP is not None:
            state = "Fail"  # 真实本机错误永远先于缺平台 Blocked。
            self.metrics["platformResults"]["linux"]["state"] = "Fail"
        elif self.metrics["platformResults"]["linux"]["state"] == "Pass":
            state = "Blocked"
        if state == "Blocked" and self.metrics["platformResults"]["linux"]["state"] == "NotRun":
            self.metrics["platformResults"]["linux"].update({"state": "Blocked",
                "reason": self.metrics.get("blockedReason", "详见真实命令收据")})
        for key in ("windows", "macos"):
            self.metrics["platformResults"].setdefault(key, {"state": "Blocked",
                "reason": "missing real-device platform report"})
        if self.platform_reports is not None and state != "Fail":
            reports = self.metrics["platformResults"]
            state = "Pass" if all(reports[name]["state"] == "Pass" for name in ("linux", "windows", "macos")) else "Blocked"
        self.metrics["threePlatformGate"] = "Fail" if state == "Fail" else ("Pass" if state == "Pass" else "Blocked")
        write_json(self.run / "validation.json", self.metrics["independentValidation"])
        self.evidence.append(str(self.run / "validation.json"))
        result = {"item": ITEM, "state": state, "platform": PLATFORM, "metrics": self.metrics,
                  "evidencePaths": self.evidence, "notCovered": self.not_covered}
        write_json(self.run / "result.json", result)
        line = (json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n").encode()
        write_bytes(self.run / "stdout.log", line)
        write_bytes(self.run / "stderr.log", self.stderr)
        write_json(self.run / "exit.json", {"item": ITEM, "state": state, "exitCode": CODES[state],
            "argv": list(sys.orig_argv), "cwd": os.getcwd(), "startedAt": self.started, "endedAt": now(),
            "durationSeconds": time.monotonic() - self.clock, "signalReceived": _STOP})
        if self.stderr:
            sys.stderr.buffer.write(self.stderr)
            sys.stderr.buffer.flush()
        sys.stdout.buffer.write(line)
        sys.stdout.buffer.flush()
        return CODES[state]


def main():
    check = None
    old_handlers = {}
    state = "Fail"
    try:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--root", required=True)
        parser.add_argument("--output-dir", required=True)
        parser.add_argument("--platform-reports", default=None)
        args = parser.parse_args()
        root = Path(args.root)
        need(root == ROOT and root.resolve(strict=True) == ROOT and (root / ".git").is_dir(), "只允许授权新仓绝对 root")
        output = canonical(Path(args.output_dir), root / "docs/phase0/results")
        need(output.is_dir(), "--output-dir 必须是 results 内已存在真实目录")
        os.umask(0o077)
        platform_reports = None if args.platform_reports is None else Path(args.platform_reports)
        if platform_reports is not None:
            need(platform_reports.is_absolute() and platform_reports.parent == root / "target/phase0",
                 "--platform-reports must be a direct target/phase0 child directory")
        check = Check(root, output, platform_reports)
        for signum in (signal.SIGTERM, signal.SIGINT):
            old_handlers[signum] = signal.signal(signum, on_signal)
        check.execute()
        state = "Blocked"  # 缺平台实机报告时保持 Blocked；提供并验证两份报告才可升级总门。
    except Blocked as error:
        if check is not None:
            check.metrics["blockedReason"] = str(error)
            check.not_covered.append("未完成部分见 blockedReason 及真实命令收据；无动态证据不签 Pass")
        state = "Blocked"
    except BaseException as error:
        if check is not None:
            check.metrics["failures"].append({"name": "check-exception", "error": f"{type(error).__name__}: {error}"})
            check.stderr = traceback.format_exc().encode()
            check.not_covered.append("异常后不再启动负载；已完成部分与失败日志保留，剩余指标未签收")
        state = "Fail"
    try:
        if check is not None:
            return check.finish(state)
        result = {"item": ITEM, "state": "Fail", "platform": PLATFORM,
            "metrics": {"error": "参数/输出目录错误，未启动子命令"}, "evidencePaths": [],
            "notCovered": ["无法创建合法 results 收据；所有动态验收 NotRun"]}
        print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
        return 20
    except BaseException as error:
        failed = {"item": ITEM, "state": "Fail", "platform": PLATFORM,
            "metrics": {"finalizationError": f"{type(error).__name__}: {error}"},
            "evidencePaths": [str(check.run)] if check is not None else [],
            "notCovered": ["最终 result/exit/stdout 持久化不完整，不能签收"]}
        if check is not None:
            try:
                write_json(check.run / "finalization-error.json", failed)
            except BaseException:
                pass
        try:
            os.write(1, (json.dumps(failed, ensure_ascii=False, separators=(",", ":")) + "\n").encode())
        except BaseException:
            pass
        return 20
    finally:
        for signum, handler in old_handlers.items():
            signal.signal(signum, handler)


if __name__ == "__main__":
    raise SystemExit(main())
