// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure TypeScript GYR1- relay invite encoder/decoder (DEC-026 B9, zero npm deps).
// Never includes raw invite strings, ticket_id, or mac_hex in thrown error messages.

import { isDecimalU64, isLanOrLoopbackIp } from "./schemas";

const PREFIX = "GYR1-";
const MAX_DECODED_BYTES = 1024;
const MAX_B64_CHARS = 1366;
const MAX_RELAY_ADDR_BYTES = 64;
const HEX32_RE = /^[0-9a-f]{32}$/;
const HEX64_RE = /^[0-9a-f]{64}$/;
const B64URL_NOPAD_RE = /^[A-Za-z0-9\-_]+$/;

const B64URL_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const B64URL_LOOKUP = new Int16Array(128).fill(-1);
for (let i = 0; i < B64URL_ALPHABET.length; i += 1) {
  B64URL_LOOKUP[B64URL_ALPHABET.charCodeAt(i)] = i;
}

const UTF8_ENCODER = new TextEncoder();
const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

export type RelayInviteRole = "sender" | "receiver";

export interface RelayInvitePayload {
  relay_addr: string;
  session_id: string;
  ticket_id: string;
  role: RelayInviteRole;
  expires_at_ms: string;
  mac_hex: string;
}

export class RelayInviteFormatError extends Error {
  constructor() {
    super("邀请码格式无效");
    this.name = "RelayInviteFormatError";
  }
}

function encodeBase64UrlNoPad(bytes: Uint8Array): string {
  let out = "";
  let i = 0;
  for (; i + 2 < bytes.length; i += 3) {
    const b0 = bytes[i] ?? 0;
    const b1 = bytes[i + 1] ?? 0;
    const b2 = bytes[i + 2] ?? 0;
    const n = (b0 << 16) | (b1 << 8) | b2;
    out +=
      (B64URL_ALPHABET[(n >> 18) & 63] ?? "") +
      (B64URL_ALPHABET[(n >> 12) & 63] ?? "") +
      (B64URL_ALPHABET[(n >> 6) & 63] ?? "") +
      (B64URL_ALPHABET[n & 63] ?? "");
  }
  const rem = bytes.length - i;
  if (rem === 1) {
    const n = (bytes[i] ?? 0) << 16;
    out += (B64URL_ALPHABET[(n >> 18) & 63] ?? "") + (B64URL_ALPHABET[(n >> 12) & 63] ?? "");
  } else if (rem === 2) {
    const n = ((bytes[i] ?? 0) << 16) | ((bytes[i + 1] ?? 0) << 8);
    out +=
      (B64URL_ALPHABET[(n >> 18) & 63] ?? "") +
      (B64URL_ALPHABET[(n >> 12) & 63] ?? "") +
      (B64URL_ALPHABET[(n >> 6) & 63] ?? "");
  }
  return out;
}

function decodeBase64UrlNoPad(input: string): Uint8Array {
  if (input.length === 0 || input.length > MAX_B64_CHARS || !B64URL_NOPAD_RE.test(input)) {
    throw new RelayInviteFormatError();
  }
  const rem = input.length % 4;
  if (rem === 1) {
    throw new RelayInviteFormatError();
  }
  const outLen = Math.floor((input.length * 3) / 4);
  if (outLen > MAX_DECODED_BYTES) {
    throw new RelayInviteFormatError();
  }
  const out = new Uint8Array(outLen);
  let outIdx = 0;
  let i = 0;
  const val = (idx: number): number => {
    const code = input.charCodeAt(idx);
    const v = code < 128 ? (B64URL_LOOKUP[code] ?? -1) : -1;
    if (v < 0) {
      throw new RelayInviteFormatError();
    }
    return v;
  };
  for (; i + 3 < input.length; i += 4) {
    const n = (val(i) << 18) | (val(i + 1) << 12) | (val(i + 2) << 6) | val(i + 3);
    out[outIdx] = (n >> 16) & 0xff;
    out[outIdx + 1] = (n >> 8) & 0xff;
    out[outIdx + 2] = n & 0xff;
    outIdx += 3;
  }
  if (rem === 2) {
    const n0 = val(i);
    const n1 = val(i + 1);
    if ((n1 & 0x0f) !== 0) {
      throw new RelayInviteFormatError();
    }
    out[outIdx] = ((n0 << 2) | (n1 >> 4)) & 0xff;
  } else if (rem === 3) {
    const n0 = val(i);
    const n1 = val(i + 1);
    const n2 = val(i + 2);
    if ((n2 & 0x03) !== 0) {
      throw new RelayInviteFormatError();
    }
    out[outIdx] = ((n0 << 2) | (n1 >> 4)) & 0xff;
    out[outIdx + 1] = (((n1 & 0x0f) << 4) | (n2 >> 2)) & 0xff;
  }
  return out;
}

function isLanOrLoopbackSocketAddr(addr: string): boolean {
  if (UTF8_ENCODER.encode(addr).byteLength > MAX_RELAY_ADDR_BYTES) {
    return false;
  }
  let host: string;
  let portStr: string;
  if (addr.startsWith("[")) {
    const closeIdx = addr.indexOf("]:");
    if (closeIdx <= 1) {
      return false;
    }
    host = addr.slice(1, closeIdx);
    portStr = addr.slice(closeIdx + 2);
    if (!host.includes(":")) {
      return false;
    }
  } else {
    const colonIdx = addr.lastIndexOf(":");
    if (colonIdx <= 0) {
      return false;
    }
    host = addr.slice(0, colonIdx);
    portStr = addr.slice(colonIdx + 1);
    if (host.includes(":")) {
      return false;
    }
  }
  if (!/^[1-9][0-9]{0,4}$/.test(portStr)) {
    return false;
  }
  const port = Number(portStr);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    return false;
  }
  return isLanOrLoopbackIp(host);
}

function validatePayloadFields(obj: Record<string, unknown>): RelayInvitePayload {
  const keys = Object.keys(obj);
  if (keys.length !== 6) {
    throw new RelayInviteFormatError();
  }
  const { relay_addr, session_id, ticket_id, role, expires_at_ms, mac_hex } = obj;
  if (
    typeof relay_addr !== "string" ||
    typeof session_id !== "string" ||
    typeof ticket_id !== "string" ||
    typeof role !== "string" ||
    typeof expires_at_ms !== "string" ||
    typeof mac_hex !== "string"
  ) {
    throw new RelayInviteFormatError();
  }
  if (!isLanOrLoopbackSocketAddr(relay_addr)) {
    throw new RelayInviteFormatError();
  }
  if (!HEX32_RE.test(session_id) || /^0{32}$/.test(session_id)) {
    throw new RelayInviteFormatError();
  }
  if (!HEX32_RE.test(ticket_id)) {
    throw new RelayInviteFormatError();
  }
  if (role !== "sender" && role !== "receiver") {
    throw new RelayInviteFormatError();
  }
  if (!isDecimalU64(expires_at_ms)) {
    throw new RelayInviteFormatError();
  }
  if (!HEX64_RE.test(mac_hex)) {
    throw new RelayInviteFormatError();
  }
  return { relay_addr, session_id, ticket_id, role, expires_at_ms, mac_hex };
}

export function encodeRelayInvite(payload: RelayInvitePayload): string {
  const validated = validatePayloadFields({
    relay_addr: payload.relay_addr,
    session_id: payload.session_id,
    ticket_id: payload.ticket_id,
    role: payload.role,
    expires_at_ms: payload.expires_at_ms,
    mac_hex: payload.mac_hex,
  });
  const compactJson = JSON.stringify({
    relay_addr: validated.relay_addr,
    session_id: validated.session_id,
    ticket_id: validated.ticket_id,
    role: validated.role,
    expires_at_ms: validated.expires_at_ms,
    mac_hex: validated.mac_hex,
  });
  const bytes = UTF8_ENCODER.encode(compactJson);
  if (bytes.byteLength > MAX_DECODED_BYTES) {
    throw new RelayInviteFormatError();
  }
  return `${PREFIX}${encodeBase64UrlNoPad(bytes)}`;
}

export function decodeRelayInvite(raw: string): RelayInvitePayload {
  const trimmed = raw.trim();
  if (!trimmed.startsWith(PREFIX)) {
    throw new RelayInviteFormatError();
  }
  const encoded = trimmed.slice(PREFIX.length);
  const bytes = decodeBase64UrlNoPad(encoded);
  let text: string;
  try {
    text = UTF8_DECODER.decode(bytes);
  } catch {
    throw new RelayInviteFormatError();
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new RelayInviteFormatError();
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new RelayInviteFormatError();
  }
  return validatePayloadFields(parsed as Record<string, unknown>);
}

export function toJoinRelayCommand(payload: RelayInvitePayload): {
  type: "join_relay";
  relay_addr: string;
  pairing_id: string;
  ticket_id: string;
  role: RelayInviteRole;
  expires_at_ms: string;
  mac_hex: string;
} {
  return {
    type: "join_relay",
    relay_addr: payload.relay_addr,
    pairing_id: payload.session_id,
    ticket_id: payload.ticket_id,
    role: payload.role,
    expires_at_ms: payload.expires_at_ms,
    mac_hex: payload.mac_hex,
  };
}
