# P0-A Campus Net Probe (Phase 0 prototype)

SPDX-License-Identifier: MIT OR Apache-2.0. This is an authorized, fixed-endpoint measurement tool—not a scanner and not a network-policy detector. Only run between personally owned or lab-authorized devices on explicitly authorized campus segments.

## Offline build

From this directory, using the isolated toolchain and Cargo home (replace nothing in these commands):

```sh
PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home \
CARGO_NET_OFFLINE=true cargo build --offline --locked --release --bins
```

The only external crate is `socket2 = 0.6.7` (MIT OR Apache-2.0), already present in the isolated Cargo cache; its Unix dependency `libc = 0.2.191` is also cache-resident. See `DEPENDENCIES.json`. `responder` and `prober` are separate CLI binaries in this independent Cargo workspace.

## Campus two-endpoint runbook

1. Obtain permission for both devices, locations, subnet, and measurement window. Do not probe outside the assigned scope or attempt to bypass a captive portal.
2. On a wired, authorized responder, select its campus LAN address and start the fixed Phase 0 service ports:

   ```sh
   ./target/release/responder --bind 192.0.2.10 --tcp-ports 35100,443 --udp-ports 45678,5353,45679 --timeout-ms 800
   ```

   Replace `192.0.2.10` with the responder's actual authorized campus address. `--bind` must be a specific unicast interface address; unspecified (`0.0.0.0`/`::`) and multicast binds are rejected. Ports are explicit and no system firewall changes are performed. Responder waits for requests. Port 443 must be available to bind; if an existing service owns it, do not stop that service—use a separately authorized test port and record the deviation.

3. On the wireless prober, specify the responder's numeric IP. Choose the NET row matching actual locations and export both JSON and Markdown:

   ```sh
   ./target/release/prober --target 192.0.2.10 --ipv4-target 192.0.2.10 --scenario NET-02 --rate 32 --timeout-ms 800 \
     --operator "operator name" --evidence "lab-log/NET-02-2026-12-18.txt" \
     --json-out NET-02.json --markdown-out NET-02.md
   ```

   Use NET-01 through NET-06 only when that location pairing genuinely applies. The tool does not infer AP/VLAN boundaries.

## Safety and measurement bounds

- All destination IPs are explicit numeric IPs; the tool does not resolve hostnames, discover peers, enumerate ports, or contact a public service by default. The normal probe set is the two declared TCP ports plus UDP broadcast discovery (45678), mDNS (5353), and UDP echo (explicit responder port, default 45679). No port range is accepted.
- Rate accepts 1..N and is clamped to at most 32 packets/second; the implementation may run below that cap to account for kernel TCP/UDP overhead. Each Prober reserves a conservative packet-time budget before every probe transaction (TCP reserves 32 slots for handshake/data/ack/echo overhead; UDP reserves 8 slots for request/reply and transport overhead); the initial packet is delayed by at least one interval, and no transaction starts without its reservation. Responder independently paces its local reply path to no more than 16 response transactions/second, with at least 62.5 ms between TCP echo writes or UDP echo datagrams. Incoming bursts are not buffered for later replies: excess traffic may time out. Because inbound requests are controlled by the remote sender, the receiving endpoint cannot prevent that sender from transmitting faster; the hard local guarantee is Prober's outbound pacing. The rate cap does not claim to police an external peer. The configured upper bound is a cap, not a target. Each connect/read has a timeout clamped to 5,000 ms; default is 800 ms. TCP probes send only the fixed `GY-P0A-v1` token and count success only when the same bytes are echoed; this avoids treating a proxy's bare handshake as an application response. A failed/expired probe reports the explicit socket error and is not a diagnosis.
- UDP source port is only the local socket port. Without an independently observed remote mapping, NAT behavior is reported `unknown` or “external mapping not measured”; no NAT type is inferred.
- mDNS uses an IPv4 DNS question to 224.0.0.251:5353; only a DNS response is counted. Lack of a response does not prove multicast filtering. IPv6 target reachability is a separately supplied `--ipv6-target` unicast TCP check; IPv6 multicast mDNS transport is not implemented in this prototype.
- IPv4 address labeling is a candidate classification (private, shared CGNAT range, link-local, public candidate, etc.), not proof of campus ownership. IPv6 global unicast is not proof of an on-campus route.
- Traceroute is not run by this prototype. `--trace-readonly` is explicitly rejected; if an operator separately runs an authorized `traceroute`/`tracepath`, attach the captured output to evidence and keep silent hops unknown. Visible hops do not prove physical containment; hidden hops, tunnels, asymmetry, and policy remain unknown.

## Report interpretation and §1.2

The JSON includes `ipv4Unicast`, `ipv6Unicast`, `udpBroadcastDiscovery`, `mdns5353`, `tcp35100`, `tcp443`, `udpEchoNat`, and `r3`. The Markdown output is a table-row fragment for §1.2. Paste only into the matching NET-01..06 row after the operator fills the location pairing, cable/Wi-Fi facts, common reachable peer/server permissions, and supporting evidence. Merge six per-scenario JSON objects into a report shaped as `{\"operator\":\"...\",\"testedAt\":\"...\",\"evidence\":[\"...\"],\"scenarios\":[...six objects...]}` for `P0-A.py --survey-report PATH`. Review each result against the actual setup before accepting it.

Every outcome separates **已证事实** (what this exact probe observed), **可能原因** (non-exclusive possibilities), and **未知**. When no probe receives a response, `r3.classification` is O5-style `unknown_no_reachable_observed`; it means only that no path was observed among the authorized explicit tests. It does not claim AP isolation, physical in-campus routing, or absence of hidden/unmeasured paths. Never convert a timeout into a policy conclusion.

## Local self-test

A self-test creates TCP and UDP echo endpoints on `127.0.0.1` and probes only those endpoints; it never uses campus or public destinations:

```sh
./target/release/prober --loopback-test --rate 32 --timeout-ms 300 \
  --json-out target/phase0/p0-a-loopback.json \
  --markdown-out target/phase0/p0-a-loopback.md
```

The checker separately exercises a long-running Responder plus a Prober against explicitly selected loopback ports (`--loopback-peer`); this self-test is local-only and does not select a campus address. This does not qualify as campus evidence, NET-01..06 completion, or a P0-A Pass.
