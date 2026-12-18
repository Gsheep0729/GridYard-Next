// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_RATE: u32 = 32;
const CONSERVATIVE_SCHEDULER_DIVISOR: u32 = 4;
/// Responder application reply datagrams/segments are paced to this packet cap.
pub const MAX_RESPONDER_RATE: u32 = 16;
pub const DEFAULT_TIMEOUT_MS: u64 = 800;
pub const MAX_TIMEOUT_MS: u64 = 5_000;
const MAGIC: &[u8] = b"GY-P0A-v1";
const MIN_PACKET_INTERVAL: Duration = Duration::from_nanos(70_000_000);
static RESPONDER_PACER: Mutex<Option<Instant>> = Mutex::new(None);

pub struct PacketPacer {
    rate: u32,
    next_allowed: Instant,
}

impl PacketPacer {
    pub fn new(rate: u32) -> Result<Self, ProbeError> {
        let bounded = bounded_rate(rate)?;
        let scheduler_rate = (bounded / CONSERVATIVE_SCHEDULER_DIVISOR).max(1);
        let interval = Duration::from_nanos(1_000_000_000 / u64::from(scheduler_rate));
        Ok(Self { rate: scheduler_rate, next_allowed: Instant::now() + interval })
    }

    /// Reserve packet-time slots before emitting any probe traffic. Each
    /// operation calls this before sending its fixed packet budget.
    pub fn wait(&mut self, packet_count: u32) -> Result<(), ProbeError> {
        if packet_count == 0 {
            return Err(ProbeError::Invalid("packet count must be positive".into()));
        }
        let interval = Duration::from_nanos(1_000_000_000 / u64::from(self.rate));
        let now = Instant::now();
        if now < self.next_allowed {
            thread::sleep(self.next_allowed - now);
        }
        self.next_allowed = Instant::now() + interval.saturating_mul(packet_count);
        Ok(())
    }

    pub fn transact<T>(&mut self, packet_count: u32, operation: impl FnOnce() -> T) -> Result<T, ProbeError> {
        self.wait(packet_count)?;
        Ok(operation())
    }
}

pub fn responder_packet_pace() -> Result<(), String> {
    let mut next = RESPONDER_PACER.lock().map_err(|_| "responder rate limiter mutex poisoned".to_string())?;
    let now = Instant::now();
    if let Some(previous) = *next {
        let earliest = previous + MIN_PACKET_INTERVAL;
        if now < earliest {
            thread::sleep(earliest - now);
        }
    } else {
        thread::sleep(MIN_PACKET_INTERVAL);
    }
    *next = Some(Instant::now());
    Ok(())
}
#[derive(Debug)]
pub enum ProbeError {
    Invalid(String),
    Io(String),
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) | Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ProbeError {}

pub fn bounded_rate(requested: u32) -> Result<u32, ProbeError> {
    if requested == 0 {
        return Err(ProbeError::Invalid("rate must be at least 1 packet/second".into()));
    }
    Ok(requested.min(MAX_RATE))
}

pub fn rate_interval(rate: u32, packets_in_probe: u32) -> Result<Duration, ProbeError> {
    let bounded = bounded_rate(rate)?;
    if packets_in_probe == 0 {
        return Err(ProbeError::Invalid("packet budget must be positive".into()));
    }
    Ok(Duration::from_secs_f64(f64::from(packets_in_probe) / f64::from(bounded)))
}

pub fn bounded_timeout(requested: u64) -> Result<Duration, ProbeError> {
    if requested == 0 {
        return Err(ProbeError::Invalid("timeout must be positive".into()));
    }
    Ok(Duration::from_millis(requested.min(MAX_TIMEOUT_MS)))
}

pub fn address_type(address: std::net::IpAddr) -> &'static str {
    match address {
        std::net::IpAddr::V4(ip) if ip.is_loopback() => "loopback",
        std::net::IpAddr::V4(ip) if ip.is_private() => "private",
        std::net::IpAddr::V4(ip) if ip.is_link_local() => "link_local",
        std::net::IpAddr::V4(ip) if ip.is_broadcast() || ip.is_unspecified() || ip.is_multicast() => "non_unicast",
        std::net::IpAddr::V4(ip) if (ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1])) => "cgnat_shared",
        std::net::IpAddr::V4(_) => "public_candidate",
        std::net::IpAddr::V6(ip) if ip.is_loopback() => "loopback",
        std::net::IpAddr::V6(ip) if ip.is_unique_local() => "unique_local",
        std::net::IpAddr::V6(ip) if ip.is_unicast_link_local() => "link_local",
        std::net::IpAddr::V6(ip) if ip.is_unspecified() || ip.is_multicast() => "non_unicast",
        std::net::IpAddr::V6(_) => "global_unicast_candidate",
    }
}

pub fn tcp_connect(target: SocketAddr, timeout: Duration) -> Result<u128, String> {
    let start = Instant::now();
    TcpStream::connect_timeout(&target, timeout)
        .map(|_| start.elapsed().as_millis())
        .map_err(|error| format!("{error}"))
}

pub fn udp_echo(target: SocketAddr, timeout: Duration) -> Result<(u128, u16), String> {
    let mut pacer = PacketPacer::new(MAX_RATE).map_err(|error| error.to_string())?;
    udp_echo_paced(target, timeout, &mut pacer)
}

pub fn udp_echo_paced(target: SocketAddr, timeout: Duration, pacer: &mut PacketPacer) -> Result<(u128, u16), String> {
    let bind_addr = if target.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let socket = UdpSocket::bind(bind_addr).map_err(|error| format!("bind UDP socket: {error}"))?;
    socket.set_read_timeout(Some(timeout)).map_err(|error| format!("set UDP timeout: {error}"))?;
    socket.connect(target).map_err(|error| format!("UDP connect: {error}"))?;
    let local_port = socket.local_addr().map_err(|error| format!("read UDP source port: {error}"))?.port();
    pacer.wait(1).map_err(|error| error.to_string())?;
    let start = Instant::now();
    socket.send(MAGIC).map_err(|error| format!("send UDP echo: {error}"))?;
    let mut buffer = [0u8; 128];
    let count = socket.recv(&mut buffer).map_err(|error| format!("receive UDP echo: {error}"))?;
    if &buffer[..count] != MAGIC {
        return Err("UDP echo payload mismatch".into());
    }
    Ok((start.elapsed().as_millis(), local_port))
}

pub fn udp_roundtrip(target: SocketAddr, payload: &[u8], timeout: Duration) -> Result<u128, String> {
    let mut pacer = PacketPacer::new(MAX_RATE).map_err(|error| error.to_string())?;
    udp_roundtrip_paced(target, payload, timeout, &mut pacer)
}

pub fn udp_roundtrip_paced(target: SocketAddr, payload: &[u8], timeout: Duration, pacer: &mut PacketPacer) -> Result<u128, String> {
    let bind_addr = if target.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let socket = UdpSocket::bind(bind_addr).map_err(|error| format!("bind UDP socket: {error}"))?;
    socket.set_read_timeout(Some(timeout)).map_err(|error| format!("set UDP timeout: {error}"))?;
    socket.connect(target).map_err(|error| format!("UDP connect: {error}"))?;
    pacer.wait(1).map_err(|error| error.to_string())?;
    let start = Instant::now();
    socket.send(payload).map_err(|error| format!("send UDP probe: {error}"))?;
    let mut buffer = [0u8; 256];
    let count = socket.recv(&mut buffer).map_err(|error| format!("receive UDP reply: {error}"))?;
    if &buffer[..count] != payload {
        return Err("UDP reply payload mismatch".into());
    }
    Ok(start.elapsed().as_millis())
}

pub fn tcp_exchange(target: SocketAddr, payload: &[u8], timeout: Duration) -> Result<u128, String> {
    let mut pacer = PacketPacer::new(MAX_RATE).map_err(|error| error.to_string())?;
    tcp_exchange_paced(target, payload, timeout, &mut pacer)
}

pub fn tcp_exchange_paced(target: SocketAddr, payload: &[u8], timeout: Duration, pacer: &mut PacketPacer) -> Result<u128, String> {
    pacer.wait(1).map_err(|error| error.to_string())?;
    let start = Instant::now();
    let mut stream = TcpStream::connect_timeout(&target, timeout).map_err(|error| format!("{error}"))?;
    stream.set_read_timeout(Some(timeout)).map_err(|error| format!("set read timeout: {error}"))?;
    stream.set_write_timeout(Some(timeout)).map_err(|error| format!("set write timeout: {error}"))?;
    pacer.wait(1).map_err(|error| error.to_string())?;
    stream.write_all(payload).map_err(|error| format!("write TCP probe: {error}"))?;
    let mut response = vec![0; payload.len()];
    stream.read_exact(&mut response).map_err(|error| format!("read TCP reply: {error}"))?;
    if response != payload {
        return Err("TCP reply payload mismatch".into());
    }
    Ok(start.elapsed().as_millis())
}

pub fn json_quote(value: &str) -> String {
    let mut output = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => output.push_str(&format!("\\u{:04x}", character as u32)),
            character => output.push(character),
        }
    }
    output.push('"');
    output
}

pub fn responder_tcp(mut stream: TcpStream, timeout: Duration) -> Result<(), String> {
    stream.set_read_timeout(Some(timeout)).map_err(|error| format!("set read timeout: {error}"))?;
    stream.set_write_timeout(Some(timeout)).map_err(|error| format!("set write timeout: {error}"))?;
    let mut buffer = [0u8; 9];
    stream.read_exact(&mut buffer).map_err(|error| format!("read request: {error}"))?;
    responder_packet_pace()?;
    stream.write_all(&buffer).map_err(|error| format!("write response: {error}"))?;
    stream.flush().map_err(|error| format!("flush response: {error}"))?;
    Ok(())
}

pub fn responder_udp(socket: &UdpSocket, timeout: Duration, expected: &[u8]) -> Result<(), String> {
    socket.set_read_timeout(Some(timeout)).map_err(|error| format!("set UDP timeout: {error}"))?;
    let mut buffer = [0u8; 256];
    let (count, peer) = socket.recv_from(&mut buffer).map_err(|error| format!("receive UDP request: {error}"))?;
    if &buffer[..count] == expected {
        responder_packet_pace()?;
        socket.send_to(&buffer[..count], peer).map_err(|error| format!("send UDP reply: {error}"))?;
    } else if count >= 12 && buffer[2] & 0x80 == 0 {
        responder_packet_pace()?;
        let mut response = buffer[..count].to_vec();
        response[2] |= 0x80;
        socket.send_to(&response, peer).map_err(|error| format!("send DNS test reply: {error}"))?;
    }
    Ok(())
}
