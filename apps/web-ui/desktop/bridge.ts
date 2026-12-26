// SPDX-License-Identifier: MIT OR Apache-2.0
// Thin Tauri 2 IPC adapter with mandatory Zod v4 validation on every command, event, and snapshot.
// Outside Tauri (browser preview), returns an honest disconnected/read-only preview state.

import { z } from "zod";
import {
  backupManifestSchema,
  copySavedItemPathArgsSchema,
  coreCommandSchema,
  coreEventSchema,
  hostCommandErrorSchema,
  hostEnvSchema,
  portalSnapshotSchema,
  resolveSavedItemForForwardArgsSchema,
  revealSavedItemArgsSchema,
  safeAbsolutePathSchema,
  savedItemPathSchema,
} from "../shared/schemas.js";
import type {
  BackupManifest,
  CoreCommand,
  CoreEvent,
  HostCommandError,
  HostEnv,
  PortalSnapshot,
} from "../shared/schemas.js";

export type HostActionResult =
  | { readonly ok: true }
  | { readonly ok: false; readonly error: HostCommandError };

type VerifiedItemResult =
  | { readonly ok: true; readonly path: string }
  | { readonly ok: false; readonly error: HostCommandError };

const nativeDropPayloadSchema = z.strictObject({
  paths: z.array(safeAbsolutePathSchema),
});

interface TauriEventEnvelope {
  readonly event: string;
  readonly id?: number;
  readonly payload: unknown;
}

interface TauriInternals {
  invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown>;
  unregisterCallback?(id: number): void;
  transformCallback?(callback: (event: TauriEventEnvelope) => void, once?: boolean): number;
}

interface TauriPublicEventApi {
  listen(
    event: string,
    handler: (event: TauriEventEnvelope) => void,
  ): Promise<() => void>;
}

interface TauriPublicCoreApi {
  invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown>;
}

interface TauriGlobal {
  readonly core?: TauriPublicCoreApi;
  readonly event?: TauriPublicEventApi;
}

declare global {
  interface Window {
    readonly __TAURI_INTERNALS__?: TauriInternals;
    readonly __TAURI__?: TauriGlobal;
  }
}

export function isTauriRuntime(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  return (
    typeof window.__TAURI_INTERNALS__?.invoke === "function" ||
    typeof window.__TAURI__?.core?.invoke === "function"
  );
}

async function invokeTauri(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  if (typeof window === "undefined") {
    throw new Error("TAURI_IPC_UNAVAILABLE");
  }
  const internals = window.__TAURI_INTERNALS__;
  if (internals !== undefined && typeof internals.invoke === "function") {
    return internals.invoke(cmd, args);
  }
  const pubCore = window.__TAURI__?.core;
  if (pubCore !== undefined && typeof pubCore.invoke === "function") {
    return pubCore.invoke(cmd, args);
  }
  throw new Error("TAURI_IPC_UNAVAILABLE");
}

async function listenTauri(
  eventName: string,
  handler: (payload: unknown) => void,
): Promise<() => void> {
  if (typeof window === "undefined") {
    throw new Error("TAURI_IPC_UNAVAILABLE");
  }
  const pubEvent = window.__TAURI__?.event;
  if (pubEvent !== undefined && typeof pubEvent.listen === "function") {
    return pubEvent.listen(eventName, (ev) => {
      handler(ev.payload);
    });
  }
  const internals = window.__TAURI_INTERNALS__;
  if (
    internals !== undefined &&
    typeof internals.invoke === "function" &&
    typeof internals.transformCallback === "function"
  ) {
    const callbackId = internals.transformCallback((ev) => {
      handler(ev.payload);
    }, false);
    try {
      const eventId = z.number().int().nonnegative().parse(await internals.invoke("plugin:event|listen", {
        event: eventName,
        target: { kind: "Any" },
        handler: callbackId,
      }));
      return () => {
        internals.unregisterCallback?.(callbackId);
        void internals.invoke("plugin:event|unlisten", { event: eventName, eventId }).catch(() => {});
      };
    } catch (err) {
      internals.unregisterCallback?.(callbackId);
      throw err;
    }
  }
  throw new Error("TAURI_IPC_UNAVAILABLE");
}

export const PREVIEW_HOST_ENV: HostEnv = {
  platform: "preview",
  dmabuf_disabled: false,
  default_material: "solid",
  tray_available: false,
  receive_dir: null,
  compat_publish_mode: false,
  device_name: "预览环境（未连接后端）",
  app_version: "0.1.0-preview",
};

export const DISCONNECTED_PORTAL_SNAPSHOT: PortalSnapshot = {
  running: false,
  urls: [],
  fingerprint_hex: null,
  port: null,
  display_host: null,
  current_pin: null,
  compat_enabled: false,
  compat_port: null,
  compat_pin: null,
  compat_expires_at_ms: null,
  locked_until_ms: null,
};

export async function sendCommand(cmd: CoreCommand): Promise<void> {
  const validated = coreCommandSchema.parse(cmd);
  if (!isTauriRuntime()) {
    throw new Error("PREVIEW_MODE_READ_ONLY");
  }
  await invokeTauri("core_command", { command: validated });
}

export async function getHostEnv(): Promise<HostEnv> {
  if (!isTauriRuntime()) {
    return PREVIEW_HOST_ENV;
  }
  const raw = await invokeTauri("host_env");
  return hostEnvSchema.parse(raw);
}

export async function getPortalSnapshot(): Promise<PortalSnapshot> {
  if (!isTauriRuntime()) {
    return DISCONNECTED_PORTAL_SNAPSHOT;
  }
  const raw = await invokeTauri("portal_snapshot");
  return portalSnapshotSchema.parse(raw);
}

export async function setCompatPublishMode(enabled: boolean): Promise<void> {
  const validated = z.boolean().parse(enabled);
  await sendCommand({ type: "set_compat_publish_mode", enabled: validated });
}

export async function exportBackupSummary(): Promise<BackupManifest> {
  if (!isTauriRuntime()) {
    throw new Error("PREVIEW_MODE_READ_ONLY");
  }
  const raw = await invokeTauri("export_backup_summary");
  return backupManifestSchema.parse(raw);
}

const pickedPathsSchema = z.array(safeAbsolutePathSchema);
const pickedDirSchema = safeAbsolutePathSchema.nullable();

export async function pickFiles(): Promise<string[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  try {
    const raw = await invokeTauri("pick_files");
    const parsed = pickedPathsSchema.safeParse(raw);
    return parsed.success ? parsed.data : [];
  } catch {
    return [];
  }
}

export async function pickDirectory(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  try {
    const raw = await invokeTauri("pick_directory");
    const parsed = pickedDirSchema.safeParse(raw);
    return parsed.success ? parsed.data : null;
  } catch {
    return null;
  }
}

export async function sendPortalLifecycleCommand(
  running: boolean,
  port?: number,
): Promise<void> {
  const enabled = z.boolean().parse(running);
  const command: CoreCommand = coreCommandSchema.parse({
    type: "web_portal",
    action: enabled ? { start: port !== undefined ? { port } : {} } : "stop",
  });
  if (!isTauriRuntime()) {
    throw new Error("PREVIEW_MODE_READ_ONLY");
  }
  await invokeTauri("core_command", { command });
}

function normalizeHostError(err: unknown, fallbackCode: HostCommandError["code"], detail: string): HostCommandError {
  const parsed = hostCommandErrorSchema.safeParse(err);
  if (parsed.success) {
    return parsed.data;
  }
  if (typeof err === "string") {
    try {
      const jsonParsed = hostCommandErrorSchema.safeParse(JSON.parse(err));
      if (jsonParsed.success) {
        return jsonParsed.data;
      }
    } catch {
      // Fall through to generic host error without echoing raw stderr/paths.
    }
  }
  return { code: fallbackCode, detail };
}

export async function openReceiveDir(): Promise<HostActionResult> {
  if (!isTauriRuntime()) {
    return { ok: false, error: { code: "UnsupportedPlatform", detail: "preview mode" } };
  }
  try {
    await invokeTauri("open_receive_dir");
    return { ok: true };
  } catch (err) {
    return {
      ok: false,
      error: normalizeHostError(err, "IoError", "failed to open receive directory"),
    };
  }
}

export async function revealSavedItem(
  sessionId: string,
  itemIndex: number,
): Promise<HostActionResult> {
  const parsed = revealSavedItemArgsSchema.safeParse({
    session_id: sessionId,
    item_index: itemIndex,
  });
  if (!parsed.success) {
    return { ok: false, error: { code: "ProtocolViolation", detail: "invalid item locator" } };
  }
  if (!isTauriRuntime()) {
    return { ok: false, error: { code: "UnsupportedPlatform", detail: "preview mode" } };
  }
  try {
    await invokeTauri("reveal_saved_item", {
      session_id: parsed.data.session_id,
      item_index: parsed.data.item_index,
    });
    return { ok: true };
  } catch (err) {
    return {
      ok: false,
      error: normalizeHostError(err, "IoError", "failed to reveal item"),
    };
  }
}

async function verifiedItemPath(
  command: "resolve_saved_item_for_forward" | "copy_saved_item_path",
  sessionId: string,
  itemIndex: number,
): Promise<VerifiedItemResult> {
  const schema = command === "copy_saved_item_path"
    ? copySavedItemPathArgsSchema : resolveSavedItemForForwardArgsSchema;
  const args = schema.safeParse({ session_id: sessionId, item_index: itemIndex });
  if (!args.success) {
    return { ok: false, error: { code: "ProtocolViolation", detail: "invalid item locator" } };
  }
  if (!isTauriRuntime()) {
    return { ok: false, error: { code: "UnsupportedPlatform", detail: "preview mode" } };
  }
  try {
    const result = savedItemPathSchema.safeParse(await invokeTauri(command, args.data));
    return result.success
      ? { ok: true, path: result.data }
      : { ok: false, error: { code: "UnsafePath", detail: "invalid item path" } };
  } catch (err) {
    return { ok: false, error: normalizeHostError(err, "IoError", "cannot verify saved item") };
  }
}

export function resolveSavedItemForForward(sessionId: string, itemIndex: number): Promise<VerifiedItemResult> {
  return verifiedItemPath("resolve_saved_item_for_forward", sessionId, itemIndex);
}

export async function copySavedItemPath(
  sessionId: string, itemIndex: number, isCurrent: () => boolean = () => true,
): Promise<HostActionResult> {
  const stale: HostActionResult = { ok: false, error: { code: "ProtocolViolation", detail: "stale item" } };
  if (!isCurrent()) return stale;
  const verification = verifiedItemPath("copy_saved_item_path", sessionId, itemIndex);
  const unavailable: HostActionResult = { ok: false, error: { code: "IoError", detail: "clipboard unavailable" } };
  // WKWebView and WebKitGTK require the clipboard operation during the
  // original click. Supply promised text only after the host authorizes it.
  if (typeof window !== "undefined" && "webkit" in window && typeof ClipboardItem === "function" &&
      typeof navigator.clipboard?.write === "function") {
    const text = verification.then((result) => {
      if (!result.ok || !isCurrent()) throw new Error("unavailable item");
      return new Blob([result.path], { type: "text/plain" });
    });
    // A denied write may reject before the browser consumes the promise.
    void text.catch(() => {});
    try {
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": text })]);
      return { ok: true };
    } catch {
      const result = await verification;
      return result.ok ? (isCurrent() ? unavailable : stale) : result;
    }
  }
  const result = await verification;
  if (!result.ok) return result;
  if (!isCurrent()) return stale;
  try {
    await navigator.clipboard.writeText(result.path);
    return { ok: true };
  } catch {
    return unavailable;
  }
}

const connectionEventHeader = z.object({
  type: z.enum(["peer_connection_changed", "relay_chat_policy_changed", "trust_changed",
    "trust_mismatch_detected", "known_peers_snapshot", "started"]),
});

export async function subscribeEvents(
  onEvent: (ev: CoreEvent) => void,
  onInvalidPayload?: (reason: string, affectsConnection: boolean) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listenTauri("core-event", (payload) => {
    const parsed = coreEventSchema.safeParse(payload);
    if (parsed.success) {
      onEvent(parsed.data);
    } else {
      onInvalidPayload?.("后端事件未通过契约校验，已丢弃", connectionEventHeader.safeParse(payload).success);
    }
  });
}

export async function subscribeNativeFileDrop(
  onPaths: (paths: readonly string[]) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listenTauri("native-file-drop", (payload) => {
    if (Array.isArray(payload)) {
      const parsedArray = pickedPathsSchema.safeParse(payload);
      if (parsedArray.success && parsedArray.data.length > 0) {
        onPaths(parsedArray.data);
      }
      return;
    }
    const parsedObj = nativeDropPayloadSchema.safeParse(payload);
    if (parsedObj.success && parsedObj.data.paths.length > 0) {
      onPaths(parsedObj.data.paths);
    }
  });
}
