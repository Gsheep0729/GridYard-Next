// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for toast_queue (max 2 visible, 2600ms TTL, clear on view switch).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  TOAST_AUTO_DISMISS_MS,
  TOAST_MAX_VISIBLE,
  createToastQueue,
  pruneExpiredToasts,
  pushToast,
  dismissToast,
  switchToastView,
} from "../dist/components/toast_queue.js";

describe("toast_queue", () => {
  it("exports canonical TTL and concurrency cap constants", () => {
    assert.equal(TOAST_AUTO_DISMISS_MS, 2600);
    assert.equal(TOAST_MAX_VISIBLE, 2);
  });

  it("keeps only the 2 newest toasts when 3 are pushed rapidly", () => {
    let queue = createToastQueue("radar");
    queue = pushToast(queue, { id: "t1", message: "first", tone: "info" }, 1000);
    queue = pushToast(queue, { id: "t2", message: "second", tone: "info" }, 1100);
    queue = pushToast(queue, { id: "t3", message: "third", tone: "success" }, 1200);

    assert.equal(queue.items.length, 2);
    assert.deepEqual(
      queue.items.map((item) => item.id),
      ["t2", "t3"],
    );
  });

  it("keeps toast alive at 2599ms and auto-dismisses at exactly 2600ms", () => {
    let queue = createToastQueue("queue");
    queue = pushToast(queue, { id: "t1", message: "已复制到剪贴板", tone: "success" }, 5000);

    const beforeExpiry = pruneExpiredToasts(queue, 5000 + 2599);
    assert.equal(beforeExpiry.items.length, 1);

    const atExpiry = pruneExpiredToasts(queue, 5000 + 2600);
    assert.equal(atExpiry.items.length, 0);
  });

  it("dismisses a specific toast by id without affecting others", () => {
    let queue = createToastQueue("trust");
    queue = pushToast(queue, { id: "t1", message: "A", tone: "info" }, 1000);
    queue = pushToast(queue, { id: "t2", message: "B", tone: "info" }, 1100);

    queue = dismissToast(queue, "t1");
    assert.deepEqual(
      queue.items.map((item) => item.id),
      ["t2"],
    );

    // Dismissing unknown id is a safe no-op.
    const unchanged = dismissToast(queue, "missing");
    assert.deepEqual(
      unchanged.items.map((item) => item.id),
      ["t2"],
    );
  });

  it("clears all toasts when switching to a different view and preserves them on same view", () => {
    let queue = createToastQueue("radar");
    queue = pushToast(queue, { id: "t1", message: "A", tone: "info" }, 1000);
    queue = pushToast(queue, { id: "t2", message: "B", tone: "info" }, 1100);

    const sameView = switchToastView(queue, "radar");
    assert.equal(sameView.viewKey, "radar");
    assert.equal(sameView.items.length, 2);

    const nextView = switchToastView(queue, "settings");
    assert.equal(nextView.viewKey, "settings");
    assert.equal(nextView.items.length, 0);
  });
});
