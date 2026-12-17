// SPDX-License-Identifier: MIT OR Apache-2.0

export {};

type InvokeArguments = Record<string, unknown>;
type Invoke = (command: string, args?: InvokeArguments) => Promise<unknown>;
type Unlisten = () => void;

type TauriEvent<T> = {
  payload: T;
};

type TauriCore = {
  invoke: Invoke;
};

type TauriEvents = {
  listen: <T>(event: string, handler: (event: TauriEvent<T>) => void) => Promise<Unlisten>;
};

type TauriGlobal = {
  core?: TauriCore;
  event?: TauriEvents;
};

type HostStatus = {
  dbusAvailable: boolean;
  trayAvailable: boolean;
  message: string;
};

type NativeFileDrop = {
  paths: string[];
  count: number;
};

declare global {
  interface Window {
    __TAURI__?: TauriGlobal;
    __TAURI_INTERNALS__?: { invoke: Invoke };
  }
}

const host = window;
const editor = document.querySelector<HTMLTextAreaElement>("#ime-editor");
const logElement = document.querySelector<HTMLElement>("#event-log");
const dropZone = document.querySelector<HTMLElement>("#drop-zone");
const dropSummary = document.querySelector<HTMLElement>("#drop-summary");
const dbusDot = document.querySelector<HTMLElement>("#dbus-dot");
const trayDot = document.querySelector<HTMLElement>("#tray-dot");
const dbusStatus = document.querySelector<HTMLElement>("#dbus-status");
const trayStatus = document.querySelector<HTMLElement>("#tray-status");
const hostMessage = document.querySelector<HTMLElement>("#host-message");
const sendButton = document.querySelector<HTMLButtonElement>("#send-button");
const clearButton = document.querySelector<HTMLButtonElement>("#clear-button");

if (!editor || !logElement || !dropZone || !dropSummary || !dbusDot || !trayDot || !dbusStatus || !trayStatus || !hostMessage || !sendButton || !clearButton) {
  throw new Error("P0-B1 DOM contract is incomplete");
}

const imeEditor = editor;
const eventLog = logElement;
const nativeDropZone = dropZone;
const nativeDropSummary = dropSummary;
const dbusIndicator = dbusDot;
const trayIndicator = trayDot;
const dbusLabel = dbusStatus;
const trayLabel = trayStatus;
const hostStatusMessage = hostMessage;
const sendControl = sendButton;
const clearControl = clearButton;

let composing = false;

function invoke(command: string, args?: InvokeArguments): Promise<unknown> {
  const globalInvoke = host.__TAURI__?.core?.invoke ?? host.__TAURI_INTERNALS__?.invoke;
  if (!globalInvoke) {
    return Promise.reject(new Error("Tauri invoke API is unavailable; browser preview mode"));
  }
  return globalInvoke(command, args);
}

function listen<T>(eventName: string, handler: (event: TauriEvent<T>) => void): Promise<Unlisten> {
  const globalListen = host.__TAURI__?.event?.listen;
  if (!globalListen) {
    return Promise.reject(new Error("Tauri event API is unavailable; browser preview mode"));
  }
  return globalListen(eventName, handler);
}

function now(): string {
  return new Date().toISOString();
}

function appendLog(eventName: string, detail: string): void {
  const line = `[${now()}] ${eventName}: ${detail}`;
  eventLog.textContent = `${eventLog.textContent}${line}\n`;
  eventLog.scrollTop = eventLog.scrollHeight;
  void invoke("record_ui_log", { event: eventName, detail }).catch(() => undefined);
}

function setDot(dot: HTMLElement, good: boolean): void {
  dot.classList.remove("good", "bad", "warn");
  dot.classList.add(good ? "good" : "bad");
}

function isHostStatus(value: unknown): value is HostStatus {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const record: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    record[key] = entry;
  }
  return typeof record["dbusAvailable"] === "boolean" &&
    typeof record["trayAvailable"] === "boolean" &&
    typeof record["message"] === "string";
}

function updateHostStatus(status: HostStatus): void {
  dbusLabel.textContent = status.dbusAvailable ? "可用" : "不可用，已降级";
  trayLabel.textContent = status.trayAvailable ? "可用" : "不可用，已降级";
  setDot(dbusIndicator, status.dbusAvailable);
  setDot(trayIndicator, status.trayAvailable);
  hostStatusMessage.textContent = status.message;
  appendLog("host-status", JSON.stringify(status));
}

function submitMessage(): void {
  const message = imeEditor.value;
  if (message.trim().length === 0) {
    appendLog("submit-skipped", "空消息");
    return;
  }
  appendLog("submit", `length=${message.length}; text=${JSON.stringify(message)}`);
  void invoke("submit_message", { message }).catch((error: unknown) => {
    appendLog("submit-error", String(error));
  });
  imeEditor.value = "";
}

imeEditor.addEventListener("compositionstart", (event: CompositionEvent) => {
  composing = true;
  appendLog("compositionstart", `data=${JSON.stringify(event.data)}; isComposing=${composing}`);
});

imeEditor.addEventListener("compositionupdate", (event: CompositionEvent) => {
  appendLog("compositionupdate", `data=${JSON.stringify(event.data)}; isComposing=${composing}`);
});

imeEditor.addEventListener("compositionend", (event: CompositionEvent) => {
  composing = false;
  appendLog("compositionend", `data=${JSON.stringify(event.data)}; isComposing=${composing}`);
});

imeEditor.addEventListener("keydown", (event: KeyboardEvent) => {
  if (event.key !== "Enter") {
    return;
  }
  const inputMethodEnter = composing || event.isComposing || event.keyCode === 229;
  appendLog("keydown-enter", `isComposing=${event.isComposing}; composing=${composing}; keyCode=${event.keyCode}; shift=${event.shiftKey}`);
  if (inputMethodEnter) {
    appendLog("enter-suppressed", "预编辑 Enter 保留给输入法");
    return;
  }
  if (event.shiftKey) {
    appendLog("shift-enter", "换行");
    return;
  }
  event.preventDefault();
  submitMessage();
});

sendControl.addEventListener("click", () => {
  appendLog("send-click", "按钮发送");
  submitMessage();
});

clearControl.addEventListener("click", () => {
  eventLog.textContent = "";
  appendLog("log-clear", "日志已清空");
});

function dragEventFrom(event: Event): DragEvent | undefined {
  return typeof DragEvent !== "undefined" && event instanceof DragEvent ? event : undefined;
}

for (const eventName of ["dragenter", "dragover"]) {
  window.addEventListener(eventName, (event: Event) => {
    const drag = dragEventFrom(event);
    event.preventDefault();
    event.stopPropagation();
    nativeDropZone.classList.add("active");
    if (!drag) {
      appendLog("drag-event-unavailable", eventName);
    }
  });
}

for (const eventName of ["dragleave", "dragend"]) {
  window.addEventListener(eventName, (event: Event) => {
    event.preventDefault();
    nativeDropZone.classList.remove("active");
  });
}

window.addEventListener("drop", (event: Event) => {
  const drag = dragEventFrom(event);
  event.preventDefault();
  event.stopPropagation();
  nativeDropZone.classList.remove("active");
  const fileCount = drag?.dataTransfer?.files.length ?? 0;
  appendLog("web-drop-blocked", `count=${fileCount}; WebKitGTK 默认导航已阻断，等待 Rust 原生路径事件`);
});

void listen<HostStatus>("host-status", (event) => updateHostStatus(event.payload)).catch((error: unknown) => {
  appendLog("host-status-listener-error", String(error));
});

void listen<NativeFileDrop>("native-file-drop", (event) => {
  const payload = event.payload;
  const paths = payload.paths.join("\n");
  nativeDropSummary.textContent = `Rust 收到 ${payload.count} 个路径：\n${paths}`;
  appendLog("native-file-drop", paths);
}).catch((error: unknown) => {
  appendLog("native-file-drop-listener-error", String(error));
});

void invoke("get_host_status").then((value: unknown) => {
  if (isHostStatus(value)) {
    updateHostStatus(value);
    return;
  }
  appendLog("host-status-invalid", "Rust 返回的状态快照格式不正确");
}).catch((error: unknown) => {
  appendLog("host-status-invoke-error", String(error));
});

appendLog("ready", "前端已加载；等待 Rust 宿主状态");
