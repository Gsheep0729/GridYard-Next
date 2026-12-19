// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for ime_guard (4-layer IME anti-accidental-submit guard).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  createImeGuardState,
  handleCompositionStart,
  handleCompositionEnd,
  shouldBlockSubmit,
  shouldSubmitOnKeydown,
} from "../dist/components/ime_guard.js";

describe("ime_guard", () => {
  it("initializes non-composing state with no previous composition end", () => {
    const state = createImeGuardState();
    assert.equal(state.composing, false);
    assert.equal(state.lastCompositionEndMs, null);
  });

  it("blocks submit while composing after compositionstart", () => {
    const start = handleCompositionStart(createImeGuardState());
    assert.equal(start.composing, true);

    const block = shouldBlockSubmit(start, { key: "Enter", isComposing: false, keyCode: 13 }, 1000);
    assert.equal(block.blocked, true);
    assert.equal(block.reason, "composing");

    const submit = shouldSubmitOnKeydown(start, { key: "Enter", isComposing: false, keyCode: 13 }, 1000);
    assert.equal(submit, false);
  });

  it("blocks submit when event.isComposing is true", () => {
    const state = createImeGuardState();
    const block = shouldBlockSubmit(state, { key: "Enter", isComposing: true, keyCode: 13 }, 1000);
    assert.equal(block.blocked, true);
    assert.equal(block.reason, "isComposing");

    const submit = shouldSubmitOnKeydown(state, { key: "Enter", isComposing: true, keyCode: 13 }, 1000);
    assert.equal(submit, false);
  });

  it("blocks submit when event.keyCode is 229", () => {
    const state = createImeGuardState();
    const block = shouldBlockSubmit(state, { key: "Enter", isComposing: false, keyCode: 229 }, 1000);
    assert.equal(block.blocked, true);
    assert.equal(block.reason, "keyCode229");

    const submit = shouldSubmitOnKeydown(state, { key: "Enter", isComposing: false, keyCode: 229 }, 1000);
    assert.equal(submit, false);
  });

  it("blocks within default 80ms grace window after compositionend and allows at exactly 80ms", () => {
    const ended = handleCompositionEnd(handleCompositionStart(createImeGuardState()), 1000);
    assert.equal(ended.composing, false);
    assert.equal(ended.lastCompositionEndMs, 1000);

    const at0 = shouldBlockSubmit(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1000);
    assert.equal(at0.blocked, true);
    assert.equal(at0.reason, "graceWindow");

    const at79 = shouldBlockSubmit(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1079);
    assert.equal(at79.blocked, true);
    assert.equal(at79.reason, "graceWindow");

    assert.equal(shouldSubmitOnKeydown(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1079), false);

    const at80 = shouldBlockSubmit(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1080);
    assert.equal(at80.blocked, false);
    assert.equal(at80.reason, null);

    assert.equal(shouldSubmitOnKeydown(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1080), true);
  });

  it("supports custom graceWindowMs", () => {
    const ended = handleCompositionEnd(createImeGuardState(), 500);

    const blocked = shouldBlockSubmit(
      ended,
      { key: "Enter", isComposing: false, keyCode: 13 },
      619,
      { graceWindowMs: 120 },
    );
    assert.equal(blocked.blocked, true);
    assert.equal(blocked.reason, "graceWindow");

    const allowed = shouldBlockSubmit(
      ended,
      { key: "Enter", isComposing: false, keyCode: 13 },
      620,
      { graceWindowMs: 120 },
    );
    assert.equal(allowed.blocked, false);
    assert.equal(allowed.reason, null);

    const zeroGrace = shouldBlockSubmit(
      ended,
      { key: "Enter", isComposing: false, keyCode: 13 },
      500,
      { graceWindowMs: 0 },
    );
    assert.equal(zeroGrace.blocked, false);
    assert.equal(zeroGrace.reason, null);
  });

  it("does not misfire on negative elapsed timestamps", () => {
    const ended = handleCompositionEnd(createImeGuardState(), 2000);
    const result = shouldBlockSubmit(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1500);
    assert.equal(result.blocked, false);
    assert.equal(result.reason, null);

    assert.equal(shouldSubmitOnKeydown(ended, { key: "Enter", isComposing: false, keyCode: 13 }, 1500), true);
  });

  it("distinguishes Shift+Enter multiline and non-Enter keys from normal Enter submit", () => {
    const state = createImeGuardState();

    const multiline = shouldBlockSubmit(
      state,
      { key: "Enter", shiftKey: true, isComposing: false, keyCode: 13 },
      1000,
    );
    assert.equal(multiline.blocked, true);
    assert.equal(multiline.reason, "multiline");
    assert.equal(
      shouldSubmitOnKeydown(state, { key: "Enter", shiftKey: true, isComposing: false, keyCode: 13 }, 1000),
      false,
    );

    const nonEnter = shouldBlockSubmit(
      state,
      { key: "a", shiftKey: false, isComposing: false, keyCode: 65 },
      1000,
    );
    assert.equal(nonEnter.blocked, true);
    assert.equal(nonEnter.reason, "notEnter");
    assert.equal(
      shouldSubmitOnKeydown(state, { key: "a", shiftKey: false, isComposing: false, keyCode: 65 }, 1000),
      false,
    );

    const normal = shouldBlockSubmit(
      state,
      { key: "Enter", shiftKey: false, isComposing: false, keyCode: 13 },
      1000,
    );
    assert.equal(normal.blocked, false);
    assert.equal(normal.reason, null);
    assert.equal(
      shouldSubmitOnKeydown(state, { key: "Enter", shiftKey: false, isComposing: false, keyCode: 13 }, 1000),
      true,
    );
  });
});
