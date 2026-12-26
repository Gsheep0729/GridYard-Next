// SPDX-License-Identifier: MIT OR Apache-2.0
// Bidirectional contract tests:
//   1. shared/schemas.ts (Zod v4) <-> crates/gridyard-core/tests/fixtures/core_dtos.v1.json
//   2. shared/error_catalog.ts <-> crates/gridyard-proto/tests/fixtures/error_codes.v1.json
//   3. shared/schemas_mini.ts (zod/mini) portal wire contract & retired ipc_schemas.ts replacements (25+ cases)

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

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
  return import(pathToFileURL(outfile).href);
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

describe("T-028 v1.5 directory and coordination parity", () => {
  const vectors = JSON.parse(
    readFileSync(resolve(repoRoot, "crates/gridyard-core/tests/fixtures/core_dtos.v1_5_t028.json"), "utf8"),
  );
  const cmd = schemas.coreCommandSchema;
  const ev = schemas.coreEventSchema;
  const enabled = { type: "configure_coord_server", enabled: true, partition: "lab-1", addr: "127.0.0.1:35201" };

  it("round-trips the incremental fixtures and rejects each negative vector", () => {
    assert.equal(vectors.schema, "gridyard.core_dto.v1_5_t028");
    assert.equal(vectors.u64Encoding, "decimal-string");
    assert.ok(vectors.commands.length >= 3 && vectors.events.length >= 6 && vectors.invalid.length >= 9);
    for (const { name, json } of vectors.commands) assert.deepEqual(cmd.parse(json), json, name);
    for (const { name, json } of vectors.events) assert.deepEqual(ev.parse(json), json, name);
    for (const { name, json, kind } of vectors.invalid) {
      assert.equal((kind === "command" ? cmd : ev).safeParse(json).success, false, name);
    }
  });

  it("checks private socket literals, partition characters, UTF-8 byte limits and closed status fields", () => {
    for (const addr of ["192.168.1.5:80", "[::1]:65535", "[fd00::1]:1", "[fe80::5]:99", "[::ffff:10.0.0.1]:66"]) {
      assert.ok(cmd.safeParse({ ...enabled, addr, auth_token: "测试".repeat(42) }).success);
    }
    for (const addr of ["host.invalid:443", "192.0.2.1:80", "100.64.1.1:1", "127.0.0.1:65536", "[fe80::5%1]:99",
      "[::ffff:192.0.2.1]:660", "::1:400", "[2001:db8::1]:80", "0.0.0.0:44", "127.0.0.1:0", "127.1:1"]) {
      for (const on of [true, false]) assert.equal(cmd.safeParse({ ...enabled, addr, enabled: on }).success, false, addr);
    }
    for (const auth_token of ["", "测".repeat(86), null, 123]) {
      assert.equal(cmd.safeParse({ ...enabled, auth_token }).success, false);
    }
    for (const partition of ["bad:name", "bad/name", "bad name", "中文", "a".repeat(65)]) {
      assert.equal(cmd.safeParse({ ...enabled, partition }).success, false);
    }
    const candidate = vectors.events.find(({ json }) => json.source === "directory").json;
    for (const address of ["192.0.2.1", "example.invalid", "::ffff:192.0.2.1", "0.0.0.0"]) {
      assert.equal(ev.safeParse({ ...candidate, address }).success, false);
    }
    const connected = { ...enabled, type: "coord_server_status_changed", state: "connected", error: null };
    for (const patch of [{ auth_token: "" }, { enabled: false }, { error: "unavailable" },
      { state: "error", error: "raw debug message" }, { state: "error", error: null }]) {
      assert.equal(ev.safeParse({ ...connected, ...patch }).success, false);
    }
  });

  it("accepts legacy snapshots or all three settings, never an addressable token or a partial edit", () => {
    const wave2 = JSON.parse(readFileSync(resolve(repoRoot, "crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave2.json"), "utf8"));
    const old = wave2.events.find(({ json }) => json.type === "preferences_snapshot").json;
    const three = { coord_server_enabled: true, coord_server_addr: enabled.addr, coord_partition: enabled.partition };
    const current = { ...old, values: { ...old.values, ...three } };
    assert.equal(schemas.PREFERENCE_KEYS.length, 17);
    assert.deepEqual(ev.parse(old), old);
    assert.deepEqual(ev.parse(current), current);
    for (const [key, value] of Object.entries({ ...three, auth_token: "" })) {
      assert.equal(cmd.safeParse({ type: "set_preference", key, value }).success, false);
      assert.equal(ev.safeParse({ type: "preference_updated", key, value }).success, false);
      assert.equal(ev.safeParse({ ...old, values: { ...old.values, [key]: value } }).success, false);
    }
  });
});

describe("T-027 v1.4 cross-language parity and desktop-only item locators", () => {
  const vectors = JSON.parse(
    readFileSync(resolve(repoRoot, "crates/gridyard-core/tests/fixtures/core_dtos.v1_4_t027.json"), "utf8"),
  );
  const command = schemas.coreCommandSchema;
  const event = schemas.coreEventSchema;

  it("round-trips new vectors and matches the complete Rust tag registry", () => {
    assert.equal(vectors.schema, "gridyard.core_dto.v1_4_t027");
    assert.equal(vectors.u64Encoding, "decimal-string");
    const rust = readFileSync(resolve(repoRoot, "crates/gridyard-core/src/dto.rs"), "utf8");
    const registries = [...rust.matchAll(/pub const TAGS:[^=]+=\s*&\[([^\]]*)\]/g)];
    assert.equal(registries.length, 2);
    for (const [i, schema, size, examples] of [[0, command, 38, vectors.commands], [1, event, 47, vectors.events]]) {
      const tags = schema.options.map((s) => s.shape.type.value).sort();
      assert.equal(tags.length, size);
      assert.deepEqual(tags, [...registries[i][1].matchAll(/"([a-z_]+)"/g)].map((x) => x[1]).sort());
      assert.ok(examples.length >= 4);
      for (const vec of examples) assert.deepEqual(schema.parse(vec.json), vec.json, vec.name);
    }
    assert.ok(vectors.invalid.length >= 10);
    for (const vec of vectors.invalid) {
      const schema = vec.kind === "command" ? command : event;
      assert.equal(schema.safeParse(vec.json).success, false, vec.name);
    }
  });

  it("rejects stale shapes, ambiguous recipients, unknown codes and inconsistent results", () => {
    const peer_id = "a".repeat(64);
    const batch_id = "1".repeat(32);
    for (const session_id of [undefined, null, 1, "0", "01", "+1", "18446744073709551616"]) {
      assert.equal(event.safeParse({ type: "relay_chat_policy_changed", peer_id, session_id, state: "allowed" }).success, false);
      assert.equal(command.safeParse({ type: "set_relay_chat_policy", peer_id, session_id, allow: true }).success, false);
    }
    const target = { peer_id, addresses: [], tcp_port: 35200 };
    assert.ok(command.safeParse({ type: "send_chat", target, body: "你好" }).success);
    for (const type of ["probe", "start_pairing"]) assert.equal(command.safeParse({ type, target }).success, false);
    const start = { type: "broadcast_files", targets: [target], batch_id, sources: ["/tmp/讲义.pdf"] };
    const tooMany = Array.from({ length: 11 }, (_, i) => ({ ...target, peer_id: String(i).padStart(64, "0") }));
    for (const patch of [{ targets: [target, target] }, { targets: tooMany }, { batch_id: null }, { batch_id: "" }]) {
      assert.equal(command.safeParse({ ...start, ...patch }).success, false);
    }
    const row = { peer_id, started: false, code: "TrustRequired", session_id: null };
    const report = { type: "broadcast_start_report", batch_id, results: [row] };
    for (const results of [[], [row, row], [{ ...row, session_id: undefined }], [{ ...row, code: null }],
      [{ ...row, started: true, code: null, session_id: "0".repeat(32) }], [{ ...row, path: "/tmp/item" }]]) {
      assert.equal(event.safeParse({ ...report, results }).success, false);
    }
    for (const { code } of errorCodesFx.codes) {
      assert.ok(event.safeParse({ ...report, results: [{ ...row, code }] }).success, code);
    }
  });

  it("accepts only record keys and one verified path returned by the host", () => {
    const locator = { session_id: "a".repeat(32), item_index: 0xffff_ffff };
    for (const schema of [schemas.resolveSavedItemForForwardArgsSchema, schemas.copySavedItemPathArgsSchema]) {
      assert.deepEqual(schema.parse(locator), locator);
      for (const patch of [{ path: "/tmp/fake" }, { finalPath: "/tmp/fake" }, { session_id: "Q".repeat(32) },
        { item_index: -1 }, { item_index: 3.1 }, { item_index: "1" }, { item_index: 0x1_0000_0000 }]) {
        assert.equal(schema.safeParse({ ...locator, ...patch }).success, false);
      }
    }
    for (const path of ["/tmp/测试.pdf", "C:\\接收\\讲义.pdf", "\\\\?\\C:\\资料\\长文件名",
      "\\\\machine\\share\\资料.pdf", "\\\\?\\UNC\\server\\share\\file"]) {
      assert.equal(schemas.savedItemPathSchema.parse(path), path);
      assert.ok(command.safeParse({ type: "send_files", sources: [path], target: {
        peer_id: "b".repeat(64), tcp_port: 35200, addresses: ["192.168.0.2"],
      } }).success);
    }
    for (const bad of [null, ["/file"], { path: "/file" }, "file", "/", "/tmp/../bad", "C:\\bad\0path",
      "//?/GLOBALROOT/device", "C:\\file:other", "C:\\bad*path", "\\\\?\\C:/path", "/tmp/./file",
      "\\\\?\\GLOBALROOT\\bad", "\\\\?\\UNC\\server\\share\\..\\x", "\\\\.\\device\\test", "\\\\server\\share"]) {
      assert.equal(schemas.savedItemPathSchema.safeParse(bad).success, false);
    }
  });
});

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

describe("core_dtos.v1_2_ext.json <-> Zod v4 DEC-023 parity", () => {
  const extPath = resolve(repoRoot, "crates/gridyard-core/tests/fixtures/core_dtos.v1_2_ext.json");
  const hex32 = "c".repeat(32);
  const hex64A = "a".repeat(64);
  const hex64B = "b".repeat(64);

  it("validates DEC-023 v1.2 command and event schemas directly", () => {
    const target = { peer_id: hex64A, addresses: ["192.168.1.10"], tcp_port: 35200 };
    assert.equal(
      schemas.coreCommandSchema.safeParse({
        type: "send_chat",
        target,
        body: "hi",
        correlation_id: "cid_1-abc",
      }).success,
      true,
    );
    assert.equal(
      schemas.coreCommandSchema.safeParse({
        type: "send_chat",
        target,
        body: "hi",
        correlation_id: "bad space!",
      }).success,
      false,
    );
    assert.equal(
      schemas.coreCommandSchema.safeParse({
        type: "send_chat",
        target,
        body: "hi",
        correlation_id: "x".repeat(129),
      }).success,
      false,
    );

    assert.equal(
      schemas.coreEventSchema.safeParse({
        type: "transfer_started",
        session_id: hex32,
        peer_id: hex64A,
        device_name: "Peer-A",
        root_name: "report.pdf",
        is_directory: false,
        total_files: 1,
        total_bytes: "1024",
        files: [{ index: 0, rel_path: "report.pdf", size: "1024", chunk_size: 262144 }],
        transfer_generation: "1",
      }).success,
      true,
    );
    assert.equal(
      schemas.coreEventSchema.safeParse({
        type: "chat_sent",
        msg_id: "srv-1",
        peer_id: hex64A,
        correlation_id: "cid-1",
      }).success,
      true,
    );
    assert.equal(
      schemas.coreEventSchema.safeParse({
        type: "peer_connection_changed",
        peer_id: hex64A,
        path_tier: null,
        connected: false,
      }).success,
      true,
    );
    assert.equal(
      schemas.coreEventSchema.safeParse({
        type: "peer_connection_changed",
        peer_id: hex64A,
        path_tier: "Tier2PeerRelay",
        connected: true,
      }).success,
      true,
    );
    assert.equal(
      schemas.coreEventSchema.safeParse({
        type: "trust_mismatch_detected",
        peer_id: hex64A,
        pinned_fingerprint: hex64A,
        received_fingerprint: hex64B,
        persist_failed: false,
      }).success,
      true,
    );
    assert.equal(
      schemas.coreEventSchema.safeParse({
        type: "trust_mismatch_detected",
        peer_id: hex64A,
        pinned_fingerprint: "BAD",
        received_fingerprint: hex64B,
        persist_failed: false,
      }).success,
      false,
    );
  });

  it("accepts every valid command/event vector and rejects every invalid vector from core_dtos.v1_2_ext.json", () => {
    assert.ok(
      existsSync(extPath),
      `missing DEC-023 fixture ${extPath} (awaiting gridyard-core generation)`,
    );
    const ext = JSON.parse(readFileSync(extPath, "utf8"));
    assert.ok(Array.isArray(ext.commands) && ext.commands.length >= 1);
    assert.ok(Array.isArray(ext.events) && ext.events.length >= 3);
    assert.ok(Array.isArray(ext.invalid) && ext.invalid.length >= 1);

    for (const vec of ext.commands) {
      const parsed = schemas.coreCommandSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `v1.2 command vector "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
    for (const vec of ext.events) {
      const parsed = schemas.coreEventSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `v1.2 event vector "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
    for (const vec of ext.invalid) {
      const schema = vec.kind === "command" ? schemas.coreCommandSchema : schemas.coreEventSchema;
      const parsed = schema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        false,
        `v1.2 invalid vector "${vec.name}" (${vec.stage}) must be rejected`,
      );
    }
  });
});

describe("core_dtos.v1_3_wave1.json <-> Zod v4 Wave 1 parity", () => {
  const wave1Path = resolve(
    repoRoot,
    "crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave1.json",
  );

  it("accepts every valid command/event vector and rejects every invalid vector from core_dtos.v1_3_wave1.json", () => {
    assert.ok(existsSync(wave1Path), `missing Wave 1 fixture ${wave1Path}`);
    const wave1 = JSON.parse(readFileSync(wave1Path, "utf8"));
    assert.equal(wave1.schema, "gridyard.core_dto.v1_3_wave1");
    assert.ok(Array.isArray(wave1.commands) && wave1.commands.length >= 4);
    assert.ok(Array.isArray(wave1.events) && wave1.events.length >= 8);
    assert.ok(Array.isArray(wave1.invalid) && wave1.invalid.length >= 8);

    for (const vec of wave1.commands) {
      const parsed = schemas.coreCommandSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `v1.3 command vector "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
    for (const vec of wave1.events) {
      const parsed = schemas.coreEventSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `v1.3 event vector "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
    for (const vec of wave1.invalid) {
      const schema = vec.kind === "command" ? schemas.coreCommandSchema : schemas.coreEventSchema;
      const parsed = schema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        false,
        `v1.3 invalid vector "${vec.name}" (${vec.stage}) must be rejected`,
      );
    }
  });

  it("validates hostEnvSchema lan_candidates four-tier extension", () => {
    const base = {
      platform: "linux",
      dmabuf_disabled: true,
      default_material: "solid",
      tray_available: true,
      receive_dir: "/tmp/recv",
      compat_publish_mode: false,
      device_name: "LAB",
      app_version: "0.1.0",
    };
    assert.equal(schemas.hostEnvSchema.safeParse(base).success, true);
    assert.equal(
      schemas.hostEnvSchema.safeParse({
        ...base,
        lan_candidates: [
          { address: "192.168.10.8", interface_name: "wlp2s0", kind: "recommended" },
          { address: "10.0.0.5", interface_name: "enp3s0", kind: "secondary" },
          { address: "172.17.0.1", interface_name: "docker0", kind: "virtual" },
          { address: "fe80::abcd", interface_name: "wlp2s0", kind: "link_local" },
        ],
      }).success,
      true,
    );
    assert.equal(
      schemas.hostEnvSchema.safeParse({
        ...base,
        lan_candidates: [{ address: "192.168.10.8", interface_name: "eth0", kind: "unknown_kind" }],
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

describe("core_dtos.v1_3_wave2.json & host_ipc.v1_3_wave2.json <-> Zod v4 parity", () => {
  const wave2 = JSON.parse(
    readFileSync(
      resolve(repoRoot, "crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave2.json"),
      "utf8",
    ),
  );
  const hostIpc = JSON.parse(
    readFileSync(
      resolve(repoRoot, "crates/gridyard-core/tests/fixtures/host_ipc.v1_3_wave2.json"),
      "utf8",
    ),
  );

  it("accepts every valid Wave 2 command vector", () => {
    assert.equal(wave2.schema, "gridyard.core_dto.v1_3_wave2");
    for (const vec of wave2.commands) {
      const parsed = schemas.coreCommandSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `wave2 command "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
  });

  it("accepts every valid Wave 2 event vector", () => {
    for (const vec of wave2.events) {
      const parsed = schemas.coreEventSchema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        true,
        `wave2 event "${vec.name}" rejected: ${parsed.success ? "" : JSON.stringify(parsed.error.issues)}`,
      );
    }
  });

  it("rejects every invalid Wave 2 vector", () => {
    for (const vec of wave2.invalid) {
      const schema = vec.kind === "command" ? schemas.coreCommandSchema : schemas.coreEventSchema;
      const parsed = schema.safeParse(vec.json);
      assert.equal(
        parsed.success,
        false,
        `wave2 invalid vector "${vec.name}" (${vec.stage}) must be rejected`,
      );
    }
  });

  it("validates host_ipc.v1_3_wave2.json reveal_saved_item args and HostCommandError 6-code map", () => {
    assert.equal(hostIpc.schema, "gridyard.host_ipc.v1_3_wave2");
    for (const vec of hostIpc.reveal_saved_item_valid) {
      assert.equal(
        schemas.revealSavedItemArgsSchema.safeParse(vec.args).success,
        true,
        `host ipc valid "${vec.name}" rejected`,
      );
    }
    for (const vec of hostIpc.reveal_saved_item_invalid) {
      assert.equal(
        schemas.revealSavedItemArgsSchema.safeParse(vec.args).success,
        false,
        `host ipc invalid "${vec.name}" must be rejected`,
      );
    }
    for (const err of hostIpc.host_command_errors_valid) {
      assert.equal(
        schemas.hostCommandErrorSchema.safeParse(err).success,
        true,
        `host error valid "${err.code}" rejected`,
      );
    }
    for (const err of hostIpc.host_command_errors_invalid) {
      assert.equal(
        schemas.hostCommandErrorSchema.safeParse(err).success,
        false,
        `host error invalid "${JSON.stringify(err)}" must be rejected`,
      );
    }
    assert.equal(
      schemas.hostEnvSchema.safeParse({
        platform: "linux",
        dmabuf_disabled: true,
        default_material: "solid",
        tray_available: false,
        receive_dir: "/tmp/recv",
        compat_publish_mode: false,
        device_name: "DEV",
        app_version: "0.1.0",
        portal_disabled_by_env: true,
        portal_port_override: 9443,
      }).success,
      true,
    );
  });
});
