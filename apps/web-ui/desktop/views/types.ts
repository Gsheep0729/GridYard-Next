// SPDX-License-Identifier: MIT OR Apache-2.0
// Shared action interface injected into all 5 desktop views.

import type { CoreCommand } from "../../shared/schemas.js";
import type { DesktopAction, PeerEntry } from "../state.js";

export interface ViewActions {
  readonly runCommand: (cmd: CoreCommand, okToast?: string) => Promise<boolean>;
  readonly pickFilesAndQueue: () => Promise<void>;
  readonly pickFilesForPeer: (peer: PeerEntry) => Promise<void>;
  readonly pickReceiveDir: () => Promise<void>;
  readonly setPortalRunning: (running: boolean) => Promise<boolean>;
  readonly openReceiveDir: () => Promise<void>;
  readonly revealSavedItem: (finalPath: string) => Promise<void>;
  readonly toggleCompatPublishMode: (enabled: boolean) => Promise<void>;
  readonly runExportBackup: () => Promise<void>;
  readonly copyText: (text: string, label: string) => Promise<void>;
  readonly sendChatWithOnDemandProbe: (peer: PeerEntry, body: string) => Promise<void>;
  readonly stageOrSendFilesToPeer: (peer: PeerEntry, paths: readonly string[]) => Promise<void>;
  readonly rescanPeers: () => Promise<void>;
  readonly dispatch: (action: DesktopAction) => void;
}
