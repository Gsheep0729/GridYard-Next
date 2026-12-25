// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure desktop state store and reducer covering all 32 CoreEvent variants,
// 12-select-10 fanout selection, per-peer chat draft preservation (DEC-016),
// toast queue, portal lock/compat wall-clock timers, and R3 diagnostic reports.

import { getConnTierMeta } from "../shared/conn_tier_badge.js";
import type { ConnTier } from "../shared/conn_tier_badge.js";
import { resolveErrorCatalogEntry } from "../shared/error_catalog.js";
import { ratioFromDecimalStrings } from "../shared/format.js";
import {
  isValidPreferenceEntry,
  preferencesSnapshotValuesSchema,
} from "../shared/schemas.js";
import type {
  BackupManifest,
  CoreEvent,
  DiscoverySource,
  DtoFile,
  DtoReceivedFile,
  DtoRecentConversation,
  DtoTarget,
  HostEnv,
  InquiryFailReason,
  PeerPresence,
  PortalSnapshot,
  PreferenceKey,
  PreferencesSnapshotValues,
  R3DiagnosticReport,
  ReceivedFileCategory,
  ReceivedFileSort,
  ReceivedFileSource,
} from "../shared/schemas.js";
import {
  createToastQueue,
  dismissToast,
  pruneExpiredToasts,
  pushToast,
  switchToastView,
} from "../shared/toast_queue.js";
import type { ToastQueueState } from "../shared/toast_queue.js";
import { canSelectFanoutPeer } from "../shared/trust_state_view.js";
import type { TrustBackendState } from "../shared/trust_state_view.js";

import { DISCONNECTED_PORTAL_SNAPSHOT, PREVIEW_HOST_ENV } from "./bridge.js";

export type DesktopViewId =
  | "conversations"
  | "fanout"
  | "files"
  | "portal"
  | "settings";

export const MAX_FANOUT_RECIPIENTS = 10;

export type MaterialMode = "glass" | "balanced" | "solid";
export type ThemePreference = "system" | "light" | "dark";
export type ReducedMotionPreference = "auto" | "reduce";

export interface PeerEntry {
  readonly peerId: string;
  readonly deviceName: string;
  readonly addresses: readonly string[];
  readonly tcpPort: number;
  readonly trustState: Exclude<TrustBackendState, "StoreCorruptOrUnreadable">;
  readonly tier: ConnTier | null;
  readonly lastSeenMs: number;
  readonly pairingCode: string | null;
  readonly pinnedFingerprint: string | null;
  readonly receivedFingerprint: string | null;
  readonly mismatchPersistFailed: boolean;
  readonly alias?: string | null;
  readonly presence?: PeerPresence;
  readonly discoverySource?: DiscoverySource | null;
}

export type TransferPhase =
  | "Offering"
  | "Transferring"
  | "Verifying"
  | "PeerSaved"
  | "Failed"
  | "Cancelled"
  | "Rejected"
  | "Interrupted";

export interface TransferFileEntry {
  readonly index: number;
  readonly relPath: string;
  readonly size: string;
  readonly bytesDone: string;
  readonly progressRatio: number;
  readonly savedFinalName: string | null;
}

export interface TransferRecord {
  readonly sessionId: string;
  readonly peerId: string | null;
  readonly deviceName: string;
  readonly direction: "send" | "recv" | "web_recv";
  readonly rootName: string;
  readonly isDirectory: boolean;
  readonly totalFiles: number;
  readonly totalBytes: string;
  readonly phase: TransferPhase;
  readonly progressRatio: number;
  readonly savedCount: string;
  readonly failedCount: string;
  readonly incompleteCount: string;
  readonly errorCode: string | null;
  readonly decideDeadlineMs: string | null;
  readonly transferGeneration?: string | null;
  readonly files: readonly TransferFileEntry[];
  readonly expanded: boolean;
  readonly updatedAtMs: number;
  readonly transferStartedAtMs: number;
  readonly bytesDoneTotal: string;
}

export interface PendingChatRef {
  readonly peerId: string;
  readonly tempMsgId: string;
}

export interface ChatMessageEntry {
  readonly msgId: string;
  readonly peerId: string;
  readonly direction: "in" | "out";
  readonly body: string;
  readonly utcMs: string;
  readonly tier: ConnTier | null;
  readonly status: "sending" | "sent" | "delivered" | "duplicate" | "failed" | "received";
  readonly errorCode: string | null;
  readonly correlationId?: string | null;
  readonly statusNote?: string | null;
}

export interface SystemTimelineEvent {
  readonly id: string;
  readonly peerId: string;
  readonly timestampMs: number;
  readonly text: string;
  readonly tone: "neutral" | "warning" | "danger";
}

export interface SessionSavedFileRecord {
  readonly id: string;
  readonly fileName: string;
  readonly finalPath: string;
  readonly sizeBytes: string;
  readonly sourceKind: "peer" | "portal";
  readonly sourcePeerId: string | null;
  readonly sourceName: string;
  readonly savedAtMs: number;
  readonly isDirectory: boolean;
}

export interface InquiryPreviewState {
  readonly peerId: string;
  readonly deviceName: string;
  readonly addresses: readonly string[];
  readonly tcpPort: number;
  readonly source: "inquiry" | "card";
}

export interface PendingUnpairedSend {
  readonly peerId: string;
  readonly paths: readonly string[];
}

export interface OfflineSendProbeState {
  readonly kind: "chat" | "files";
  readonly body?: string;
  readonly paths?: readonly string[];
  readonly startedAtMs: number;
  readonly timedOut: boolean;
}

export interface RelayInviteNotice {
  readonly from: string;
  readonly relayAddr: string;
  readonly expiresAtMs: string;
}

export interface RelayHostState {
  readonly listening: boolean;
  readonly address: string | null;
  readonly expiresAtMs: string | null;
}

export interface PairingModalState {
  readonly peerId: string;
  readonly code: string;
}

export interface CoreErrorNotice {
  readonly code: string;
  readonly detail: string;
  readonly sessionId: string | null;
  readonly timestampMs: number;
}

export interface ShutdownMetrics {
  readonly stopAcceptMs: string;
  readonly netDrainMs: string;
  readonly storageDrainMs: string;
  readonly exitReadyMs: string;
  readonly orphanTasks: string;
}

export interface PeerTimelineCursorState {
  readonly hasMore: boolean;
  readonly nextBeforeMs: string | null;
  readonly nextBeforeKind: "chat" | "transfer" | null;
  readonly nextBeforeId: string | null;
  readonly loading: boolean;
}

export interface ReceivedFilesFilter {
  readonly query: string;
  readonly category: ReceivedFileCategory;
  readonly source: ReceivedFileSource;
  readonly peerId: string | null;
  readonly sort: ReceivedFileSort;
}

export interface IssuedRelayInvites {
  readonly sender: string | null;
  readonly receiver: string | null;
}

export const DEFAULT_PREFERENCES: PreferencesSnapshotValues = {
  receive_dir: null,
  resume_quota_bytes: "10737418240",
  resume_ttl_hours: 24,
  compat_publish_mode: false,
  material_mode: "auto",
  appearance: "system",
  motion: "auto",
  unknown_retention_path_policy: "block",
  notification_privacy: "hide_content",
  device_name: null,
  web_portal_enabled: false,
  web_portal_port: 8443,
  listen_port: null,
  presence_auto_refresh: true,
};

export interface DesktopState {
  readonly activeView: DesktopViewId;
  readonly hostEnv: HostEnv;
  readonly isPreview: boolean;
  readonly materialMode: MaterialMode;
  readonly themePreference: ThemePreference;
  readonly reducedMotionPreference: ReducedMotionPreference;
  readonly started: boolean;
  readonly deviceId: string | null;
  readonly listenPort: number | null;
  readonly historyAvailable: boolean;
  readonly trustStoreState: "healthy" | "corrupt_or_unreadable";
  readonly receiveDirSet: boolean;
  readonly receiveDirOverride: string | null;
  readonly peers: Readonly<Record<string, PeerEntry>>;
  readonly peerOrder: readonly string[];
  readonly selectedPeerForChat: string | null;
  readonly fanoutSelectedPeerIds: readonly string[];
  readonly pendingSources: readonly string[];
  readonly transfers: Readonly<Record<string, TransferRecord>>;
  readonly transferOrder: readonly string[];
  readonly chatMessagesByPeer: Readonly<Record<string, readonly ChatMessageEntry[]>>;
  readonly chatDraftsByPeer: Readonly<Record<string, string>>;
  readonly lastPendingChatMsgByPeer: Readonly<Record<string, string>>;
  readonly pendingChatByCorrelationId: Readonly<Record<string, PendingChatRef>>;
  readonly diagnosticReport: R3DiagnosticReport | null;
  readonly relayHost: RelayHostState;
  readonly relayInvites: readonly RelayInviteNotice[];
  readonly portal: PortalSnapshot;
  readonly portalSessionsAuthorized: number;
  readonly portalLastUploadNotice: string | null;
  readonly backupManifest: BackupManifest | null;
  readonly pairingModal: PairingModalState | null;
  readonly mismatchRevokePeerId: string | null;
  readonly httpCompatDialogOpen: boolean;
  readonly shuttingDown: boolean;
  readonly shutdownMetrics: ShutdownMetrics | null;
  readonly lastError: CoreErrorNotice | null;
  readonly persistentError: CoreErrorNotice | null;
  readonly toasts: ToastQueueState;
  readonly unreadChatCount: number;
  readonly discoveryListening: boolean | null;
  readonly discoveryPortIsDefault: boolean | null;
  readonly knownPeersTruncated: boolean;
  readonly lastInquiryFailure: { readonly address: string; readonly reason: InquiryFailReason } | null;
  readonly conversationsTab: "known" | "nearby";
  readonly inspectorOpen: boolean;
  readonly myDeviceSheetOpen: boolean;
  readonly lastRescanAtMs: number | null;
  readonly pendingUnpairedSend: PendingUnpairedSend | null;
  readonly offlineSendProbeByPeer: Readonly<Record<string, OfflineSendProbeState>>;
  readonly inquiryPreview: InquiryPreviewState | null;
  readonly systemEventsByPeer: Readonly<Record<string, readonly SystemTimelineEvent[]>>;
  readonly sessionSavedFiles: readonly SessionSavedFileRecord[];
  readonly preferences: PreferencesSnapshotValues;
  readonly preferencesLoaded: boolean;
  readonly recentConversations: readonly DtoRecentConversation[];
  readonly recentConversationsTruncated: boolean;
  readonly peerTimelineCursorByPeer: Readonly<Record<string, PeerTimelineCursorState>>;
  readonly receivedFiles: readonly DtoReceivedFile[];
  readonly receivedFilesTotalMatched: string;
  readonly receivedFilesHasMore: boolean;
  readonly receivedFilesNextCursor: { readonly sortKey: string | null; readonly itemId: string | null };
  readonly receivedFilesLoading: boolean;
  readonly receivedFilesAppending: boolean;
  readonly receivedFilesFilter: ReceivedFilesFilter;
  readonly issuedRelayInvites: IssuedRelayInvites;
  readonly historyDegradedNotice: { readonly key: string; readonly message: string } | null;
  readonly lastPresenceRefreshAtMs: number | null;
  readonly nowMs: number;
}

export function createInitialDesktopState(isPreview: boolean): DesktopState {
  const nowMs = Date.now();
  return {
    activeView: "conversations",
    hostEnv: PREVIEW_HOST_ENV,
    isPreview,
    materialMode: "solid",
    themePreference: "system",
    reducedMotionPreference: "auto",
    started: false,
    deviceId: null,
    listenPort: null,
    historyAvailable: false,
    trustStoreState: "healthy",
    receiveDirSet: false,
    receiveDirOverride: null,
    peers: {},
    peerOrder: [],
    selectedPeerForChat: null,
    fanoutSelectedPeerIds: [],
    pendingSources: [],
    transfers: {},
    transferOrder: [],
    chatMessagesByPeer: {},
    chatDraftsByPeer: {},
    lastPendingChatMsgByPeer: {},
    pendingChatByCorrelationId: {},
    diagnosticReport: null,
    relayHost: { listening: false, address: null, expiresAtMs: null },
    relayInvites: [],
    portal: DISCONNECTED_PORTAL_SNAPSHOT,
    portalSessionsAuthorized: 0,
    portalLastUploadNotice: null,
    backupManifest: null,
    pairingModal: null,
    mismatchRevokePeerId: null,
    httpCompatDialogOpen: false,
    shuttingDown: false,
    shutdownMetrics: null,
    lastError: null,
    persistentError: null,
    toasts: createToastQueue("conversations"),
    unreadChatCount: 0,
    discoveryListening: null,
    discoveryPortIsDefault: null,
    knownPeersTruncated: false,
    lastInquiryFailure: null,
    conversationsTab: "known",
    inspectorOpen: false,
    myDeviceSheetOpen: false,
    lastRescanAtMs: null,
    pendingUnpairedSend: null,
    offlineSendProbeByPeer: {},
    inquiryPreview: null,
    systemEventsByPeer: {},
    sessionSavedFiles: [],
    preferences: DEFAULT_PREFERENCES,
    preferencesLoaded: false,
    recentConversations: [],
    recentConversationsTruncated: false,
    peerTimelineCursorByPeer: {},
    receivedFiles: [],
    receivedFilesTotalMatched: "0",
    receivedFilesHasMore: false,
    receivedFilesNextCursor: { sortKey: null, itemId: null },
    receivedFilesLoading: false,
    receivedFilesAppending: false,
    receivedFilesFilter: {
      query: "",
      category: "all",
      source: "all",
      peerId: null,
      sort: "time_desc",
    },
    issuedRelayInvites: { sender: null, receiver: null },
    historyDegradedNotice: null,
    lastPresenceRefreshAtMs: null,
    nowMs,
  };
}

export type DesktopAction =
  | { readonly type: "SET_VIEW"; readonly view: DesktopViewId }
  | { readonly type: "SET_HOST_ENV"; readonly env: HostEnv; readonly isPreview: boolean }
  | { readonly type: "SET_PORTAL_SNAPSHOT"; readonly snapshot: PortalSnapshot }
  | { readonly type: "SET_MATERIAL"; readonly mode: MaterialMode }
  | { readonly type: "SET_THEME"; readonly theme: ThemePreference }
  | { readonly type: "SET_REDUCED_MOTION"; readonly pref: ReducedMotionPreference }
  | { readonly type: "SET_COMPAT_PUBLISH_MODE"; readonly enabled: boolean }
  | { readonly type: "SET_RECEIVE_DIR_LOCAL"; readonly path: string }
  | { readonly type: "SET_BACKUP_MANIFEST"; readonly manifest: BackupManifest }
  | { readonly type: "SELECT_CHAT_PEER"; readonly peerId: string | null }
  | { readonly type: "SET_CHAT_DRAFT"; readonly peerId: string; readonly draft: string }
  | {
      readonly type: "ADD_LOCAL_CHAT_SENDING";
      readonly peerId: string;
      readonly body: string;
      readonly tier: ConnTier | null;
      readonly correlationId?: string;
    }
  | { readonly type: "TOGGLE_FANOUT_PEER"; readonly peerId: string }
  | { readonly type: "SELECT_FIRST_TEN_FANOUT" }
  | { readonly type: "CLEAR_FANOUT" }
  | { readonly type: "ADD_PENDING_SOURCES"; readonly paths: readonly string[] }
  | { readonly type: "REMOVE_PENDING_SOURCE"; readonly path: string }
  | { readonly type: "CLEAR_PENDING_SOURCES" }
  | { readonly type: "TOGGLE_TRANSFER_EXPAND"; readonly sessionId: string }
  | { readonly type: "CLEAR_FINISHED_TRANSFERS" }
  | { readonly type: "SET_HTTP_COMPAT_DIALOG"; readonly open: boolean }
  | { readonly type: "SET_PAIRING_MODAL"; readonly modal: PairingModalState | null }
  | { readonly type: "SET_MISMATCH_REVOKE_PEER"; readonly peerId: string | null }
  | { readonly type: "SET_PEER_TIER_HINT"; readonly peerId: string; readonly tier: ConnTier }
  | { readonly type: "PUSH_TOAST"; readonly id: string; readonly message: string; readonly tone?: "info" | "success" | "warning" | "danger" }
  | { readonly type: "DISMISS_TOAST"; readonly id: string }
  | { readonly type: "TICK_CLOCK"; readonly nowMs: number }
  | { readonly type: "SET_CONVERSATIONS_TAB"; readonly tab: "known" | "nearby" }
  | { readonly type: "SET_INSPECTOR_OPEN"; readonly open: boolean }
  | { readonly type: "SET_MY_DEVICE_SHEET"; readonly open: boolean }
  | { readonly type: "MARK_RESCAN_TRIGGERED"; readonly atMs: number }
  | { readonly type: "SET_INQUIRY_PREVIEW"; readonly preview: InquiryPreviewState | null }
  | { readonly type: "SET_PENDING_UNPAIRED_SEND"; readonly pending: PendingUnpairedSend | null }
  | {
      readonly type: "START_OFFLINE_SEND_PROBE";
      readonly peerId: string;
      readonly kind: "chat" | "files";
      readonly body?: string;
      readonly paths?: readonly string[];
    }
  | { readonly type: "MARK_OFFLINE_SEND_FAILED"; readonly peerId: string; readonly statusNote?: string }
  | { readonly type: "CLEAR_OFFLINE_SEND_PROBE"; readonly peerId: string }
  | { readonly type: "ADD_LOCAL_CHAT_FAILED"; readonly peerId: string; readonly body: string; readonly statusNote: string }
  | { readonly type: "REMOVE_SESSION_SAVED_FILE"; readonly id: string }
  | { readonly type: "SET_RECEIVED_FILES_FILTER"; readonly patch: Partial<ReceivedFilesFilter> }
  | { readonly type: "SET_RECEIVED_FILES_LOADING"; readonly loading: boolean; readonly append?: boolean }
  | { readonly type: "SET_PEER_TIMELINE_LOADING"; readonly peerId: string; readonly loading: boolean }
  | { readonly type: "MARK_PRESENCE_REFRESH_TRIGGERED"; readonly atMs: number }
  | { readonly type: "CLEAR_ISSUED_RELAY_INVITES" }
  | { readonly type: "CLEAR_HISTORY_DEGRADED_NOTICE" }
  | { readonly type: "CORE_EVENT"; readonly event: CoreEvent };

export function connTierEnumToNumber(
  tier: R3DiagnosticReport["selectedTier"],
): ConnTier {
  switch (tier) {
    case "Tier0Direct":
      return 0;
    case "Tier1HolePunch":
      return 1;
    case "Tier2PeerRelay":
      return 2;
    case "Tier3ServerRelay":
      return 3;
    case "Tier4Unreachable":
      return 4;
  }
}

export function peerToDtoTarget(peer: PeerEntry): DtoTarget {
  return {
    peer_id: peer.peerId,
    addresses: [...peer.addresses],
    tcp_port: peer.tcpPort,
  };
}

export function formatErrorCopy(code: string): string {
  const entry = resolveErrorCatalogEntry(code);
  if (entry !== undefined) {
    return entry.zhMessage;
  }
  return "操作未完成，请稍后重试或复制排查信息。";
}

export function parseMsString(value: string | null | undefined): number | null {
  if (value === null || value === undefined || value.length === 0) {
    return null;
  }
  try {
    const num = Number(BigInt(value));
    return Number.isFinite(num) ? num : null;
  } catch {
    return null;
  }
}

function sanitizeDisplayLabel(value: string): string {
  return value.replace(/\s*·\s*/g, " ").replace(/\s{2,}/g, " ").trim();
}

export function getPeerDisplayName(state: DesktopState, peerId: string | null): string {
  if (peerId === null) {
    return "未知设备";
  }
  const found = state.peers[peerId];
  if (found === undefined) {
    return "未命名设备";
  }
  const alias = found.alias?.trim() ?? "";
  if (alias.length > 0) {
    return sanitizeDisplayLabel(alias);
  }
  return found.deviceName.trim().length > 0 ? sanitizeDisplayLabel(found.deviceName) : "未命名设备";
}

export function getPeerDisplayLabel(
  peer: PeerEntry,
  allPeers: Readonly<Record<string, PeerEntry>>,
): string {
  const alias = peer.alias?.trim() ?? "";
  const rawName = alias.length > 0 ? alias : peer.deviceName.trim() || "未命名设备";
  const baseName = sanitizeDisplayLabel(rawName);
  const hasDuplicate = Object.values(allPeers).some((other) => {
    if (other.peerId === peer.peerId) {
      return false;
    }
    const otherAlias = other.alias?.trim() ?? "";
    const otherName = otherAlias.length > 0 ? otherAlias : other.deviceName.trim() || "未命名设备";
    return otherName === baseName;
  });
  if (hasDuplicate && peer.addresses.length > 0 && peer.addresses[0] !== undefined) {
    return `${baseName}（${peer.addresses[0]}）`;
  }
  return baseName;
}

function appendSystemEvent(
  map: Readonly<Record<string, readonly SystemTimelineEvent[]>>,
  peerId: string,
  event: SystemTimelineEvent,
): Readonly<Record<string, readonly SystemTimelineEvent[]>> {
  const existing = map[peerId] ?? [];
  if (existing.some((item) => item.id === event.id)) {
    return map;
  }
  return {
    ...map,
    [peerId]: [...existing, event],
  };
}

function joinReceivePath(baseDir: string | null, fileName: string): string {
  if (baseDir === null || baseDir.trim().length === 0) {
    return fileName;
  }
  const trimmed = baseDir.trim();
  const sep = trimmed.includes("\\") ? "\\" : "/";
  const normalized = trimmed.endsWith("/") || trimmed.endsWith("\\") ? trimmed.slice(0, -1) : trimmed;
  return `${normalized}${sep}${fileName}`;
}

function assertNever(x: never): never {
  throw new Error(`Unhandled CoreEvent variant: ${String(x)}`);
}

function upsertPeer(
  state: DesktopState,
  peerId: string,
  updater: (existing: PeerEntry | undefined) => PeerEntry,
): { peers: Readonly<Record<string, PeerEntry>>; peerOrder: readonly string[] } {
  const existing = state.peers[peerId];
  const next = updater(existing);
  const peerOrder = state.peerOrder.includes(peerId)
    ? state.peerOrder
    : [...state.peerOrder, peerId];
  return {
    peers: { ...state.peers, [peerId]: next },
    peerOrder,
  };
}

let nextLocalChatSeq = 0;

function isTerminalTransferPhase(phase: TransferPhase): boolean {
  return (
    phase === "PeerSaved" ||
    phase === "Cancelled" ||
    phase === "Rejected" ||
    phase === "Failed"
  );
}

function removePendingCorrelationForMsg(
  pendingByCid: Readonly<Record<string, PendingChatRef>>,
  tempMsgId: string,
): Readonly<Record<string, PendingChatRef>> {
  let changed = false;
  const next: Record<string, PendingChatRef> = {};
  for (const [cid, ref] of Object.entries(pendingByCid)) {
    if (ref.tempMsgId === tempMsgId) {
      changed = true;
    } else {
      next[cid] = ref;
    }
  }
  return changed ? next : pendingByCid;
}

function updateLastPendingAfterConsume(
  lastByPeer: Readonly<Record<string, string>>,
  peerId: string,
  consumedTempMsgId: string,
  updatedList: readonly ChatMessageEntry[] | undefined,
): Readonly<Record<string, string>> {
  if (lastByPeer[peerId] !== consumedTempMsgId) {
    return lastByPeer;
  }
  let fallbackId: string | null = null;
  if (updatedList !== undefined) {
    for (let i = updatedList.length - 1; i >= 0; i -= 1) {
      const msg = updatedList[i];
      if (msg !== undefined && msg.direction === "out" && msg.status === "sending") {
        fallbackId = msg.msgId;
        break;
      }
    }
  }
  if (fallbackId !== null) {
    return { ...lastByPeer, [peerId]: fallbackId };
  }
  const { [peerId]: _removed, ...rest } = lastByPeer;
  return rest;
}

function resolvePendingChatAck(
  state: DesktopState,
  peerId: string,
  tempMsgId: string,
  serverMsgId: string,
  consumedCorrelationId?: string,
): DesktopState {
  const list = state.chatMessagesByPeer[peerId];
  if (list === undefined || !list.some((m) => m.msgId === tempMsgId && m.status === "sending")) {
    return state;
  }
  const updatedList = list.map((message) =>
    message.msgId === tempMsgId
      ? { ...message, msgId: serverMsgId, status: "sent" as const }
      : message,
  );
  let remainingByCid: Readonly<Record<string, PendingChatRef>> = state.pendingChatByCorrelationId;
  if (consumedCorrelationId !== undefined) {
    const { [consumedCorrelationId]: _cid, ...restCid } = remainingByCid;
    remainingByCid = restCid;
  }
  remainingByCid = removePendingCorrelationForMsg(remainingByCid, tempMsgId);
  return {
    ...state,
    chatMessagesByPeer: {
      ...state.chatMessagesByPeer,
      [peerId]: updatedList,
    },
    lastPendingChatMsgByPeer: updateLastPendingAfterConsume(
      state.lastPendingChatMsgByPeer,
      peerId,
      tempMsgId,
      updatedList,
    ),
    pendingChatByCorrelationId: remainingByCid,
  };
}

function countPendingOutgoingMessages(
  chatMessagesByPeer: Readonly<Record<string, readonly ChatMessageEntry[]>>,
): number {
  let count = 0;
  for (const list of Object.values(chatMessagesByPeer)) {
    for (const msg of list) {
      if (msg.direction === "out" && msg.status === "sending") {
        count += 1;
      }
    }
  }
  return count;
}

function makeDefaultPeer(peerId: string, nowMs: number): PeerEntry {
  return {
    peerId,
    deviceName: "未命名设备",
    addresses: [],
    tcpPort: 0,
    trustState: "Untrusted",
    tier: null,
    lastSeenMs: nowMs,
    pairingCode: null,
    pinnedFingerprint: null,
    receivedFingerprint: null,
    mismatchPersistFailed: false,
  };
}

function applyCoreEvent(state: DesktopState, event: CoreEvent): DesktopState {
  const nowMs = state.nowMs;

  switch (event.type) {
    case "started": {
      const persistentError = event.trust_store_state === "corrupt_or_unreadable"
        ? {
            code: "StoreCorruptOrUnreadable",
            detail: formatErrorCopy("StoreCorruptOrUnreadable"),
            sessionId: null,
            timestampMs: nowMs,
          }
        : state.persistentError;
      return {
        ...state,
        started: true,
        deviceId: event.device_id,
        listenPort: event.listen_port,
        historyAvailable: event.history_available,
        trustStoreState: event.trust_store_state,
        receiveDirSet: event.receive_dir_set,
        persistentError,
      };
    }

    case "peer_discovered": {
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        const addrs = base.addresses.includes(event.address)
          ? base.addresses
          : [...base.addresses, event.address].slice(0, 16);
        return {
          ...base,
          deviceName: event.device_name || base.deviceName,
          addresses: addrs,
          tcpPort: event.tcp_port,
          lastSeenMs: nowMs,
          discoverySource: event.source ?? base.discoverySource ?? null,
        };
      });
      const isInquiryCandidate =
        event.source === "inquiry" || state.inquiryPreview?.peerId === event.peer_id;
      const nextPreview: InquiryPreviewState | null =
        isInquiryCandidate && (state.peers[event.peer_id]?.trustState ?? "Untrusted") !== "Trusted"
          ? {
              peerId: event.peer_id,
              deviceName: event.device_name || "未命名设备",
              addresses: [event.address],
              tcpPort: event.tcp_port,
              source: state.inquiryPreview?.peerId === event.peer_id ? state.inquiryPreview.source : "inquiry",
            }
          : state.inquiryPreview;
      return {
        ...state,
        ...updated,
        inquiryPreview: nextPreview,
      };
    }

    case "trust_changed": {
      const clearMismatch = event.visual_state !== "MismatchLocked";
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        return {
          ...base,
          trustState: event.visual_state,
          pairingCode: event.visual_state === "Pending" ? base.pairingCode : null,
          pinnedFingerprint: clearMismatch ? null : base.pinnedFingerprint,
          receivedFingerprint: clearMismatch ? null : base.receivedFingerprint,
          mismatchPersistFailed: clearMismatch ? false : base.mismatchPersistFailed,
        };
      });
      const shouldClosePairing =
        event.visual_state !== "Pending" && state.pairingModal?.peerId === event.peer_id;
      const shouldToastDanger = event.visual_state === "MismatchLocked";
      let nextSystemEvents = state.systemEventsByPeer;
      if (event.visual_state === "Revoked") {
        nextSystemEvents = appendSystemEvent(nextSystemEvents, event.peer_id, {
          id: `sys-revoked-${event.peer_id}-${nowMs}`,
          peerId: event.peer_id,
          timestampMs: nowMs,
          text: "已解除配对",
          tone: "warning",
        });
      } else if (event.visual_state === "MismatchLocked") {
        nextSystemEvents = appendSystemEvent(nextSystemEvents, event.peer_id, {
          id: `sys-mismatch-${event.peer_id}-${nowMs}`,
          peerId: event.peer_id,
          timestampMs: nowMs,
          text: "身份不一致，已暂停互传",
          tone: "danger",
        });
      }
      return {
        ...state,
        ...updated,
        systemEventsByPeer: nextSystemEvents,
        pairingModal: shouldClosePairing ? null : state.pairingModal,
        toasts: shouldToastDanger
          ? pushToast(
              state.toasts,
              {
                id: `mismatch-${event.peer_id}`,
                message: "对方身份与上次配对不一致，已暂停互传",
                tone: "danger",
              },
              nowMs,
            )
          : state.toasts,
      };
    }

    case "trust_mismatch_detected": {
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        return {
          ...base,
          trustState: "MismatchLocked",
          pairingCode: null,
          pinnedFingerprint: event.pinned_fingerprint,
          receivedFingerprint: event.received_fingerprint,
          mismatchPersistFailed: event.persist_failed,
          lastSeenMs: nowMs,
        };
      });
      const shouldClosePairing = state.pairingModal?.peerId === event.peer_id;
      const persistNotice: CoreErrorNotice | null = event.persist_failed
        ? {
            code: "TrustMismatchPersistFailed",
            detail: formatErrorCopy("TrustMismatchPersistFailed"),
            sessionId: null,
            timestampMs: nowMs,
          }
        : null;
      const nextSystemEvents = appendSystemEvent(state.systemEventsByPeer, event.peer_id, {
        id: `sys-mismatch-det-${event.peer_id}-${event.received_fingerprint.slice(0, 8)}`,
        peerId: event.peer_id,
        timestampMs: nowMs,
        text: "对方身份与上次配对不一致，已断开并暂停互传",
        tone: "danger",
      });
      return {
        ...state,
        ...updated,
        systemEventsByPeer: nextSystemEvents,
        pairingModal: shouldClosePairing ? null : state.pairingModal,
        trustStoreState: event.persist_failed ? "corrupt_or_unreadable" : state.trustStoreState,
        lastError: persistNotice ?? state.lastError,
        persistentError: persistNotice ?? state.persistentError,
        toasts: pushToast(
          state.toasts,
          {
            id: `mismatch-${event.peer_id}`,
            message: event.persist_failed
              ? "对方身份不一致，且锁定记录未能保存，请先检查本地存储"
              : "对方身份与上次配对不一致，已暂停互传",
            tone: "danger",
          },
          nowMs,
        ),
      };
    }

    case "peer_connection_changed": {
      const nextTier: ConnTier | null =
        !event.connected || event.path_tier === null
          ? null
          : connTierEnumToNumber(event.path_tier);
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        return {
          ...base,
          tier: nextTier,
          presence: event.connected ? "online" : base.presence,
          lastSeenMs: nowMs,
        };
      });
      let nextProbes = state.offlineSendProbeByPeer;
      if (event.connected && Object.hasOwn(nextProbes, event.peer_id)) {
        const { [event.peer_id]: _cleared, ...rest } = nextProbes;
        nextProbes = rest;
      }
      const nextSystemEvents =
        event.connected && (nextTier === 2 || nextTier === 3)
          ? appendSystemEvent(state.systemEventsByPeer, event.peer_id, {
              id: `sys-relay-${event.peer_id}-${nextTier}`,
              peerId: event.peer_id,
              timestampMs: nowMs,
              text: "当前经中继连接，仅支持传文件",
              tone: "warning",
            })
          : state.systemEventsByPeer;
      return {
        ...state,
        ...updated,
        offlineSendProbeByPeer: nextProbes,
        systemEventsByPeer: nextSystemEvents,
      };
    }

    case "pairing_code": {
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        return {
          ...base,
          trustState: base.trustState === "MismatchLocked" ? base.trustState : "Pending",
          pairingCode: event.code,
        };
      });
      return {
        ...state,
        ...updated,
        pairingModal: { peerId: event.peer_id, code: event.code },
      };
    }

    case "pairing_completed": {
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        return {
          ...base,
          trustState: "Trusted",
          pairingCode: null,
          pinnedFingerprint: null,
          receivedFingerprint: null,
          mismatchPersistFailed: false,
        };
      });
      const nextSystemEvents = appendSystemEvent(state.systemEventsByPeer, event.peer_id, {
        id: `sys-paired-${event.peer_id}`,
        peerId: event.peer_id,
        timestampMs: nowMs,
        text: "已配对，可以开始互传文件",
        tone: "neutral",
      });
      return {
        ...state,
        ...updated,
        selectedPeerForChat: state.selectedPeerForChat ?? event.peer_id,
        inquiryPreview:
          state.inquiryPreview?.peerId === event.peer_id ? null : state.inquiryPreview,
        systemEventsByPeer: nextSystemEvents,
        pairingModal:
          state.pairingModal?.peerId === event.peer_id ? null : state.pairingModal,
        toasts: pushToast(
          state.toasts,
          { id: `pair-ok-${event.peer_id}`, message: "配对完成，可以开始互传文件", tone: "success" },
          nowMs,
        ),
      };
    }

    case "pairing_failed": {
      const retryNote =
        event.retry_in_ms !== undefined
          ? `（请等待约 ${Math.ceil(Number(BigInt(event.retry_in_ms)) / 1000)} 秒）`
          : "";
      return {
        ...state,
        pairingModal:
          event.peer_id !== null && state.pairingModal?.peerId === event.peer_id
            ? null
            : state.pairingModal,
        lastError: {
          code: event.code,
          detail: `${formatErrorCopy(event.code)}${retryNote}`,
          sessionId: null,
          timestampMs: nowMs,
        },
        toasts: pushToast(
          state.toasts,
          {
            id: `pair-fail-${event.code}`,
            message: `配对失败：${formatErrorCopy(event.code)}${retryNote}`,
            tone: "warning",
          },
          nowMs,
        ),
      };
    }

    case "transfer_offered": {
      const files: TransferFileEntry[] = event.files.map((f: DtoFile) => ({
        index: f.index,
        relPath: f.rel_path,
        size: f.size,
        bytesDone: "0",
        progressRatio: 0,
        savedFinalName: null,
      }));
      const record: TransferRecord = {
        sessionId: event.session_id,
        peerId: event.peer_id,
        deviceName: event.device_name,
        direction: "recv",
        rootName: event.root_name,
        isDirectory: event.is_directory,
        totalFiles: event.total_files,
        totalBytes: event.total_bytes,
        phase: "Offering",
        progressRatio: 0,
        savedCount: "0",
        failedCount: "0",
        incompleteCount: String(event.total_files),
        errorCode: null,
        decideDeadlineMs: event.decide_deadline_ms,
        files,
        expanded: false,
        updatedAtMs: nowMs,
        transferStartedAtMs: nowMs,
        bytesDoneTotal: "0",
      };
      const transferOrder = [
        event.session_id,
        ...state.transferOrder.filter((id) => id !== event.session_id),
      ];
      return {
        ...state,
        transfers: { ...state.transfers, [event.session_id]: record },
        transferOrder,
        toasts: pushToast(
          state.toasts,
          {
            id: `offer-${event.session_id}`,
            message: `收到来自 ${event.device_name} 的传输请求`,
            tone: "info",
          },
          nowMs,
        ),
      };
    }

    case "transfer_started": {
      const existing = state.transfers[event.session_id];
      if (existing !== undefined && isTerminalTransferPhase(existing.phase)) {
        return state;
      }
      if (
        existing !== undefined &&
        existing.direction === "recv" &&
        existing.phase === "Offering"
      ) {
        return state;
      }
      if (
        existing !== undefined &&
        existing.transferGeneration !== null &&
        existing.transferGeneration !== undefined
      ) {
        const prevGen = BigInt(existing.transferGeneration);
        const nextGen = BigInt(event.transfer_generation);
        if (nextGen < prevGen) {
          return state;
        }
        if (nextGen === prevGen && existing.phase !== "Offering") {
          return state;
        }
      }
      const files: TransferFileEntry[] = event.files.map((f: DtoFile) => ({
        index: f.index,
        relPath: f.rel_path,
        size: f.size,
        bytesDone: "0",
        progressRatio: 0,
        savedFinalName: null,
      }));
      const record: TransferRecord = {
        sessionId: event.session_id,
        peerId: event.peer_id,
        deviceName: event.device_name,
        direction: "send",
        rootName: event.root_name,
        isDirectory: event.is_directory,
        totalFiles: event.total_files,
        totalBytes: event.total_bytes,
        phase: "Transferring",
        progressRatio: 0,
        savedCount: "0",
        failedCount: "0",
        incompleteCount: String(event.total_files),
        errorCode: null,
        decideDeadlineMs: null,
        transferGeneration: event.transfer_generation,
        files,
        expanded: false,
        updatedAtMs: nowMs,
        transferStartedAtMs: nowMs,
        bytesDoneTotal: "0",
      };
      const transferOrder = [
        event.session_id,
        ...state.transferOrder.filter((id) => id !== event.session_id),
      ];
      return {
        ...state,
        transfers: { ...state.transfers, [event.session_id]: record },
        transferOrder,
      };
    }

    case "transfer_progress": {
      const existing = state.transfers[event.session_id];
      if (existing === undefined) {
        return state;
      }
      // Guard terminal state against late progress callbacks (generation/terminal integrity).
      if (isTerminalTransferPhase(existing.phase)) {
        return state;
      }
      const ratio = ratioFromDecimalStrings(event.bytes_done, event.bytes_total);
      const nextFiles = existing.files.map((f) =>
        f.index === event.file_index
          ? { ...f, bytesDone: event.bytes_done, progressRatio: ratio }
          : f,
      );
      const avgRatio =
        nextFiles.length > 0
          ? nextFiles.reduce((acc, f) => acc + f.progressRatio, 0) / nextFiles.length
          : ratio;
      const nextPhase: TransferPhase =
        ratio >= 1 && existing.totalFiles > 0 ? "Verifying" : "Transferring";
      const nextBytesTotal = nextFiles.reduce((acc, f) => acc + BigInt(f.bytesDone), 0n).toString();
      const isFreshWindow =
        existing.bytesDoneTotal === undefined ||
        BigInt(nextBytesTotal) < BigInt(existing.bytesDoneTotal) ||
        nowMs - existing.transferStartedAtMs > 15_000;
      return {
        ...state,
        transfers: {
          ...state.transfers,
          [event.session_id]: {
            ...existing,
            phase: nextPhase,
            progressRatio: Math.max(existing.progressRatio, Math.min(1, avgRatio)),
            files: nextFiles,
            updatedAtMs: nowMs,
            transferStartedAtMs: isFreshWindow ? nowMs : existing.transferStartedAtMs,
            bytesDoneTotal: nextBytesTotal,
          },
        },
      };
    }

    case "transfer_item_saved": {
      const existing = state.transfers[event.session_id];
      if (existing === undefined) {
        return state;
      }
      if (
        existing.phase === "PeerSaved" ||
        existing.phase === "Cancelled" ||
        existing.phase === "Rejected" ||
        existing.phase === "Failed"
      ) {
        return state;
      }
      const nextFiles = existing.files.map((f) =>
        f.index === event.file_index
          ? { ...f, savedFinalName: event.final_name, progressRatio: 1, bytesDone: f.size }
          : f,
      );
      const savedTotal = nextFiles.filter((f) => f.savedFinalName !== null).length;
      const incompleteTotal = Math.max(0, existing.totalFiles - savedTotal);
      let nextSavedFiles = state.sessionSavedFiles;
      if (existing.direction === "recv" || existing.direction === "web_recv") {
        const fileId = `${event.session_id}:${event.file_index}`;
        if (!nextSavedFiles.some((f) => f.id === fileId)) {
          const matchedFile = existing.files.find((f) => f.index === event.file_index);
          const dirBase = state.receiveDirOverride ?? state.hostEnv.receive_dir;
          nextSavedFiles = [
            {
              id: fileId,
              fileName: event.final_name,
              finalPath: joinReceivePath(dirBase, event.final_name),
              sizeBytes: matchedFile?.size ?? "0",
              sourceKind: existing.direction === "web_recv" ? "portal" : "peer",
              sourcePeerId: existing.peerId,
              sourceName:
                existing.direction === "web_recv"
                  ? "手机传文件"
                  : getPeerDisplayName(state, existing.peerId),
              savedAtMs: nowMs,
              isDirectory: existing.isDirectory,
            },
            ...nextSavedFiles,
          ];
        }
      }
      return {
        ...state,
        sessionSavedFiles: nextSavedFiles,
        transfers: {
          ...state.transfers,
          [event.session_id]: {
            ...existing,
            phase: "Verifying",
            savedCount: String(savedTotal),
            incompleteCount: String(incompleteTotal),
            files: nextFiles,
            updatedAtMs: nowMs,
          },
        },
      };
    }

    case "transfer_finished": {
      const existing = state.transfers[event.session_id];
      if (
        existing !== undefined &&
        (existing.phase === "PeerSaved" ||
          existing.phase === "Cancelled" ||
          existing.phase === "Rejected" ||
          existing.phase === "Failed")
      ) {
        return state;
      }
      const base: TransferRecord = existing ?? {
        sessionId: event.session_id,
        peerId: event.peer_id,
        deviceName: getPeerDisplayName(state, event.peer_id),
        direction: event.direction,
        rootName: `会话 ${event.session_id.slice(0, 8)}`,
        isDirectory: false,
        totalFiles: Number(event.saved) + Number(event.failed) + Number(event.incomplete),
        totalBytes: "0",
        phase: event.terminal_state,
        progressRatio: event.terminal_state === "PeerSaved" ? 1 : 0,
        savedCount: event.saved,
        failedCount: event.failed,
        incompleteCount: event.incomplete,
        errorCode: event.error_code,
        decideDeadlineMs: null,
        files: [],
        expanded: false,
        updatedAtMs: nowMs,
        transferStartedAtMs: nowMs,
        bytesDoneTotal: "0",
      };
      const updated: TransferRecord = {
        ...base,
        peerId: event.peer_id ?? base.peerId,
        direction: event.direction,
        phase: event.terminal_state,
        progressRatio: event.terminal_state === "PeerSaved" ? 1 : base.progressRatio,
        savedCount: event.saved,
        failedCount: event.failed,
        incompleteCount: event.incomplete,
        errorCode: event.error_code,
        updatedAtMs: nowMs,
      };
      const transferOrder = state.transferOrder.includes(event.session_id)
        ? state.transferOrder
        : [event.session_id, ...state.transferOrder];
      return {
        ...state,
        transfers: { ...state.transfers, [event.session_id]: updated },
        transferOrder,
      };
    }

    case "transfer_interrupted": {
      const existing = state.transfers[event.session_id];
      if (existing === undefined) {
        return state;
      }
      if (
        existing.phase === "PeerSaved" ||
        existing.phase === "Cancelled" ||
        existing.phase === "Rejected" ||
        existing.phase === "Failed"
      ) {
        return state;
      }
      return {
        ...state,
        transfers: {
          ...state.transfers,
          [event.session_id]: {
            ...existing,
            phase: "Interrupted",
            updatedAtMs: nowMs,
          },
        },
      };
    }

    case "chat_received": {
      const list = state.chatMessagesByPeer[event.peer_id] ?? [];
      if (list.some((m) => m.msgId === event.msg_id)) {
        return state;
      }
      const peerTier: ConnTier | null = state.peers[event.peer_id]?.tier ?? null;
      const entry: ChatMessageEntry = {
        msgId: event.msg_id,
        peerId: event.peer_id,
        direction: "in",
        body: event.body,
        utcMs: event.utc_ms,
        tier: peerTier,
        status: "received",
        errorCode: null,
      };
      const isViewingThisPeer =
        state.activeView === "conversations" && state.selectedPeerForChat === event.peer_id;
      return {
        ...state,
        chatMessagesByPeer: {
          ...state.chatMessagesByPeer,
          [event.peer_id]: [...list, entry],
        },
        unreadChatCount: isViewingThisPeer ? state.unreadChatCount : state.unreadChatCount + 1,
      };
    }

    case "chat_sent": {
      // 1) Preferred DEC-023 path: match exact correlation_id, fail-closed on prototype keys or peer_id disagreement.
      if (event.correlation_id !== undefined) {
        if (!Object.hasOwn(state.pendingChatByCorrelationId, event.correlation_id)) {
          return state;
        }
        const ref = state.pendingChatByCorrelationId[event.correlation_id];
        if (ref === undefined) {
          return state;
        }
        if (event.peer_id !== undefined && event.peer_id !== ref.peerId) {
          return state;
        }
        return resolvePendingChatAck(
          state,
          ref.peerId,
          ref.tempMsgId,
          event.msg_id,
          event.correlation_id,
        );
      }

      // 2) Secondary DEC-023 path: match peer_id only against that peer's pending send.
      if (event.peer_id !== undefined) {
        const pendingId = state.lastPendingChatMsgByPeer[event.peer_id];
        if (pendingId === undefined) {
          return state;
        }
        return resolvePendingChatAck(state, event.peer_id, pendingId, event.msg_id);
      }

      // 3) Legacy v1 fallback: resolve only a globally unique pending send across all peers.
      const pendingEntries = Object.entries(state.lastPendingChatMsgByPeer).filter(
        ([peerId, pendingId]) =>
          state.chatMessagesByPeer[peerId]?.some(
            (message) => message.msgId === pendingId && message.status === "sending",
          ) === true,
      );
      if (pendingEntries.length !== 1) {
        return state;
      }
      if (countPendingOutgoingMessages(state.chatMessagesByPeer) !== 1) {
        return state;
      }
      const pendingPeer = pendingEntries[0];
      if (pendingPeer === undefined) {
        return state;
      }
      const [peerId, pendingId] = pendingPeer;
      return resolvePendingChatAck(state, peerId, pendingId, event.msg_id);
    }

    case "chat_delivered": {
      const nextByPeer: Record<string, readonly ChatMessageEntry[]> = {};
      for (const [peerId, list] of Object.entries(state.chatMessagesByPeer)) {
        nextByPeer[peerId] = list.map((m) =>
          m.msgId === event.msg_id
            ? { ...m, status: event.status === "Delivered" ? "delivered" : "duplicate" }
            : m,
        );
      }
      return {
        ...state,
        chatMessagesByPeer: nextByPeer,
      };
    }

    case "chat_failed": {
      const nextByPeer: Record<string, readonly ChatMessageEntry[]> = {};
      let nextLastPending = state.lastPendingChatMsgByPeer;
      let nextPendingByCid = state.pendingChatByCorrelationId;
      if (event.msg_id !== null) {
        for (const [peerId, list] of Object.entries(state.chatMessagesByPeer)) {
          let matched = false;
          const updatedList = list.map((m) => {
            if (m.msgId === event.msg_id) {
              matched = true;
              return { ...m, status: "failed" as const, errorCode: event.code };
            }
            return m;
          });
          nextByPeer[peerId] = updatedList;
          if (matched) {
            nextLastPending = updateLastPendingAfterConsume(
              nextLastPending,
              peerId,
              event.msg_id,
              updatedList,
            );
            nextPendingByCid = removePendingCorrelationForMsg(nextPendingByCid, event.msg_id);
          }
        }
      } else if (countPendingOutgoingMessages(state.chatMessagesByPeer) === 1) {
        // Unattributed failure: mark pending only when globally unique so unrelated peers stay intact.
        for (const [peerId, list] of Object.entries(state.chatMessagesByPeer)) {
          nextByPeer[peerId] = list.map((m) =>
            m.direction === "out" && m.status === "sending"
              ? { ...m, status: "failed" as const, errorCode: event.code }
              : m,
          );
        }
        nextLastPending = {};
        nextPendingByCid = {};
      } else {
        Object.assign(nextByPeer, state.chatMessagesByPeer);
      }
      return {
        ...state,
        chatMessagesByPeer: nextByPeer,
        lastPendingChatMsgByPeer: nextLastPending,
        pendingChatByCorrelationId: nextPendingByCid,
        lastError: {
          code: event.code,
          detail: formatErrorCopy(event.code),
          sessionId: null,
          timestampMs: nowMs,
        },
        toasts: pushToast(
          state.toasts,
          {
            id: `chat-fail-${event.code}`,
            message: `消息发送失败：${formatErrorCopy(event.code)}`,
            tone: "warning",
          },
          nowMs,
        ),
      };
    }

    case "diagnostic_ready": {
      const tierMeta = getConnTierMeta(connTierEnumToNumber(event.report.selectedTier));
      return {
        ...state,
        diagnosticReport: event.report,
        toasts: pushToast(
          state.toasts,
          {
            id: `diag-${event.report.sampledAtUtc}`,
            message: `已完成连接排查（${tierMeta.label}，事实与未知已分列）`,
            tone: "info",
          },
          nowMs,
        ),
      };
    }

    case "relay_host_changed":
      return {
        ...state,
        relayHost: {
          listening: event.listening,
          address: event.address,
          expiresAtMs: event.expires_at_ms ?? null,
        },
        issuedRelayInvites: event.listening
          ? state.issuedRelayInvites
          : { sender: null, receiver: null },
      };

    case "relay_invited":
      return {
        ...state,
        relayInvites: [
          {
            from: event.from,
            relayAddr: event.relay_addr,
            expiresAtMs: event.expires_at_ms,
          },
          ...state.relayInvites.filter((inv) => inv.relayAddr !== event.relay_addr),
        ].slice(0, 8),
      };

    case "web_portal_started":
      return {
        ...state,
        portal: {
          ...state.portal,
          running: true,
          urls: event.urls,
          fingerprint_hex: event.fingerprint_hex,
          port: event.port,
        },
      };

    case "web_portal_certificate_changed":
      return {
        ...state,
        portal: {
          ...state.portal,
          fingerprint_hex: event.fingerprint_hex,
        },
        toasts: pushToast(
          state.toasts,
          { id: "portal-cert-changed", message: "门户证书已刷新，请重新核对 64 位指纹", tone: "info" },
          nowMs,
        ),
      };

    case "web_portal_pin_locked":
      return {
        ...state,
        portal: {
          ...state.portal,
          locked_until_ms: event.locked_until_ms,
        },
      };

    case "web_portal_pin_unlocked":
      return {
        ...state,
        portal: {
          ...state.portal,
          locked_until_ms: null,
        },
      };

    case "web_portal_session_authorized":
      return {
        ...state,
        portalSessionsAuthorized: state.portalSessionsAuthorized + 1,
        toasts: pushToast(
          state.toasts,
          {
            id: `portal-auth-${state.portalSessionsAuthorized + 1}`,
            message: event.verified
              ? "已授权 1 个 Web 会话（已核验指纹）"
              : "已授权 1 个 Web 会话（未核验指纹）",
            tone: event.verified ? "success" : "warning",
          },
          nowMs,
        ),
      };

    case "web_portal_upload_completed": {
      const fileId = `portal:${event.sha256_hex}:${event.file_name}`;
      const dirBase = state.receiveDirOverride ?? state.hostEnv.receive_dir;
      const nextSavedFiles = state.sessionSavedFiles.some((f) => f.id === fileId)
        ? state.sessionSavedFiles
        : [
            {
              id: fileId,
              fileName: event.file_name,
              finalPath: joinReceivePath(dirBase, event.file_name),
              sizeBytes: event.bytes,
              sourceKind: "portal" as const,
              sourcePeerId: null,
              sourceName: "手机传文件",
              savedAtMs: nowMs,
              isDirectory: false,
            },
            ...state.sessionSavedFiles,
          ];
      return {
        ...state,
        sessionSavedFiles: nextSavedFiles,
        portalLastUploadNotice: `已完成接收 ${event.file_name}`,
        toasts: pushToast(
          state.toasts,
          {
            id: `portal-up-${event.sha256_hex.slice(0, 8)}`,
            message: `手机传文件已保存：${event.file_name}`,
            tone: "success",
          },
          nowMs,
        ),
      };
    }

    case "web_portal_upload_aborted":
      return {
        ...state,
        portalLastUploadNotice: `上传已中止并清理临时文件：${formatErrorCopy(event.error_code)}`,
        lastError: {
          code: event.error_code,
          detail: formatErrorCopy(event.error_code),
          sessionId: null,
          timestampMs: nowMs,
        },
      };

    case "web_portal_compat_changed":
      return {
        ...state,
        portal: {
          ...state.portal,
          compat_enabled: event.enabled,
          compat_port: event.enabled ? event.port : null,
          compat_pin: event.enabled ? state.portal.compat_pin : null,
          compat_expires_at_ms: event.enabled ? (event.expires_at_ms ?? null) : null,
        },
        httpCompatDialogOpen: event.enabled ? false : state.httpCompatDialogOpen,
      };

    case "shutting_down":
      return {
        ...state,
        shuttingDown: true,
      };

    case "shutdown_finished":
      return {
        ...state,
        shuttingDown: false,
        shutdownMetrics: {
          stopAcceptMs: event.stop_accept_ms,
          netDrainMs: event.net_drain_ms,
          storageDrainMs: event.storage_drain_ms,
          exitReadyMs: event.exit_ready_ms,
          orphanTasks: event.orphan_tasks,
        },
      };

    case "discovery_state_changed": {
      return {
        ...state,
        discoveryListening: event.listening,
        discoveryPortIsDefault: event.port_is_default,
      };
    }

    case "inquiry_failed": {
      return {
        ...state,
        lastInquiryFailure: {
          address: event.address,
          reason: event.reason,
        },
      };
    }

    case "known_peers_snapshot": {
      let nextPeers = state.peers;
      let nextOrder = state.peerOrder;
      for (const item of event.peers) {
        const existing = nextPeers[item.peer_id];
        const base = existing ?? makeDefaultPeer(item.peer_id, nowMs);
        const parsedLastSeen =
          item.last_seen_ms !== undefined ? Number(item.last_seen_ms) : base.lastSeenMs;
        const nextPeer: PeerEntry = {
          ...base,
          deviceName: item.display_name || base.deviceName,
          alias: item.alias ?? null,
          trustState: item.visual_state,
          addresses: item.last_addrs.length > 0 ? item.last_addrs : base.addresses,
          tcpPort: item.last_tcp_port ?? base.tcpPort,
          tier:
            item.last_tier !== undefined && item.last_tier !== "Tier4Unreachable"
              ? connTierEnumToNumber(item.last_tier)
              : base.tier,
          lastSeenMs: Number.isFinite(parsedLastSeen) ? parsedLastSeen : base.lastSeenMs,
          presence: item.presence,
        };
        nextPeers = { ...nextPeers, [item.peer_id]: nextPeer };
        if (!nextOrder.includes(item.peer_id)) {
          nextOrder = [...nextOrder, item.peer_id];
        }
      }
      return {
        ...state,
        peers: nextPeers,
        peerOrder: nextOrder,
        knownPeersTruncated: event.truncated,
      };
    }

    case "peer_alias_updated": {
      const existing = state.peers[event.peer_id];
      if (existing === undefined) {
        return state;
      }
      return {
        ...state,
        peers: {
          ...state.peers,
          [event.peer_id]: {
            ...existing,
            alias: event.alias,
          },
        },
      };
    }

    case "peer_timeline_page": {
      const existingMsgs = state.chatMessagesByPeer[event.peer_id] ?? [];
      const seenMsgIds = new Set(existingMsgs.map((m) => m.msgId));
      const mergedMsgs: ChatMessageEntry[] = [...existingMsgs];
      const nextTransfers: Record<string, TransferRecord> = { ...state.transfers };
      const nextTransferOrder: string[] = [...state.transferOrder];
      const seenSids = new Set(nextTransferOrder);

      for (const item of event.items) {
        if (item.kind === "chat") {
          if (seenMsgIds.has(item.msg_id)) {
            continue;
          }
          seenMsgIds.add(item.msg_id);
          const tier = item.path_tier === "Tier0Direct"
            ? 0
            : item.path_tier === "Tier1HolePunch"
              ? 1
              : item.path_tier === "Tier2PeerRelay"
                ? 2
                : item.path_tier === "Tier3ServerRelay"
                  ? 3
                  : null;
          mergedMsgs.push({
            msgId: item.msg_id,
            peerId: event.peer_id,
            direction: item.direction === "send" ? "out" : "in",
            body: item.body,
            utcMs: item.timestamp_ms,
            tier,
            status: item.direction === "recv" ? "received" : item.delivery_state,
            errorCode: null,
          });
        } else {
          // Never overwrite live/in-flight transfer record state with an older DB snapshot.
          if (nextTransfers[item.session_id] !== undefined) {
            continue;
          }
          const updatedAt = parseMsString(item.finished_at_ms ?? item.created_at_ms) ?? nowMs;
          const totalFilesNum = Number(item.total_files);
          const firstItem = item.items[0];
          const rootName = firstItem?.final_name ?? firstItem?.rel_path ?? `${item.total_files} 个文件`;
          const totalBytes = item.items
            .reduce((sum, f) => {
              try {
                return sum + BigInt(f.size_bytes);
              } catch {
                return sum;
              }
            }, 0n)
            .toString();
          nextTransfers[item.session_id] = {
            sessionId: item.session_id,
            peerId: event.peer_id,
            deviceName: getPeerDisplayName(state, event.peer_id),
            direction: item.direction,
            rootName,
            isDirectory: item.items.length > 1,
            totalFiles: Number.isFinite(totalFilesNum) ? totalFilesNum : item.items.length,
            totalBytes,
            phase: item.terminal_state,
            progressRatio: item.terminal_state === "PeerSaved" ? 1 : 0,
            savedCount: item.saved_files,
            failedCount: item.failed_files,
            incompleteCount: "0",
            errorCode: null,
            decideDeadlineMs: null,
            files: item.items.map((f) => ({
              index: f.file_index,
              relPath: f.rel_path,
              size: f.size_bytes,
              bytesDone: f.item_state === "saved" ? f.size_bytes : "0",
              progressRatio: f.item_state === "saved" ? 1 : 0,
              savedFinalName: f.final_name ?? null,
            })),
            expanded: false,
            updatedAtMs: updatedAt,
            transferStartedAtMs: parseMsString(item.created_at_ms) ?? updatedAt,
            bytesDoneTotal: item.terminal_state === "PeerSaved" ? totalBytes : "0",
          };
          if (!seenSids.has(item.session_id)) {
            seenSids.add(item.session_id);
            nextTransferOrder.push(item.session_id);
          }
        }
      }

      mergedMsgs.sort((a, b) => {
        const diff = (parseMsString(a.utcMs) ?? 0) - (parseMsString(b.utcMs) ?? 0);
        return diff !== 0 ? diff : a.msgId.localeCompare(b.msgId);
      });

      return {
        ...state,
        chatMessagesByPeer: {
          ...state.chatMessagesByPeer,
          [event.peer_id]: mergedMsgs,
        },
        transfers: nextTransfers,
        transferOrder: nextTransferOrder,
        peerTimelineCursorByPeer: {
          ...state.peerTimelineCursorByPeer,
          [event.peer_id]: {
            hasMore: event.has_more,
            nextBeforeMs: event.next_before_ms,
            nextBeforeKind: event.next_before_kind,
            nextBeforeId: event.next_before_id,
            loading: false,
          },
        },
      };
    }

    case "recent_conversations_snapshot": {
      const totalUnread = event.conversations.reduce((sum, conv) => {
        const n = Number(conv.unread_count);
        return Number.isFinite(n) && n > 0 ? sum + n : sum;
      }, 0);
      return {
        ...state,
        recentConversations: event.conversations,
        recentConversationsTruncated: event.truncated,
        unreadChatCount: state.activeView === "conversations" ? state.unreadChatCount : totalUnread,
      };
    }

    case "preferences_snapshot": {
      const parsed = preferencesSnapshotValuesSchema.safeParse(event.values);
      if (!parsed.success) {
        return state;
      }
      const vals = parsed.data;
      const nextMat: MaterialMode =
        vals.material_mode === "auto"
          ? state.hostEnv.dmabuf_disabled
            ? "solid"
            : state.hostEnv.default_material
          : vals.material_mode;
      const nextMotion: ReducedMotionPreference = vals.motion === "reduced" ? "reduce" : "auto";
      return {
        ...state,
        preferences: vals,
        preferencesLoaded: true,
        materialMode: nextMat,
        themePreference: vals.appearance,
        reducedMotionPreference: nextMotion,
        receiveDirOverride: vals.receive_dir ?? state.receiveDirOverride,
        receiveDirSet: vals.receive_dir !== null || state.receiveDirSet,
        hostEnv: {
          ...state.hostEnv,
          compat_publish_mode: vals.compat_publish_mode,
          receive_dir: vals.receive_dir ?? state.hostEnv.receive_dir,
        },
      };
    }

    case "preference_updated": {
      if (!isValidPreferenceEntry(event.key, event.value)) {
        return state;
      }
      const key: PreferenceKey = event.key;
      const nextPrefs: PreferencesSnapshotValues = {
        ...state.preferences,
        [key]: event.value,
      } as PreferencesSnapshotValues;
      let nextMaterial = state.materialMode;
      let nextTheme = state.themePreference;
      let nextMotion = state.reducedMotionPreference;
      let nextReceiveDir = state.receiveDirOverride;
      let nextReceiveDirSet = state.receiveDirSet;
      let nextHostEnv = state.hostEnv;

      if (key === "material_mode") {
        nextMaterial =
          nextPrefs.material_mode === "auto"
            ? state.hostEnv.dmabuf_disabled
              ? "solid"
              : state.hostEnv.default_material
            : nextPrefs.material_mode;
      } else if (key === "appearance") {
        nextTheme = nextPrefs.appearance;
      } else if (key === "motion") {
        nextMotion = nextPrefs.motion === "reduced" ? "reduce" : "auto";
      } else if (key === "receive_dir" && nextPrefs.receive_dir !== null) {
        nextReceiveDir = nextPrefs.receive_dir;
        nextReceiveDirSet = true;
        nextHostEnv = { ...nextHostEnv, receive_dir: nextPrefs.receive_dir };
      } else if (key === "compat_publish_mode") {
        nextHostEnv = { ...nextHostEnv, compat_publish_mode: nextPrefs.compat_publish_mode };
      }
      return {
        ...state,
        preferences: nextPrefs,
        materialMode: nextMaterial,
        themePreference: nextTheme,
        reducedMotionPreference: nextMotion,
        receiveDirOverride: nextReceiveDir,
        receiveDirSet: nextReceiveDirSet,
        hostEnv: nextHostEnv,
      };
    }

    case "received_files_page": {
      const mergedItems = state.receivedFilesAppending
        ? [
            ...state.receivedFiles,
            ...event.items.filter(
              (incoming) => !state.receivedFiles.some((cur) => cur.item_id === incoming.item_id),
            ),
          ]
        : event.items;
      return {
        ...state,
        receivedFiles: mergedItems,
        receivedFilesHasMore: event.has_more,
        receivedFilesNextCursor: {
          sortKey: event.next_before_sort_key,
          itemId: event.next_before_item_id,
        },
        receivedFilesTotalMatched: event.total_matched,
        receivedFilesLoading: false,
        receivedFilesAppending: false,
      };
    }

    case "received_records_removed": {
      const removedSet = new Set(event.removed_item_ids);
      const nextItems = state.receivedFiles.filter((f) => !removedSet.has(f.item_id));
      let nextTotal = state.receivedFilesTotalMatched;
      try {
        const diff = BigInt(state.receivedFilesTotalMatched) - BigInt(event.removed_item_ids.length);
        nextTotal = (diff > 0n ? diff : 0n).toString();
      } catch {
        nextTotal = String(nextItems.length);
      }
      const msg =
        event.removed_item_ids.length > 0
          ? `已移除 ${event.removed_item_ids.length} 条记录（未删除硬盘文件）`
          : "没有需要移除的失效记录";
      return {
        ...state,
        receivedFiles: nextItems,
        receivedFilesTotalMatched: nextTotal,
        toasts: pushToast(state.toasts, { id: "received-records-removed", message: msg, tone: "info" }, nowMs),
      };
    }

    case "web_portal_stopped":
      return {
        ...state,
        portal: {
          ...DISCONNECTED_PORTAL_SNAPSHOT,
          locked_until_ms: null,
        },
        toasts: pushToast(
          state.toasts,
          { id: "portal-stopped", message: "已关闭手机传文件", tone: "info" },
          nowMs,
        ),
      };

    case "relay_invite_issued":
      // Local transient state ONLY: NEVER log, toast, or copy automatically.
      return {
        ...state,
        issuedRelayInvites: {
          ...state.issuedRelayInvites,
          [event.role]: event.invite_code,
        },
      };

    case "error": {
      const isFatalTrustError =
        event.code === "StoreCorruptOrUnreadable" ||
        event.code === "TrustPinsCorrupted" ||
        event.code === "TrustMismatchPersistFailed";
      const isPersistentPublishError =
        event.code === "CompatPublishIncomplete" ||
        event.code === "DiskPublishUnsupportedFs" ||
        event.code === "PublishedButSourceRetained";
      const isHistoryDegraded = event.code === "HistoryStoreCorrupt";
      const dedupKey = `${event.code}:${event.detail}`;
      const notice: CoreErrorNotice = {
        code: event.code,
        detail: event.detail || formatErrorCopy(event.code),
        sessionId: event.session_id,
        timestampMs: nowMs,
      };
      return {
        ...state,
        trustStoreState: isFatalTrustError ? "corrupt_or_unreadable" : state.trustStoreState,
        historyAvailable: isHistoryDegraded ? false : state.historyAvailable,
        historyDegradedNotice: isHistoryDegraded
          ? { key: dedupKey, message: "历史记录暂时不可用，当前仅影响记录查询，实时收发不受影响。" }
          : state.historyDegradedNotice,
        receivedFilesLoading: isHistoryDegraded ? false : state.receivedFilesLoading,
        receivedFilesAppending: isHistoryDegraded ? false : state.receivedFilesAppending,
        lastError: notice,
        persistentError: isFatalTrustError || isPersistentPublishError ? notice : state.persistentError,
        toasts:
          isFatalTrustError ||
          isPersistentPublishError ||
          (isHistoryDegraded && state.historyDegradedNotice?.key === dedupKey)
            ? state.toasts
            : pushToast(
                state.toasts,
                {
                  id: `err-${event.code}`,
                  message: formatErrorCopy(event.code),
                  tone: event.code === "DiskPublishUnsupportedFs" ? "danger" : "warning",
                },
                nowMs,
              ),
      };
    }

    default:
      return assertNever(event);
  }
}

export function reduceDesktopState(state: DesktopState, action: DesktopAction): DesktopState {
  switch (action.type) {
    case "SET_VIEW": {
      return {
        ...state,
        activeView: action.view,
        toasts: switchToastView(state.toasts, action.view),
        unreadChatCount: action.view === "conversations" ? 0 : state.unreadChatCount,
      };
    }

    case "SET_HOST_ENV": {
      const recommendedMaterial: MaterialMode = action.env.dmabuf_disabled
        ? "solid"
        : action.env.default_material;
      return {
        ...state,
        hostEnv: action.env,
        isPreview: action.isPreview,
        materialMode: recommendedMaterial,
        receiveDirSet: action.env.receive_dir !== null || state.receiveDirSet,
      };
    }

    case "SET_PORTAL_SNAPSHOT":
      return {
        ...state,
        portal: action.snapshot,
      };

    case "SET_MATERIAL":
      return { ...state, materialMode: action.mode };

    case "SET_THEME":
      return { ...state, themePreference: action.theme };

    case "SET_REDUCED_MOTION":
      return { ...state, reducedMotionPreference: action.pref };

    case "SET_COMPAT_PUBLISH_MODE":
      return {
        ...state,
        hostEnv: { ...state.hostEnv, compat_publish_mode: action.enabled },
      };

    case "SET_RECEIVE_DIR_LOCAL":
      return {
        ...state,
        receiveDirSet: true,
        receiveDirOverride: action.path,
        hostEnv: { ...state.hostEnv, receive_dir: action.path },
      };

    case "SET_BACKUP_MANIFEST":
      return { ...state, backupManifest: action.manifest };

    case "SELECT_CHAT_PEER":
      return {
        ...state,
        selectedPeerForChat: action.peerId,
        unreadChatCount: state.activeView === "conversations" ? 0 : state.unreadChatCount,
      };

    case "SET_CHAT_DRAFT":
      return {
        ...state,
        chatDraftsByPeer: {
          ...state.chatDraftsByPeer,
          [action.peerId]: action.draft,
        },
      };

    case "ADD_LOCAL_CHAT_SENDING": {
      nextLocalChatSeq += 1;
      const msgId = `local-${state.nowMs}-${nextLocalChatSeq}-${Math.random().toString(16).slice(2, 8)}`;
      const existing = state.chatMessagesByPeer[action.peerId] ?? [];
      const correlationId = action.correlationId ?? null;
      const entry: ChatMessageEntry = {
        msgId,
        peerId: action.peerId,
        direction: "out",
        body: action.body,
        utcMs: String(state.nowMs),
        tier: action.tier,
        status: "sending",
        errorCode: null,
        correlationId,
      };
      return {
        ...state,
        chatMessagesByPeer: {
          ...state.chatMessagesByPeer,
          [action.peerId]: [...existing, entry],
        },
        lastPendingChatMsgByPeer: {
          ...state.lastPendingChatMsgByPeer,
          [action.peerId]: msgId,
        },
        pendingChatByCorrelationId:
          correlationId !== null
            ? {
                ...state.pendingChatByCorrelationId,
                [correlationId]: { peerId: action.peerId, tempMsgId: msgId },
              }
            : state.pendingChatByCorrelationId,
        chatDraftsByPeer: {
          ...state.chatDraftsByPeer,
          [action.peerId]: "",
        },
      };
    }

    case "TOGGLE_FANOUT_PEER": {
      const exists = state.fanoutSelectedPeerIds.includes(action.peerId);
      if (exists) {
        return {
          ...state,
          fanoutSelectedPeerIds: state.fanoutSelectedPeerIds.filter((id) => id !== action.peerId),
        };
      }
      const targetPeer = state.peers[action.peerId];
      if (
        targetPeer === undefined ||
        !canSelectFanoutPeer(targetPeer.trustState, state.trustStoreState === "healthy")
      ) {
        return state;
      }
      if (state.fanoutSelectedPeerIds.length >= MAX_FANOUT_RECIPIENTS) {
        return {
          ...state,
          toasts: pushToast(
            state.toasts,
            {
              id: "fanout-cap",
              message: `单次群发上限 ${MAX_FANOUT_RECIPIENTS} 台，其余设备已折叠`,
              tone: "warning",
            },
            state.nowMs,
          ),
        };
      }
      return {
        ...state,
        fanoutSelectedPeerIds: [...state.fanoutSelectedPeerIds, action.peerId],
      };
    }

    case "SELECT_FIRST_TEN_FANOUT":
      return {
        ...state,
        fanoutSelectedPeerIds: state.peerOrder
          .filter((id) => {
            const p = state.peers[id];
            return (
              p !== undefined &&
              canSelectFanoutPeer(p.trustState, state.trustStoreState === "healthy")
            );
          })
          .slice(0, MAX_FANOUT_RECIPIENTS),
      };

    case "CLEAR_FANOUT":
      return { ...state, fanoutSelectedPeerIds: [] };

    case "ADD_PENDING_SOURCES": {
      const merged = [...state.pendingSources];
      for (const path of action.paths) {
        if (!merged.includes(path)) {
          merged.push(path);
        }
      }
      return { ...state, pendingSources: merged };
    }

    case "REMOVE_PENDING_SOURCE":
      return {
        ...state,
        pendingSources: state.pendingSources.filter((p) => p !== action.path),
      };

    case "CLEAR_PENDING_SOURCES":
      return { ...state, pendingSources: [] };

    case "TOGGLE_TRANSFER_EXPAND": {
      const existing = state.transfers[action.sessionId];
      if (existing === undefined) {
        return state;
      }
      return {
        ...state,
        transfers: {
          ...state.transfers,
          [action.sessionId]: { ...existing, expanded: !existing.expanded },
        },
      };
    }

    case "CLEAR_FINISHED_TRANSFERS": {
      const keptOrder: string[] = [];
      const keptMap: Record<string, TransferRecord> = {};
      for (const id of state.transferOrder) {
        const rec = state.transfers[id];
        if (rec === undefined) {
          continue;
        }
        const isTerminal =
          rec.phase === "PeerSaved" ||
          rec.phase === "Cancelled" ||
          rec.phase === "Rejected" ||
          rec.phase === "Failed";
        if (!isTerminal) {
          keptOrder.push(id);
          keptMap[id] = rec;
        }
      }
      return {
        ...state,
        transfers: keptMap,
        transferOrder: keptOrder,
        toasts: pushToast(
          state.toasts,
          { id: "clear-view", message: "已清除已完成视图记录（不删除磁盘文件）", tone: "info" },
          state.nowMs,
        ),
      };
    }

    case "SET_HTTP_COMPAT_DIALOG":
      return { ...state, httpCompatDialogOpen: action.open };

    case "SET_PAIRING_MODAL":
      return { ...state, pairingModal: action.modal };

    case "SET_MISMATCH_REVOKE_PEER":
      return { ...state, mismatchRevokePeerId: action.peerId };

    case "SET_PEER_TIER_HINT": {
      const existing = state.peers[action.peerId];
      if (existing === undefined) {
        return state;
      }
      return {
        ...state,
        peers: {
          ...state.peers,
          [action.peerId]: { ...existing, tier: action.tier },
        },
      };
    }

    case "PUSH_TOAST":
      return {
        ...state,
        toasts: pushToast(
          state.toasts,
          { id: action.id, message: action.message, tone: action.tone },
          state.nowMs,
        ),
      };

    case "DISMISS_TOAST":
      return {
        ...state,
        toasts: dismissToast(state.toasts, action.id),
      };

    case "TICK_CLOCK":
      return {
        ...state,
        nowMs: action.nowMs,
        toasts: pruneExpiredToasts(state.toasts, action.nowMs),
      };

    case "SET_CONVERSATIONS_TAB":
      return { ...state, conversationsTab: action.tab };

    case "SET_INSPECTOR_OPEN":
      return { ...state, inspectorOpen: action.open };

    case "SET_MY_DEVICE_SHEET":
      return { ...state, myDeviceSheetOpen: action.open };

    case "MARK_RESCAN_TRIGGERED":
      return { ...state, lastRescanAtMs: action.atMs };

    case "SET_INQUIRY_PREVIEW":
      return { ...state, inquiryPreview: action.preview };

    case "SET_PENDING_UNPAIRED_SEND":
      return { ...state, pendingUnpairedSend: action.pending };

    case "START_OFFLINE_SEND_PROBE":
      return {
        ...state,
        offlineSendProbeByPeer: {
          ...state.offlineSendProbeByPeer,
          [action.peerId]: {
            kind: action.kind,
            body: action.body,
            paths: action.paths,
            startedAtMs: state.nowMs,
            timedOut: false,
          },
        },
      };

    case "MARK_OFFLINE_SEND_FAILED": {
      const probe = state.offlineSendProbeByPeer[action.peerId];
      if (probe === undefined) {
        return state;
      }
      const nextNote = action.statusNote ?? "未发送（对方不在线）";
      let nextChatByPeer = state.chatMessagesByPeer;
      let nextDrafts = state.chatDraftsByPeer;
      let nextLastPending = state.lastPendingChatMsgByPeer;
      if (probe.kind === "chat") {
        const list = state.chatMessagesByPeer[action.peerId] ?? [];
        let targetIdx = -1;
        for (let i = list.length - 1; i >= 0; i -= 1) {
          const item = list[i];
          if (
            item !== undefined &&
            item.direction === "out" &&
            item.status === "sending" &&
            (probe.body === undefined || item.body === probe.body)
          ) {
            targetIdx = i;
            break;
          }
        }
        if (targetIdx >= 0) {
          const target = list[targetIdx];
          if (target !== undefined) {
            const updatedList = list.map((m, i) =>
              i === targetIdx ? { ...m, status: "failed" as const, statusNote: nextNote } : m,
            );
            nextChatByPeer = { ...nextChatByPeer, [action.peerId]: updatedList };
            nextLastPending = updateLastPendingAfterConsume(
              nextLastPending,
              action.peerId,
              target.msgId,
              updatedList,
            );
          }
        }
        const curDraft = state.chatDraftsByPeer[action.peerId] ?? "";
        if (curDraft.length === 0 && probe.body !== undefined) {
          nextDrafts = { ...nextDrafts, [action.peerId]: probe.body };
        }
      }
      return {
        ...state,
        chatMessagesByPeer: nextChatByPeer,
        chatDraftsByPeer: nextDrafts,
        lastPendingChatMsgByPeer: nextLastPending,
        offlineSendProbeByPeer: {
          ...state.offlineSendProbeByPeer,
          [action.peerId]: { ...probe, timedOut: true },
        },
        toasts: pushToast(
          state.toasts,
          { id: `offline-fail-${action.peerId}`, message: nextNote, tone: "warning" },
          state.nowMs,
        ),
      };
    }

    case "CLEAR_OFFLINE_SEND_PROBE": {
      if (!Object.hasOwn(state.offlineSendProbeByPeer, action.peerId)) {
        return state;
      }
      const { [action.peerId]: _removed, ...rest } = state.offlineSendProbeByPeer;
      return { ...state, offlineSendProbeByPeer: rest };
    }

    case "ADD_LOCAL_CHAT_FAILED": {
      nextLocalChatSeq += 1;
      const msgId = `local-fail-${state.nowMs}-${nextLocalChatSeq}`;
      const existing = state.chatMessagesByPeer[action.peerId] ?? [];
      const entry: ChatMessageEntry = {
        msgId,
        peerId: action.peerId,
        direction: "out",
        body: action.body,
        utcMs: String(state.nowMs),
        tier: state.peers[action.peerId]?.tier ?? null,
        status: "failed",
        errorCode: null,
        statusNote: action.statusNote,
      };
      return {
        ...state,
        chatMessagesByPeer: {
          ...state.chatMessagesByPeer,
          [action.peerId]: [...existing, entry],
        },
      };
    }

    case "REMOVE_SESSION_SAVED_FILE":
      return {
        ...state,
        sessionSavedFiles: state.sessionSavedFiles.filter((f) => f.id !== action.id),
        toasts: pushToast(
          state.toasts,
          { id: "remove-file-rec", message: "已移除列表记录（不删除磁盘文件）", tone: "info" },
          state.nowMs,
        ),
      };

    case "SET_RECEIVED_FILES_FILTER":
      return {
        ...state,
        receivedFilesFilter: { ...state.receivedFilesFilter, ...action.patch },
        receivedFilesLoading: true,
        receivedFilesAppending: false,
      };

    case "SET_RECEIVED_FILES_LOADING":
      return {
        ...state,
        receivedFilesLoading: action.loading,
        receivedFilesAppending: action.append === true && action.loading,
      };

    case "SET_PEER_TIMELINE_LOADING": {
      const prev = state.peerTimelineCursorByPeer[action.peerId] ?? {
        hasMore: false,
        nextBeforeMs: null,
        nextBeforeKind: null,
        nextBeforeId: null,
        loading: false,
      };
      return {
        ...state,
        peerTimelineCursorByPeer: {
          ...state.peerTimelineCursorByPeer,
          [action.peerId]: { ...prev, loading: action.loading },
        },
      };
    }

    case "MARK_PRESENCE_REFRESH_TRIGGERED":
      return { ...state, lastPresenceRefreshAtMs: action.atMs };

    case "CLEAR_ISSUED_RELAY_INVITES":
      return { ...state, issuedRelayInvites: { sender: null, receiver: null } };

    case "CLEAR_HISTORY_DEGRADED_NOTICE":
      return { ...state, historyDegradedNotice: null };

    case "CORE_EVENT":
      return applyCoreEvent(state, action.event);
  }
}
