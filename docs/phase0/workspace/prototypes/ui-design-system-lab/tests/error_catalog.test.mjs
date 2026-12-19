// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for error_catalog (unified error-code lookup, alias namespaces, zh-CN copy hygiene,
// fail-closed and R3 fact/unknown semantics, prototype-chain safety, contract coverage, citation hygiene).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
import { errorCategorySchema, errorCodeSchema } from "../dist/components/ipc_schemas.js";
import {
  ERROR_ALIAS_KINDS,
  ERROR_ARIA_LIVE_LEVELS,
  ERROR_CATEGORIES,
  ERROR_CATALOG,
  ERROR_CATALOG_VERSION,
  ERROR_CATEGORY_ZH_LABEL,
  ERROR_HANDLING_CLASSES,
  ERROR_RETRYABILITIES,
  ERROR_SAFE_ACTIONS,
  ERROR_SOURCE_KINDS,
  ERROR_TONES,
  SAFE_ACTION_ZH_LABEL,
  getErrorCatalogEntry,
  listErrorAliases,
  listErrorCatalogCodes,
  resolveErrorAlias,
  resolveErrorCatalogEntry,
} from "../dist/components/error_catalog.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "..", "..", "..", "..", "..", "..");
const CATALOG_SOURCE_PATH = resolve(HERE, "../src/components/error_catalog.ts");
const CATALOG_DIST_PATH = resolve(HERE, "../dist/components/error_catalog.js");
const SPEC_DRAFT_02 = "docs/handoffs/spec-drafts/02-error-codes-and-trust-states.draft.md";

// Line-exact citation verification is opt-in: set GRIDYARD_ERROR_CATALOG_STRICT_CITATIONS=1 to compare every cited
// line with the real repository file (run it at Batch 2 freeze). The default run stays line-independent so that an
// unrelated edit to a cited document (for example AGENTS.md gaining a line) cannot turn the kit test suite red.
const STRICT_CITATIONS = process.env.GRIDYARD_ERROR_CATALOG_STRICT_CITATIONS === "1";

const FILE_CACHE = new Map();

function readRepoFile(relativePath) {
  assert.ok(
    typeof relativePath === "string" &&
      relativePath.length > 0 &&
      !relativePath.startsWith("/") &&
      !relativePath.includes("..") &&
      !relativePath.includes("\\") &&
      !/^[A-Za-z]:/.test(relativePath),
    `citation path must be repository-relative, got ${JSON.stringify(relativePath)}`,
  );
  if (!FILE_CACHE.has(relativePath)) {
    FILE_CACHE.set(relativePath, readFileSync(resolve(REPO_ROOT, relativePath), "utf8"));
  }
  return FILE_CACHE.get(relativePath);
}

function sourceRefOwner(context, ref) {
  return `${context} -> ${ref.kind} ${ref.file}:${ref.lines.join(",")}`;
}

function verifySourceRefShape(ref, context) {
  const owner = sourceRefOwner(context, ref);
  assert.ok(ERROR_SOURCE_KINDS.includes(ref.kind), `${owner}: unknown source kind`);
  assert.ok(Array.isArray(ref.lines) && ref.lines.length > 0, `${owner}: no cited line`);
  assert.ok(typeof ref.evidence === "string" && ref.evidence.length > 0, `${owner}: empty evidence`);
  assert.ok(
    typeof ref.file === "string" && ref.file.length > 0 && !ref.file.startsWith("/") && !ref.file.includes(".."),
    `${owner}: cited file must be a repository-relative path`,
  );
  let previous = 0;
  for (const lineNo of ref.lines) {
    assert.ok(Number.isInteger(lineNo) && lineNo >= 1, `${owner}: invalid cited line ${lineNo}`);
    assert.ok(lineNo > previous, `${owner}: cited lines must be strictly increasing`);
    previous = lineNo;
  }
}

function verifySourceRefLines(ref, context) {
  const owner = sourceRefOwner(context, ref);
  const fileLines = readRepoFile(ref.file).split("\n");
  for (const lineNo of ref.lines) {
    assert.ok(Number.isInteger(lineNo) && lineNo >= 1 && lineNo <= fileLines.length, `${owner}: line ${lineNo} outside 1..${fileLines.length}`);
    const actual = fileLines[lineNo - 1];
    assert.ok(
      actual.includes(ref.evidence),
      `${owner}: line lacks evidence ${JSON.stringify(ref.evidence)} (actual: ${JSON.stringify(actual.trim().slice(0, 140))})`,
    );
  }
}

function specDraftSection(sectionNo) {
  const lines = readRepoFile(SPEC_DRAFT_02).split("\n");
  const start = lines.findIndex((line) => new RegExp(`^## ${sectionNo}\\b`).test(line));
  const end = lines.findIndex((line, index) => index > start && /^## \d+\b/.test(line));
  assert.ok(start >= 0 && end > start, `${SPEC_DRAFT_02}: section ${sectionNo} bounds not found`);
  return lines.slice(start, end).join("\n");
}

function* allSourceRefs() {
  for (const entry of ERROR_CATALOG) {
    for (const ref of entry.sources) {
      yield { context: `code ${entry.code}`, ref };
    }
    for (const alias of entry.aliases) {
      for (const ref of alias.sources) {
        yield { context: `alias ${alias.alias} (${alias.aliasKind})`, ref };
      }
    }
    if (entry.diagnosis !== undefined) {
      for (const ref of entry.diagnosis.sources) {
        yield { context: `diagnosis ${entry.code}`, ref };
      }
    }
  }
}

function extractEnumLiterals(source, constName) {
  const start = source.indexOf(`export const ${constName} = sEnum([`);
  assert.notEqual(start, -1, `${constName} not found`);
  const end = source.indexOf("] as const);", start);
  assert.notEqual(end, -1, `${constName} terminator not found`);
  const body = source.slice(start, end).replace(/\/\/.*$/gm, "");
  return [...body.matchAll(/"([^"]+)"/g)].map((match) => match[1]);
}

function extractUnionLiterals(source, typeName) {
  const start = source.indexOf(`export type ${typeName} =`);
  assert.notEqual(start, -1, `${typeName} not found`);
  const end = source.indexOf(";", start);
  const body = source.slice(start, end);
  return [...body.matchAll(/"([^"]+)"/g)].map((match) => match[1]);
}

function stripJsCommentsAndStrings(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/\/\/.*$/gm, " ")
    .replace(/`(?:\\.|[^`\\])*`/g, "``")
    .replace(/"(?:\\.|[^"\\\n])*"/g, '""')
    .replace(/'(?:\\.|[^'\\\n])*'/g, "''");
}

// Pinned inventory: every primary code registered by error_catalog.ts (order-independent).
const EXPECTED_CODES = [
  // protocol / generation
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
  "ChatRelayForbidden",
  "NonLoopbackForbidden",
  "IoError",
  "CodecError",
  // transport / resume / relay tickets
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
  "invalid_prefix",
  // storage / publish
  "Collision",
  "DiskPublishUnsupportedFs",
  "UnsupportedPlatform",
  "PublishedButSourceRetained",
  "DiskFull",
  "PermissionDenied",
  // connectivity
  "PeerDisconnected",
  "NoReachablePath",
  // trust / pairing
  "TrustPinsCorrupted",
  "TrustRequired",
  "TrustRequired:Untrusted",
  "TrustRequired:Pending",
  "TrustRequired:Revoked",
  "TrustRequired:Unknown",
  "TrustMismatch",
  "TrustMismatchPersistFailed",
  // web portal / auth
  "BadRequestTeHeader",
  "PinInvalidOrWrong",
  "PinLocked60s",
  "HostOriginForbidden403",
  "BodyTimeout408",
  "BodyTooLarge413",
  "LengthRequired411",
  "UnsupportedMedia415",
  "UploadBusy429",
];

// Pinned alias inventory: spelling -> primary code, and the namespaces it really lives in (catalog order).
const EXPECTED_ALIASES = {
  ChatRelayDisallowed: { code: "ChatRelayForbidden", kinds: ["ux"] },
  SourceChanged: { code: "manifest_mismatch", kinds: ["prototype"] },
  same_mtime_content: { code: "manifest_mismatch", kinds: ["spec-draft", "prototype"] },
  HashMismatch: { code: "DigestMismatch", kinds: ["prototype"] },
  StoreCorruptOrUnreadable: { code: "TrustPinsCorrupted", kinds: ["ux", "architecture"] },
  MismatchLocked: { code: "TrustMismatch", kinds: ["ux", "prototype"] },
  TrustedMismatch: { code: "TrustMismatch", kinds: ["ux", "architecture", "spec-draft"] },
  MismatchPersistFailed: { code: "TrustMismatchPersistFailed", kinds: ["prototype", "ux"] },
};

// Every code spelling listed by the spec-draft 02 §2 table (rows 25-56), primary or alias.
// The pair gives [catalog spelling, literal that must appear in the table] (the table compresses the
// state-qualified TrustRequired forms into `TrustRequired:Untrusted\|Pending\|Revoked`).
const SPEC_TABLE_CODES = [
  ["BadMagic", "BadMagic"],
  ["BadFrameHeader", "BadFrameHeader"],
  ["UnsupportedVersion", "UnsupportedVersion"],
  ["InvalidMsgType", "InvalidMsgType"],
  ["UnknownFrameKind", "UnknownFrameKind"],
  ["PayloadTooLarge", "PayloadTooLarge"],
  ["FrameTooLarge", "FrameTooLarge"],
  ["NonMonotonicGeneration", "NonMonotonicGeneration"],
  ["StaleGeneration", "StaleGeneration"],
  ["TerminalSession", "TerminalSession"],
  ["InvalidTransition", "InvalidTransition"],
  ["ChatRelayForbidden", "ChatRelayForbidden"],
  ["ChatRelayDisallowed", "ChatRelayDisallowed"],
  ["NonLoopbackForbidden", "NonLoopbackForbidden"],
  ["IoError", "IoError"],
  ["CodecError", "CodecError"],
  ["TicketMalformed", "TicketMalformed"],
  ["TicketInvalid", "TicketInvalid"],
  ["TicketRoleMismatch", "TicketRoleMismatch"],
  ["TicketRejected", "TicketRejected"],
  ["TicketExpired", "TicketExpired"],
  ["TicketReplayed", "TicketReplayed"],
  ["manifest_mismatch", "manifest_mismatch"],
  ["same_mtime_content", "same_mtime_content"],
  ["corrupted_meta", "corrupted_meta"],
  ["expired", "expired"],
  ["DigestMismatch", "DigestMismatch"],
  ["Collision", "Collision"],
  ["DiskPublishUnsupportedFs", "DiskPublishUnsupportedFs"],
  ["UnsupportedPlatform", "UnsupportedPlatform"],
  ["PublishedButSourceRetained", "PublishedButSourceRetained"],
  ["TrustPinsCorrupted", "TrustPinsCorrupted"],
  ["StoreCorruptOrUnreadable", "StoreCorruptOrUnreadable"],
  ["TrustRequired:Untrusted", "TrustRequired:Untrusted"],
  ["TrustRequired:Pending", "Pending"],
  ["TrustRequired:Revoked", "Revoked"],
  ["TrustMismatch", "TrustMismatch"],
  ["MismatchLocked", "MismatchLocked"],
  ["TrustMismatchPersistFailed", "TrustMismatchPersistFailed"],
  ["MismatchPersistFailed", "MismatchPersistFailed"],
  ["BadRequestTeHeader", "BadRequestTeHeader"],
  ["PinInvalidOrWrong", "PinInvalidOrWrong"],
  ["PinLocked60s", "PinLocked60s"],
  ["HostOriginForbidden403", "HostOriginForbidden403"],
  ["BodyTimeout408", "BodyTimeout408"],
  ["BodyTooLarge413", "BodyTooLarge413"],
  ["LengthRequired411", "LengthRequired411"],
  ["UnsupportedMedia415", "UnsupportedMedia415"],
  ["UploadBusy429", "UploadBusy429"],
  ["NoReachablePath", "NoReachablePath"],
];

const HIDDEN_CODES = ["StaleGeneration", "TerminalSession", "NonLoopbackForbidden", "TrustRequired:Unknown"];
const FAIL_CLOSED_CODES = [
  "DiskPublishUnsupportedFs",
  "UnsupportedPlatform",
  "PublishedButSourceRetained",
  "TrustPinsCorrupted",
  "TrustMismatch",
  "TrustMismatchPersistFailed",
];
// Catalog order: protocol, transport, storage, connectivity, trust, web portal.
const ASSERTIVE_CODES = [
  "DiskPublishUnsupportedFs",
  "UnsupportedPlatform",
  "TrustPinsCorrupted",
  "TrustMismatch",
  "TrustMismatchPersistFailed",
  "PinLocked60s",
];

const URL_RE = /https?:\/\//i;
const ABSOLUTE_POSIX_PATH_RE = /(?:^|[\s（(])\/(?:home|Users|root|mnt|media|tmp|var|etc|opt|private)\//i;
const WINDOWS_DRIVE_PATH_RE = /[A-Za-z]:\\/;
const LONG_HEX_RE = /[0-9a-fA-F]{32,}/;
const OPAQUE_SECRET_RE = /[A-Za-z0-9+/]{40,}={0,2}/;
const HAN_RE = /\p{Script=Han}/u;
const FORBIDDEN_COPY_SUBSTRINGS = [
  "<",
  ">",
  "-----BEGIN",
  "-----END",
  "javascript:",
  "互联网",
  "云端",
  "客服",
  "错误报告",
  "遥测",
  "根因",
  ".rs:",
  "panicked",
  "backtrace",
  "Debug",
];
// Root-cause guesses that R3 forbids in user-facing copy.
const ROOT_CAUSE_GUESSES = ["AP 隔离", "防火墙", "被墙", "屏蔽"];
const RETRY_ACTIONS = ["retry", "resend-from-start", "restart-session", "wait-and-retry"];
// Action-name segments that would fake a "skip the safety rule" affordance (UX spec §8.3 class 3).
const FORBIDDEN_ACTION_WORDS = new Set([
  "skip",
  "force",
  "ignore",
  "bypass",
  "override",
  "overwrite",
  "disable",
  "unlock",
  "unblock",
  "anyway",
  "relax",
  "downgrade",
]);

function assertSafeActionName(action) {
  for (const segment of action.split("-")) {
    assert.equal(FORBIDDEN_ACTION_WORDS.has(segment), false, `safe action ${action} must never bypass a safety rule`);
  }
}

function assertCleanUserCopy(text, owner, { unknownsAllowed = false } = {}) {
  assert.equal(URL_RE.test(text), false, `${owner}: URL in user copy`);
  for (const needle of FORBIDDEN_COPY_SUBSTRINGS) {
    assert.equal(text.includes(needle), false, `${owner}: forbidden substring ${JSON.stringify(needle)}`);
  }
  if (!unknownsAllowed) {
    for (const guess of ROOT_CAUSE_GUESSES) {
      assert.equal(text.includes(guess), false, `${owner}: root-cause guess ${JSON.stringify(guess)} in user copy`);
    }
  }
  assert.equal(ABSOLUTE_POSIX_PATH_RE.test(text), false, `${owner}: absolute POSIX path in user copy`);
  assert.equal(WINDOWS_DRIVE_PATH_RE.test(text), false, `${owner}: Windows drive path in user copy`);
  assert.equal(LONG_HEX_RE.test(text), false, `${owner}: key/fingerprint-sized hex in user copy`);
  assert.equal(OPAQUE_SECRET_RE.test(text), false, `${owner}: opaque secret-like token in user copy`);
}

function* userCopySlots(entry) {
  yield { text: entry.zhMessage, owner: `zhMessage[${entry.code}]`, requireHan: true };
  yield { text: entry.zhActionLabel, owner: `zhActionLabel[${entry.code}]`, requireHan: false };
  if (entry.diagnosis !== undefined) {
    for (const [index, fact] of entry.diagnosis.observedFacts.entries()) {
      yield { text: fact, owner: `observedFacts[${entry.code}][${index}]`, requireHan: true };
    }
    // Unknown items may name a candidate cause only as something explicitly NOT established.
    for (const [index, item] of entry.diagnosis.unknownItems.entries()) {
      yield { text: item, owner: `unknownItems[${entry.code}][${index}]`, requireHan: true, unknownsAllowed: true };
    }
  }
}

describe("error_catalog", () => {
  it("registers the pinned inventory of codes uniquely and exposes each through the lookup API", () => {
    assert.equal(readRepoFile("AGENTS.md").includes("GridYard-Next"), true, "repository root marker not found");
    assert.equal(ERROR_CATALOG.length, EXPECTED_CODES.length);
    assert.deepStrictEqual(new Set(listErrorCatalogCodes()), new Set(EXPECTED_CODES));
    assert.equal(new Set(listErrorCatalogCodes()).size, ERROR_CATALOG.length, "primary codes must be unique");
    assert.equal(Object.isFrozen(listErrorCatalogCodes()), true);
    for (const entry of ERROR_CATALOG) {
      assert.equal(getErrorCatalogEntry(entry.code), entry, `lookup must return the registered entry for ${entry.code}`);
      assert.equal(resolveErrorCatalogEntry(entry.code), entry);
      assert.equal(resolveErrorAlias(entry.code), undefined, `primary code ${entry.code} is not an alias`);
      assert.ok(entry.sources.length > 0, `${entry.code} must cite at least one source`);
      assert.ok(ERROR_CATEGORIES.includes(entry.category), `${entry.code}: category outside the enum`);
    }
    assert.equal(
      getErrorCatalogEntry("DiskPublishUnsupportedFs").zhMessage,
      "当前接收目录不支持安全的无覆盖原子写入，已阻止保存以防覆盖原有文件。",
    );
  });

  it("marks every entry pending-batch2 so the catalog never claims a frozen name", () => {
    for (const entry of ERROR_CATALOG) {
      assert.equal(entry.canonicalStatus, "pending-batch2", entry.code);
    }
    assert.match(ERROR_CATALOG_VERSION, /^\d+\.\d+\.\d+-pending-batch2$/);
    // The TBD this catalog closes must still be the one on record (located by text, never by line number).
    const tbdNotes = readRepoFile(SPEC_DRAFT_02)
      .split("\n")
      .filter((line) => line.includes("查表器尚未独立封装"));
    assert.equal(tbdNotes.length, 1, `${SPEC_DRAFT_02} must carry exactly one lookup-table note`);
    assert.ok(tbdNotes[0].includes("TBD"), `${SPEC_DRAFT_02}: the lookup-table note must still carry the TBD`);
  });

  it("keeps zh-CN user copy non-empty and free of markup, URLs, secrets, paths, and public-network wording", () => {
    for (const entry of ERROR_CATALOG) {
      assert.match(entry.zhMessage, HAN_RE, `${entry.code}: zhMessage must be Chinese`);
      for (const slot of userCopySlots(entry)) {
        if (slot.requireHan) {
          assert.equal(slot.text.trim().length > 0, true, `${slot.owner}: must not be empty`);
          assert.match(slot.text, HAN_RE, `${slot.owner}: must be Chinese`);
        }
        assertCleanUserCopy(slot.text, slot.owner, { unknownsAllowed: slot.unknownsAllowed === true });
      }
    }
    for (const [action, label] of Object.entries(SAFE_ACTION_ZH_LABEL)) {
      assertCleanUserCopy(label, `SAFE_ACTION_ZH_LABEL[${action}]`);
      assert.equal(label.length > 0, action !== "none", `default label for ${action}`);
    }
    for (const [category, label] of Object.entries(ERROR_CATEGORY_ZH_LABEL)) {
      assertCleanUserCopy(label, `ERROR_CATEGORY_ZH_LABEL[${category}]`);
    }
    assert.deepStrictEqual(Object.keys(SAFE_ACTION_ZH_LABEL), [...ERROR_SAFE_ACTIONS]);
    assert.deepStrictEqual(Object.keys(ERROR_CATEGORY_ZH_LABEL), [...ERROR_CATEGORIES]);
  });

  it("confines retryability, safeAction, category, handling, ariaLive, tone, and alias kinds to the declared enums", () => {
    for (const action of ERROR_SAFE_ACTIONS) {
      assertSafeActionName(action);
      assert.match(action, /^[a-z]+(-[a-z]+)*$/, `safe action ${action} must be a lower-kebab identifier`);
    }
    for (const entry of ERROR_CATALOG) {
      const id = entry.code;
      assert.ok(ERROR_RETRYABILITIES.includes(entry.retryability), `${id}: retryability outside the enum`);
      assert.ok(ERROR_SAFE_ACTIONS.includes(entry.safeAction), `${id}: safeAction outside the enum`);
      assert.ok(ERROR_HANDLING_CLASSES.includes(entry.handling), `${id}: handling outside the enum`);
      assert.equal(errorCategorySchema.safeParse(entry.handling).ok, true, `${id}: handling must match errorCategorySchema`);
      assert.ok(ERROR_ARIA_LIVE_LEVELS.includes(entry.ariaLive), `${id}: ariaLive outside the enum`);
      assert.ok(ERROR_TONES.includes(entry.tone), `${id}: tone outside the enum`);
      assert.equal(typeof entry.userVisible, "boolean", `${id}: userVisible must be boolean`);
      assert.equal(
        entry.safeAction === "none",
        entry.zhActionLabel === "",
        `${id}: zhActionLabel must be empty if and only if safeAction is "none"`,
      );
      assert.equal(
        new Set(entry.alsoAllowedActions).size,
        entry.alsoAllowedActions.length,
        `${id}: duplicate alsoAllowedActions`,
      );
      assert.equal(entry.alsoAllowedActions.includes("none"), false, `${id}: "none" is not an additional action`);
      assert.equal(entry.alsoAllowedActions.includes(entry.safeAction), false, `${id}: primary action repeated`);
      for (const action of entry.alsoAllowedActions) {
        assert.ok(ERROR_SAFE_ACTIONS.includes(action), `${id}: alsoAllowedActions outside the enum`);
      }
      if (entry.retryability === "never") {
        assert.equal(RETRY_ACTIONS.includes(entry.safeAction), false, `${id}: retrying a never-retry code`);
        assert.equal(entry.alsoAllowedActions.some((action) => RETRY_ACTIONS.includes(action)), false, `${id}: retry action offered`);
      }
      if (entry.retryability === "automatic") {
        assert.equal(entry.safeAction, "none", `${id}: automatic recovery needs no user action`);
        assert.equal(entry.alsoAllowedActions.length, 0, `${id}: automatic recovery offers no extra action`);
      }
      if (entry.retryability === "manual") {
        assert.notEqual(entry.safeAction, "none", `${id}: a manual retry needs a safe action`);
      }
      if (entry.userVisible === false) {
        assert.equal(entry.ariaLive, "off", `${id}: hidden codes must not be announced`);
      } else {
        assert.notEqual(entry.ariaLive, "off", `${id}: visible codes need an aria-live level`);
      }
      if (entry.handling === "policy_blocked") {
        assert.notEqual(entry.retryability, "automatic", `${id}: a policy hard block is never auto-retried`);
      }
      if (entry.handling === "retryable") {
        assert.notEqual(entry.retryability, "never", `${id}: retryable class needs a retry path`);
      }
      if (entry.handling === "manual_action") {
        assert.notEqual(entry.safeAction, "none", `${id}: manual intervention needs a safe action`);
        assert.notEqual(entry.retryability, "automatic", `${id}: manual intervention is not automatic`);
      }
      for (const alias of entry.aliases) {
        assert.ok(ERROR_ALIAS_KINDS.includes(alias.aliasKind), `${id}: aliasKind outside the enum`);
      }
    }
    assert.deepStrictEqual(
      ERROR_CATALOG.filter((entry) => entry.userVisible === false).map((entry) => entry.code),
      HIDDEN_CODES,
    );
    assert.deepStrictEqual(
      ERROR_CATALOG.filter((entry) => entry.ariaLive === "assertive").map((entry) => entry.code),
      ASSERTIVE_CODES,
    );
  });

  it("returns undefined without throwing for unknown codes", () => {
    const unknowns = [
      "",
      " ",
      "diskpublishunsupportedfs",
      "DISKPUBLISHUNSUPPORTEDFS",
      " DiskPublishUnsupportedFs",
      "DiskPublishUnsupportedFs ",
      "DiskPublishUnsupportedFs\n",
      "TrustMismatch\u0000",
      "InventedErrorCode",
      "TrustPinsCorrupt",
      "ChatRelayDisallow",
      "unknown",
      "error",
    ];
    for (const unknown of unknowns) {
      assert.equal(getErrorCatalogEntry(unknown), undefined, `getErrorCatalogEntry(${JSON.stringify(unknown)})`);
      assert.equal(resolveErrorAlias(unknown), undefined, `resolveErrorAlias(${JSON.stringify(unknown)})`);
      assert.equal(resolveErrorCatalogEntry(unknown), undefined, `resolveErrorCatalogEntry(${JSON.stringify(unknown)})`);
    }
  });

  it("never hits the prototype chain and stays safe for empty, oversized, and non-string inputs", () => {
    const chainNames = ["__proto__", "constructor", "prototype", "toString", "hasOwnProperty", "valueOf", "length", "name", "0", "-1", "NaN"];
    const oversized = ["x".repeat(1_000_000), "TrustMismatch" + " ".repeat(100_000), "\u0000".repeat(10_000), "TrustMismatch".repeat(20_000)];
    const nonStrings = [undefined, null, 0, 1, -1, true, false, {}, [], ["TrustMismatch"], Symbol("TrustMismatch"), 123n, () => "TrustMismatch"];
    for (const value of [...chainNames, ...oversized, ...nonStrings]) {
      assert.equal(getErrorCatalogEntry(value), undefined, `getErrorCatalogEntry must miss for ${String(value).slice(0, 24)}`);
      assert.equal(resolveErrorAlias(value), undefined, `resolveErrorAlias must miss for ${String(value).slice(0, 24)}`);
      assert.equal(resolveErrorCatalogEntry(value), undefined, `resolveErrorCatalogEntry must miss for ${String(value).slice(0, 24)}`);
    }
    Object.prototype.errorCatalogPolluted = { code: "polluted" };
    Object.prototype.TrustMismatch = "polluted";
    try {
      assert.equal(getErrorCatalogEntry("errorCatalogPolluted"), undefined, "inherited property must not resolve");
      assert.equal(resolveErrorCatalogEntry("errorCatalogPolluted"), undefined, "inherited property must not resolve");
      assert.equal(getErrorCatalogEntry("TrustMismatch").code, "TrustMismatch", "real entry still wins over an inherited property");
    } finally {
      delete Object.prototype.errorCatalogPolluted;
      delete Object.prototype.TrustMismatch;
    }
    assert.equal(Object.hasOwn({}, "errorCatalogPolluted"), false, "pollution must be cleaned up");
  });

  it("resolves every registered alias to its entry and keeps aliases disjoint from primary keys", () => {
    const aliases = listErrorAliases();
    assert.equal(new Set(aliases).size, aliases.length, "alias spellings must be unique");
    assert.equal(aliases.length, Object.keys(EXPECTED_ALIASES).length);
    assert.deepStrictEqual(new Set(aliases), new Set(Object.keys(EXPECTED_ALIASES)));
    const codes = new Set(listErrorCatalogCodes());
    for (const alias of aliases) {
      assert.equal(codes.has(alias), false, `alias ${alias} must not collide with a primary code`);
      assert.equal(getErrorCatalogEntry(alias), undefined, `alias ${alias} must not be a primary key`);
      const resolution = resolveErrorAlias(alias);
      assert.ok(resolution !== undefined, `alias ${alias} must resolve`);
      assert.equal(resolution.alias, alias);
      assert.equal(resolution.entry, getErrorCatalogEntry(resolution.code), `alias ${alias} must resolve to a registered entry`);
      assert.equal(resolveErrorCatalogEntry(alias), resolution.entry, `total lookup must resolve alias ${alias}`);
      assert.equal(Object.isFrozen(resolution), true);
      assert.equal(Object.isFrozen(resolution.aliasKinds), true);
      assert.equal(Object.isFrozen(resolution.sources), true);
      assert.equal(new Set(resolution.aliasKinds).size, resolution.aliasKinds.length, `alias ${alias}: duplicate kinds`);
    }
    // Cross-check the per-entry alias records against the alias index.
    const recordCount = ERROR_CATALOG.reduce((sum, entry) => sum + entry.aliases.length, 0);
    const kindsTotal = aliases.reduce((sum, alias) => sum + resolveErrorAlias(alias).aliasKinds.length, 0);
    assert.equal(recordCount, kindsTotal, "every alias record must be represented exactly once in the index");
  });

  it("labels each alias with the namespace it really lives in, per grep-verified sources", () => {
    for (const [alias, expected] of Object.entries(EXPECTED_ALIASES)) {
      const resolution = resolveErrorAlias(alias);
      assert.equal(resolution.code, expected.code, `alias ${alias} -> ${expected.code}`);
      assert.deepStrictEqual([...resolution.aliasKinds], expected.kinds, `alias ${alias} kinds`);
      assert.equal(resolution.aliasKind, expected.kinds[0]);
      assert.ok(resolution.sources.length > 0, `alias ${alias} must cite sources`);
    }
    for (const entry of ERROR_CATALOG) {
      for (const alias of entry.aliases) {
        const kinds = alias.sources.map((ref) => ref.kind);
        if (alias.aliasKind === "ux") {
          assert.ok(kinds.includes("ux-spec"), `alias ${alias.alias}: UX kind needs a docs/design/03 citation`);
        } else if (alias.aliasKind === "prototype") {
          assert.ok(
            kinds.includes("prototype") || kinds.includes("ui-prototype"),
            `alias ${alias.alias}: prototype kind needs a prototype citation`,
          );
        } else if (alias.aliasKind === "spec-draft") {
          assert.ok(kinds.includes("spec-draft"), `alias ${alias.alias}: spec-draft kind needs a spec-draft citation`);
        } else if (alias.aliasKind === "architecture") {
          assert.ok(kinds.includes("architecture"), `alias ${alias.alias}: architecture kind needs an ADR citation`);
        }
        assert.equal(alias.sources.some((ref) => ref.file.includes("desktop-tauri-ui-preview") || ref.file.includes("web-portal-ui-preview")), false, `alias ${alias.alias}: volatile preview files must not be cited by line`);
      }
    }
    // Facts that decide the Batch 2 naming discussion, spelled exactly as the code has them.
    const emittedByRust = ERROR_CATALOG.filter((entry) => entry.codePresence === "emitted").map((entry) => entry.code);
    for (const code of ["ChatRelayForbidden", "TrustPinsCorrupted", "TrustMismatch", "TrustMismatchPersistFailed"]) {
      assert.ok(emittedByRust.includes(code), `${code} is the Rust-emitted spelling`);
    }
    for (const alias of ["ChatRelayDisallowed", "StoreCorruptOrUnreadable", "MismatchLocked", "MismatchPersistFailed", "TrustedMismatch"]) {
      assert.ok(!listErrorCatalogCodes().includes(alias), `${alias} must stay an alias until Batch 2`);
      assert.equal(
        ERROR_CATALOG.some((entry) => entry.codePresence === "emitted" && entry.aliases.some((record) => record.alias === alias)),
        true,
        `${alias} must be attached to a Rust-emitted primary code`,
      );
    }
  });

  it("keeps DiskPublishUnsupportedFs and the other fail-closed codes hard fail-closed", () => {
    const blocked = getErrorCatalogEntry("DiskPublishUnsupportedFs");
    assert.equal(blocked.retryability, "never", "must never be auto-retried");
    assert.equal(blocked.safeAction, "choose-another-directory");
    assert.equal(blocked.zhActionLabel, "更换本地接收目录");
    assert.deepStrictEqual([...blocked.alsoAllowedActions], ["cancel-incomplete"]);
    assert.equal(SAFE_ACTION_ZH_LABEL["cancel-incomplete"], "取消未完成项");
    assert.equal(blocked.handling, "policy_blocked");
    assert.equal(blocked.userVisible, true);
    assert.equal(blocked.ariaLive, "assertive");
    assert.match(blocked.zhMessage, /无覆盖/);
    assert.match(blocked.zhMessage, /以防覆盖/);
    for (const code of FAIL_CLOSED_CODES) {
      const entry = getErrorCatalogEntry(code);
      assert.equal(entry.retryability, "never", `${code} must never be retried`);
      assert.equal(entry.handling, "policy_blocked", `${code} must be a policy hard block`);
    }
    // The UX alias of the mismatch lock resolves to the same fail-closed entry.
    const locked = resolveErrorCatalogEntry("MismatchLocked");
    assert.equal(locked.code, "TrustMismatch");
    assert.equal(locked.retryability, "never");
    assert.equal(locked.safeAction, "verify-fingerprint");
    const relayChat = getErrorCatalogEntry("ChatRelayForbidden");
    assert.notEqual(relayChat.retryability, "automatic", "DEC-016 chat block is never auto-retried");
    assert.equal(relayChat.safeAction, "switch-to-direct");
    assert.equal(relayChat.handling, "policy_blocked");
  });

  it("keeps R3 diagnostics split into observed facts and unknowns without claiming a root cause", () => {
    const entry = getErrorCatalogEntry("NoReachablePath");
    assert.equal(entry.safeAction, "open-diagnostics");
    assert.match(entry.zhMessage, /未观察到可达路径/);
    assert.equal(
      ERROR_CATALOG.filter((item) => item.diagnosis !== undefined).map((item) => item.code).join(","),
      "NoReachablePath",
      "only the R3 diagnostic code carries a diagnosis block",
    );
    const diagnosis = entry.diagnosis;
    assert.equal(diagnosis.claimedRootCause, null);
    assert.equal(diagnosis.guessesAllowed, false);
    assert.ok(diagnosis.observedFacts.length > 0);
    assert.ok(diagnosis.unknownItems.length >= 4);
    for (const fact of diagnosis.observedFacts) {
      for (const hedge of ["未知", "无法", "可能", "隔离", "防火墙"]) {
        assert.equal(fact.includes(hedge), false, `observed fact must stay a plain fact: ${fact}`);
      }
      assert.match(fact, /未观察到/);
    }
    for (const unknown of diagnosis.unknownItems) {
      assert.match(unknown, /未知|无法区分/, `unknown item must be phrased as unknown: ${unknown}`);
    }
    assert.ok(diagnosis.sources.length > 0);
  });

  it("covers every IPC contract error code and every transfer reducer error name", () => {
    const contractValues = extractEnumLiterals(readRepoFile("docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/ipc_schemas.ts"), "errorCodeSchema");
    assert.ok(contractValues.length >= 47, "errorCodeSchema extraction must find the enum");
    for (const value of contractValues) {
      assert.equal(errorCodeSchema.safeParse(value).ok, true, `contract value ${value} must parse`);
      const entry = resolveErrorCatalogEntry(value);
      assert.ok(entry !== undefined, `contract error code ${value} must resolve in the catalog`);
    }
    const reducerValues = extractUnionLiterals(
      readRepoFile("docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/transfer_reducer.ts"),
      "TransferTerminalError",
    ).filter((value) => value !== "null");
    assert.ok(reducerValues.length >= 6, "TransferTerminalError extraction must find the union");
    for (const value of reducerValues) {
      assert.ok(resolveErrorCatalogEntry(value) !== undefined, `transfer reducer error name ${value} must resolve in the catalog`);
    }
    // Every spelling of the spec-draft 02 §2 table resolves, and each is literally present in that section.
    const tableText = specDraftSection(2);
    for (const [value, literal] of SPEC_TABLE_CODES) {
      assert.equal(tableText.includes(literal), true, `${literal} must literally appear in spec-draft 02 §2`);
      assert.ok(resolveErrorCatalogEntry(value) !== undefined, `spec-draft 02 §2 code ${value} must resolve in the catalog`);
    }
    assert.equal(
      new Set(SPEC_TABLE_CODES.map(([value]) => value)).size,
      SPEC_TABLE_CODES.length,
      "spec-draft 02 §2 spellings must be unique",
    );
    assert.equal(tableText.includes("TrustRequired:Untrusted\\|Pending\\|Revoked"), true, "qualified TrustRequired row must be intact");
  });

  it("keeps every source citation well-formed and consistent with its code presence (line-exact check is opt-in)", () => {
    let citationCount = 0;
    const citedFiles = new Set();
    for (const { context, ref } of allSourceRefs()) {
      citationCount += 1;
      citedFiles.add(ref.file);
      verifySourceRefShape(ref, context);
      if (STRICT_CITATIONS) {
        verifySourceRefLines(ref, context);
      }
    }
    assert.ok(citationCount >= 150, `expected a fully cited catalog, got ${citationCount} citations`);
    assert.ok(citedFiles.size >= 20, `expected citations across prototypes, UI lab, and docs, got ${citedFiles.size} files`);
    for (const entry of ERROR_CATALOG) {
      const emitted = (kind) => entry.sources.some((ref) => ref.kind === kind && ref.evidence === entry.code);
      switch (entry.codePresence) {
        case "emitted":
          assert.equal(emitted("prototype"), true, `${entry.code}: an emitted code needs a Rust prototype line carrying the literal`);
          break;
        case "variant-identifier":
          assert.equal(emitted("prototype"), false, `${entry.code}: a variant identifier is not emitted verbatim`);
          assert.ok(
            entry.sources.some((ref) => ref.kind === "prototype" && ref.evidence.startsWith(entry.code)),
            `${entry.code}: variant identifier must be cited in Rust`,
          );
          break;
        case "mapped-from-status":
          assert.equal(emitted("prototype"), false, `${entry.code}: no Rust literal exists`);
          assert.ok(entry.sources.some((ref) => ref.kind === "prototype" && ref.evidence.includes("StatusCode::")), `${entry.code}: must cite the HTTP status line`);
          break;
        case "ui-local-only":
          assert.equal(emitted("prototype"), false, `${entry.code}: UI-local names have no Rust literal`);
          assert.ok(
            entry.sources.some((ref) => ref.kind === "ui-prototype" && ref.evidence === entry.code),
            `${entry.code}: UI-local name must be cited in the UI lab`,
          );
          break;
        case "spec-only":
          assert.equal(emitted("prototype"), false, `${entry.code}: spec-only names have no Rust literal`);
          assert.ok(
            entry.sources.some((ref) => (ref.kind === "ux-spec" || ref.kind === "spec-draft") && ref.evidence === entry.code),
            `${entry.code}: spec-only name must be cited in the specs`,
          );
          break;
        default:
          assert.fail(`${entry.code}: unknown codePresence ${entry.codePresence}`);
      }
    }
    // NonLoopbackForbidden is annotated as an internal test guard.
    assert.equal(getErrorCatalogEntry("NonLoopbackForbidden").userVisible, false);
    assert.match(getErrorCatalogEntry("NonLoopbackForbidden").note, /NOT a production error code/);
    // Fail-closed and mismatch entries cite the architecture and UX sources that define them.
    assert.ok(getErrorCatalogEntry("DiskPublishUnsupportedFs").sources.some((ref) => ref.file === "AGENTS.md"));
    assert.ok(
      resolveErrorAlias("MismatchLocked").sources.some((ref) => ref.file === "docs/design/03-screens-and-security-ux-spec.md"),
      "the MismatchLocked UX alias must be cited in docs/design/03",
    );
    assert.ok(
      resolveErrorAlias("StoreCorruptOrUnreadable").sources.some((ref) => ref.file === "docs/adr/ADR-001-architecture.md"),
      "the StoreCorruptOrUnreadable alias must be cited in ADR-001",
    );
  });

  it("exports deeply frozen read-only data", () => {
    assert.equal(Object.isFrozen(ERROR_CATALOG), true);
    for (const entry of ERROR_CATALOG) {
      assert.equal(Object.isFrozen(entry), true, entry.code);
      assert.equal(Object.isFrozen(entry.sources), true, entry.code);
      assert.equal(Object.isFrozen(entry.alsoAllowedActions), true, entry.code);
      assert.equal(Object.isFrozen(entry.aliases), true, entry.code);
      for (const ref of entry.sources) {
        assert.equal(Object.isFrozen(ref), true);
        assert.equal(Object.isFrozen(ref.lines), true);
      }
      for (const alias of entry.aliases) {
        assert.equal(Object.isFrozen(alias), true);
        assert.equal(Object.isFrozen(alias.sources), true);
      }
    }
    assert.equal(Object.isFrozen(listErrorCatalogCodes()), true);
    assert.equal(Object.isFrozen(listErrorAliases()), true);
    for (const constant of [ERROR_CATEGORIES, ERROR_RETRYABILITIES, ERROR_SAFE_ACTIONS, ERROR_HANDLING_CLASSES, ERROR_ARIA_LIVE_LEVELS, ERROR_TONES, ERROR_ALIAS_KINDS, ERROR_SOURCE_KINDS]) {
      assert.equal(Object.isFrozen(constant), true);
    }
    assert.throws(() => {
      "use strict";
      getErrorCatalogEntry("TrustMismatch").retryability = "automatic";
    }, TypeError);
    assert.equal(getErrorCatalogEntry("TrustMismatch").retryability, "never");
  });

  it("static hygiene: zero any, zero DOM, zero external URL, zero runtime import in source and build output", () => {
    const source = readFileSync(CATALOG_SOURCE_PATH, "utf8");
    const dist = readFileSync(CATALOG_DIST_PATH, "utf8");

    assert.equal(/\bany\b/.test(source), false, "source must not use 'any'");
    for (const [label, needle] of [
      [": any", ": any"],
      ["as any", "as any"],
      ["<any>", "<any>"],
    ]) {
      assert.equal(source.includes(needle), false, `source must not contain ${label}`);
    }
    for (const [label, needle] of [
      ["document.", "document."],
      ["window.", "window."],
      ["innerHTML", "innerHTML"],
      ["outerHTML", "outerHTML"],
    ]) {
      assert.equal(source.includes(needle), false, `source must not reference ${label}`);
    }
    const httpScheme = ["http:", "https:"].map((scheme) => `${scheme}//`);
    for (const url of httpScheme) {
      assert.equal(source.includes(url), false, `source must not contain ${url}`);
      assert.equal(dist.includes(url), false, `dist must not contain ${url}`);
    }
    assert.equal(URL_RE.test(source), false, "source must not contain an absolute URL");
    assert.equal(URL_RE.test(dist), false, "dist must not contain an absolute URL");

    const cleaned = stripJsCommentsAndStrings(source);
    assert.equal(/@ts-(ignore|expect-error)/.test(source), false, "source must not suppress TS errors");
    assert.equal(/\beval\s*\(/.test(cleaned), false, "source must not use eval");
    assert.equal(/\bnew\s+Function\b|\bFunction\s*\(/.test(cleaned), false, "source must not use Function");
    assert.equal(
      /\b(window|document|navigator|localStorage|sessionStorage|HTMLElement|globalThis|performance)\b/.test(cleaned),
      false,
      "source must not reference DOM or host globals",
    );
    assert.equal(
      /[A-Za-z0-9_\)\]]!(?=[.\[(]|[,\s;)\]])/.test(cleaned),
      false,
      "source must not use non-null assertions",
    );
    assert.match(source, /SPDX-License-Identifier:\s*MIT OR Apache-2\.0/);
    assert.match(source, /DRAFT — PENDING PHASE 0 EXIT GATE/);
    // Only type-only imports from sibling modules: nothing may survive into the build output.
    const importLines = source.match(/^\s*import\b.*$/gm) ?? [];
    assert.ok(importLines.length > 0, "source must import sibling types");
    for (const line of importLines) {
      assert.match(line, /^\s*import\s+type\s+\{[^}]*\}\s+from\s+"\.\//, `only sibling type imports are allowed: ${line.trim()}`);
    }
    assert.equal(/^\s*import\s/m.test(dist), false, "dist must not contain runtime imports");
    assert.equal(/\brequire\s*\(/.test(dist), false, "dist must not use require");
    assert.equal(dist.includes("node:"), false, "dist must not reference node built-ins");
  });
});
