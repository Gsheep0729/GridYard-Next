// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for ipc_schemas (zero-dep Zod-semantic validators, security constraints,
// monotonic generation gate, IPC Commands/Events, Web Portal HTTP/WS, Backup manifest, and static hygiene).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
import {
  CHAT_DRAFT_MAX_LENGTH,
  HTTP_COMPAT_CONFIRM_PHRASE,
  MAX_REL_PATH_LENGTH,
  SchemaValidationError,
  backupManifestSchema,
  connTierSchema,
  createGenerationGate,
  errorCodeSchema,
  generationSchema,
  materialModeSchema,
  pin6Schema,
  sArray,
  sBoolean,
  sEnum,
  sLiteral,
  sNullable,
  sNumber,
  sOptional,
  sRefine,
  sStrictObject,
  sString,
  sUnion,
  safeRelPathSchema,
  sha256HexSchema,
  trustStateSchema,
  validateBackupManifest,
  validateIpcCommand,
  validateIpcEvent,
  validateMonotonicGeneration,
  validatePortalPinRequest,
  validatePortalPinResponse,
  validatePortalUploadAbort,
  validatePortalUploadStatus,
  validatePortalWsFrame,
} from "../dist/components/ipc_schemas.js";

const VALID_HEX = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ALT_HEX = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

function makeValidBackup() {
  return {
    schemaVersion: 1,
    exportedAtMs: 1_797_621_565_555,
    excludeSecrets: true,
    requiresRepairingOnImport: true,
    transferSessions: [
      {
        sessionId: "sess-01",
        peerId: "lab-pc-04",
        direction: "recv",
        generation: 1,
        transportTier: "Tier0Direct",
        terminalState: "PeerSaved",
        totalFiles: 1,
        savedFiles: 1,
        failedFiles: 0,
        createdAtMs: 1_797_621_560_000,
        finishedAtMs: 1_797_621_561_000,
      },
    ],
    transferItems: [
      {
        sessionId: "sess-01",
        fileIndex: 0,
        relPath: "reports/lab-note.pdf",
        finalName: "lab-note (1).pdf",
        sizeBytes: 4096,
        sha256Hex: VALID_HEX,
        itemState: "saved",
        errorCode: null,
      },
    ],
    chatMessages: [
      {
        msgId: "msg-01",
        peerId: "lab-pc-04",
        direction: "send",
        pathTier: "Tier0Direct",
        deliveryState: "sent",
        body: "收到，准备核验。",
        utcMs: 1_797_621_562_000,
      },
    ],
    appPreferences: {
      theme: "light",
      materialMode: "glass",
      reducedMotion: false,
      highContrast: false,
      receiveDirLabel: "Downloads/GridYard",
    },
    recordCount: 3,
  };
}

describe("ipc_schemas primitives", () => {
  it("validates sString min/max/nonEmpty/pattern and rejects non-strings", () => {
    const schema = sString({ nonEmpty: true, min: 2, max: 5, pattern: /^[a-z]+$/ });
    assert.deepEqual(schema.safeParse("abc"), { ok: true, data: "abc" });
    assert.equal(schema.safeParse("").ok, false);
    assert.equal(schema.safeParse("a").ok, false);
    assert.equal(schema.safeParse("abcdef").ok, false);
    assert.equal(schema.safeParse("ab1").ok, false);
    assert.equal(schema.safeParse(123).ok, false);
    assert.throws(() => schema.parse("1"), SchemaValidationError);
  });

  it("handles stateful global RegExp safely across repeated calls", () => {
    const schema = sString({ pattern: /^[0-9]+$/g });
    assert.equal(schema.safeParse("123").ok, true);
    assert.equal(schema.safeParse("456").ok, true);
    assert.equal(schema.safeParse("45a").ok, false);
  });

  it("validates sNumber finite/int/safeInt/bounds and rejects NaN and Infinity", () => {
    const intSchema = sNumber({ int: true, min: 1, max: 10 });
    assert.deepEqual(intSchema.safeParse(5), { ok: true, data: 5 });
    assert.equal(intSchema.safeParse(0).ok, false);
    assert.equal(intSchema.safeParse(11).ok, false);
    assert.equal(intSchema.safeParse(3.14).ok, false);
    assert.equal(intSchema.safeParse(Number.NaN).ok, false);
    assert.equal(intSchema.safeParse(Number.POSITIVE_INFINITY).ok, false);
    assert.equal(intSchema.safeParse(Number.NEGATIVE_INFINITY).ok, false);
    assert.equal(intSchema.safeParse("5").ok, false);

    const safeInt = sNumber({ safeInt: true });
    assert.equal(safeInt.safeParse(Number.MAX_SAFE_INTEGER).ok, true);
    assert.equal(safeInt.safeParse(Number.MAX_SAFE_INTEGER + 1).ok, false);
  });

  it("supports sBoolean, sLiteral, sEnum, sNullable, sArray, sUnion, and sRefine", () => {
    assert.equal(sBoolean().safeParse(true).ok, true);
    assert.equal(sBoolean().safeParse("true").ok, false);
    assert.equal(sLiteral("ok").safeParse("ok").ok, true);
    assert.equal(sLiteral("ok").safeParse("nope").ok, false);
    assert.equal(sEnum(["a", "b"]).safeParse("b").ok, true);
    assert.equal(sEnum(["a", "b"]).safeParse("c").ok, false);
    assert.equal(sNullable(sString()).safeParse(null).ok, true);
    assert.equal(sNullable(sString()).safeParse(undefined).ok, false);

    const arr = sArray(sNumber({ int: true }), { min: 1, max: 2 });
    assert.deepEqual(arr.safeParse([1, 2]), { ok: true, data: [1, 2] });
    assert.equal(arr.safeParse([]).ok, false);
    assert.equal(arr.safeParse([1, 2, 3]).ok, false);
    assert.equal(arr.safeParse([1, "x"]).ok, false);

    const u = sUnion([sLiteral("auto"), sNumber({ int: true, min: 0 })]);
    assert.equal(u.safeParse("auto").ok, true);
    assert.equal(u.safeParse(3).ok, true);
    assert.equal(u.safeParse(-1).ok, false);

    const even = sRefine(sNumber({ int: true }), (n) => n % 2 === 0, {
      code: "not_even",
      message: "Must be even.",
    });
    assert.equal(even.safeParse(4).ok, true);
    const oddRes = even.safeParse(5);
    assert.equal(oddRes.ok, false);
    assert.equal(oddRes.issues[0].code, "not_even");
  });

  it("enforces sStrictObject exact keys and distinguishes omitted vs explicit undefined", () => {
    const objSchema = sStrictObject({
      name: sString({ nonEmpty: true }),
      note: sOptional(sString()),
    });

    const omitted = objSchema.safeParse({ name: "alpha" });
    assert.equal(omitted.ok, true);
    assert.equal(Object.prototype.hasOwnProperty.call(omitted.data, "note"), false);

    assert.deepEqual(objSchema.safeParse({ name: "alpha", note: "hi" }), {
      ok: true,
      data: { name: "alpha", note: "hi" },
    });

    const explicitUndef = objSchema.safeParse({ name: "alpha", note: undefined });
    assert.equal(explicitUndef.ok, false);
    assert.equal(explicitUndef.issues[0].code, "explicit_undefined_for_optional_key");

    const missing = objSchema.safeParse({ note: "hi" });
    assert.equal(missing.ok, false);
    assert.equal(missing.issues[0].code, "required");

    const extra = objSchema.safeParse({ name: "alpha", extra: 1 });
    assert.equal(extra.ok, false);
    assert.equal(extra.issues[0].code, "unrecognized_key");

    assert.equal(objSchema.safeParse(null).ok, false);
    assert.equal(objSchema.safeParse([]).ok, false);
    assert.equal(objSchema.safeParse(new Date()).ok, false);
  });

  it("blocks __proto__, constructor, and prototype injection keys without polluting Object.prototype", () => {
    const objSchema = sStrictObject({
      name: sString({ nonEmpty: true }),
    });

    const protoInjected = JSON.parse('{"name":"x","__proto__":{"polluted":true}}');
    const r1 = objSchema.safeParse(protoInjected);
    assert.equal(r1.ok, false);
    assert.equal(r1.issues[0].code, "forbidden_key");
    assert.equal(({}).polluted, undefined);

    const ctorInjected = { name: "x", constructor: { bad: 1 } };
    const r2 = objSchema.safeParse(ctorInjected);
    assert.equal(r2.ok, false);
    assert.equal(r2.issues[0].code, "forbidden_key");

    const prototypeNonEnum = { name: "x" };
    Object.defineProperty(prototypeNonEnum, "prototype", { value: { bad: 2 }, enumerable: false });
    const r3 = objSchema.safeParse(prototypeNonEnum);
    assert.equal(r3.ok, false);
    assert.equal(r3.issues[0].code, "forbidden_key");

    const nullProtoObj = Object.create(null);
    nullProtoObj.name = "safe";
    const r4 = objSchema.safeParse(nullProtoObj);
    assert.equal(r4.ok, true);
    assert.deepEqual(r4.data, { name: "safe" });
  });
});

describe("ipc_schemas security validators", () => {
  it("accepts only strictly 64-char lowercase hex SHA-256 digests", () => {
    assert.deepEqual(sha256HexSchema.safeParse(VALID_HEX), { ok: true, data: VALID_HEX });
    assert.equal(sha256HexSchema.safeParse(VALID_HEX.toUpperCase()).ok, false);
    assert.equal(sha256HexSchema.safeParse(VALID_HEX.slice(0, 63)).ok, false);
    assert.equal(sha256HexSchema.safeParse(`${VALID_HEX}a`).ok, false);
    assert.equal(sha256HexSchema.safeParse(`sha256:${VALID_HEX}`).ok, false);
    assert.equal(sha256HexSchema.safeParse(`${VALID_HEX.slice(0, 63)}g`).ok, false);
    assert.equal(sha256HexSchema.safeParse(` ${VALID_HEX}`).ok, false);
    assert.equal(sha256HexSchema.safeParse(`${VALID_HEX}\n`).ok, false);
    assert.equal(sha256HexSchema.safeParse(12345).ok, false);
  });

  it("accepts only strictly 6 ASCII digits for pin6Schema", () => {
    assert.deepEqual(pin6Schema.safeParse("004219"), { ok: true, data: "004219" });
    assert.equal(pin6Schema.safeParse("12345").ok, false);
    assert.equal(pin6Schema.safeParse("1234567").ok, false);
    assert.equal(pin6Schema.safeParse("12345a").ok, false);
    assert.equal(pin6Schema.safeParse(" 123456").ok, false);
    assert.equal(pin6Schema.safeParse("１２３４５６").ok, false);
    assert.equal(pin6Schema.safeParse(123456).ok, false);
  });

  it("validates generationSchema boundaries and rejects negative, float, NaN, Infinity", () => {
    assert.equal(generationSchema.safeParse(0).ok, true);
    assert.equal(generationSchema.safeParse(42).ok, true);
    assert.equal(generationSchema.safeParse(Number.MAX_SAFE_INTEGER).ok, true);
    assert.equal(generationSchema.safeParse(-1).ok, false);
    assert.equal(generationSchema.safeParse(1.5).ok, false);
    assert.equal(generationSchema.safeParse(Number.NaN).ok, false);
    assert.equal(generationSchema.safeParse(Number.POSITIVE_INFINITY).ok, false);
    assert.equal(generationSchema.safeParse(Number.MAX_SAFE_INTEGER + 1).ok, false);
  });

  it("enforces monotonic generation validation (idempotent default vs strict)", () => {
    assert.deepEqual(validateMonotonicGeneration(5, 5), { ok: true, data: 5 });
    assert.deepEqual(validateMonotonicGeneration(5, 6), { ok: true, data: 6 });

    const regressed = validateMonotonicGeneration(5, 4);
    assert.equal(regressed.ok, false);
    assert.equal(regressed.issues[0].code, "stale_generation");

    const strictSame = validateMonotonicGeneration(5, 5, { strict: true });
    assert.equal(strictSame.ok, false);
    assert.equal(strictSame.issues[0].code, "non_monotonic_generation");

    assert.deepEqual(validateMonotonicGeneration(5, 6, { strict: true }), { ok: true, data: 6 });
    assert.equal(validateMonotonicGeneration(5, -1).ok, false);
    assert.equal(validateMonotonicGeneration(5, 5.2).ok, false);
    assert.equal(validateMonotonicGeneration(Number.NaN, 1).ok, false);
    assert.equal(validateMonotonicGeneration(1, Number.POSITIVE_INFINITY).ok, false);
  });

  it("tracks accepted/dropped generations inside createGenerationGate without regression", () => {
    const gate = createGenerationGate(0);
    assert.equal(gate.current(), 0);
    assert.equal(gate.droppedCount(), 0);

    assert.equal(gate.accept(1, { strict: true }).ok, true);
    assert.equal(gate.current(), 1);

    assert.equal(gate.accept(1).ok, true);
    assert.equal(gate.accept(1, { strict: true }).ok, false);
    assert.equal(gate.droppedCount(), 1);

    assert.equal(gate.accept(3, { strict: true }).ok, true);
    assert.equal(gate.current(), 3);

    const lateOld = gate.accept(2);
    assert.equal(lateOld.ok, false);
    assert.equal(gate.current(), 3);
    assert.equal(gate.droppedCount(), 2);

    assert.throws(() => createGenerationGate(-1), SchemaValidationError);
  });

  it("blocks path traversal, absolute paths, backslashes, NUL/control chars, empty, and overlong paths", () => {
    assert.equal(safeRelPathSchema.safeParse("reports/a..b.pdf").ok, true);
    assert.equal(safeRelPathSchema.safeParse("folder/sub/file_01.bin").ok, true);

    const badPaths = [
      "",
      "../x",
      "a/../b",
      "..",
      ".",
      "a/./b",
      "/abs/path",
      "trailing/",
      "a//b",
      "a\\b",
      "C:\\Windows\\System32",
      "C:file.txt",
      "bad\0name.bin",
      "bad\nname.bin",
      "bad\x7fname.bin",
      "x".repeat(MAX_REL_PATH_LENGTH + 1),
    ];
    for (const bad of badPaths) {
      assert.equal(safeRelPathSchema.safeParse(bad).ok, false, `expected path rejected: ${JSON.stringify(bad)}`);
    }
  });

  it("aligns base enums for trust state, conn tier, material mode, and error codes", () => {
    for (const state of [
      "Untrusted",
      "Pending",
      "Trusted",
      "Revoked",
      "MismatchLocked",
      "StoreCorruptOrUnreadable",
    ]) {
      assert.equal(trustStateSchema.safeParse(state).ok, true);
    }
    assert.equal(trustStateSchema.safeParse("UnknownTrust").ok, false);

    for (const tier of [0, 1, 2, 3, 4]) {
      assert.equal(connTierSchema.safeParse(tier).ok, true);
    }
    assert.equal(connTierSchema.safeParse(5).ok, false);

    for (const mode of ["glass", "balanced", "solid"]) {
      assert.equal(materialModeSchema.safeParse(mode).ok, true);
    }
    assert.equal(materialModeSchema.safeParse("liquid").ok, false);

    for (const code of [
      "DiskPublishUnsupportedFs",
      "ChatRelayForbidden",
      "ChatRelayDisallowed",
      "TrustPinsCorrupted",
      "StoreCorruptOrUnreadable",
      "PinLocked60s",
      "UploadBusy429",
      "manifest_mismatch",
      "NoReachablePath",
    ]) {
      assert.equal(errorCodeSchema.safeParse(code).ok, true);
    }
    assert.equal(errorCodeSchema.safeParse("InventedErrorCode").ok, false);
  });
});

describe("ipc_schemas commands", () => {
  it("accepts all 14 IPC command variants with exact valid payloads", () => {
    const validCommands = [
      {
        cmd: "send_transfer",
        peerId: "lab-pc-04",
        generation: 1,
        items: [{ relPath: "docs/a.bin", sizeBytes: 1024, sha256Hex: VALID_HEX }],
      },
      { cmd: "accept_transfer", sessionId: "s-1", generation: 1, receiveDirLabel: "Inbox" },
      { cmd: "reject_transfer", sessionId: "s-1", generation: 1, reason: "busy" },
      { cmd: "cancel_transfer", sessionId: "s-1", generation: 1 },
      { cmd: "send_chat", peerId: "lab-pc-04", generation: 2, text: "hello" },
      { cmd: "set_connection_tier", peerId: "lab-pc-04", tier: 0, generation: 2 },
      { cmd: "set_material_mode", mode: "balanced" },
      {
        cmd: "verify_trust_pin",
        peerId: "lab-pc-04",
        fingerprintSha256: VALID_HEX,
        outOfBandConfirmed: true,
        action: "trust",
      },
      { cmd: "set_http_compat_mode", enabled: false, riskAccepted: false },
      {
        cmd: "set_http_compat_mode",
        enabled: true,
        riskAccepted: true,
        confirmPhrase: HTTP_COMPAT_CONFIRM_PHRASE,
      },
      { cmd: "select_receive_dir", dirToken: "dir-handle-1" },
      { cmd: "rotate_portal_pin", reason: "manual" },
      { cmd: "export_backup", targetPath: "backups/gridyard.json", excludeSecrets: true },
      { cmd: "set_portal_enabled", enabled: false, revokeExistingSessions: true },
      { cmd: "trigger_peer_probe", peerId: "lab-pc-04", maxPktPerSec: 32, timeoutMs: 3000 },
    ];

    for (const cmd of validCommands) {
      const res = validateIpcCommand(cmd);
      assert.equal(res.ok, true, `expected command accepted: ${JSON.stringify(cmd)}`);
    }
  });

  it("rejects unsafe command payloads (excludeSecrets=false, riskAccepted=false, outOfBandConfirmed=false)", () => {
    assert.equal(
      validateIpcCommand({
        cmd: "export_backup",
        targetPath: "backups/gridyard.json",
        excludeSecrets: false,
      }).ok,
      false,
    );

    assert.equal(
      validateIpcCommand({
        cmd: "set_http_compat_mode",
        enabled: true,
        riskAccepted: false,
        confirmPhrase: HTTP_COMPAT_CONFIRM_PHRASE,
      }).ok,
      false,
    );

    assert.equal(
      validateIpcCommand({
        cmd: "set_http_compat_mode",
        enabled: true,
        riskAccepted: true,
        confirmPhrase: "WRONG_PHRASE",
      }).ok,
      false,
    );

    assert.equal(
      validateIpcCommand({
        cmd: "verify_trust_pin",
        peerId: "lab-pc-04",
        fingerprintSha256: VALID_HEX,
        outOfBandConfirmed: false,
        action: "trust",
      }).ok,
      false,
    );

    assert.equal(
      validateIpcCommand({
        cmd: "send_chat",
        peerId: "lab-pc-04",
        generation: 1,
        text: "x".repeat(CHAT_DRAFT_MAX_LENGTH + 1),
      }).ok,
      false,
    );

    assert.equal(
      validateIpcCommand({
        cmd: "trigger_peer_probe",
        maxPktPerSec: 33,
      }).ok,
      false,
    );

    assert.equal(
      validateIpcCommand({
        cmd: "send_transfer",
        peerId: "lab-pc-04",
        generation: 1,
        items: [{ relPath: "../escape.bin", sizeBytes: 1 }],
      }).ok,
      false,
    );
  });

  it("rejects unknown commands and undeclared extra fields on commands", () => {
    assert.equal(validateIpcCommand({ cmd: "force_overwrite_file" }).ok, false);
    assert.equal(
      validateIpcCommand({
        cmd: "set_material_mode",
        mode: "solid",
        extra: true,
      }).ok,
      false,
    );
  });
});

describe("ipc_schemas events", () => {
  it("accepts all 8 IPC event variants including DiskPublishUnsupportedFs, DEC-016, and shutdown_phase", () => {
    const events = [
      {
        event: "transfer_snapshot",
        sessionId: "sess-1",
        generation: 3,
        state: "Syncing",
        tier: 0,
        items: [
          {
            id: "f1",
            relPath: "file_01.bin",
            progressRatio: 1,
            status: "saved",
            errorCode: null,
            forceOverwriteAllowed: false,
          },
        ],
        savedCount: 1,
        failedCount: 0,
        incompleteCount: 0,
        rollbackPerformed: false,
        allowForceOverwrite: false,
        lastError: null,
      },
      {
        event: "peer_updated",
        peerId: "lab-pc-04",
        displayName: "Lab PC 04",
        generation: 3,
        tier: 2,
        trustState: "Trusted",
        chatAllowed: false,
        lastSeenMs: 1_797_621_565_000,
      },
      {
        event: "chat_status",
        msgId: "m-1",
        peerId: "lab-pc-04",
        generation: 3,
        tier: 2,
        status: "blocked",
        blockedReason: "ChatRelayForbidden",
      },
      {
        event: "chat_status",
        msgId: "m-2",
        peerId: "lab-pc-04",
        generation: 3,
        tier: 3,
        status: "blocked",
        blockedReason: "ChatRelayDisallowed",
      },
      {
        event: "fs_publish_blocked",
        sessionId: "sess-1",
        generation: 4,
        errorCode: "DiskPublishUnsupportedFs",
        allowForceOverwrite: false,
        partCleaned: true,
        remainingPartFiles: 0,
        dirLabel: "mnt/fat32",
      },
      {
        event: "trust_changed",
        peerId: "lab-pc-04",
        generation: 4,
        state: "MismatchLocked",
        previousState: "Trusted",
        fingerprintSha256: ALT_HEX,
        errorCode: "TrustMismatch",
        requiresOutOfBandConfirm: true,
      },
      {
        event: "portal_state",
        generation: 4,
        enabled: true,
        protocol: "https",
        httpCompatEnabled: false,
        tlsCertSha256: VALID_HEX,
        activePinExpiresAtMs: 1_797_621_600_000,
        lockedUntilMs: null,
        failedPinAttempts: 2,
        activeSessions: 1,
      },
      {
        event: "shutdown_phase",
        generation: 5,
        phase: "storage_fifo_drain",
        elapsedMs: 3.26,
        drainedItems: 500,
        orphanTasks: 0,
      },
      {
        event: "error",
        generation: 5,
        code: "NoReachablePath",
        category: "manual_action",
        message: "No reachable path observed.",
        retryable: false,
      },
    ];

    let lastGen = 0;
    for (const ev of events) {
      const res = validateIpcEvent(ev, lastGen);
      assert.equal(res.ok, true, `expected event accepted: ${JSON.stringify(ev)}`);
      lastGen = res.data.generation;
    }

    const regressed = validateIpcEvent(events[0], 5);
    assert.equal(regressed.ok, false);
    assert.equal(regressed.issues[0].path, "generation.candidate");
  });

  it("enforces fail-closed invariants on IPC events", () => {
    assert.equal(
      validateIpcEvent({
        event: "peer_updated",
        peerId: "lab-pc-04",
        displayName: "Lab PC 04",
        generation: 1,
        tier: 2,
        trustState: "Trusted",
        chatAllowed: true,
        lastSeenMs: 1,
      }).ok,
      false,
    );

    assert.equal(
      validateIpcEvent({
        event: "chat_status",
        msgId: "m-1",
        peerId: "lab-pc-04",
        generation: 1,
        tier: 2,
        status: "sent",
      }).ok,
      false,
    );

    assert.equal(
      validateIpcEvent({
        event: "fs_publish_blocked",
        sessionId: "sess-1",
        generation: 1,
        errorCode: "DiskPublishUnsupportedFs",
        allowForceOverwrite: true,
        partCleaned: true,
        remainingPartFiles: 0,
        dirLabel: "mnt/usb",
      }).ok,
      false,
    );

    assert.equal(
      validateIpcEvent({
        event: "trust_changed",
        peerId: "lab-pc-04",
        generation: 1,
        state: "MismatchLocked",
        fingerprintSha256: ALT_HEX,
        requiresOutOfBandConfirm: false,
      }).ok,
      false,
    );

    assert.equal(
      validateIpcEvent({
        event: "portal_state",
        generation: 1,
        enabled: true,
        protocol: "http_compat",
        httpCompatEnabled: false,
        tlsCertSha256: VALID_HEX,
        activePinExpiresAtMs: null,
        lockedUntilMs: null,
        failedPinAttempts: 0,
        activeSessions: 0,
      }).ok,
      false,
    );
  });
});

describe("ipc_schemas web portal payloads", () => {
  it("validates portalPinRequestSchema", () => {
    assert.deepEqual(validatePortalPinRequest({ pin: "123456" }), {
      ok: true,
      data: { pin: "123456" },
    });
    assert.equal(validatePortalPinRequest({ pin: "12345" }).ok, false);
    assert.equal(validatePortalPinRequest({ pin: "123456", extra: 1 }).ok, false);
  });

  it("accepts 200/401/423 PIN responses and explicitly rejects 429", () => {
    assert.equal(
      validatePortalPinResponse({
        status: 200,
        ok: true,
        sessionActive: true,
        generation: 2,
        idleTimeoutSeconds: 900,
      }).ok,
      true,
    );

    assert.equal(
      validatePortalPinResponse({
        status: 401,
        ok: false,
        code: "PinInvalidOrWrong",
        remainingAttempts: 3,
        message: "PIN 不正确，还可以尝试 3 次",
      }).ok,
      true,
    );

    assert.equal(
      validatePortalPinResponse({
        status: 423,
        ok: false,
        code: "PinLocked60s",
        remainingAttempts: 0,
        lockedUntilMs: 1_797_621_625_000,
        retryAfterSeconds: 60,
        tokenRotated: true,
        message: "PIN 连续错误 5 次，已锁定 60 秒。",
      }).ok,
      true,
    );

    const r429 = validatePortalPinResponse({
      status: 429,
      ok: false,
      code: "PinLocked60s",
      remainingAttempts: 0,
      lockedUntilMs: 1_797_621_625_000,
      retryAfterSeconds: 60,
      tokenRotated: true,
      message: "Wrong status",
    });
    assert.equal(r429.ok, false);
    assert.equal(r429.issues[0].code, "pin_status_429_forbidden");
  });

  it("validates upload abort and upload status payloads", () => {
    assert.equal(
      validatePortalUploadAbort({
        ok: false,
        aborted: true,
        uploadId: "up-1",
        partCleaned: true,
        remainingPartFiles: 0,
        cleanupElapsedMs: 0.342,
      }).ok,
      true,
    );

    assert.equal(
      validatePortalUploadAbort({
        ok: false,
        aborted: true,
        uploadId: "up-1",
        partCleaned: true,
        remainingPartFiles: -1,
      }).ok,
      false,
    );

    assert.equal(
      validatePortalUploadAbort({
        ok: false,
        aborted: true,
        uploadId: "up-1",
        partCleaned: "yes",
        remainingPartFiles: 0,
      }).ok,
      false,
    );

    assert.equal(
      validatePortalUploadStatus({
        uploadId: "up-1",
        generation: 1,
        state: "receiving",
        bytesReceived: 512,
        contentLength: 1024,
      }).ok,
      true,
    );

    assert.equal(
      validatePortalUploadStatus({
        uploadId: "up-1",
        generation: 1,
        state: "receiving",
        bytesReceived: 2048,
        contentLength: 1024,
      }).ok,
      false,
    );
  });

  it("validates portal WS frames and enforces generation monotonicity", () => {
    assert.equal(
      validatePortalWsFrame({ kind: "ping", generation: 1, tsMs: 100 }, 1).ok,
      true,
    );
    assert.equal(
      validatePortalWsFrame({ kind: "pong", generation: 2, tsMs: 110 }, 1).ok,
      true,
    );
    assert.equal(
      validatePortalWsFrame({ kind: "text", generation: 2, msgId: "w-1", text: "ok", tsMs: 120 }, 2)
        .ok,
      true,
    );
    assert.equal(
      validatePortalWsFrame(
        {
          kind: "rejected",
          generation: 2,
          code: "ChatRelayForbidden",
          reason: "Direct path required",
          closeStream: false,
        },
        2,
      ).ok,
      true,
    );
    assert.equal(
      validatePortalWsFrame({ kind: "session_rotated", generation: 3, reason: "pin_lockout" }, 2)
        .ok,
      true,
    );
    assert.equal(
      validatePortalWsFrame({ kind: "ping", generation: 1, tsMs: 150 }, 3).ok,
      false,
    );
  });
});

describe("ipc_schemas backup manifest", () => {
  it("accepts a clean zero-secret backup manifest", () => {
    const valid = makeValidBackup();
    const res = validateBackupManifest(valid);
    assert.equal(res.ok, true);
    assert.equal(backupManifestSchema.safeParse(valid).ok, true);
  });

  it("rejects privateKey, identityKey, trust_pins, secret, pin, token, and undeclared keys", () => {
    const forbiddenFields = [
      "privateKey",
      "identityKey",
      "trust_pins",
      "secrets",
      "tlsPrivateKey",
      "sessionToken",
      "pin",
    ];
    for (const field of forbiddenFields) {
      const injected = { ...makeValidBackup(), [field]: "redacted-value" };
      const res = validateBackupManifest(injected);
      assert.equal(res.ok, false, `expected backup field rejected: ${field}`);
      assert.equal(res.issues[0].code, "forbidden_secret_field");
    }

    const nestedInjected = makeValidBackup();
    nestedInjected.appPreferences.private_key = "nope";
    const nestedRes = validateBackupManifest(nestedInjected);
    assert.equal(nestedRes.ok, false);
    assert.equal(nestedRes.issues[0].code, "forbidden_secret_field");

    const excludeFalse = { ...makeValidBackup(), excludeSecrets: false };
    assert.equal(validateBackupManifest(excludeFalse).ok, false);

    const badCount = { ...makeValidBackup(), recordCount: 99 };
    const countRes = validateBackupManifest(badCount);
    assert.equal(countRes.ok, false);
    assert.equal(countRes.issues[0].code, "record_count_mismatch");

    const extraKey = { ...makeValidBackup(), arbitraryBlob: "x" };
    assert.equal(validateBackupManifest(extraKey).ok, false);
  });
});

describe("ipc_schemas static hygiene", () => {
  it("contains zero any, ts-ignore/ts-expect-error, eval/Function, npm imports, or DOM globals", () => {
    const here = dirname(fileURLToPath(import.meta.url));
    const srcPath = resolve(here, "../src/components/ipc_schemas.ts");
    const source = readFileSync(srcPath, "utf8");

    assert.equal(/\bany\b/.test(source), false, "source must not use 'any'");
    assert.equal(/@ts-(ignore|expect-error)/.test(source), false, "source must not suppress TS errors");
    assert.equal(/\beval\s*\(/.test(source), false, "source must not use eval");
    assert.equal(/\bnew\s+Function\b|\bFunction\s*\(/.test(source), false, "source must not use Function");
    assert.equal(
      /\b(window|document|navigator|localStorage|sessionStorage|HTMLElement|performance)\b/.test(
        source,
      ),
      false,
      "source must not reference DOM globals",
    );
    assert.equal(
      /from\s+["'][^./]/.test(source),
      false,
      "source must not import external npm or node packages",
    );
    assert.match(source, /SPDX-License-Identifier:\s*MIT OR Apache-2\.0/);
    assert.match(source, /DRAFT — PENDING PHASE 0 EXIT GATE/);
  });
});
