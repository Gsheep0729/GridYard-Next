// SPDX-License-Identifier: MIT OR Apache-2.0
// 仅脚本单测，不冒充真实浏览器 UI 验收（WP-08/Oracle #9 的浏览器项仍 NotRun）。
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../src/panel.js', import.meta.url), 'utf8');
const fingerprint = '0123456789abcdef'.repeat(4);

function page(saved = new Map()) {
  const elements = new Map();
  function element(id) {
    if (!elements.has(id)) {
      elements.set(id, {
        value: '', disabled: false, hidden: true, textContent: '', className: '', dataset: {},
        groups: Array.from({ length: 16 }, () => ({ textContent: '' })),
        querySelectorAll() { return this.groups; },
        handlers: new Map(),
        addEventListener(event, handler) { this.handlers.set(event, handler); },
      });
    }
    return elements.get(id);
  }
  element('gy-boot').textContent = JSON.stringify({
    mode: 'https', fingerprint,
    first16: fingerprint.slice(0, 16), last16: fingerprint.slice(48),
  });
  const fetches = [];
  const sockets = [];
  class Socket {
    readyState = 1;
    static OPEN = 1;
    constructor() { sockets.push(this); }
    close() { this.readyState = 3; }
    send() {}
  }
  const context = {
    document: { getElementById: element },
    window: {
      sessionStorage: {
        getItem: (key) => saved.get(key) ?? null,
        setItem: (key, value) => saved.set(key, value),
        removeItem: (key) => saved.delete(key),
      },
    },
    location: { protocol: 'https:', host: '127.0.0.1:12345' },
    WebSocket: Socket,
    setInterval: () => 1,
    clearInterval() {},
    fetch: async (url) => {
      fetches.push(url);
      return { status: 204, ok: true };
    },
    console,
  };
  vm.runInNewContext(source, context, { filename: 'panel.js' });
  return { element, fetches, sockets, saved };
}

const settle = async () => { await Promise.resolve(); await Promise.resolve(); };

test('stored verification only applies to the exact certificate fingerprint', () => {
  for (const oldValue of ['1', 'f'.repeat(64)]) {
    const { element, saved } = page(new Map([['gridyard.portal.verified', oldValue]]));
    assert.equal(element('badge').textContent, '加密·未核验');
    assert.equal(saved.has('gridyard.portal.verified'), false);
  }
  const { element } = page(new Map([['gridyard.portal.verified', fingerprint]]));
  assert.equal(element('badge').textContent, '已核验');
});

test('mismatch disables PIN and upload and programmatic handlers cannot bypass it', async () => {
  const { element, fetches, saved } = page();
  element('fp-first').value = 'f'.repeat(16);
  element('fp-last').value = fingerprint.slice(48);
  element('verify-btn').handlers.get('click')();
  assert.equal(element('mismatch').hidden, false);
  assert.equal(element('pin').disabled, true);
  assert.equal(element('pin-btn').disabled, true);
  assert.equal(element('upload-btn').disabled, true);
  assert.equal(element('upload-panel').hidden, true);
  assert.equal(saved.has('gridyard.portal.verified'), false);
  element('pin').value = '123456';
  await element('pin-btn').handlers.get('click')();
  assert.deepEqual(fetches, []);
});

test('matching first/last groups store the exact fingerprint rather than an unscoped badge', () => {
  const { element, saved } = page();
  element('fp-first').value = fingerprint.slice(0, 16).toUpperCase();
  element('fp-last').value = fingerprint.slice(48);
  element('verify-btn').handlers.get('click')();
  assert.equal(element('badge').textContent, '已核验');
  assert.equal(saved.get('gridyard.portal.verified'), fingerprint);
});

test('live certificate change clears the old badge/token and requires reload and re-verification', async () => {
  const { element, sockets, saved } = page(new Map([
    ['gridyard.portal.verified', fingerprint],
    ['gridyard.portal.token', 'test-token-not-a-real-secret'],
  ]));
  await settle();
  assert.equal(sockets.length, 1);
  sockets[0].onmessage({ data: JSON.stringify({
    type: 'certificate_changed', fingerprint: 'f'.repeat(64),
  }) });
  assert.equal(element('badge').textContent, '加密·未核验');
  assert.equal(element('fingerprint').groups.map((group) => group.textContent).join(''), 'f'.repeat(64));
  assert.equal(element('mismatch').hidden, false);
  assert.equal(element('pin').disabled, true);
  assert.equal(element('upload-btn').disabled, true);
  assert.equal(saved.has('gridyard.portal.token'), false);
  assert.equal(saved.has('gridyard.portal.verified'), false);
  assert.equal(sockets[0].readyState, 3);
});

test('a server-side unverified session never preserves a cached verified badge', async () => {
  const { element, sockets, saved } = page(new Map([
    ['gridyard.portal.verified', fingerprint],
    ['gridyard.portal.token', 'test-token-not-a-real-secret'],
  ]));
  await settle();
  sockets[0].onmessage({ data: JSON.stringify({ type: 'session', verified: false }) });
  assert.equal(element('badge').textContent, '加密·未核验');
  assert.equal(saved.has('gridyard.portal.verified'), false);
});
