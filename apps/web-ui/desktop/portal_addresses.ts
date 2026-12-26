// SPDX-License-Identifier: MIT OR Apache-2.0
// portal_info publishes https origins as a Rust SocketAddr, including brackets
// around IPv6. Never reinterpret a hostname, path or userinfo as a LAN address.
import { isLanOrLoopbackIp } from "../shared/schemas.js";
import type { PortalSnapshot } from "../shared/schemas.js";

export function portalOrigins(urls: readonly string[], port?: number | null) {
  const origins = [];
  for (const url of new Set(urls)) {
    const parts = /^https:\/\/(\[([\da-fA-F:]+)\]|([\d.]+)):([1-9]\d{0,4})$/.exec(url);
    if (!parts?.[1]) continue;
    const [, , v6, v4, rawPort] = parts;
    const ip = v6 ?? v4;
    const actual = Number(rawPort);
    // Loopback is the phone itself. A LAN v6 origin must be ULA or link-local,
    // never IPv4-mapped (including mapped loopback).
    if (!ip || !isLanOrLoopbackIp(ip) || (v6 ? !/^f/i.test(v6) : ip.startsWith("127."))) continue;
    if (actual < 1024 || actual > 65535 || (port !== undefined && actual !== port)) continue;
    origins.push({ url, host: parts[1] });
  }
  return origins;
}

export function portalAddresses(portal: PortalSnapshot, nowMs: number) {
  const origins = portal.running ? portalOrigins(portal.urls, portal.port) : [];
  const https = origins.map(({ url }) => url);
  if (!portal.compat_enabled) return { https, active: https, pin: portal.running ? portal.current_pin : null };

  const port = portal.compat_port;
  const valid = port !== null && port >= 1024 && port <= 65535 && Number.isInteger(port) &&
    port !== portal.port && Number(portal.compat_expires_at_ms) > nowMs;
  const active = valid ? origins.map(({ host }) => "http://" + host + ":" + port) : [];
  const pin = active.length > 0 && portal.compat_pin !== portal.current_pin ? portal.compat_pin : null;
  return { https, active, pin };
}
