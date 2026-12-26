// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure desktop state store and reducer covering all CoreEvent variants,
// 12-select-10 fanout selection, per-peer chat draft preservation (DEC-016),
// toast queue, portal lock/compat wall-clock timers, and R3 diagnostic reports.

import { getConnTierMeta } from "../shared/conn_tier_badge.js";
import type { ConnTier } from "../shared/conn_tier_badge.js";
import { resolveErrorCatalogEntry } from "../shared/error_catalog.js";
import { ratioFromDecimalStrings } from "../shared/format.js";
import {
  isValidPreferenceEntry,
  preferencesSnapshotValuesSchema,
  sameIpLiteral,
} from "../shared/schemas.js";
import type {
  BackupManifest,
  CoreCommand,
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
import { acknowledgeAttempt, applyStartReport, beginAttempt, expireAttempt } from "./fanout.js";
import type { FanoutBatch } from "./fanout.js";

export type DesktopViewId =
  | "conversations"
  | "fanout"
  | "files"
  | "portal"
  | "settings";

export const MAX_FANOUT_RECIPIENTS = 10;
const HISTORY_DEGRADED_NOTICE = {
  key: "HistoryStoreCorrupt",
  message: "历史记录暂时不可用，新记录和设置可能无法保存。请检查本地存储后重启应用。",
};
const INQUIRY_WINDOW_MS = 3_000;
export const INQUIRY_COOLDOWN_MS = 5_000;
// UI timeout does not cancel queued work in Core. Release a missing event
// after the command reply, with a hard bound if both IPC deliveries vanish.
const INQUIRY_EVENT_GRACE_MS = 1_000;
const INQUIRY_ORPHAN_MS = 30_000;

interface InquiryAttempt {
  readonly id: number;
  readonly address: string;
  readonly deadline: number;
}

export type MaterialMode = "glass" | "balanced" | "solid";
export type ThemePreference = "system" | "light" | "dark";
export type ReducedMotionPreference = "auto" | "reduce";

interface RelayRequest {
  readonly allow: boolean;
  readonly deadline: number;
}

interface RelayChat {
  readonly sessionId: string;
  readonly state: Extract<CoreEvent, { type: "relay_chat_policy_changed" }>["state"];
  readonly request?: RelayRequest;
  readonly failed?: "open" | "close";
  readonly closedLocally?: boolean;
  // host_env sends Started before replaying each live connection and policy.
  readonly bootstrap?: "before_started" | "awaiting_replay_policy";
}

export interface PeerEntry {
  readonly peerId: string;
  readonly deviceName: string;
  readonly addresses: readonly string[];
  readonly tcpPort: number;
  readonly trustState: Exclude<TrustBackendState, "StoreCorruptOrUnreadable">;
  readonly tier: ConnTier | null;
  readonly relayChat?: RelayChat;
  readonly retiredRelaySessionId?: string;
  readonly lastSeenMs: number;
  readonly pairingCode: string | null;
  readonly pinnedFingerprint: string | null;
  readonly receivedFingerprint: string | null;
  readonly mismatchPersistFailed: boolean;
  readonly alias?: string | null;
  readonly presence?: PeerPresence;
  readonly discoverySource?: DiscoverySource | null;
  // Unauthenticated. Never used by peerToDtoTarget, deliveryTarget or LAN probes.
  readonly directoryCandidate?: {
    readonly name: string;
    readonly address: string;
    readonly port: number;
    readonly expiresAtMs: number;
  };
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
  readonly status: "sending" | "sent" | "unconfirmed" | "delivered" | "duplicate" | "failed" | "received";
  readonly errorCode: string | null;
  readonly correlationId?: string | null;
  readonly statusNote?: string | null;
  readonly awaitingLateAck?: boolean;
}

export interface SystemTimelineEvent {
  readonly id: string;
  readonly peerId: string;
  readonly timestampMs: number;
  readonly text: string;
  readonly tone: "neutral" | "warning" | "danger";
}

export interface InquiryPreviewState {
  readonly peerId: string;
  readonly deviceName: string;
  readonly addresses: readonly string[];
  readonly tcpPort: number;
  readonly source: "inquiry" | "card";
}

export interface PendingUnpairedSend {
  readonly id: number;
  readonly expiresAtMs: number;
  readonly code?: string;
  readonly confirmed?: boolean;
  readonly accepted?: boolean;
  readonly ready?: boolean;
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
  coord_server_enabled: false,
  coord_server_addr: "",
  coord_partition: "",
};

export interface DesktopState {
  readonly activeView: DesktopViewId;
  readonly hostEnv: HostEnv;
  readonly isPreview: boolean;
  readonly materialMode: MaterialMode;
  readonly themePreference: ThemePreference;
  readonly reducedMotionPreference: ReducedMotionPreference;
  readonly serviceStatus: "connecting" | "connected" | "disconnected";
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
  readonly fanoutSending: boolean;
  readonly singleFanoutSources?: readonly string[];
  readonly fanoutBatches: readonly FanoutBatch[];
  readonly transfers: Readonly<Record<string, TransferRecord>>;
  readonly transferOrder: readonly string[];
  readonly chatMessagesByPeer: Readonly<Record<string, readonly ChatMessageEntry[]>>;
  readonly chatDraftsByPeer: Readonly<Record<string, string>>;
  readonly draftOwnerByPeer: Readonly<Record<string, string | null>>;
  readonly lastPendingChatMsgByPeer: Readonly<Record<string, string>>;
  readonly pendingChatByCorrelationId: Readonly<Record<string, PendingChatRef>>;
  readonly diagnosticPendingPeerId: string | null;
  readonly diagnosticReport: R3DiagnosticReport | null;
  readonly coordServer: Extract<CoreEvent, { type: "coord_server_status_changed" }> | null;
  readonly relayHost: RelayHostState;
  readonly relayInvites: readonly RelayInviteNotice[];
  readonly portal: PortalSnapshot;
  readonly portalBusy: boolean;
  readonly portalWarning: string | null;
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
  readonly unreadByPeer: Readonly<Record<string, number>>;
  readonly windowForeground: boolean;
  readonly discoveryListening: boolean | null;
  readonly discoveryPortIsDefault: boolean | null;
  readonly knownPeersTruncated: boolean;
  readonly pendingInquiry: InquiryAttempt | null;
  readonly inquiriesInFlight: readonly InquiryAttempt[];
  readonly lastInquiryAtMs: number | null;
  readonly lastInquiryFailure: { readonly address: string; readonly reason: InquiryFailReason } | null;
  readonly conversationsTab: "known" | "nearby";
  readonly inspectorOpen: boolean;
  readonly myDeviceSheetOpen: boolean;
  readonly lastRescanAtMs: number | null;
  readonly pendingUnpairedSend: PendingUnpairedSend | null;
  readonly failedFilesByPeer: Readonly<Record<string, readonly string[]>>;
  readonly offlineSendProbeByPeer: Readonly<Record<string, OfflineSendProbeState>>;
  readonly inquiryPreview: InquiryPreviewState | null;
  readonly systemEventsByPeer: Readonly<Record<string, readonly SystemTimelineEvent[]>>;
  readonly preferences: PreferencesSnapshotValues;
  readonly preferencesLoaded: boolean;
  readonly unreadablePreference: PreferenceKey | null;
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
    serviceStatus: "connecting",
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
    fanoutSending: false,
    fanoutBatches: [],
    transfers: {},
    transferOrder: [],
    chatMessagesByPeer: {},
    chatDraftsByPeer: {},
    draftOwnerByPeer: {},
    lastPendingChatMsgByPeer: {},
    pendingChatByCorrelationId: {},
    diagnosticPendingPeerId: null,
    diagnosticReport: null,
    coordServer: null,
    relayHost: { listening: false, address: null, expiresAtMs: null },
    relayInvites: [],
    portal: DISCONNECTED_PORTAL_SNAPSHOT,
    portalBusy: false,
    portalWarning: null,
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
    unreadByPeer: {},
    windowForeground: true,
    discoveryListening: null,
    discoveryPortIsDefault: null,
    knownPeersTruncated: false,
    pendingInquiry: null,
    inquiriesInFlight: [],
    lastInquiryAtMs: null,
    lastInquiryFailure: null,
    conversationsTab: "known",
    inspectorOpen: false,
    myDeviceSheetOpen: false,
    lastRescanAtMs: null,
    pendingUnpairedSend: null,
    failedFilesByPeer: {},
    offlineSendProbeByPeer: {},
    inquiryPreview: null,
    systemEventsByPeer: {},
    preferences: DEFAULT_PREFERENCES,
    preferencesLoaded: false,
    unreadablePreference: null,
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
  | { readonly type: "WINDOW_FOREGROUND"; readonly active: boolean }
  | { readonly type: "SERVICE_CONNECTED" | "SERVICE_DISCONNECTED" | "SERVICE_RECONNECT" }
  | { readonly type: "PREFERENCE_UNREADABLE"; readonly key: PreferenceKey }
  | { readonly type: "START_INQUIRY"; readonly id: number; readonly address: string; readonly atMs: number }
  | { readonly type: "INQUIRY_PUBLISHED"; readonly id: number; readonly atMs: number }
  | { readonly type: "INQUIRY_REJECTED"; readonly id: number; readonly message: string }
  | { readonly type: "CLEAR_INQUIRY_FAILURE" }
  | { readonly type: "SET_DIAGNOSTIC_PENDING"; readonly peerId: string | null }
  | { readonly type: "CONFIRM_STAGED_PAIRING"; readonly peerId: string; readonly code: string }
  | { readonly type: "ACCEPT_STAGED_PAIRING"; readonly id: number }
  | { readonly type: "CLEAR_STAGED_PAIRING"; readonly id: number }
  | { readonly type: "SET_VIEW"; readonly view: DesktopViewId }
  | { readonly type: "SET_HOST_ENV"; readonly env: HostEnv; readonly isPreview: boolean }
  | { readonly type: "PORTAL_OPERATION"; readonly busy: boolean; readonly warning: string | null }
  | { readonly type: "SET_PORTAL_SNAPSHOT"; readonly snapshot: PortalSnapshot }
  | { readonly type: "SET_MATERIAL"; readonly mode: MaterialMode }
  | { readonly type: "SET_THEME"; readonly theme: ThemePreference }
  | { readonly type: "SET_REDUCED_MOTION"; readonly pref: ReducedMotionPreference }
  | { readonly type: "SET_COMPAT_PUBLISH_MODE"; readonly enabled: boolean }
  | { readonly type: "SET_RECEIVE_DIR_LOCAL"; readonly path: string }
  | { readonly type: "SET_BACKUP_MANIFEST"; readonly manifest: BackupManifest }
  | { readonly type: "SELECT_CHAT_PEER"; readonly peerId: string | null }
  | { readonly type: "SET_CHAT_DRAFT"; readonly peerId: string; readonly draft: string }
  | { readonly type: "REQUEST_RELAY_CHAT" | "RELAY_CHAT_REQUEST_FAILED"; readonly peerId: string;
      readonly sessionId: string; readonly request: RelayRequest }
  | {
      readonly type: "ADD_LOCAL_CHAT_SENDING";
      readonly peerId: string;
      readonly atMs?: number;
      readonly body: string;
      readonly tier: ConnTier | null;
      readonly correlationId?: string;
      readonly retryOf?: string;
    }
  | { readonly type: "CHAT_SEND_FAILED"; readonly peerId: string; readonly correlationId: string; readonly timedOut: boolean; readonly statusNote: string }
  | { readonly type: "TOGGLE_FANOUT_PEER"; readonly peerId: string }
  | { readonly type: "SELECT_FIRST_TEN_FANOUT" }
  | { readonly type: "CLEAR_FANOUT" }
  | { readonly type: "FILE_SEND_RESULT"; readonly peerId: string; readonly ok: boolean; readonly paths: readonly string[] }
  | { readonly type: "SET_FANOUT_SENDING"; readonly busy: boolean; readonly sources?: readonly string[]; readonly ok?: boolean }
  | { readonly type: "BEGIN_FANOUT_BATCH"; readonly batch: FanoutBatch }
  | { readonly type: "FANOUT_ACK"; readonly id: string; readonly attempt: number; readonly accepted: boolean | null }
  | { readonly type: "DISMISS_FANOUT_BATCH"; readonly id: string }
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
  | { readonly type: "INVALIDATE_SAVED_ITEM"; readonly item: DtoReceivedFile }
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

// The directory lists every 3 s. Drop the UI hint after two missed lists plus
// one second for scheduling. Core independently gates T3 on the actual lease.
const DIRECTORY_HINT_MS = 7_000;

export function pairingTarget(peer: PeerEntry, nowMs: number): DtoTarget | null {
  if (peer.addresses.length && peer.tcpPort > 0) return peerToDtoTarget(peer);
  const hint = peer.directoryCandidate;
  if (!hint || hint.expiresAtMs <= nowMs || (peer.trustState !== "Untrusted" && peer.trustState !== "Revoked")) {
    return null;
  }
  return { peer_id: peer.peerId, addresses: [hint.address], tcp_port: hint.port };
}

export function isRelayPeer(peer: PeerEntry): boolean {
  return peer.tier === 2 || peer.tier === 3;
}

export function deliveryTarget(peer: PeerEntry): DtoTarget {
  // A known peer may lack a direct endpoint. Let Core use an existing link
  // or report that peer unavailable without rejecting the entire batch.
  // The DTO needs a nonzero port, but no address means no dial.
  return peer.tcpPort <= 0
    ? { peer_id: peer.peerId, addresses: [], tcp_port: 35200 }
    : peerToDtoTarget(peer);
}

export function canSendChat(state: DesktopState, peer: PeerEntry): boolean {
  return state.trustStoreState === "healthy" && peer.trustState === "Trusted" &&
    (!isRelayPeer(peer) || peer.relayChat?.state === "allowed");
}

function retireRelay(peer: PeerEntry): PeerEntry {
  return peer.relayChat
    ? { ...peer, retiredRelaySessionId: peer.relayChat.sessionId, relayChat: undefined }
    : peer;
}

function failRelayRequest(chat: RelayChat): RelayChat {
  return { ...chat, request: undefined, failed: chat.request?.allow ? "open" : "close", closedLocally: true };
}

function expireRelayRequests(peers: DesktopState["peers"], nowMs: number): DesktopState["peers"] {
  let updated: Record<string, PeerEntry> | undefined;
  for (const peer of Object.values(peers)) {
    const chat = peer.relayChat;
    if (chat?.request && chat.request.deadline <= nowMs) {
      updated ??= { ...peers };
      updated[peer.peerId] = { ...peer, relayChat: failRelayRequest(chat) };
    }
  }
  return updated ?? peers;
}

export function pairingFilePreview(state: DesktopState) {
  const pending = state.pendingUnpairedSend;
  const modal = state.pairingModal;
  if (!pending || !modal || pending.peerId !== modal.peerId || pending.code !== modal.code) {
    return { pendingFilesCount: 0 };
  }
  const leaf = pending.paths[0]?.replace(/^[a-z]:/i, "").split(/[\\/]/).pop();
  // A filename is untrusted display text. Make hidden controls visible and
  // never fall back to the original path when its last component is empty.
  const name = leaf?.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "\uFFFD");
  return {
    pendingFilesCount: pending.paths.length,
    firstPendingFileName: name?.trim() && name !== "." && name !== ".." ? name : "",
  };
}

export function formatErrorCopy(code: string): string {
  if (code === "ChatRelayForbidden") return "双方尚未同时开启聊天，请在本次连接中确认。";
  if (code === "StoreCorruptOrUnreadable" || code === "TrustPinsCorrupted") {
    return "配对记录读不出来，已暂停自动连接与互传。";
  }
  const entry = resolveErrorCatalogEntry(code);
  if (entry !== undefined) {
    return entry.zhMessage;
  }
  return "操作未完成，请稍后重试或复制排查信息。";
}

export function deliveryErrorCopy(code: string, view: DesktopViewId): string {
  if (code === "DiskPublishUnsupportedFs") return "这个文件夹无法保证不覆盖同名文件，已停止保存。";
  if (code === "NoReachablePath" && view === "conversations") {
    return "暂时连不上对方。请重试，或在「设备详情」中点「运行排查」。";
  }
  return formatErrorCopy(code);
}

// Only a target failure and the matching zero-start rejection share a toast.
// Unbatched commands have no correlation ID. Keep this scoped to their start errors.
const START_ERROR_PREFIX = "transfer-start-error-";
function startErrorId(code: string): string | null {
  return ["IoError", "PeerDisconnected", "NoReachablePath", "ProtocolViolation", "CodecError"].includes(code)
    ? START_ERROR_PREFIX + code : null;
}

export function commandErrorToast(command: CoreCommand["type"], raw: string, view: DesktopViewId, context?: "fanout") {
  const code = raw.split(":", 1)[0] ?? "";
  const startId = (command === "send_files" || command === "broadcast_files") &&
    raw === `${code}: no selected transfer target started` ? startErrorId(code) : null;
  const msg = raw === "PREVIEW_MODE_READ_ONLY"
    ? "当前为浏览器只读预览，未连接本地服务"
    : command === "web_portal" && code === "HistoryStoreCorrupt"
      ? "未能保存手机传文件设置，请检查本地存储后重试。"
      : startId && (code === "IoError" || code === "PeerDisconnected")
        ? "文件未发出，请检查连接后重试。"
        : deliveryErrorCopy(code, view);
  const message = context !== "fanout" ? msg : code === "NoReachablePath"
    ? "未能连接接收设备，文件已保留。请检查设备后重试。"
    : `文件已保留在待发列表。${msg}`;
  return { id: startId ?? `cmd-err-${command}`, message };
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

function peerLabel(peer: PeerEntry): string {
  const alias = peer.alias?.trim();
  const fallback = peer.discoverySource === "directory" &&
    (peer.trustState === "Untrusted" || peer.trustState === "Pending") && peer.directoryCandidate?.name;
  return sanitizeDisplayLabel(alias || fallback || peer.deviceName || "未命名设备");
}

export function getPeerDisplayName(state: DesktopState, peerId: string | null): string {
  if (peerId === null) {
    return "未知设备";
  }
  const found = state.peers[peerId];
  if (found === undefined) {
    return "未命名设备";
  }
  return peerLabel(found);
}

export function getPeerDisplayLabel(
  peer: PeerEntry,
  allPeers: Readonly<Record<string, PeerEntry>>,
): string {
  const baseName = peerLabel(peer);
  const hasDuplicate = Object.values(allPeers).some((other) =>
    other.peerId !== peer.peerId && peerLabel(other) === baseName,
  );
  const addr = peer.addresses[0] ?? (peer.trustState === "Untrusted" ? peer.directoryCandidate?.address : undefined);
  if (hasDuplicate && addr) {
    return `${baseName}（${addr}）`;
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

function assertNever(x: never): never {
  throw new Error(`Unhandled CoreEvent variant: ${String(x)}`);
}

function upsertPeer(
  state: DesktopState,
  peerId: string,
  updater: (existing: PeerEntry | undefined) => PeerEntry,
): { peers: Readonly<Record<string, PeerEntry>>; peerOrder: readonly string[] } {
  const existing = state.peers[peerId];
  const updated = updater(existing);
  const next = existing?.trustState === "Trusted" && updated.trustState !== "Trusted"
    ? retireRelay(updated) : updated;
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

// Only restore a draft when the user has not edited or sent a later one.
function failChat(state: DesktopState, msg: ChatMessageEntry, statusNote: string, timedOut = false, code: string | null = null): DesktopState {
  const { peerId, msgId } = msg;
  const list = state.chatMessagesByPeer[peerId] ?? [];
  const updated = list.map((m) => m === msg
    ? { ...m, status: "failed" as const, statusNote, awaitingLateAck: timedOut, errorCode: code }
    : m);
  const ref = msg.correlationId ?? msgId;
  return {
    ...state,
    chatMessagesByPeer: { ...state.chatMessagesByPeer, [peerId]: updated },
    chatDraftsByPeer: state.draftOwnerByPeer[peerId] === ref
      ? { ...state.chatDraftsByPeer, [peerId]: msg.body } : state.chatDraftsByPeer,
    pendingChatByCorrelationId: removePendingCorrelationForMsg(state.pendingChatByCorrelationId, msgId),
    lastPendingChatMsgByPeer: updateLastPendingAfterConsume(state.lastPendingChatMsgByPeer, peerId, msgId, updated),
  };
}

function isSentViaRelay(msg: ChatMessageEntry): boolean {
  return msg.direction === "out" && (msg.tier === 2 || msg.tier === 3) && msg.status === "sent";
}

function deliveryUnconfirmed(state: DesktopState, msg: ChatMessageEntry): DesktopState {
  const { peerId } = msg;
  const list = state.chatMessagesByPeer[peerId] ?? [];
  const updated = list.map((m) => m === msg ? {
    ...m, status: "unconfirmed" as const, statusNote: "送达状态未确认，请核对后再重试",
  } : m);
  return {
    ...state,
    chatMessagesByPeer: { ...state.chatMessagesByPeer, [peerId]: updated },
    chatDraftsByPeer: state.draftOwnerByPeer[peerId] === (msg.correlationId ?? msg.msgId)
      ? { ...state.chatDraftsByPeer, [peerId]: msg.body } : state.chatDraftsByPeer,
  };
}

function interruptPendingChats(state: DesktopState, peerId?: string): DesktopState {
  // A broken event stream cannot establish delivery. Restore only the draft
  // still owned by that send. A later exact acknowledgement may reconcile it.
  let next = state;
  const lists = peerId ? [state.chatMessagesByPeer[peerId] ?? []] : Object.values(state.chatMessagesByPeer);
  for (const list of lists) {
    for (const msg of list) {
      if (msg.direction === "out" && msg.status === "sending") {
        next = failChat(next, msg, "发送结果未确认，请核对后再重试", true);
      } else if (isSentViaRelay(msg)) next = deliveryUnconfirmed(next, msg);
    }
  }
  return next;
}

function resolvePendingChatAck(
  state: DesktopState,
  peerId: string,
  tempMsgId: string,
  serverMsgId: string,
  consumedCorrelationId?: string,
): DesktopState {
  const list = state.chatMessagesByPeer[peerId];
  const matched = list?.find((m) => m.msgId === tempMsgId && (m.status === "sending" || m.awaitingLateAck));
  if (list === undefined || !matched) {
    return state;
  }
  const updatedList = list.map((message) =>
    message.msgId === tempMsgId
      ? { ...message, msgId: serverMsgId, status: "sent" as const, statusNote: null, awaitingLateAck: false }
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
    chatDraftsByPeer: matched.awaitingLateAck && state.draftOwnerByPeer[peerId] === matched.correlationId
      ? { ...state.chatDraftsByPeer, [peerId]: "" } : state.chatDraftsByPeer,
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

export function isTrustNotice(notice: CoreErrorNotice | null): boolean {
  return notice !== null && ["TrustPinsCorrupted", "TrustMismatchPersistFailed", "StoreCorruptOrUnreadable"].includes(notice.code);
}

// Both click and Enter use this gate. Card parsing never sends a network command.
export function inquiryBlock(state: DesktopState, input: string, nowMs = state.nowMs): number | "pending" | "waiting" {
  const address = input.trim();
  if (address.toUpperCase().startsWith("GY1-")) return 0;
  if (state.pendingInquiry !== null) return "pending";
  if (state.lastInquiryAtMs !== null) {
    const elapsed = Math.max(0, nowMs - state.lastInquiryAtMs);
    if (elapsed < INQUIRY_COOLDOWN_MS) return Math.ceil((INQUIRY_COOLDOWN_MS - elapsed) / 1000);
  }
  return state.inquiriesInFlight.some((attempt) =>
    attempt.deadline > nowMs && sameIpLiteral(attempt.address, address)) ? "waiting" : 0;
}

function settleInquiry(state: DesktopState, address: string): DesktopState {
  const reply = state.inquiriesInFlight.find((attempt) => sameIpLiteral(attempt.address, address));
  if (!reply) return state;
  return {
    ...state,
    inquiriesInFlight: state.inquiriesInFlight.filter((attempt) => attempt.id !== reply.id),
    pendingInquiry: state.pendingInquiry?.id === reply.id ? null : state.pendingInquiry,
  };
}

function withUnread(unreadByPeer: DesktopState["unreadByPeer"]) {
  return { unreadByPeer, unreadChatCount: Object.values(unreadByPeer).reduce((n, count) => n + count, 0) };
}

// Mirror storage's truncate_chars until list_recent_conversations returns.
// Count Unicode scalar values, replace controls, and never use an unsent draft.
function withChatPreview(state: DesktopState, message: ChatMessageEntry): DesktopState {
  const current = state.recentConversations.find((c) => c.peer_id === message.peerId);
  if (current && (BigInt(current.last_activity_ms) > BigInt(message.utcMs) ||
      (current.last_activity_ms === message.utcMs && current.last_kind === "transfer"))) return state;
  const latest: DtoRecentConversation = {
    peer_id: message.peerId, last_activity_ms: message.utcMs,
    last_kind: "chat", last_preview: [...message.body].slice(0, 80).join("").replace(/\p{Cc}/gu, " "),
    unread_count: String(state.unreadByPeer[message.peerId] ?? 0),
  };
  const rows = [latest, ...state.recentConversations.filter((c) => c.peer_id !== message.peerId)];
  rows.sort((a, b) => Number(BigInt(b.last_activity_ms) - BigInt(a.last_activity_ms)) ||
    a.peer_id.localeCompare(b.peer_id));
  return { ...state, recentConversations: rows.slice(0, 50),
    recentConversationsTruncated: state.recentConversationsTruncated || rows.length > 50 };
}

function acceptDelivered(state: DesktopState, msg: ChatMessageEntry, duplicate: boolean): DesktopState {
  const { peerId } = msg;
  const messages = (state.chatMessagesByPeer[peerId] ?? []).map((m): ChatMessageEntry =>
    m === msg ? { ...m, status: duplicate ? "duplicate" : "delivered", statusNote: null } : m);
  const ownsDraft = state.draftOwnerByPeer[peerId] === (msg.correlationId ?? msg.msgId);
  return withChatPreview({
    ...state,
    chatDraftsByPeer: ownsDraft && msg.status === "unconfirmed"
      ? { ...state.chatDraftsByPeer, [peerId]: "" } : state.chatDraftsByPeer,
    chatMessagesByPeer: { ...state.chatMessagesByPeer, [peerId]: messages },
  }, msg);
}

export function isViewingPeer(state: DesktopState, peerId: string): boolean {
  return state.windowForeground && state.activeView === "conversations" &&
    state.selectedPeerForChat === peerId && state.peers[peerId] !== undefined;
}

function clearViewedUnread(state: DesktopState, view: DesktopViewId, peerId: string | null) {
  if (!state.windowForeground || view !== "conversations" || !peerId || !state.peers[peerId] ||
      !state.unreadByPeer[peerId]) return {};
  const { [peerId]: _viewed, ...others } = state.unreadByPeer;
  return withUnread(others);
}

// Changing directory scope retires its unpaired candidates. Do not erase
// trust, an active pairing, or devices found independently on the LAN.
function retireDirectoryCandidates(state: DesktopState, nowMs = Infinity): DesktopState {
  let peers: Record<string, PeerEntry> | undefined;
  for (const peer of Object.values(state.peers)) {
    if (!peer.directoryCandidate || peer.directoryCandidate.expiresAtMs > nowMs) continue;
    peers ??= { ...state.peers };
    if (peer.trustState === "Untrusted" && peer.tier === null && !peer.addresses.length &&
        state.pairingModal?.peerId !== peer.peerId && state.pendingUnpairedSend?.peerId !== peer.peerId) {
      delete peers[peer.peerId];
    } else {
      peers[peer.peerId] = {
        ...peer,
        discoverySource: peer.discoverySource === "directory" ? null : peer.discoverySource,
        directoryCandidate: undefined,
      };
    }
  }
  if (!peers) return state;
  const selected = state.selectedPeerForChat;
  return {
    ...state, peers,
    peerOrder: state.peerOrder.filter((id) => peers?.[id]),
    selectedPeerForChat: selected && peers[selected] ? selected : null,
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
        : isTrustNotice(state.persistentError) ? null : state.persistentError;
      return {
        ...state,
        started: true,
        // A new WebView may miss the runtime's one-off warning. Empty pages alone
        // cannot distinguish a degraded store from an empty, working store.
        historyDegradedNotice: event.history_available ? null : HISTORY_DEGRADED_NOTICE,
        deviceId: event.device_id,
        listenPort: event.listen_port,
        historyAvailable: event.history_available,
        trustStoreState: event.trust_store_state,
        receiveDirSet: event.receive_dir_set,
        persistentError,
      };
    }

    case "peer_discovered": {
      if (event.source === "directory" && state.coordServer?.enabled === false) return state;
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        if (event.source === "directory") {
          return {
            ...base,
            discoverySource: base.discoverySource ?? "directory",
            directoryCandidate: {
              address: event.address,
              port: event.tcp_port,
              name: event.device_name,
              expiresAtMs: nowMs + DIRECTORY_HINT_MS,
            },
          };
        }
        const addrs = base.addresses.includes(event.address)
          ? base.addresses
          : [...base.addresses, event.address].slice(0, 16);
        return {
          ...base,
          deviceName: event.device_name || base.deviceName,
          addresses: addrs,
          tcpPort: event.tcp_port,
          lastSeenMs: nowMs,
          discoverySource: event.source ?? (base.discoverySource === "directory" ? null : base.discoverySource),
        };
      });
      // Late replies remain discovery candidates, never a new preview.
      const settled = event.source === "inquiry" ? settleInquiry(state, event.address) : state;
      const isReply = state.pendingInquiry !== settled.pendingInquiry;
      const nextPreview: InquiryPreviewState | null = isReply
        ? {
            peerId: event.peer_id,
            deviceName: event.device_name || "未命名设备",
            addresses: [event.address],
            tcpPort: event.tcp_port,
            source: "inquiry",
          }
        : state.inquiryPreview;
      return {
        ...settled,
        ...updated,
        inquiryPreview: nextPreview,
        lastInquiryFailure: isReply ? null : state.lastInquiryFailure,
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
      const previous = state.peers[event.peer_id];
      const nextTier: ConnTier | null =
        !event.connected || event.path_tier === null
          ? null
          : connTierEnumToNumber(event.path_tier);
      // A new subscription can observe a join before host_env's Started.
      // Its first same-tier replay is not a disconnect. Keep only a closed
      // generation floor until the following authoritative Forbid arrives.
      const early = previous?.relayChat;
      if (state.started && early?.bootstrap === "before_started" && previous?.tier === nextTier &&
          isRelayPeer(previous) && early.state === "forbid" && !early.request && !early.failed) {
        return {
          ...state,
          peers: { ...state.peers, [event.peer_id]: {
            ...previous, relayChat: { ...early, bootstrap: "awaiting_replay_policy" },
          } },
        };
      }
      const updated = upsertPeer(state, event.peer_id, (existing) => {
        const base = existing ?? makeDefaultPeer(event.peer_id, nowMs);
        return {
          ...retireRelay(base),
          tier: nextTier,
          presence: event.connected ? "online" : "recently_seen",
          lastSeenMs: nowMs,
        };
      });
      let nextProbes = state.offlineSendProbeByPeer;
      if (event.connected && Object.hasOwn(nextProbes, event.peer_id)) {
        const { [event.peer_id]: _cleared, ...rest } = nextProbes;
        nextProbes = rest;
      }
      let nextSystemEvents = state.systemEventsByPeer;
      const overRelay = nextTier === 2 || nextTier === 3;
      if (overRelay || (previous && isRelayPeer(previous))) {
        const index = nextSystemEvents[event.peer_id]?.length ?? 0;
        nextSystemEvents = appendSystemEvent(nextSystemEvents, event.peer_id, {
          id: `sys-relay-${event.peer_id}-${String(index).padStart(8, "0")}`,
          peerId: event.peer_id,
          timestampMs: nowMs,
          text: nextTier === 3 ? "已通过校内中继连接"
            : nextTier === 2 ? "已通过临时中继连接"
            : nextTier === 0 || nextTier === 1 ? "已切换为直连"
            : previous?.tier === 3 ? "校内中继已断开。发送时会尝试重新连接。"
            : "临时中继已断开。发送时会尝试重新连接。",
          tone: overRelay ? "warning" : "neutral",
        });
      }
      return {
        ...(previous?.relayChat ? interruptPendingChats(state, event.peer_id) : state),
        ...updated,
        offlineSendProbeByPeer: nextProbes,
        systemEventsByPeer: nextSystemEvents,
      };
    }

    case "relay_chat_policy_changed": {
      const peer = state.peers[event.peer_id];
      if (!peer || !isRelayPeer(peer) || state.trustStoreState !== "healthy" ||
          peer.trustState === "MismatchLocked" || peer.trustState === "Revoked") return state;
      const chat = peer.relayChat;
      // Only host_env can replay an already enabled link to a new WebView.
      // A live replacement must start with Forbid and a newer generation.
      if (chat?.bootstrap === "awaiting_replay_policy") {
        if (event.state !== "forbid" || BigInt(event.session_id) < BigInt(chat.sessionId)) return state;
      } else if (chat && chat.sessionId !== event.session_id) return state;
      if (!chat && state.serviceStatus !== "connecting" && event.state !== "forbid") return state;
      if (!chat && peer.retiredRelaySessionId &&
          (event.state !== "forbid" || BigInt(event.session_id) <= BigInt(peer.retiredRelaySessionId))) return state;
      if (chat?.closedLocally && event.state !== "forbid") return state;
      // The peer can opt in just before our request reaches Core. Their update
      // still reads Forbid locally, and does not acknowledge our own request.
      if (chat?.request?.allow && event.state === "forbid") return state;
      const relayChat: RelayChat = {
        sessionId: event.session_id, state: event.state, closedLocally: event.state === "forbid",
        bootstrap: state.serviceStatus === "connecting" && !state.started ? "before_started" : undefined,
      };
      const next = chat?.state === "allowed" && event.state !== "allowed"
        ? interruptPendingChats(state, event.peer_id) : state;
      return { ...next, peers: { ...state.peers, [event.peer_id]: { ...peer, relayChat } } };
    }

    case "pairing_code": {
      if (state.trustStoreState !== "healthy" || state.peers[event.peer_id]?.trustState === "MismatchLocked") return state;
      const staged = state.pendingUnpairedSend;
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
        myDeviceSheetOpen: false,
        httpCompatDialogOpen: false,
        mismatchRevokePeerId: null,
        pendingUnpairedSend: staged?.peerId === event.peer_id &&
          (staged.code === undefined || staged.code === event.code) && !staged.ready
          ? { ...staged, code: event.code } : null,
        pairingModal: { peerId: event.peer_id, code: event.code },
      };
    }

    case "pairing_completed": {
      if (state.trustStoreState !== "healthy" || state.peers[event.peer_id]?.trustState === "MismatchLocked") return state;
      const staged = state.pendingUnpairedSend;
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
        pendingUnpairedSend: staged?.peerId !== event.peer_id ? staged
          : staged.confirmed && staged.code !== undefined && staged.expiresAtMs > nowMs
            ? { ...staged, ready: true } : null,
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
        pendingUnpairedSend: event.peer_id === null || state.pendingUnpairedSend?.peerId === event.peer_id
          ? null : state.pendingUnpairedSend,
        pairingModal:
          event.peer_id === null || state.pairingModal?.peerId === event.peer_id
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
      const previous = state.transfers[event.session_id];
      if (previous && previous.phase !== "Interrupted") return state;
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
      const file = existing.files.find((f) => f.index === event.file_index);
      if (!file || BigInt(event.bytes_done) < BigInt(file.bytesDone) ||
        BigInt(event.bytes_done) > BigInt(file.size)) return state;
      const ratio = ratioFromDecimalStrings(event.bytes_done, file.size);
      const nextFiles = existing.files.map((f) =>
        f.index === event.file_index
          ? { ...f, bytesDone: event.bytes_done, progressRatio: ratio }
          : f,
      );
      const total = (BigInt(existing.bytesDoneTotal) + BigInt(event.bytes_done) - BigInt(file.bytesDone)).toString();
      return {
        ...state,
        transfers: {
          ...state.transfers,
          [event.session_id]: {
            ...existing,
            phase: BigInt(total) >= BigInt(existing.totalBytes) ? "Verifying" : "Transferring",
            progressRatio: ratioFromDecimalStrings(total, existing.totalBytes),
            files: nextFiles,
            updatedAtMs: nowMs,
            transferStartedAtMs: existing.phase === "Offering" ? nowMs : existing.transferStartedAtMs,
            bytesDoneTotal: total,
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
      const total = nextFiles.reduce((sum, f) => sum + BigInt(f.bytesDone), 0n).toString();
      const savedTotal = nextFiles.filter((f) => f.savedFinalName !== null).length;
      const incompleteTotal = Math.max(0, existing.totalFiles - savedTotal);
      return {
        ...state,
        transfers: {
          ...state.transfers,
          [event.session_id]: {
            ...existing,
            phase: BigInt(total) >= BigInt(existing.totalBytes) ? "Verifying" : "Transferring",
            bytesDoneTotal: total,
            progressRatio: ratioFromDecimalStrings(total, existing.totalBytes),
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
      const isViewingThisPeer = isViewingPeer(state, event.peer_id);
      return withChatPreview({
        ...state,
        chatMessagesByPeer: {
          ...state.chatMessagesByPeer,
          [event.peer_id]: [...list, entry],
        },
        ...(!isViewingThisPeer && withUnread({
          ...state.unreadByPeer,
          [event.peer_id]: (state.unreadByPeer[event.peer_id] ?? 0) + 1,
        })),
      }, entry);
    }

    case "broadcast_start_report":
      return applyStartReport(state, event);

    case "chat_sent": {
      // 1) Preferred DEC-023 path: match exact correlation_id, fail-closed on prototype keys or peer_id disagreement.
      if (event.correlation_id !== undefined) {
        if (!Object.hasOwn(state.pendingChatByCorrelationId, event.correlation_id)) {
          if (!event.peer_id) return state;
          const late = state.chatMessagesByPeer[event.peer_id]?.find(
            (m) => m.awaitingLateAck && m.correlationId === event.correlation_id,
          );
          return late ? resolvePendingChatAck(state, event.peer_id, late.msgId, event.msg_id) : state;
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
        if (pendingId === undefined || state.chatMessagesByPeer[event.peer_id]?.filter(
          (m) => m.direction === "out" && m.status === "sending").length !== 1) {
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
      const matches = Object.values(state.chatMessagesByPeer).flatMap((list) => list.filter((m) =>
        m.msgId === event.msg_id && m.direction === "out" && (m.status === "sent" || m.status === "unconfirmed")));
      const msg = matches.length === 1 ? matches[0] : undefined;
      return msg ? acceptDelivered(state, msg, event.status === "Duplicate") : state;
    }

    case "chat_failed": {
      const matches = Object.values(state.chatMessagesByPeer).flatMap((list) => list.filter((m) =>
        m.direction === "out" && (event.msg_id === null ? m.status === "sending"
          : m.msgId === event.msg_id)));
      const match = matches.length === 1 ? matches[0] : undefined;
      if (match && match.status !== "sent" && match.status !== "sending") return state;
      if (match && isSentViaRelay(match)) return deliveryUnconfirmed(state, match);
      const detail = deliveryErrorCopy(event.code, state.activeView);
      return {
        ...(match ? failChat(state, match, "未发送", false, event.code) : state),
        lastError: { code: event.code, detail, sessionId: null, timestampMs: nowMs },
        toasts: pushToast(state.toasts, {
          id: `chat-fail-${event.code}`, message: `消息发送失败：${detail}`, tone: "warning",
        }, nowMs),
      };
    }

    case "diagnostic_ready": {
      if (state.diagnosticPendingPeerId === null) return state;
      if (state.diagnosticPendingPeerId !== state.selectedPeerForChat) {
        return { ...state, diagnosticPendingPeerId: null };
      }
      const tierMeta = getConnTierMeta(connTierEnumToNumber(event.report.selectedTier));
      return {
        ...state,
        diagnosticPendingPeerId: null,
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

    case "coord_server_status_changed": {
      const old = state.coordServer;
      const stale = !event.enabled || event.state === "error" || (old && (old.addr !== event.addr || old.partition !== event.partition));
      return {
        ...(stale ? retireDirectoryCandidates(state) : state),
        coordServer: event,
        preferences: {
          ...state.preferences,
          coord_server_enabled: event.enabled,
          coord_server_addr: event.addr,
          coord_partition: event.partition,
        },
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
        portal: { ...state.portal, current_pin: null, compat_pin: null },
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
      return {
        ...state,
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
          // Neither PIN is carried by this event. Wait for the owning
          // session's newest snapshot, including on expiry and manual return.
          current_pin: null,
          compat_enabled: event.enabled,
          compat_port: event.enabled ? event.port : null,
          compat_pin: null,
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
      const settled = settleInquiry(state, event.address);
      if (state.pendingInquiry === settled.pendingInquiry) return settled;
      return {
        ...settled,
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
          deviceName: item.display_name === `peer:${item.peer_id.slice(0, 8)}` ? base.deviceName : item.display_name || base.deviceName,
          alias: item.alias ?? null,
          trustState: item.visual_state,
          addresses: item.last_addrs.length > 0 ? item.last_addrs : base.addresses,
          tcpPort: item.last_tcp_port ?? base.tcpPort,
          // last_tier describes past contact. Only a live connection event sets tier.
          tier: base.tier,
          lastSeenMs: Number.isFinite(parsedLastSeen) ? parsedLastSeen : base.lastSeenMs,
          presence: base.tier !== null && base.tier !== 4 ? "online" : item.presence,
        };
        nextPeers = { ...nextPeers, [item.peer_id]: item.visual_state === "Trusted" ? nextPeer : retireRelay(nextPeer) };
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
      // A reconnect may have missed chat_delivered. Only a persisted, delivered
      // send with the same peer and message ID can resolve that uncertainty.
      let reconciled = state;
      for (const item of event.items) {
        if (item.kind !== "chat" || item.direction !== "send" || item.delivery_state !== "delivered") continue;
        const msg = reconciled.chatMessagesByPeer[event.peer_id]?.find((m) => m.msgId === item.msg_id &&
          m.direction === "out" && (m.status === "unconfirmed" || isSentViaRelay(m)));
        if (msg) reconciled = acceptDelivered(reconciled, msg, false);
      }
      const existingMsgs = reconciled.chatMessagesByPeer[event.peer_id] ?? [];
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
        ...reconciled,
        chatMessagesByPeer: {
          ...reconciled.chatMessagesByPeer,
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
      // A degraded store emits empty placeholder pages. They cannot invalidate
      // live arrivals. A truncated page is authoritative only for its own rows.
      if ((state.historyDegradedNotice || (state.started && !state.historyAvailable)) &&
          event.conversations.length === 0) return state;
      const counts: Record<string, number> = event.truncated ? { ...state.unreadByPeer } : {};
      for (const conv of event.conversations) {
        const viewed = isViewingPeer(state, conv.peer_id);
        if (viewed || conv.unread_count === "0") delete counts[conv.peer_id];
        else counts[conv.peer_id] = Number(conv.unread_count);
      }
      return {
        ...state,
        recentConversations: event.conversations,
        recentConversationsTruncated: event.truncated,
        ...withUnread(counts),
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
        unreadablePreference: null,
        materialMode: nextMat,
        themePreference: vals.appearance,
        reducedMotionPreference: nextMotion,
        // host_env describes the live directory, including an environment override.
        receiveDirOverride: state.hostEnv.receive_dir ?? vals.receive_dir,
        receiveDirSet: state.hostEnv.receive_dir !== null || vals.receive_dir !== null,
        hostEnv: { ...state.hostEnv, device_name: vals.device_name ?? state.hostEnv.device_name },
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
      } else if (key === "device_name" && nextPrefs.device_name !== null) {
        nextHostEnv = { ...nextHostEnv, device_name: nextPrefs.device_name };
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
        const diff = BigInt(state.receivedFilesTotalMatched) - BigInt(state.receivedFiles.length - nextItems.length);
        nextTotal = (diff > 0n ? diff : 0n).toString();
      } catch {
        nextTotal = String(nextItems.length);
      }
      const msg = event.skipped_item_ids.length > 0
        ? `已移除 ${removedSet.size} 条记录，跳过 ${event.skipped_item_ids.length} 条。未删除硬盘文件。`
        : removedSet.size > 0
          ? `已移除 ${removedSet.size} 条记录（未删除硬盘文件）`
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
        portalSessionsAuthorized: 0,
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
      const startId = (event.session_id === null && event.detail === "a selected transfer target was unavailable") ||
        (event.session_id !== null && event.detail === "one transfer target did not start")
        ? startErrorId(event.code) : null;
      const notice: CoreErrorNotice = {
        code: event.code,
        detail: deliveryErrorCopy(event.code, state.activeView),
        sessionId: event.session_id,
        timestampMs: nowMs,
      };
      return {
        ...state,
        trustStoreState: isFatalTrustError ? "corrupt_or_unreadable" : state.trustStoreState,
        historyAvailable: isHistoryDegraded ? false : state.historyAvailable,
        historyDegradedNotice: isHistoryDegraded ? HISTORY_DEGRADED_NOTICE : state.historyDegradedNotice,
        receivedFilesLoading: isHistoryDegraded ? false : state.receivedFilesLoading,
        receivedFilesAppending: isHistoryDegraded ? false : state.receivedFilesAppending,
        lastError: notice,
        persistentError: isFatalTrustError || isPersistentPublishError ? notice : state.persistentError,
        toasts:
          isFatalTrustError ||
          isPersistentPublishError ||
          isHistoryDegraded ||
          (startId !== null && state.toasts.items.some((item) => item.id === startId && item.expiresAtMs > nowMs))
            ? state.toasts
            : pushToast(
                state.toasts,
                {
                  id: startId ?? `err-${event.code}`,
                  message: notice.detail,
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
    case "WINDOW_FOREGROUND": {
      const next = { ...state, windowForeground: action.active };
      return { ...next, ...clearViewedUnread(next, next.activeView, next.selectedPeerForChat) };
    }
    case "SERVICE_CONNECTED":
      return { ...state, serviceStatus: "connected" };
    case "PREFERENCE_UNREADABLE":
      return { ...state, preferencesLoaded: false, unreadablePreference: action.key };
    case "SERVICE_DISCONNECTED":
    case "SERVICE_RECONNECT":
      return {
        ...interruptPendingChats(state),
        serviceStatus: action.type === "SERVICE_DISCONNECTED" ? "disconnected" : "connecting",
        started: false,
        preferencesLoaded: false,
        unreadablePreference: null,
        discoveryListening: null,
        discoveryPortIsDefault: null,
        deviceId: null,
        listenPort: null,
        pendingUnpairedSend: null,
        pairingModal: null,
        httpCompatDialogOpen: false,
        myDeviceSheetOpen: false,
        mismatchRevokePeerId: null,
        pendingInquiry: null,
        inquiriesInFlight: [],
        diagnosticPendingPeerId: null,
        diagnosticReport: null,
        peers: {},
        peerOrder: [],
        fanoutSelectedPeerIds: [],
        ...expireAttempt(state, Infinity),
        fanoutSending: false,
        singleFanoutSources: undefined,
        portal: DISCONNECTED_PORTAL_SNAPSHOT,
        portalBusy: false,
        portalWarning: null,
        coordServer: null,
        relayHost: { listening: false, address: null, expiresAtMs: null },
        issuedRelayInvites: { sender: null, receiver: null },
      };
    case "SET_DIAGNOSTIC_PENDING":
      return { ...state, diagnosticPendingPeerId: action.peerId, diagnosticReport: null };
    case "START_INQUIRY": {
      if (inquiryBlock(state, action.address, action.atMs) !== 0) return state;
      const { id, address, atMs } = action;
      return {
        ...state,
        pendingInquiry: { id, address, deadline: atMs + INQUIRY_WINDOW_MS },
        lastInquiryAtMs: atMs,
        // Five seconds between requests and a 30 s retention bound keep at most six.
        inquiriesInFlight: [
          ...state.inquiriesInFlight.filter((attempt) => attempt.deadline > atMs),
          { id, address, deadline: atMs + INQUIRY_ORPHAN_MS },
        ],
        lastInquiryFailure: null, inquiryPreview: null,
      };
    }
    case "INQUIRY_PUBLISHED":
      // Core enqueues exactly one terminal event before replying. IPC may
      // deliver the reply first. Never retire a still-visible request early.
      return {
        ...state,
        inquiriesInFlight: state.inquiriesInFlight.map((attempt) => attempt.id !== action.id ? attempt : {
          ...attempt,
          deadline: Math.min(attempt.deadline, Math.max(
            state.pendingInquiry?.id === action.id ? state.pendingInquiry.deadline : 0,
            action.atMs + INQUIRY_EVENT_GRACE_MS,
          )),
        }),
      };
    case "INQUIRY_REJECTED": {
      const inquiriesInFlight = state.inquiriesInFlight.filter((attempt) => attempt.id !== action.id);
      if (state.pendingInquiry?.id !== action.id) return { ...state, inquiriesInFlight };
      return {
        ...state, inquiriesInFlight, pendingInquiry: null,
        toasts: pushToast(state.toasts, { id: "cmd-err-inquire_peer", message: action.message, tone: "warning" }, state.nowMs),
      };
    }
    case "CLEAR_INQUIRY_FAILURE":
      return { ...state, lastInquiryFailure: null };
    case "CONFIRM_STAGED_PAIRING": {
      const p = state.pendingUnpairedSend;
      if (p?.peerId !== action.peerId || p.code !== action.code || state.pairingModal?.code !== action.code) return state;
      return { ...state, pendingUnpairedSend: { ...p, confirmed: true } };
    }
    case "ACCEPT_STAGED_PAIRING":
      return state.pendingUnpairedSend?.id === action.id && state.pendingUnpairedSend.confirmed
        ? { ...state, pendingUnpairedSend: { ...state.pendingUnpairedSend, accepted: true } } : state;
    case "CLEAR_STAGED_PAIRING":
      return state.pendingUnpairedSend?.id === action.id ? { ...state, pendingUnpairedSend: null } : state;
    case "SET_VIEW": {
      return {
        ...state,
        activeView: action.view,
        toasts: switchToastView(state.toasts, action.view),
        ...clearViewedUnread(state, action.view, state.selectedPeerForChat),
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
        receiveDirOverride: action.env.receive_dir,
        receiveDirSet: action.env.receive_dir !== null || state.receiveDirSet,
      };
    }

    case "PORTAL_OPERATION":
      return { ...state, portalBusy: action.busy, portalWarning: action.warning };
    case "SET_PORTAL_SNAPSHOT":
      return {
        ...state,
        portal: action.snapshot.compat_enabled
          ? { ...action.snapshot, current_pin: null,
              compat_pin: action.snapshot.compat_pin === action.snapshot.current_pin ? null : action.snapshot.compat_pin }
          : { ...action.snapshot, compat_pin: null, compat_port: null, compat_expires_at_ms: null },
        httpCompatDialogOpen: action.snapshot.compat_enabled ? false : state.httpCompatDialogOpen,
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
        preferences: { ...state.preferences, receive_dir: action.path },
        persistentError: state.persistentError?.code === "DiskPublishUnsupportedFs" ? null : state.persistentError,
        receiveDirOverride: action.path,
        hostEnv: { ...state.hostEnv, receive_dir: action.path },
      };

    case "SET_BACKUP_MANIFEST":
      return { ...state, backupManifest: action.manifest };

    case "SELECT_CHAT_PEER":
      return {
        ...state,
        selectedPeerForChat: action.peerId,
        diagnosticReport: state.selectedPeerForChat === action.peerId ? state.diagnosticReport : null,
        ...clearViewedUnread(state, state.activeView, action.peerId),
      };

    case "SET_CHAT_DRAFT":
      return {
        ...state,
        draftOwnerByPeer: { ...state.draftOwnerByPeer, [action.peerId]: null },
        chatDraftsByPeer: {
          ...state.chatDraftsByPeer,
          [action.peerId]: action.draft,
        },
      };

    case "REQUEST_RELAY_CHAT":
    case "RELAY_CHAT_REQUEST_FAILED": {
      const peer = state.peers[action.peerId];
      const chat = peer?.relayChat;
      if (!peer || !chat || chat.bootstrap === "awaiting_replay_policy" ||
          !isRelayPeer(peer) || chat.sessionId !== action.sessionId ||
          peer.trustState !== "Trusted" || state.trustStoreState !== "healthy") return state;
      const failed = action.type === "RELAY_CHAT_REQUEST_FAILED";
      if (failed ? chat.request !== action.request : chat.request !== undefined) return state;
      // Closing blocks sends immediately. Enabling waits for the Core event,
      // irrespective of the command promise's resolution order.
      const relayChat: RelayChat = failed ? failRelayRequest(chat) : {
        sessionId: chat.sessionId, state: "forbid", request: action.request, closedLocally: !action.request.allow,
      };
      const next = !failed && !action.request.allow ? interruptPendingChats(state, action.peerId) : state;
      return { ...next, peers: { ...state.peers, [action.peerId]: { ...peer, relayChat } } };
    }

    case "ADD_LOCAL_CHAT_SENDING": {
      nextLocalChatSeq += 1;
      const msgId = action.correlationId ? `local-${action.correlationId}` : `local-${state.nowMs}-${nextLocalChatSeq}`;
      const existing = state.chatMessagesByPeer[action.peerId] ?? [];
      const correlationId = action.correlationId ?? null;
      const entry: ChatMessageEntry = {
        msgId,
        peerId: action.peerId,
        direction: "out",
        body: action.body,
        utcMs: String(action.atMs ?? state.nowMs),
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
        draftOwnerByPeer: action.retryOf && state.draftOwnerByPeer[action.peerId] !== action.retryOf
          ? state.draftOwnerByPeer : { ...state.draftOwnerByPeer, [action.peerId]: correlationId ?? msgId },
        chatDraftsByPeer: action.retryOf && state.draftOwnerByPeer[action.peerId] !== action.retryOf
          ? state.chatDraftsByPeer : { ...state.chatDraftsByPeer, [action.peerId]: "" },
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

    case "FANOUT_ACK":
      return acknowledgeAttempt(state, action.id, action.attempt, action.accepted);
    case "DISMISS_FANOUT_BATCH":
      return {
        ...state,
        fanoutBatches: state.fanoutBatches.filter((batch) => batch.id !== action.id || batch.deadline !== null),
      };
    case "BEGIN_FANOUT_BATCH":
      return state.fanoutSending ? state : {
        ...state, ...beginAttempt(state, action.batch),
        toasts: { ...state.toasts, items: state.toasts.items.filter((item) => !item.id.startsWith(START_ERROR_PREFIX)) },
      };
    case "SET_FANOUT_SENDING":
      // A reply from a previous service connection cannot consume a new
      // selection or release another batch's lock, even for identical paths.
      if (!action.busy && action.sources !== state.singleFanoutSources) return state;
      // A retry can partially succeed before the previous refusal expires.
      return {
        ...state,
        fanoutSending: action.busy,
        singleFanoutSources: action.busy ? action.sources : undefined,
        pendingSources: action.ok ? state.pendingSources.filter((path) => !action.sources?.includes(path)) : state.pendingSources,
        toasts: action.busy
          ? { ...state.toasts, items: state.toasts.items.filter((item) => !item.id.startsWith(START_ERROR_PREFIX)) }
          : state.toasts,
      };
    case "FILE_SEND_RESULT": {
      const prev = state.failedFilesByPeer[action.peerId] ?? [];
      const paths = action.ok ? prev.filter((p) => !action.paths.includes(p))
        : Array.from(new Set([...prev, ...action.paths]));
      return { ...state, failedFilesByPeer: { ...state.failedFilesByPeer, [action.peerId]: paths } };
    }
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
        if (rec.phase !== "PeerSaved" && rec.phase !== "Cancelled" && rec.phase !== "Rejected") {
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
      if (action.open && (state.pairingModal || state.mismatchRevokePeerId || state.myDeviceSheetOpen)) return state;
      return { ...state, httpCompatDialogOpen: action.open };

    case "SET_PAIRING_MODAL":
      return action.modal ? {
        ...state, pairingModal: action.modal, myDeviceSheetOpen: false,
        httpCompatDialogOpen: false, mismatchRevokePeerId: null,
      } : { ...state, pairingModal: null, pendingUnpairedSend: null };

    case "SET_MISMATCH_REVOKE_PEER":
      if (action.peerId && (state.pairingModal || state.httpCompatDialogOpen || state.myDeviceSheetOpen)) return state;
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
          [action.peerId]: { ...retireRelay(existing), tier: action.tier },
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

    case "TICK_CLOCK": {
      const clock = retireDirectoryCandidates(state, action.nowMs);
      return {
        ...clock,
        nowMs: action.nowMs,
        ...expireAttempt(state, action.nowMs),
        peers: expireRelayRequests(clock.peers, action.nowMs),
        pendingUnpairedSend: state.pendingUnpairedSend && action.nowMs >= state.pendingUnpairedSend.expiresAtMs
          ? null : state.pendingUnpairedSend,
        pendingInquiry: state.pendingInquiry && action.nowMs >= state.pendingInquiry.deadline ? null : state.pendingInquiry,
        inquiriesInFlight: state.inquiriesInFlight.filter((attempt) => attempt.deadline > action.nowMs),
        lastInquiryFailure: state.pendingInquiry && action.nowMs >= state.pendingInquiry.deadline
          ? { address: state.pendingInquiry.address, reason: "no_reply" } : state.lastInquiryFailure,
        toasts: pruneExpiredToasts(state.toasts, action.nowMs),
      };
    }

    case "SET_CONVERSATIONS_TAB":
      return { ...state, conversationsTab: action.tab };

    case "SET_INSPECTOR_OPEN":
      return { ...state, inspectorOpen: action.open };

    case "SET_MY_DEVICE_SHEET":
      if (action.open && (state.pairingModal || state.httpCompatDialogOpen || state.mismatchRevokePeerId)) return state;
      return { ...state, myDeviceSheetOpen: action.open };

    case "MARK_RESCAN_TRIGGERED":
      return { ...state, lastRescanAtMs: action.atMs };

    case "SET_INQUIRY_PREVIEW":
      return { ...state, inquiryPreview: action.preview, lastInquiryFailure: null, pendingInquiry: null };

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

    case "CHAT_SEND_FAILED": {
      if (state.serviceStatus === "disconnected") return state;
      const msg = state.chatMessagesByPeer[action.peerId]?.find((m) =>
        m.correlationId === action.correlationId && (m.status === "sending" || (m.awaitingLateAck && !action.timedOut)));
      return msg ? failChat(state, msg, action.statusNote, action.timedOut) : state;
    }

    case "MARK_OFFLINE_SEND_FAILED": {
      const probe = state.offlineSendProbeByPeer[action.peerId];
      if (!probe || probe.timedOut) return state;
      const note = action.statusNote ?? "未发送（对方不在线）";
      const matches = state.chatMessagesByPeer[action.peerId]?.filter((m) =>
        m.status === "sending" && m.direction === "out" && m.body === probe.body);
      if (matches?.length !== 1 || !matches[0]) return state;
      return {
        ...failChat(state, matches[0], note, true),
        offlineSendProbeByPeer: { ...state.offlineSendProbeByPeer, [action.peerId]: { ...probe, timedOut: true } },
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

    case "INVALIDATE_SAVED_ITEM":
      return {
        ...state,
        receivedFiles: state.receivedFiles.map((row) =>
          row.item_id === action.item.item_id && row.session_id === action.item.session_id &&
          row.file_index === action.item.file_index && row.saved_at_ms === action.item.saved_at_ms
            ? { ...row, exists_on_disk: false } : row),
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

    case "CORE_EVENT": {
      const next = applyCoreEvent(state, action.event);
      const p = next.pendingUnpairedSend;
      const healthy = next.trustStoreState === "healthy";
      const selected = next.fanoutSelectedPeerIds.filter((id) =>
        next.peers[id]?.trustState === "Trusted" && healthy);
      const peer = p ? next.peers[p.peerId] : undefined;
      const invalid = p !== null && (
        !healthy || !peer || peer.trustState === "MismatchLocked" ||
        (action.event.type === "trust_changed" && action.event.peer_id === p.peerId &&
          !["Pending", "Trusted"].includes(action.event.visual_state)) ||
        (action.event.type === "known_peers_snapshot" && peer.trustState === "Revoked") ||
        (p.ready && peer.trustState !== "Trusted")
      );
      if (!invalid && healthy && selected.length === next.fanoutSelectedPeerIds.length) return next;
      return {
        ...next,
        peers: healthy || state.trustStoreState !== "healthy" ? next.peers :
          Object.fromEntries(Object.entries(next.peers).map(([id, entry]) => [id, retireRelay(entry)])),
        fanoutSelectedPeerIds: selected,
        pendingUnpairedSend: invalid ? null : p,
        pairingModal: healthy ? next.pairingModal : null,
      };
    }
  }
}
