// SPDX-License-Identifier: MIT OR Apache-2.0
// Unit tests for desktop/settings/quota_format.ts MiB/GiB conversion and bounds.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const tempDir = mkdtempSync(resolve(tmpdir(), "gy-quota-test-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

const outfile = resolve(tempDir, "quota_format.mjs");
await build({
  entryPoints: [resolve(webUiRoot, "desktop/settings/quota_format.ts")],
  bundle: true,
  format: "esm",
  platform: "node",
  target: ["node22"],
  outfile,
  logLevel: "silent",
});
const q = await import(pathToFileURL(outfile).href);

describe("resume_quota_bytes MiB/GiB conversion", () => {
  it("formats exact GiB, MiB, and 0 values losslessly", () => {
    assert.deepEqual(q.bytesToQuotaInput("10737418240"), { amount: "10", unit: "GiB", exact: true });
    assert.deepEqual(q.bytesToQuotaInput("536870912"), { amount: "512", unit: "MiB", exact: true });
    assert.deepEqual(q.bytesToQuotaInput("0"), { amount: "0", unit: "GiB", exact: true });
  });

  it("rounds unaligned byte values to nearest MiB (minimum 1 for positive values)", () => {
    assert.deepEqual(q.bytesToQuotaInput("1024"), { amount: "1", unit: "MiB", exact: false });
    assert.deepEqual(q.bytesToQuotaInput("1600000"), { amount: "2", unit: "MiB", exact: false });
    assert.equal(q.isQuotaInputUnaligned("10737418240"), false);
    assert.equal(q.isQuotaInputUnaligned("536870912"), false);
    assert.equal(q.isQuotaInputUnaligned("0"), false);
    assert.equal(q.isQuotaInputUnaligned("1600000"), true);
    assert.equal(q.isQuotaInputUnaligned("1024"), true);
    assert.equal(q.QUOTA_UNALIGNED_HINT, "原值非整倍数，保存后将按当前单位取整");
  });

  it("converts valid integer inputs back to exact decimal byte strings", () => {
    assert.deepEqual(q.quotaInputToBytes("10", "GiB"), { ok: true, bytes: "10737418240" });
    assert.deepEqual(q.quotaInputToBytes(" 512 ", "MiB"), { ok: true, bytes: "536870912" });
    assert.deepEqual(q.quotaInputToBytes("0", "GiB"), { ok: true, bytes: "0" });
  });

  it("rejects decimals, negatives, scientific notation, empty, and over-range values", () => {
    for (const bad of ["", "  ", "1.5", "-1", "+2", "1e3", "abc", "10 GiB"]) {
      const res = q.quotaInputToBytes(bad, "GiB");
      assert.equal(res.ok, false, `should reject ${JSON.stringify(bad)}`);
    }
    assert.equal(q.quotaInputToBytes("1048577", "GiB").ok, false);
    assert.equal(q.quotaInputToBytes("1073741825", "MiB").ok, false);
    assert.equal(q.quotaInputToBytes("99999999999999999999", "GiB").ok, false);
    assert.equal(q.quotaInputToBytes("1048576", "GiB").ok, true);
    assert.equal(q.quotaInputToBytes("1073741824", "MiB").ok, true);
  });
});
