#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""允许列表环境与可追溯工具/Cargo 配置；不读取或执行宿主用户配置。"""

from __future__ import annotations

from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import tomllib

ROOT = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next")
TOOLS = ROOT / "docs/phase0/workspace/tools"
SESSION_KEYS = ("DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP",
                "XDG_SESSION_DESKTOP", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS",
                "XAUTHORITY", "QT_IM_MODULE", "GTK_IM_MODULE", "XMODIFIERS")
PROXY_KEYS = ("http_proxy", "https_proxy", "all_proxy", "no_proxy",
              "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY")
DIRECTORIES = {
    "HOME": "home", "CARGO_HOME": "cargo-home", "RUSTUP_HOME": "rustup-home",
    "CARGO_TARGET_DIR": "cargo-target", "npm_config_cache": "npm-cache", "TMPDIR": "tmp",
    "XDG_CACHE_HOME": "xdg-cache", "XDG_CONFIG_HOME": "xdg-config", "XDG_DATA_HOME": "xdg-data",
    "NODE_COMPILE_CACHE": "node-compile-cache",
}
FIXED = {"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "TZ": "UTC",
         "CARGO_BUILD_JOBS": "1", "RUSTUP_NO_UPDATE_CHECK": "1", "DO_NOT_TRACK": "1",
         "npm_config_audit": "false", "npm_config_fund": "false",
         "npm_config_update_notifier": "false", "npm_config_registry": "https://registry.npmjs.org/",
         "npm_config_userconfig": str(ROOT / "target/phase0/npm-config/user.npmrc"),
         "npm_config_globalconfig": str(ROOT / "target/phase0/npm-config/global.npmrc"),
         "PYTHONDONTWRITEBYTECODE": "1", "PYTHONNOUSERSITE": "1",
         "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null"}
OPTIONAL_KEYS = {"LC_CTYPE", "CARGO_NET_OFFLINE", "PYTHONUNBUFFERED"}
PATH_END = ("/usr/bin", "/bin", "/usr/sbin", "/sbin")
CARGO_CONFIG = {"build": {"target-dir": "../../../target/phase0/cargo-target", "jobs": 1},
                "term": {"color": "never"}}


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def config() -> dict:
    return json.loads((TOOLS / "tool-paths.json").read_text())


def private_directory(root: Path, name: str) -> Path:
    path = root / "target/phase0" / name
    if path.resolve() != path:
        raise ValueError(f"隔离目录不得含符号链接：{path}")
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    info = path.stat()
    if info.st_uid != os.getuid() or not stat.S_ISDIR(info.st_mode):
        raise ValueError(f"隔离目录须是本用户拥有的目录：{path}")
    if info.st_mode & 0o077:
        # 只收紧本仓自有目录；不 chmod 用户原始缓存、系统路径或符号链接。
        path.chmod(0o700)
    return path


def npm_configuration(root: Path) -> dict:
    """npm 两层配置必须是不同的自有空文件；既有异常对象只拒绝，不覆写。"""
    if root != ROOT:
        raise ValueError("只允许新仓")
    directory = root / "target/phase0/npm-config"
    for parent in (root, root / "target", root / "target/phase0"):
        info = parent.lstat()
        if (parent.resolve() != parent or not stat.S_ISDIR(info.st_mode)
                or info.st_uid != os.getuid()):
            raise ValueError(f"npm 配置父目录来源不符：{parent}")
    try:
        directory.mkdir(mode=0o700)
    except FileExistsError:
        pass
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
    with ExitStack() as stack:
        directory_fd = os.open(directory, flags | os.O_DIRECTORY)
        stack.callback(os.close, directory_fd)
        info = os.fstat(directory_fd)
        if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
            raise ValueError(f"npm 配置目录须为自有0700目录：{directory}")
        observed = {}
        identities = set()
        for key in ("npm_config_userconfig", "npm_config_globalconfig"):
            path = Path(FIXED[key])
            if path.parent != directory:
                raise ValueError(f"npm 配置路径不在固定隔离目录：{path}")
            try:
                fd = os.open(path.name, flags | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=directory_fd)
            except FileExistsError:
                fd = os.open(path.name, flags, dir_fd=directory_fd)
            with os.fdopen(fd, "rb") as stream:
                info = os.fstat(stream.fileno())
                if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid()
                        or stat.S_IMODE(info.st_mode) != 0o600 or info.st_nlink != 1
                        or info.st_size != 0 or stream.read(1)):
                    raise ValueError(f"npm 配置须为自有独占0600空常规文件：{path}")
                named = os.stat(path.name, dir_fd=directory_fd, follow_symlinks=False)
                identity = (info.st_dev, info.st_ino)
                if identity != (named.st_dev, named.st_ino) or path.resolve() != path:
                    raise ValueError(f"npm 配置路径身份变化：{path}")
                if identity in identities:
                    raise ValueError("npm user/global 配置不得共享inode")
                identities.add(identity)
                observed[key] = {"path": str(path), "device": info.st_dev, "inode": info.st_ino,
                                 "uid": info.st_uid, "mode": "0600", "bytes": 0}
        named = directory.lstat()
        info = os.fstat(directory_fd)
        if (directory.resolve() != directory or not stat.S_ISDIR(named.st_mode)
                or (named.st_dev, named.st_ino) != (info.st_dev, info.st_ino)):
            raise ValueError(f"npm 配置目录身份变化：{directory}")
    return observed


def tool_inventory(root: Path) -> dict:
    conf = config()
    pins = json.loads((TOOLS / "tool-pins.json").read_text())
    observed = {}
    for name in ("rustc", "cargo", "rustdoc", "node", "npm", "python", "typescript"):
        path = Path(conf[name] if name != "rustdoc" else str(Path(conf["rustc"]).with_name("rustdoc")))
        record = pins["tools"][name]
        resolved = path.resolve(strict=True)
        if str(path) != record["path"] or str(resolved) != record["resolvedPath"]:
            raise ValueError(f"登记工具来源变化，需复核：{name}")
        if digest(resolved) != record["sha256"]:
            raise ValueError(f"登记工具指纹变化，需复核：{name}")
        if not resolved.is_file() or not os.access(resolved, os.X_OK):
            raise ValueError(f"登记工具不可执行：{name}")
        observed[name] = record
    lock = root / "target/phase0/tool-installs/typescript/package-lock.json"
    if digest(lock) != pins["typescriptLockSha256"]:
        raise ValueError("隔离 TypeScript 来源锁变化，需复核")
    return {"tools": observed, "typescriptLock": str(lock),
            "typescriptLockSha256": pins["typescriptLockSha256"],
            "pinsSha256": digest(TOOLS / "tool-pins.json")}


def cargo_inventory(root: Path, cwd: Path) -> dict:
    """Cargo 向上搜索的每个配置只允许唯一已冻结 workspace 配置。"""
    approved = root / "docs/phase0/workspace/.cargo/config.toml"
    candidates = {parent / ".cargo" / name for parent in (cwd, *cwd.parents)
                  for name in ("config", "config.toml")}
    candidates.update(root / "target/phase0/cargo-home" / name for name in ("config", "config.toml"))
    observed = []
    for path in sorted(candidates):
        if not path.exists() and not path.is_symlink():
            continue
        if path != approved or path.is_symlink():
            # 仓外配置不读正文，存在即拒绝；不能无声继承用户镜像、wrapper 等。
            raise ValueError(f"发现未批准的祖先/CARGO_HOME 配置（未读取）：{path}")
        data = path.read_bytes()
        if tomllib.loads(data.decode()) != CARGO_CONFIG:
            raise ValueError("workspace Cargo 配置不在允许的精确结构内")
        observed.append({"path": str(path), "sha256": hashlib.sha256(data).hexdigest()})
    home = root / "target/phase0/home"
    for path in (home / ".cargo", home / ".npmrc", home / ".gitconfig"):
        if path.exists() or path.is_symlink():
            raise ValueError(f"隔离 HOME 必须无宿主配置：{path}")
    return {"cwdSearch": str(cwd), "configs": observed,
            "cratesIoIndex": "https://index.crates.io/", "sourceReplacement": "none",
            "existingUserCache": "not mounted; never writable or automatically copied"}


def isolated_environment(root: Path) -> dict[str, str]:
    if root != ROOT:
        raise ValueError("只允许新仓")
    conf = config()
    environment = {key: os.environ[key] for key in (*SESSION_KEYS, *PROXY_KEYS) if key in os.environ}
    # 代理按原值传递但永不落日志；不改代理、证书或网络。其它宿主变量一概不继承。
    environment.update({key: str(private_directory(root, name)) for key, name in DIRECTORIES.items()})
    private_directory(root, "tools/bin")
    npm_configuration(root)
    environment.update(FIXED)
    environment.update({
        "PATH": os.pathsep.join((str(root / "target/phase0/tools/bin"),
                                 str(Path(conf["rustc"]).parent),
                                 str(root / "target/phase0/tool-installs/typescript/node_modules/.bin"),
                                 str(Path(conf["node"]).parent), *PATH_END)),
        "RUSTC": conf["rustc"], "RUSTDOC": str(Path(conf["rustc"]).with_name("rustdoc")),
    })
    return environment


def validate_environment(root: Path, cwd: Path, environment: dict[str, str]) -> dict:
    expected = isolated_environment(root)
    allowed = set(expected) | set(SESSION_KEYS) | set(PROXY_KEYS) | OPTIONAL_KEYS
    unexpected = sorted(set(environment) - allowed)
    if unexpected:
        raise ValueError(f"拒绝未批准的环境变量名（不记录值）：{unexpected}")
    for key in (*DIRECTORIES, *FIXED, "PATH", "RUSTC", "RUSTDOC"):
        if environment.get(key) != expected[key]:
            # 接受旧接口为独立构建设置 target，但只可落在本仓隔离树。
            if key == "CARGO_TARGET_DIR" and key in environment:
                path = Path(environment[key])
                if path.is_absolute() and path.resolve().is_relative_to(root / "target/phase0"):
                    continue
            raise ValueError(f"隔离环境固定项变化：{key}")
    for key in ("CARGO_NET_OFFLINE", "PYTHONUNBUFFERED"):
        if key in environment and environment[key] not in ("true", "false", "0", "1"):
            raise ValueError(f"未批准的布尔设置：{key}")
    if "LC_CTYPE" in environment and environment["LC_CTYPE"] not in ("C.UTF-8", "C.utf8"):
        raise ValueError("LC_CTYPE 不在允许列表")
    for key in PROXY_KEYS:
        if environment.get(key) != os.environ.get(key):
            raise ValueError("公共运行器不得新增或修改代理设置")
    for key in SESSION_KEYS:
        value = environment.get(key, "")
        if any(character in value for character in ("\n", "\r", "\0")):
            raise ValueError(f"会话变量含控制字符：{key}")
    return {"policy": "explicit-allowlist-v2", "cargo": cargo_inventory(root, cwd),
            "toolSources": tool_inventory(root),
            "publicSources": {str(path): digest(path) for path in sorted(TOOLS.glob("*.py"))},
            "proxyVariableNamesOnly": [key for key in PROXY_KEYS if key in environment]}


def credential_values(environment: dict[str, str]) -> tuple[str, ...]:
    """只在内存取出代理凭据用于跨块输出脱敏，绝不写入来源收据。"""
    from urllib.parse import unquote, urlsplit
    values = set()
    for key in PROXY_KEYS:
        text = environment.get(key, "")
        if not text or key.lower() == "no_proxy":
            continue
        values.add(text)
        try:
            parsed = urlsplit(text)
            if parsed.username or parsed.password:
                for value in (parsed.username, parsed.password):
                    if value:
                        values.update((value, unquote(value)))
        except ValueError:
            pass
    return tuple(sorted(values, key=len, reverse=True))


def validate_argv(argv: list[str]) -> None:
    executable = Path(argv[0])
    if not executable.is_absolute():
        raise ValueError("原始命令必须使用绝对可追溯工具/产物路径")
    name = executable.name
    if name == "cargo" or name.startswith("cargo-"):
        if str(executable) != config()["cargo"] and name == "cargo":
            raise ValueError("Cargo 只能使用登记的绝对位置")
        if any(value == "--config" or value.startswith("--config=")
               or value == "--registry" or value.startswith("--registry=")
               or value in ("-Z", "--env") for value in argv[1:]):
            raise ValueError("禁止调用方覆盖 Cargo 配置、源或环境")
    if re.search(r"(?:https?|socks\d*)://[^/\s]*@", " ".join(argv), re.IGNORECASE):
        raise ValueError("含凭据的 URL 禁止进入原始 argv")
