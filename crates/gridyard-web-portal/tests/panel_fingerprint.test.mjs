// SPDX-License-Identifier: MIT OR Apache-2.0
// 仅脚本单测：校验已同步嵌入 crates/gridyard-web-portal/src/panel.js 的构建后零框架门户脚本
// 的分级指纹核验、错配禁用、证书重签降级、未核验会话不升级、WS 子协议无尾点与 HTTP 兼容档警示条。
// 真实浏览器 E2E 验收见 Wave 4 双浏览器直连测试。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = readFileSync(new URL("../src/panel.js", import.meta.url), "utf8");
const html = readFileSync(new URL("../src/index.html", import.meta.url), "utf8");
const fingerprint = "0123456789abcdef".repeat(4);

const TOKEN_KEY = "gridyard.portal.token.v1";
const VERIFIED_FP_KEY = "gridyard.portal.verified.fp.v1";
const VERIFIED_FIRST16_KEY = "gridyard.portal.verified.first16.v1";
const VERIFIED_LAST16_KEY = "gridyard.portal.verified.last16.v1";
const LOCK_UNTIL_KEY = "gridyard.portal.pin_locked_until_ms.v1";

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
  focus() {
    if (!this.disabled && this.ownerDocument) this.ownerDocument.activeElement = this;
  }
  scrollIntoView(options) { this.scrolls = [...(this.scrolls ?? []), options]; }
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

function page({ saved = new Map(), local = new Map(), bootOverride = null, fetchImpl = null, now = Date.now(), xhrClass } = {}) {
  const elements = new Map();
  let timerId = 0;
  const intervals = new Map();
  const timeouts = new Map();
  const document = new HTMLElement("document");
  document.activeElement = null;
  document.visibilityState = "visible";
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
      elements.get(id).ownerDocument = document;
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

  Object.assign(document, {
    getElementById: element,
    querySelectorAll: () => [],
    createElement: (tag) => {
      if (tag === "input") return new HTMLInputElement();
      if (tag === "button") return new HTMLButtonElement();
      return new HTMLElement(tag);
    },
    createElementNS: (_ns, tag) => new HTMLElement(tag),
  });
  const context = {
    document,
    HTMLElement,
    HTMLInputElement,
    HTMLButtonElement,
    InputEvent: class InputEvent {
      constructor(type, init = {}) { this.type = type; this.isComposing = Boolean(init.isComposing); }
    },
    XMLHttpRequest: xhrClass ?? class MockXhr {
      constructor() { this.upload = {}; }
      open() {}
      setRequestHeader() {}
      send() {}
      abort() {}
    },
    URL,
    TextEncoder,
    Date: class extends Date { static now() { return now; } },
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
    setInterval: (callback) => {
      intervals.set(++timerId, callback);
      return timerId;
    },
    clearInterval(id) { intervals.delete(id); },
    setTimeout(callback, delay) {
      timeouts.set(++timerId, { callback, due: now + delay });
      return timerId;
    },
    clearTimeout(id) { timeouts.delete(id); },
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
  function advance(ms, { runTimers = true } = {}) {
    now += ms;
    if (!runTimers) return;
    for (const callback of [...intervals.values()]) callback();
    for (const [id, { due, callback }] of [...timeouts]) {
      if (now >= due && timeouts.delete(id)) callback();
    }
  }
  return { element, fetches, sockets, saved, local, document, advance, intervals };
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
  const { element, fetches, saved, document } = page();
  assert.match(html, /无法排除同网段冒充风险。<span id="verify-empty-hint">留空则保持「加密·未核验」。<\/span>/);
  assert.equal(element("verify-empty-hint").hidden, false);
  element("fp-first").value = "f".repeat(16);
  element("fp-last").value = fingerprint.slice(48);
  element("verify-btn").dispatch("click");
  assert.equal(element("mismatch-banner").hidden, false);
  assert.equal(element("verify-empty-hint").hidden, true);
  assert.equal(element("fp-first").disabled, true);
  assert.equal(element("fp-last").disabled, true);
  assert.equal(document.activeElement, element("mismatch-banner"));
  assert.equal(document.activeElement.scrolls[0].behavior, "auto");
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
  assert.equal(element("pin-step").hidden, true);
  assert.match(element("pin-title").textContent, /明文 HTTP 专用/);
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
  const { element } = page({
    xhrClass: CaptureXhr,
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

function reply(status, body) {
  return { ok: status >= 200 && status < 300, status, headers: { get: () => null }, json: async () => body };
}

function pinSuccess() {
  return reply(200, {
    token: "c".repeat(64),
    verified: false,
    session_idle_timeout_ms: "900000",
    session_absolute_timeout_ms: "43200000",
  });
}

async function submit(page) {
  page.element("pin-0").dispatch("paste", { clipboardData: { getData: () => "123-456" } });
  page.element("pin-btn").dispatch("click");
  await new Promise((resolve) => setImmediate(resolve));
}

test("lock and HTTP countdown updates are outside the assertive warning, with an explicit recovery action", () => {
  for (const name of ["lock", "compat"]) {
    const banner = html.match(new RegExp(`<aside id="${name}-banner"[\\s\\S]+?</aside>`))?.[0];
    assert.ok(banner);
    assert.doesNotMatch(banner.split(">")[0], /role="alert"|aria-live="assertive"/);
    assert.match(banner, /<div [^>]*role="alert" aria-live="assertive"[\s\S]+?<\/div>\s*<p [^>]*role="timer" aria-live="off"/);
  }
  for (const name of ["lock", "mismatch"]) {
    assert.match(html, new RegExp(`<aside id="${name}-banner"[^>]*tabindex="-1"`));
  }
  assert.match(html, /id="mismatch-text"[^>]*>[^<]*关闭本页[^<]*核对/);
  assert.match(html, /id="lock-action"[^>]*>[^<]*新 PIN/);
  assert.equal(html.split("本地桌面端即本次 Web 互传终点").length - 1, 1);
});

test("401 has one attempt count, 423 focuses once, and the full wait elapses before PIN entry resumes", async () => {
  const now = 1_800_000_000_000;
  let attempts = 0;
  const app = page({
    now,
    fetchImpl: () => ++attempts < 5
      ? reply(401, { error_code: "PinInvalidOrWrong", message: "wrong", remaining_attempts: 5 - attempts })
      : reply(423, {
          error_code: "PinLocked60s", message: "locked",
          locked_until_ms: String(now - 5_000), retry_after_seconds: "60",
        }),
  });
  const { element, advance, document, intervals, saved, local } = app;
  for (let remaining = 4; remaining > 0; remaining--) {
    await submit(app);
    assert.equal(element("pin-attempts").hidden, true);
    assert.ok(element("pin-status").textContent.includes(`${remaining} 次`));
    assert.equal(document.activeElement, element("pin-0"));
  }
  await submit(app);
  assert.equal(document.activeElement, element("lock-banner"));
  assert.equal(element("lock-countdown").textContent, "剩余 60 秒");
  assert.equal(element("pin-status").textContent, "");
  assert.equal(element("pin-heading").hidden, true);
  assert.equal(element("pin-attempts").hidden, true);
  assert.equal(element("pin-btn").getAttribute("aria-disabled"), "true");
  assert.equal(intervals.size, 1);
  assert.equal(saved.get(LOCK_UNTIL_KEY), String(now + 60_000));
  assert.equal(local.get(LOCK_UNTIL_KEY), saved.get(LOCK_UNTIL_KEY));
  advance(59_999);
  assert.equal(element("lock-countdown").textContent, "剩余 1 秒");
  assert.equal(element("lock-banner").scrolls.length, 1);
  element("pin-btn").dispatch("click");
  assert.equal(attempts, 5);
  advance(1, { runTimers: false });
  document.dispatch("visibilitychange");
  assert.equal(intervals.size, 0);
  assert.equal(saved.has(LOCK_UNTIL_KEY), false);
  assert.equal(local.has(LOCK_UNTIL_KEY), false);
  assert.equal(element("lock-banner").hidden, true);
  assert.equal(element("pin-btn").disabled, false);
  assert.equal(element("pin-heading").hidden, false);
  assert.equal(element("pin-cells").classList.contains("gy-pin-grid-error"), false);
  assert.match(element("pin-status").textContent, /重试/);
  assert.doesNotMatch(element("pin-status").textContent, /已锁定|等待解锁/);
  assert.equal(document.activeElement, element("pin-0"));
});

test("reload resumes the remaining wait without stealing focus or overriding a later mismatch", () => {
  for (const mismatch of [false, true]) {
    const now = 1_800_000_000_000;
    const { element, advance, document, saved, fetches } = page({
      now,
      local: new Map([[LOCK_UNTIL_KEY, String(now + 1_500)]]),
      saved: new Map([[TOKEN_KEY, "c".repeat(64)]]),
    });
    assert.equal(saved.has(TOKEN_KEY), false);
    assert.equal(element("lock-countdown").textContent, "剩余 2 秒");
    assert.equal(element("verify-empty-hint").hidden, false);
    assert.equal(element("pin-btn").disabled, true);
    assert.equal(fetches.length, 0);
    element("fp-first").focus();
    if (mismatch) {
      element("fp-first").value = "f".repeat(16);
      element("fp-last").value = fingerprint.slice(48);
      element("verify-btn").dispatch("click");
      assert.equal(element("lock-banner").hidden, true);
    }
    advance(1_500);
    assert.equal(element("lock-banner").hidden, true);
    assert.equal(document.activeElement, element(mismatch ? "mismatch-banner" : "fp-first"));
    assert.equal(element("verify-empty-hint").hidden, mismatch);
    assert.equal(element("pin-btn").disabled, mismatch);
    if (mismatch) assert.equal(element("pin-status").textContent, "");
  }
});

test("edited, partial and mismatched fingerprints cannot silently authorize a PIN request", async () => {
  const app = page();
  const { element, saved, document, fetches } = app;
  element("fp-first").value = fingerprint.slice(0, 16);
  element("fp-last").value = fingerprint.slice(48);
  element("verify-btn").dispatch("click");
  assert.equal(saved.get(VERIFIED_FP_KEY), fingerprint);
  element("fp-last").value = "";
  element("fp-last").dispatch("input");
  assert.equal(saved.has(VERIFIED_FP_KEY), false);
  assert.equal(element("badge-text").textContent, "加密·未核验");
  await submit(app);
  assert.equal(document.activeElement, element("fp-last"));
  assert.equal(fetches.length, 0);
  element("fp-last").value = "f".repeat(16);
  await submit(app);
  assert.equal(document.activeElement, element("mismatch-banner"));
  assert.equal(element("pin-0").value, "");
  assert.equal(fetches.length, 0);
});

test("a server-reported fingerprint mismatch clears pending PIN copy and reveals the same warning", async () => {
  const app = page({ fetchImpl: () => reply(403, { error_code: "CertificateFingerprintMismatch", message: "mismatch" }) });
  await submit(app);
  assert.equal(app.document.activeElement, app.element("mismatch-banner"));
  assert.equal(app.element("verify-empty-hint").hidden, true);
  assert.equal(app.element("pin-status").textContent, "");
  assert.equal(app.element("pin-btn").disabled, true);
});

test("an in-flight PIN or session restore cannot revive a mismatch", async () => {
  for (const restore of [false, true]) {
    let resolveRequest;
    const pending = new Promise((resolve) => { resolveRequest = resolve; });
    const app = page({
      saved: restore ? new Map([[TOKEN_KEY, "e".repeat(64)]]) : new Map(),
      fetchImpl: () => pending,
    });
    const { element, saved, sockets, document } = app;
    await submit(app);
    assert.equal(app.fetches.length, 1);
    assert.equal(app.fetches[0].url, restore ? "/authorized" : "/pin");
    element("fp-first").value = "f".repeat(16);
    element("fp-last").value = fingerprint.slice(48);
    element("verify-btn").dispatch("click");
    resolveRequest(restore ? reply(204, {}) : pinSuccess());
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(saved.has(TOKEN_KEY), false);
    assert.equal(sockets.length, 0);
    assert.equal(document.activeElement, element("mismatch-banner"));
    assert.equal(element("upload-panel").hidden, true);
    assert.equal(element("pin-status").textContent, "");
    assert.equal(element("transient-banner").hidden, true);
  }
});

test("blank inputs keep the session unverified and expose one primary action at a time", async () => {
  const app = page({ fetchImpl: pinSuccess });
  const { element, document, fetches, saved } = app;
  assert.equal(element("pin-panel").hidden, false);
  assert.equal(element("upload-panel").hidden, true);
  await submit(app);
  assert.deepEqual(Object.keys(JSON.parse(fetches[0].init.body)), ["pin"]);
  assert.equal(element("pin-panel").hidden, true);
  assert.equal(element("upload-panel").hidden, false);
  assert.equal(document.activeElement, element("file"));
  assert.equal(element("badge-text").textContent, "加密·未核验");
  assert.equal(element("session-verify-label").textContent, "加密·未核验");
  element("logout-btn").dispatch("click");
  assert.equal(element("pin-panel").hidden, false);
  assert.equal(element("upload-panel").hidden, true);
  assert.equal(document.activeElement, element("pin-0"));
  assert.equal(saved.has(TOKEN_KEY), false);
});

test("PIN confirmation stays separate from socket reconnects and never upgrades certificate verification", async () => {
  const app = page({ fetchImpl: pinSuccess });
  await submit(app);
  const { element, sockets, advance } = app;
  sockets[0].onopen();
  sockets[0].onclose({ code: 1006 });
  assert.match(element("ws-status").textContent, /正在重连/);
  assert.equal(element("upload-status").textContent, "PIN 已验证，电脑已换发新 PIN。");
  assert.equal(element("badge-text").textContent, "加密·未核验");
  advance(1_000);
  assert.equal(sockets.length, 2);
  sockets[1].onopen();
  assert.equal(element("ws-status").textContent, "实时通道已连接");
  assert.equal(element("session-verify-label").textContent, "加密·未核验");
  assert.equal(element("badge-text").textContent, "加密·未核验");
});

test("session limits share one note below the two status labels and follow server updates", async () => {
  const meta = html.match(/<div id="session-meta"[^>]*>([\s\S]*?)<\/div>/)?.[1];
  assert.ok(meta);
  assert.deepEqual([...meta.matchAll(/id="([^"]+)" class="gy-meta-chip"/g)].map((match) => match[1]), [
    "session-verify-label", "ws-status",
  ]);
  assert.match(meta, /<p [^>]*gy-session-limits[^>]*>[\s\S]*id="session-idle-label"[\s\S]*id="session-abs-label"[\s\S]*<\/p>/);
  const app = page({ fetchImpl: pinSuccess });
  await submit(app);
  const { element, sockets } = app;
  assert.equal(element("session-idle-label").textContent, "闲置上限 15 分钟");
  assert.equal(element("session-abs-label").textContent, "最长 12 小时");
  sockets[0].onmessage({ data: JSON.stringify({
    type: "session", verified: false,
    session_idle_timeout_ms: "600000", session_absolute_timeout_ms: "7200000",
  }) });
  assert.equal(element("session-idle-label").textContent, "闲置上限 10 分钟");
  assert.equal(element("session-abs-label").textContent, "最长 2 小时");
});

test("a temporary restore failure retains the retry credential without enabling upload", async () => {
  const saved = new Map([[TOKEN_KEY, "d".repeat(64)]]);
  let retry = false;
  const { element } = page({ saved, fetchImpl: () => reply(retry ? 204 : 503, {}) });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(saved.has(TOKEN_KEY), true);
  assert.equal(element("upload-panel").hidden, true);
  assert.equal(element("file").disabled, true);
  assert.equal(element("transient-banner").hidden, false);
  retry = true;
  element("retry-restore-btn").dispatch("click");
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(element("transient-banner").hidden, true);
  assert.equal(element("upload-panel").hidden, false);
  assert.equal(element("file").disabled, false);
});

test("a mismatch blocks direct file sends and drops callbacks from the interrupted upload", async () => {
  for (const inFlight of [false, true]) {
    const requests = [];
    class Request {
      constructor() { this.upload = {}; }
      open() {}
      setRequestHeader() {}
      send() { requests.push(this); }
      abort() { this.aborted = true; this.onabort(); }
    }
    const app = page({ xhrClass: Request, fetchImpl: pinSuccess });
    await submit(app);
    const { element, document, saved } = app;
    element("file").files = [{ name: "notes.txt", size: 24 }];
    element("file").dispatch("change");
    if (inFlight) element("upload-btn").dispatch("click");
    element("fp-first").value = "f".repeat(16);
    element("fp-last").value = fingerprint.slice(48);
    element(inFlight ? "verify-btn" : "upload-btn").dispatch("click");
    assert.equal(requests.length, inFlight ? 1 : 0);
    if (inFlight) {
      assert.equal(requests[0].aborted, true);
      requests[0].status = 401;
      requests[0].onload();
    }
    assert.equal(document.activeElement, element("mismatch-banner"));
    assert.equal(element("pin-status").textContent, "");
    assert.equal(element("pin-btn").disabled, true);
    assert.equal(element("upload-panel").hidden, true);
    assert.equal(saved.has(TOKEN_KEY), false);
  }
});

test("closing compatibility mode ends the active HTTP session and keeps the HTTPS recovery link", async () => {
  const app = page({
    bootOverride: {
      mode: "http_compat", httpsUrls: ["https://127.0.0.1:8443/"],
      idleTimeoutMs: "900000", compatExpiresAtMs: String(Date.now() + 600_000),
    },
    fetchImpl: pinSuccess,
  });
  await submit(app);
  const { element, sockets, saved } = app;
  assert.equal(element("upload-panel").hidden, false);
  sockets[0].onmessage({ data: JSON.stringify({ type: "compat_disabled" }) });
  assert.equal(element("compat-banner").hidden, false);
  assert.equal(element("compat-countdown-line").hidden, true);
  assert.match(element("compat-title").textContent, /已关闭/);
  assert.equal(element("pin-panel").hidden, true);
  assert.equal(element("compat-https-links").children[0].href, "https://127.0.0.1:8443/");
  assert.equal(element("pin-btn").disabled, true);
  assert.equal(element("file").disabled, true);
  assert.equal(element("upload-panel").hidden, true);
  assert.equal(saved.has(TOKEN_KEY), false);
});

test("portal motion is opt-in for both preferences and never animates colors", () => {
  const css = html.split("/* ===== LAN Web Portal Styles ===== */").at(-1).split("</style>")[0];
  const motion = [...css.matchAll(/([^{}]+)\{([^{}]*(?:transition|animation)\s*:[^{}]*)\}/g)];
  assert.ok(motion.length > 0);
  for (const [rule, selector] of motion) {
    assert.match(selector, /:root:not\(\[data-reduced-motion="true"\]\)/);
    const before = css.slice(0, css.indexOf(rule));
    const media = before.slice(before.lastIndexOf("@media"));
    assert.match(media, /^@media\s*\(prefers-reduced-motion:\s*no-preference\)/);
    assert.equal(media.split("{").length - media.split("}").length, 1);
    assert.doesNotMatch(rule, /transition\s*:[^;]*\b(?:color|background|all)\b/);
  }
  assert.match(html, /--gy-dur-countdown:\s*60000ms/);
});
