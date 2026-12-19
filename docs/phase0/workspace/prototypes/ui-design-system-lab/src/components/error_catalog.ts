// SPDX-License-Identifier: MIT OR Apache-2.0
// DRAFT — PENDING PHASE 0 EXIT GATE
// Zero-dependency, DOM-free lookup catalog mapping unified error codes to zh-CN user copy,
// retryability, safe next actions, alias spellings, and line-verified provenance.
// Aligned with:
//   - docs/handoffs/spec-drafts/02-error-codes-and-trust-states.draft.md (§2 table and its lookup-table TBD note)
//   - docs/handoffs/spec-drafts/01/03/04 (error semantics), docs/design/03-screens-and-security-ux-spec.md §8.2–§8.3
//   - prototype sources m2/m3a/m3b/m4/m5/m6/m8 plus the sibling UI-lab modules (type-only imports below).
// Canonical error-code naming is NOT frozen. Every entry carries canonicalStatus "pending-batch2".
// Selection rule for the primary `code` key: the spelling that real prototype code emits, else the contract or
// spec spelling when no prototype literal exists. Every other spelling is registered as an alias together with
// the namespace it lives in, so nothing here claims which name will win the Batch 2 decision.

import type { R3DiagnosticModel } from "./conn_tier_badge.js";
import type { TransferTerminalError } from "./transfer_reducer.js";
import type { InferSchema, errorCategorySchema } from "./ipc_schemas.js";

// ---------------------------------------------------------------------------
// 1. Finite enumerations
// ---------------------------------------------------------------------------

/** Naming freeze state. Only one value exists on purpose: the catalog must never claim a frozen name. */
export type ErrorCanonicalStatus = "pending-batch2";

/** Layer the error belongs to (zh labels in ERROR_CATEGORY_ZH_LABEL). */
export type ErrorCategory =
  | "protocol"
  | "transport"
  | "storage-publish"
  | "trust-pairing"
  | "portal-auth"
  | "connectivity";

/**
 * - "never": retrying cannot help or is forbidden (fail-closed, policy hard block, platform limit).
 * - "manual": the user may retry / resend / re-initiate, optionally after the safe action.
 * - "automatic": the backend recovers by itself (restart from offset 0); the user has nothing to do.
 */
export type ErrorRetryability = "never" | "manual" | "automatic";

/** The only actions a UI may offer. No member may skip, force, bypass, or relax a safety rule. */
export type ErrorSafeAction =
  | "none"
  | "retry"
  | "resend-from-start"
  | "restart-session"
  | "wait-and-retry"
  | "choose-another-directory"
  | "cancel-incomplete"
  | "start-pairing"
  | "verify-fingerprint"
  | "repair-trust-store"
  | "switch-to-direct"
  | "open-diagnostics"
  | "use-desktop-link"
  | "upgrade-app";

/** Three mandatory UI classes of the UX spec §8.3; values equal errorCategorySchema in ipc_schemas.ts. */
export type ErrorHandling = "retryable" | "manual_action" | "policy_blocked";

export type ErrorAriaLive = "off" | "polite" | "assertive";

/** Semantic tone (never the only carrier of meaning); values match ToastItem.tone minus "success". */
export type ErrorTone = "neutral" | "info" | "warning" | "danger";

/** Namespace in which an alias spelling really lives. */
export type ErrorAliasKind = "prototype" | "ux" | "spec-draft" | "architecture";

/** Kind of file a source citation points at. */
export type ErrorSourceKind =
  | "prototype"
  | "ui-prototype"
  | "ux-spec"
  | "spec-draft"
  | "architecture"
  | "verification";

/**
 * How the exact `code` string exists in real code:
 * - "emitted": a Rust prototype emits this literal (code() string, const, JSON field, resume reason).
 * - "variant-identifier": the literal is a Rust enum variant name; emitted forms are state-qualified.
 * - "mapped-from-status": no Rust literal; the name labels an HTTP status that m3a returns.
 * - "ui-local-only": the literal exists only in UI-lab TypeScript (no wire code yet).
 * - "spec-only": the literal exists only in specs and the IPC contract (prototype fails with bare strings).
 */
export type ErrorCodePresence =
  | "emitted"
  | "variant-identifier"
  | "mapped-from-status"
  | "ui-local-only"
  | "spec-only";

// ---------------------------------------------------------------------------
// 2. Entry shapes
// ---------------------------------------------------------------------------

/** One line-verified citation: every listed 1-based line must contain `evidence` verbatim. */
export interface ErrorSourceRef {
  /** Repository-relative path (never absolute). */
  readonly file: string;
  readonly lines: readonly number[];
  readonly kind: ErrorSourceKind;
  readonly evidence: string;
}

/** An alternate spelling of `code`. The same spelling may appear once per aliasKind. */
export interface ErrorAlias {
  readonly alias: string;
  readonly aliasKind: ErrorAliasKind;
  readonly sources: readonly ErrorSourceRef[];
  readonly note?: string;
}

/** R3 fact / unknown split. Root cause is never claimed and guesses are never allowed. */
export interface ErrorDiagnosis extends R3DiagnosticModel {
  readonly claimedRootCause: null;
  readonly sources: readonly ErrorSourceRef[];
}

export interface ErrorCatalogEntry {
  /** Unique primary key inside the catalog. */
  readonly code: string;
  readonly canonicalStatus: ErrorCanonicalStatus;
  readonly category: ErrorCategory;
  readonly codePresence: ErrorCodePresence;
  readonly sources: readonly ErrorSourceRef[];
  /** User-facing zh-CN copy. Static text: no markup, URL, absolute path, key, fingerprint, or stack detail. */
  readonly zhMessage: string;
  /** Button label for `safeAction`; empty string if and only if `safeAction` is "none". */
  readonly zhActionLabel: string;
  readonly retryability: ErrorRetryability;
  readonly safeAction: ErrorSafeAction;
  /** Further actions the UI may additionally offer (default labels in SAFE_ACTION_ZH_LABEL). */
  readonly alsoAllowedActions: readonly ErrorSafeAction[];
  readonly handling: ErrorHandling;
  readonly ariaLive: ErrorAriaLive;
  readonly tone: ErrorTone;
  /** false: redacted-debug-log only; the UI must not surface it to end users. */
  readonly userVisible: boolean;
  readonly aliases: readonly ErrorAlias[];
  readonly diagnosis?: ErrorDiagnosis;
  readonly note?: string;
}

export interface ErrorAliasResolution {
  readonly alias: string;
  readonly code: string;
  readonly entry: ErrorCatalogEntry;
  /** First registered kind. */
  readonly aliasKind: ErrorAliasKind;
  /** Every namespace in which this spelling lives (catalog order, no duplicates). */
  readonly aliasKinds: readonly ErrorAliasKind[];
  readonly sources: readonly ErrorSourceRef[];
}

// ---------------------------------------------------------------------------
// 3. Citation helpers (paths are repository-relative so tests can verify each line)
// ---------------------------------------------------------------------------

const SRC = Object.freeze({
  m2Lib: "docs/phase0/workspace/prototypes/m2-fs-atomic/fs-atomic/src/lib.rs",
  m2Harness: "docs/phase0/workspace/prototypes/m2-fs-atomic/src/harness.rs",
  m3aServer: "docs/phase0/workspace/prototypes/m3a-https/src/server.rs",
  m3bMain: "docs/phase0/workspace/prototypes/m3b-resume/src/main.rs",
  m4Proto: "docs/phase0/workspace/prototypes/m4-proto-v2-state-machine/src/proto.rs",
  m4Scenarios: "docs/phase0/workspace/prototypes/m4-proto-v2-state-machine/src/scenarios.rs",
  m5Relay: "docs/phase0/workspace/prototypes/m5-peer-relay-e2e/src/relay.rs",
  m5Main: "docs/phase0/workspace/prototypes/m5-peer-relay-e2e/src/main.rs",
  m6Trust: "docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience/src/trust.rs",
  m6Main: "docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience/src/main.rs",
  m6Wal: "docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience/src/wal.rs",
  m8Frame: "docs/phase0/workspace/prototypes/m8-five-tier-conn-engine/src/frame.rs",
  m8Relay: "docs/phase0/workspace/prototypes/m8-five-tier-conn-engine/src/relay.rs",
  m8Engine: "docs/phase0/workspace/prototypes/m8-five-tier-conn-engine/src/engine.rs",
  m8Scenarios: "docs/phase0/workspace/prototypes/m8-five-tier-conn-engine/src/scenarios.rs",
  checkM3b: "docs/phase0/workspace/checks/P0-M3b.py",
  checkM7: "docs/phase0/workspace/checks/P0-M7-weaknet.py",
  labTrust: "docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/trust_state_view.ts",
  labReducer: "docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/transfer_reducer.ts",
  labIpc: "docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/ipc_schemas.ts",
  labViews: "docs/phase0/workspace/prototypes/ui-design-system-lab/src/views.ts",
  labData: "docs/phase0/workspace/prototypes/ui-design-system-lab/src/data.ts",
  ux03: "docs/design/03-screens-and-security-ux-spec.md",
  spec01: "docs/handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md",
  spec02: "docs/handoffs/spec-drafts/02-error-codes-and-trust-states.draft.md",
  spec03: "docs/handoffs/spec-drafts/03-storage-sqlite-and-backup.draft.md",
  spec04: "docs/handoffs/spec-drafts/04-web-portal-security-and-phase1-cards.draft.md",
  adr01: "docs/adr/ADR-001-architecture.md",
  agents: "AGENTS.md",
  survey: "docs/phase0/phase0-verification-and-survey.md",
});

function ref(
  kind: ErrorSourceKind,
  file: string,
  lines: readonly number[],
  evidence: string,
): ErrorSourceRef {
  return Object.freeze({ file, lines: Object.freeze([...lines]), kind, evidence });
}

/** Rust micro-prototype source or Python checker. */
const rust = (file: string, lines: readonly number[], evidence: string): ErrorSourceRef =>
  ref("prototype", file, lines, evidence);
/** UI-lab / preview TypeScript. */
const ui = (file: string, lines: readonly number[], evidence: string): ErrorSourceRef =>
  ref("ui-prototype", file, lines, evidence);
/** docs/design/03 UX spec. */
const ux = (lines: readonly number[], evidence: string): ErrorSourceRef =>
  ref("ux-spec", SRC.ux03, lines, evidence);
/** docs/handoffs/spec-drafts/*. */
const draft = (file: string, lines: readonly number[], evidence: string): ErrorSourceRef =>
  ref("spec-draft", file, lines, evidence);
/** ADR-001 or AGENTS.md. */
const arch = (file: string, lines: readonly number[], evidence: string): ErrorSourceRef =>
  ref("architecture", file, lines, evidence);
/** docs/phase0/phase0-verification-and-survey.md. */
const survey = (lines: readonly number[], evidence: string): ErrorSourceRef =>
  ref("verification", SRC.survey, lines, evidence);

// ---------------------------------------------------------------------------
// 4. Catalog (canonical naming pending Batch 2)
// ---------------------------------------------------------------------------

export const ERROR_CATALOG = Object.freeze([
  // --- protocol / generation ---------------------------------------------------------------
  {
    code: "BadMagic",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [96, 112], "BadMagic"),
      rust(SRC.m4Proto, [206, 303], "BadMagic"),
      draft(SRC.spec02, [25], "BadMagic"),
    ],
    zhMessage: "协议头无效，连接已断开。",
    zhActionLabel: "重新连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Only m4 emits this exact string. m8 folds magic and version failures into BadFrameHeader.",
  },
  {
    code: "BadFrameHeader",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m8Frame, [25], "BadFrameHeader"),
      rust(SRC.m8Frame, [126], "ERR_BAD_FRAME_HEADER"),
      draft(SRC.spec02, [25], "BadFrameHeader"),
    ],
    zhMessage: "协议头无效，连接已断开。",
    zhActionLabel: "重新连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "m8 ERR_BAD_FRAME_HEADER covers magic OR version mismatch; m4 reports those as BadMagic / UnsupportedVersion.",
  },
  {
    code: "UnsupportedVersion",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [97, 113], "UnsupportedVersion"),
      rust(SRC.m4Proto, [210, 306, 402, 427], "UnsupportedVersion"),
      draft(SRC.spec02, [26], "UnsupportedVersion"),
    ],
    zhMessage: "对端协议版本不兼容。",
    zhActionLabel: "升级到最新版本后重试",
    retryability: "never",
    safeAction: "upgrade-app",
    alsoAllowedActions: [],
    handling: "manual_action",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "Emitted by m4 only. Wire format (magic, header width, version field) is itself a Batch 2 TBD.",
  },
  {
    code: "InvalidMsgType",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [98, 114], "InvalidMsgType"),
      rust(SRC.m4Proto, [48, 252], "InvalidMsgType"),
      draft(SRC.spec02, [27], "InvalidMsgType"),
    ],
    zhMessage: "收到不支持的消息类型，连接已关闭。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "m4 rejects both unknown MsgType bytes and unknown StreamKind bytes with this single code.",
  },
  {
    code: "UnknownFrameKind",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m8Frame, [27], "UnknownFrameKind"),
      rust(SRC.m8Frame, [87], "ERR_UNKNOWN_FRAME_KIND"),
      draft(SRC.spec02, [27], "UnknownFrameKind"),
    ],
    zhMessage: "收到不支持的消息类型，连接已关闭。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "m8 counterpart of the m4 InvalidMsgType code; the two tables (MsgType vs FrameKind) are a Batch 2 TBD.",
  },
  {
    code: "PayloadTooLarge",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [99, 115], "PayloadTooLarge"),
      rust(SRC.m4Proto, [160, 170, 178, 220], "PayloadTooLarge"),
      rust(SRC.m4Proto, [11], "MAX_FRAME_PAYLOAD"),
      draft(SRC.spec02, [28], "PayloadTooLarge"),
    ],
    zhMessage: "数据帧超过安全上限，已拒绝。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "m4 limit is MAX_FRAME_PAYLOAD = 4 MiB; m8 enforces 256 KiB under FrameTooLarge. Unified limit pending Batch 2.",
  },
  {
    code: "FrameTooLarge",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m8Frame, [24], "FrameTooLarge"),
      rust(SRC.m8Frame, [101, 136], "ERR_FRAME_TOO_LARGE"),
      rust(SRC.m8Frame, [19], "MAX_FRAME_BYTES"),
      draft(SRC.spec02, [28], "FrameTooLarge"),
    ],
    zhMessage: "数据帧超过安全上限，已拒绝。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "m8 limit is MAX_FRAME_BYTES = 256 KiB; m4 enforces 4 MiB under PayloadTooLarge. Unified limit pending Batch 2.",
  },
  {
    code: "NonMonotonicGeneration",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [100, 116, 389], "NonMonotonicGeneration"),
      draft(SRC.spec02, [29], "NonMonotonicGeneration"),
    ],
    zhMessage: "会话代次异常，已拦截重放数据。",
    zhActionLabel: "发起新会话",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "Raised when next_gen <= highest_gen on open_session. The rejected generation is never retried; only a fresh session is allowed.",
  },
  {
    code: "StaleGeneration",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [101, 117], "StaleGeneration"),
      rust(SRC.m4Proto, [410, 435, 446], "StaleGeneration"),
      rust(SRC.m4Scenarios, [346], "StaleGeneration"),
      draft(SRC.spec02, [30], "StaleGeneration"),
    ],
    zhMessage: "迟到的旧代次数据已丢弃，当前会话不受影响。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "off",
    tone: "neutral",
    userVisible: false,
    aliases: [],
    note: "Silently dropped (zero UI flicker, never revives a session); redacted debug log only.",
  },
  {
    code: "TerminalSession",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [102, 118], "TerminalSession"),
      rust(SRC.m4Proto, [417, 453], "TerminalSession"),
      rust(SRC.m4Scenarios, [354], "TerminalSession"),
      draft(SRC.spec02, [31], "TerminalSession"),
    ],
    zhMessage: "会话已处于终态，迟到的数据已丢弃，终态保持不变。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "off",
    tone: "neutral",
    userVisible: false,
    aliases: [],
    note: "Silently dropped; a terminal session is never revived. Redacted debug log only.",
  },
  {
    code: "InvalidTransition",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [104, 120], "InvalidTransition"),
      rust(SRC.m4Proto, [496], "InvalidTransition"),
      rust(SRC.m4Scenarios, [594], "InvalidTransition"),
      draft(SRC.spec02, [32], "InvalidTransition"),
    ],
    zhMessage: "会话状态异常，传输已中止。",
    zhActionLabel: "重新发送",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "Illegal state-machine transition (for example Receiving receiving TransferDoneAck); stream closed, .part cleaned.",
  },
  {
    code: "ChatRelayForbidden",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [103, 119], "ChatRelayForbidden"),
      rust(SRC.m4Proto, [406, 431], "ChatRelayForbidden"),
      rust(SRC.m4Scenarios, [1023, 1024, 1025], "ChatRelayForbidden"),
      rust(SRC.m5Main, [333, 337], "ChatRelayForbidden"),
      rust(SRC.m8Frame, [22], "ChatRelayForbidden"),
      rust(SRC.m8Frame, [57], "ERR_CHAT_RELAY_FORBIDDEN"),
      rust(SRC.m8Relay, [397], "ERR_CHAT_RELAY_FORBIDDEN"),
      rust(SRC.m8Engine, [481], "ERR_CHAT_RELAY_FORBIDDEN"),
      rust(SRC.m8Engine, [533], "ChatRelayForbidden"),
      rust(SRC.m8Scenarios, [455, 456, 457, 595, 596, 597], "ChatRelayForbidden"),
      draft(SRC.spec01, [139], "ChatRelayForbidden"),
      draft(SRC.spec02, [33], "ChatRelayForbidden"),
      ui(SRC.labIpc, [749, 820], "ChatRelayForbidden"),
    ],
    zhMessage: "当前为中继路径，按开发期安全策略在线聊天仅限直连。",
    zhActionLabel: "切回直连后发送（草稿已保留）",
    retryability: "manual",
    safeAction: "switch-to-direct",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [
      {
        alias: "ChatRelayDisallowed",
        aliasKind: "ux",
        sources: [
          ux([215, 603], "ChatRelayDisallowed"),
          ui(SRC.labIpc, [750, 821], "ChatRelayDisallowed"),
        ],
        note: "UX-spec spelling (03 §8.2) retained by the IPC contract; no Rust prototype emits it.",
      },
    ],
    note: "DEC-016 policy hard block. Prototype spelling ChatRelayForbidden (m4/m5/m8) vs UX spelling ChatRelayDisallowed is a Batch 2 TBD; the draft must be kept and never auto-retried on a relay path.",
  },
  {
    code: "NonLoopbackForbidden",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m8Frame, [23], "NonLoopbackForbidden"),
      rust(SRC.m8Frame, [190, 213, 226], "ERR_NON_LOOPBACK_FORBIDDEN"),
      draft(SRC.spec02, [34], "NonLoopbackForbidden"),
      ui(SRC.labIpc, [751], "NonLoopbackForbidden"),
    ],
    zhMessage: "内部测试护栏：原型仅允许回环地址，已拒绝非本机地址。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "off",
    tone: "neutral",
    userVisible: false,
    aliases: [],
    note: "Internal test guard of the m8 prototype, NOT a production error code (spec-draft 02 row: TBD, test builds only).",
  },
  {
    code: "IoError",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [105], "Io(String)"),
      rust(SRC.m4Proto, [121], "IoError"),
      draft(SRC.spec02, [35], "IoError"),
    ],
    zhMessage: "传输读写失败，连接已中断。",
    zhActionLabel: "重试",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Rust variant is Io(String); code() maps it to IoError. Native resumes from the .part file, the Web portal cleans up. The embedded OS error text must never reach the UI.",
  },
  {
    code: "CodecError",
    canonicalStatus: "pending-batch2",
    category: "protocol",
    codePresence: "emitted",
    sources: [
      rust(SRC.m4Proto, [106], "Codec(String)"),
      rust(SRC.m4Proto, [122], "CodecError"),
      rust(SRC.m4Proto, [158], "ProtoError::Codec"),
      draft(SRC.spec02, [35], "CodecError"),
    ],
    zhMessage: "数据格式解析失败，传输已中止。",
    zhActionLabel: "重试",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Rust variant is Codec(String); code() maps it to CodecError. The embedded serde text must never reach the UI.",
  },

  // --- transport / resume / relay tickets --------------------------------------------------
  {
    code: "TicketMalformed",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m5Relay, [361], "TicketMalformed"),
      draft(SRC.spec02, [36], "TicketMalformed"),
      ui(SRC.labIpc, [755], "TicketMalformed"),
    ],
    zhMessage: "中继票据无效，连接已关闭。",
    zhActionLabel: "重新发起连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Relay ticket JSON could not be parsed; request a fresh ticket (bounded).",
  },
  {
    code: "TicketInvalid",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m5Relay, [366], "TicketInvalid"),
      draft(SRC.spec02, [36], "TicketInvalid"),
      ui(SRC.labIpc, [756], "TicketInvalid"),
    ],
    zhMessage: "中继票据无效，连接已关闭。",
    zhActionLabel: "重新发起连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Relay ticket HMAC verification failed; request a fresh ticket (bounded).",
  },
  {
    code: "TicketRoleMismatch",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m5Relay, [372], "TicketRoleMismatch"),
      draft(SRC.spec02, [37], "TicketRoleMismatch"),
      ux([608], "TicketRoleMismatch"),
      ui(SRC.labIpc, [757], "TicketRoleMismatch"),
    ],
    zhMessage: "中继会话票据不匹配，连接已安全关闭。",
    zhActionLabel: "重新发起连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Ticket role differs from the claimed role or is not sender/receiver.",
  },
  {
    code: "TicketRejected",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m8Frame, [26], "TicketRejected"),
      rust(SRC.m8Relay, [248, 264, 277, 324], "ERR_TICKET_REJECTED"),
      draft(SRC.spec02, [37], "TicketRejected"),
      ui(SRC.labIpc, [758], "TicketRejected"),
    ],
    zhMessage: "中继会话票据不匹配，连接已安全关闭。",
    zhActionLabel: "重新发起连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "m8 generic rejection ERR_TICKET_REJECTED (wrong frame kind, invalid role/mode/ticket, replay). m5 splits these into the five Ticket* codes.",
  },
  {
    code: "TicketExpired",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m5Relay, [378], "TicketExpired"),
      draft(SRC.spec02, [38], "TicketExpired"),
      ui(SRC.labIpc, [759], "TicketExpired"),
    ],
    zhMessage: "中继票据已过期，连接已安全关闭。",
    zhActionLabel: "重新发起连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Drop and reconnect; the old ticket is never reused.",
  },
  {
    code: "TicketReplayed",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m5Relay, [384], "TicketReplayed"),
      draft(SRC.spec02, [38], "TicketReplayed"),
      ui(SRC.labIpc, [760], "TicketReplayed"),
    ],
    zhMessage: "中继票据已被使用，连接已安全关闭。",
    zhActionLabel: "重新发起连接",
    retryability: "manual",
    safeAction: "restart-session",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "ticket_id replay detected; drop and reconnect, the old ticket is never reused.",
  },
  {
    code: "manifest_mismatch",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m3bMain, [123], "manifest_mismatch"),
      rust(SRC.checkM7, [150], '"same_mtime_content": "manifest_mismatch"'),
      ux([267, 287, 297, 600], "manifest_mismatch"),
      draft(SRC.spec01, [109, 110, 114], "manifest_mismatch"),
      draft(SRC.spec02, [39], "manifest_mismatch"),
      ui(SRC.labViews, [1022], "manifest_mismatch"),
      ui(SRC.labIpc, [761], "manifest_mismatch"),
    ],
    zhMessage: "发送端源文件在中断后已变化（内容摘要不匹配），已拒绝续传并清理旧缓存。",
    zhActionLabel: "从头重新发送",
    retryability: "manual",
    safeAction: "resend-from-start",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [
      {
        alias: "SourceChanged",
        aliasKind: "prototype",
        sources: [
          ui(SRC.labReducer, [15], "SourceChanged"),
          ui(SRC.labViews, [856], "SourceChanged"),
          ui(SRC.labIpc, [13], "SourceChanged -> manifest_mismatch"),
        ],
        note: "UI-lab local error name of transfer_reducer.ts; absent from docs/design/03 and from errorCodeSchema.",
      },
      {
        alias: "same_mtime_content",
        aliasKind: "spec-draft",
        sources: [
          draft(SRC.spec02, [39], "same_mtime_content"),
          draft(SRC.spec01, [110, 114], "same_mtime_content"),
          ux([297], "same_mtime_content"),
        ],
        note: "Fault-injection case name (source content changed while size and mtime stay equal); it maps to manifest_mismatch, it is not a separate code.",
      },
      {
        alias: "same_mtime_content",
        aliasKind: "prototype",
        sources: [
          rust(SRC.checkM3b, [69], "same_mtime_content"),
          rust(SRC.checkM7, [25, 150], "same_mtime_content"),
          ui(SRC.labViews, [720], "same_mtime_content"),
        ],
        note: "Case label used by the P0-M3b / P0-M7 checkers and the lab demo switch.",
      },
    ],
    note: "m3b emits the resume reason manifest_mismatch when size / mtime_ns / blake3_root differ. The retry button must turn into resend-from-start (03 §6).",
  },
  {
    code: "corrupted_meta",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m3bMain, [122], "corrupted_meta"),
      ux([298, 601], "corrupted_meta"),
      draft(SRC.spec01, [112, 115], "corrupted_meta"),
      draft(SRC.spec02, [40], "corrupted_meta"),
      ui(SRC.labIpc, [762], "corrupted_meta"),
    ],
    zhMessage: "本地续传记录已损坏，已安全清理残留临时文件并从头传输。",
    zhActionLabel: "",
    retryability: "automatic",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "info",
    userVisible: true,
    aliases: [],
    note: "Silent safe cleanup of .part / .part.meta, then automatic restart from offset 0.",
  },
  {
    code: "expired",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [
      rust(SRC.m3bMain, [124], "expired"),
      rust(SRC.m3bMain, [15], "TTL"),
      rust(SRC.checkM3b, [95], "expired"),
      draft(SRC.spec02, [40], "expired"),
      ui(SRC.labIpc, [763], "expired"),
    ],
    zhMessage: "本地续传记录已超过保留期限，已安全清理残留临时文件并从头传输。",
    zhActionLabel: "",
    retryability: "automatic",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "info",
    userVisible: true,
    aliases: [],
    note: "spec-draft 02 groups expired with the corrupted_meta copy; this entry words expiry separately. m3b TTL = 86400 s.",
  },
  {
    code: "DigestMismatch",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "spec-only",
    sources: [
      ux([299, 602], "DigestMismatch"),
      draft(SRC.spec02, [41], "DigestMismatch"),
      ui(SRC.labIpc, [764], "DigestMismatch"),
      rust(SRC.m3bMain, [154], '"chunk integrity"'),
      rust(SRC.m3bMain, [174], '"file integrity"'),
    ],
    zhMessage: "文件校验未通过，未写入正式目录，临时文件已清理。",
    zhActionLabel: "重新发送该文件",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [
      {
        alias: "HashMismatch",
        aliasKind: "prototype",
        sources: [
          ui(SRC.labReducer, [16], "HashMismatch"),
          ui(SRC.labIpc, [13], "HashMismatch -> DigestMismatch"),
        ],
        note: "UI-lab local error name of transfer_reducer.ts; absent from docs/design/03 and from errorCodeSchema.",
      },
    ],
    note: "No Rust prototype emits the literal DigestMismatch: m3b fails with the bare strings chunk integrity / file integrity (blake3).",
  },
  {
    code: "invalid_prefix",
    canonicalStatus: "pending-batch2",
    category: "transport",
    codePresence: "emitted",
    sources: [rust(SRC.m3bMain, [126], "invalid_prefix")],
    zhMessage: "本地续传数据与续传记录不一致，已安全清理残留临时文件并从头传输。",
    zhActionLabel: "",
    retryability: "automatic",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "info",
    userVisible: true,
    aliases: [],
    note: "m3b resume reason when the checkpoint offset or prefix digest disagrees with the .part file; handled like corrupted_meta (restart at offset 0). Absent from spec-draft 02 and from errorCodeSchema: registered for completeness, pending Batch 2.",
  },

  // --- storage / publish ------------------------------------------------------------------
  {
    code: "Collision",
    canonicalStatus: "pending-batch2",
    category: "storage-publish",
    codePresence: "emitted",
    sources: [
      rust(SRC.m2Lib, [41, 52], "Collision"),
      rust(SRC.m2Lib, [173, 196, 282, 310, 425, 449], "Collision"),
      rust(SRC.m2Harness, [202], "Collision"),
      rust(SRC.m2Harness, [199], "0..=1024"),
      rust(SRC.m6Wal, [100], "Collision"),
      ux([599], "Collision"),
      draft(SRC.spec02, [42], "Collision"),
      draft(SRC.spec03, [92, 150], "Collision"),
      ui(SRC.labIpc, [766], "Collision"),
    ],
    zhMessage: "目标目录中已存在过多同名文件，未能自动生成新文件名。",
    zhActionLabel: "更换接收目录或整理同名文件",
    retryability: "manual",
    safeAction: "choose-another-directory",
    alsoAllowedActions: [],
    handling: "manual_action",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "A single collision is auto-avoided as name (n); the code only surfaces once the bounded avoidance budget is exhausted. Budget differs by source: 64 in spec-draft 03 and 03 §8.2, 1025 attempts (0..=1024) in the m2 harness loop, 1024 for corrupt-backup isolation.",
  },
  {
    code: "DiskPublishUnsupportedFs",
    canonicalStatus: "pending-batch2",
    category: "storage-publish",
    codePresence: "emitted",
    sources: [
      rust(SRC.m2Lib, [42, 53], "DiskPublishUnsupportedFs"),
      rust(SRC.m2Lib, [202, 289, 313, 455], "DiskPublishUnsupportedFs"),
      rust(SRC.m2Harness, [523, 537], "DiskPublishUnsupportedFs"),
      arch(SRC.agents, [44], "DiskPublishUnsupportedFs"),
      ux([591, 598], "DiskPublishUnsupportedFs"),
      draft(SRC.spec02, [43, 100], "DiskPublishUnsupportedFs"),
      draft(SRC.spec03, [146, 147, 148], "DiskPublishUnsupportedFs"),
      ui(SRC.labReducer, [13], "DiskPublishUnsupportedFs"),
      ui(SRC.labIpc, [767, 1065], "DiskPublishUnsupportedFs"),
    ],
    zhMessage: "当前接收目录不支持安全的无覆盖原子写入，已阻止保存以防覆盖原有文件。",
    zhActionLabel: "更换本地接收目录",
    retryability: "never",
    safeAction: "choose-another-directory",
    alsoAllowedActions: ["cancel-incomplete"],
    handling: "policy_blocked",
    ariaLive: "assertive",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "Hard fail-closed (DEC-007 / B3 / R2): no overwrite rename, no cooperative app-lock fallback, no automatic retry. The persistent danger card may offer exactly the two actions listed here.",
  },
  {
    code: "UnsupportedPlatform",
    canonicalStatus: "pending-batch2",
    category: "storage-publish",
    codePresence: "emitted",
    sources: [
      rust(SRC.m2Lib, [43, 54, 124], "UnsupportedPlatform"),
      draft(SRC.spec02, [44], "UnsupportedPlatform"),
      ui(SRC.labIpc, [768], "UnsupportedPlatform"),
    ],
    zhMessage: "当前平台暂不支持安全原子发布。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "assertive",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "Returned only on targets other than Linux / Windows / macOS; not retried, hard block.",
  },
  {
    code: "PublishedButSourceRetained",
    canonicalStatus: "pending-batch2",
    category: "storage-publish",
    codePresence: "emitted",
    sources: [
      rust(SRC.m2Lib, [46, 56], "PublishedButSourceRetained"),
      rust(SRC.m2Lib, [193, 307, 446], "PublishedButSourceRetained"),
      draft(SRC.spec02, [45], "PublishedButSourceRetained"),
      draft(SRC.spec03, [150], "PublishedButSourceRetained"),
      ui(SRC.labIpc, [769], "PublishedButSourceRetained"),
    ],
    zhMessage: "文件已保存，但临时源文件未能清理（已保存的文件保持不变，不会被回滚删除）。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Hard link published but the source unlink failed: keep the published target, never roll back or delete it.",
  },
  {
    code: "DiskFull",
    canonicalStatus: "pending-batch2",
    category: "storage-publish",
    codePresence: "ui-local-only",
    sources: [ui(SRC.labReducer, [14], "DiskFull"), ui(SRC.labIpc, [14], "DiskFull")],
    zhMessage: "接收磁盘空间不足，未能保存文件。",
    zhActionLabel: "更换本地接收目录或腾出空间后重试",
    retryability: "manual",
    safeAction: "choose-another-directory",
    alsoAllowedActions: [],
    handling: "manual_action",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "UI-lab local error name of transfer_reducer.ts: no prototype wire code and no spec-draft row yet. Copy here is provisional.",
  },
  {
    code: "PermissionDenied",
    canonicalStatus: "pending-batch2",
    category: "storage-publish",
    codePresence: "ui-local-only",
    sources: [ui(SRC.labReducer, [18], "PermissionDenied"), ui(SRC.labIpc, [14], "PermissionDenied")],
    zhMessage: "接收目录没有写入权限，未能保存文件。",
    zhActionLabel: "更换本地接收目录",
    retryability: "manual",
    safeAction: "choose-another-directory",
    alsoAllowedActions: [],
    handling: "manual_action",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "UI-lab local error name of transfer_reducer.ts: no prototype wire code and no spec-draft row yet. Copy here is provisional.",
  },

  // --- network / connectivity / diagnostics ----------------------------------------------
  {
    code: "PeerDisconnected",
    canonicalStatus: "pending-batch2",
    category: "connectivity",
    codePresence: "ui-local-only",
    sources: [ui(SRC.labReducer, [17], "PeerDisconnected"), ui(SRC.labIpc, [14], "PeerDisconnected")],
    zhMessage: "对端连接已中断，传输未完成。",
    zhActionLabel: "重试续传",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "UI-lab local error name of transfer_reducer.ts: no prototype wire code and no spec-draft row yet. Copy here is provisional.",
  },
  {
    code: "NoReachablePath",
    canonicalStatus: "pending-batch2",
    category: "connectivity",
    codePresence: "emitted",
    sources: [
      rust(SRC.m8Frame, [59], "NoReachablePath"),
      ux([476, 609], "NoReachablePath"),
      draft(SRC.spec02, [56], "NoReachablePath"),
      ui(SRC.labData, [418, 425], "NoReachablePath"),
      ui(SRC.labIpc, [789, 823], "NoReachablePath"),
    ],
    zhMessage: "当前授权探测范围内未观察到可达路径，详情见 R3 诊断卡片。",
    zhActionLabel: "打开 R3 诊断（事实与未知分列）",
    retryability: "manual",
    safeAction: "open-diagnostics",
    alsoAllowedActions: [],
    handling: "manual_action",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    diagnosis: {
      claimedRootCause: null,
      guessesAllowed: false,
      observedFacts: ["本次授权探测范围内未观察到可达路径。"],
      unknownItems: [
        "无法区分是 AP 隔离、上游访问控制列表还是主机防火墙所致",
        "对端进程运行状态与电源状态未知",
        "校园网 IPv6 端到端可达性未知",
        "是否存在未获授权的隐藏内部路径未知",
      ],
      sources: [
        rust(SRC.m8Scenarios, [666], "unknowns"),
        rust(SRC.m8Scenarios, [667], "ap_isolation"),
        rust(SRC.m8Scenarios, [668], "power_state_unknown"),
        rust(SRC.m8Scenarios, [669], "ipv6_end_to_end_reachability_unknown"),
        rust(SRC.m8Scenarios, [686], '"claimedRootCause": Value::Null'),
        survey([35], "当前授权测试范围内未观察到任何可达路径"),
        draft(SRC.spec02, [152], "O5"),
      ],
    },
    note: "R3 (B6): a timeout never proves a single root cause. Facts and unknowns stay separate; claimedRootCause is null and guesses are disallowed. Field name unknowns (m8) vs unknownItems (target schema) is a Batch 2 TBD.",
  },

  // --- trust / pairing --------------------------------------------------------------------
  {
    code: "TrustPinsCorrupted",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [
      rust(SRC.m6Trust, [45, 238, 240, 251], "TrustPinsCorrupted"),
      rust(SRC.m6Main, [230, 238], "TrustPinsCorrupted"),
      draft(SRC.spec02, [46], "TrustPinsCorrupted"),
      draft(SRC.spec03, [110], "TrustPinsCorrupted"),
      ui(SRC.labIpc, [771], "TrustPinsCorrupted"),
    ],
    zhMessage: "本地信任库损坏或无法安全写入，已停用所有自动信任与业务传输（历史记录仍可只读查看）。",
    zhActionLabel: "备份并修复信任库",
    retryability: "never",
    safeAction: "repair-trust-store",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "assertive",
    tone: "danger",
    userVisible: true,
    aliases: [
      {
        alias: "StoreCorruptOrUnreadable",
        aliasKind: "ux",
        sources: [
          ux([325, 605], "StoreCorruptOrUnreadable"),
          ui(SRC.labTrust, [10, 80], "StoreCorruptOrUnreadable"),
          ui(SRC.labIpc, [718, 772], "StoreCorruptOrUnreadable"),
        ],
        note: "UX-spec fatal state (03 §4.1 / §8.2) and TrustBackendState value; the lab maps it to errorCode TrustPinsCorrupted. No Rust prototype emits it.",
      },
      {
        alias: "StoreCorruptOrUnreadable",
        aliasKind: "architecture",
        sources: [arch(SRC.adr01, [44], "StoreCorruptOrUnreadable")],
        note: "ADR-001 §1.2 fail-closed state name.",
      },
    ],
    note: "Rust variant is Corrupted; code() and the load_strict errors emit TrustPinsCorrupted. Fatal fail-closed with a persistent L3 red banner; a corrupt store is never treated as an empty table.",
  },
  {
    code: "TrustRequired",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "variant-identifier",
    sources: [
      rust(SRC.m6Trust, [36], "TrustRequired(TrustState)"),
      ui(SRC.labIpc, [773, 822], "TrustRequired"),
    ],
    zhMessage: "对方设备尚未获得信任，已阻止文件与聊天传输。",
    zhActionLabel: "请先完成配对与指纹核验",
    retryability: "never",
    safeAction: "start-pairing",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "Bare form used by errorCodeSchema and chatBlockedReasonSchema. m6 itself emits only the state-qualified forms TrustRequired:Untrusted / Pending / Revoked.",
  },
  {
    code: "TrustRequired:Untrusted",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [
      rust(SRC.m6Trust, [46], "TrustRequired:Untrusted"),
      rust(SRC.m6Trust, [274, 280], "TrustRequired(TrustState::Untrusted)"),
      draft(SRC.spec02, [47], "TrustRequired:Untrusted"),
    ],
    zhMessage: "对方设备尚未配对，已阻止文件与聊天传输。",
    zhActionLabel: "发起配对",
    retryability: "never",
    safeAction: "start-pairing",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "State-qualified form emitted by m6 code(); absent from errorCodeSchema, which only carries the bare TrustRequired.",
  },
  {
    code: "TrustRequired:Pending",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [
      rust(SRC.m6Trust, [47], "TrustRequired:Pending"),
      rust(SRC.m6Trust, [281], "TrustRequired(TrustState::Pending)"),
      draft(SRC.spec02, [47], "Pending"),
    ],
    zhMessage: "信任确认尚未完成，已阻止文件与聊天传输。",
    zhActionLabel: "核对指纹并确认信任",
    retryability: "never",
    safeAction: "verify-fingerprint",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "State-qualified form emitted by m6 code(); absent from errorCodeSchema, which only carries the bare TrustRequired.",
  },
  {
    code: "TrustRequired:Revoked",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [
      rust(SRC.m6Trust, [48], "TrustRequired:Revoked"),
      rust(SRC.m6Trust, [282], "TrustRequired(TrustState::Revoked)"),
      draft(SRC.spec02, [47], "Revoked"),
    ],
    zhMessage: "对方设备的信任已被吊销，已阻止文件与聊天传输。",
    zhActionLabel: "重新配对",
    retryability: "never",
    safeAction: "start-pairing",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "State-qualified form emitted by m6 code(); absent from errorCodeSchema, which only carries the bare TrustRequired.",
  },
  {
    code: "TrustRequired:Unknown",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [rust(SRC.m6Trust, [49], "TrustRequired:Unknown")],
    zhMessage: "内部状态：授权结果与信任状态不一致。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "off",
    tone: "neutral",
    userVisible: false,
    aliases: [],
    note: "Defensive code() branch for TrustRequired(Trusted), which m6 authorize never constructs. Absent from spec-draft 02 and from errorCodeSchema.",
  },
  {
    code: "TrustMismatch",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [
      rust(SRC.m6Trust, [50], "TrustMismatch"),
      rust(SRC.m6Trust, [277, 291], "TrustAuthError::Mismatch)"),
      rust(SRC.m6Main, [218], "TrustAuthError::Mismatch)"),
      draft(SRC.spec02, [48], "TrustMismatch"),
      ui(SRC.labIpc, [774], "TrustMismatch"),
    ],
    zhMessage: "对方设备公钥指纹与已信任记录不符，已锁定全部传输与自动重连。",
    zhActionLabel: "对比双指纹并带外核验",
    retryability: "never",
    safeAction: "verify-fingerprint",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "assertive",
    tone: "danger",
    userVisible: true,
    aliases: [
      {
        alias: "MismatchLocked",
        aliasKind: "ux",
        sources: [
          ux([324, 604], "MismatchLocked"),
          ui(SRC.labTrust, [9, 69], "MismatchLocked"),
          ui(SRC.labIpc, [717, 775], "MismatchLocked"),
        ],
        note: "UX-spec visual state (03 §4.1 / §8.2) and TrustBackendState value; the lab maps it to errorCode TrustMismatch. Never a direct path back to Trusted.",
      },
      {
        alias: "MismatchLocked",
        aliasKind: "prototype",
        sources: [rust(SRC.m6Main, [111], "MismatchLocked")],
        note: "State label of the m6 scenario JSON output.",
      },
      {
        alias: "TrustedMismatch",
        aliasKind: "ux",
        sources: [
          ux([324, 604], "TrustedMismatch"),
          ui(SRC.labData, [327], "TrustedMismatch"),
        ],
        note: "Backend-state label used by 03 §4.1 / §8.2 for the mismatch lock.",
      },
      {
        alias: "TrustedMismatch",
        aliasKind: "architecture",
        sources: [arch(SRC.adr01, [44], "TrustedMismatch")],
        note: "ADR-001 §1.2 four-state name.",
      },
      {
        alias: "TrustedMismatch",
        aliasKind: "spec-draft",
        sources: [draft(SRC.spec02, [72], "TrustedMismatch")],
        note: "Listed by spec-draft 02 §3.1 as the ADR four-state label.",
      },
    ],
    note: "Rust variant is Mismatch; code() emits TrustMismatch once the SPKI differs from the pinned value. Prototype vs UX naming (TrustMismatch / MismatchLocked / TrustedMismatch) is a Batch 2 TBD.",
  },
  {
    code: "TrustMismatchPersistFailed",
    canonicalStatus: "pending-batch2",
    category: "trust-pairing",
    codePresence: "emitted",
    sources: [
      rust(SRC.m6Trust, [51, 60], "TrustMismatchPersistFailed"),
      rust(SRC.m6Trust, [287], "MismatchPersistFailed"),
      draft(SRC.spec02, [49], "TrustMismatchPersistFailed"),
      ui(SRC.labIpc, [776], "TrustMismatchPersistFailed"),
    ],
    zhMessage: "本地信任库损坏或无法安全写入，已停用所有自动信任与业务传输（历史记录仍可只读查看）。",
    zhActionLabel: "备份并修复信任库",
    retryability: "never",
    safeAction: "repair-trust-store",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "assertive",
    tone: "danger",
    userVisible: true,
    aliases: [
      {
        alias: "MismatchPersistFailed",
        aliasKind: "prototype",
        sources: [
          rust(SRC.m6Trust, [39, 287, 344], "MismatchPersistFailed"),
          rust(SRC.m6Main, [216], "MismatchPersistFailed"),
        ],
        note: "Rust enum variant identifier in m6 (not the emitted code string).",
      },
      {
        alias: "MismatchPersistFailed",
        aliasKind: "ux",
        sources: [ux([325, 605], "MismatchPersistFailed"), ui(SRC.labIpc, [777], "MismatchPersistFailed")],
        note: "UX-spec fatal-state name (03 §4.1 / §8.2); the error propagates while the in-memory lock stays on.",
      },
    ],
    note: "code() emits TrustMismatchPersistFailed; the Rust variant identifier and the UX spec both say MismatchPersistFailed. Same fatal copy as StoreCorruptOrUnreadable; the in-memory mismatch lock remains true even when persisting fails.",
  },

  // --- web portal / auth ------------------------------------------------------------------
  {
    code: "BadRequestTeHeader",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [188], "TRANSFER_ENCODING"),
      rust(SRC.m3aServer, [191], "reject_with_close(StatusCode::BAD_REQUEST)"),
      draft(SRC.spec02, [50], "BadRequestTeHeader"),
      draft(SRC.spec04, [34], "400 Bad Request"),
      ui(SRC.labIpc, [779], "BadRequestTeHeader"),
    ],
    zhMessage: "请求头不合规，连接已关闭。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 400 + Connection: close on every route carrying Transfer-Encoding, without consuming the PIN (M3A-HTTP-TE-CL-001).",
  },
  {
    code: "PinInvalidOrWrong",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [223], "StatusCode::BAD_REQUEST"),
      rust(SRC.m3aServer, [251], "StatusCode::UNAUTHORIZED"),
      draft(SRC.spec02, [51], "PinInvalidOrWrong"),
      ui(SRC.labIpc, [780, 1167], "PinInvalidOrWrong"),
    ],
    zhMessage: "PIN 不正确，请重新输入。",
    zhActionLabel: "重新输入 PIN",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers 400 for a non-6-digit body and 401 for a wrong PIN. The spec copy appends a remaining-attempts count carried by the 401 response; it is not templated here.",
  },
  {
    code: "PinLocked60s",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [231, 250], "StatusCode::LOCKED"),
      rust(SRC.m3aServer, [246], "Duration::from_secs(60)"),
      ux([606], "PinLocked60s"),
      draft(SRC.spec02, [52], "PinLocked60s"),
      draft(SRC.spec04, [19], "423 Locked"),
      ui(SRC.labIpc, [781, 1175], "PinLocked60s"),
    ],
    zhMessage: "PIN 连续错误 5 次，已锁定 60 秒并作废当前令牌。",
    zhActionLabel: "等待解锁后在桌面端查看新 PIN",
    retryability: "manual",
    safeAction: "wait-and-retry",
    alsoAllowedActions: [],
    handling: "manual_action",
    ariaLive: "assertive",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 423 Locked after 5 failures (60 s, tokens rotated). The spec copy appends an unlock clock time; it is not templated here.",
  },
  {
    code: "HostOriginForbidden403",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [198, 260, 282, 346, 378, 397], "StatusCode::FORBIDDEN"),
      ux([607], "HostOriginForbidden403"),
      draft(SRC.spec02, [53], "HostOriginForbidden403"),
      ui(SRC.labIpc, [782], "HostOriginForbidden403"),
    ],
    zhMessage: "请求来源未通过本地安全校验，已拒绝访问。",
    zhActionLabel: "使用桌面端显示的正确局域网链接",
    retryability: "never",
    safeAction: "use-desktop-link",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "danger",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 403 for an invalid or duplicated Host / Origin, a missing Origin on POST or /ws, a missing or invalid token, or a missing compat acknowledgement.",
  },
  {
    code: "BodyTimeout408",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [137], "NON_UPLOAD_BODY_TIMEOUT"),
      rust(SRC.m3aServer, [179], "StatusCode::REQUEST_TIMEOUT"),
      draft(SRC.spec02, [54], "BodyTimeout408"),
      draft(SRC.spec04, [35], "408"),
      ui(SRC.labIpc, [783], "BodyTimeout408"),
    ],
    zhMessage: "请求超时，连接已关闭。",
    zhActionLabel: "重试",
    retryability: "manual",
    safeAction: "retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 408 when a non-upload body is not read within 3 s. Does not count as a PIN failure.",
  },
  {
    code: "BodyTooLarge413",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [138], "NON_UPLOAD_BODY_LIMIT"),
      rust(SRC.m3aServer, [180, 216, 387], "StatusCode::PAYLOAD_TOO_LARGE"),
      draft(SRC.spec02, [54], "BodyTooLarge413"),
      ui(SRC.labIpc, [784], "BodyTooLarge413"),
    ],
    zhMessage: "请求内容超过大小限制，已拒绝。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 413 when a non-upload body exceeds 1024 bytes. Does not count as a PIN failure.",
  },
  {
    code: "LengthRequired411",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [288], "StatusCode::LENGTH_REQUIRED"),
      draft(SRC.spec02, [54], "LengthRequired411"),
      ui(SRC.labIpc, [785], "LengthRequired411"),
    ],
    zhMessage: "上传请求缺少有效的长度信息，已拒绝。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 411 when the /upload Content-Length is absent or out of range.",
  },
  {
    code: "UnsupportedMedia415",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [381], "StatusCode::UNSUPPORTED_MEDIA_TYPE"),
      draft(SRC.spec02, [54], "UnsupportedMedia415"),
      draft(SRC.spec04, [36], "415"),
      ui(SRC.labIpc, [786], "UnsupportedMedia415"),
    ],
    zhMessage: "请求内容格式不受支持，已拒绝。",
    zhActionLabel: "",
    retryability: "never",
    safeAction: "none",
    alsoAllowedActions: [],
    handling: "policy_blocked",
    ariaLive: "polite",
    tone: "warning",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 415 when POST /compat is not application/json.",
  },
  {
    code: "UploadBusy429",
    canonicalStatus: "pending-batch2",
    category: "portal-auth",
    codePresence: "mapped-from-status",
    sources: [
      rust(SRC.m3aServer, [283], "upload_slot"),
      rust(SRC.m3aServer, [284], "StatusCode::TOO_MANY_REQUESTS"),
      draft(SRC.spec02, [55], "UploadBusy429"),
      ui(SRC.labIpc, [787], "UploadBusy429"),
    ],
    zhMessage: "当前已有上传进行中，请稍后重试。",
    zhActionLabel: "稍后重试",
    retryability: "manual",
    safeAction: "wait-and-retry",
    alsoAllowedActions: [],
    handling: "retryable",
    ariaLive: "polite",
    tone: "info",
    userVisible: true,
    aliases: [],
    note: "No Rust literal: m3a answers HTTP 429 when the single upload_slot semaphore is held. HTTP 429 is reserved for this; PIN lockout must use 423.",
  },
] as const satisfies readonly ErrorCatalogEntry[]);

// ---------------------------------------------------------------------------
// 5. Derived read-only indexes (Map-based: no prototype-chain lookup can ever hit)
// ---------------------------------------------------------------------------

export type ErrorCatalogCode = (typeof ERROR_CATALOG)[number]["code"];
export type ErrorCatalogAlias = (typeof ERROR_CATALOG)[number]["aliases"][number]["alias"];

export const ERROR_CATEGORIES = Object.freeze([
  "protocol",
  "transport",
  "storage-publish",
  "trust-pairing",
  "portal-auth",
  "connectivity",
] as const);
export const ERROR_RETRYABILITIES = Object.freeze(["never", "manual", "automatic"] as const);
export const ERROR_SAFE_ACTIONS = Object.freeze([
  "none",
  "retry",
  "resend-from-start",
  "restart-session",
  "wait-and-retry",
  "choose-another-directory",
  "cancel-incomplete",
  "start-pairing",
  "verify-fingerprint",
  "repair-trust-store",
  "switch-to-direct",
  "open-diagnostics",
  "use-desktop-link",
  "upgrade-app",
] as const);
export const ERROR_HANDLING_CLASSES = Object.freeze([
  "retryable",
  "manual_action",
  "policy_blocked",
] as const);
export const ERROR_ARIA_LIVE_LEVELS = Object.freeze(["off", "polite", "assertive"] as const);
export const ERROR_TONES = Object.freeze(["neutral", "info", "warning", "danger"] as const);
export const ERROR_ALIAS_KINDS = Object.freeze([
  "prototype",
  "ux",
  "spec-draft",
  "architecture",
] as const);
export const ERROR_SOURCE_KINDS = Object.freeze([
  "prototype",
  "ui-prototype",
  "ux-spec",
  "spec-draft",
  "architecture",
  "verification",
] as const);

export const ERROR_CATEGORY_ZH_LABEL: Readonly<Record<ErrorCategory, string>> = Object.freeze({
  protocol: "协议/代次",
  transport: "传输/续传",
  "storage-publish": "存储/发布",
  "trust-pairing": "信任/配对",
  "portal-auth": "门户/鉴权",
  connectivity: "网络/连通",
});

/** Default button label per safe action (entries may override the primary label via zhActionLabel). */
export const SAFE_ACTION_ZH_LABEL: Readonly<Record<ErrorSafeAction, string>> = Object.freeze({
  none: "",
  retry: "重试",
  "resend-from-start": "从头重新发送",
  "restart-session": "重新发起连接",
  "wait-and-retry": "稍后重试",
  "choose-another-directory": "更换本地接收目录",
  "cancel-incomplete": "取消未完成项",
  "start-pairing": "发起配对",
  "verify-fingerprint": "核对指纹",
  "repair-trust-store": "备份并修复信任库",
  "switch-to-direct": "切回直连后发送",
  "open-diagnostics": "打开 R3 诊断卡片",
  "use-desktop-link": "使用桌面端显示的局域网链接",
  "upgrade-app": "升级到最新版本",
});

/** Catalog schema version. The pre-release tag repeats the freeze state on purpose. */
export const ERROR_CATALOG_VERSION = "0.1.0-pending-batch2";

interface AliasIndexRow {
  readonly alias: string;
  readonly code: string;
  readonly records: readonly ErrorAlias[];
}

/**
 * Widened view of the literal tuple. The integrity and index code below iterates this view so that it
 * keeps compiling no matter how narrow the per-entry literal types are.
 */
const CATALOG_VIEW: readonly ErrorCatalogEntry[] = ERROR_CATALOG;

function freezeRefs(refs: readonly ErrorSourceRef[]): void {
  Object.freeze(refs);
  for (const item of refs) {
    Object.freeze(item);
  }
}

function deepFreezeEntry(entry: ErrorCatalogEntry): void {
  Object.freeze(entry);
  freezeRefs(entry.sources);
  Object.freeze(entry.alsoAllowedActions);
  Object.freeze(entry.aliases);
  for (const alias of entry.aliases) {
    Object.freeze(alias);
    freezeRefs(alias.sources);
  }
  const diagnosis = entry.diagnosis;
  if (diagnosis !== undefined) {
    Object.freeze(diagnosis);
    Object.freeze(diagnosis.observedFacts);
    Object.freeze(diagnosis.unknownItems);
    freezeRefs(diagnosis.sources);
  }
}

/** Returns every integrity problem of the catalog; an empty list means the catalog is consistent. */
function findIntegrityProblems(entries: readonly ErrorCatalogEntry[]): string[] {
  const problems: string[] = [];
  const codes = new Set<string>();
  const aliases = new Map<string, string>();
  for (const entry of entries) {
    if (codes.has(entry.code)) {
      problems.push(`duplicate primary code "${entry.code}"`);
    }
    codes.add(entry.code);
    if (entry.sources.length === 0) {
      problems.push(`entry "${entry.code}" has no source citation`);
    }
    for (const alias of entry.aliases) {
      if (alias.alias === entry.code) {
        problems.push(`alias "${alias.alias}" equals its own primary code`);
      }
      const owner = aliases.get(alias.alias);
      if (owner !== undefined && owner !== entry.code) {
        problems.push(`alias "${alias.alias}" points to both "${owner}" and "${entry.code}"`);
      }
      aliases.set(alias.alias, entry.code);
    }
  }
  for (const code of codes) {
    if (aliases.has(code)) {
      problems.push(`primary code "${code}" is also registered as an alias`);
    }
  }
  return problems;
}

function collectAliasRows(entries: readonly ErrorCatalogEntry[]): Map<string, AliasIndexRow> {
  const rows = new Map<string, AliasIndexRow>();
  for (const entry of entries) {
    for (const alias of entry.aliases) {
      const existing = rows.get(alias.alias);
      const row: AliasIndexRow =
        existing === undefined
          ? { alias: alias.alias, code: entry.code, records: [alias] }
          : { alias: existing.alias, code: existing.code, records: [...existing.records, alias] };
      rows.set(alias.alias, row);
    }
  }
  return rows;
}

function buildAliasResolutions(
  entries: readonly ErrorCatalogEntry[],
  entryByCode: ReadonlyMap<string, ErrorCatalogEntry>,
): ReadonlyMap<string, ErrorAliasResolution> {
  const resolutions = new Map<string, ErrorAliasResolution>();
  for (const row of collectAliasRows(entries).values()) {
    const entry = entryByCode.get(row.code);
    const first = row.records[0];
    // Integrity is asserted before this runs, so both misses are impossible; fail closed regardless.
    if (entry === undefined || first === undefined) {
      continue;
    }
    const aliasKinds = [...new Set(row.records.map((record) => record.aliasKind))];
    const sources = row.records.flatMap((record) => record.sources);
    resolutions.set(
      row.alias,
      Object.freeze({
        alias: row.alias,
        code: row.code,
        entry,
        aliasKind: first.aliasKind,
        aliasKinds: Object.freeze(aliasKinds),
        sources: Object.freeze(sources),
      }),
    );
  }
  return resolutions;
}

for (const entry of CATALOG_VIEW) {
  deepFreezeEntry(entry);
}

const INTEGRITY_PROBLEMS: readonly string[] = findIntegrityProblems(CATALOG_VIEW);
if (INTEGRITY_PROBLEMS.length > 0) {
  throw new Error(`error_catalog integrity violated: ${INTEGRITY_PROBLEMS.join("; ")}`);
}

const ENTRY_BY_CODE: ReadonlyMap<string, ErrorCatalogEntry> = new Map(
  CATALOG_VIEW.map((entry) => [entry.code, entry] as const),
);
const RESOLUTION_BY_ALIAS: ReadonlyMap<string, ErrorAliasResolution> = buildAliasResolutions(
  CATALOG_VIEW,
  ENTRY_BY_CODE,
);
const CATALOG_CODES: readonly string[] = Object.freeze(CATALOG_VIEW.map((entry) => entry.code));
const CATALOG_ALIASES: readonly string[] = Object.freeze([...RESOLUTION_BY_ALIAS.keys()]);

/** Longest registered code or alias. Longer inputs can never match and are rejected before hashing. */
const LOOKUP_LENGTH_LIMIT: number = Math.max(
  0,
  ...CATALOG_CODES.map((code) => code.length),
  ...CATALOG_ALIASES.map((alias) => alias.length),
);

function isLookupCandidate(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= LOOKUP_LENGTH_LIMIT;
}

/** Exact primary-key lookup. Unknown, alias, empty, oversized, or prototype-chain names return undefined. */
export function getErrorCatalogEntry(code: string): ErrorCatalogEntry | undefined {
  if (!isLookupCandidate(code)) {
    return undefined;
  }
  return ENTRY_BY_CODE.get(code);
}

/** Exact alias lookup. Primary codes are not aliases and return undefined. */
export function resolveErrorAlias(alias: string): ErrorAliasResolution | undefined {
  if (!isLookupCandidate(alias)) {
    return undefined;
  }
  return RESOLUTION_BY_ALIAS.get(alias);
}

/** Total lookup for UI consumers: primary code first, then alias. Unknown input returns undefined. */
export function resolveErrorCatalogEntry(input: string): ErrorCatalogEntry | undefined {
  const direct = getErrorCatalogEntry(input);
  if (direct !== undefined) {
    return direct;
  }
  return resolveErrorAlias(input)?.entry;
}

/** Frozen list of primary codes in catalog order. */
export function listErrorCatalogCodes(): readonly string[] {
  return CATALOG_CODES;
}

/** Frozen list of distinct alias spellings in catalog order. */
export function listErrorAliases(): readonly string[] {
  return CATALOG_ALIASES;
}

// ---------------------------------------------------------------------------
// 6. Compile-time drift guards against sibling UI-lab modules (zero runtime imports)
// ---------------------------------------------------------------------------

type AssertExtends<A extends B, B> = A extends B ? true : never;
type IsExactlyString<T> = string extends T ? true : false;

const _assertTransferErrorsResolvable: AssertExtends<
  Exclude<TransferTerminalError, null>,
  ErrorCatalogCode | ErrorCatalogAlias
> = true;
const _assertHandlingMatchesContract: AssertExtends<
  ErrorHandling,
  InferSchema<typeof errorCategorySchema>
> = true;
const _assertCodesStayLiteral: IsExactlyString<ErrorCatalogCode> extends false ? true : never = true;
const _assertAliasesStayLiteral: IsExactlyString<ErrorCatalogAlias> extends false ? true : never = true;
void _assertTransferErrorsResolvable;
void _assertHandlingMatchesContract;
void _assertCodesStayLiteral;
void _assertAliasesStayLiteral;
