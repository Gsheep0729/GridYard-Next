// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use p0_a_net_probe::{address_type, bounded_rate, bounded_timeout, json_quote, tcp_exchange_paced, udp_echo_paced, responder_udp, PacketPacer};
use std::env;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::process;
use std::thread;
use std::time::{Duration, Instant};
use socket2::{Domain, Protocol, Socket, Type};

#[derive(Clone)]
struct Options {
    target: IpAddr,
    ipv4_target: Option<IpAddr>,
    ipv6_target: Option<IpAddr>,
    scenario: String,
    rate: u32,
    timeout: Duration,
    tcp_high: u16,
    tcp_https: u16,
    discovery: u16,
    echo: u16,
    mdns_port: u16,
    loopback: bool,
    self_test: bool,
    location: Option<String>,
    operator: Option<String>,
    evidence: Option<String>,
    json_out: Option<String>,
    markdown_out: Option<String>,
}

fn fail(message: &str) -> ! {
    eprintln!("prober error: {message}");
    process::exit(2);
}

fn parse_args() -> Result<Options, String> {
    let mut target: Option<IpAddr> = None;
    let mut ipv4_target: Option<IpAddr> = None;
    let mut ipv6_target: Option<IpAddr> = None;
    let mut scenario = "NET-01".to_string();
    let mut rate = 32;
    let mut timeout_ms = p0_a_net_probe::DEFAULT_TIMEOUT_MS;
    let mut tcp_high = 35100;
    let mut tcp_https = 443;
    let mut discovery = 45678;
    let mut echo = 45679;
    let mut mdns_port = 5353;
    let mut loopback = false;
    let mut self_test = false;
    let mut location = None;
    let mut operator = None;
    let mut evidence = None;
    let mut json_out = None;
    let mut markdown_out = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--target" => target = Some(args.next().ok_or("--target needs an IP address")?.parse().map_err(|_| "--target must be a numeric IP; hostnames are not accepted")?),
            "--ipv4-target" => ipv4_target = Some(args.next().ok_or("--ipv4-target needs an IP")?.parse().map_err(|_| "invalid IPv4 target")?),
            "--ipv6-target" => ipv6_target = Some(args.next().ok_or("--ipv6-target needs an IP")?.parse().map_err(|_| "invalid IPv6 target")?),
            "--scenario" => scenario = args.next().ok_or("--scenario needs NET-01..NET-06")?,
            "--rate" => rate = args.next().ok_or("--rate needs packets/second")?.parse().map_err(|_| "invalid --rate")?,
            "--timeout-ms" => timeout_ms = args.next().ok_or("--timeout-ms needs milliseconds")?.parse().map_err(|_| "invalid --timeout-ms")?,
            "--tcp-high-port" => tcp_high = args.next().ok_or("--tcp-high-port needs port")?.parse().map_err(|_| "invalid TCP port")?,
            "--tcp-443-port" => tcp_https = args.next().ok_or("--tcp-443-port needs port")?.parse().map_err(|_| "invalid TCP port")?,
            "--discovery-port" => discovery = args.next().ok_or("--discovery-port needs port")?.parse().map_err(|_| "invalid UDP port")?,
            "--echo-port" => echo = args.next().ok_or("--echo-port needs port")?.parse().map_err(|_| "invalid UDP port")?,
            "--mdns-port" => mdns_port = args.next().ok_or("--mdns-port needs port")?.parse().map_err(|_| "invalid mDNS port")?,
            "--loopback-test" => { loopback = true; self_test = true; }
            "--loopback-peer" => loopback = true,
            "--trace-readonly" => return Err("traceroute execution is not available in this prototype; use a separately authorized operator-recorded trace".into()),
            "--location" => location = Some(args.next().ok_or("--location needs a description")?),
            "--operator" => operator = Some(args.next().ok_or("--operator needs a name")?),
            "--evidence" => evidence = Some(args.next().ok_or("--evidence needs a path or evidence identifier")?),
            "--json-out" => json_out = Some(args.next().ok_or("--json-out needs a path")?),
            "--markdown-out" => markdown_out = Some(args.next().ok_or("--markdown-out needs a path")?),

            "--help" => return Err("usage: prober --target NUMERIC-IP [--scenario NET-01..NET-06] [--rate 1..32] [--timeout-ms 800] [--location TEXT] [--json-out PATH] [--markdown-out PATH]; --loopback-test runs local responders only".into()),
            other => return Err(format!("unknown option: {other}")),
        }
    }
    if !matches!(scenario.as_str(), "NET-01" | "NET-02" | "NET-03" | "NET-04" | "NET-05" | "NET-06") {
        return Err("scenario must be NET-01 through NET-06".into());
    }
    let target = if loopback { IpAddr::V4(Ipv4Addr::LOCALHOST) } else { target.ok_or("--target is required unless --loopback-test")? };
    if !loopback && (target.is_unspecified() || target.is_multicast() || target == IpAddr::V4(Ipv4Addr::BROADCAST)) { return Err("--target must be a unicast IP address".into()); }
    if let Some(ip) = ipv4_target { if !ip.is_ipv4() || ip.is_unspecified() || ip.is_multicast() { return Err("--ipv4-target must be an IPv4 unicast address".into()); } }
    if let Some(ip) = ipv6_target { if !ip.is_ipv6() || ip.is_unspecified() || ip.is_multicast() { return Err("--ipv6-target must be an IPv6 unicast address".into()); } }
    let rate = bounded_rate(rate).map_err(|error| error.to_string())?;
    let timeout = bounded_timeout(timeout_ms).map_err(|error| error.to_string())?;
    let ipv4_target = ipv4_target.or_else(|| if target.is_ipv4() { Some(target) } else { None });
    let ipv6_target = ipv6_target.or_else(|| if target.is_ipv6() { Some(target) } else { None });
    Ok(Options { target, ipv4_target, ipv6_target, scenario, rate, timeout, tcp_high, tcp_https, discovery, echo, mdns_port, loopback, self_test, location, operator, evidence, json_out, markdown_out })
}

type Pacer = PacketPacer;


fn json_rtt_ms(value: &str) -> Option<u128> {
    let marker = "\"rttMs\":";
    let start = value.find(marker)? + marker.len();
    let digits: String = value[start..].chars().take_while(|character| character.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn result(reachable: Option<bool>, rtt: Option<u128>, error: Option<String>, port: u16) -> String {
    let reach = reachable.map_or("null".into(), |value| value.to_string());
    let elapsed = rtt.map_or("null".into(), |value| value.to_string());
    let issue = error.map_or("null".into(), |value| json_quote(&value));
    format!("{{\"port\":{port},\"reachable\":{reach},\"rttMs\":{elapsed},\"error\":{issue}}}")
}

fn tcp_check(target: IpAddr, port: u16, timeout: Duration, pacer: &mut Pacer) -> String {
    match tcp_exchange_paced(SocketAddr::new(target, port), b"GY-P0A-v1", timeout, pacer) {
        Ok(rtt) => result(Some(true), Some(rtt), None, port),
        Err(error) => result(Some(false), None, Some(error), port),
    }
}

fn create_udp_socket(target: IpAddr) -> Result<UdpSocket, String> {
    let domain = if target.is_ipv4() { Domain::IPV4 } else { Domain::IPV6 };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP)).map_err(|error| format!("create UDP socket: {error}"))?;
    socket.bind(&SocketAddr::new(if target.is_ipv4() { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED) }, 0).into()).map_err(|error| format!("bind UDP socket: {error}"))?;
    Ok(socket.into())
}

fn discovery_check(target: IpAddr, port: u16, timeout: Duration, pacer: &mut Pacer, loopback: bool) -> String {
    let attempt = (|| -> Result<(u128, u16), String> {
        pacer.wait(2).map_err(|error| error.to_string())?;
            let socket = create_udp_socket(target)?;
            socket.set_broadcast(true).map_err(|error| format!("enable broadcast: {error}"))?;
            socket.set_read_timeout(Some(timeout)).map_err(|error| format!("set timeout: {error}"))?;
            let destination = if loopback { SocketAddr::new(target, port) } else { SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port) };
            let local_port = socket.local_addr().map_err(|error| format!("local UDP address: {error}"))?.port();
            let started = Instant::now();
            socket.send_to(b"GY-P0A-v1", destination).map_err(|error| format!("send discovery: {error}"))?;
            let mut buffer = [0u8; 128];
            let (count, _) = socket.recv_from(&mut buffer).map_err(|error| format!("discovery reply: {error}"))?;
            if &buffer[..count] != b"GY-P0A-v1" { return Err("discovery payload mismatch".into()); }
            Ok((started.elapsed().as_millis(), local_port))
        })();
    match attempt {
        Ok((elapsed, source_port)) => format!("{{\"port\":{port},\"reachable\":true,\"rttMs\":{elapsed},\"sourcePort\":{source_port},\"error\":null}}"),
        Err(error) => format!("{{\"port\":{port},\"reachable\":false,\"rttMs\":null,\"sourcePort\":null,\"error\":{}}}", json_quote(&error)),
    }
}

fn mdns_check(target: IpAddr, port: u16, timeout: Duration, pacer: &mut Pacer, loopback: bool) -> String {
    let attempt = pacer.transact(8, || {
        (|| -> Result<u128, String> {
            let socket = create_udp_socket(target)?;
            socket.set_read_timeout(Some(timeout)).map_err(|error| format!("set timeout: {error}"))?;
            let query = b"\0\0\0\0\0\x01\0\0\0\0\0\0\x0f_gridyard-probe\x05local\0\0\x01\0\x01";
            let destination = if loopback { SocketAddr::new(target, port) } else { SocketAddr::new(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)), port) };
            if !loopback { socket.set_multicast_ttl_v4(1).map_err(|error| format!("set mDNS TTL: {error}"))?; }
            let started = Instant::now();
            socket.send_to(query, destination).map_err(|error| format!("send mDNS probe: {error}"))?;
            let mut buffer = [0u8; 512];
            let (count, _) = socket.recv_from(&mut buffer).map_err(|error| format!("mDNS response: {error}"))?;
            if count < 12 || buffer[2] & 0x80 == 0 { return Err("response is not a DNS answer".into()); }
            Ok(started.elapsed().as_millis())
        })()
    });
    match attempt {
        Ok(Ok(elapsed)) => format!("{{\"port\":{port},\"reachable\":true,\"rttMs\":{elapsed},\"supported\":true,\"error\":null}}"),
        Ok(Err(error)) => format!("{{\"port\":{port},\"reachable\":false,\"rttMs\":null,\"supported\":null,\"error\":{}}}", json_quote(&error)),
        Err(error) => format!("{{\"port\":{port},\"reachable\":false,\"rttMs\":null,\"supported\":null,\"error\":{}}}", json_quote(&error.to_string())),
    }
}

fn loopback_servers() -> Result<(u16, u16, u16), String> {
    let tcp = TcpListener::bind("127.0.0.1:0").map_err(|error| format!("loopback TCP bind: {error}"))?;
    let tcp_port = tcp.local_addr().map_err(|error| error.to_string())?.port();
    thread::spawn(move || {
        for stream in tcp.incoming() {
            if let Ok(stream) = stream { let _ = p0_a_net_probe::responder_tcp(stream, Duration::from_secs(2)); }
        }
    });
    let udp = UdpSocket::bind("127.0.0.1:0").map_err(|error| format!("loopback UDP bind: {error}"))?;
    let udp_port = udp.local_addr().map_err(|error| error.to_string())?.port();
    let dns = UdpSocket::bind("127.0.0.1:0").map_err(|error| format!("loopback DNS bind: {error}"))?;
    let dns_port = dns.local_addr().map_err(|error| error.to_string())?.port();
    thread::spawn(move || loop {
        let _ = responder_udp(&udp, Duration::from_secs(2), b"GY-P0A-v1");
    });
    thread::spawn(move || loop {
        let _ = responder_udp(&dns, Duration::from_secs(2), b"GY-P0A-v1");
    });
    Ok((tcp_port, udp_port, dns_port))
}

fn build_report(options: &Options, tcp_high: u16, tcp_https: u16, discovery_port: u16, echo_port: u16) -> (String, String) {
    let mut pacer = match Pacer::new(options.rate) { Ok(pacer) => pacer, Err(error) => fail(&format!("initialize shared packet pacer: {error}")) };
    let target_type = address_type(options.target);
    let mut ipv4_rtt = None;
    let mut ipv6_rtt = None;

    let ipv4 = if let Some(target) = options.ipv4_target {
        let value = tcp_check(target, tcp_high, options.timeout, &mut pacer);
        ipv4_rtt = json_rtt_ms(&value);
        value
    } else { "null".to_string() };
    let ipv6 = if let Some(target) = options.ipv6_target {
        let value = tcp_check(target, tcp_high, options.timeout, &mut pacer);
        ipv6_rtt = json_rtt_ms(&value);
        value
    } else { "null".to_string() };
    let probe_target = options.target;
    let discovery = discovery_check(probe_target, discovery_port, options.timeout, &mut pacer, options.loopback);
    let mdns = mdns_check(probe_target, options.mdns_port, options.timeout, &mut pacer, options.loopback);
    let tcp_high_result = tcp_check(probe_target, tcp_high, options.timeout, &mut pacer);
    let tcp_https_result = tcp_check(probe_target, tcp_https, options.timeout, &mut pacer);
    let udp_result = match udp_echo_paced(SocketAddr::new(probe_target, echo_port), options.timeout, &mut pacer) {
        Ok((rtt, source)) => format!("{{\"port\":{echo_port},\"reachable\":true,\"rttMs\":{rtt},\"sourcePort\":{source},\"natBehavior\":\"external mapping not measured; source port is local socket observation\",\"error\":null}}"),
        Err(error) => format!("{{\"port\":{echo_port},\"reachable\":false,\"rttMs\":null,\"sourcePort\":null,\"natBehavior\":\"unknown\",\"error\":{}}}", json_quote(&error)),
    };

    let tcp_any = ipv4.contains("\"reachable\":true") || ipv6.contains("\"reachable\":true") || tcp_high_result.contains("\"reachable\":true") || tcp_https_result.contains("\"reachable\":true");
    let udp_any = discovery.contains("\"reachable\":true") || udp_result.contains("\"reachable\":true") || mdns.contains("\"reachable\":true");
    let o5 = if tcp_any || udp_any { "not_applicable_observed_response" } else { "unknown_no_reachable_observed" };
    let fact = if tcp_any || udp_any { "仅记录本次显式目标和端口的探针回应；TCP为固定探针回显成功才计可达。未回应项目仍为观测事实。" } else { "本次获准测试的显式目标/端口未观察到可达回应。" };
    let possible = "可能原因包括主机防火墙、入口 ACL、端点服务未监听、链路故障或协议响应差异；证据不足以归因具体网络策略。";
    let unknown = "隐藏路径、未测试端口、非对称回程及策略原因未知；未据此推断留域或物理拓扑。";
    let trace_state = "\"not_requested\"";
    let ipv4_type = options.ipv4_target.map_or("none", |ip| address_type(ip));
    let ipv6_type = options.ipv6_target.map_or("none", |ip| address_type(ip));
    let ipv4_reachable = ipv4.contains("\"reachable\":true");
    let ipv6_reachable = ipv6.contains("\"reachable\":true");
    let operator_json = options.operator.as_ref().map_or("null".to_string(), |value| json_quote(value));
    let evidence_json = options.evidence.as_ref().map_or("[]".to_string(), |value| format!("[{}]", json_quote(value)));
    let json = format!("{{\"schemaVersion\":1,\"kind\":\"p0a_survey\",\"scenario\":{},\"testedAt\":{},\"operator\":{},\"evidence\":{},\"target\":{},\"addressType\":{},\"rateLimitPacketsPerSecond\":{},\"timeoutMs\":{},\"ipv4Unicast\":{{\"candidate\":{},\"reachable\":{},\"addressType\":{},\"tcp\":{},\"rttMs\":{}}},\"ipv6Unicast\":{{\"present\":{},\"reachable\":{},\"addressType\":{},\"tcp\":{},\"rttMs\":{}}},\"udpBroadcastDiscovery\":{},\"mdns5353\":{},\"tcp35100\":{},\"tcp443\":{},\"udpEchoNat\":{},\"ipv4RttMs\":{},\"ipv6RttMs\":{},\"broadcastRttMs\":{},\"mdnsRttMs\":{},\"tcp35100RttMs\":{},\"tcp443RttMs\":{},\"udpEchoRttMs\":{},\"traceroute\":{{\"state\":{},\"hops\":[]}},\"r3\":{{\"classification\":{},\"facts\":{},\"possibleCauses\":{},\"unknown\":{}}},\"selfTest\":{}}}", json_quote(&options.scenario), json_quote(&chrono_free_time()), operator_json, evidence_json, json_quote(&options.target.to_string()), json_quote(target_type), options.rate, options.timeout.as_millis(), options.ipv4_target.is_some(), ipv4_reachable, json_quote(ipv4_type), ipv4, ipv4_rtt.map_or("null".to_string(), |value| value.to_string()), options.ipv6_target.is_some(), ipv6_reachable, json_quote(ipv6_type), ipv6, ipv6_rtt.map_or("null".to_string(), |value| value.to_string()), discovery, mdns, tcp_high_result, tcp_https_result, udp_result, ipv4_rtt.map_or("null".to_string(), |value| value.to_string()), ipv6_rtt.map_or("null".to_string(), |value| value.to_string()), json_rtt_ms(&discovery).map_or("null".to_string(), |value| value.to_string()), json_rtt_ms(&mdns).map_or("null".to_string(), |value| value.to_string()), json_rtt_ms(&tcp_high_result).map_or("null".to_string(), |value| value.to_string()), json_rtt_ms(&tcp_https_result).map_or("null".to_string(), |value| value.to_string()), json_rtt_ms(&udp_result).map_or("null".to_string(), |value| value.to_string()), trace_state, json_quote(o5), json_quote(fact), json_quote(possible), json_quote(unknown), options.self_test);
    let location_cell = options.location.as_deref().unwrap_or("待操作员填写（或 --location）");
    let ipv6_cell = if options.ipv6_target.is_some() {
        format!("{ipv6_type}（{}；未测 traceroute/留域未知）", compact_state(&ipv6))
    } else {
        "未观测（未测 traceroute；留域未知）".to_string()
    };
    let udp_nat_cell = if udp_result.contains("\"reachable\":true") {
        format!("{}（NAT 外部映射未测/unknown）", compact_state_rtt(&udp_result))
    } else {
        "未观察到应答（NAT 未知）".to_string()
    };
    let markdown = format!(
        "| **{}** | {} | {} | {} | {} | {} | {} | {} | {} | {}（分类：{}） | 未确认 | 未确认 |\n",
        options.scenario,
        location_cell,
        ipv4_type,
        ipv6_cell,
        compact_state(&discovery),
        compact_state_rtt(&mdns),
        compact_state_rtt(&tcp_high_result),
        compact_state_rtt(&tcp_https_result),
        udp_nat_cell,
        fact,
        o5
    );
    (json, markdown)
}

fn compact_state(json: &str) -> &str {
    if json.contains("\"reachable\":true") { "应答（见 JSON RTT）" } else { "未观察到应答（原因未知）" }
}

fn compact_state_rtt(json: &str) -> String {
    if json.contains("\"reachable\":true") {
        match json_rtt_ms(json) {
            Some(rtt) => format!("应答（{rtt} ms）"),
            None => "应答（见 JSON RTT）".to_string(),
        }
    } else {
        "未观察到应答（原因未知）".to_string()
    }
}

fn chrono_free_time() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            let total = i64::try_from(duration.as_secs()).unwrap_or(0);
            let days = total.div_euclid(86_400);
            let rem = total.rem_euclid(86_400);
            let hour = rem / 3_600;
            let minute = (rem % 3_600) / 60;
            let second = rem % 60;
            let z = days + 719_468;
            let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
            let doe = u64::try_from(z - era * 146_097).unwrap_or(0);
            let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
            let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = y + i64::from(month <= 2);
            format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
        }
        Err(_) => "1970-01-01T00:00:00Z".into(),
    }
}

fn run() -> Result<(), String> {
    let mut options = parse_args()?;
    if options.loopback && !options.self_test {
        options.target = IpAddr::V4(Ipv4Addr::LOCALHOST);
        options.ipv4_target = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    if options.self_test {
        let (tcp_loop, udp_loop, dns_loop) = loopback_servers()?;
        options.target = IpAddr::V4(Ipv4Addr::LOCALHOST);
        options.ipv4_target = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
        options.ipv6_target = None;
        options.tcp_high = tcp_loop;
        options.tcp_https = tcp_loop;
        options.discovery = udp_loop;
        options.echo = udp_loop;
        options.mdns_port = dns_loop;
    }
    let (json, markdown) = build_report(&options, options.tcp_high, options.tcp_https, options.discovery, options.echo);
    println!("{json}");
    if let Some(path) = options.json_out { fs::write(&path, format!("{json}\n")).map_err(|error| format!("write JSON report {path}: {error}"))?; }
    if let Some(path) = options.markdown_out { fs::write(&path, markdown).map_err(|error| format!("write Markdown fragment {path}: {error}"))?; }
    Ok(())
}

fn main() {
    if let Err(error) = run() { fail(&error); }
}
