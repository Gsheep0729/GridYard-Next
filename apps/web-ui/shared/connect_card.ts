// SPDX-License-Identifier: MIT OR Apache-2.0
// GY1- connect card encoder/decoder per docs/specs/01 Appendix A (DEC-024 B5).
// Pure TypeScript, zero external dependencies, IEEE 802.3 CRC-32 typo detection only.

import { dtoTargetSchema } from "./schemas.js";
import type { DtoTarget } from "./schemas.js";

export const CARD_PREFIX = "GY1-" as const;
export const CARD_VERSION = 0x01;
export const CARD_MIN_BYTES = 46;
export const CARD_MAX_BYTES = 141;
export const CARD_MIN_CHARS = 78;
export const CARD_MAX_CHARS = 230;
export const CARD_MAX_ADDRS = 4;
export const CARD_MAX_NAME_BYTES = 32;

const CROCKFORD_ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CROCKFORD_DECODE = buildDecodeTable();
const CRC32_TABLE = buildCrc32Table();
const HEX64_RE = /^[0-9a-f]{64}$/;
const UTF8_ENCODER = new TextEncoder();
const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

export interface ConnectCardPayload {
  readonly peer_id: string;
  readonly tcp_port: number;
  readonly addresses: readonly string[];
  readonly device_name: string;
}

export interface DecodedConnectCard {
  readonly version: number;
  readonly peer_id: string;
  readonly tcp_port: number;
  readonly addresses: readonly string[];
  readonly device_name: string;
  readonly target: DtoTarget;
}

function buildDecodeTable(): ReadonlyMap<string, number> {
  const table = new Map<string, number>();
  for (let i = 0; i < CROCKFORD_ALPHABET.length; i += 1) {
    const ch = CROCKFORD_ALPHABET.charAt(i);
    table.set(ch, i);
  }
  table.set("I", 1);
  table.set("L", 1);
  table.set("O", 0);
  return table;
}

function buildCrc32Table(): Uint32Array {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i += 1) {
    let c = i;
    for (let j = 0; j < 8; j += 1) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
}

function crc32Ieee(bytes: Uint8Array, length: number): number {
  let crc = 0xffffffff;
  for (let i = 0; i < length; i += 1) {
    const b = bytes[i] ?? 0;
    const entry = CRC32_TABLE[(crc ^ b) & 0xff] ?? 0;
    crc = (entry ^ (crc >>> 8)) >>> 0;
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function encodeCrockfordBase32(bytes: Uint8Array): string {
  let out = "";
  let buffer = 0;
  let bits = 0;
  for (let i = 0; i < bytes.length; i += 1) {
    buffer = (buffer << 8) | (bytes[i] ?? 0);
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      out += CROCKFORD_ALPHABET.charAt((buffer >>> bits) & 0x1f);
      buffer &= (1 << bits) - 1;
    }
  }
  if (bits > 0) {
    out += CROCKFORD_ALPHABET.charAt((buffer << (5 - bits)) & 0x1f);
  }
  return out;
}

function decodeCrockfordBase32(text: string): Uint8Array {
  if (text.length === 0) {
    throw new Error("Connect card payload is empty.");
  }
  const values: number[] = [];
  for (let i = 0; i < text.length; i += 1) {
    const raw = text.charAt(i);
    if (raw === "-" || raw === " " || raw === "\t" || raw === "\r" || raw === "\n") {
      continue;
    }
    const upper = raw.toUpperCase();
    const mapped = CROCKFORD_DECODE.get(upper);
    if (mapped === undefined) {
      throw new Error(`Invalid Crockford Base32 character: ${raw}`);
    }
    values.push(mapped);
  }
  const totalBits = values.length * 5;
  const extraBits = totalBits % 8;
  if (extraBits >= 5) {
    throw new Error("Invalid Base32 trailing character count.");
  }
  const outLen = Math.floor(totalBits / 8);
  const out = new Uint8Array(outLen);
  let buffer = 0;
  let bits = 0;
  let cursor = 0;
  for (const val of values) {
    buffer = (buffer << 5) | val;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      out[cursor] = (buffer >>> bits) & 0xff;
      cursor += 1;
      buffer &= (1 << bits) - 1;
    }
  }
  if (bits > 0 && buffer !== 0) {
    throw new Error("Connect card has non-zero trailing padding bits.");
  }
  return out;
}

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
  }
  return false;
}

function parseIpv4Bytes(addr: string): Uint8Array | null {
  const parts = addr.split(".");
  if (parts.length !== 4) {
    return null;
  }
  const out = new Uint8Array(4);
  for (let i = 0; i < 4; i += 1) {
    const part = parts[i] ?? "";
    if (!/^(?:0|[1-9][0-9]{0,2})$/.test(part)) {
      return null;
    }
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) {
      return null;
    }
    out[i] = n;
  }
  return out;
}

function parseIpv6Bytes(addr: string): Uint8Array | null {
  if (!addr.includes(":") || addr.includes("[") || addr.includes("]") || addr.includes("%")) {
    return null;
  }
  if (/[^0-9a-fA-F:.]/.test(addr)) {
    return null;
  }
  const halves = addr.split("::");
  if (halves.length > 2) {
    return null;
  }
  const parseSide = (segment: string): number[] | null => {
    if (segment === "") {
      return [];
    }
    const words: number[] = [];
    const parts = segment.split(":");
    for (let i = 0; i < parts.length; i += 1) {
      const part = parts[i] ?? "";
      if (part.includes(".")) {
        if (i !== parts.length - 1) {
          return null;
        }
        const v4 = parseIpv4Bytes(part);
        if (v4 === null) {
          return null;
        }
        words.push(((v4[0] ?? 0) << 8) | (v4[1] ?? 0), ((v4[2] ?? 0) << 8) | (v4[3] ?? 0));
      } else if (/^[0-9a-fA-F]{1,4}$/.test(part)) {
        words.push(Number.parseInt(part, 16));
      } else {
        return null;
      }
    }
    return words;
  };
  const left = parseSide(halves[0] ?? "");
  if (left === null) {
    return null;
  }
  let words: number[];
  if (halves.length === 1) {
    if (left.length !== 8) {
      return null;
    }
    words = left;
  } else {
    const right = parseSide(halves[1] ?? "");
    if (right === null || left.length + right.length >= 8) {
      return null;
    }
    words = [...left, ...new Array<number>(8 - left.length - right.length).fill(0), ...right];
  }
  const out = new Uint8Array(16);
  for (let i = 0; i < 8; i += 1) {
    const word = words[i] ?? 0;
    out[i * 2] = (word >>> 8) & 0xff;
    out[i * 2 + 1] = word & 0xff;
  }
  return out;
}

function isAllowedCardIpv4(bytes: Uint8Array): boolean {
  const a = bytes[0] ?? 0;
  const b = bytes[1] ?? 0;
  if (a === 100 && (b & 0xc0) === 64) {
    return false;
  }
  if (a === 198 && (b & 0xfe) === 18) {
    return false;
  }
  if (a === 127 || a === 0 || a >= 224) {
    return false;
  }
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 169 && b === 254);
}

function isAllowedCardIpv6(bytes: Uint8Array): boolean {
  let allZero = true;
  for (let i = 0; i < 16; i += 1) {
    if ((bytes[i] ?? 0) !== 0) {
      allZero = false;
      break;
    }
  }
  if (allZero) {
    return false;
  }
  const b0 = bytes[0] ?? 0;
  const b1 = bytes[1] ?? 0;
  // Reject loopback (::1), multicast (ff00::/8), and IPv4-mapped IPv6 (::ffff:0:0/96).
  const isLoopback = bytes.slice(0, 15).every((v) => v === 0) && bytes[15] === 1;
  if (isLoopback || b0 === 0xff) {
    return false;
  }
  const isMappedV4 =
    bytes.slice(0, 10).every((v) => v === 0) && bytes[10] === 0xff && bytes[11] === 0xff;
  if (isMappedV4) {
    return false;
  }
  const w0 = (b0 << 8) | b1;
  return (w0 & 0xfe00) === 0xfc00 || (w0 & 0xffc0) === 0xfe80;
}

function formatIpv4Bytes(bytes: Uint8Array, offset: number): string {
  return `${bytes[offset] ?? 0}.${bytes[offset + 1] ?? 0}.${bytes[offset + 2] ?? 0}.${bytes[offset + 3] ?? 0}`;
}

function formatIpv6Bytes(bytes: Uint8Array, offset: number): string {
  const words: number[] = [];
  for (let i = 0; i < 8; i += 1) {
    const hi = bytes[offset + i * 2] ?? 0;
    const lo = bytes[offset + i * 2 + 1] ?? 0;
    words.push((hi << 8) | lo);
  }
  let bestStart = -1;
  let bestLen = 0;
  let curStart = -1;
  let curLen = 0;
  for (let i = 0; i < 8; i += 1) {
    if (words[i] === 0) {
      if (curStart === -1) {
        curStart = i;
        curLen = 1;
      } else {
        curLen += 1;
      }
      if (curLen > bestLen) {
        bestStart = curStart;
        bestLen = curLen;
      }
    } else {
      curStart = -1;
      curLen = 0;
    }
  }
  if (bestLen < 2) {
    return words.map((w) => w.toString(16)).join(":");
  }
  const left = words.slice(0, bestStart).map((w) => w.toString(16)).join(":");
  const right = words.slice(bestStart + bestLen).map((w) => w.toString(16)).join(":");
  return `${left}::${right}`;
}

function bytesToHex(bytes: Uint8Array, offset: number, length: number): string {
  let hex = "";
  for (let i = 0; i < length; i += 1) {
    hex += (bytes[offset + i] ?? 0).toString(16).padStart(2, "0");
  }
  return hex;
}

function hex64ToBytes(hex: string): Uint8Array {
  if (!HEX64_RE.test(hex)) {
    throw new Error("Connect card peer_id must be 64 lowercase hex characters.");
  }
  const out = new Uint8Array(32);
  for (let i = 0; i < 32; i += 1) {
    out[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function bytesKey(family: number, raw: Uint8Array): string {
  return `${family}:${bytesToHex(raw, 0, raw.length)}`;
}

export function encodeCard(payload: ConnectCardPayload): string {
  const peerIdBytes = hex64ToBytes(payload.peer_id);
  if (!Number.isInteger(payload.tcp_port) || payload.tcp_port < 1 || payload.tcp_port > 65535) {
    throw new RangeError("Connect card tcp_port must be an integer between 1 and 65535.");
  }
  if (hasControlChar(payload.device_name)) {
    throw new Error("Connect card device_name must not contain control characters.");
  }
  const nameBytes = UTF8_ENCODER.encode(payload.device_name);
  if (nameBytes.byteLength > CARD_MAX_NAME_BYTES) {
    throw new RangeError(`Connect card device_name must be <= ${CARD_MAX_NAME_BYTES} UTF-8 bytes.`);
  }

  const uniqueAddrs: Array<{ family: number; raw: Uint8Array }> = [];
  const seen = new Set<string>();
  for (const addr of payload.addresses) {
    const v4 = parseIpv4Bytes(addr);
    if (v4 !== null) {
      if (!isAllowedCardIpv4(v4)) {
        throw new Error(`Connect card rejects disallowed IPv4 address: ${addr}`);
      }
      const key = bytesKey(0x04, v4);
      if (!seen.has(key)) {
        seen.add(key);
        uniqueAddrs.push({ family: 0x04, raw: v4 });
      }
      continue;
    }
    const v6 = parseIpv6Bytes(addr);
    if (v6 !== null) {
      if (!isAllowedCardIpv6(v6)) {
        throw new Error(`Connect card rejects disallowed IPv6 address: ${addr}`);
      }
      const key = bytesKey(0x06, v6);
      if (!seen.has(key)) {
        seen.add(key);
        uniqueAddrs.push({ family: 0x06, raw: v6 });
      }
      continue;
    }
    throw new Error(`Connect card address must be a valid IP literal: ${addr}`);
  }

  if (uniqueAddrs.length < 1 || uniqueAddrs.length > CARD_MAX_ADDRS) {
    throw new RangeError(`Connect card must contain between 1 and ${CARD_MAX_ADDRS} unique addresses.`);
  }

  const addrTotalBytes = uniqueAddrs.reduce((sum, entry) => sum + 1 + entry.raw.length, 0);
  const totalBytes = 1 + 32 + 2 + 1 + addrTotalBytes + 1 + nameBytes.byteLength + 4;
  if (totalBytes < CARD_MIN_BYTES || totalBytes > CARD_MAX_BYTES) {
    throw new RangeError(`Connect card binary length out of range: ${totalBytes}`);
  }

  const buffer = new Uint8Array(totalBytes);
  let cursor = 0;
  buffer[cursor] = CARD_VERSION;
  cursor += 1;
  buffer.set(peerIdBytes, cursor);
  cursor += 32;
  buffer[cursor] = (payload.tcp_port >>> 8) & 0xff;
  buffer[cursor + 1] = payload.tcp_port & 0xff;
  cursor += 2;
  buffer[cursor] = uniqueAddrs.length;
  cursor += 1;
  for (const entry of uniqueAddrs) {
    buffer[cursor] = entry.family;
    cursor += 1;
    buffer.set(entry.raw, cursor);
    cursor += entry.raw.length;
  }
  buffer[cursor] = nameBytes.byteLength;
  cursor += 1;
  buffer.set(nameBytes, cursor);
  cursor += nameBytes.byteLength;

  const crc = crc32Ieee(buffer, cursor);
  buffer[cursor] = (crc >>> 24) & 0xff;
  buffer[cursor + 1] = (crc >>> 16) & 0xff;
  buffer[cursor + 2] = (crc >>> 8) & 0xff;
  buffer[cursor + 3] = crc & 0xff;

  const encoded = `${CARD_PREFIX}${encodeCrockfordBase32(buffer)}`;
  if (encoded.length < CARD_MIN_CHARS || encoded.length > CARD_MAX_CHARS) {
    throw new RangeError(`Connect card encoded length out of range: ${encoded.length}`);
  }
  return encoded;
}

export function decodeCard(text: string): DecodedConnectCard {
  if (typeof text !== "string") {
    throw new Error("Connect card input must be a string.");
  }
  const trimmed = text.trim();
  if (trimmed.length < 4 || trimmed.slice(0, 4).toUpperCase() !== CARD_PREFIX) {
    throw new Error("Connect card must start with GY1- prefix.");
  }
  const bytes = decodeCrockfordBase32(trimmed.slice(4));
  if (bytes.length < CARD_MIN_BYTES || bytes.length > CARD_MAX_BYTES) {
    throw new RangeError(`Connect card binary length must be ${CARD_MIN_BYTES}..=${CARD_MAX_BYTES} bytes.`);
  }
  const payloadEnd = bytes.length - 4;
  const expectedCrc = crc32Ieee(bytes, payloadEnd);
  const actualCrc =
    (((bytes[payloadEnd] ?? 0) << 24) |
      ((bytes[payloadEnd + 1] ?? 0) << 16) |
      ((bytes[payloadEnd + 2] ?? 0) << 8) |
      (bytes[payloadEnd + 3] ?? 0)) >>>
    0;
  if (actualCrc !== expectedCrc) {
    throw new Error("Connect card CRC-32 checksum mismatch.");
  }

  let cursor = 0;
  const version = bytes[cursor] ?? 0;
  cursor += 1;
  if (version !== CARD_VERSION) {
    throw new Error(`Unsupported connect card version: ${version}`);
  }
  const peer_id = bytesToHex(bytes, cursor, 32);
  cursor += 32;
  const tcp_port = ((bytes[cursor] ?? 0) << 8) | (bytes[cursor + 1] ?? 0);
  cursor += 2;
  if (tcp_port < 1 || tcp_port > 65535) {
    throw new Error(`Invalid connect card tcp_port: ${tcp_port}`);
  }
  const addrCount = bytes[cursor] ?? 0;
  cursor += 1;
  if (addrCount < 1 || addrCount > CARD_MAX_ADDRS) {
    throw new Error(`Invalid connect card addr_count: ${addrCount}`);
  }

  const addresses: string[] = [];
  const seen = new Set<string>();
  for (let i = 0; i < addrCount; i += 1) {
    if (cursor >= payloadEnd) {
      throw new Error("Connect card truncated while reading address.");
    }
    const family = bytes[cursor] ?? 0;
    cursor += 1;
    if (family === 0x04) {
      if (cursor + 4 > payloadEnd) {
        throw new Error("Connect card truncated while reading IPv4 address.");
      }
      const raw = bytes.subarray(cursor, cursor + 4);
      if (!isAllowedCardIpv4(raw)) {
        throw new Error("Connect card contains disallowed IPv4 address.");
      }
      const key = bytesKey(0x04, raw);
      if (seen.has(key)) {
        throw new Error("Connect card contains duplicate IPv4 address.");
      }
      seen.add(key);
      addresses.push(formatIpv4Bytes(bytes, cursor));
      cursor += 4;
    } else if (family === 0x06) {
      if (cursor + 16 > payloadEnd) {
        throw new Error("Connect card truncated while reading IPv6 address.");
      }
      const raw = bytes.subarray(cursor, cursor + 16);
      if (!isAllowedCardIpv6(raw)) {
        throw new Error("Connect card contains disallowed IPv6 address.");
      }
      const key = bytesKey(0x06, raw);
      if (seen.has(key)) {
        throw new Error("Connect card contains duplicate IPv6 address.");
      }
      seen.add(key);
      addresses.push(formatIpv6Bytes(bytes, cursor));
      cursor += 16;
    } else {
      throw new Error(`Invalid connect card address family: ${family}`);
    }
  }

  if (cursor >= payloadEnd) {
    throw new Error("Connect card truncated while reading name_len.");
  }
  const nameLen = bytes[cursor] ?? 0;
  cursor += 1;
  if (nameLen > CARD_MAX_NAME_BYTES || cursor + nameLen !== payloadEnd) {
    throw new Error("Connect card device_name length does not match frame length.");
  }
  let device_name: string;
  try {
    device_name = UTF8_DECODER.decode(bytes.subarray(cursor, cursor + nameLen));
  } catch {
    throw new Error("Connect card device_name is not valid UTF-8.");
  }
  if (hasControlChar(device_name)) {
    throw new Error("Connect card device_name contains control characters.");
  }

  const target = dtoTargetSchema.parse({ peer_id, addresses, tcp_port });
  return {
    version,
    peer_id,
    tcp_port,
    addresses,
    device_name,
    target,
  };
}
