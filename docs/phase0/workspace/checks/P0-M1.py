#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M1 独立强验收；只由 world.run 执行，不接受 diagnostic 或既有性能收据替代。

从授权新仓 cwd 用 /usr/bin/python3 -I 调用，必填 --root / --output-dir。
逐命令复用已签收 receipt（无外层 gate/持锁 scope）；由其完成有界超时、
仅自有子孙的 pidfd 回收、显式 wait 和完整二进制 stdout/stderr 持久化。
本检查只新增自己的 results 子目录和私有构建 target，不修改实现或公共工具。
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import gzip
import hashlib
import json
import math
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import signal
import stat
import sys
import tarfile
import time
import tomllib
import traceback
import types
import uuid

sys.dont_write_bytecode = True
ROOT = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next")
WORKSPACE = "docs/phase0/workspace"
PROTOTYPE = WORKSPACE + "/prototypes/m1-rpk-yamux"
TOOLS = WORKSPACE + "/tools"
ITEM = "P0-M1"
GIB = 1 << 30
MIB = 1 << 20
PERIOD_NS = 20_000_000
CODES = {"Pass": 0, "Blocked": 10, "Fail": 20, "Pivot": 30}
PLATFORM = platform.system().lower() + "/" + platform.machine()
SETUP_RECEIPT = ("docs/phase0/results/"
                 "20261213T013802833691Z-P0-SETUP-full-6846a34ec651")
# 固定为本次实际读过的源码；变化须重新独立审查，不能自动学习新候选。
PINS = {
    PROTOTYPE + "/Cargo.toml": "5943f554a81758116387b4e4aa275a9b284432b489343f109503e54da45dc746",
    PROTOTYPE + "/Cargo.lock": "3f3ef07f41b44e50e36189e967fcae12ae7959d0526ed273755726660a11211e",
    PROTOTYPE + "/src/main.rs": "bd677b1dd331c8d4d058771a7d54541bd8e6a68ef4fc1c6575e6ba1b6d3ea0af",
    PROTOTYPE + "/src/tls.rs": "15cf6e8f7543b345ed8e3b4dad1817d1e6debadee1dfea2ed053117ae7d4c59c",
    PROTOTYPE + "/DEPENDENCIES.json": "139ec3550cb23ad3b1d2acaa74f1062ae2bb7c9c97895d98b0300271bf1d8ef7",
    PROTOTYPE + "/README.md": "f4ab64f43c38661cad328ddbde8c5a66f17b6cdf315c9069f67e25ca87be0e28",
    TOOLS + "/receipt.py": "7ac432e148a0572815efcdef5d81f787ff6f73155dab10d3bce6e9863b559926",
    TOOLS + "/environment.py": "583bfd4f7a1a417ecd6b75f2762456d0d8b213d1195de1fdb0a927394dd7d7ca",
    TOOLS + "/runtime.py": "e24b82e2d77e99a03017b6508686caac8a0131904fe74e9a3573bb20b069494e",
    TOOLS + "/exec_child.py": "9b855c3d752e110e21695dc7ce7fecbabc4810e75916bceb2ff456db26a65af6",
    TOOLS + "/tool-paths.json": "c673314e12ce74834adb7bd79fcc462ff4c7d438bc4a1c7d6c60d6affc36b887",
    TOOLS + "/tool-pins.json": "12936ceb7fabfb8f8fe8e0366f441f9c3a7f1fa38ccaffe978a88bca2d12beef",
}
STATIC_REVIEW = [
    {"where": PROTOTYPE + "/src/tls.rs:28-77,89-110,238-280",
     "what": "固定 Ed25519 SPKI、验证 TLS1.3 CertificateVerify、双向 only-RPK resolver/verifier；不是 skip verifier",
     "kind": "read-only-source-review; not a runtime metric"},
    {"where": PROTOTYPE + "/src/tls.rs:142-153,191-235",
     "what": "只绑定回环随机端口；两个错 pin 分支由双方 join 驱动，拒绝端握手失败且服务端应用分发为0字节",
     "kind": "read-only-source-review; not a runtime metric"},
    {"where": PROTOTYPE + "/src/main.rs:96-168,328-389,421-450",
     "what": "每个跟踪任务取消先 shutdown 再丢半帧，所有 handle 显式 await；启动/运行错误也进 finish；外部60秒监督另兜底",
     "kind": "read-only-source-review; not a runtime metric"},
    {"where": PROTOTYPE + "/src/main.rs:200-314,392-418",
     "what": "每条文件按1GiB真实收验/确认周期持续循环；小帧发送和接收并驱；检查独立重算吞吐/活动/P95/汇合，不只信 criteria.all",
     "kind": "read-only-source-review; not a runtime metric"},
]
BASE_NOT_COVERED = [
    "本项只验本机回环；不外推校园实网、丢包 HoL、其他 CPU/OS 或 Phase 0 其他门；M1本身没有三端实机硬门",
    "不实现/验收产品协议、存储、UI；cargo-deny/Clippy/rustfmt及B5许可审计另属专项",
    "ClientHello扩展来自原型真实读取；没有独立解密抓取EncryptedExtensions，不把静态源码审查冒充抓包或性能指标",
    "外部SIGKILL/掉电/不可中断内核IO不能保证最终收据；公共监督只回收本轮自有子孙，不杀其他会话",
]
_STOP = None


class Failure(RuntimeError):
    pass


class Blocked(RuntimeError):
    pass


def need(condition: bool, message: str) -> None:
    if not condition:
        raise Failure(message)


def now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="microseconds")


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def canonical(path: Path, parent: Path) -> Path:
    need(path.is_absolute() and path.resolve() == path and path.is_relative_to(parent),
         f"拒绝非规范/符号链接/越界路径：{path}")
    return path


def write_bytes(path: Path, data: bytes) -> None:
    with path.open("xb") as stream:
        os.chmod(path, 0o600)
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def write_json(path: Path, data: object) -> None:
    write_bytes(path, (json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode())


def pairs(values):
    result = {}
    for key, value in values:
        need(key not in result, f"JSON有重复字段：{key}")
        result[key] = value
    return result


def parse(data: bytes):
    return json.loads(data.decode("utf-8", errors="strict"), object_pairs_hook=pairs,
                      parse_constant=lambda value: (_ for _ in ()).throw(Failure(f"非有限JSON：{value}")))


def read_json(path: Path):
    need(path.stat().st_size <= 64 * MIB, f"JSON超过64MiB解析上限，原始日志未截断：{path}")
    return parse(path.read_bytes())


def json_lines(path: Path) -> list[dict]:
    need(path.stat().st_size <= 64 * MIB, f"JSONL超过64MiB解析上限，原始日志未截断：{path}")
    values = [parse(line) for line in path.read_bytes().splitlines() if line.strip()]
    need(bool(values) and all(isinstance(value, dict) for value in values), f"无有效JSONL对象：{path}")
    return values


def number(value, name: str, *, integer=False, positive=False):
    need(type(value) is int if integer else type(value) in (int, float), f"{name}不是数值：{value!r}")
    need(math.isfinite(value) and (value > 0 if positive else value >= 0), f"{name}无效：{value!r}")
    return value


def close_number(actual, expected, name: str, relative=1e-8):
    number(actual, name)
    # 仅核对重复输出的浮点计算一致性；硬阈值始终以重算值严格比较，绝不加容差。
    need(math.isclose(actual, expected, rel_tol=relative, abs_tol=1e-8),
         f"{name}与独立重算不一致：reported={actual}, recomputed={expected}")


def on_signal(signum, _frame):
    global _STOP
    _STOP = signum


def no_cancel():
    need(_STOP is None, f"独立检查收到信号{_STOP}，不再启动新命令")


def checked_sources(root: Path) -> dict:
    actual = {}
    for relative, expected in PINS.items():
        path = canonical(root / relative, root)
        need(path.is_file(), f"交付/公共源码缺失是Fail，不是假缺环境：{relative}")
        actual[relative] = digest(path)
        need(actual[relative] == expected, f"已读候选源码指纹变化，须重审：{relative}")
    prototype = root / PROTOTYPE
    expected_files = {str(root / name) for name in PINS if name.startswith(PROTOTYPE + "/")}
    actual_files = set()
    for path in prototype.rglob("*"):
        need(not path.is_symlink(), f"候选含未审符号链接：{path}")
        if path.is_dir():
            need(path == prototype / "src", f"候选新增未审目录：{path}")
        else:
            need(path.is_file(), f"候选含非常规对象：{path}")
            actual_files.add(str(path))
    need(actual_files == expected_files, "候选目录新增/缺少文件（包括build.rs/.cargo），须重审")
    return actual


class Check:
    def __init__(self, root: Path, output: Path):
        self.root = root
        self.started = now()
        self.clock = time.monotonic()
        self.metrics = {"mode": "full-independent", "commands": [], "staticReview": STATIC_REVIEW,
                        "independentValidation": [], "failures": []}
        self.not_covered = list(BASE_NOT_COVERED)
        self.stderr = b""
        self.receipt = None
        self.run = canonical(output, root / "docs/phase0/results") / (
            datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ") +
            "-P0-M1-independent-" + uuid.uuid4().hex[:12])
        self.run.mkdir(mode=0o700)
        self.evidence = [str(self.run), str(root / WORKSPACE / "checks/P0-M1.py")]
        # 必须先落真实调用收据，再加载公共源码/启动任何命令。
        write_json(self.run / "command.json", {
            "item": ITEM, "argv": list(sys.orig_argv), "cwd": os.getcwd(),
            "startedAt": self.started, "environmentVariableNames": sorted(os.environ),
            "environment": {key: os.environ[key] for key in ("LANG", "LC_ALL", "TZ",
                            "PYTHONDONTWRITEBYTECODE", "PYTHONNOUSERSITE") if key in os.environ},
            "environmentPolicy": "check startup records safe locale/Python values only; actual child allowlist in each command.json",
            "isolatedPython": bool(sys.flags.isolated), "stdoutPath": str(self.run / "stdout.log"),
            "stderrPath": str(self.run / "stderr.log"),
            "bounds": {"buildSeconds": 300, "metadataSeconds": 60, "fullSeconds": 60,
                       "publicCleanupGraceSecondsAtMost": 30,
                       "capture": "complete binary logs; 64MiB bound applies only to JSON parsing"},
        })

    def prepare(self):
        need(Path.cwd() == self.root and sys.flags.isolated, "必须从明确新仓cwd以Python -I调用")
        self.metrics["sourceSha256Before"] = checked_sources(self.root)
        setup = read_json(self.root / SETUP_RECEIPT / "result.json")
        need(setup["item"] == "P0-SETUP" and setup["state"] == "Pass"
             and setup["metrics"]["safetyState"] == "Pass", "已签收公共receipt前提缺失；不重跑P0-SETUP")
        self.metrics["publicReceiptAcceptanceReused"] = str(self.root / SETUP_RECEIPT / "result.json")
        module = types.ModuleType("_p0_m1_reviewed_receipt")
        source = self.root / TOOLS / "receipt.py"
        module.__file__ = str(source)
        exec(compile(source.read_bytes(), str(source), "exec"), module.__dict__)
        self.receipt = module
        policy = module.load("environment")
        # 不修改现有代理/会话设置；存在潜在代理敏感值就保守拒绝启动，
        # 避免完整二进制日志被脱敏替换，也不靠改父环境绕过已签收策略。
        if policy.credential_values(dict(os.environ)):
            raise Blocked("当前继承代理含潜在敏感值，无法同时保证完整原始二进制日志及凭据不落盘；未改代理或启动负载")
        self.metrics["childEnvironmentPolicy"] = "reviewed public allowlist; no proxy mutation; all cargo commands offline; no sensitive values require binary-log replacement"

    def invoke(self, label: str, argv: list[str], timeout: int) -> dict:
        global _STOP
        no_cancel()
        checked_sources(self.root)
        record = self.receipt.run_command(root=self.root, argv=argv, cwd=self.root,
                                          label="P0-M1-" + label, timeout=timeout, parent=self.run)
        self.metrics["commands"].append(record)
        self.evidence.append(record["receiptDirectory"])
        if record.get("interrupted"):
            _STOP = record.get("signalReceived") or signal.SIGTERM
        return record

    def supervised(self, record: dict):
        if record.get("serialBusy"):
            raise Blocked("公共串行槽被其他会话占用；未终止对方，真实拒绝收据见commands")
        need(not record.get("timedOut") and not record.get("interrupted"),
             f"命令超时/中断：{record['argv']}")
        need(not record.get("captureErrors"), f"原始日志/回收失败：{record.get('captureErrors')}")
        if record.get("launchError"):
            # 仅在已实际尝试构建入口时，允许明确缺失工具的拒绝收据成为Blocked。
            if "build" in record["argv"] and "FileNotFoundError" in record["launchError"]:
                raise Blocked("实际构建入口因公共环境工具缺失未能exec；不是编译/运行通过：" + record["launchError"])
            raise Failure("命令未成功启动：" + record["launchError"])
        life = record.get("lifecycle")
        need(isinstance(life, dict) and not life.get("cleanupErrors")
             and life.get("cancelReason") is None and not life.get("signalEvents"), "公共生命周期存在取消/清理错误")
        need(type(record.get("exitCode")) is int, "缺真实进程退出码")

    def good(self, record: dict):
        self.supervised(record)
        need(record["exitCode"] == 0, f"命令非零退出{record['exitCode']}：{record['argv']}")

    def validate(self, name: str, function, *args):
        try:
            function(*args)
            self.metrics["independentValidation"].append({"name": name, "state": "Pass"})
        except Blocked:
            raise
        except Exception as error:
            message = f"{type(error).__name__}: {error}"
            self.metrics["failures"].append({"name": name, "error": message})
            self.metrics["independentValidation"].append({"name": name, "state": "Fail", "error": message})

    def execute(self):
        self.prepare()
        git = self.invoke("git-status-before", ["/usr/bin/git", "status", "--short", "--branch"], 15)
        self.good(git)
        self.good(self.invoke("git-head-before", ["/usr/bin/git", "log", "-1", "--format=%H %s"], 15))
        staged = self.invoke("git-index-before", ["/usr/bin/git", "diff", "--cached", "--name-only"], 15)
        self.good(staged)
        free = shutil.disk_usage(self.root).free
        self.metrics["diskBudgetOnlyNotLoad"] = {"observedFreeBytes": free, "payloadDiskBytes": 0,
            "buildReserveBytes": 2 * GIB, "logAndSafetyReserveBytes": GIB,
            "requiredFreeBytes": 3 * GIB, "reason": "两个1GiB逻辑周期持续复用64KiB缓冲，不落盘负载；全负载不缩减"}
        if free < 3 * GIB:
            raise Blocked("当前可用空间不足2GiB独立构建+1GiB日志储备；不缩小强负载")
        parent = canonical(self.root / "target/phase0/m1-rpk-yamux", self.root)
        need(parent.is_dir() and parent.stat().st_uid == os.getuid(), "本项target父目录必须已存在且本用户所有")
        target = parent / ("independent-" + self.run.name)
        target.mkdir(mode=0o700)
        self.metrics["targetDirectory"] = str(target)
        tools = read_json(self.root / TOOLS / "tool-paths.json")
        manifest = str(self.root / PROTOTYPE / "Cargo.toml")
        # 新空私有target，不消费作者的旧二进制；只改变产物路径/机器可解析输出，不改变release/负载。
        build = self.invoke("build", [tools["cargo"], "build", "--offline", "--locked", "--release",
            "--manifest-path", manifest, "--target-dir", str(target), "--message-format=json-render-diagnostics"], 300)
        self.supervised(build)
        rustc = self.invoke("rustc-version", [tools["rustc"], "--version", "--verbose"], 15)
        cargo = self.invoke("cargo-version", [tools["cargo"], "--version", "--verbose"], 15)
        self.validate("real-rustc-version-command", self.good, rustc)
        self.validate("real-cargo-version-command", self.good, cargo)
        rustc_text = Path(rustc["stdoutPath"]).read_text(errors="strict")
        self.metrics["toolVersions"] = {"rustc": rustc_text,
            "cargo": Path(cargo["stdoutPath"]).read_text(errors="strict")}
        host = re.search(r"^host: ([A-Za-z0-9_-]+)$", rustc_text, re.M)
        meta_argv = [tools["cargo"], "metadata", "--offline", "--locked", "--format-version", "1",
                     "--manifest-path", manifest]
        if host:
            meta_argv += ["--filter-platform", host.group(1)]
        metadata_record = self.invoke("offline-closure", meta_argv, 60)
        self.supervised(metadata_record)
        if build["exitCode"] != 0:
            # 必须同时有真实build和真实offline metadata的依赖缺失证据；语法/链接/未知错误不算Blocked。
            b = Path(build["stderrPath"]).read_bytes().decode("utf-8", errors="replace")
            m = Path(metadata_record["stderrPath"]).read_bytes().decode("utf-8", errors="replace")
            missing = r"no matching package named|attempting to make an HTTP request, but --offline (?:was )?specified"
            self.not_covered.append("实际离线构建失败，未运行--full；没有使用旧二进制或小诊断替代")
            if build["exitCode"] == 101 and metadata_record["exitCode"] == 101 and re.search(missing, b) and re.search(missing, m):
                raise Blocked("实际offline/locked构建与闭包命令都证明依赖不可得；不改源、不在线重试")
            raise Failure(f"真实release构建失败exit{build['exitCode']}，不是缺环境推测；原始stdout/stderr见收据")
        # 元数据/版本证据失败不掩盖已经可以运行的本机强测试。
        self.validate("actual-offline-closure-command", self.good, metadata_record)
        metadata = read_json(Path(metadata_record["stdoutPath"])) if metadata_record["exitCode"] == 0 else None
        executable = canonical(target / "release/p0-m1-rpk-yamux", target)
        self.validate("fresh-release-artifact", self.validate_artifact, build, executable)
        need(executable.is_file() and os.access(executable, os.X_OK), "本次构建没有可运行产物，不能退回作者旧二进制")
        if metadata is not None:
            self.validate("registry-closure-manifest-source-archives", self.validate_closure, metadata)
        self.metrics["artifactSha256Before"] = digest(executable)
        full = self.invoke("full-strong", [str(executable), "--full"], 60)
        self.validate("strong-command-lifecycle-and-exit", self.good, full)
        # 非零exit也解析已完成的真实结果，保留不达标指标，不被缺平台/其他错误掩盖。
        events = json_lines(Path(full["stdoutPath"]))
        result = events[-1]
        write_json(self.run / "observed-full.json", result)
        self.evidence.append(str(self.run / "observed-full.json"))
        self.validate("full-contract-and-events", self.validate_contract, result, events, full)
        self.validate("actual-versions-and-built-closure", self.validate_versions, result, metadata, build)
        self.validate("mutual-rpk-and-both-wrong-pins", self.validate_tls, result, events)
        for index in range(2):
            self.validate(f"file-{index}-real-1gib-cycles-and-throughput", self.validate_file, result, index, full)
            self.validate(f"small-{index}-20ms-all-rtt-samples", self.validate_rtt, result, index, full)
        self.validate("continuous-overlapping-progress", self.validate_activity, result)
        self.validate("explicit-tasktracker-and-all-joins", self.validate_shutdown, result, events)
        self.metrics["authorCriteriaNotSoleJudge"] = result.get("criteria")
        self.validate("author-criteria-agree", self.validate_author, result)
        self.metrics["artifactSha256After"] = digest(executable)
        need(self.metrics["artifactSha256Before"] == self.metrics["artifactSha256After"], "运行中产物发生变化")
        self.metrics["sourceSha256After"] = checked_sources(self.root)
        self.good(self.invoke("git-status-after", ["/usr/bin/git", "status", "--short", "--branch"], 15))
        final_staged = self.invoke("git-index-after", ["/usr/bin/git", "diff", "--cached", "--name-only"], 15)
        self.good(final_staged)
        need(Path(staged["stdoutPath"]).read_bytes() == Path(final_staged["stdoutPath"]).read_bytes(), "检查期间暂存区发生变化；不自动修复")
        no_cancel()

    def validate_artifact(self, build: dict, executable: Path):
        records = json_lines(Path(build["stdoutPath"]))
        need(any(r.get("reason") == "build-finished" and r.get("success") is True for r in records), "没有真实build-finished success")
        artifacts = [r for r in records if r.get("reason") == "compiler-artifact"
                     and r.get("target", {}).get("name") == "p0-m1-rpk-yamux"]
        need(len(artifacts) == 1 and artifacts[0].get("executable") == str(executable), "构建产物路径不匹配")
        need(artifacts[0].get("fresh") is False and artifacts[0]["profile"]["opt_level"] == "3", "必须是本次新target真实release编译")
        info = executable.stat()
        need(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_size > 0, "产物不是自有常规文件")
        self.metrics["buildArtifact"] = artifacts[0]

    def validate_closure(self, metadata: dict):
        locked = tomllib.loads((self.root / PROTOTYPE / "Cargo.lock").read_text())["package"]
        lockmap = {(p["name"], p["version"]): p for p in locked}
        declarations = read_json(self.root / PROTOTYPE / "DEPENDENCIES.json")["dependencies"]
        declared = {(p["name"], p["version"]): p for p in declarations}
        registry = self.root / "target/phase0/cargo-home/registry"
        deadline = time.monotonic() + 60
        closure_bytes = 0
        observed = []
        seen = set()

        def budget():
            no_cancel()
            need(time.monotonic() < deadline, "归档完整性检查超过60秒预算；Fail，不跳过校验")

        def regular(path: Path, parent: Path):
            canonical(path, parent)
            info = path.lstat()
            need(stat.S_ISREG(info.st_mode), f"依赖含非普通文件/符号链接：{path}")
            return info

        class BoundedTarBytes:
            # 在tarfile解析PAX/扩展头之前就限制解压后输入，避免大头部导致无界分配。
            def __init__(self, source):
                self.source = source
                self.remaining = 128 * MIB

            def read(self, size):
                budget()
                need(type(size) is int and 0 <= size <= self.remaining, "tar解压输入超过128MiB解析预算")
                data = self.source.read(size)
                self.remaining -= len(data)
                return data

        for p in metadata["packages"]:
            budget()
            need(len(seen) < 256, "依赖闭包超过256包解析预算")
            key = (p["name"], p["version"])
            need(key not in seen, "离线metadata含重复依赖")
            seen.add(key)
            if p["source"] is None:
                need(p["name"] == "p0-m1-rpk-yamux" and p["manifest_path"] == str(self.root / PROTOTYPE / "Cargo.toml"), "闭包出现未审本地依赖")
                continue
            official = "registry+https://github.com/rust-lang/crates.io-index"
            need(p["source"] == lockmap[key]["source"] == official, "闭包出现非官方依赖源")
            pin = lockmap[key]["checksum"]
            registration = declared[key]
            manifest = canonical(Path(p["manifest_path"]), registry / "src")
            src = manifest.parent
            need(src.name == f"{key[0]}-{key[1]}" and manifest.name == "Cargo.toml", "registry包目录身份不符")
            regular(manifest, src)
            need(digest(manifest) == registration["manifestSha256"]
                 and registration["archiveSha256"] == pin, "实际依赖manifest/归档与交付登记不符")
            archives = list((registry / "cache").glob(f"*/{key[0]}-{key[1]}.crate"))
            need(len(archives) == 1, "真实crate归档不唯一或缺失")
            archive = canonical(archives[0], registry / "cache")
            need(0 < regular(archive, registry / "cache").st_size <= 64 * MIB, "crate归档大小超过64MiB预算")
            need(digest(archive) == pin, "真实crate归档与Cargo.lock锁指纹不匹配")
            # registry src不保证存在vendor的.cargo-checksum.json；以锁定.crate为唯一内容基准。
            # 不解压/不执行归档；每个文件流式SHA对照，不接受链接、穿越、重复项或未知增补源码。
            files, directories, members_seen = {}, set(), set()
            package_bytes = 0
            with archive.open("rb") as raw, gzip.GzipFile(fileobj=raw, mode="rb") as zipped:
                with tarfile.open(fileobj=BoundedTarBytes(zipped), mode="r|") as tar:
                    for member in tar:
                        budget()
                        need(len(members_seen) < 20_000, "crate成员超过20000项预算")
                        pure = PurePosixPath(member.name)
                        parts = pure.parts
                        need(bool(parts) and not pure.is_absolute() and ".." not in parts
                             and "\\" not in member.name and ":" not in member.name
                             and all(ord(c) >= 32 and ord(c) != 127 for c in member.name)
                             and parts[0] == src.name, f"不安全crate成员路径：{member.name!r}")
                        need(member.name == pure.as_posix() or member.isdir() and member.name == pure.as_posix() + "/",
                             "归档路径存在非规范别名")
                        need(pure.as_posix() not in members_seen, "归档存在重复/类型冲突成员")
                        members_seen.add(pure.as_posix())
                        need(member.isdir() or member.isfile(), "crate含符号链接/硬链接/设备等不安全类型")
                        need(not member.sparse, "crate稀疏成员不支持，Fail而非跳过")
                        relative = PurePosixPath(*parts[1:]).as_posix()
                        need(relative != "." or member.isdir(), "crate根成员不是目录")
                        if member.isdir():
                            if relative != ".":
                                directories.add(relative)
                            continue
                        need(relative not in (".cargo-ok", ".cargo-checksum.json"), "归档含Cargo自生标记，拒绝元数据/源码歧义")
                        need(0 <= member.size <= 64 * MIB, "crate单文件超过64MiB预算")
                        package_bytes += member.size
                        closure_bytes += member.size
                        need(package_bytes <= 96 * MIB and closure_bytes <= 512 * MIB, "归档展开内容超过96MiB/包或512MiB/闭包预算")
                        file = src.joinpath(*parts[1:])
                        info = regular(file, src)
                        need(info.st_size == member.size, f"依赖文件大小与锁定归档不符：{key[0]}/{relative}")
                        body = tar.extractfile(member)
                        need(body is not None, "无法读取crate常规文件")
                        source_hash, actual_hash = hashlib.sha256(), hashlib.sha256()
                        remaining = member.size
                        with body, file.open("rb") as actual:
                            while remaining:
                                budget()
                                chunk = body.read(min(65536, remaining))
                                need(bool(chunk), "归档文件截断")
                                source_hash.update(chunk)
                                actual_hash.update(actual.read(len(chunk)))
                                remaining -= len(chunk)
                            need(not actual.read(1), "实际依赖文件在校验中增长")
                        need(source_hash.digest() == actual_hash.digest(), f"依赖文件SHA与锁定归档不符：{key[0]}/{relative}")
                        files[relative] = source_hash.hexdigest()
            need("Cargo.toml" in files and files, "crate未覆盖实际构建manifest")
            for relative in tuple(files) + tuple(directories):
                parent = PurePosixPath(relative).parent
                while parent.as_posix() != ".":
                    need(parent.as_posix() not in files, "归档文件/目录祖先冲突")
                    directories.add(parent.as_posix())
                    parent = parent.parent
            actual_files, actual_directories = set(), set()
            pending = [src]
            entries = 0
            while pending:
                budget()
                directory = pending.pop()
                with os.scandir(directory) as children:
                    for entry in children:
                        budget()
                        entries += 1
                        need(entries <= 20_000, "实际依赖目录超过20000项预算")
                        path = Path(entry.path)
                        canonical(path, src)
                        mode = entry.stat(follow_symlinks=False).st_mode
                        relative = path.relative_to(src).as_posix()
                        if stat.S_ISDIR(mode):
                            actual_directories.add(relative)
                            pending.append(path)
                        else:
                            need(stat.S_ISREG(mode), f"实际依赖含链接/非常规文件：{path}")
                            actual_files.add(relative)
            extras = actual_files - set(files)
            need(set(files) <= actual_files and actual_directories == directories
                 and extras <= {".cargo-ok", ".cargo-checksum.json"}, "实际依赖有未被锁定归档覆盖的文件/目录")
            for extra in sorted(extras):
                path = src / extra
                need(regular(path, src).st_size <= MIB, "Cargo自生标记超过1MiB上限")
                content = read_json(path)
                if extra == ".cargo-ok":
                    need(content == {"v": 1}, "Cargo完成标记内容非已知格式")
                else:
                    # 可选vendor元数据出现时也必须真实一致，不能让错误元数据成为旁路。
                    need(content.get("package") == pin and content.get("files") == files, "可选checksum元数据与归档不一致")
            observed.append({"name": key[0], "version": key[1], "manifestSha256": digest(manifest),
                "archiveSha256": pin, "archiveFilesCompared": len(files), "archiveBytesCompared": package_bytes,
                "generatedMetadataFiles": sorted(extras), "checksumJsonRequired": False})
        self.metrics["registryClosureIntegrityReadOnly"] = {"packages": observed,
            "filesCompared": sum(p["archiveFilesCompared"] for p in observed), "bytesCompared": closure_bytes,
            "meaning": "原始官方锁定crate SHA、归档逐文件与实际构建源码全覆盖校验；不依赖vendor元数据存在，不是B5审计或动态指标"}

    def validate_contract(self, d: dict, events: list, command: dict):
        need(d["item"] == ITEM and d["scope"] == "full-strong" and d["diagnostic_ok"] is None, "不是本项真实最强模式")
        need(d["platform"] == platform.system().lower() and d["arch"] == platform.machine(), "原型平台与实机不一致")
        need(d["runtime"] == "tokio 4 workers" and d["cycle_bytes"] == GIB and d["strong_min_seconds"] == 30, "负载/运行时契约不符")
        elapsed = number(d["elapsed_seconds"], "elapsed_seconds", positive=True)
        self.metrics["elapsedSeconds"] = elapsed
        need(elapsed >= 31 and elapsed <= command["durationSeconds"], "固定31秒真实工作未达到或比独立墙钟更长")
        need(d["transport"] == "loopback TCP + rustls TLS1.3 RFC7250 RPK + yamux", "非RPK/yamux真实传输")
        need(len(d["files"]) == 2 and [f["id"] for f in d["files"]] == [0, 1]
             and len(d["small_streams"]) == 2, "不是两条文件和两条控制/聊天流")
        names = [r.get("event") for r in events[:-1]]
        need(names == ["negative_tls", "negative_tls", "positive_tls"] + ["activity"] * len(d["activity"]) + ["shutdown"], "JSONL事件缺失/乱序/额外记录")
        need(events[3:-2] == d["activity"], "逐秒原始事件与最后结果不一致")

    def validate_versions(self, d: dict, metadata: dict | None, build: dict):
        need(isinstance(metadata, dict), "缺少本次真实cargo metadata，版本不能只信原型常量")
        packages = metadata["packages"]
        built = {r["package_id"] for r in json_lines(Path(build["stdoutPath"])) if r.get("reason") == "compiler-artifact"}
        locked = tomllib.loads((self.root / PROTOTYPE / "Cargo.lock").read_text())["package"]
        by_name = {p["name"]: p for p in packages if p["id"] in built}
        expected = {"rustls": "0.23.46", "yamux": "0.13.10", "tokio": "1.54.1",
                    "tokio-rustls": "0.26.6", "tokio-util": "0.7.20", "ring": "0.17.14"}
        observed = {}
        for name, version in expected.items():
            p = by_name[name]
            need(p["version"] == version and p["source"] == "registry+https://github.com/rust-lang/crates.io-index", f"实际构建依赖不是锁定官方{name} {version}")
            need(any(x["name"] == name and x["version"] == version and x.get("checksum") for x in locked), f"锁文件缺{name}")
            need(d["versions"][name.replace("-", "_")] == version, f"运行时版本标签与本次构建{name}不一致")
            observed[name] = {"version": version, "packageId": p["id"]}
        declaration = read_json(self.root / PROTOTYPE / "DEPENDENCIES.json")
        need(declaration["lockSha256"] == digest(self.root / PROTOTYPE / "Cargo.lock"), "依赖登记锁指纹不一致")
        self.metrics["actualBuiltVersions"] = observed

    def validate_tls(self, d: dict, events: list):
        tls = d["tls"]
        need(events[2] == tls and tls["protocol"] == "Some(TLSv1_3)", "真实正向TLS事件不匹配或非TLS1.3")
        need("TLS13_" in tls["cipher_suite"] and tls["alpn"] == "p0-m1-yamux", "TLS密码套件/ALPN不符")
        need(tls["resolvers_only_raw_public_keys"] is True and tls["verifiers_require_raw_public_keys"] is True
             and tls["x509_used"] is False and tls["peer_spki_bytes"] == 44, "RPK-only证据缺失")
        hello = tls["client_hello_wire"]
        need(hello["client_certificate_type_extension_19"] == [1, 2]
             and hello["server_certificate_type_extension_20"] == [1, 2]
             and hello["list_length"] == 1 and hello["offered_type"] == 2
             and hello["offered_name"] == "RawPublicKey", "真实ClientHello未双向仅协商RawPublicKey")
        keys = [bytes.fromhex(tls[name]) for name in ("client_peer_spki_hex", "server_peer_spki_hex")]
        need(all(len(k) == 44 and k.startswith(bytes.fromhex("302a300506032b6570032100")) for k in keys)
             and keys[0] != keys[1], "没有两个不同的实际Ed25519 SPKI")
        for side in ("client_verifier", "server_verifier"):
            need(tls[side] == {"pin_verified": 1, "ed25519_signature_verified": 1, "pin_rejected": 0}, f"{side}未真正验pin及CertificateVerify")
        negatives = tls["negative_connections"]
        need(negatives == events[:2] and [n["case"] for n in negatives] == ["wrong_server_pin", "wrong_client_pin"], "两条真实错pin负向连接缺失")
        for n in negatives:
            need(n["server"]["application_bytes_received"] == 0 and n["server"]["local_handshake"] == "rejected", "错pin进入应用层或接收方握手未拒绝")
            need(n["tls_early_data_enabled"] is False and n["resumption_enabled"] is False, "负向连接启用了early data/resumption")
            verifier = n["client_verifier"] if n["case"] == "wrong_server_pin" else n["server_verifier"]
            rejector = n["client"] if n["case"] == "wrong_server_pin" else n["server"]
            need(verifier == {"pin_verified": 0, "ed25519_signature_verified": 0, "pin_rejected": 1}
                 and rejector["local_handshake"] == "rejected" and "RPK_PIN_MISMATCH" in rejector["error"], "错固定公钥没有在验证方握手期拒绝")
        need(negatives[0]["client"]["attempted_application_bytes"] == 0, "错服务器pin客户端竟尝试应用数据")
        # TLS1.3客户端本地complete不等于服务端授权，不能伪称双方都先拒绝。
        need(negatives[1]["client"]["local_handshake"] == "complete"
             and negatives[1]["client"]["attempted_application_bytes"] == 31, "错客户端pin分支没有保留真实marker尝试证据")
        self.metrics["tls"] = tls

    def validate_file(self, d: dict, index: int, command: dict):
        f = d["files"][index]
        elapsed = number(d["elapsed_seconds"], "elapsed", positive=True)
        need(f["cycle_bytes"] == GIB and f["id"] == index, "文件不是独立1GiB循环")
        summary = {"id": index}
        self.metrics.setdefault("files", []).append(summary)
        for side in ("sender", "receiver"):
            v = f[side]
            count = number(v["bytes"], f"{side}.bytes", integer=True, positive=True)
            first = number(v["first_progress_ns"], "first_progress_ns", integer=True, positive=True)
            last = number(v["last_progress_ns"], "last_progress_ns", integer=True, positive=True)
            span = (last - first) / 1e9
            rate = count / MIB / elapsed
            summary[side] = {"bytes": count, "wallMiBpsRecomputed": rate, "activeSecondsRecomputed": span,
                             "completedCycles": len(v["completed_cycles"]), "cycleMeasurements": []}
            need(last > first, "首末进度时刻无效")
            close_number(v["active_span_seconds"], span, "active_span_seconds")
            close_number(v["wall_mib_s"], rate, "wall_mib_s")
            close_number(v["active_mib_s"], count / MIB / span, "active_mib_s")
            need(count >= GIB and span >= 30 and span <= command["durationSeconds"], "没有各至少1GiB/30秒真实进度")
            gap = number(v["max_progress_gap_ms"], "max_progress_gap_ms")
            need(gap < 500, f"{side}真实进度间隔达到500ms：{gap}")
            cycles = v["completed_cycles"]
            need(isinstance(cycles, list) and cycles, "未完成任何实际收验/确认的1GiB周期")
            cumulative_key = "cumulative_acknowledged_bytes" if side == "sender" else "cumulative_verified_bytes"
            for i, cycle in enumerate(cycles, 1):
                duration = number(cycle["elapsed_seconds"], "cycle.elapsed_seconds", positive=True)
                need(cycle["bytes"] == GIB and cycle[cumulative_key] == i * GIB, "周期字节/累计确认跳变")
                calculated = GIB / MIB / duration
                close_number(cycle["mib_s"], calculated, "cycle.mib_s", relative=1e-4)
                summary[side]["cycleMeasurements"].append({"bytes": GIB, "seconds": duration, "MiBpsRecomputed": calculated})
            need(0 <= count - len(cycles) * GIB <= GIB, "累计字节与完整周期及单个未完成周期不一致")
            if side == "receiver":
                need(rate >= 100, f"文件{index}接收端实际墙钟吞吐不足100MiB/s：{rate}")
        sent, received = f["sender"], f["receiver"]
        need(sent["bytes"] >= received["bytes"], "接收字节多于实际发送")
        need(len(sent["completed_cycles"]) <= len(received["completed_cycles"]) <= len(sent["completed_cycles"]) + 1,
             "接收验完与发送确认周期计数不一致")
        # cancel可恰在最后一次stats.add与周期记录之间；完整周期仍至少有一个，
        # 仅允许最后一个已收满但尚未入账的尾周期，不把该尾周期当通过依据。
        need(0 <= received["bytes"] // GIB - len(received["completed_cycles"]) <= 1, "接收端缺少不止一个完整周期记录")

    def validate_rtt(self, d: dict, index: int, command: dict):
        r = d["small_streams"][index]
        need(r["frame_bytes"] == 64 and r["period_ms"] == 20 and r["quantile"] == "nearest-rank", "小帧大小/频率/分位定义错误")
        sent = number(r["sent_frames"], "sent_frames", integer=True)
        echoed = number(r["server_echoed_frames"], "server_echoed_frames", integer=True)
        received = number(r["received_frames"], "received_frames", integer=True)
        samples = r["samples"]
        need(len(samples) == received and received >= 1500 and sent >= 1500, "样本/实际发送不足30秒每20ms负载")
        times, rtts = [], []
        for i, sample in enumerate(samples):
            need(type(sample["sequence"]) is int and sample["sequence"] == i, "小帧序号丢失/乱序/重复")
            times.append(number(sample["sent_ns"], "sample.sent_ns", integer=True, positive=True))
            rtts.append(number(sample["rtt_ns"], "sample.rtt_ns", integer=True))
        gaps = [b - a for a, b in zip(times, times[1:])]
        need(all(g > 0 for g in gaps), "小帧发送时间不单调")
        need(all((t + rtt) / 1e9 <= command["durationSeconds"] for t, rtt in zip(times, rtts)), "RTT样本时间超出独立实测进程墙钟")
        calculated = sorted(rtts)[math.ceil(len(rtts) * 0.95) - 1] / 1e6
        span = (times[-1] - times[0]) / 1e9
        self.metrics.setdefault("smallStreams", []).append({"id": index + 2, "sentFrames": sent,
            "echoedFrames": echoed, "receivedFrames": received, "allSamplesUsed": len(rtts),
            "p95RttMsRecomputed": calculated, "sendSpanSeconds": span,
            "largestObservedSampleSendGapMs": max(gaps) / 1e6})
        close_number(r["p95_rtt_ms"], calculated, "p95_rtt_ms")
        need(calculated < 50, f"小帧{index}真实P95达到50ms：{calculated}")
        need(span >= 30 and r["missed_send_slots"] == 0, "小帧没有持续30秒或跳过20ms槽")
        expected = d["elapsed_seconds"] * 1e9 / PERIOD_NS
        need(abs(sent - expected) <= 2, "实际发送计数偏离20ms定时频率（仅允许边界两帧）")
        # cancel可能截断最后一个flush的记账；只容许一个在途尾帧，不放过持续丢帧。
        need(abs(sent - received) <= 1 and abs(echoed - received) <= 1, "发送/回显/收取存在多于一个尾帧的不一致")
        max_gap = number(r["max_send_gap_ms"], "max_send_gap_ms")
        need(max_gap + 1e-8 >= max(gaps) / 1e6 and max_gap < 40, "实际发送出现被计数掩盖的20ms跳槽")
        need(number(r["max_schedule_lateness_ms"], "max_schedule_lateness_ms") < 20, "实际调度迟到达到一个20ms槽")

    def validate_activity(self, d: dict):
        activity = d["activity"]
        need(len(activity) >= 31, "没有固定31秒逐秒真实进度")
        previous, previous_time = [0, 0], 0.0
        rates = []
        for sample in activity:
            t = number(sample["elapsed_seconds"], "activity.elapsed_seconds", positive=True)
            dt = t - previous_time
            need(0 < dt < 1.5 and sample["event"] == "activity", "逐秒进度不连续/乱序")
            counts, delta = sample["received_bytes"], sample["delta_received_bytes"]
            need(len(counts) == len(delta) == 2, "逐秒事件未覆盖两个文件流")
            for i in range(2):
                number(counts[i], "activity.bytes", integer=True)
                number(delta[i], "activity.delta", integer=True, positive=True)
                need(counts[i] - previous[i] == delta[i], "活动增量与累计字节不相等")
                need(counts[i] <= d["files"][i]["receiver"]["bytes"], "逐秒字节多于最终实收")
            rates.append({"elapsedSeconds": t, "intervalSeconds": dt,
                          "bytes": delta, "perFileMiBpsRecomputed": [n / MIB / dt for n in delta]})
            previous, previous_time = counts, t
        need(previous_time >= 31 and d["elapsed_seconds"] - previous_time < 0.5, "末尾有空等凑时长/缺进度")
        starts = [f["receiver"]["first_progress_ns"] for f in d["files"]]
        ends = [f["receiver"]["last_progress_ns"] for f in d["files"]]
        file_overlap = (min(ends) - max(starts)) / 1e9
        for r in d["small_streams"]:
            starts.append(r["samples"][0]["sent_ns"])
            ends.append(r["samples"][-1]["sent_ns"])
        all_overlap = (min(ends) - max(starts)) / 1e9
        self.metrics["activity"] = {"fileOverlapSecondsRecomputed": file_overlap,
            "allFourStreamsOverlapSecondsRecomputed": all_overlap, "perSecondProgress": rates}
        need(file_overlap >= 30 and all_overlap >= 30, "四条流实际共同活动不足30秒，不能空等或串行凑满")
        close_number(d["criteria"]["simultaneous_file_activity_seconds"], file_overlap, "file_activity_overlap")

    def validate_shutdown(self, d: dict, events: list):
        s = d["shutdown"]
        self.metrics["shutdown"] = s
        need(events[-2] == s and s["event"] == "shutdown", "原始关闭事件与最终结果不一致")
        wait = number(s["task_tracker_wait_ms"], "task_tracker_wait_ms")
        joined = number(s["cancel_to_all_join_ms"], "cancel_to_all_join_ms")
        need(wait <= 500 and joined <= 500 and joined >= wait and s["within_500ms"] is True, "CancellationToken后wait/全部join超过500ms或时序错误")
        for key in ("active_tasks_at_cancel", "expected_tasks", "registered_tasks", "joined_tasks"):
            need(type(s[key]) is int and s[key] == 10, f"{key}不是10个真实跟踪任务")
        for key in ("tracker_remaining", "orphan_tasks", "forced_aborts"):
            need(type(s[key]) is int and s[key] == 0, f"{key}非0；不能以abort/drop充当join")
        need(s["errors"] == [] and s["connection_shutdown"] == ["ok", "ok"], "任务或确定性连接关闭出错")
        expected = {"yamux-client-driver", "yamux-server-driver", "file-0-sender", "file-1-sender",
            "file-0-receiver", "file-1-receiver", "small-2-client", "small-3-client", "small-2-echo", "small-3-echo"}
        need(len(s["tasks"]) == 10 and {t["name"] for t in s["tasks"]} == expected, "没有逐个join全部唯一任务")
        for task in s["tasks"]:
            need(task["result"]["termination"] in ("cancelled", "cancelled_io")
                 and task["result"]["half_frame_policy"] == "connection_shutdown_discard_never_resume", "取消后复用半帧/任务提前结束或缺确定性拆除")

    def validate_author(self, d: dict):
        need(d["state"] == "Pass", "原型真实最强自检报告Fail；不得只看wrapper退出")
        criteria = d["criteria"]
        for name in ("tls_and_negative_pins", "two_1gib_sustained_files_each_at_least_100mib_s",
                     "continuous_activity_at_least_30s", "both_20ms_small_streams_p95_lt_50ms",
                     "all_tasks_joined_le_500ms_zero_orphans", "all"):
            need(criteria[name] is True, f"原型强自检{name}不通过")

    def finish(self, state: str) -> int:
        if self.metrics["failures"] or _STOP is not None:
            state = "Fail"  # 已观察的真实Fail优先，绝不被Blocked/缺平台覆盖。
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


def main() -> int:
    check = None
    old_handlers = {}
    state = "Fail"
    try:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--root", required=True)
        parser.add_argument("--output-dir", required=True)
        args = parser.parse_args()
        root = Path(args.root)
        need(root == ROOT and root.resolve(strict=True) == ROOT and (root / ".git").is_dir(), "只允许授权新仓绝对root")
        output = canonical(Path(args.output_dir), root / "docs/phase0/results")
        need(output.is_dir(), "--output-dir必须是results内已存在的真实目录")
        os.umask(0o077)
        check = Check(root, output)
        for signum in (signal.SIGTERM, signal.SIGINT):
            old_handlers[signum] = signal.signal(signum, on_signal)
        check.execute()
        state = "Pass"
    except Blocked as error:
        if check is not None:
            check.metrics["blockedReason"] = str(error)
            check.not_covered.append("本次未完成部分见blockedReason与真实命令收据；未签收M1")
        state = "Blocked"
    except BaseException as error:
        if check is not None:
            check.metrics["failures"].append({"name": "check-exception", "error": f"{type(error).__name__}: {error}"})
            check.stderr = traceback.format_exc().encode()
            check.not_covered.append("发生异常后不启动更多负载；已执行命令的完整原始日志保持不变，未完成指标不能视为通过")
        state = "Fail"
    try:
        if check is not None:
            return check.finish(state)
        fallback = {"item": ITEM, "state": "Fail", "platform": PLATFORM, "metrics": {"error": "调用参数/输出目录错误；未启动任何子命令"},
                    "evidencePaths": [], "notCovered": ["无法创建合法本项results收据，所有动态验收NotRun"]}
        print(json.dumps(fallback, ensure_ascii=False, separators=(",", ":")))
        return 20
    except BaseException as error:
        # 磁盘/管道故障也绝不返回未知exit1；保留已落的原始收据，不覆盖部分文件。
        failed = {"item": ITEM, "state": "Fail", "platform": PLATFORM,
                  "metrics": {"finalizationError": f"{type(error).__name__}: {error}"},
                  "evidencePaths": [str(check.run)] if check is not None else [],
                  "notCovered": ["最终result/exit/stdout落盘不完整；不能签收"]}
        data = (json.dumps(failed, ensure_ascii=False, separators=(",", ":")) + "\n").encode()
        if check is not None:
            try:
                write_json(check.run / "finalization-error.json", failed)
            except BaseException:
                pass
        try:
            os.write(1, data)
        except BaseException:
            pass
        return 20
    finally:
        for signum, handler in old_handlers.items():
            signal.signal(signum, handler)


if __name__ == "__main__":
    raise SystemExit(main())
