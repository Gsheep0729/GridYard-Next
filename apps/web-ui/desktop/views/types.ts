// SPDX-License-Identifier: MIT OR Apache-2.0
// Shared action interface injected into all 5 desktop views.

import type {
  CoreCommand,
  PreferenceKey,
  ReceivedFileCategory,
  ReceivedFileSort,
  ReceivedFileSource,
} from "../../shared/schemas.js";
import type { DesktopAction, PeerEntry, ReceivedFilesFilter } from "../state.js";

export interface ViewActions {
  readonly runCommand: (cmd: CoreCommand, okToast?: string, context?: "fanout") => Promise<boolean>;
  readonly pickFilesAndQueue: () => Promise<void>;
  readonly pickFilesForPeer: (peer: PeerEntry) => Promise<void>;
  readonly pickReceiveDir: () => Promise<void>;
  readonly setPortalRunning: (running: boolean, port?: number) => Promise<boolean>;
  readonly openReceiveDir: () => Promise<void>;
  readonly revealSavedItem: (sessionId: string, itemIndex: number) => Promise<void>;
  readonly toggleCompatPublishMode: (enabled: boolean) => Promise<void>;
  readonly runExportBackup: () => Promise<void>;
  readonly copyText: (text: string, label: string) => Promise<void>;
  readonly sendChatWithOnDemandProbe: (peer: PeerEntry, body: string, retryOf?: string) => Promise<void>;
  readonly stageOrSendFilesToPeer: (peer: PeerEntry, paths: readonly string[]) => Promise<void>;
  readonly rescanPeers: () => Promise<void>;
  readonly refreshPresence: () => Promise<void>;
  readonly loadPeerTimeline: (peerId: string, opts?: { readonly append?: boolean }) => Promise<void>;
  readonly loadReceivedFiles: (opts?: {
    readonly append?: boolean;
    readonly override?: Partial<ReceivedFilesFilter>;
  }) => Promise<void>;
  readonly setPreference: (key: PreferenceKey, value: unknown, okToast?: string) => Promise<boolean>;
  readonly dispatch: (action: DesktopAction) => void;
}

export type { ReceivedFileCategory, ReceivedFileSort, ReceivedFileSource };
