// SPDX-License-Identifier: MIT OR Apache-2.0
//! 宿主环境探测与隔离路径解析（零业务裁决逻辑、零公网访问）。

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;

/// 局域网候选地址档位（`01` 附录 A.4 四档排序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LanCandidateKind {
    /// 默认路由物理网卡私网/ULA 地址（首选置顶）。
    Recommended,
    /// 其余物理网卡私网/ULA 地址。
    Secondary,
    /// 虚拟网卡（Docker / WSL / VMware / VirtualBox 等）地址（降权折叠）。
    Virtual,
    /// 链路本地地址（`169.254.0.0/16` / `fe80::/10`，降权折叠）。
    LinkLocal,
}

/// 局域网候选地址条目（对齐 `apps/web-ui/shared/schemas.ts::lanCandidateSchema`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LanCandidateDto {
    /// IP 字面量（不含端口，不含公网 / `100.64.0.0/10` / `198.18.0.0/15` / 回环）。
    pub address: String,
    /// 所属网卡或适配器名称。
    pub interface_name: String,
    /// 四档优先级分类。
    pub kind: LanCandidateKind,
}

/// 桌面宿主环境快照（对齐 `apps/web-ui/shared/schemas.ts::hostEnvSchema`）。
#[derive(Debug, Clone, Serialize)]
pub struct HostEnvDto {
    /// 运行平台：`linux` | `windows` | `macos`。
    pub platform: &'static str,
    /// Linux 下是否禁用 WebKitGTK DMABUF 渲染器（默认 `true`）。
    pub dmabuf_disabled: bool,
    /// 宿主建议的默认材质档位（禁 DMABUF 时强制 `solid`）。
    pub default_material: &'static str,
    /// 系统托盘宿主是否可用。
    pub tray_available: bool,
    /// 当前接收目录（仅向桌面前端展示）。
    pub receive_dir: Option<String>,
    /// 兼容发布模式开关（默认关闭）。
    pub compat_publish_mode: bool,
    /// 本机设备显示名。
    pub device_name: String,
    /// 应用版本。
    pub app_version: &'static str,
    /// 经物理网卡四档排序的局域网候选地址列表（`DEC-024` / `01` 附录 A.4）。
    pub lan_candidates: Vec<LanCandidateDto>,
    /// 进程环境变量 `GY_DISABLE_PORTAL=1/true` 是否强制禁用门户。
    pub portal_disabled_by_env: bool,
    /// 可选的开发覆盖端口（来自 `GY_PORTAL_PORT`，不落库不隐式启用）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portal_port_override: Option<u16>,
}

/// 平台标识符。
#[must_use]
pub const fn platform_name() -> &'static str {
    if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// 检测当前进程是否禁用了 DMABUF 渲染器。
#[must_use]
pub fn is_dmabuf_disabled() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    match std::env::var("WEBKIT_DISABLE_DMABUF_RENDERER") {
        Ok(val) => val != "0" && !val.is_empty(),
        Err(_) => true,
    }
}

/// 根据运行环境给出默认材质档位（Linux 禁 DMABUF 强制 `solid`）。
#[must_use]
pub fn default_material(dmabuf_disabled: bool) -> &'static str {
    if dmabuf_disabled {
        "solid"
    } else if cfg!(target_os = "macos") {
        "glass"
    } else {
        "balanced"
    }
}

/// 应用数据目录（支持 `GY_APP_DATA_DIR` 覆盖，便于隔离烟测）。
#[must_use]
pub fn resolve_app_data_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("GY_APP_DATA_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("gridyard")
}

/// 返回候选接收目录及其来源；仅显式环境覆盖优先于已保存偏好。
#[must_use]
pub fn resolve_receive_dir(app_data_dir: &std::path::Path) -> (PathBuf, bool) {
    if let Some(path) = std::env::var("GY_RECEIVE_DIR")
        .ok()
        .filter(|path| !path.trim().is_empty())
    {
        return (PathBuf::from(path), true);
    }
    let default_dir = dirs::download_dir()
        .map(|d| d.join("GridYard"))
        .unwrap_or_else(|| app_data_dir.join("received"));
    (default_dir, false)
}

fn bounded_device_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    let end = name.floor_char_boundary(gridyard_storage::MAX_DEVICE_NAME_BYTES);
    Some(name[..end].to_owned())
}

/// 本机设备名及是否由环境显式指定（零网络查询，按 UTF-8 字节截断）。
#[must_use]
pub fn resolve_device_name() -> (String, bool) {
    let read = |key| {
        std::env::var(key)
            .ok()
            .and_then(|s| bounded_device_name(&s))
    };
    if let Some(name) = read("GY_DEVICE_NAME") {
        return (name, true);
    }
    let name = read("HOSTNAME")
        .or_else(|| read("COMPUTERNAME"))
        .unwrap_or_else(|| "GridYard-Desktop".to_owned());
    (name, false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RawInterfaceAddr {
    interface_name: String,
    ip: IpAddr,
    is_default_route: bool,
    is_virtual_iface: bool,
}

fn is_excluded_special_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
            let is_tun_bench = octets[0] == 198 && (octets[1] & 0xfe) == 18;
            is_cgnat
                || is_tun_bench
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4() {
                return is_excluded_special_ip(&IpAddr::V4(mapped));
            }
            v6.is_unspecified() || v6.is_multicast()
        }
    }
}

fn is_link_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 169 && octets[1] == 254
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4() {
                return is_link_local(&IpAddr::V4(mapped));
            }
            (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn is_docker_default_bridge(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 172 && octets[1] == 17
        }
        IpAddr::V6(_) => false,
    }
}

/// 仅接受回环、RFC1918 私网、IPv6 链路本地 (`fe80::/10`) 与 ULA (`fc00::/7`) 地址，
/// 严格排除公网、`100.64.0.0/10`（Tailscale/CGNAT）与 `198.18.0.0/15`（TUN 代理）。
fn is_allowed_lan_or_loopback(ip: &IpAddr) -> bool {
    if is_excluded_special_ip(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || is_link_local(ip),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4() {
                return is_allowed_lan_or_loopback(&IpAddr::V4(mapped));
            }
            let seg0 = v6.segments()[0];
            (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

fn is_virtual_interface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const PREFIXES: &[&str] = &[
        "lo",
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "utun",
        "awdl",
        "llw",
        "cni",
        "flannel",
        "calico",
        "podman",
        "kube",
        "gif",
        "stf",
        "anpi",
    ];
    if PREFIXES.iter().any(|prefix| lower.starts_with(prefix)) {
        return true;
    }
    lower.contains("hyper-v")
        || lower.contains("vethernet")
        || lower.contains("wsl")
        || lower.contains("vmware")
        || lower.contains("virtualbox")
        || lower.contains("bluetooth")
        || lower.contains("loopback")
}

fn classify_candidate(raw: &RawInterfaceAddr) -> Option<LanCandidateKind> {
    if !is_allowed_lan_or_loopback(&raw.ip) || raw.ip.is_loopback() {
        return None;
    }
    if is_link_local(&raw.ip) {
        return Some(LanCandidateKind::LinkLocal);
    }
    if raw.is_virtual_iface
        || is_virtual_interface_name(&raw.interface_name)
        || is_docker_default_bridge(&raw.ip)
    {
        return Some(LanCandidateKind::Virtual);
    }
    if raw.is_default_route {
        Some(LanCandidateKind::Recommended)
    } else {
        Some(LanCandidateKind::Secondary)
    }
}

fn sort_and_dedup_candidates(raw_items: Vec<RawInterfaceAddr>) -> Vec<LanCandidateDto> {
    let mut ranked: Vec<(LanCandidateKind, u8, String, IpAddr, String)> = Vec::new();
    for item in raw_items {
        let Some(kind) = classify_candidate(&item) else {
            continue;
        };
        let family_rank = u8::from(item.ip.is_ipv6());
        let addr_str = item.ip.to_string();
        ranked.push((kind, family_rank, item.interface_name, item.ip, addr_str));
    }
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.4.cmp(&b.4))
    });
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (kind, _family, interface_name, ip, address) in ranked {
        if !seen.contains(&ip) {
            seen.push(ip);
            out.push(LanCandidateDto {
                address,
                interface_name,
                kind,
            });
        }
    }
    out
}

fn push_unique_lan_addr(addrs: &mut Vec<IpAddr>, ip: IpAddr) {
    if is_allowed_lan_or_loopback(&ip) && !addrs.contains(&ip) {
        addrs.push(ip);
    }
}

fn parse_lan_addr_text(text: &str) -> Vec<IpAddr> {
    let mut addrs = Vec::new();
    for token in text.split_whitespace() {
        let token = token.trim_matches(|character: char| {
            matches!(
                character,
                ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\''
            )
        });
        let token = token.split('%').next().unwrap_or(token);
        if let Ok(ip) = token.parse::<IpAddr>() {
            push_unique_lan_addr(&mut addrs, ip);
        }
    }
    addrs
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_default_route_iface(route_text: &str) -> Option<String> {
    for line in route_text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if let Some(pos) = tokens.iter().position(|t| *t == "dev") {
            if let Some(iface) = tokens.get(pos + 1) {
                return Some((*iface).to_owned());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn parse_proc_net_route_default(text: &str) -> Option<String> {
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 && cols[1] == "00000000" {
            return Some(cols[0].to_owned());
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_ip_addr_output(
    text: &str,
    default_iface: Option<&str>,
    is_virtual: impl Fn(&str) -> bool,
) -> Vec<RawInterfaceAddr> {
    let mut out = Vec::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 4 {
            continue;
        }
        let iface = tokens[1].trim_end_matches(':');
        let family = tokens[2];
        if family != "inet" && family != "inet6" {
            continue;
        }
        let raw_ip = tokens[3].split('/').next().unwrap_or(tokens[3]);
        let raw_ip = raw_ip.split('%').next().unwrap_or(raw_ip);
        let Ok(ip) = raw_ip.parse::<IpAddr>() else {
            continue;
        };
        if !is_allowed_lan_or_loopback(&ip) || ip.is_loopback() {
            continue;
        }
        out.push(RawInterfaceAddr {
            interface_name: iface.to_owned(),
            ip,
            is_default_route: default_iface == Some(iface),
            is_virtual_iface: is_virtual(iface),
        });
    }
    out
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_ipconfig_candidates(text: &str) -> Vec<RawInterfaceAddr> {
    struct AdapterBlock {
        name: String,
        has_gateway: bool,
        ips: Vec<IpAddr>,
    }
    let mut blocks: Vec<AdapterBlock> = Vec::new();
    let mut current: Option<AdapterBlock> = None;
    let mut in_gateway = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            in_gateway = false;
            continue;
        }
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        if !is_indented && trimmed.ends_with(':') {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            current = Some(AdapterBlock {
                name: trimmed.trim_end_matches(':').trim().to_owned(),
                has_gateway: false,
                ips: Vec::new(),
            });
            in_gateway = false;
            continue;
        }
        let Some(block) = current.as_mut() else {
            continue;
        };
        if let Some((label, value)) = trimmed.split_once(':') {
            let label_lower = label.to_ascii_lowercase();
            let is_gateway_label =
                label_lower.contains("default gateway") || label.contains("默认网关");
            if is_gateway_label {
                in_gateway = true;
                if !value.trim().is_empty() {
                    block.has_gateway = true;
                }
                continue;
            }
            in_gateway = false;
            let is_ip_field = label_lower.contains("ipv4") || label_lower.contains("ipv6");
            let is_excluded = label_lower.contains("gateway")
                || label_lower.contains("dns")
                || label_lower.contains("dhcp")
                || label_lower.contains("wins")
                || label_lower.contains("mask")
                || label_lower.contains("prefix")
                || label.contains("网关")
                || label.contains("掩码")
                || label.contains("前缀");
            if !is_ip_field || is_excluded {
                continue;
            }
            let candidate = value
                .split('(')
                .next()
                .unwrap_or(value)
                .split_whitespace()
                .next()
                .unwrap_or("");
            let candidate = candidate.split('%').next().unwrap_or(candidate);
            if let Ok(ip) = candidate.parse::<IpAddr>() {
                if is_allowed_lan_or_loopback(&ip) && !ip.is_loopback() {
                    block.ips.push(ip);
                }
            }
        } else if in_gateway && !trimmed.is_empty() {
            block.has_gateway = true;
        }
    }
    if let Some(block) = current {
        blocks.push(block);
    }
    let mut out = Vec::new();
    for block in blocks {
        let is_virt = is_virtual_interface_name(&block.name);
        for ip in block.ips {
            out.push(RawInterfaceAddr {
                interface_name: block.name.clone(),
                ip,
                is_default_route: block.has_gateway,
                is_virtual_iface: is_virt,
            });
        }
    }
    out
}

#[cfg(test)]
fn parse_windows_ipconfig_addrs(text: &str) -> Vec<IpAddr> {
    parse_windows_ipconfig_candidates(text)
        .into_iter()
        .map(|item| item.ip)
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_default_route_iface(route_text: &str) -> Option<String> {
    for line in route_text.lines() {
        let trimmed = line.trim();
        if let Some(iface) = trimmed.strip_prefix("interface:") {
            let iface = iface.trim();
            if !iface.is_empty() {
                return Some(iface.to_owned());
            }
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_ifconfig_candidates(
    text: &str,
    default_iface: Option<&str>,
) -> Vec<RawInterfaceAddr> {
    let mut out = Vec::new();
    let mut current_iface = String::new();
    for line in text.lines() {
        let is_indented = line.starts_with('\t') || line.starts_with(' ');
        if !is_indented {
            if let Some((name, _)) = line.split_once(':') {
                current_iface = name.trim().to_owned();
            }
            continue;
        }
        let trimmed = line.trim();
        let Some(rest) = trimmed
            .strip_prefix("inet ")
            .or_else(|| trimmed.strip_prefix("inet6 "))
        else {
            continue;
        };
        let Some(token) = rest.split_whitespace().next() else {
            continue;
        };
        let token = token.split('%').next().unwrap_or(token);
        if let Ok(ip) = token.parse::<IpAddr>() {
            if is_allowed_lan_or_loopback(&ip) && !ip.is_loopback() {
                out.push(RawInterfaceAddr {
                    interface_name: current_iface.clone(),
                    ip,
                    is_default_route: default_iface == Some(current_iface.as_str()),
                    is_virtual_iface: is_virtual_interface_name(&current_iface),
                });
            }
        }
    }
    out
}

#[cfg(test)]
fn parse_macos_ifconfig_addrs(text: &str) -> Vec<IpAddr> {
    parse_macos_ifconfig_candidates(text, None)
        .into_iter()
        .map(|item| item.ip)
        .collect()
}

/// 中文 Windows 的 ipconfig 可使用 CP936，必须在 UTF-8 有损转换前识别「默认网关」。
#[cfg(any(windows, test))]
fn decode_ipconfig(stdout: &[u8]) -> String {
    const GATEWAY: &[u8] = b"\xc4\xac\xc8\xcf\xcd\xf8\xb9\xd8";
    let mut decoded = String::new();
    for line in stdout.split_inclusive(|b| *b == b'\n') {
        if let Some(index) = line
            .windows(GATEWAY.len())
            .position(|chunk| chunk == GATEWAY)
        {
            decoded.push_str(&String::from_utf8_lossy(&line[..index]));
            decoded.push_str("默认网关");
            decoded.push_str(&String::from_utf8_lossy(&line[index + GATEWAY.len()..]));
        } else {
            decoded.push_str(&String::from_utf8_lossy(line));
        }
    }
    decoded
}

fn run_command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    #[cfg(windows)]
    if program == "ipconfig" {
        return Some(decode_ipconfig(&output.stdout));
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "linux")]
fn linux_is_virtual_iface(iface: &str) -> bool {
    if is_virtual_interface_name(iface) {
        return true;
    }
    let sys_iface = std::path::Path::new("/sys/class/net").join(iface);
    if sys_iface.exists() {
        !sys_iface.join("device").exists()
    } else {
        false
    }
}

/// 收集并按四档优先级排序本机局域网候选 IP（`01` 附录 A.4，零新依赖、零公网探测/零 DNS）。
/// 保留 `GY_LAN_ADDRS` 环境变量覆盖；排除公网、`100.64.0.0/10`、`198.18.0.0/15` 与回环。
#[must_use]
pub fn detect_lan_candidates() -> Vec<LanCandidateDto> {
    if let Ok(env_addrs) = std::env::var("GY_LAN_ADDRS") {
        let parsed = parse_lan_addr_text(&env_addrs);
        if !parsed.is_empty() {
            let raw = parsed
                .into_iter()
                .map(|ip| RawInterfaceAddr {
                    interface_name: "env".to_owned(),
                    ip,
                    is_default_route: true,
                    is_virtual_iface: false,
                })
                .collect();
            return sort_and_dedup_candidates(raw);
        }
    }

    let raw = {
        #[cfg(target_os = "linux")]
        {
            let default_iface = run_command_stdout("ip", &["route", "show", "default"])
                .and_then(|out| parse_linux_default_route_iface(&out))
                .or_else(|| {
                    std::fs::read_to_string("/proc/net/route")
                        .ok()
                        .and_then(|text| parse_proc_net_route_default(&text))
                });
            let mut items = run_command_stdout("ip", &["-o", "addr", "show", "up"])
                .map(|out| {
                    parse_linux_ip_addr_output(
                        &out,
                        default_iface.as_deref(),
                        linux_is_virtual_iface,
                    )
                })
                .unwrap_or_default();
            if items.is_empty() {
                if let Some(fallback) = run_command_stdout("hostname", &["-I"]) {
                    items = parse_lan_addr_text(&fallback)
                        .into_iter()
                        .map(|ip| RawInterfaceAddr {
                            interface_name: "lan".to_owned(),
                            ip,
                            is_default_route: false,
                            is_virtual_iface: false,
                        })
                        .collect();
                }
            }
            items
        }
        #[cfg(target_os = "windows")]
        {
            run_command_stdout("ipconfig", &[])
                .map(|out| parse_windows_ipconfig_candidates(&out))
                .unwrap_or_default()
        }
        #[cfg(target_os = "macos")]
        {
            let default_iface = run_command_stdout("route", &["-n", "get", "default"])
                .and_then(|out| parse_macos_default_route_iface(&out));
            run_command_stdout("ifconfig", &[])
                .map(|out| parse_macos_ifconfig_candidates(&out, default_iface.as_deref()))
                .unwrap_or_default()
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            Vec::new()
        }
    };
    sort_and_dedup_candidates(raw)
}

/// 收集本机局域网候选 IP（供 `announced_addrs` 与门户 SAN；若无非回环地址则回退 `127.0.0.1`）。
#[must_use]
pub fn detect_lan_addrs() -> Vec<IpAddr> {
    if let Ok(env_addrs) = std::env::var("GY_LAN_ADDRS") {
        let parsed = parse_lan_addr_text(&env_addrs);
        if !parsed.is_empty() {
            return parsed;
        }
    }
    let mut addrs: Vec<IpAddr> = detect_lan_candidates()
        .into_iter()
        .filter_map(|item| item.address.parse::<IpAddr>().ok())
        .collect();
    if addrs.is_empty() {
        addrs.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    addrs
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::{
        parse_lan_addr_text, parse_linux_default_route_iface, parse_linux_ip_addr_output,
        parse_macos_default_route_iface, parse_macos_ifconfig_addrs,
        parse_macos_ifconfig_candidates, parse_windows_ipconfig_addrs,
        parse_windows_ipconfig_candidates, sort_and_dedup_candidates, LanCandidateKind,
    };

    #[test]
    fn device_names_fit_the_wire_byte_limit_without_splitting_utf8() {
        assert_eq!(
            super::bounded_device_name(&"机".repeat(22)),
            Some("机".repeat(21))
        );
        let exact = format!("{}机", "a".repeat(61));
        assert_eq!(
            super::bounded_device_name(&format!("  {exact}x  ")),
            Some(exact)
        );
        assert_eq!(super::bounded_device_name("test\nname"), None);
        assert_eq!(super::bounded_device_name("  "), None);
    }

    #[test]
    fn parses_platform_interface_output_and_filters_public_cgnat_and_tun() {
        let parsed = parse_lan_addr_text(
            "192.168.10.8 fe80::1234%en0 8.8.8.8 100.64.0.1 100.127.255.254 198.18.0.1 198.19.255.1 192.168.10.8",
        );
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&IpAddr::V4(Ipv4Addr::new(192, 168, 10, 8))));
        assert!(parsed.contains(&IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x1234))));
        assert!(!parsed.contains(&IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
        assert!(!parsed.contains(&IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(!parsed.contains(&IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1))));
    }

    #[test]
    fn linux_four_tier_sorting_places_default_physical_first_and_excludes_special_ranges() {
        let default_iface =
            parse_linux_default_route_iface("default via 192.168.10.1 dev wlp2s0 proto dhcp");
        assert_eq!(default_iface.as_deref(), Some("wlp2s0"));
        let sample = "\
1: lo    inet 127.0.0.1/8 scope host lo\n\
2: enp3s0    inet 10.0.0.5/24 brd 10.0.0.255 scope global enp3s0\n\
3: wlp2s0    inet 192.168.10.8/24 brd 192.168.10.255 scope global wlp2s0\n\
3: wlp2s0    inet6 fe80::abcd/64 scope link\n\
4: docker0    inet 172.17.0.1/16 scope global docker0\n\
5: tailscale0    inet 100.64.0.9/32 scope global tailscale0\n\
6: tun0    inet 198.18.0.2/15 scope global tun0\n\
7: eth-pub    inet 8.8.8.8/24 scope global eth-pub\n";
        let raw = parse_linux_ip_addr_output(sample, default_iface.as_deref(), |name| {
            matches!(name, "docker0" | "tailscale0" | "tun0")
        });
        let sorted = sort_and_dedup_candidates(raw);
        assert_eq!(
            sorted
                .iter()
                .map(|c| (c.address.as_str(), c.interface_name.as_str(), c.kind))
                .collect::<Vec<_>>(),
            vec![
                ("192.168.10.8", "wlp2s0", LanCandidateKind::Recommended),
                ("10.0.0.5", "enp3s0", LanCandidateKind::Secondary),
                ("172.17.0.1", "docker0", LanCandidateKind::Virtual),
                ("fe80::abcd", "wlp2s0", LanCandidateKind::LinkLocal),
            ]
        );
    }

    #[test]
    fn windows_cp936_gateway_is_not_lost_during_decoding() {
        let sample = b"Ethernet adapter A:\r\n   IPv4: 10.0.0.1\r\nEthernet adapter B:\r\n   IPv4: 10.0.0.2\r\n   \xc4\xac\xc8\xcf\xcd\xf8\xb9\xd8 . : 10.0.0.254\r\n";
        let text = super::decode_ipconfig(sample);
        let ranked = sort_and_dedup_candidates(parse_windows_ipconfig_candidates(&text));
        assert_eq!(ranked[0].address, "10.0.0.2");
        assert_eq!(ranked[0].kind, LanCandidateKind::Recommended);
        assert_eq!(super::decode_ipconfig(text.as_bytes()), text);
    }

    #[test]
    fn parses_windows_ipconfig_and_ranks_gateway_adapter_first() {
        let sample = "\
Ethernet adapter vEthernet (WSL):\n\
   IPv4 Address. . . . . . . . . . . : 172.20.16.1(Preferred)\n\
   Subnet Mask . . . . . . . . . . . : 255.255.240.0\n\
   Default Gateway . . . . . . . . . :\n\
Wireless LAN adapter Wi-Fi:\n\
   Link-local IPv6 Address . . . . . : fe80::abcd%12(Preferred)\n\
   IPv4 Address. . . . . . . . . . . : 192.168.10.8(Preferred)\n\
   IPv4 地址 . . . . . . . . . . . . : 10.0.0.42(首选)\n\
   Subnet Mask . . . . . . . . . . . : 255.255.255.0\n\
   Default Gateway . . . . . . . . . : fe80::1%12\n\
                                       192.168.10.1\n\
   默认网关. . . . . . . . . . . . . : 10.0.0.1\n\
   DNS Servers . . . . . . . . . . . : 192.168.10.2\n\
   DHCP Server . . . . . . . . . . . : 192.168.10.3\n\
   IPv4 Address. . . . . . . . . . . : 8.8.8.8\n";
        let parsed = parse_windows_ipconfig_addrs(sample);
        assert!(parsed.contains(&IpAddr::V4(Ipv4Addr::new(192, 168, 10, 8))));
        assert!(parsed.contains(&IpAddr::V4(Ipv4Addr::new(10, 0, 0, 42))));
        assert!(!parsed.contains(&IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));

        let ranked = sort_and_dedup_candidates(parse_windows_ipconfig_candidates(sample));
        assert_eq!(ranked[0].kind, LanCandidateKind::Recommended);
        assert_eq!(ranked[0].address, "10.0.0.42");
        assert!(ranked
            .iter()
            .any(|c| c.address == "172.20.16.1" && c.kind == LanCandidateKind::Virtual));
        assert!(ranked
            .iter()
            .any(|c| c.address == "fe80::abcd" && c.kind == LanCandidateKind::LinkLocal));
    }

    #[test]
    fn parses_macos_ifconfig_and_excludes_broadcast_and_public() {
        let default_iface = parse_macos_default_route_iface("   interface: en0\n");
        let sample = "\
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n\
\tinet6 fe80::1234%en0 prefixlen 64 scopeid 0x6\n\
\tinet 192.168.10.8 netmask 0xffffff00 broadcast 192.168.10.255\n\
\tinet 10.1.2.3 --> 10.1.2.1 netmask 0xffffffff\n\
\tinet 8.8.8.8 netmask 0xffffff00 broadcast 8.8.8.255\n\
utun3: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1280\n\
\tinet 100.64.1.2 --> 100.64.1.2 netmask 0xffffffff\n";
        let parsed = parse_macos_ifconfig_addrs(sample);
        assert_eq!(
            parsed,
            vec![
                IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x1234)),
                IpAddr::V4(Ipv4Addr::new(192, 168, 10, 8)),
                IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3)),
            ]
        );
        let ranked = sort_and_dedup_candidates(parse_macos_ifconfig_candidates(
            sample,
            default_iface.as_deref(),
        ));
        assert_eq!(ranked[0].kind, LanCandidateKind::Recommended);
        assert_eq!(ranked[0].interface_name, "en0");
        assert!(!ranked.iter().any(|c| c.address == "100.64.1.2"));
    }
}
