// SPDX-License-Identifier: MIT OR Apache-2.0
// Bidirectional contract tests:
//   1. shared/schemas.ts (Zod v4) <-> crates/gridyard-core/tests/fixtures/core_dtos.v1.json
//   2. shared/error_catalog.ts <-> crates/gridyard-proto/tests/fixtures/error_codes.v1.json
//   3. shared/schemas_mini.ts (zod/mini) portal wire contract & retired ipc_schemas.ts replacements (25+ cases)

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const repoRoot = resolve(webUiRoot, "../..");

import { build } from "esbuild";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";

const tempDir = mkdtempSync(resolve(tmpdir(), "gy-webui-tests-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

async function loadTsModule(relPath, outName) {
  const outfile = resolve(tempDir, `${outName}.mjs`);
  await build({
    entryPoints: [resolve(webUiRoot, relPath)],
    bundle: true,
    format: "esm",
    platform: "node",
    target: ["node22"],
    outfile,
    logLevel: "silent",
  });
  return import(outfile);
}

const schemas = await loadTsModule("shared/schemas.ts", "schemas");
const mini = await loadTsModule("shared/schemas_mini.ts", "schemas_mini");
const catalog = await loadTsModule("shared/error_catalog.ts", "error_catalog");
const format = await loadTsModule("shared/format.ts", "format");
const tokens = await loadTsModule("shared/tokens.ts", "tokens");

const coreDtos = JSON.parse(
  readFileSync(resolve(repoRoot, "crates/gridyard-core/tests/fixtures/core_dtos.v1.json"), "utf8"),
);
const errorCodesFx = JSON.parse(
  readFileSync(resolve(repoRoot, "crates/gridyard-proto/tests/fixtures/error_codes.v1.json"), "utf8"),
);

describe("core_dtos.v1.json <-> Zod v4 bidirectional parity", () => {
  it("accepts every valid command vector from core_dtos.v1.json", () => {
    assert.ok(coreDtos.commands.length >= 20);
    for (const vec of coreDtos.commands) {
      const parsed = schemas.coreCommandSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `command vector "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
  });

  it("accepts every valid event vector from core_dtos.v1.json", () => {
    assert.ok(coreDtos.events.length >= 29);
    for (const vec of coreDtos.events) {
      const parsed = schemas.coreEventSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `event vector "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
  });

  it("rejects every invalid vector from core_dtos.v1.json (both serde & validate stages)", () => {
    assert.ok(coreDtos.invalid.length >= 8);
    for (const vec of coreDtos.invalid) {
      const schema = vec.kind === "command" ? schemas.coreCommandSchema : schemas.coreEventSchema;
      const parsed = schema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        false,
        `invalid vector "${vec.name}" (${vec.stage}) must be rejected`,
      );
    }
  });

  it("enforces u64 decimal string bounds (rejects numbers, negatives, leading zeros, > u64::MAX)", () => {
    assert.equal(schemas.u64DecimalSchema.safeParse("0").success, true);
    assert.equal(schemas.u64DecimalSchema.safeParse("18446744073709551615").success, true);
    assert.equal(schemas.u64DecimalSchema.safeParse("18446744073709551616").success, false);
    assert.equal(schemas.u64DecimalSchema.safeParse("01").success, false);
    assert.equal(schemas.u64DecimalSchema.safeParse("-1").success, false);
    assert.equal(schemas.u64DecimalSchema.safeParse(42).success, false);
    assert.equal(schemas.u64DecimalSchema.safeParse("1.5").success, false);
    assert.equal(schemas.u64DecimalSchema.safeParse("").success, false);
  });

  it("rejects DNS hostnames, traversal paths, unknown fields, and bad portal ports", () => {
    assert.equal(schemas.ipLiteralSchema.safeParse("192.168.1.10").success, true);
    assert.equal(schemas.ipLiteralSchema.safeParse("fd00::1").success, true);
    assert.equal(schemas.ipLiteralSchema.safeParse("lab.local").success, false);
    assert.equal(schemas.ipLiteralSchema.safeParse("999.1.1.1").success, false);
    assert.equal(schemas.ipPortLiteralSchema.safeParse("[::1]:35200").success, true);
    assert.equal(schemas.ipPortLiteralSchema.safeParse("127.0.0.1:443").success, true);
    assert.equal(schemas.ipPortLiteralSchema.safeParse("example.com:443").success, false);
    assert.equal(schemas.safeAbsolutePathSchema.safeParse("/srv/share/a.bin").success, true);
    assert.equal(schemas.safeAbsolutePathSchema.safeParse("/srv/../etc/passwd").success, false);
    assert.equal(schemas.safeAbsolutePathSchema.safeParse("relative/path").success, false);
    assert.equal(schemas.safeAbsolutePathSchema.safeParse("/bad\0name").success, false);
    assert.equal(schemas.portalPortSchema.safeParse(8443).success, true);
    assert.equal(schemas.portalPortSchema.safeParse(80).success, false);
    assert.equal(schemas.portalPortSchema.safeParse(70000).success, false);
  });

  it("enforces monotonic generation gate across stale/zero/duplicate generations", () => {
    const gate = schemas.createGenerationGate();
    assert.equal(gate.accept("s1", 0n), false);
    assert.equal(gate.accept("s1", -1n), false);
    assert.equal(gate.accept("s1", 1n), true);
    assert.equal(gate.accept("s1", 1n), false);
    assert.equal(gate.accept("s1", 2n), true);
    assert.equal(gate.accept("s1", 1n), false);
    assert.equal(gate.accept("s2", 1n), true);
    gate.reset("s1");
    assert.equal(gate.accept("s1", 1n), true);
  });

  it("validates HTTP compat confirmation phrase strictly", () => {
    assert.equal(
      schemas.webPortalActionSchema.safeParse({
        enable_compat_http: { confirmation: schemas.HTTP_COMPAT_CONFIRM_PHRASE },
      }).success,
      true,
    );
    assert.equal(
      schemas.webPortalActionSchema.safeParse({
        enable_compat_http: { confirmation: "yes" },
      }).success,
      false,
    );
  });

  it("validates backup manifest closed keys and forbids secrets", () => {
    const ok = {
      schema_version: 1,
      exported_at_ms: "1766200000000",
      exclude_secrets: true,
      requires_repairing_on_import: true,
      preferences: { device_name: "LAB", material_mode: "solid" },
      session_count: "3",
      chat_count: "5",
    };
    assert.equal(schemas.backupManifestSchema.safeParse(ok).success, true);
    assert.equal(
      schemas.backupManifestSchema.safeParse({ ...ok, exclude_secrets: false }).success,
      false,
    );
    assert.equal(
      schemas.backupManifestSchema.safeParse({ ...ok, private_key: "leak" }).success,
      false,
    );
    assert.equal(
      schemas.backupManifestSchema.safeParse({
        ...ok,
        preferences: { trust_pins: {} },
      }).success,
      false,
    );
  });
});

describe("error_codes.v1.json <-> error_catalog.ts bidirectional parity", () => {
  it("contains exactly the 53 canonical frozen codes with matching layer/visibility/handling", () => {
    const fxCodes = errorCodesFx.codes.map((c) => c.code);
    const catCodes = catalog.listErrorCatalogCodes();
    assert.equal(fxCodes.length, 53);
    assert.equal(catCodes.length, 53);
    assert.deepEqual([...catCodes].sort(), [...fxCodes].sort());

    for (const fx of errorCodesFx.codes) {
      const entry = catalog.getErrorCatalogEntry(fx.code);
      assert.ok(entry, `missing catalog entry for ${fx.code}`);
      assert.equal(entry.category, fx.layer, `${fx.code} layer mismatch`);
      assert.equal(entry.userVisible, fx.userVisible, `${fx.code} userVisible mismatch`);
      assert.equal(entry.retryability, fx.retryability, `${fx.code} retryability mismatch`);
      assert.equal(entry.safeAction, fx.safeAction, `${fx.code} safeAction mismatch`);
      assert.equal(entry.handling, fx.handling, `${fx.code} handling mismatch`);
      for (const alias of fx.aliases) {
        const res = catalog.resolveErrorAlias(alias);
        assert.ok(res, `missing alias "${alias}" for ${fx.code}`);
        assert.equal(res.code, fx.code, `alias "${alias}" must resolve to ${fx.code}`);
      }
    }
  });

  it("excludes testOnlyCodes from production catalog and blocks prototype keys", () => {
    assert.equal(catalog.getErrorCatalogEntry("NonLoopbackForbidden"), undefined);
    assert.ok(catalog.TEST_ONLY_ERROR_CODES.includes("NonLoopbackForbidden"));
    assert.equal(catalog.getErrorCatalogEntry("__proto__"), undefined);
    assert.equal(catalog.getErrorCatalogEntry("constructor"), undefined);
    assert.equal(catalog.getErrorCatalogEntry("toString"), undefined);
    assert.equal(catalog.getErrorCatalogEntry("A".repeat(200)), undefined);
  });
});

describe("Portal wire schemas (zod v4 & zod/mini)", () => {
  const hex64 = "a".repeat(64);
  const hex16 = "b".repeat(16);

  it("accepts exact gridyard-web-portal HTTP/WS payloads and rejects draft camelCase/numbers", () => {
    const pinOk = {
      token: hex64,
      verified: false,
      session_idle_timeout_ms: "900000",
      session_absolute_timeout_ms: "43200000",
    };
    assert.equal(schemas.portalPinOkSchema.safeParse(pinOk).success, true);
    assert.equal(mini.portalPinSuccessSchema.safeParse(pinOk).success, true);
    assert.equal(
      mini.portalPinSuccessSchema.safeParse({ ...pinOk, session_idle_timeout_ms: 900000 }).success,
      false,
    );

    const uploadOk = { bytes: "4096", sha256: hex64, file: "demo (1).pdf" };
    assert.equal(schemas.portalUploadOkSchema.safeParse(uploadOk).success, true);
    assert.equal(mini.portalUploadSuccessSchema.safeParse(uploadOk).success, true);

    const wsSamples = [
      {
        type: "session",
        verified: true,
        session_idle_timeout_ms: "900000",
        session_absolute_timeout_ms: "43200000",
      },
      { type: "certificate_changed", fingerprint: hex64 },
      { type: "pin_locked", locked_until_ms: "1766200060000" },
      { type: "pin_unlocked" },
      { type: "compat_enabled", port: "8080", expires_at_ms: "1766200600000" },
      { type: "compat_disabled" },
      { type: "upload_progress", bytes: "1024", total: "4096" },
      { type: "upload_completed", file: "a.bin", bytes: "4096", sha256: hex64 },
    ];
    for (const msg of wsSamples) {
      assert.equal(schemas.portalWsEventSchema.safeParse(msg).success, true, msg.type);
      assert.equal(mini.portalMiniWsEventSchema.safeParse(msg).success, true, `mini:${msg.type}`);
    }
    assert.equal(
      mini.portalMiniWsEventSchema.safeParse({ type: "upload_aborted" }).success,
      false,
    );
    assert.equal(
      mini.portalMiniWsEventSchema.safeParse({
        type: "pin_locked",
        locked_until_ms: "18446744073709551615",
      }).success,
      true,
    );
    assert.equal(
      mini.portalMiniWsEventSchema.safeParse({
        type: "pin_locked",
        locked_until_ms: "18446744073709551616",
      }).success,
      false,
    );
    assert.equal(
      mini.portalBootSchema.safeParse({
        mode: "https",
        fingerprint: hex64,
        first16: hex16,
        last16: hex16,
        httpsUrls: ["https://192.168.1.10:8443"],
        idleTimeoutMs: "900000",
      }).success,
      true,
    );
    assert.equal(
      schemas.coreCommandSchema.safeParse({ type: "set_compat_publish_mode", enabled: true }).success,
      true,
    );
    assert.equal(
      schemas.coreCommandSchema.safeParse({ type: "set_compat_publish_mode", enabled: "yes" }).success,
      false,
    );
    assert.equal(
      schemas.coreCommandSchema.safeParse({ type: "export_backup_summary" }).success,
      true,
    );
    assert.equal(
      schemas.coreCommandSchema.safeParse({ type: "export_backup_summary", extra: 1 }).success,
      false,
    );
    assert.equal(
      mini.portalUploadSuccessSchema.safeParse({
        bytes: "4096",
        sha256: hex64,
        file: "demo.pdf",
        compat_publish: true,
        non_atomic_warning: "非原子可见",
      }).success,
      true,
    );
    assert.equal(
      mini.portalPinInputSchema.safeParse("123456").success,
      true,
    );
    assert.equal(mini.portalPinInputSchema.safeParse("12345").success, false);
  });

  it("validates format helpers and token re-export parity", () => {
    assert.equal(format.formatBytes("0"), "0 B");
    assert.equal(format.formatBytes("1024"), "1.00 KiB");
    assert.equal(format.formatCountdownMs(60_000), "1:00");
    assert.equal(format.formatCountdownMs(9_100), "10s");
    const mat = format.formatFingerprintMatrix("0".repeat(64));
    assert.equal(mat.length, 4);
    assert.equal(mat[0]?.[0]?.highlight, "first16");
    assert.equal(mat[1]?.[0]?.highlight, "middle");
    assert.equal(mat[3]?.[3]?.highlight, "last16");
    assert.equal(format.encodeUploadFileName("a b.txt"), "a%20b.txt");
    assert.equal(tokens.MOTION_DURATIONS_MS.countdown, 60_000);
    assert.equal(tokens.TOKEN_SCHEMA_VERSION, "1.0.0");
  });
});
