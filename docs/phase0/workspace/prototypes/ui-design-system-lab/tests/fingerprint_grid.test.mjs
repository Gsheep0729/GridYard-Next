// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for fingerprint_grid (strict 64-hex DER SHA-256 validation & diff).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  FINGERPRINT_HEX_LENGTH,
  FINGERPRINT_GROUP_SIZE,
  FINGERPRINT_GROUP_COUNT,
  isValidFingerprintHex,
  splitFingerprintGroups,
  diffFingerprints,
} from "../dist/components/fingerprint_grid.js";

// Canonical repo vectors from src/data.ts (diff at groups 8 and 15).
const FP_PINNED_HEX = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const FP_MISMATCH_HEX = "9f86d081884c7d659a2feaa0c55ad015c7424f1b2b0b822cd15d6c15b0f0e91a";

describe("fingerprint_grid", () => {
  it("exports canonical 64-hex 4x4x4 geometry constants", () => {
    assert.equal(FINGERPRINT_HEX_LENGTH, 64);
    assert.equal(FINGERPRINT_GROUP_SIZE, 4);
    assert.equal(FINGERPRINT_GROUP_COUNT, 16);
  });

  it("validates strictly lowercase 64-char hex and rejects malformed inputs", () => {
    assert.equal(isValidFingerprintHex(FP_PINNED_HEX), true);
    assert.equal(isValidFingerprintHex(FP_MISMATCH_HEX), true);

    assert.equal(isValidFingerprintHex(FP_PINNED_HEX.toUpperCase()), false);
    assert.equal(isValidFingerprintHex(` ${FP_PINNED_HEX}`), false);
    assert.equal(isValidFingerprintHex(`${FP_PINNED_HEX.slice(0, 32)} ${FP_PINNED_HEX.slice(32)}`), false);
    assert.equal(isValidFingerprintHex(FP_PINNED_HEX.slice(0, 63)), false);
    assert.equal(isValidFingerprintHex(`${FP_PINNED_HEX}0`), false);
    assert.equal(isValidFingerprintHex(`${FP_PINNED_HEX.slice(0, 63)}g`), false);
    assert.equal(isValidFingerprintHex(""), false);
  });

  it("splits valid 64-hex into 16 groups of 4 chars and fails closed to [] on invalid input", () => {
    const groups = splitFingerprintGroups(FP_PINNED_HEX);
    assert.equal(groups.length, 16);
    assert.ok(groups.every((g) => g.length === 4));
    assert.equal(groups.join(""), FP_PINNED_HEX);
    assert.equal(groups[0], "9f86");
    assert.equal(groups[8], "a3bf");
    assert.equal(groups[15], "0a08");

    assert.deepEqual(splitFingerprintGroups(FP_PINNED_HEX.toUpperCase()), []);
    assert.deepEqual(splitFingerprintGroups(FP_PINNED_HEX.slice(0, 63)), []);
    assert.deepEqual(splitFingerprintGroups(`${FP_PINNED_HEX.slice(0, 63)}z`), []);
  });

  it("reports zero diffs and all-false diffMask when both fingerprints match", () => {
    const result = diffFingerprints(FP_PINNED_HEX, FP_PINNED_HEX);
    assert.equal(result.valid, true);
    assert.equal(result.error, null);
    assert.equal(result.diffCount, 0);
    assert.equal(result.diffMask.length, 16);
    assert.ok(result.diffMask.every((flag) => flag === false));
    assert.equal(result.cells.length, 16);
    assert.equal(result.cells.map((c) => c.value).join(""), FP_PINNED_HEX);
    assert.equal(result.compareGroups.join(""), FP_PINNED_HEX);
  });

  it("pinpoints exact row/col/index for 2 differing groups with zero truncation", () => {
    const result = diffFingerprints(FP_PINNED_HEX, FP_MISMATCH_HEX);
    assert.equal(result.valid, true);
    assert.equal(result.diffCount, 2);
    assert.equal(result.cells.length, 16);
    assert.equal(result.primaryGroups.join(""), FP_PINNED_HEX);
    assert.equal(result.compareGroups.join(""), FP_MISMATCH_HEX);

    const diffIndices = result.diffMask
      .map((isDiff, idx) => (isDiff ? idx : -1))
      .filter((idx) => idx >= 0);
    assert.deepEqual(diffIndices, [8, 15]);

    const c8 = result.cells[8];
    assert.equal(c8.index, 8);
    assert.equal(c8.row, 2);
    assert.equal(c8.col, 0);
    assert.equal(c8.value, "a3bf");
    assert.equal(c8.comparedValue, "c742");
    assert.equal(c8.isDiff, true);

    const c15 = result.cells[15];
    assert.equal(c15.index, 15);
    assert.equal(c15.row, 3);
    assert.equal(c15.col, 3);
    assert.equal(c15.value, "0a08");
    assert.equal(c15.comparedValue, "e91a");
    assert.equal(c15.isDiff, true);

    assert.equal(result.cells[0].isDiff, false);
    assert.equal(result.cells[9].isDiff, false);
  });

  it("returns valid: false when compareHex or primaryHex is invalid", () => {
    const badCompare = diffFingerprints(FP_PINNED_HEX, FP_MISMATCH_HEX.toUpperCase());
    assert.equal(badCompare.valid, false);
    assert.equal(badCompare.cells.length, 0);

    const shortCompare = diffFingerprints(FP_PINNED_HEX, "9f86d081");
    assert.equal(shortCompare.valid, false);

    const badLocal = diffFingerprints("not-hex", FP_PINNED_HEX);
    assert.equal(badLocal.valid, false);
    assert.equal(badLocal.primaryGroups.length, 0);
  });
});
