// SPDX-License-Identifier: MIT OR Apache-2.0
// In-memory simulated Tauri Command/Event bridge enforcing ipc_schemas.ts fail-closed validation.

import {
  HTTP_COMPAT_CONFIRM_PHRASE,
  createGenerationGate,
  validateBackupManifest,
  validateIpcCommand,
  validateIpcEvent,
  validatePortalPinRequest,
  validatePortalPinResponse,
  type BackupManifest,
  type GenerationGate,
  type IpcCommand,
  type IpcEvent,
  type PortalPinRequest,
  type PortalPinResponse,
  type SafeParseResult,
  type SchemaIssue,
} from "@gy-kit/ipc_schemas.js";

export type BridgeLogKind =
  | "cmd_accepted"
  | "cmd_rejected"
  | "evt_accepted"
  | "evt_rejected"
  | "evt_stale_dropped"
  | "backup_accepted"
  | "backup_rejected"
  | "portal_rejected";

export interface BridgeLogEntry {
  readonly seq: number;
  readonly kind: BridgeLogKind;
  readonly label: string;
  readonly code: string;
  readonly detail: string;
  readonly tsMs: number;
}

export interface BridgeStats {
  readonly commandsAccepted: number;
  readonly commandsRejected: number;
  readonly eventsAccepted: number;
  readonly eventsRejected: number;
  readonly staleGenerationDropped: number;
  readonly backupManifestAccepted: number;
  readonly backupManifestRejected: number;
  readonly currentGeneration: number;
  readonly logs: readonly BridgeLogEntry[];
}

export type BridgeEventListener = (event: IpcEvent) => void;

const MAX_LOG_ENTRIES = 24;

function summarizeIssues(issues: readonly SchemaIssue[]): { readonly code: string; readonly detail: string } {
  const first = issues[0];
  if (!first) {
    return { code: "validation_error", detail: "Payload failed runtime schema validation." };
  }
  const pathText = first.path === "" ? "<root>" : first.path;
  return {
    code: first.code,
    detail: `${pathText}: ${first.message}`,
  };
}

export class DesktopMockBridge {
  private readonly genGate: GenerationGate;
  private readonly listeners = new Set<BridgeEventListener>();
  private commandsAccepted = 0;
  private commandsRejected = 0;
  private eventsAccepted = 0;
  private eventsRejected = 0;
  private staleGenerationDropped = 0;
  private backupManifestAccepted = 0;
  private backupManifestRejected = 0;
  private logSeq = 0;
  private logs: BridgeLogEntry[] = [];

  public constructor(initialGeneration = 0) {
    this.genGate = createGenerationGate(initialGeneration);
  }

  public get confirmPhrase(): typeof HTTP_COMPAT_CONFIRM_PHRASE {
    return HTTP_COMPAT_CONFIRM_PHRASE;
  }

  public subscribe(listener: BridgeEventListener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private pushLog(kind: BridgeLogKind, label: string, code: string, detail: string): void {
    this.logSeq += 1;
    const entry: BridgeLogEntry = {
      seq: this.logSeq,
      kind,
      label,
      code,
      detail,
      tsMs: Date.now(),
    };
    this.logs = [entry, ...this.logs].slice(0, MAX_LOG_ENTRIES);
  }

  public invoke(rawCommand: unknown): SafeParseResult<IpcCommand> {
    const parsed = validateIpcCommand(rawCommand);
    if (!parsed.ok) {
      this.commandsRejected += 1;
      const summary = summarizeIssues(parsed.issues);
      this.pushLog("cmd_rejected", "Command 被拒", summary.code, summary.detail);
      return parsed;
    }
    this.commandsAccepted += 1;
    this.pushLog("cmd_accepted", `Command ${parsed.data.cmd}`, "ok", "已通过 ipc_schemas 白名单校验");
    return parsed;
  }

  public emit(
    rawEvent: unknown,
    options?: { readonly strictGeneration?: boolean },
  ): SafeParseResult<IpcEvent> {
    const parsed = validateIpcEvent(rawEvent);
    if (!parsed.ok) {
      this.eventsRejected += 1;
      const summary = summarizeIssues(parsed.issues);
      this.pushLog("evt_rejected", "Event 结构被拒", summary.code, summary.detail);
      return parsed;
    }

    const genCheck =
      options?.strictGeneration === true
        ? this.genGate.accept(parsed.data.generation, { strict: true })
        : this.genGate.accept(parsed.data.generation);

    if (!genCheck.ok) {
      this.staleGenerationDropped += 1;
      const summary = summarizeIssues(genCheck.issues);
      this.pushLog(
        "evt_stale_dropped",
        `Event ${parsed.data.event} 已丢弃`,
        summary.code,
        `gen=${parsed.data.generation} < 当前 ${this.genGate.current()}（迟到/非单调）`,
      );
      return { ok: false, issues: genCheck.issues };
    }

    this.eventsAccepted += 1;
    this.pushLog(
      "evt_accepted",
      `Event ${parsed.data.event}`,
      `gen#${parsed.data.generation}`,
      "已通过 Schema 与单调世代门",
    );
    for (const listener of this.listeners) {
      listener(parsed.data);
    }
    return parsed;
  }

  public validateBackup(rawManifest: unknown): SafeParseResult<BackupManifest> {
    const parsed = validateBackupManifest(rawManifest);
    if (!parsed.ok) {
      this.backupManifestRejected += 1;
      const summary = summarizeIssues(parsed.issues);
      this.pushLog("backup_rejected", "备份清单被拒", summary.code, summary.detail);
      return parsed;
    }
    this.backupManifestAccepted += 1;
    this.pushLog(
      "backup_accepted",
      "备份清单通过",
      "excludeSecrets=true",
      `共 ${parsed.data.recordCount} 条业务记录，零密钥字段`,
    );
    return parsed;
  }

  public validatePinRequest(raw: unknown): SafeParseResult<PortalPinRequest> {
    const parsed = validatePortalPinRequest(raw);
    if (!parsed.ok) {
      const summary = summarizeIssues(parsed.issues);
      this.pushLog("portal_rejected", "PIN 请求被拒", summary.code, summary.detail);
    }
    return parsed;
  }

  public validatePinResponse(raw: unknown): SafeParseResult<PortalPinResponse> {
    const parsed = validatePortalPinResponse(raw);
    if (!parsed.ok) {
      const summary = summarizeIssues(parsed.issues);
      this.pushLog("portal_rejected", "PIN 响应被拒", summary.code, summary.detail);
    }
    return parsed;
  }

  public getStats(): BridgeStats {
    return {
      commandsAccepted: this.commandsAccepted,
      commandsRejected: this.commandsRejected,
      eventsAccepted: this.eventsAccepted,
      eventsRejected: this.eventsRejected,
      staleGenerationDropped: this.staleGenerationDropped,
      backupManifestAccepted: this.backupManifestAccepted,
      backupManifestRejected: this.backupManifestRejected,
      currentGeneration: this.genGate.current(),
      logs: this.logs,
    };
  }
}
