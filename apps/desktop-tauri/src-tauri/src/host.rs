// SPDX-License-Identifier: MIT OR Apache-2.0
//! 宿主环境探测与隔离路径解析（零业务裁决逻辑、零公网访问）。

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;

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

/// 接收目录（支持 `GY_RECEIVE_DIR` 覆盖；否则落在用户下载目录下的 `GridYard`）。
#[must_use]
pub fn resolve_receive_dir(app_data_dir: &std::path::Path) -> PathBuf {
    if let Ok(override_dir) = std::env::var("GY_RECEIVE_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    dirs::download_dir()
        .map(|d| d.join("GridYard"))
        .unwrap_or_else(|| app_data_dir.join("received"))
}

/// 本机设备名（零网络查询）。
#[must_use]
pub fn resolve_device_name() -> String {
    if let Ok(name) = std::env::var("GY_DEVICE_NAME") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.chars().take(64).collect();
        }
    }
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().chars().take(64).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "GridYard-Desktop".to_owned())
}

/// 仅接受回环、RFC1918 私网、IPv6 链路本地 (`fe80::/10`) 与 ULA (`fc00::/7`) 地址，
/// 严格对齐 `gridyard-net` 零公网边界约束。
fn is_allowed_lan_or_loopback(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() {
                return true;
            }
            let octets = v4.octets();
            v4.is_private() || (octets[0] == 169 && octets[1] == 254)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            let seg0 = v6.segments()[0];
            // ULA fc00::/7 或 link-local fe80::/10
            (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
        }
    }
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

#[cfg(any(target_os = "windows", test))]
fn parse_windows_ipconfig_addrs(text: &str) -> Vec<IpAddr> {
    let mut addrs = Vec::new();
    for line in text.lines() {
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let label_lower = label.to_ascii_lowercase();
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
            push_unique_lan_addr(&mut addrs, ip);
        }
    }
    addrs
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_ifconfig_addrs(text: &str) -> Vec<IpAddr> {
    let mut addrs = Vec::new();
    for line in text.lines() {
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
            push_unique_lan_addr(&mut addrs, ip);
        }
    }
    addrs
}

fn collect_lan_addrs_from_command(
    program: &str,
    args: &[&str],
    parser: fn(&str) -> Vec<IpAddr>,
) -> Vec<IpAddr> {
    let Ok(output) = Command::new(program).args(args).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parser(&String::from_utf8_lossy(&output.stdout))
}

/// 收集本机局域网候选 IP（仅本地枚举，零公网探测/零 DNS，过滤公网与非 LAN 虚拟段）。
#[must_use]
pub fn detect_lan_addrs() -> Vec<IpAddr> {
    if let Ok(env_addrs) = std::env::var("GY_LAN_ADDRS") {
        let parsed = parse_lan_addr_text(&env_addrs);
        if !parsed.is_empty() {
            return parsed;
        }
    }
    let mut addrs = Vec::new();
    #[cfg(target_os = "linux")]
    addrs.extend(collect_lan_addrs_from_command(
        "hostname",
        &["-I"],
        parse_lan_addr_text,
    ));
    #[cfg(target_os = "windows")]
    addrs.extend(collect_lan_addrs_from_command(
        "ipconfig",
        &[],
        parse_windows_ipconfig_addrs,
    ));
    #[cfg(target_os = "macos")]
    addrs.extend(collect_lan_addrs_from_command(
        "ifconfig",
        &[],
        parse_macos_ifconfig_addrs,
    ));
    addrs.sort_unstable();
    addrs.dedup();
    if !addrs.iter().any(IpAddr::is_loopback) {
        addrs.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    addrs
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::{parse_lan_addr_text, parse_macos_ifconfig_addrs, parse_windows_ipconfig_addrs};

    #[test]
    fn parses_platform_interface_output_and_filters_public_addresses() {
        let parsed = parse_lan_addr_text(
            "IPv4 Address. . . : 192.168.10.8\ninet6 fe80::1234%en0\ninet 8.8.8.8\ninet 192.168.10.8",
        );
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&IpAddr::V4(Ipv4Addr::new(192, 168, 10, 8))));
        assert!(parsed.contains(&IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x1234))));
        assert!(!parsed.contains(&IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
    }

    #[test]
    fn parses_windows_ipconfig_and_excludes_gateway_dns_and_public() {
        let sample = "\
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
        assert_eq!(
            parsed,
            vec![
                IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0xabcd)),
                IpAddr::V4(Ipv4Addr::new(192, 168, 10, 8)),
                IpAddr::V4(Ipv4Addr::new(10, 0, 0, 42)),
            ]
        );
    }

    #[test]
    fn parses_macos_ifconfig_and_excludes_broadcast_and_public() {
        let sample = "\
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n\
\tinet6 fe80::1234%en0 prefixlen 64 scopeid 0x6\n\
\tinet 192.168.10.8 netmask 0xffffff00 broadcast 192.168.10.255\n\
\tinet 10.1.2.3 --> 10.1.2.1 netmask 0xffffffff\n\
\tinet 8.8.8.8 netmask 0xffffff00 broadcast 8.8.8.255\n";
        let parsed = parse_macos_ifconfig_addrs(sample);
        assert_eq!(
            parsed,
            vec![
                IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x1234)),
                IpAddr::V4(Ipv4Addr::new(192, 168, 10, 8)),
                IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3)),
            ]
        );
    }
}
