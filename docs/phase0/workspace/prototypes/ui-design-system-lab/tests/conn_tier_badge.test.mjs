// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for conn_tier_badge (DEC-016 direct-only chat & honest R3 diagnostics).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  getConnTierMeta,
  isChatAllowedForTier,
  buildR3Diagnostic,
} from "../dist/components/conn_tier_badge.js";

describe("conn_tier_badge", () => {
  it("marks Tier 0 and Tier 1 as direct with chat allowed per DEC-016", () => {
    for (const tier of [0, 1]) {
      const meta = getConnTierMeta(tier);
      assert.equal(meta.isDirect, true, `Tier ${tier} must be direct`);
      assert.equal(meta.chatAllowed, true, `Tier ${tier} must allow chat`);
      assert.equal(meta.disabledReason, null);
      assert.equal(isChatAllowedForTier(tier), true);
    }
  });

  it("marks Tier 2, Tier 3, and Tier 4 as non-direct with chat disabled and non-empty reason", () => {
    for (const tier of [2, 3, 4]) {
      const meta = getConnTierMeta(tier);
      assert.equal(meta.isDirect, false, `Tier ${tier} must be non-direct`);
      assert.equal(meta.chatAllowed, false, `Tier ${tier} must disable chat`);
      assert.equal(isChatAllowedForTier(tier), false);
      assert.equal(typeof meta.disabledReason, "string");
      assert.ok(meta.disabledReason.trim().length > 0, `Tier ${tier} needs disabledReason`);
    }
  });

  it("builds honest R3 diagnostic cards with blanks/duplicates stripped and guessesAllowed === false", () => {
    const diag = buildR3Diagnostic(
      ["  TCP 3000ms timeout  ", "", "   ", "QUIC UDP exhausted", "TCP 3000ms timeout"],
      ["  AP client isolation unknown ", "", "AP client isolation unknown"],
    );

    assert.equal(diag.guessesAllowed, false);
    assert.deepEqual(diag.observedFacts, ["TCP 3000ms timeout", "QUIC UDP exhausted"]);
    assert.deepEqual(diag.unknownItems, ["AP client isolation unknown"]);
  });
});
