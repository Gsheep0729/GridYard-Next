// SPDX-License-Identifier: MIT OR Apache-2.0
// Production Zod v4 contract schemas aligned with:
//   - crates/gridyard-core/tests/fixtures/core_dtos.v1.json (CoreCommand / CoreEvent, u64 decimal strings)
//   - crates/gridyard-proto/tests/fixtures/error_codes.v1.json (53 canonical codes)
//   - crates/gridyard-web-portal HTTP/WS wire contract (snake_case, decimal strings)
// Retires custom ipc_schemas.ts per DEC-021.

import { z } from "zod";
import { getErrorCatalogEntry } from "./error_catalog.js";

export const HTTP_COMPAT_CONFIRM_PHRASE =
  "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT" as const;

export const PIN_MAX_FAILURES = 5;
export const PIN_LOCK_DURATION_MS = 60_000;
export const COMPAT_HTTP_MAX_MS = 600_000;
export const SESSION_IDLE_TIMEOUT_MS = 900_000;
export const SESSION_ABSOLUTE_TIMEOUT_MS = 43_200_000;
export const MAX_CHAT_BODY_BYTES = 64 * 1024;
export const MAX_UPLOAD_BYTES = 4_000_000_000;
export const MAX_PEER_ALIAS_BYTES = 64;
export const MAX_KNOWN_PEERS = 500;

export const U64_MAX = 18_446_744_073_709_551_615n;

const HEX32_RE = /^[0-9a-f]{32}$/;
const HEX64_RE = /^[0-9a-f]{64}$/;
const DECIMAL_U64_RE = /^(?:0|[1-9][0-9]{0,19})$/;
const PIN6_RE = /^[0-9]{6}$/;
const CORRELATION_ID_RE = /^[A-Za-z0-9_-]{1,128}$/;
const UTF8_ENCODER = new TextEncoder();

function utf8ByteLength(value: string): number {
  return UTF8_ENCODER.encode(value).byteLength;
}

export function isDecimalU64(value: string): boolean {
  if (!DECIMAL_U64_RE.test(value)) {
    return false;
  }
  try {
    const parsed = BigInt(value);
    return parsed >= 0n && parsed <= U64_MAX;
  } catch {
    return false;
  }
}

export function isValidIpv4(value: string): boolean {
  const parts = value.split(".");
  if (parts.length !== 4) {
    return false;
  }
  for (const part of parts) {
    if (!/^(?:0|[1-9][0-9]{0,2})$/.test(part)) {
      return false;
    }
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) {
      return false;
    }
  }
  return true;
}

export function isValidIpv6(value: string): boolean {
  if (!value.includes(":") || value.includes("[") || value.includes("]")) {
    return false;
  }
  if (/[^0-9a-fA-F:.]/.test(value)) {
    return false;
  }
  const halves = value.split("::");
  if (halves.length > 2) {
    return false;
  }
  const checkGroups = (segment: string, allowIpv4Tail: boolean): number | null => {
    if (segment === "") {
      return 0;
    }
    const groups = segment.split(":");
    let count = 0;
    for (let i = 0; i < groups.length; i += 1) {
      const group = groups[i];
      if (group === undefined) {
        return null;
      }
      if (group.includes(".")) {
        if (!allowIpv4Tail || i !== groups.length - 1 || !isValidIpv4(group)) {
          return null;
        }
        count += 2;
      } else if (/^[0-9a-fA-F]{1,4}$/.test(group)) {
        count += 1;
      } else {
        return null;
      }
    }
    return count;
  };
  if (halves.length === 1) {
    return checkGroups(halves[0] ?? "", true) === 8;
  }
  const left = checkGroups(halves[0] ?? "", false);
  const right = checkGroups(halves[1] ?? "", true);
  if (left === null || right === null) {
    return false;
  }
  return left + right < 8;
}

export function isIpLiteral(value: string): boolean {
  return isValidIpv4(value) || isValidIpv6(value);
}

function parseIpv4Octets(value: string): [number, number, number, number] | null {
  if (!isValidIpv4(value)) {
    return null;
  }
  const parts = value.split(".").map(Number);
  if (parts.length !== 4) {
    return null;
  }
  const [a, b, c, d] = parts;
  if (a === undefined || b === undefined || c === undefined || d === undefined) {
    return null;
  }
  return [a, b, c, d];
}

function expandIpv6Words(value: string): number[] | null {
  if (!isValidIpv6(value)) {
    return null;
  }
  const halves = value.split("::");
  const parseSide = (segment: string): number[] | null => {
    if (segment === "") {
      return [];
    }
    const words: number[] = [];
    for (const part of segment.split(":")) {
      if (part.includes(".")) {
        const octets = parseIpv4Octets(part);
        if (octets === null) {
          return null;
        }
        words.push((octets[0] << 8) | octets[1], (octets[2] << 8) | octets[3]);
      } else {
        words.push(Number.parseInt(part, 16));
      }
    }
    return words;
  };
  const left = parseSide(halves[0] ?? "");
  if (left === null) {
    return null;
  }
  if (halves.length === 1) {
    return left.length === 8 ? left : null;
  }
  const right = parseSide(halves[1] ?? "");
  if (right === null) {
    return null;
  }
  const zeros = 8 - left.length - right.length;
  if (zeros <= 0) {
    return null;
  }
  return [...left, ...new Array<number>(zeros).fill(0), ...right];
}

// Rust prints IPv6 in its compressed form. Compare numeric words without
// resolving host names or treating different address families as equivalent.
export function sameIpLiteral(left: string, right: string): boolean {
  if (left === right) return isIpLiteral(left);
  const a = expandIpv6Words(left);
  const b = expandIpv6Words(right);
  return a !== null && b !== null && a.every((word, index) => word === b[index]);
}

function isAllowedIpv4LanOrLoopback(octets: [number, number, number, number]): boolean {
  const [a, b] = octets;
  if (a === 100 && (b & 0xc0) === 64) {
    return false;
  }
  if (a === 198 && (b & 0xfe) === 18) {
    return false;
  }
  return (
    a === 127 ||
    a === 10 ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 169 && b === 254)
  );
}

export function isLanOrLoopbackIp(value: string): boolean {
  const v4 = parseIpv4Octets(value);
  if (v4 !== null) {
    return isAllowedIpv4LanOrLoopback(v4);
  }
  const words = expandIpv6Words(value);
  if (words === null || words.length !== 8) {
    return false;
  }
  const [w0, w1, w2, w3, w4, w5, w6, w7] = words;
  if (
    w0 === undefined ||
    w1 === undefined ||
    w2 === undefined ||
    w3 === undefined ||
    w4 === undefined ||
    w5 === undefined ||
    w6 === undefined ||
    w7 === undefined
  ) {
    return false;
  }
  if (w0 === 0 && w1 === 0 && w2 === 0 && w3 === 0 && w4 === 0 && w5 === 0 && w6 === 0 && w7 === 1) {
    return true;
  }
  if (w0 === 0 && w1 === 0 && w2 === 0 && w3 === 0 && w4 === 0 && w5 === 0xffff) {
    return isAllowedIpv4LanOrLoopback([w6 >> 8, w6 & 0xff, w7 >> 8, w7 & 0xff]);
  }
  return (w0 & 0xfe00) === 0xfc00 || (w0 & 0xffc0) === 0xfe80;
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

export function isIpPortLiteral(value: string): boolean {
  if (value.startsWith("[")) {
    const closeIdx = value.indexOf("]:");
    if (closeIdx <= 1) {
      return false;
    }
    const host = value.slice(1, closeIdx);
    const portStr = value.slice(closeIdx + 2);
    return isValidIpv6(host) && isPortString(portStr, 1);
  }
  const colonIdx = value.lastIndexOf(":");
  if (colonIdx <= 0) {
    return false;
  }
  const host = value.slice(0, colonIdx);
  const portStr = value.slice(colonIdx + 1);
  return isValidIpv4(host) && isPortString(portStr, 1);
}

function isPortString(value: string, min: number): boolean {
  if (!/^[1-9][0-9]{0,4}$/.test(value)) {
    return false;
  }
  const port = Number(value);
  return Number.isInteger(port) && port >= min && port <= 65535;
}

export function isSafeAbsolutePath(value: string): boolean {
  if (value.length === 0 || value.includes("\0")) {
    return false;
  }
  const isPosixAbs = value.startsWith("/");
  const isWinAbs = /^[A-Za-z]:[\\/]/.test(value);
  if (!isPosixAbs && !isWinAbs) {
    return false;
  }
  const segments = value.split(/[\\/]+/);
  return !segments.some((seg) => seg === "..");
}

export const u64DecimalSchema = z.string().refine(isDecimalU64, {
  message: "expected u64 decimal string",
});

export const hex32Schema = z.string().regex(HEX32_RE, "expected 32 lowercase hex chars");
const nonzeroHex32Schema = hex32Schema.refine((s) => s !== "0".repeat(32));
const connectionGenerationSchema = u64DecimalSchema.refine((s) => s !== "0");
export const hex64Schema = z.string().regex(HEX64_RE, "expected 64 lowercase hex chars");
export const pin6Schema = z.string().regex(PIN6_RE, "expected 6 ASCII digits");
export const correlationIdSchema = z
  .string()
  .regex(CORRELATION_ID_RE, "expected 1-128 ASCII [A-Za-z0-9_-] chars");
export const ipLiteralSchema = z.string().refine(isIpLiteral, "expected IP literal without DNS");
export const lanOrLoopbackIpSchema = z
  .string()
  .refine(isLanOrLoopbackIp, "expected private or loopback IP literal without DNS");
export const ipPortLiteralSchema = z.string().refine(isIpPortLiteral, "expected IP:port literal");
export const safeAbsolutePathSchema = z
  .string()
  .refine(isSafeAbsolutePath, "expected safe absolute path without traversal");
export const peerAliasInputSchema = z
  .string()
  .refine((s) => !hasControlChar(s) && utf8ByteLength(s.trim()) <= MAX_PEER_ALIAS_BYTES, {
    message: "peer alias must be <= 64 UTF-8 bytes without control characters",
  });
export const discoverySourceSchema = z.enum(["broadcast", "inquiry", "presence", "directory"]);
export const inquiryFailReasonSchema = z.enum([
  "no_reply",
  "invalid_address",
  "rate_limited",
  "discovery_unavailable",
]);
export const knownPeerVisualStateSchema = z.enum(["Trusted", "Revoked", "MismatchLocked"]);
export const peerPresenceSchema = z.enum(["online", "recently_seen", "unknown"]);
export const lanCandidateKindSchema = z.enum([
  "recommended",
  "secondary",
  "virtual",
  "link_local",
]);
export const lanCandidateSchema = z.strictObject({
  address: ipLiteralSchema,
  interface_name: z.string().min(1).max(128),
  kind: lanCandidateKindSchema,
});
export const portSchema = z.number().int().min(1).max(65535);
export const portalPortSchema = z.number().int().min(1024).max(65535);
export const relayRoleSchema = z.enum(["sender", "receiver"]);
export const materialModeSchema = z.enum(["glass", "balanced", "solid"]);
export const visualTrustStateSchema = z.enum([
  "Untrusted",
  "Pending",
  "Trusted",
  "Revoked",
  "MismatchLocked",
]);
export const linkTierSchema = z.enum([
  "Tier0Direct",
  "Tier1HolePunch",
  "Tier2PeerRelay",
  "Tier3ServerRelay",
]);
export const connTierSchema = z.enum([
  "Tier0Direct",
  "Tier1HolePunch",
  "Tier2PeerRelay",
  "Tier3ServerRelay",
  "Tier4Unreachable",
]);
export const dtoKnownPeerSchema = z.strictObject({
  peer_id: hex64Schema,
  display_name: z.string(),
  alias: peerAliasInputSchema.optional(),
  visual_state: knownPeerVisualStateSchema,
  last_addrs: z.array(lanOrLoopbackIpSchema).max(4),
  last_tcp_port: z.number().int().min(1).max(65535).optional(),
  last_seen_ms: u64DecimalSchema.optional(),
  last_tier: connTierSchema.optional(),
  presence: peerPresenceSchema,
});
export const errorHandlingSchema = z.enum(["retryable", "manual_action", "policy_blocked"]);
export const errorCodeSchema = z.string().min(1).max(64).regex(/^[A-Z][A-Za-z0-9]*$/);

export const dtoTargetSchema = z.strictObject({
  peer_id: hex64Schema,
  addresses: z.array(ipLiteralSchema).min(1).max(16),
  tcp_port: portSchema,
});

// An already connected relay can send with no dial candidates. Pairing, probes
// and relay invitations still require a concrete target.
const deliveryTargetSchema = dtoTargetSchema.extend({ addresses: z.array(ipLiteralSchema).max(16) });
const distinctPeers = (rows: readonly { peer_id: string }[]): boolean =>
  new Set(rows.map((row) => row.peer_id)).size === rows.length;

const broadcastResultSchema = z.discriminatedUnion("started", [
  z.strictObject({
    peer_id: hex64Schema, started: z.literal(true), session_id: nonzeroHex32Schema, code: z.null(),
  }),
  z.strictObject({
    peer_id: hex64Schema, started: z.literal(false), session_id: z.null(),
    code: errorCodeSchema.refine((code) => getErrorCatalogEntry(code) !== undefined),
  }),
]);

export const dtoFileSchema = z.strictObject({
  index: z.number().int().min(0),
  rel_path: z.string().min(1).max(1024),
  size: u64DecimalSchema,
  chunk_size: z.number().int().min(1),
});

export const webPortalActionSchema = z.union([
  z.literal("stop"),
  z.literal("revoke_sessions"),
  z.literal("rotate_pin"),
  z.literal("disable_compat_http"),
  z.strictObject({
    start: z.strictObject({
      port: portalPortSchema.optional(),
    }),
  }),
  z.strictObject({
    change_port: z.strictObject({
      port: portalPortSchema,
    }),
  }),
  z.strictObject({
    enable_compat_http: z.strictObject({
      confirmation: z.literal(HTTP_COMPAT_CONFIRM_PHRASE),
    }),
  }),
  z.strictObject({
    refresh_certificate: z.strictObject({
      lan_addrs: z.array(ipLiteralSchema).max(32),
      host_local_name: z.string().min(1).max(255).nullable(),
    }),
  }),
]);

export const UUID_LOWER_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
export const ITEM_ID_RE = /^[0-9a-f]{32}:(?:0|[1-9][0-9]*)$/;
export const MAX_PEER_TIMELINE_LIMIT = 100;
export const MAX_RECENT_CONVERSATIONS_LIMIT = 50;
export const MAX_RECEIVED_FILES_LIMIT = 100;
export const MAX_REMOVE_RECEIVED_RECORDS = 100;
export const MAX_RECEIVED_FILES_QUERY_BYTES = 256;

export const timelineKindSchema = z.enum(["chat", "transfer"]);
export const receivedFileCategorySchema = z.enum([
  "all",
  "document",
  "image",
  "audio_video",
  "archive",
  "folder",
  "other",
]);
export const receivedFileConcreteCategorySchema = z.enum([
  "document",
  "image",
  "audio_video",
  "archive",
  "folder",
  "other",
]);
export const receivedFileSourceSchema = z.enum(["all", "peer", "web_portal"]);
export const receivedFileSourceKindSchema = z.enum(["p2p", "web_portal"]);
export const receivedFileSortSchema = z.enum(["time_desc", "size_desc", "name_asc"]);
export const itemIdSchema = z.string().regex(ITEM_ID_RE, "expected <32hex>:<u32>");
export const relayInviteRoleSchema = z.enum(["sender", "receiver"]);
export const hostErrorCodeSchema = z.enum([
  "ProtocolViolation",
  "HistoryStoreCorrupt",
  "PermissionDenied",
  "UnsafePath",
  "UnsupportedPlatform",
  "IoError",
]);

export const revealSavedItemArgsSchema = z.strictObject({
  session_id: hex32Schema,
  item_index: z.number().int().min(0).max(0xffff_ffff),
});

export const resolveSavedItemForForwardArgsSchema = revealSavedItemArgsSchema;
export const copySavedItemPathArgsSchema = revealSavedItemArgsSchema;

// Windows canonicalization can retain the verbatim prefix. Accept drive or
// server/share paths without rewriting the exact value authorized by Rust.
function isWindowsFileSource(path: string): boolean {
  const verbatim = path.startsWith("\\\\?\\");
  const body = verbatim ? path.slice(4) : path;
  const unc = verbatim ? body.startsWith("UNC\\") : body.startsWith("\\\\");
  if (!unc && !/^[A-Za-z]:[\\/]/.test(body)) return false;
  if (verbatim && body.includes("/")) return false;
  const segments = body.slice(unc ? (verbatim ? 4 : 2) : 3).split(/[\\/]/);
  return (!unc || segments.length >= 3) && segments.every((part) =>
    part !== "" && part !== "." && part !== ".." && !hasControlChar(part) && !/[/:*?"<>|]/.test(part));
}

const fileSourceSchema = z.string().refine((path) => isSafeAbsolutePath(path) || isWindowsFileSource(path));
export const savedItemPathSchema = z.string().refine((path) => path.startsWith("/")
  ? isSafeAbsolutePath(path) && !path.includes("//") && !/[\\/]$/.test(path) &&
    !path.split(/[\\/]/).includes(".") && !hasControlChar(path)
  : isWindowsFileSource(path));

export const hostCommandErrorSchema = z.strictObject({
  code: hostErrorCodeSchema,
  detail: z
    .string()
    .min(1)
    .refine((s) => utf8ByteLength(s) <= 256, "host error detail must be <= 256 UTF-8 bytes"),
});

// Coordination is one configuration. Never admit its keys via set_preference.
export const coordAddressSchema = ipPortLiteralSchema.refine((value) => {
  const host = value.startsWith("[")
    ? value.slice(1, value.indexOf("]:"))
    : value.slice(0, value.lastIndexOf(":"));
  return isLanOrLoopbackIp(host);
});
export const coordPartitionSchema = z.string().regex(/^[a-zA-Z0-9_.-]{1,64}$/);
export const coordTokenSchema = z.string().min(1).refine((value) => utf8ByteLength(value) <= 256);

const coordFields = {
  enabled: z.boolean(),
  addr: coordAddressSchema.or(z.literal("")),
  partition: coordPartitionSchema.or(z.literal("")),
};

function validCoordFields(config: { enabled: boolean; addr: string; partition: string }): boolean {
  return !config.enabled || (config.addr !== "" && config.partition !== "");
}

export const PREFERENCE_KEYS = [
  "receive_dir",
  "resume_quota_bytes",
  "resume_ttl_hours",
  "compat_publish_mode",
  "material_mode",
  "appearance",
  "motion",
  "unknown_retention_path_policy",
  "notification_privacy",
  "device_name",
  "web_portal_enabled",
  "web_portal_port",
  "listen_port",
  "presence_auto_refresh",
  "coord_server_enabled",
  "coord_server_addr",
  "coord_partition",
] as const;

export const preferenceKeySchema = z.enum(PREFERENCE_KEYS);

const preferenceValueSchemas = {
  receive_dir: safeAbsolutePathSchema.refine((s) => utf8ByteLength(s) <= 4096),
  resume_quota_bytes: u64DecimalSchema,
  resume_ttl_hours: z.number().int().min(1).max(8760),
  compat_publish_mode: z.boolean(),
  material_mode: z.enum(["auto", "glass", "solid"]),
  appearance: z.enum(["system", "light", "dark"]),
  motion: z.enum(["auto", "reduced"]),
  unknown_retention_path_policy: z.enum(["block", "ask", "allow"]),
  notification_privacy: z.enum(["hide_content", "show_sender_and_count"]),
  device_name: z
    .string()
    .min(1)
    .refine((s) => !hasControlChar(s) && utf8ByteLength(s) <= 64),
  web_portal_enabled: z.boolean(),
  web_portal_port: portalPortSchema,
  listen_port: portalPortSchema,
  presence_auto_refresh: z.boolean(),
  coord_server_enabled: coordFields.enabled,
  coord_server_addr: coordFields.addr,
  coord_partition: coordFields.partition,
} as const;

export function isValidPreferenceEntry(key: string, value: unknown): boolean {
  const keyParsed = preferenceKeySchema.safeParse(key);
  if (!keyParsed.success) {
    return false;
  }
  const valueSchema = preferenceValueSchemas[keyParsed.data];
  return valueSchema.safeParse(value).success;
}

export const dtoTimelineFileItemSchema = z.strictObject({
  file_index: z.number().int().min(0).max(0xffff_ffff),
  rel_path: z.string().min(1),
  final_name: z.string().min(1).optional(),
  size_bytes: u64DecimalSchema,
  item_state: z.enum(["saved", "failed", "incomplete"]),
});

export const dtoTimelineItemSchema = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("chat"),
    msg_id: z.string().regex(UUID_LOWER_RE),
    direction: z.enum(["send", "recv"]),
    body: z.string(),
    delivery_state: z.enum(["sent", "delivered"]),
    path_tier: z.string().min(1),
    timestamp_ms: u64DecimalSchema,
  }),
  z.strictObject({
    kind: z.literal("transfer"),
    session_id: hex32Schema,
    direction: z.enum(["send", "recv", "web_recv"]),
    terminal_state: z.enum(["PeerSaved", "Cancelled", "Rejected", "Failed"]),
    transport_tier: z.string().min(1),
    total_files: u64DecimalSchema,
    saved_files: u64DecimalSchema,
    failed_files: u64DecimalSchema,
    created_at_ms: u64DecimalSchema,
    finished_at_ms: u64DecimalSchema.optional(),
    items: z.array(dtoTimelineFileItemSchema),
  }),
]);

export const dtoRecentConversationSchema = z.strictObject({
  peer_id: hex64Schema,
  last_activity_ms: u64DecimalSchema,
  last_kind: timelineKindSchema,
  last_preview: z.string(),
  unread_count: u64DecimalSchema,
});

export const dtoReceivedFileSchema = z.strictObject({
  item_id: itemIdSchema,
  session_id: hex32Schema,
  file_index: z.number().int().min(0).max(0xffff_ffff),
  file_name: z.string().min(1),
  rel_path: z.string().min(1),
  source_kind: receivedFileSourceKindSchema,
  peer_id: hex64Schema.nullable(),
  source_label: z.string().min(1),
  category: receivedFileConcreteCategorySchema,
  size_bytes: u64DecimalSchema,
  saved_at_ms: u64DecimalSchema,
  exists_on_disk: z.boolean(),
}).refine((row) => row.item_id === row.session_id + ":" + row.file_index);

export const preferencesSnapshotValuesSchema = z.strictObject({
  receive_dir: preferenceValueSchemas.receive_dir.nullable(),
  resume_quota_bytes: preferenceValueSchemas.resume_quota_bytes,
  resume_ttl_hours: preferenceValueSchemas.resume_ttl_hours,
  compat_publish_mode: preferenceValueSchemas.compat_publish_mode,
  material_mode: preferenceValueSchemas.material_mode,
  appearance: preferenceValueSchemas.appearance,
  motion: preferenceValueSchemas.motion,
  unknown_retention_path_policy: preferenceValueSchemas.unknown_retention_path_policy,
  notification_privacy: preferenceValueSchemas.notification_privacy,
  device_name: preferenceValueSchemas.device_name.nullable(),
  web_portal_enabled: preferenceValueSchemas.web_portal_enabled,
  web_portal_port: preferenceValueSchemas.web_portal_port,
  listen_port: preferenceValueSchemas.listen_port.nullable(),
  presence_auto_refresh: preferenceValueSchemas.presence_auto_refresh,
  // Older snapshots omit the whole group.
  coord_server_enabled: coordFields.enabled.optional(),
  coord_server_addr: coordFields.addr.optional(),
  coord_partition: coordFields.partition.optional(),
}).refine(({ coord_server_enabled: enabled, coord_server_addr: addr, coord_partition: partition }) =>
  enabled === undefined
    ? addr === undefined && partition === undefined
    : addr !== undefined && partition !== undefined && validCoordFields({ enabled, addr, partition }),
);

export const coreCommandSchema = z.discriminatedUnion("type", [
  z.strictObject({
    type: z.literal("configure_coord_server"),
    ...coordFields,
    auth_token: coordTokenSchema.optional(),
  }).refine(validCoordFields),
  z.strictObject({ type: z.literal("start_pairing"), target: dtoTargetSchema }),
  z.strictObject({ type: z.literal("confirm_pairing"), peer_id: hex64Schema }),
  z.strictObject({ type: z.literal("report_pairing_mismatch"), peer_id: hex64Schema }),
  z.strictObject({ type: z.literal("cancel_pairing"), peer_id: hex64Schema }),
  z.strictObject({ type: z.literal("revoke_trust"), peer_id: hex64Schema }),
  z.strictObject({ type: z.literal("repair_trust_store") }),
  z.strictObject({
    type: z.literal("send_files"),
    target: deliveryTargetSchema,
    sources: z.array(fileSourceSchema).min(1),
  }),
  z.strictObject({
    type: z.literal("broadcast_files"),
    targets: z.array(deliveryTargetSchema).min(1),
    sources: z.array(fileSourceSchema).min(1),
    batch_id: nonzeroHex32Schema.optional(),
  }).refine((cmd) => cmd.batch_id === undefined || (cmd.targets.length <= 10 && distinctPeers(cmd.targets))),
  z.strictObject({
    type: z.literal("set_relay_chat_policy"),
    peer_id: hex64Schema,
    session_id: connectionGenerationSchema,
    allow: z.boolean(),
  }),
  z.strictObject({ type: z.literal("accept_transfer"), session_id: hex32Schema }),
  z.strictObject({
    type: z.literal("reject_transfer"),
    session_id: hex32Schema,
    reason: z.string().max(1024).nullable(),
  }),
  z.strictObject({
    type: z.literal("cancel_transfer"),
    session_id: hex32Schema,
    reason: z.string().max(1024).nullable(),
  }),
  z.strictObject({ type: z.literal("resume_transfer"), session_id: hex32Schema }),
  z.strictObject({
    type: z.literal("send_chat"),
    target: deliveryTargetSchema,
    body: z
      .string()
      .min(1)
      .refine((s) => !s.includes("\0") && utf8ByteLength(s) <= MAX_CHAT_BODY_BYTES, {
        message: "chat body must be <= 65536 UTF-8 bytes and contain no NUL",
      }),
    correlation_id: correlationIdSchema.optional(),
  }),
  z.strictObject({ type: z.literal("probe"), target: dtoTargetSchema }),
  z.strictObject({ type: z.literal("start_relay_host") }),
  z.strictObject({ type: z.literal("stop_relay_host") }),
  z.strictObject({
    type: z.literal("issue_relay_invites"),
    sender: dtoTargetSchema,
    receiver: dtoTargetSchema,
  }),
  z.strictObject({
    type: z.literal("join_relay"),
    relay_addr: ipPortLiteralSchema,
    pairing_id: hex32Schema,
    ticket_id: z.string().min(1).max(128),
    role: relayRoleSchema,
    expires_at_ms: u64DecimalSchema,
    mac_hex: hex64Schema,
  }),
  z.strictObject({ type: z.literal("set_receive_dir"), path: safeAbsolutePathSchema }),
  z.strictObject({ type: z.literal("web_portal"), action: webPortalActionSchema }),
  z.strictObject({ type: z.literal("set_compat_publish_mode"), enabled: z.boolean() }),
  z.strictObject({ type: z.literal("export_backup_summary") }),
  z.strictObject({ type: z.literal("rescan_peers") }),
  z.strictObject({ type: z.literal("inquire_peer"), address: lanOrLoopbackIpSchema }),
  z.strictObject({ type: z.literal("list_known_peers") }),
  z.strictObject({
    type: z.literal("set_peer_alias"),
    peer_id: hex64Schema,
    alias: peerAliasInputSchema.nullable(),
  }),
  z.strictObject({ type: z.literal("refresh_presence") }),
  z.strictObject({
    type: z.literal("load_peer_timeline"),
    peer_id: hex64Schema,
    before_ms: u64DecimalSchema.optional(),
    before_kind: timelineKindSchema.optional(),
    before_id: z.string().min(1).optional(),
    limit: z.number().int().min(1).max(MAX_PEER_TIMELINE_LIMIT),
  }).refine(
    (cmd) => {
      const hasMs = cmd.before_ms !== undefined;
      const hasKind = cmd.before_kind !== undefined;
      const hasId = cmd.before_id !== undefined;
      if (!hasMs && !hasKind && !hasId) {
        return true;
      }
      if (!hasMs || !hasKind || !hasId || !cmd.before_kind || !cmd.before_id) {
        return false;
      }
      return cmd.before_kind === "transfer"
        ? HEX32_RE.test(cmd.before_id) && !/^0{32}$/.test(cmd.before_id)
        : UUID_LOWER_RE.test(cmd.before_id);
    },
    { message: "load_peer_timeline cursor tuple must be all-or-nothing with valid ID" },
  ),
  z.strictObject({
    type: z.literal("list_recent_conversations"),
    limit: z.number().int().min(1).max(MAX_RECENT_CONVERSATIONS_LIMIT),
  }),
  z.strictObject({ type: z.literal("mark_conversation_read"), peer_id: hex64Schema }),
  z.strictObject({ type: z.literal("get_preferences") }),
  z.strictObject({
    type: z.literal("set_preference"),
    key: preferenceKeySchema,
    value: z.unknown(),
  }).refine((cmd) => !cmd.key.startsWith("coord_") && isValidPreferenceEntry(cmd.key, cmd.value), {
    message: "preference value does not match strict schema for key",
  }),
  z.strictObject({
    type: z.literal("list_received_files"),
    query: z
      .string()
      .refine((s) => !s.includes("\0") && utf8ByteLength(s) <= MAX_RECEIVED_FILES_QUERY_BYTES)
      .optional(),
    category: receivedFileCategorySchema,
    source: receivedFileSourceSchema,
    peer_id: hex64Schema.optional(),
    sort: receivedFileSortSchema,
    before_sort_key: z.string().min(1).optional(),
    before_item_id: itemIdSchema.optional(),
    limit: z.number().int().min(1).max(MAX_RECEIVED_FILES_LIMIT),
  }).refine(
    (cmd) => {
      if (cmd.source === "peer" && cmd.peer_id === undefined) {
        return false;
      }
      if (cmd.source !== "peer" && cmd.peer_id !== undefined) {
        return false;
      }
      const hasKey = cmd.before_sort_key !== undefined;
      const hasId = cmd.before_item_id !== undefined;
      if (hasKey !== hasId) {
        return false;
      }
      if (hasKey && cmd.before_sort_key !== undefined) {
        if (cmd.sort === "name_asc") {
          return cmd.before_sort_key.length > 0 && !cmd.before_sort_key.includes("\0");
        }
        return isDecimalU64(cmd.before_sort_key);
      }
      return true;
    },
    { message: "list_received_files source/cursor constraints failed" },
  ),
  z.strictObject({
    type: z.literal("remove_received_records"),
    item_ids: z.array(itemIdSchema).min(1).max(MAX_REMOVE_RECEIVED_RECORDS),
  }),
  z.strictObject({ type: z.literal("clear_missing_received_records") }),
  z.strictObject({ type: z.literal("shutdown") }),
]);

export const r3ObservedFactSchema = z.strictObject({
  // An observation may be a discovery packet, never a selected connection tier.
  tier: z.union([connTierSchema, z.literal("discovery")]),
  target: z.string().min(1),
  protocol: z.string().min(1),
  outcome: z.string().min(1),
  elapsedMs: z.number().finite().nonnegative(),
  detail: z.string(),
});

export const r3DiagnosticReportSchema = z.strictObject({
  schemaVersion: z.number().int().min(1),
  sampledAtUtc: z.string().min(1),
  selectedTier: connTierSchema,
  connectionEstablished: z.boolean(),
  rateBudget: z.strictObject({
    maxPktPerSec: z.number().int().positive(),
    perAttemptTimeoutMs: z.number().int().positive(),
  }),
  retentionStatus: z.string().min(1),
  claimedRootCause: z.null(),
  guessesAllowed: z.literal(false),
  redacted: z.literal(true),
  observedFacts: z.array(r3ObservedFactSchema),
  unknownItems: z.array(z.string()),
  guidance: z.array(z.string()),
});

export const coreEventSchema = z.discriminatedUnion("type", [
  z.strictObject({
    type: z.literal("coord_server_status_changed"),
    ...coordFields,
    state: z.enum(["disabled", "connecting", "connected", "error"]),
    error: z.enum(["permission_denied", "unavailable"]).nullable(),
  }).refine((ev) => validCoordFields(ev)
    && ev.enabled === (ev.state !== "disabled")
    && (ev.state === "error") === (ev.error !== null)),
  z.strictObject({
    type: z.literal("started"),
    device_id: hex64Schema,
    listen_port: z.number().int().min(0).max(65535),
    history_available: z.boolean(),
    trust_store_state: z.enum(["healthy", "corrupt_or_unreadable"]),
    receive_dir_set: z.boolean(),
  }),
  z.strictObject({
    type: z.literal("peer_discovered"),
    peer_id: hex64Schema,
    device_name: z.string(),
    tcp_port: portSchema,
    address: ipLiteralSchema,
    source: discoverySourceSchema.optional(),
  }).refine((ev) => ev.source !== "directory" || isLanOrLoopbackIp(ev.address)),
  z.strictObject({
    type: z.literal("trust_changed"),
    peer_id: hex64Schema,
    visual_state: visualTrustStateSchema,
  }),
  z.strictObject({
    type: z.literal("trust_mismatch_detected"),
    peer_id: hex64Schema,
    pinned_fingerprint: hex64Schema,
    received_fingerprint: hex64Schema,
    persist_failed: z.boolean(),
  }),
  z.strictObject({
    type: z.literal("peer_connection_changed"),
    peer_id: hex64Schema,
    path_tier: linkTierSchema.nullable(),
    connected: z.boolean(),
  }).refine((ev) => ev.connected || ev.path_tier === null, {
    message: "disconnected peer_connection_changed must have null path_tier",
  }),
  z.strictObject({
    type: z.literal("relay_chat_policy_changed"),
    peer_id: hex64Schema,
    session_id: connectionGenerationSchema,
    state: z.enum(["forbid", "awaiting_peer", "allowed"]),
  }),
  z.strictObject({
    type: z.literal("broadcast_start_report"),
    batch_id: nonzeroHex32Schema,
    results: z.array(broadcastResultSchema).min(1).max(10).refine(distinctPeers),
  }),
  z.strictObject({
    type: z.literal("pairing_code"),
    peer_id: hex64Schema,
    code: z.string().min(6).max(64),
  }),
  z.strictObject({
    type: z.literal("pairing_completed"),
    peer_id: hex64Schema,
  }),
  z.strictObject({
    type: z.literal("pairing_failed"),
    peer_id: hex64Schema.nullable(),
    code: errorCodeSchema,
    retry_in_ms: u64DecimalSchema.optional(),
  }),
  z.strictObject({
    type: z.literal("transfer_offered"),
    session_id: hex32Schema,
    peer_id: hex64Schema,
    device_name: z.string(),
    root_name: z.string(),
    is_directory: z.boolean(),
    total_files: z.number().int().min(0),
    total_bytes: u64DecimalSchema,
    files: z.array(dtoFileSchema),
    decide_deadline_ms: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("transfer_started"),
    session_id: hex32Schema,
    peer_id: hex64Schema,
    device_name: z.string(),
    root_name: z.string(),
    is_directory: z.boolean(),
    total_files: z.number().int().min(0),
    total_bytes: u64DecimalSchema,
    files: z.array(dtoFileSchema),
    transfer_generation: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("transfer_progress"),
    session_id: hex32Schema,
    file_index: z.number().int().min(0),
    bytes_done: u64DecimalSchema,
    bytes_total: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("transfer_item_saved"),
    session_id: hex32Schema,
    file_index: z.number().int().min(0),
    rel_path: z.string().min(1),
    final_name: z.string().min(1),
  }),
  z.strictObject({
    type: z.literal("transfer_finished"),
    session_id: hex32Schema,
    peer_id: hex64Schema.nullable(),
    direction: z.enum(["send", "recv", "web_recv"]),
    terminal_state: z.enum(["PeerSaved", "Cancelled", "Rejected", "Failed"]),
    saved: u64DecimalSchema,
    failed: u64DecimalSchema,
    incomplete: u64DecimalSchema,
    error_code: errorCodeSchema.nullable(),
  }),
  z.strictObject({
    type: z.literal("transfer_interrupted"),
    session_id: hex32Schema,
    peer_id: hex64Schema,
  }),
  z.strictObject({
    type: z.literal("chat_received"),
    peer_id: hex64Schema,
    msg_id: z.string().min(1),
    utc_ms: u64DecimalSchema,
    body: z.string(),
  }),
  z.strictObject({
    type: z.literal("chat_sent"),
    msg_id: z.string().min(1),
    peer_id: hex64Schema.optional(),
    correlation_id: correlationIdSchema.optional(),
  }),
  z.strictObject({
    type: z.literal("chat_delivered"),
    msg_id: z.string().min(1),
    status: z.enum(["Delivered", "Duplicate"]),
  }),
  z.strictObject({
    type: z.literal("chat_failed"),
    msg_id: z.string().min(1).nullable(),
    code: errorCodeSchema,
  }),
  z.strictObject({
    type: z.literal("diagnostic_ready"),
    report: r3DiagnosticReportSchema,
  }),
  z.strictObject({
    type: z.literal("relay_host_changed"),
    listening: z.boolean(),
    address: z.string().nullable(),
    expires_at_ms: u64DecimalSchema.optional(),
  }),
  z.strictObject({
    type: z.literal("relay_invited"),
    from: hex64Schema,
    relay_addr: ipPortLiteralSchema,
    expires_at_ms: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("web_portal_started"),
    urls: z.array(z.string()),
    fingerprint_hex: hex64Schema,
    port: z.number().int().min(1).max(65535),
  }),
  z.strictObject({
    type: z.literal("web_portal_certificate_changed"),
    fingerprint_hex: hex64Schema,
  }),
  z.strictObject({
    type: z.literal("web_portal_pin_locked"),
    locked_until_ms: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("web_portal_pin_unlocked"),
  }),
  z.strictObject({
    type: z.literal("web_portal_session_authorized"),
    verified: z.boolean(),
  }),
  z.strictObject({
    type: z.literal("web_portal_upload_completed"),
    file_name: z.string().min(1),
    bytes: u64DecimalSchema,
    sha256_hex: hex64Schema,
  }),
  z.strictObject({
    type: z.literal("web_portal_upload_aborted"),
    error_code: errorCodeSchema,
  }),
  z.strictObject({
    type: z.literal("web_portal_compat_changed"),
    enabled: z.boolean(),
    port: z.number().int().min(1).max(65535).nullable(),
    expires_at_ms: u64DecimalSchema.optional(),
  }),
  z.strictObject({ type: z.literal("shutting_down") }),
  z.strictObject({
    type: z.literal("shutdown_finished"),
    stop_accept_ms: u64DecimalSchema,
    net_drain_ms: u64DecimalSchema,
    storage_drain_ms: u64DecimalSchema,
    exit_ready_ms: u64DecimalSchema,
    orphan_tasks: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("discovery_state_changed"),
    listening: z.boolean(),
    port_is_default: z.boolean(),
  }),
  z.strictObject({
    type: z.literal("inquiry_failed"),
    address: ipLiteralSchema,
    reason: inquiryFailReasonSchema,
  }),
  z.strictObject({
    type: z.literal("known_peers_snapshot"),
    peers: z.array(dtoKnownPeerSchema).max(MAX_KNOWN_PEERS),
    truncated: z.boolean(),
  }),
  z.strictObject({
    type: z.literal("peer_alias_updated"),
    peer_id: hex64Schema,
    alias: peerAliasInputSchema.nullable(),
  }),
  z.strictObject({
    type: z.literal("peer_timeline_page"),
    peer_id: hex64Schema,
    items: z.array(dtoTimelineItemSchema),
    has_more: z.boolean(),
    next_before_ms: u64DecimalSchema.nullable(),
    next_before_kind: timelineKindSchema.nullable(),
    next_before_id: z.string().min(1).nullable(),
  }),
  z.strictObject({
    type: z.literal("recent_conversations_snapshot"),
    conversations: z.array(dtoRecentConversationSchema).max(50).refine(distinctPeers),
    truncated: z.boolean(),
  }),
  z.strictObject({
    type: z.literal("preferences_snapshot"),
    values: preferencesSnapshotValuesSchema,
  }),
  z.strictObject({
    type: z.literal("preference_updated"),
    key: preferenceKeySchema,
    value: z.unknown(),
  }).refine((ev) => !ev.key.startsWith("coord_")),
  z.strictObject({
    type: z.literal("received_files_page"),
    items: z.array(dtoReceivedFileSchema),
    has_more: z.boolean(),
    next_before_sort_key: z.string().nullable(),
    next_before_item_id: itemIdSchema.nullable(),
    total_matched: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("received_records_removed"),
    removed_item_ids: z.array(itemIdSchema),
    skipped_item_ids: z.array(itemIdSchema),
  }),
  z.strictObject({ type: z.literal("web_portal_stopped") }),
  z.strictObject({
    type: z.literal("relay_invite_issued"),
    role: relayInviteRoleSchema,
    invite_code: z.string().startsWith("GYR1-").max(1400),
  }),
  z.strictObject({
    type: z.literal("error"),
    code: errorCodeSchema,
    detail: z.string().max(1024),
    session_id: hex32Schema.nullable(),
  }),
]);

// --- Web Portal HTTP/WS wire schemas (gridyard-web-portal exact contract) ---
export const portalPinRequestSchema = z.strictObject({
  pin: pin6Schema,
  fingerprint_first16: z.string().regex(/^[0-9a-f]{16}$/).optional(),
  fingerprint_last16: z.string().regex(/^[0-9a-f]{16}$/).optional(),
});

export const portalPinOkSchema = z.strictObject({
  token: hex64Schema,
  verified: z.boolean(),
  session_idle_timeout_ms: u64DecimalSchema,
  session_absolute_timeout_ms: u64DecimalSchema,
});

export const portalUploadOkSchema = z.strictObject({
  bytes: u64DecimalSchema,
  sha256: hex64Schema,
  file: z.string().min(1),
  compat_publish: z.boolean().optional(),
  non_atomic_warning: z.string().min(1).optional(),
});

export const portalWsEventSchema = z.discriminatedUnion("type", [
  z.strictObject({
    type: z.literal("session"),
    verified: z.boolean(),
    session_idle_timeout_ms: u64DecimalSchema,
    session_absolute_timeout_ms: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("certificate_changed"),
    fingerprint: hex64Schema,
  }),
  z.strictObject({
    type: z.literal("pin_locked"),
    locked_until_ms: u64DecimalSchema,
  }),
  z.strictObject({ type: z.literal("pin_unlocked") }),
  z.strictObject({
    type: z.literal("compat_enabled"),
    port: u64DecimalSchema,
    expires_at_ms: u64DecimalSchema,
  }),
  z.strictObject({ type: z.literal("compat_disabled") }),
  z.strictObject({
    type: z.literal("upload_progress"),
    bytes: u64DecimalSchema,
    total: u64DecimalSchema,
  }),
  z.strictObject({
    type: z.literal("upload_completed"),
    file: z.string().min(1),
    bytes: u64DecimalSchema,
    sha256: hex64Schema,
  }),
]);

// --- Desktop Portal Management Snapshot (returned by Tauri host from PortalHandle) ---
export const portalSnapshotSchema = z.strictObject({
  running: z.boolean(),
  urls: z.array(z.string()),
  fingerprint_hex: hex64Schema.nullable(),
  port: z.number().int().min(1).max(65535).nullable(),
  display_host: z.string().nullable(),
  current_pin: pin6Schema.nullable(),
  compat_enabled: z.boolean(),
  compat_port: z.number().int().min(1).max(65535).nullable(),
  compat_pin: pin6Schema.nullable(),
  compat_expires_at_ms: u64DecimalSchema.nullable(),
  locked_until_ms: u64DecimalSchema.nullable(),
});

// --- Host Environment Snapshot ---
export const hostEnvSchema = z.strictObject({
  platform: z.enum(["linux", "windows", "macos", "preview"]),
  dmabuf_disabled: z.boolean(),
  default_material: materialModeSchema,
  tray_available: z.boolean(),
  receive_dir: z.string().nullable(),
  compat_publish_mode: z.boolean(),
  device_name: z.string(),
  app_version: z.string(),
  lan_candidates: z.array(lanCandidateSchema).optional(),
  portal_disabled_by_env: z.boolean().optional(),
  portal_port_override: portalPortSchema.nullable().optional(),
});

// --- Backup Manifest (closed key set, zero secrets guaranteed) ---
export const CLOSED_PREFERENCE_KEYS = [
  "device_name",
  "material_mode",
  "compat_publish_mode",
  "receive_dir",
  "portal_preferred_port",
] as const;

export const backupPreferencesSchema = z.strictObject({
  device_name: z.string().min(1).max(64).optional(),
  material_mode: materialModeSchema.optional(),
  compat_publish_mode: z.boolean().optional(),
  receive_dir: z.string().max(1024).optional(),
  portal_preferred_port: portalPortSchema.optional(),
});

export const backupManifestSchema = z.strictObject({
  schema_version: z.literal(1),
  exported_at_ms: u64DecimalSchema,
  exclude_secrets: z.literal(true),
  requires_repairing_on_import: z.literal(true),
  preferences: backupPreferencesSchema,
  session_count: u64DecimalSchema,
  chat_count: u64DecimalSchema,
});

export type CoreCommand = z.infer<typeof coreCommandSchema>;
export type CoreEvent = z.infer<typeof coreEventSchema>;
export type BroadcastResult = z.infer<typeof broadcastResultSchema>;
export type DtoTarget = z.infer<typeof dtoTargetSchema>;
export type DtoFile = z.infer<typeof dtoFileSchema>;
export type WebPortalAction = z.infer<typeof webPortalActionSchema>;
export type PortalSnapshot = z.infer<typeof portalSnapshotSchema>;
export type HostEnv = z.infer<typeof hostEnvSchema>;
export type R3DiagnosticReport = z.infer<typeof r3DiagnosticReportSchema>;
export type BackupManifest = z.infer<typeof backupManifestSchema>;
export type PortalWsEvent = z.infer<typeof portalWsEventSchema>;
export type DiscoverySource = z.infer<typeof discoverySourceSchema>;
export type InquiryFailReason = z.infer<typeof inquiryFailReasonSchema>;
export type PeerPresence = z.infer<typeof peerPresenceSchema>;
export type LanCandidateKind = z.infer<typeof lanCandidateKindSchema>;
export type LanCandidate = z.infer<typeof lanCandidateSchema>;
export type DtoKnownPeer = z.infer<typeof dtoKnownPeerSchema>;
export type DtoTimelineFileItem = z.infer<typeof dtoTimelineFileItemSchema>;
export type DtoTimelineItem = z.infer<typeof dtoTimelineItemSchema>;
export type DtoRecentConversation = z.infer<typeof dtoRecentConversationSchema>;
export type DtoReceivedFile = z.infer<typeof dtoReceivedFileSchema>;
export type ReceivedFileCategory = z.infer<typeof receivedFileCategorySchema>;
export type ReceivedFileSource = z.infer<typeof receivedFileSourceSchema>;
export type ReceivedFileSort = z.infer<typeof receivedFileSortSchema>;
export type PreferenceKey = z.infer<typeof preferenceKeySchema>;
export type PreferencesSnapshotValues = z.infer<typeof preferencesSnapshotValuesSchema>;
export type HostCommandError = z.infer<typeof hostCommandErrorSchema>;
export type RevealSavedItemArgs = z.infer<typeof revealSavedItemArgsSchema>;

/** Monotonic generation gate helper (guards late cross-connection/stale callbacks). */
export interface GenerationGate {
  accept(sessionId: string, generation: bigint): boolean;
  reset(sessionId: string): void;
}

export function createGenerationGate(): GenerationGate {
  const watermarks = new Map<string, bigint>();
  return {
    accept(sessionId: string, generation: bigint): boolean {
      if (generation <= 0n) {
        return false;
      }
      const prev = watermarks.get(sessionId) ?? 0n;
      if (generation <= prev) {
        return false;
      }
      watermarks.set(sessionId, generation);
      return true;
    },
    reset(sessionId: string): void {
      watermarks.delete(sessionId);
    },
  };
}

export function parseCoreCommand(input: unknown): CoreCommand {
  return coreCommandSchema.parse(input);
}

export function parseCoreEvent(input: unknown): CoreEvent {
  return coreEventSchema.parse(input);
}
