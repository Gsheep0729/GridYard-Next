// SPDX-License-Identifier: MIT OR Apache-2.0
// Lightweight zod/mini schemas for the zero-framework LAN Web Portal (WP-08).
// Keeps the portal bundle lean while enforcing strict boundary validation on all
// server boot JSON, HTTP responses, and WebSocket events.

import * as z from "zod/mini";

const HEX64_RE = /^[0-9a-f]{64}$/;
const HEX16_RE = /^[0-9a-f]{16}$/;
const U64_DEC_RE = /^(?:0|[1-9][0-9]{0,19})$/;
const U64_MAX = 18_446_744_073_709_551_615n;
const PIN6_RE = /^[0-9]{6}$/;

const u64Dec = z.string().check(
  z.regex(U64_DEC_RE),
  z.refine((value) => BigInt(value) <= U64_MAX, "expected u64 decimal string"),
);
const hex64 = z.string().check(z.regex(HEX64_RE));
const hex16 = z.string().check(z.regex(HEX16_RE));

export const portalBootSchema = z.strictObject({
  mode: z.enum(["https", "http", "http_compat"]),
  fingerprint: z.optional(hex64),
  first16: z.optional(hex16),
  last16: z.optional(hex16),
  httpsUrls: z.array(z.string()),
  idleTimeoutMs: u64Dec,
  compatExpiresAtMs: z.optional(u64Dec),
});

export const portalPinInputSchema = z.string().check(z.regex(PIN6_RE));

export const portalPinSuccessSchema = z.strictObject({
  token: hex64,
  verified: z.boolean(),
  session_idle_timeout_ms: u64Dec,
  session_absolute_timeout_ms: u64Dec,
});

export const portalErrorBodySchema = z.object({
  error_code: z.string(),
  message: z.string(),
  remaining_attempts: z.optional(z.number()),
  locked_until_ms: z.optional(u64Dec),
  retry_after_seconds: z.optional(u64Dec),
});

export const portalUploadSuccessSchema = z.strictObject({
  bytes: u64Dec,
  sha256: hex64,
  file: z.string().check(z.minLength(1)),
  compat_publish: z.optional(z.boolean()),
  non_atomic_warning: z.optional(z.string().check(z.minLength(1))),
});

export const portalMiniWsEventSchema = z.discriminatedUnion("type", [
  z.strictObject({
    type: z.literal("session"),
    verified: z.boolean(),
    session_idle_timeout_ms: u64Dec,
    session_absolute_timeout_ms: u64Dec,
  }),
  z.strictObject({
    type: z.literal("certificate_changed"),
    fingerprint: hex64,
  }),
  z.strictObject({
    type: z.literal("pin_locked"),
    locked_until_ms: u64Dec,
  }),
  z.strictObject({
    type: z.literal("pin_unlocked"),
  }),
  z.strictObject({
    type: z.literal("compat_enabled"),
    port: u64Dec,
    expires_at_ms: u64Dec,
  }),
  z.strictObject({
    type: z.literal("compat_disabled"),
  }),
  z.strictObject({
    type: z.literal("upload_progress"),
    bytes: u64Dec,
    total: u64Dec,
  }),
  z.strictObject({
    type: z.literal("upload_completed"),
    file: z.string().check(z.minLength(1)),
    bytes: u64Dec,
    sha256: hex64,
  }),
]);

export type PortalBoot = z.infer<typeof portalBootSchema>;
export type PortalPinSuccess = z.infer<typeof portalPinSuccessSchema>;
export type PortalErrorBody = z.infer<typeof portalErrorBodySchema>;
export type PortalUploadSuccess = z.infer<typeof portalUploadSuccessSchema>;
export type PortalMiniWsEvent = z.infer<typeof portalMiniWsEventSchema>;
