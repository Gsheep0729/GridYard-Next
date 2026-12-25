// SPDX-License-Identifier: MIT OR Apache-2.0
// 仅脚本单测：校验已同步嵌入 crates/gridyard-web-portal/src/panel.js 的构建后零框架门户脚本
// 的分级指纹核验、错配禁用、证书重签降级、未核验会话不升级、WS 子协议无尾点与 HTTP 兼容档警示条。
// 真实浏览器 E2E 验收见 Wave 4 双浏览器直连测试。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = readFileSync(new URL("../src/panel.js", import.meta.url), "utf8");
const fingerprint = "0123456789abcdef".repeat(4);

const TOKEN_KEY = "gridyard.portal.token.v1";
const VERIFIED_FP_KEY = "gridyard.portal.verified.fp.v1";
const VERIFIED_FIRST16_KEY = "gridyard.portal.verified.first16.v1";
const VERIFIED_LAST16_KEY = "gridyard.portal.verified.last16.v1";

function createClassList() {
  const set = new Set();
  return {
    add(...names) { for (const n of names) set.add(n); },
    remove(...names) { for (const n of names) set.delete(n); },
    contains(n) { return set.has(n); },
    toggle(n, force) {
      if (force === undefined) {
        if (set.has(n)) { set.delete(n); return false; }
        set.add(n); return true;
      }
      if (force) set.add(n); else set.delete(n);
      return force;
    },
  };
}

class HTMLElement {
  constructor(tag = "div", id = "") {
    this.tagName = tag.toUpperCase();
    this.id = id;
    this.value = "";
    this.disabled = false;
    this.hidden = true;
    this.textContent = "";
    this.className = "";
    this.classList = createClassList();
    this.dataset = {};
    this.attrs = new Map();
    this.children = [];
    this.style = {};
    this.handlers = new Map();
  }
  setAttribute(k, v) { this.attrs.set(k, String(v)); }
  getAttribute(k) { return this.attrs.get(k) ?? null; }
  removeAttribute(k) { this.attrs.delete(k); }
  appendChild(child) { this.children.push(child); return child; }
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = [...nodes]; }
  remove() {}
  focus() {}
  addEventListener(event, handler) { this.handlers.set(event, handler); }
  dispatch(event, ev = {}) {
    const h = this.handlers.get(event);
    if (h) return h({ preventDefault() {}, target: this, ...ev });
    return undefined;
  }
  querySelectorAll() { return []; }
}

class HTMLInputElement extends HTMLElement {
  constructor(id = "") { super("input", id); }
}

class HTMLButtonElement extends HTMLElement {
  constructor(id = "") { super("button", id); }
}

function makeStorage(map) {
  return {
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => map.set(key, String(value)),
    removeItem: (key) => map.delete(key),
  };
}

function page({ saved = new Map(), local = new Map(), bootOverride = null, fetchImpl = null } = {}) {
  const elements = new Map();
  const inputIds = new Set([
    "fp-first", "fp-last", "file",
    "pin-0", "pin-1", "pin-2", "pin-3", "pin-4", "pin-5",
  ]);
  const buttonIds = new Set([
    "verify-btn", "verify-clear-btn", "copy-fp-btn",
    "pin-btn", "logout-btn", "upload-btn", "upload-cancel-btn", "retry-restore-btn",
  ]);
  function element(id) {
    if (!elements.has(id)) {
      if (inputIds.has(id)) elements.set(id, new HTMLInputElement(id));
      else if (buttonIds.has(id)) elements.set(id, new HTMLButtonElement(id));
      else elements.set(id, new HTMLElement("div", id));
    }
    return elements.get(id);
  }
  const defaultBoot = {
    mode: "https",
    fingerprint,
    first16: fingerprint.slice(0, 16),
    last16: fingerprint.slice(48),
    httpsUrls: ["https://127.0.0.1:12345/"],
    idleTimeoutMs: "900000",
  };
  const boot = bootOverride ?? defaultBoot;
  element("gy-boot").textContent = JSON.stringify(boot);

  const fetches = [];
  const sockets = [];
  class Socket {
    static OPEN = 1;
    constructor(url, protocols) {
      this.url = url;
      this.protocols = protocols;
      this.readyState = 1;
      sockets.push(this);
    }
    close() { this.readyState = 3; }
    send() {}
  }

  const document = {
    getElementById: element,
    querySelectorAll: () => [],
    createElement: (tag) => {
      if (tag === "input") return new HTMLInputElement();
      if (tag === "button") return new HTMLButtonElement();
      return new HTMLElement(tag);
    },
    createElementNS: (_ns, tag) => new HTMLElement(tag),
  };
  const context = {
    document,
    HTMLElement,
    HTMLInputElement,
    HTMLButtonElement,
    InputEvent: class InputEvent {
      constructor(type, init = {}) { this.type = type; this.isComposing = Boolean(init.isComposing); }
    },
    XMLHttpRequest: globalThis.__mockXhrClass ?? class MockXhr {
      constructor() { this.upload = {}; }
      open() {}
      setRequestHeader() {}
      send() {}
      abort() {}
    },
    URL,
    TextEncoder,
    Date,
    BigInt,
    JSON,
    Math,
    Number,
    String,
    Array,
    Object,
    Set,
    Map,
    RegExp,
    Error,
    Promise,
    sessionStorage: makeStorage(saved),
    localStorage: makeStorage(local),
    location: {
      protocol: boot.mode === "https" ? "https:" : "http:",
      host: "127.0.0.1:12345",
      port: "12345",
    },
    WebSocket: Socket,
    setInterval: () => 1,
    clearInterval() {},
    setTimeout: () => 1,
    clearTimeout() {},
    fetch: async (url, init) => {
      fetches.push({ url, init });
      if (fetchImpl) {
        return fetchImpl(url, init);
      }
      return { status: 204, ok: true, headers: { get: () => null }, json: async () => ({}) };
    },
    console,
  };
  context.window = context;
  vm.runInNewContext(source, context, { filename: "panel.js" });
  return { element, fetches, sockets, saved, local };
}

const settle = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

test("stored verification only applies to the exact certificate fingerprint and matching first16/last16", () => {
  for (const oldFp of ["1", "f".repeat(64)]) {
    const { element, saved } = page({
      saved: new Map([
        [VERIFIED_FP_KEY, oldFp],
        [VERIFIED_FIRST16_KEY, fingerprint.slice(0, 16)],
        [VERIFIED_LAST16_KEY, fingerprint.slice(48)],
      ]),
    });
    assert.equal(element("badge-text").textContent, "加密·未核验");
    assert.equal(saved.has(VERIFIED_FP_KEY), false);
  }
  const { element } = page({
    saved: new Map([
      [VERIFIED_FP_KEY, fingerprint],
      [VERIFIED_FIRST16_KEY, fingerprint.slice(0, 16)],
      [VERIFIED_LAST16_KEY, fingerprint.slice(48)],
    ]),
  });
  assert.equal(element("badge-text").textContent, "已核验");
});

test("mismatch disables PIN and upload and programmatic clicks cannot bypass it", async () => {
  const { element, fetches, saved } = page();
  element("fp-first").value = "f".repeat(16);
  element("fp-last").value = fingerprint.slice(48);
  element("verify-btn").dispatch("click");
  assert.equal(element("mismatch-banner").hidden, false);
  for (let i = 0; i < 6; i += 1) {
    assert.equal(element(`pin-${i}`).disabled, true);
  }
  assert.equal(element("pin-btn").disabled, true);
  assert.equal(element("upload-btn").disabled, true);
  assert.equal(element("upload-panel").hidden, true);
  assert.equal(element("verify-status").textContent, "");
  assert.equal(element("pin-attempts").hidden, true);
  assert.equal(element("mismatch-text").textContent.includes("CertificateFingerprintMismatch"), false);
  assert.equal(saved.has(VERIFIED_FP_KEY), false);
  for (let i = 0; i < 6; i += 1) {
    element(`pin-${i}`).value = String(i + 1);
  }
  await element("pin-btn").dispatch("click");
  assert.deepEqual(fetches, []);
});

test("matching first/last groups store exact fingerprint and WS uses gridyard-portal.v1 without trailing dot", async () => {
  const { element, sockets, saved } = page({
    saved: new Map([[TOKEN_KEY, "a".repeat(64)]]),
  });
  await settle();
  element("fp-first").value = fingerprint.slice(0, 16).toUpperCase();
  element("fp-last").value = fingerprint.slice(48);
  element("verify-btn").dispatch("click");
  assert.equal(element("badge-text").textContent, "已核验");
  assert.equal(saved.get(VERIFIED_FP_KEY), fingerprint);
  assert.equal(sockets.length, 1);
  assert.deepEqual(Array.from(sockets[0].protocols), [
    "gridyard-portal.v1",
    `gridyard-portal-token.v1.${"a".repeat(64)}`,
  ]);
});

test("live certificate change resets badge to unverified and requires re-verification", async () => {
  const { element, sockets, saved } = page({
    saved: new Map([
      [VERIFIED_FP_KEY, fingerprint],
      [VERIFIED_FIRST16_KEY, fingerprint.slice(0, 16)],
      [VERIFIED_LAST16_KEY, fingerprint.slice(48)],
      [TOKEN_KEY, "b".repeat(64)],
    ]),
  });
  await settle();
  assert.equal(sockets.length, 1);
  sockets[0].onmessage({
    data: JSON.stringify({ type: "certificate_changed", fingerprint: "f".repeat(64) }),
  });
  assert.equal(element("badge-text").textContent, "加密·未核验");
  assert.equal(element("cert-alert-banner").hidden, false);
  assert.equal(saved.has(VERIFIED_FP_KEY), false);
});

test("a server-side unverified session never preserves a cached verified badge", async () => {
  const { element, sockets, saved } = page({
    saved: new Map([
      [VERIFIED_FP_KEY, fingerprint],
      [VERIFIED_FIRST16_KEY, fingerprint.slice(0, 16)],
      [VERIFIED_LAST16_KEY, fingerprint.slice(48)],
      [TOKEN_KEY, "c".repeat(64)],
    ]),
  });
  await settle();
  assert.equal(sockets.length, 1);
  sockets[0].onmessage({
    data: JSON.stringify({
      type: "session",
      verified: false,
      session_idle_timeout_ms: "900000",
      session_absolute_timeout_ms: "43200000",
    }),
  });
  assert.equal(element("badge-text").textContent, "加密·未核验");
  assert.equal(saved.has(VERIFIED_FP_KEY), false);
});

test("http_compat mode shows compat banner with countdown and never crashes on null elements", () => {
  const expiresAt = String(Date.now() + 600_000);
  const { element } = page({
    bootOverride: {
      mode: "http_compat",
      httpsUrls: ["https://127.0.0.1:8443/"],
      idleTimeoutMs: "900000",
      compatExpiresAtMs: expiresAt,
    },
  });
  assert.equal(element("compat-banner").hidden, false);
  assert.equal(element("verify").hidden, true);
  assert.equal(element("badge-text").textContent, "明文 HTTP 未加密");
  assert.ok(element("compat-countdown").textContent.length > 0);
});

test("PIN IME guards block keyCode 229, composition, and 80ms grace window without submitting", async () => {
  const { element, fetches } = page();
  for (let i = 0; i < 6; i += 1) {
    element(`pin-${i}`).value = String(i + 1);
  }
  const input = element("pin-5");

  // keyCode === 229 with isComposing === false must not preventDefault or call fetch.
  let prevented = false;
  input.dispatch("keydown", { key: "Enter", isComposing: false, keyCode: 229, preventDefault() { prevented = true; } });
  await settle();
  assert.equal(prevented, false);
  assert.equal(fetches.length, 0);

  // compositionstart -> Enter blocked -> compositionend -> immediate Enter blocked by 80ms grace window.
  input.dispatch("compositionstart");
  input.dispatch("keydown", { key: "Enter", isComposing: false, keyCode: 13, preventDefault() { prevented = true; } });
  await settle();
  assert.equal(prevented, false);
  assert.equal(fetches.length, 0);

  input.dispatch("compositionend");
  input.dispatch("keydown", { key: "Enter", isComposing: false, keyCode: 13, preventDefault() { prevented = true; } });
  await settle();
  assert.equal(prevented, false);
  assert.equal(fetches.length, 0);

  // Blur clears composition/grace state so explicit Enter can submit normally.
  input.dispatch("blur");
  input.dispatch("keydown", { key: "Enter", isComposing: false, keyCode: 13, preventDefault() { prevented = true; } });
  await settle();
  assert.equal(prevented, true);
  assert.equal(fetches.length, 1);
});

test("upload error copy distinguishes PublishedButSourceRetained and unknown network outcomes", async () => {
  const xhrs = [];
  class CaptureXhr {
    constructor() {
      this.upload = {};
      this.status = 0;
      this.responseText = "";
      xhrs.push(this);
    }
    open() {}
    setRequestHeader() {}
    send() {}
    abort() {}
  }
  globalThis.__mockXhrClass = CaptureXhr;
  try {
    const { element } = page({
      saved: new Map([[TOKEN_KEY, "d".repeat(64)]]),
    });
    await settle();
    const fileInput = element("file");
    fileInput.files = [{ name: "report.bin", size: 128 }];
    fileInput.dispatch("change");

    element("upload-btn").dispatch("click");
    assert.equal(xhrs.length, 1);
    xhrs[0].status = 500;
    xhrs[0].responseText = JSON.stringify({
      error_code: "PublishedButSourceRetained",
      message: "文件已写入目标目录，但临时文件未能移除，请人工核查",
    });
    xhrs[0].onload();
    assert.equal(element("upload-error-title").textContent, "文件已发布，临时文件仍保留");
    assert.equal(element("upload-error-text").textContent.includes("已自动清理"), false);
    assert.equal(element("upload-error-text").textContent.includes("保留"), true);

    element("upload-btn").dispatch("click");
    assert.equal(xhrs.length, 2);
    xhrs[1].onerror();
    assert.equal(element("upload-error-title").textContent, "连接中断，结果待确认");
    assert.equal(element("upload-error-text").textContent.includes("未写入正式文件"), false);

    element("upload-btn").dispatch("click");
    assert.equal(xhrs.length, 3);
    xhrs[2].ontimeout();
    assert.equal(element("upload-error-title").textContent, "上传超时，结果待确认");
    assert.equal(element("upload-error-text").textContent.includes("未写入正式文件"), false);
  } finally {
    delete globalThis.__mockXhrClass;
  }
});

test("PIN lock hides remaining attempts and formats <=60s wait in Chinese seconds", async () => {
  const lockUntil = String(Date.now() + 60_000);
  const { element } = page({
    fetchImpl: async () => ({
      ok: false,
      status: 423,
      headers: { get: () => null },
      async json() {
        return { error_code: "PinLocked", locked_until_ms: lockUntil };
      },
    }),
  });
  for (let i = 0; i < 6; i += 1) {
    element(`pin-${i}`).value = "9";
  }
  await element("pin-btn").dispatch("click");
  await settle();
  await settle();
  assert.equal(element("lock-banner").hidden, false);
  assert.equal(element("pin-attempts").hidden, true);
  assert.match(element("lock-countdown").textContent, /^剩余 \d+ 秒$/);
  for (let i = 0; i < 6; i += 1) {
    assert.equal(element(`pin-${i}`).disabled, true);
  }
  assert.equal(element("pin-btn").disabled, true);
});
