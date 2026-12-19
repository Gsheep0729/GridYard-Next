// SPDX-License-Identifier: MIT OR Apache-2.0
// DRAFT — PENDING PHASE 0 EXIT GATE
// Zero-dependency, DOM-free Zod-semantic runtime schema validators for GridYard-Next IPC, Web Portal, and Backup payloads.
// Aligned with:
//   - docs/handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md
//   - docs/handoffs/spec-drafts/02-error-codes-and-trust-states.draft.md
//   - docs/handoffs/spec-drafts/03-storage-sqlite-and-backup.draft.md
//   - docs/handoffs/spec-drafts/04-web-portal-security-and-phase1-cards.draft.md
// Pending Phase 0 exit-gate freeze notes (explicitly tracked, not guessed):
//   - DEC-016 error code naming: ChatRelayForbidden (m4/m5/m8) vs ChatRelayDisallowed (03 UX spec §8.2) — both retained.
//   - Trust error code naming: TrustPinsCorrupted / StoreCorruptOrUnreadable, TrustMismatch / MismatchLocked,
//     TrustMismatchPersistFailed / MismatchPersistFailed — both prototype and UX names retained.
//   - transfer_reducer.ts local UI error names (SourceChanged -> manifest_mismatch, HashMismatch -> DigestMismatch,
//     DiskFull, PeerDisconnected, PermissionDenied) remain UI-local until SPEC-01/02 freeze.
//   - R3 diagnostics field naming: unknowns (m8) vs unknownItems (target schema).
//   - Wire header width (10B vs 18B GYP2), MsgType numbering, Session Token length (128-bit vs 256-bit),
//     and production WS subprotocol name remain TBD.

import type { ConnTier } from "./conn_tier_badge.js";
import type { TransferItemStatus } from "./transfer_reducer.js";
import type { TrustBackendState } from "./trust_state_view.js";

// ---------------------------------------------------------------------------
// 1. Core validation types & error
// ---------------------------------------------------------------------------

export interface SchemaIssue {
  readonly path: string;
  readonly code: string;
  readonly message: string;
}

export interface SafeParseSuccess<T> {
  readonly ok: true;
  readonly data: T;
}

export interface SafeParseFailure {
  readonly ok: false;
  readonly issues: readonly SchemaIssue[];
}

export type SafeParseResult<T> = SafeParseSuccess<T> | SafeParseFailure;

export class SchemaValidationError extends Error {
  public readonly issues: readonly SchemaIssue[];

  public constructor(issues: readonly SchemaIssue[], message?: string) {
    const summary =
      message ??
      issues
        .map((issue) => `${issue.path === "" ? "<root>" : issue.path}: ${issue.message} [${issue.code}]`)
        .join("; ");
    super(`Schema validation failed: ${summary}`);
    this.name = "SchemaValidationError";
    this.issues = Object.freeze([...issues]);
  }
}

export interface Schema<T> {
  safeParse(input: unknown): SafeParseResult<T>;
  parse(input: unknown): T;
}

export type InferSchema<S> = S extends Schema<infer T> ? T : never;

const OPTIONAL_BRAND: unique symbol = Symbol("gridyard.ipc_schemas.optional");
const optionalInnerMap = new WeakMap<object, Schema<unknown>>();

export interface OptionalSchema<T> extends Schema<T | undefined> {
  readonly [OPTIONAL_BRAND]: true;
}

export type ObjectShape = Readonly<Record<string, Schema<unknown>>>;

type RequiredKeys<S extends ObjectShape> = {
  [K in keyof S]: S[K] extends OptionalSchema<unknown> ? never : K;
}[keyof S];

type OptionalKeys<S extends ObjectShape> = {
  [K in keyof S]: S[K] extends OptionalSchema<unknown> ? K : never;
}[keyof S];

type InferStrictObject<S extends ObjectShape> = {
  readonly [K in RequiredKeys<S>]: InferSchema<S[K]>;
} & {
  readonly [K in OptionalKeys<S>]?: Exclude<InferSchema<S[K]>, undefined>;
};

// ---------------------------------------------------------------------------
// 2. Internal prototype-safe helpers
// ---------------------------------------------------------------------------

const DANGEROUS_KEYS: ReadonlySet<string> = new Set(["__proto__", "constructor", "prototype"]);

const FORBIDDEN_BACKUP_KEY_SUBSTRINGS: readonly string[] = [
  "privatekey",
  "private_key",
  "identitykey",
  "identity_key",
  "trust_pins",
  "trustpins",
  "secret",
  "tlskey",
  "tls_key",
  "sessiontoken",
  "session_token",
  "bearer",
];

const FORBIDDEN_BACKUP_EXACT_KEYS: ReadonlySet<string> = new Set(["pin", "token", "key"]);

function hasOwn(obj: object, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(obj, key);
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const proto: unknown = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function defineSafeProp(target: Record<string, unknown>, key: string, value: unknown): void {
  Object.defineProperty(target, key, {
    value,
    enumerable: true,
    writable: true,
    configurable: true,
  });
}

function ok<T>(data: T): SafeParseSuccess<T> {
  return { ok: true, data };
}

function fail(issues: readonly SchemaIssue[]): SafeParseFailure {
  return { ok: false, issues };
}

function singleFail(path: string, code: string, message: string): SafeParseFailure {
  return fail([{ path, code, message }]);
}

function joinPath(base: string, segment: string | number): string {
  if (typeof segment === "number") {
    return `${base}[${segment}]`;
  }
  return base === "" ? segment : `${base}.${segment}`;
}

function prefixIssues(prefix: string, issues: readonly SchemaIssue[]): SchemaIssue[] {
  if (prefix === "") {
    return issues.map((issue) => ({ ...issue }));
  }
  return issues.map((issue) => {
    let nextPath = prefix;
    if (issue.path !== "") {
      nextPath = issue.path.startsWith("[") ? `${prefix}${issue.path}` : `${prefix}.${issue.path}`;
    }
    return {
      path: nextPath,
      code: issue.code,
      message: issue.message,
    };
  });
}

function makeSchema<T>(safeParseFn: (input: unknown) => SafeParseResult<T>): Schema<T> {
  return {
    safeParse: safeParseFn,
    parse(input: unknown): T {
      const result = safeParseFn(input);
      if (!result.ok) {
        throw new SchemaValidationError(result.issues);
      }
      return result.data;
    },
  };
}

function cloneStatelessRegExp(pattern: RegExp): RegExp {
  const flags = pattern.flags.replace(/[gy]/g, "");
  return new RegExp(pattern.source, flags);
}

// ---------------------------------------------------------------------------
// 3. Zod-semantic zero-dependency combinators
// ---------------------------------------------------------------------------

export interface StringOptions {
  readonly min?: number;
  readonly max?: number;
  readonly nonEmpty?: boolean;
  readonly pattern?: RegExp;
  readonly code?: string;
  readonly message?: string;
}

export function sString(options?: StringOptions): Schema<string> {
  const pattern = options?.pattern !== undefined ? cloneStatelessRegExp(options.pattern) : undefined;
  return makeSchema<string>((input) => {
    if (typeof input !== "string") {
      return singleFail("", "invalid_type", "Expected a string.");
    }
    if (options?.nonEmpty === true && input.length < 1) {
      return singleFail("", "too_small", options.message ?? "String must not be empty.");
    }
    if (options?.min !== undefined && input.length < options.min) {
      return singleFail(
        "",
        "too_small",
        options.message ?? `String length must be at least ${options.min}.`,
      );
    }
    if (options?.max !== undefined && input.length > options.max) {
      return singleFail(
        "",
        "too_big",
        options.message ?? `String length must be at most ${options.max}.`,
      );
    }
    if (pattern !== undefined && !pattern.test(input)) {
      return singleFail(
        "",
        options?.code ?? "invalid_format",
        options?.message ?? "String does not match required pattern.",
      );
    }
    return ok(input);
  });
}

export interface NumberOptions {
  readonly finite?: boolean;
  readonly int?: boolean;
  readonly safeInt?: boolean;
  readonly min?: number;
  readonly max?: number;
}

export function sNumber(options?: NumberOptions): Schema<number> {
  const requireFinite = options?.finite ?? true;
  return makeSchema<number>((input) => {
    if (typeof input !== "number") {
      return singleFail("", "invalid_type", "Expected a number.");
    }
    if (Number.isNaN(input)) {
      return singleFail("", "invalid_number", "Number must not be NaN.");
    }
    if (requireFinite && !Number.isFinite(input)) {
      return singleFail("", "not_finite", "Number must be finite.");
    }
    if (options?.int === true && !Number.isInteger(input)) {
      return singleFail("", "not_integer", "Number must be an integer.");
    }
    if (options?.safeInt === true && !Number.isSafeInteger(input)) {
      return singleFail("", "not_safe_integer", "Number must be a safe integer.");
    }
    if (options?.min !== undefined && input < options.min) {
      return singleFail("", "too_small", `Number must be >= ${options.min}.`);
    }
    if (options?.max !== undefined && input > options.max) {
      return singleFail("", "too_big", `Number must be <= ${options.max}.`);
    }
    return ok(input);
  });
}

export function sBoolean(): Schema<boolean> {
  return makeSchema<boolean>((input) => {
    if (typeof input !== "boolean") {
      return singleFail("", "invalid_type", "Expected a boolean.");
    }
    return ok(input);
  });
}

export function sLiteral<const V extends string | number | boolean | null>(value: V): Schema<V> {
  return makeSchema<V>((input) => {
    if (input !== value) {
      return singleFail(
        "",
        "invalid_literal",
        `Expected literal ${value === null ? "null" : JSON.stringify(value)}.`,
      );
    }
    return ok(value);
  });
}

export function sEnum<
  const T extends readonly [string | number | boolean, ...(string | number | boolean)[]],
>(values: T): Schema<T[number]> {
  const allowed: ReadonlySet<string | number | boolean> = new Set(values);
  return makeSchema<T[number]>((input) => {
    if (
      (typeof input === "string" || typeof input === "number" || typeof input === "boolean") &&
      allowed.has(input)
    ) {
      return ok(input as T[number]);
    }
    return singleFail("", "invalid_enum_value", `Expected one of: ${values.join(", ")}.`);
  });
}

export interface ArrayOptions {
  readonly min?: number;
  readonly max?: number;
}

export function sArray<T>(element: Schema<T>, options?: ArrayOptions): Schema<readonly T[]> {
  return makeSchema<readonly T[]>((input) => {
    if (!Array.isArray(input)) {
      return singleFail("", "invalid_type", "Expected an array.");
    }
    if (options?.min !== undefined && input.length < options.min) {
      return singleFail("", "too_small", `Array length must be at least ${options.min}.`);
    }
    if (options?.max !== undefined && input.length > options.max) {
      return singleFail("", "too_big", `Array length must be at most ${options.max}.`);
    }
    const issues: SchemaIssue[] = [];
    const out: T[] = [];
    for (let i = 0; i < input.length; i += 1) {
      const parsed = element.safeParse(input[i]);
      if (!parsed.ok) {
        issues.push(...prefixIssues(`[${i}]`, parsed.issues));
      } else {
        out.push(parsed.data);
      }
    }
    if (issues.length > 0) {
      return fail(issues);
    }
    return ok(out);
  });
}

export function sOptional<T>(inner: Schema<T>): OptionalSchema<T> {
  const base = makeSchema<T | undefined>((input) => {
    if (input === undefined) {
      return ok(undefined);
    }
    return inner.safeParse(input);
  });
  const optionalSchema: OptionalSchema<T> = {
    ...base,
    [OPTIONAL_BRAND]: true,
  };
  optionalInnerMap.set(optionalSchema, inner as Schema<unknown>);
  return optionalSchema;
}

export function sNullable<T>(inner: Schema<T>): Schema<T | null> {
  return makeSchema<T | null>((input) => {
    if (input === null) {
      return ok(null);
    }
    return inner.safeParse(input);
  });
}

export function sStrictObject<const S extends ObjectShape>(shape: S): Schema<InferStrictObject<S>> {
  const declaredKeys = Object.keys(shape).filter((key) => !DANGEROUS_KEYS.has(key));
  const declaredSet: ReadonlySet<string> = new Set(declaredKeys);

  return makeSchema<InferStrictObject<S>>((input) => {
    if (!isPlainObject(input)) {
      return singleFail("", "invalid_type", "Expected a plain object.");
    }
    const issues: SchemaIssue[] = [];
    const reportedKeys = new Set<string>();

    // Explicitly detect prototype-pollution keys even if defined non-enumerable.
    for (const dangerousKey of DANGEROUS_KEYS) {
      if (hasOwn(input, dangerousKey)) {
        reportedKeys.add(dangerousKey);
        issues.push({
          path: dangerousKey,
          code: "forbidden_key",
          message: `Forbidden object key "${dangerousKey}".`,
        });
      }
    }

    // Reject all undeclared own enumerable keys.
    for (const key of Object.keys(input)) {
      if (reportedKeys.has(key)) {
        continue;
      }
      if (!declaredSet.has(key)) {
        reportedKeys.add(key);
        issues.push({
          path: key,
          code: "unrecognized_key",
          message: `Unrecognized key "${key}".`,
        });
      }
    }

    const out: Record<string, unknown> = {};
    for (const key of declaredKeys) {
      const fieldSchema = shape[key];
      if (fieldSchema === undefined) {
        continue;
      }
      const optionalInner = optionalInnerMap.get(fieldSchema);
      const present = hasOwn(input, key);

      if (optionalInner !== undefined) {
        if (!present) {
          continue;
        }
        const rawValue = input[key];
        if (rawValue === undefined) {
          issues.push({
            path: key,
            code: "explicit_undefined_for_optional_key",
            message: `Optional key "${key}" must be omitted rather than explicitly set to undefined.`,
          });
          continue;
        }
        const parsed = optionalInner.safeParse(rawValue);
        if (!parsed.ok) {
          issues.push(...prefixIssues(key, parsed.issues));
        } else {
          defineSafeProp(out, key, parsed.data);
        }
        continue;
      }

      if (!present) {
        issues.push({
          path: key,
          code: "required",
          message: `Missing required key "${key}".`,
        });
        continue;
      }
      const parsed = fieldSchema.safeParse(input[key]);
      if (!parsed.ok) {
        issues.push(...prefixIssues(key, parsed.issues));
      } else {
        defineSafeProp(out, key, parsed.data);
      }
    }

    if (issues.length > 0) {
      return fail(issues);
    }
    return ok(out as InferStrictObject<S>);
  });
}

export function sUnion<
  const Schemas extends readonly [Schema<unknown>, Schema<unknown>, ...Schema<unknown>[]],
>(schemas: Schemas): Schema<InferSchema<Schemas[number]>> {
  return makeSchema<InferSchema<Schemas[number]>>((input) => {
    for (const branch of schemas) {
      const parsed = branch.safeParse(input);
      if (parsed.ok) {
        return ok(parsed.data as InferSchema<Schemas[number]>);
      }
    }
    return singleFail(
      "",
      "invalid_union",
      `Input did not match one of the ${schemas.length} union branches.`,
    );
  });
}

export function sDiscriminatedUnion<
  const K extends string,
  const V extends Readonly<Record<string, Schema<unknown>>>,
>(discriminator: K, variants: V): Schema<InferSchema<V[keyof V]>> {
  const allowedTags = Object.keys(variants).filter((tag) => !DANGEROUS_KEYS.has(tag));
  const allowedTagSet: ReadonlySet<string> = new Set(allowedTags);

  return makeSchema<InferSchema<V[keyof V]>>((input) => {
    if (!isPlainObject(input)) {
      return singleFail("", "invalid_type", "Expected a plain object.");
    }
    if (!hasOwn(input, discriminator)) {
      return singleFail(
        discriminator,
        "missing_discriminator",
        `Missing discriminator key "${discriminator}".`,
      );
    }
    const rawTag = input[discriminator];
    if (typeof rawTag !== "string" || DANGEROUS_KEYS.has(rawTag) || !allowedTagSet.has(rawTag)) {
      return singleFail(
        discriminator,
        "invalid_discriminator",
        `Invalid "${discriminator}" value; expected one of: ${allowedTags.join(", ")}.`,
      );
    }
    const branch = variants[rawTag];
    if (branch === undefined) {
      return singleFail(discriminator, "invalid_discriminator", `Unknown "${discriminator}" branch.`);
    }
    const parsed = branch.safeParse(input);
    if (!parsed.ok) {
      return fail(parsed.issues);
    }
    return ok(parsed.data as InferSchema<V[keyof V]>);
  });
}

export function sRefine<T>(
  inner: Schema<T>,
  predicate: (value: T) => boolean,
  issue: { readonly code: string; readonly message: string; readonly path?: string },
): Schema<T> {
  return makeSchema<T>((input) => {
    const parsed = inner.safeParse(input);
    if (!parsed.ok) {
      return parsed;
    }
    if (!predicate(parsed.data)) {
      return singleFail(issue.path ?? "", issue.code, issue.message);
    }
    return parsed;
  });
}

// ---------------------------------------------------------------------------
// 4. Security-domain validators & monotonic generation gate
// ---------------------------------------------------------------------------

export const SHA256_HEX_LENGTH = 64;
export const PIN_LENGTH = 6;
export const PIN_MAX_ATTEMPTS = 5;
export const PIN_LOCK_DURATION_MS = 60_000;
export const MAX_REL_PATH_LENGTH = 512;
export const CHAT_DRAFT_MAX_LENGTH = 4000;
export const HTTP_COMPAT_CONFIRM_PHRASE =
  "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT" as const;

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const PIN6_RE = /^[0-9]{6}$/;
const SAFE_ID_RE = /^[A-Za-z0-9._:-]+$/;
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/;
const WINDOWS_DRIVE_RE = /^[A-Za-z]:/;

export const sha256HexSchema = sString({
  min: SHA256_HEX_LENGTH,
  max: SHA256_HEX_LENGTH,
  pattern: SHA256_HEX_RE,
  code: "invalid_sha256_hex",
  message: "Fingerprint/digest must be exactly 64 lowercase hexadecimal characters.",
});

export const pin6Schema = sString({
  min: PIN_LENGTH,
  max: PIN_LENGTH,
  pattern: PIN6_RE,
  code: "invalid_pin6",
  message: "PIN must be exactly 6 ASCII digits.",
});

/**
 * Non-negative safe integer (`0..Number.MAX_SAFE_INTEGER`).
 * Note: wire-level session frames in spec-drafts/01 §2 additionally require `generation > 0`
 * and strict monotonic increase on `SessionOpen` (`validateMonotonicGeneration(..., { strict: true })`).
 */
export const generationSchema = sNumber({
  finite: true,
  safeInt: true,
  min: 0,
  max: Number.MAX_SAFE_INTEGER,
});

export const positiveGenerationSchema = sNumber({
  finite: true,
  safeInt: true,
  min: 1,
  max: Number.MAX_SAFE_INTEGER,
});

export interface MonotonicGenerationOptions {
  /**
   * When `false` (default), allows `candidate === lastAccepted` for same-generation
   * intra-session idempotent events while rejecting rollbacks (`candidate < lastAccepted`).
   * When `true`, requires `candidate > lastAccepted` (matching `SessionOpen` / `open_session`
   * `NonMonotonicGeneration` rule in spec-drafts/01 §2).
   */
  readonly strict?: boolean;
}

export function validateMonotonicGeneration(
  lastAccepted: number,
  candidate: number,
  options?: MonotonicGenerationOptions,
): SafeParseResult<number> {
  const lastResult = generationSchema.safeParse(lastAccepted);
  if (!lastResult.ok) {
    return fail(prefixIssues("lastAccepted", lastResult.issues));
  }
  const candResult = generationSchema.safeParse(candidate);
  if (!candResult.ok) {
    return fail(prefixIssues("candidate", candResult.issues));
  }
  const strict = options?.strict ?? false;
  if (strict) {
    if (candidate <= lastAccepted) {
      return singleFail(
        "candidate",
        "non_monotonic_generation",
        `Generation ${candidate} must be strictly greater than last accepted generation ${lastAccepted}.`,
      );
    }
    return ok(candidate);
  }
  if (candidate < lastAccepted) {
    return singleFail(
      "candidate",
      "stale_generation",
      `Generation ${candidate} regressed below last accepted generation ${lastAccepted}.`,
    );
  }
  return ok(candidate);
}

export interface GenerationGate {
  current(): number;
  droppedCount(): number;
  accept(candidate: number, options?: MonotonicGenerationOptions): SafeParseResult<number>;
}

export function createGenerationGate(initial = 0): GenerationGate {
  const parsedInitial = generationSchema.parse(initial);
  let last = parsedInitial;
  let dropped = 0;

  return {
    current(): number {
      return last;
    },
    droppedCount(): number {
      return dropped;
    },
    accept(candidate: number, options?: MonotonicGenerationOptions): SafeParseResult<number> {
      const result = validateMonotonicGeneration(last, candidate, options);
      if (!result.ok) {
        dropped += 1;
        return result;
      }
      last = result.data;
      return result;
    },
  };
}

function isSafeRelativePath(value: string): boolean {
  if (value.length === 0 || value.length > MAX_REL_PATH_LENGTH) {
    return false;
  }
  if (CONTROL_CHAR_RE.test(value)) {
    return false;
  }
  if (value.startsWith("/") || value.endsWith("/") || value.includes("\\")) {
    return false;
  }
  if (WINDOWS_DRIVE_RE.test(value)) {
    return false;
  }
  const segments = value.split("/");
  for (const segment of segments) {
    if (segment === "" || segment === "." || segment === "..") {
      return false;
    }
  }
  return true;
}

export const safeRelPathSchema = sRefine(
  sString({ min: 1, max: MAX_REL_PATH_LENGTH }),
  isSafeRelativePath,
  {
    code: "unsafe_relative_path",
    message:
      "Relative path must be non-empty, <= 512 chars, free of NUL/control chars, backslashes, drive prefixes, leading/trailing/empty slashes, and '.' or '..' segments.",
  },
);

const idSchema = sString({
  min: 1,
  max: 128,
  pattern: SAFE_ID_RE,
  code: "invalid_identifier",
  message: "Identifier must contain only ASCII alphanumerics and . _ : - characters.",
});

const nonNegIntSchema = sNumber({
  finite: true,
  safeInt: true,
  min: 0,
  max: Number.MAX_SAFE_INTEGER,
});

const timestampMsSchema = nonNegIntSchema;
const bytesSizeSchema = nonNegIntSchema;

// ---------------------------------------------------------------------------
// 5. Base enums aligned with spec-drafts/01..04 & existing UI components
// ---------------------------------------------------------------------------

export const trustStateSchema = sEnum([
  "Untrusted",
  "Pending",
  "Trusted",
  "Revoked",
  "MismatchLocked",
  "StoreCorruptOrUnreadable",
] as const);

export const connTierSchema = sEnum([0, 1, 2, 3, 4] as const);

export const connTierNameSchema = sEnum([
  "Tier0Direct",
  "Tier1HolePunch",
  "Tier2PeerRelay",
  "Tier3ServerRelay",
  "Tier4Unreachable",
] as const);

export const materialModeSchema = sEnum(["glass", "balanced", "solid"] as const);

export const errorCategorySchema = sEnum(["retryable", "manual_action", "policy_blocked"] as const);

export const errorCodeSchema = sEnum([
  // Protocol layer (spec-drafts/02 §2)
  "BadMagic",
  "BadFrameHeader",
  "UnsupportedVersion",
  "InvalidMsgType",
  "UnknownFrameKind",
  "PayloadTooLarge",
  "FrameTooLarge",
  "NonMonotonicGeneration",
  "StaleGeneration",
  "TerminalSession",
  "InvalidTransition",
  // DEC-016: both prototype (m4/m5/m8) and UX spec (03 §8.2) names retained until Phase 0 freeze.
  "ChatRelayForbidden",
  "ChatRelayDisallowed",
  "NonLoopbackForbidden",
  "IoError",
  "CodecError",
  // Transport layer
  "TicketMalformed",
  "TicketInvalid",
  "TicketRoleMismatch",
  "TicketRejected",
  "TicketExpired",
  "TicketReplayed",
  "manifest_mismatch",
  "corrupted_meta",
  "expired",
  "DigestMismatch",
  // Storage layer
  "Collision",
  "DiskPublishUnsupportedFs",
  "UnsupportedPlatform",
  "PublishedButSourceRetained",
  // Trust layer (prototype + UX spec aliases retained until freeze)
  "TrustPinsCorrupted",
  "StoreCorruptOrUnreadable",
  "TrustRequired",
  "TrustMismatch",
  "MismatchLocked",
  "TrustMismatchPersistFailed",
  "MismatchPersistFailed",
  // Web portal layer
  "BadRequestTeHeader",
  "PinInvalidOrWrong",
  "PinLocked60s",
  "HostOriginForbidden403",
  "BodyTimeout408",
  "BodyTooLarge413",
  "LengthRequired411",
  "UnsupportedMedia415",
  "UploadBusy429",
  // Diagnostics layer
  "NoReachablePath",
] as const);

export const transferSessionStatusSchema = sEnum([
  "Idle",
  "Accepted",
  "Receiving",
  "Syncing",
  "PeerSaved",
  "Cancelled",
  "Rejected",
  "Failed",
] as const);

export const transferItemStatusSchema = sEnum([
  "queued",
  "transferring",
  "saved",
  "failed",
  "incomplete",
  "cancelled",
] as const);

export const shutdownPhaseSchema = sEnum([
  "stop_accept",
  "net_drain",
  "storage_fifo_drain",
  "ui_destroy",
] as const);

export const chatBlockedReasonSchema = sEnum([
  "ChatRelayForbidden",
  "ChatRelayDisallowed",
  "TrustRequired",
  "NoReachablePath",
] as const);

// Compile-time drift guards against sibling UI component modules (zero runtime imports).
type AssertExtends<A extends B, B> = A extends B ? true : never;
const _assertTrustAligned: AssertExtends<
  InferSchema<typeof trustStateSchema>,
  TrustBackendState
> = true;
const _assertTrustExhaustive: AssertExtends<
  TrustBackendState,
  InferSchema<typeof trustStateSchema>
> = true;
const _assertTierAligned: AssertExtends<InferSchema<typeof connTierSchema>, ConnTier> = true;
const _assertTierExhaustive: AssertExtends<ConnTier, InferSchema<typeof connTierSchema>> = true;
const _assertItemStatusAligned: AssertExtends<
  InferSchema<typeof transferItemStatusSchema>,
  TransferItemStatus
> = true;
const _assertItemStatusExhaustive: AssertExtends<
  TransferItemStatus,
  InferSchema<typeof transferItemStatusSchema>
> = true;
void _assertTrustAligned;
void _assertTrustExhaustive;
void _assertTierAligned;
void _assertTierExhaustive;
void _assertItemStatusAligned;
void _assertItemStatusExhaustive;

// ---------------------------------------------------------------------------
// 6. Desktop IPC Commands (`ipcCommandSchema`, discriminated by `cmd`)
// ---------------------------------------------------------------------------

const sendTransferItemSchema = sStrictObject({
  relPath: safeRelPathSchema,
  sizeBytes: bytesSizeSchema,
  sha256Hex: sOptional(sha256HexSchema),
});

const sendTransferCommandSchema = sStrictObject({
  cmd: sLiteral("send_transfer"),
  peerId: idSchema,
  generation: positiveGenerationSchema,
  items: sArray(sendTransferItemSchema, { min: 1, max: 1024 }),
});

const acceptTransferCommandSchema = sStrictObject({
  cmd: sLiteral("accept_transfer"),
  sessionId: idSchema,
  generation: positiveGenerationSchema,
  receiveDirLabel: sOptional(sString({ min: 1, max: 256 })),
});

const rejectTransferCommandSchema = sStrictObject({
  cmd: sLiteral("reject_transfer"),
  sessionId: idSchema,
  generation: positiveGenerationSchema,
  reason: sOptional(sString({ min: 1, max: 256 })),
});

const cancelTransferCommandSchema = sStrictObject({
  cmd: sLiteral("cancel_transfer"),
  sessionId: idSchema,
  generation: positiveGenerationSchema,
});

const sendChatCommandSchema = sStrictObject({
  cmd: sLiteral("send_chat"),
  peerId: idSchema,
  generation: positiveGenerationSchema,
  text: sString({ min: 1, max: CHAT_DRAFT_MAX_LENGTH }),
});

const setConnectionTierCommandSchema = sStrictObject({
  cmd: sLiteral("set_connection_tier"),
  peerId: idSchema,
  tier: connTierSchema,
  generation: sOptional(generationSchema),
});

const setMaterialModeCommandSchema = sStrictObject({
  cmd: sLiteral("set_material_mode"),
  mode: materialModeSchema,
});

const verifyTrustPinCommandSchema = sStrictObject({
  cmd: sLiteral("verify_trust_pin"),
  peerId: idSchema,
  fingerprintSha256: sha256HexSchema,
  outOfBandConfirmed: sLiteral(true),
  action: sEnum(["trust", "revoke"] as const),
});

const setHttpCompatModeBaseSchema = sStrictObject({
  cmd: sLiteral("set_http_compat_mode"),
  enabled: sBoolean(),
  riskAccepted: sBoolean(),
  confirmPhrase: sOptional(sString({ min: 1, max: 128 })),
});

const setHttpCompatModeCommandSchema = sRefine(
  setHttpCompatModeBaseSchema,
  (cmd) =>
    !cmd.enabled ||
    (cmd.riskAccepted === true && cmd.confirmPhrase === HTTP_COMPAT_CONFIRM_PHRASE),
  {
    path: "riskAccepted",
    code: "http_compat_risk_not_acknowledged",
    message: `Enabling plaintext HTTP compat requires riskAccepted=true and confirmPhrase="${HTTP_COMPAT_CONFIRM_PHRASE}".`,
  },
);

const selectReceiveDirCommandSchema = sStrictObject({
  cmd: sLiteral("select_receive_dir"),
  dirToken: sString({ min: 1, max: 256 }),
});

const rotatePortalPinCommandSchema = sStrictObject({
  cmd: sLiteral("rotate_portal_pin"),
  reason: sOptional(sString({ min: 1, max: 128 })),
});

const exportBackupCommandSchema = sStrictObject({
  cmd: sLiteral("export_backup"),
  targetPath: safeRelPathSchema,
  excludeSecrets: sLiteral(true),
  includeChat: sOptional(sBoolean()),
  includePreferences: sOptional(sBoolean()),
});

const setPortalEnabledCommandSchema = sStrictObject({
  cmd: sLiteral("set_portal_enabled"),
  enabled: sBoolean(),
  revokeExistingSessions: sOptional(sBoolean()),
});

const triggerPeerProbeCommandSchema = sStrictObject({
  cmd: sLiteral("trigger_peer_probe"),
  peerId: sOptional(idSchema),
  maxPktPerSec: sOptional(sNumber({ finite: true, int: true, min: 1, max: 32 })),
  timeoutMs: sOptional(sNumber({ finite: true, int: true, min: 100, max: 3000 })),
});

export const ipcCommandSchema = sDiscriminatedUnion("cmd", {
  send_transfer: sendTransferCommandSchema,
  accept_transfer: acceptTransferCommandSchema,
  reject_transfer: rejectTransferCommandSchema,
  cancel_transfer: cancelTransferCommandSchema,
  send_chat: sendChatCommandSchema,
  set_connection_tier: setConnectionTierCommandSchema,
  set_material_mode: setMaterialModeCommandSchema,
  verify_trust_pin: verifyTrustPinCommandSchema,
  set_http_compat_mode: setHttpCompatModeCommandSchema,
  select_receive_dir: selectReceiveDirCommandSchema,
  rotate_portal_pin: rotatePortalPinCommandSchema,
  export_backup: exportBackupCommandSchema,
  set_portal_enabled: setPortalEnabledCommandSchema,
  trigger_peer_probe: triggerPeerProbeCommandSchema,
});

export type IpcCommand = InferSchema<typeof ipcCommandSchema>;

// ---------------------------------------------------------------------------
// 7. Desktop IPC Events (`ipcEventSchema`, discriminated by `event`)
// ---------------------------------------------------------------------------

const transferItemSnapshotSchema = sStrictObject({
  id: idSchema,
  relPath: safeRelPathSchema,
  progressRatio: sNumber({ finite: true, min: 0, max: 1 }),
  status: transferItemStatusSchema,
  errorCode: sNullable(errorCodeSchema),
  forceOverwriteAllowed: sLiteral(false),
});

const transferSnapshotEventSchema = sStrictObject({
  event: sLiteral("transfer_snapshot"),
  sessionId: idSchema,
  generation: generationSchema,
  state: transferSessionStatusSchema,
  tier: connTierSchema,
  items: sArray(transferItemSnapshotSchema, { max: 4096 }),
  savedCount: nonNegIntSchema,
  failedCount: nonNegIntSchema,
  incompleteCount: nonNegIntSchema,
  rollbackPerformed: sLiteral(false),
  allowForceOverwrite: sLiteral(false),
  lastError: sNullable(errorCodeSchema),
});

const peerUpdatedEventSchema = sRefine(
  sStrictObject({
    event: sLiteral("peer_updated"),
    peerId: idSchema,
    displayName: sString({ min: 1, max: 128 }),
    generation: generationSchema,
    tier: connTierSchema,
    trustState: trustStateSchema,
    chatAllowed: sBoolean(),
    lastSeenMs: timestampMsSchema,
  }),
  (ev) => ev.tier < 2 || !ev.chatAllowed,
  {
    path: "chatAllowed",
    code: "chat_relay_forbidden",
    message: "DEC-016 forbids chatAllowed=true on Tier 2/3 relay or Tier 4 unreachable paths.",
  },
);

const chatStatusEventSchema = sRefine(
  sStrictObject({
    event: sLiteral("chat_status"),
    msgId: idSchema,
    peerId: idSchema,
    generation: generationSchema,
    tier: connTierSchema,
    status: sEnum(["sent", "received", "blocked", "failed"] as const),
    blockedReason: sOptional(chatBlockedReasonSchema),
    note: sOptional(sString({ min: 1, max: 256 })),
  }),
  (ev) => {
    if (ev.tier >= 2 && (ev.status === "sent" || ev.status === "received")) {
      return false;
    }
    if (ev.status === "blocked" && ev.blockedReason === undefined) {
      return false;
    }
    return true;
  },
  {
    path: "status",
    code: "chat_status_policy_violation",
    message:
      "DEC-016 disallows sent/received chat on Tier >= 2, and blocked chat must include blockedReason.",
  },
);

const fsPublishBlockedEventSchema = sStrictObject({
  event: sLiteral("fs_publish_blocked"),
  sessionId: idSchema,
  generation: generationSchema,
  errorCode: sLiteral("DiskPublishUnsupportedFs"),
  allowForceOverwrite: sLiteral(false),
  partCleaned: sBoolean(),
  remainingPartFiles: nonNegIntSchema,
  dirLabel: sString({ min: 1, max: 256 }),
});

const trustChangedEventSchema = sRefine(
  sStrictObject({
    event: sLiteral("trust_changed"),
    peerId: idSchema,
    generation: generationSchema,
    state: trustStateSchema,
    previousState: sOptional(trustStateSchema),
    fingerprintSha256: sNullable(sha256HexSchema),
    errorCode: sOptional(errorCodeSchema),
    requiresOutOfBandConfirm: sBoolean(),
  }),
  (ev) =>
    (ev.state !== "MismatchLocked" && ev.state !== "StoreCorruptOrUnreadable") ||
    ev.requiresOutOfBandConfirm === true,
  {
    path: "requiresOutOfBandConfirm",
    code: "trust_fail_closed_violation",
    message: "MismatchLocked and StoreCorruptOrUnreadable must keep requiresOutOfBandConfirm=true.",
  },
);

const portalStateEventSchema = sRefine(
  sStrictObject({
    event: sLiteral("portal_state"),
    generation: generationSchema,
    enabled: sBoolean(),
    protocol: sEnum(["https", "http_compat"] as const),
    httpCompatEnabled: sBoolean(),
    tlsCertSha256: sha256HexSchema,
    activePinExpiresAtMs: sNullable(timestampMsSchema),
    lockedUntilMs: sNullable(timestampMsSchema),
    failedPinAttempts: sNumber({ finite: true, int: true, min: 0, max: PIN_MAX_ATTEMPTS }),
    activeSessions: nonNegIntSchema,
  }),
  (ev) => ev.protocol !== "http_compat" || ev.httpCompatEnabled === true,
  {
    path: "httpCompatEnabled",
    code: "http_compat_state_mismatch",
    message: 'protocol="http_compat" requires httpCompatEnabled=true.',
  },
);

const shutdownPhaseEventSchema = sStrictObject({
  event: sLiteral("shutdown_phase"),
  generation: generationSchema,
  phase: shutdownPhaseSchema,
  elapsedMs: sNumber({ finite: true, min: 0, max: 600_000 }),
  drainedItems: sOptional(nonNegIntSchema),
  orphanTasks: nonNegIntSchema,
});

const errorEventSchema = sStrictObject({
  event: sLiteral("error"),
  generation: generationSchema,
  code: errorCodeSchema,
  category: errorCategorySchema,
  message: sString({ min: 1, max: 512 }),
  retryable: sBoolean(),
  sessionId: sOptional(idSchema),
});

export const ipcEventSchema = sDiscriminatedUnion("event", {
  transfer_snapshot: transferSnapshotEventSchema,
  peer_updated: peerUpdatedEventSchema,
  chat_status: chatStatusEventSchema,
  fs_publish_blocked: fsPublishBlockedEventSchema,
  trust_changed: trustChangedEventSchema,
  portal_state: portalStateEventSchema,
  shutdown_phase: shutdownPhaseEventSchema,
  error: errorEventSchema,
});

export type IpcEvent = InferSchema<typeof ipcEventSchema>;

// ---------------------------------------------------------------------------
// 8. Web Portal HTTP / WS JSON schemas (spec-drafts/04)
// ---------------------------------------------------------------------------

export const portalPinRequestSchema = sStrictObject({
  pin: pin6Schema,
});

export type PortalPinRequest = InferSchema<typeof portalPinRequestSchema>;

const portalPinOkResponseSchema = sStrictObject({
  status: sLiteral(200),
  ok: sLiteral(true),
  sessionActive: sLiteral(true),
  generation: generationSchema,
  idleTimeoutSeconds: sNumber({ finite: true, int: true, min: 1, max: 86_400 }),
});

const portalPinUnauthorizedResponseSchema = sStrictObject({
  status: sLiteral(401),
  ok: sLiteral(false),
  code: sLiteral("PinInvalidOrWrong"),
  remainingAttempts: sNumber({ finite: true, int: true, min: 1, max: PIN_MAX_ATTEMPTS - 1 }),
  message: sString({ min: 1, max: 256 }),
});

const portalPinLockedResponseSchema = sStrictObject({
  status: sLiteral(423),
  ok: sLiteral(false),
  code: sLiteral("PinLocked60s"),
  remainingAttempts: sLiteral(0),
  lockedUntilMs: timestampMsSchema,
  retryAfterSeconds: sNumber({ finite: true, int: true, min: 1, max: 60 }),
  tokenRotated: sLiteral(true),
  message: sString({ min: 1, max: 256 }),
});

const portalPinResponseUnion = sUnion([
  portalPinOkResponseSchema,
  portalPinUnauthorizedResponseSchema,
  portalPinLockedResponseSchema,
]);

/**
 * Accepts HTTP `200`, `401`, and `423 Locked` PIN responses.
 * Explicitly rejects `429` because HTTP 429 is reserved for `UploadBusy429`, not PIN lockout.
 */
export const portalPinResponseSchema: Schema<InferSchema<typeof portalPinResponseUnion>> =
  makeSchema((input) => {
    if (isPlainObject(input) && hasOwn(input, "status") && input["status"] === 429) {
      return singleFail(
        "status",
        "pin_status_429_forbidden",
        "HTTP 429 is reserved for upload slot busy; PIN lockout must return HTTP 423 Locked.",
      );
    }
    return portalPinResponseUnion.safeParse(input);
  });

export type PortalPinResponse = InferSchema<typeof portalPinResponseSchema>;

export const portalUploadAbortResponseSchema = sStrictObject({
  ok: sLiteral(false),
  aborted: sLiteral(true),
  uploadId: idSchema,
  partCleaned: sBoolean(),
  remainingPartFiles: nonNegIntSchema,
  cleanupElapsedMs: sOptional(sNumber({ finite: true, min: 0, max: 60_000 })),
  reason: sOptional(sString({ min: 1, max: 256 })),
});

export type PortalUploadAbortResponse = InferSchema<typeof portalUploadAbortResponseSchema>;

export const portalUploadStatusSchema = sRefine(
  sStrictObject({
    uploadId: idSchema,
    generation: generationSchema,
    state: sEnum(["idle", "receiving", "published", "aborted", "failed", "busy"] as const),
    bytesReceived: bytesSizeSchema,
    contentLength: bytesSizeSchema,
    partCleaned: sOptional(sBoolean()),
    remainingPartFiles: sOptional(nonNegIntSchema),
    errorCode: sOptional(errorCodeSchema),
  }),
  (status) => status.bytesReceived <= status.contentLength,
  {
    path: "bytesReceived",
    code: "bytes_exceed_content_length",
    message: "bytesReceived must not exceed contentLength.",
  },
);

export type PortalUploadStatus = InferSchema<typeof portalUploadStatusSchema>;

const portalWsPingFrameSchema = sStrictObject({
  kind: sLiteral("ping"),
  generation: generationSchema,
  tsMs: timestampMsSchema,
});

const portalWsPongFrameSchema = sStrictObject({
  kind: sLiteral("pong"),
  generation: generationSchema,
  tsMs: timestampMsSchema,
});

const portalWsTextFrameSchema = sStrictObject({
  kind: sLiteral("text"),
  generation: generationSchema,
  msgId: idSchema,
  text: sString({ min: 1, max: CHAT_DRAFT_MAX_LENGTH }),
  tsMs: timestampMsSchema,
});

const portalWsRejectedFrameSchema = sStrictObject({
  kind: sLiteral("rejected"),
  generation: generationSchema,
  code: errorCodeSchema,
  reason: sString({ min: 1, max: 256 }),
  closeStream: sBoolean(),
});

const portalWsSessionRotatedFrameSchema = sStrictObject({
  kind: sLiteral("session_rotated"),
  generation: generationSchema,
  reason: sEnum(["pin_lockout", "pin_rotated", "idle_expired", "manual_revoke"] as const),
});

export const portalWsFrameSchema = sDiscriminatedUnion("kind", {
  ping: portalWsPingFrameSchema,
  pong: portalWsPongFrameSchema,
  text: portalWsTextFrameSchema,
  rejected: portalWsRejectedFrameSchema,
  session_rotated: portalWsSessionRotatedFrameSchema,
});

export type PortalWsFrame = InferSchema<typeof portalWsFrameSchema>;

// ---------------------------------------------------------------------------
// 9. Backup export manifest schema (spec-drafts/03 §5 — zero secrets)
// ---------------------------------------------------------------------------

const backupTransferSessionSchema = sStrictObject({
  sessionId: idSchema,
  peerId: idSchema,
  direction: sEnum(["send", "recv", "web_recv"] as const),
  generation: positiveGenerationSchema,
  transportTier: connTierNameSchema,
  terminalState: transferSessionStatusSchema,
  totalFiles: nonNegIntSchema,
  savedFiles: nonNegIntSchema,
  failedFiles: nonNegIntSchema,
  createdAtMs: timestampMsSchema,
  finishedAtMs: sNullable(timestampMsSchema),
});

const backupTransferItemSchema = sStrictObject({
  sessionId: idSchema,
  fileIndex: nonNegIntSchema,
  relPath: safeRelPathSchema,
  finalName: sNullable(sString({ min: 1, max: 256 })),
  sizeBytes: bytesSizeSchema,
  sha256Hex: sNullable(sha256HexSchema),
  itemState: sEnum(["saved", "failed", "incomplete"] as const),
  errorCode: sNullable(errorCodeSchema),
});

const backupChatMessageSchema = sStrictObject({
  msgId: idSchema,
  peerId: idSchema,
  direction: sEnum(["send", "recv"] as const),
  pathTier: sEnum(["Tier0Direct", "Tier1HolePunch"] as const),
  deliveryState: sLiteral("sent"),
  body: sString({ min: 1, max: CHAT_DRAFT_MAX_LENGTH }),
  utcMs: timestampMsSchema,
});

const backupPreferencesSchema = sStrictObject({
  theme: sOptional(sEnum(["system", "light", "dark"] as const)),
  materialMode: sOptional(materialModeSchema),
  reducedMotion: sOptional(sBoolean()),
  highContrast: sOptional(sBoolean()),
  receiveDirLabel: sOptional(sString({ min: 1, max: 256 })),
});

const backupManifestStrictSchema = sRefine(
  sStrictObject({
    schemaVersion: sLiteral(1),
    exportedAtMs: timestampMsSchema,
    excludeSecrets: sLiteral(true),
    requiresRepairingOnImport: sLiteral(true),
    transferSessions: sArray(backupTransferSessionSchema, { max: 100_000 }),
    transferItems: sArray(backupTransferItemSchema, { max: 500_000 }),
    chatMessages: sArray(backupChatMessageSchema, { max: 500_000 }),
    appPreferences: backupPreferencesSchema,
    recordCount: nonNegIntSchema,
  }),
  (manifest) =>
    manifest.recordCount ===
    manifest.transferSessions.length +
      manifest.transferItems.length +
      manifest.chatMessages.length,
  {
    path: "recordCount",
    code: "record_count_mismatch",
    message:
      "recordCount must equal transferSessions.length + transferItems.length + chatMessages.length.",
  },
);

function isForbiddenBackupKeyName(key: string): boolean {
  const lower = key.toLowerCase();
  if (FORBIDDEN_BACKUP_EXACT_KEYS.has(lower)) {
    return true;
  }
  for (const needle of FORBIDDEN_BACKUP_KEY_SUBSTRINGS) {
    if (lower.includes(needle)) {
      return true;
    }
  }
  return false;
}

function collectForbiddenBackupKeys(
  value: unknown,
  path: string,
  issues: SchemaIssue[],
  depth = 0,
): void {
  if (depth > 8) {
    return;
  }
  if (Array.isArray(value)) {
    for (let i = 0; i < value.length; i += 1) {
      collectForbiddenBackupKeys(value[i], joinPath(path, i), issues, depth + 1);
    }
    return;
  }
  if (!isPlainObject(value)) {
    return;
  }
  for (const key of Object.keys(value)) {
    const nextPath = joinPath(path, key);
    if (nextPath !== "excludeSecrets" && isForbiddenBackupKeyName(key)) {
      issues.push({
        path: nextPath,
        code: "forbidden_secret_field",
        message: `Backup manifest must never contain secret/trust field "${key}".`,
      });
    } else {
      collectForbiddenBackupKeys(value[key], nextPath, issues, depth + 1);
    }
  }
}

export const backupManifestSchema: Schema<InferSchema<typeof backupManifestStrictSchema>> =
  makeSchema((input) => {
    const secretIssues: SchemaIssue[] = [];
    collectForbiddenBackupKeys(input, "", secretIssues);
    if (secretIssues.length > 0) {
      return fail(secretIssues);
    }
    return backupManifestStrictSchema.safeParse(input);
  });

export type BackupManifest = InferSchema<typeof backupManifestSchema>;

// ---------------------------------------------------------------------------
// 10. Public dispatch / validation helpers (reusable by desktop preview & UI)
// ---------------------------------------------------------------------------

export function validateIpcCommand(input: unknown): SafeParseResult<IpcCommand> {
  return ipcCommandSchema.safeParse(input);
}

export function validateIpcEvent(
  input: unknown,
  lastGeneration?: number,
  options?: MonotonicGenerationOptions,
): SafeParseResult<IpcEvent> {
  const parsed = ipcEventSchema.safeParse(input);
  if (!parsed.ok) {
    return parsed;
  }
  if (lastGeneration !== undefined) {
    const mono = validateMonotonicGeneration(lastGeneration, parsed.data.generation, options);
    if (!mono.ok) {
      return fail(prefixIssues("generation", mono.issues));
    }
  }
  return parsed;
}

export function validatePortalPinRequest(input: unknown): SafeParseResult<PortalPinRequest> {
  return portalPinRequestSchema.safeParse(input);
}

export function validatePortalPinResponse(input: unknown): SafeParseResult<PortalPinResponse> {
  return portalPinResponseSchema.safeParse(input);
}

export function validatePortalUploadAbort(
  input: unknown,
): SafeParseResult<PortalUploadAbortResponse> {
  return portalUploadAbortResponseSchema.safeParse(input);
}

export function validatePortalUploadStatus(input: unknown): SafeParseResult<PortalUploadStatus> {
  return portalUploadStatusSchema.safeParse(input);
}

export function validatePortalWsFrame(
  input: unknown,
  lastGeneration?: number,
  options?: MonotonicGenerationOptions,
): SafeParseResult<PortalWsFrame> {
  const parsed = portalWsFrameSchema.safeParse(input);
  if (!parsed.ok) {
    return parsed;
  }
  if (lastGeneration !== undefined) {
    const mono = validateMonotonicGeneration(lastGeneration, parsed.data.generation, options);
    if (!mono.ok) {
      return fail(prefixIssues("generation", mono.issues));
    }
  }
  return parsed;
}

export function validateBackupManifest(input: unknown): SafeParseResult<BackupManifest> {
  return backupManifestSchema.safeParse(input);
}
