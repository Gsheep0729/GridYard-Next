// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use p0_a_net_probe::{DEFAULT_TIMEOUT_MS, bounded_timeout, responder_tcp, responder_udp};
use std::env;
use std::io;
use std::net::{IpAddr, SocketAddr, TcpListener, UdpSocket};
use socket2::{Domain, Protocol, Socket, Type};
use std::process;
use std::thread;
use std::time::Duration;

fn fail(message: &str) -> ! {
    eprintln!("responder error: {message}");
    process::exit(2);
}

fn read_args() -> Result<(IpAddr, bool, Vec<u16>, Vec<u16>, Duration), String> {
    let mut bind: Option<IpAddr> = None;
    let mut loopback = false;
    let mut tcp_ports = Vec::new();
    let mut udp_ports = Vec::new();
    let mut timeout = DEFAULT_TIMEOUT_MS;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = Some(args.next().ok_or("--bind needs an IP")?.parse().map_err(|_| "invalid --bind IP")?),
            "--loopback-test" => loopback = true,
            "--tcp-ports" => tcp_ports = parse_ports(&args.next().ok_or("--tcp-ports needs comma-separated ports")?)?,
            "--udp-ports" => udp_ports = parse_ports(&args.next().ok_or("--udp-ports needs comma-separated ports")?)?,
            "--timeout-ms" => timeout = args.next().ok_or("--timeout-ms needs milliseconds")?.parse().map_err(|_| "invalid timeout")?,
            "--help" => return Err("usage: responder --bind IP --tcp-ports 35100,443 --udp-ports 45678,5353,45679 [--timeout-ms 800]; --loopback-test runs isolated local endpoints".into()),
            other => return Err(format!("unknown option: {other}")),
        }
    }
    let bind_ip = if loopback { IpAddr::V4(std::net::Ipv4Addr::LOCALHOST) } else { bind.ok_or("--bind is required unless --loopback-test")? };
    if bind_ip.is_unspecified() || bind_ip.is_multicast() { return Err("--bind must be a specific unicast interface address; unspecified/multicast binds are rejected".into()); }
    if tcp_ports.is_empty() && !loopback { tcp_ports = vec![35100, 443]; }
    if udp_ports.is_empty() && !loopback { udp_ports = vec![45678, 5353, 45679]; }
    if loopback && (tcp_ports.is_empty() || udp_ports.is_empty()) { tcp_ports = vec![0]; udp_ports = vec![0]; }
    let timeout = bounded_timeout(timeout).map_err(|error| error.to_string())?;
    Ok((bind_ip, loopback, tcp_ports, udp_ports, timeout))
}

fn bind_udp(ip: IpAddr, port: u16) -> Result<UdpSocket, String> {
    let domain = if ip.is_ipv4() { Domain::IPV4 } else { Domain::IPV6 };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP)).map_err(|error| format!("create UDP socket: {error}"))?;
    socket.bind(&SocketAddr::new(ip, port).into()).map_err(|error| format!("bind UDP socket: {error}"))?;
    Ok(socket.into())
}

fn parse_ports(value: &str) -> Result<Vec<u16>, String> {
    let ports: Result<Vec<_>, _> = value.split(',').map(str::parse::<u16>).collect();
    let ports = ports.map_err(|_| "invalid port list")?;
    if ports.is_empty() { return Err("at least one port is required".into()); }
    Ok(ports)
}

fn main() {
    let (bind_ip, loopback, tcp_ports, udp_ports, timeout) = match read_args() {
        Ok(values) => values,
        Err(error) => fail(&error),
    };
    let mut tcp_ready = Vec::new();
    let mut udp_ready = Vec::new();
    for port in tcp_ports {
        let address = SocketAddr::new(bind_ip, port);
        let listener = match TcpListener::bind(address) {
            Ok(listener) => listener,
            Err(error) => fail(&format!("bind TCP {address}: {error}")),
        };
        let local = match listener.local_addr() {
            Ok(local) => local,
            Err(error) => fail(&format!("read TCP local address: {error}")),
        };
        tcp_ready.push(local);
        let worker_timeout = timeout;
        thread::spawn(move || loop {
            match listener.accept() {
                Ok((stream, _peer)) => { let _ = responder_tcp(stream, worker_timeout); }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        });
    }
    for port in udp_ports {
        let address = SocketAddr::new(bind_ip, port);
        let socket = match bind_udp(bind_ip, port) {
            Ok(socket) => socket,
            Err(error) => fail(&format!("bind UDP {address}: {error}")),
        };
        let local = match socket.local_addr() {
            Ok(local) => local,
            Err(error) => fail(&format!("read UDP local address: {error}")),
        };
        udp_ready.push(local);
        let worker_timeout = timeout;
        thread::spawn(move || loop {
            if responder_udp(&socket, worker_timeout, b"GY-P0A-v1").is_err() { continue; }
        });
    }
    let tcp_json = tcp_ready.iter().map(|address| format!("\"{}\"", address)).collect::<Vec<_>>().join(",");
    let udp_json = udp_ready.iter().map(|address| format!("\"{}\"", address)).collect::<Vec<_>>().join(",");
    println!("{{\"kind\":\"responder_ready\",\"tcp\":[{tcp_json}],\"udp\":[{udp_json}],\"loopback\":{loopback}}}");
    loop { thread::park_timeout(Duration::from_secs(60)); }
}
