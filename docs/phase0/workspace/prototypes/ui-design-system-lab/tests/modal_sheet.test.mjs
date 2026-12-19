// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for modal_sheet (safe default focus, backdrop lock, focus trap cycle).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  createModalState,
  openModal,
  closeModal,
  trapModalTab,
} from "../dist/components/modal_sheet.js";

describe("modal_sheet", () => {
  it("starts closed with no active focus", () => {
    const state = createModalState();
    assert.equal(state.open, false);
    assert.equal(state.activeFocusId, null);
  });

  it("focuses safeButtonId by default for alertdialog and high_risk modals", () => {
    const openedAlert = openModal(
      createModalState(),
      {
        modalId: "http-compat-dialog",
        role: "alertdialog",
        riskLevel: "high_risk",
        safeButtonId: "btn-cancel",
        destructiveButtonId: "btn-enable-http",
        focusableIds: ["chk-risk", "btn-cancel", "btn-enable-http"],
      },
      "toggle-http",
    );
    assert.equal(openedAlert.open, true);
    assert.equal(openedAlert.activeFocusId, "btn-cancel");
    assert.notEqual(openedAlert.activeFocusId, "btn-enable-http");
    assert.equal(openedAlert.returnFocusId, "toggle-http");

    const openedHighRisk = openModal(
      createModalState(),
      {
        modalId: "mismatch-reset-dialog",
        role: "dialog",
        riskLevel: "high_risk",
        safeButtonId: "btn-keep-locked",
        destructiveButtonId: "btn-reset",
        focusableIds: ["btn-keep-locked", "btn-reset"],
      },
      "trigger-reset",
    );
    assert.equal(openedHighRisk.activeFocusId, "btn-keep-locked");
  });

  it("blocks backdrop close on high_risk or alertdialog, allows on standard dialog", () => {
    const highRisk = openModal(
      createModalState(),
      {
        modalId: "m-high",
        role: "alertdialog",
        riskLevel: "high_risk",
        safeButtonId: "btn-cancel",
        destructiveButtonId: "btn-danger",
        focusableIds: ["btn-cancel", "btn-danger"],
      },
      "opener",
    );
    const blockedBackdrop = closeModal(highRisk, "backdrop");
    assert.equal(blockedBackdrop.closed, false);
    assert.equal(blockedBackdrop.state.open, true);

    const standardAlert = openModal(
      createModalState(),
      {
        modalId: "m-alert",
        role: "alertdialog",
        riskLevel: "standard",
        safeButtonId: "btn-cancel",
        destructiveButtonId: "btn-ok",
        focusableIds: ["btn-cancel", "btn-ok"],
      },
      "opener",
    );
    assert.equal(closeModal(standardAlert, "backdrop").closed, false);

    const standardDialog = openModal(
      createModalState(),
      {
        modalId: "m-std",
        role: "dialog",
        riskLevel: "standard",
        safeButtonId: "btn-close",
        destructiveButtonId: "btn-confirm",
        focusableIds: ["btn-close", "btn-confirm"],
      },
      "opener-std",
    );
    const closedBackdrop = closeModal(standardDialog, "backdrop");
    assert.equal(closedBackdrop.closed, true);
    assert.equal(closedBackdrop.state.open, false);
    assert.equal(closedBackdrop.restoreFocusId, "opener-std");
  });

  it("closes on esc, safe_action, and destructive_action and returns restoreFocusId", () => {
    for (const reason of ["esc", "safe_action", "destructive_action"]) {
      const opened = openModal(
        createModalState(),
        {
          modalId: `m-${reason}`,
          role: "alertdialog",
          riskLevel: "high_risk",
          safeButtonId: "btn-cancel",
          destructiveButtonId: "btn-danger",
          focusableIds: ["btn-cancel", "btn-danger"],
        },
        `opener-${reason}`,
      );
      const res = closeModal(opened, reason);
      assert.equal(res.closed, true, `expected close for ${reason}`);
      assert.equal(res.state.open, false);
      assert.equal(res.restoreFocusId, `opener-${reason}`);
    }
  });

  it("cycles Tab and Shift+Tab cleanly within modal focusableIds", () => {
    let state = openModal(
      createModalState(),
      {
        modalId: "trap-dialog",
        role: "alertdialog",
        riskLevel: "high_risk",
        safeButtonId: "btn-cancel",
        destructiveButtonId: "btn-confirm",
        focusableIds: ["chk-ack", "btn-cancel", "btn-confirm"],
      },
      "opener",
    );
    assert.equal(state.activeFocusId, "btn-cancel");

    // Forward wrap: btn-cancel -> btn-confirm -> chk-ack -> btn-cancel
    state = trapModalTab(state, false);
    assert.equal(state.activeFocusId, "btn-confirm");
    state = trapModalTab(state, false);
    assert.equal(state.activeFocusId, "chk-ack");
    state = trapModalTab(state, false);
    assert.equal(state.activeFocusId, "btn-cancel");

    // Reverse wrap: btn-cancel -> chk-ack -> btn-confirm -> btn-cancel
    state = trapModalTab(state, true);
    assert.equal(state.activeFocusId, "chk-ack");
    state = trapModalTab(state, true);
    assert.equal(state.activeFocusId, "btn-confirm");
    state = trapModalTab(state, true);
    assert.equal(state.activeFocusId, "btn-cancel");

    // Unknown active focus snaps safely to boundary.
    const outside = { ...state, activeFocusId: "outside-el" };
    assert.equal(trapModalTab(outside, false).activeFocusId, "chk-ack");
    assert.equal(trapModalTab(outside, true).activeFocusId, "btn-confirm");
  });
});
