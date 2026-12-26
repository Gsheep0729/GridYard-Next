// SPDX-License-Identifier: MIT OR Apache-2.0
// A command reply only acknowledges submission. A per-device report, in either
// IPC order, is the sole source of retry eligibility and transfer IDs.

import type { BroadcastResult, CoreEvent } from "../shared/schemas.js";
import { canSelectFanoutPeer } from "../shared/trust_state_view.js";
import type { DesktopState } from "./state.js";

// The sender needs a named common parent for multiple sources. Use the
// original prefix only as a grouping key. Never build or normalize a path.
export function groupPendingSources(paths: readonly string[]): string[][] {
  const groups = new Map<string | symbol, string[]>();
  for (const path of paths) {
    const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
    const parent = cut > 0 ? path.slice(0, cut) : "";
    const root = !parent || /^(?:[\\/]{2}\?[\\/])?[a-z]:$/i.test(parent) ||
      /^[\\/]{2}(?:\?[\\/]UNC[\\/])?[^\\/]+[\\/][^\\/]+$/i.test(parent);
    const key = root ? Symbol() : parent;
    const group = groups.get(key);
    if (group) group.push(path);
    else groups.set(key, [path]);
  }
  return [...groups.values()];
}

export interface FanoutBatch {
  readonly id: string;
  readonly sources: readonly string[];
  readonly recipients: readonly { peerId: string; label: string }[];
  readonly results: Readonly<Record<string, BroadcastResult>>;
  readonly attempt: number;
  readonly requested: readonly string[];
  // Previous attempts without a report. Their targets cannot be retried
  // while an independent, explicitly rejected subset is retried.
  readonly unconfirmed: readonly (readonly string[])[];
  readonly awaitingReply: boolean;
  readonly awaitingReport: boolean;
  readonly deadline: number | null;
}

export function isDefiniteBatchRejection(error: unknown): boolean {
  const raw = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  // Timeout, transport error or missing Core acknowledgement are ambiguous.
  return (error instanceof Error && error.name === "ZodError") || raw === "PREVIEW_MODE_READ_ONLY" ||
    raw.endsWith(": no selected transfer target started") ||
    raw.startsWith("ProtocolViolation:") || raw.startsWith("UnsafePath:");
}

export function makeBatchId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  if (bytes.every((b) => b === 0)) throw new Error("invalid batch identifier");
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function batchResult(batch: FanoutBatch, peerId: string): BroadcastResult | undefined {
  if ((batch.awaitingReport && batch.requested.includes(peerId)) ||
      batch.unconfirmed.some((ids) => ids.includes(peerId))) return undefined;
  return batch.results[peerId];
}

export function retryablePeers(state: DesktopState, batch: FanoutBatch): string[] {
  return batch.recipients.flatMap(({ peerId }) => {
    const peer = state.peers[peerId];
    return batchResult(batch, peerId)?.started === false && peer &&
      canSelectFanoutPeer(peer.trustState, state.trustStoreState === "healthy") ? [peerId] : [];
  });
}

export function beginAttempt(state: DesktopState, batch: FanoutBatch) {
  // Move only this selection to the batch. A later drop, even of the same
  // file, belongs to the next send and must survive late reports.
  const consumed = new Set(batch.sources);
  const pendingSources = batch.attempt === 1
    ? state.pendingSources.filter((path) => !consumed.has(path)) : state.pendingSources;
  const others = state.fanoutBatches.filter((previous) =>
    previous.id !== batch.id && previous.recipients.some(({ peerId }) => !batchResult(previous, peerId)?.started));
  return { pendingSources, fanoutSending: true, fanoutBatches: [batch, ...others] };
}

function replaceBatch(state: DesktopState, previous: FanoutBatch, next: FanoutBatch): DesktopState {
  // A late report after timeout must not clear the lock on another send.
  const finished = !next.awaitingReport && !next.awaitingReply;
  return {
    ...state,
    fanoutSending: previous.deadline !== null && finished ? false : state.fanoutSending,
    fanoutBatches: state.fanoutBatches.map((b) => b === previous
      ? { ...next, deadline: finished ? null : next.deadline } : b),
  };
}

export function acknowledgeAttempt(
  state: DesktopState, id: string, attempt: number, accepted: boolean | null,
): DesktopState {
  const batch = state.fanoutBatches.find((b) => b.id === id && b.attempt === attempt);
  if (!batch?.awaitingReply) return state;
  if (accepted === null) return { ...state, ...expireAttempt(state, Infinity) };
  // A definite command rejection before launch restores the original queue
  // (or the previous retry result). A transport loss instead expires below.
  if (!accepted && batch.awaitingReport && batch.attempt === 1) {
    return {
      ...state, fanoutSending: false,
      pendingSources: [...new Set([...batch.sources, ...state.pendingSources])],
      fanoutBatches: state.fanoutBatches.filter((b) => b !== batch),
    };
  }
  return replaceBatch(state, batch, {
    ...batch, awaitingReply: false, awaitingReport: accepted && batch.awaitingReport,
    deadline: state.nowMs + 10_000,
  });
}

export function applyStartReport(
  state: DesktopState, report: Extract<CoreEvent, { type: "broadcast_start_report" }>,
): DesktopState {
  const batch = state.fanoutBatches.find((b) => b.id === report.batch_id);
  if (!batch) return state;
  const results = { ...batch.results };
  const reported = new Set(report.results.map((row) => row.peer_id));
  const matches = (ids: readonly string[]) => ids.length === reported.size && ids.every((id) => reported.has(id));
  const current = matches(batch.requested);
  if (reported.size !== report.results.length || (!current && !batch.unconfirmed.some(matches))) return state;
  for (const row of report.results) {
    // Never demote a confirmed launch. An older negative report cannot issue
    // a second retry after the successor's positive report has arrived.
    if (!results[row.peer_id]?.started && (!current || batch.awaitingReport || row.started)) {
      results[row.peer_id] = row;
    }
  }
  return replaceBatch(state, batch, {
    ...batch, results, awaitingReport: !current && batch.awaitingReport,
    unconfirmed: batch.unconfirmed.filter((ids) => !matches(ids)),
  });
}

export function expireAttempt(state: DesktopState, nowMs: number) {
  if (!state.fanoutSending) return {};
  const current = state.fanoutBatches.find((b) => b.deadline !== null && nowMs >= b.deadline);
  if (!current) return {};
  return {
    fanoutSending: false,
    fanoutBatches: state.fanoutBatches.map((b) => b === current
      ? { ...b, deadline: null, awaitingReply: false } : b),
  };
}
