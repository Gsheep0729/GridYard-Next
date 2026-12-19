// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for transfer_reducer (monotonic generation, partial failure, fail-closed FS).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  createInitialTransferState,
  quantizeProgress,
  reduceTransfer,
} from "../dist/components/transfer_reducer.js";

function make10Items() {
  return Array.from({ length: 10 }, (_, idx) => ({
    id: `f${idx + 1}`,
    name: `file_${String(idx + 1).padStart(2, "0")}.bin`,
  }));
}

describe("transfer_reducer", () => {
  it("quantizes progress safely and keeps scaleX synced with ariaValueNow / 100", () => {
    const nan = quantizeProgress(Number.NaN);
    assert.equal(nan.scaleX, 0);
    assert.equal(nan.ariaValueNow, 0);
    assert.equal(nan.cssTransform, "scaleX(0.0000)");

    const neg = quantizeProgress(-0.2);
    assert.equal(neg.scaleX, 0);
    assert.equal(neg.ariaValueNow, 0);

    const over = quantizeProgress(1.5);
    assert.equal(over.scaleX, 1);
    assert.equal(over.ariaValueNow, 100);
    assert.equal(over.cssTransform, "scaleX(1.0000)");

    const mid = quantizeProgress(0.642);
    assert.equal(mid.scaleX, 0.642);
    assert.equal(mid.ariaValueNow, 64.2);
    assert.equal(mid.scaleX, mid.ariaValueNow / 100);
    assert.equal(mid.cssTransform, "scaleX(0.6420)");
  });

  it("drops stale START_SESSION events with lower or equal generation", () => {
    let state = createInitialTransferState();
    state = reduceTransfer(state, {
      type: "START_SESSION",
      generation: 12,
      items: make10Items(),
    });
    assert.equal(state.generation, 12);
    assert.equal(state.droppedStaleEvents, 0);

    const lower = reduceTransfer(state, {
      type: "START_SESSION",
      generation: 11,
      items: make10Items().slice(0, 2),
    });
    assert.equal(lower.generation, 12);
    assert.equal(lower.items.length, 10);
    assert.equal(lower.droppedStaleEvents, 1);

    const equal = reduceTransfer(lower, {
      type: "START_SESSION",
      generation: 12,
      items: make10Items().slice(0, 2),
    });
    assert.equal(equal.generation, 12);
    assert.equal(equal.items.length, 10);
    assert.equal(equal.droppedStaleEvents, 2);
  });

  it("preserves 5 saved / 1 failed / 4 incomplete with zero whole-batch rollback", () => {
    let state = reduceTransfer(createInitialTransferState(), {
      type: "START_SESSION",
      generation: 1,
      items: make10Items(),
    });

    for (let i = 1; i <= 5; i += 1) {
      state = reduceTransfer(state, {
        type: "ITEM_COMPLETE",
        generation: 1,
        itemId: `f${i}`,
      });
    }

    state = reduceTransfer(state, {
      type: "ITEM_FAIL",
      generation: 1,
      itemId: "f6",
      errorCode: "SourceChanged",
    });

    state = reduceTransfer(state, {
      type: "SESSION_PARTIAL_SUMMARY",
      generation: 1,
    });

    assert.equal(state.status, "partial_failed");
    assert.equal(state.rollbackPerformed, false);
    assert.equal(state.savedCount, 5);
    assert.equal(state.failedCount, 1);
    assert.equal(state.incompleteCount, 4);
    assert.equal(state.items.filter((i) => i.status === "saved").length, 5);
    assert.equal(state.items.filter((i) => i.status === "failed").length, 1);
    assert.equal(state.items.filter((i) => i.status === "incomplete").length, 4);

    // Late stale events after terminal summary must be dropped without reviving state.
    const lateProgress = reduceTransfer(state, {
      type: "ITEM_PROGRESS",
      generation: 1,
      itemId: "f7",
      ratio: 0.9,
    });
    assert.equal(lateProgress.droppedStaleEvents, 1);
    assert.equal(lateProgress.items.find((i) => i.id === "f7").status, "incomplete");

    const lateComplete = reduceTransfer(lateProgress, {
      type: "ITEM_COMPLETE",
      generation: 0,
      itemId: "f7",
    });
    assert.equal(lateComplete.droppedStaleEvents, 2);
    assert.equal(lateComplete.items.find((i) => i.id === "f7").status, "incomplete");

    const lateStart = reduceTransfer(lateComplete, {
      type: "START_SESSION",
      generation: 1,
      items: make10Items().slice(0, 1),
    });
    assert.equal(lateStart.droppedStaleEvents, 3);
    assert.equal(lateStart.status, "partial_failed");
  });

  it("fails closed on DiskPublishUnsupportedFs and refuses ATTEMPT_FORCE_OVERWRITE", () => {
    let state = reduceTransfer(createInitialTransferState(), {
      type: "START_SESSION",
      generation: 3,
      items: make10Items().slice(0, 2),
    });

    state = reduceTransfer(state, {
      type: "ITEM_FAIL",
      generation: 3,
      itemId: "f1",
      errorCode: "DiskPublishUnsupportedFs",
    });

    assert.equal(state.status, "blocked_unsupported_fs");
    assert.equal(state.allowForceOverwrite, false);
    assert.equal(state.lastError, "DiskPublishUnsupportedFs");

    const attempted = reduceTransfer(state, {
      type: "ATTEMPT_FORCE_OVERWRITE",
      generation: 3,
    });
    assert.equal(attempted.status, "blocked_unsupported_fs");
    assert.equal(attempted.allowForceOverwrite, false);
    assert.equal(attempted.lastError, "DiskPublishUnsupportedFs");
  });

  it("keeps saved items on CANCEL_SESSION and blocks same-generation resurrection", () => {
    let state = reduceTransfer(createInitialTransferState(), {
      type: "START_SESSION",
      generation: 5,
      items: make10Items().slice(0, 4),
    });

    state = reduceTransfer(state, {
      type: "ITEM_COMPLETE",
      generation: 5,
      itemId: "f1",
    });

    state = reduceTransfer(state, {
      type: "CANCEL_SESSION",
      generation: 5,
    });

    assert.equal(state.status, "cancelled");
    assert.equal(state.rollbackPerformed, false);
    assert.equal(state.savedCount, 1);
    assert.equal(state.items.find((i) => i.id === "f1").status, "saved");

    const revivedProgress = reduceTransfer(state, {
      type: "ITEM_PROGRESS",
      generation: 5,
      itemId: "f2",
      ratio: 0.5,
    });
    assert.equal(revivedProgress.status, "cancelled");
    assert.equal(revivedProgress.droppedStaleEvents, 1);

    const revivedComplete = reduceTransfer(revivedProgress, {
      type: "ITEM_COMPLETE",
      generation: 5,
      itemId: "f2",
    });
    assert.equal(revivedComplete.status, "cancelled");
    assert.equal(revivedComplete.droppedStaleEvents, 2);
    assert.notEqual(revivedComplete.items.find((i) => i.id === "f2").status, "saved");
  });
});
