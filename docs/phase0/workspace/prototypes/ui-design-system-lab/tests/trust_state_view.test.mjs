// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for trust_state_view (6 states, fail-closed guards, no direct mismatch bypass).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  getTrustStatePresentation,
  canTransitionToTrusted,
} from "../dist/components/trust_state_view.js";

const ALL_STATES = [
  "Untrusted",
  "Pending",
  "Trusted",
  "Revoked",
  "MismatchLocked",
  "StoreCorruptOrUnreadable",
];

describe("trust_state_view", () => {
  it("returns distinct presentation metadata for all 6 trust states", () => {
    for (const trustState of ALL_STATES) {
      const pres = getTrustStatePresentation(trustState);
      assert.equal(pres.state, trustState);
      assert.equal(typeof pres.badgeLabel, "string");
      assert.ok(pres.badgeLabel.length > 0, `empty badgeLabel for ${trustState}`);
      assert.equal(pres.allowsAutoAccept, false, `auto-accept must stay disabled for ${trustState}`);
    }
  });

  it("keeps Trusted explicit-accept only and allows files/direct chat", () => {
    const trusted = getTrustStatePresentation("Trusted");
    assert.equal(trusted.isFailClosed, false);
    assert.equal(trusted.allowsAutoAccept, false);
    assert.equal(trusted.canSendFiles, true);
    assert.equal(trusted.canUseChatIfDirect, true);
  });

  it("enforces fail-closed posture on Revoked, MismatchLocked, and StoreCorruptOrUnreadable", () => {
    for (const locked of ["Revoked", "MismatchLocked", "StoreCorruptOrUnreadable"]) {
      const pres = getTrustStatePresentation(locked);
      assert.equal(pres.isFailClosed, true, `${locked} must be fail-closed`);
      assert.equal(pres.canSendFiles, false, `${locked} must block file sending`);
      assert.equal(pres.canUseChatIfDirect, false, `${locked} must block chat even on direct path`);
      assert.equal(pres.allowsAutoAccept, false, `${locked} must disable auto-accept`);

      // Must never jump directly to Trusted even if outOfBandConfirmed is true.
      const withConfirm = canTransitionToTrusted(locked, true);
      assert.equal(withConfirm.allowed, false, `${locked} must reject direct transition to Trusted`);
      assert.equal(withConfirm.nextState, locked);

      const withoutConfirm = canTransitionToTrusted(locked, false);
      assert.equal(withoutConfirm.allowed, false);
      assert.equal(withoutConfirm.nextState, locked);
    }
  });

  it("requires explicit outOfBandConfirmed === true for Untrusted and Pending", () => {
    const untrustedBlocked = canTransitionToTrusted("Untrusted", false);
    assert.equal(untrustedBlocked.allowed, false);
    assert.equal(untrustedBlocked.nextState, "Untrusted");

    const untrustedAllowed = canTransitionToTrusted("Untrusted", true);
    assert.equal(untrustedAllowed.allowed, true);
    assert.equal(untrustedAllowed.nextState, "Trusted");

    const pendingBlocked = canTransitionToTrusted("Pending", false);
    assert.equal(pendingBlocked.allowed, false);
    assert.equal(pendingBlocked.nextState, "Pending");

    const pendingAllowed = canTransitionToTrusted("Pending", true);
    assert.equal(pendingAllowed.allowed, true);
    assert.equal(pendingAllowed.nextState, "Trusted");
  });
});
