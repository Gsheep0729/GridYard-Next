/* GridYard 门户脚本（最小可用；真实门户前端随 WP-08 落地）。
 * 只提交用户意图并渲染脱敏状态；全部裁决在 Rust 后端。令牌只存于本标签页的 sessionStorage。 */
(() => {
  'use strict';

  const boot = JSON.parse(document.getElementById('gy-boot').textContent);
  const byId = (id) => document.getElementById(id);
  const badge = byId('badge');
  const isHttps = boot.mode === 'https';
  const TOKEN_KEY = 'gridyard.portal.token';
  const VERIFIED_KEY = 'gridyard.portal.verified';
  const TOKEN_PROTOCOL = 'gridyard-portal.v1.';
  const TOKEN_PREFIX = 'gridyard-portal-token.v1.';
  const state = { verified: null, token: null, socket: null, heartbeat: null };

  const normalize = (value) => value.replace(/\s+/g, '').toLowerCase();
  const storage = {
    get(key) { try { return window.sessionStorage.getItem(key); } catch { return null; } },
    set(key, value) { try { window.sessionStorage.setItem(key, value); } catch { /* 存储不可用时仅保留在内存 */ } },
    remove(key) { try { window.sessionStorage.removeItem(key); } catch { /* 忽略 */ } },
  };
  const localTime = (unixMs) => new Date(Number(unixMs)).toLocaleTimeString();

  // 徽章：明文档恒为「明文 HTTP · 未加密」；HTTPS 仅在用户核对指纹一致后才标「已核验」。
  // PIN 成功本身绝不改变徽章。
  function renderBadge() {
    if (!isHttps) {
      badge.className = 'badge badge-plaintext';
      badge.textContent = '明文 HTTP · 未加密';
      return;
    }
    if (state.verified === true) {
      badge.className = 'badge badge-verified';
      badge.textContent = '已核验';
      return;
    }
    badge.className = 'badge badge-unverified';
    badge.textContent = '加密·未核验';
  }

  function renderPanels() {
    const blocked = state.verified === 'mismatch';
    byId('pin').disabled = blocked;
    byId('pin-btn').disabled = blocked;
    byId('upload-btn').disabled = blocked;
    byId('upload-panel').hidden = blocked || !state.token;
    // HTTPS 档：兼容档开启期间（经 WS 事件得知）才显示警示条；明文档的警示条常驻、不可自动消失。
    byId('compat-bar').hidden = !isHttps || byId('compat-bar').dataset.enabled !== '1';
  }

  function clearSession(message) {
    state.token = null;
    storage.remove(TOKEN_KEY);
    closeSocket();
    renderPanels();
    if (message) { byId('upload-status').textContent = message; }
  }

  // 核验不一致（CertificateFingerprintMismatch）：中断流程，禁用 PIN 输入与上传，不提供继续入口。
  function enterMismatch() {
    state.verified = 'mismatch';
    storage.remove(VERIFIED_KEY);
    byId('mismatch').hidden = false;
    byId('fp-first').disabled = true;
    byId('fp-last').disabled = true;
    byId('verify-btn').disabled = true;
    renderBadge();
    clearSession('证书指纹与桌面端显示不一致，连接可能被冒充，已停止。');
  }

  function onUnauthorized(message) {
    clearSession(message || '连接已过期或已被撤销，请重新输入 PIN');
  }

  async function handleVerifiedResponse(response) {
    if (response.status === 403) {
      const data = await response.json().catch(() => ({}));
      if (data.error_code === 'CertificateFingerprintMismatch') { enterMismatch(); return true; }
    }
    return false;
  }

  function verifyFingerprint() {
    if (state.verified === 'mismatch') { return; }
    const first = normalize(byId('fp-first').value);
    const last = normalize(byId('fp-last').value);
    if (first.length === 0 && last.length === 0) {
      byId('verify-status').textContent = '未核验：连接仍为加密状态，但未经指纹核对。';
      state.verified = false;
      storage.remove(VERIFIED_KEY);
      renderBadge();
      renderPanels();
      return;
    }
    if (first === normalize(boot.first16) && last === normalize(boot.last16)) {
      state.verified = true;
      storage.set(VERIFIED_KEY, boot.fingerprint);
      byId('verify-status').textContent = '已核验：与桌面端显示的前 16 位与末 16 位一致。';
    } else {
      enterMismatch();
      return;
    }
    renderBadge();
    renderPanels();
  }

  async function submitPin() {
    if (state.verified === 'mismatch') { return; }
    const pin = byId('pin').value.trim();
    const body = { pin };
    // 仅当用户已核对指纹一致时才携带核验输入；未核验会话不携带，徽章保持「加密·未核验」。
    if (state.verified === true) {
      body.fingerprint_first16 = normalize(byId('fp-first').value);
      body.fingerprint_last16 = normalize(byId('fp-last').value);
    }
    let response;
    try {
      response = await fetch('/pin', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      });
    } catch {
      byId('pin-status').textContent = '无法连接本地桌面端';
      return;
    }
    byId('pin').value = '';
    if (await handleVerifiedResponse(response)) { return; }
    if (response.status === 400) { byId('pin-status').textContent = 'PIN 格式不正确，请输入 6 位数字'; return; }
    if (response.status === 401) {
      const data = await response.json().catch(() => ({}));
      byId('pin-status').textContent = data.message || 'PIN 不正确';
      return;
    }
    if (response.status === 423) {
      const data = await response.json().catch(() => ({}));
      const until = data.locked_until_ms ? '（' + localTime(data.locked_until_ms) + ' 解锁）' : '';
      byId('pin-status').textContent = 'PIN 连续错误 5 次，已锁定 60 秒并作废当前令牌' + until;
      return;
    }
    if (!response.ok) { byId('pin-status').textContent = '本地服务暂时不可用，请稍后重试'; return; }
    const data = await response.json().catch(() => ({}));
    if (typeof data.token !== 'string') { byId('pin-status').textContent = '本地服务响应异常'; return; }
    state.token = data.token;
    storage.set(TOKEN_KEY, state.token);
    byId('pin-status').textContent = '已连接：本地桌面端即本次 Web 互传终点';
    // 服务端 verified 只在用户已核对一致时才会为 true；这里绝不据此把徽章从「未核验」升级。
    if (state.verified !== true) { state.verified = false; }
    renderBadge();
    connectSocket();
    renderPanels();
  }

  async function uploadFile() {
    if (state.verified === 'mismatch') { return; }
    const file = byId('file').files[0];
    if (!file || !state.token) { return; }
    byId('upload-btn').disabled = true;
    byId('upload-status').textContent = '发送中…';
    let response;
    try {
      response = await fetch('/upload', {
        method: 'POST',
        headers: {
          'Authorization': 'Bearer ' + state.token,
          'Content-Type': 'application/octet-stream',
          'X-GridYard-File-Name': encodeURIComponent(file.name),
        },
        body: file,
      });
    } catch {
      byId('upload-status').textContent = '发送中断：连接已断开，未写入任何文件';
      byId('upload-btn').disabled = false;
      return;
    }
    byId('upload-btn').disabled = false;
    if (response.status === 401) { onUnauthorized(); return; }
    if (response.status === 403) { byId('upload-status').textContent = '请求来源未通过本地来源校验，已拒绝访问'; return; }
    if (response.status === 429) { byId('upload-status').textContent = '当前已有上传进行中，请稍后重试'; return; }
    if (response.status === 411) { byId('upload-status').textContent = '上传请求缺少有效的长度信息，已拒绝'; return; }
    if (!response.ok) {
      const data = await response.json().catch(() => ({}));
      byId('upload-status').textContent = data.message || '本地保存失败，未写入任何文件';
      return;
    }
    const data = await response.json().catch(() => ({}));
    byId('upload-status').textContent = '已发送到桌面端：' + data.file + '（' + data.bytes + ' 字节）';
  }

  function closeSocket() {
    if (state.heartbeat) { clearInterval(state.heartbeat); state.heartbeat = null; }
    if (state.socket) {
      const socket = state.socket;
      state.socket = null;
      try { socket.close(); } catch { /* 忽略 */ }
    }
  }

  function connectSocket() {
    closeSocket();
    if (!state.token) { return; }
    const scheme = location.protocol === 'https:' ? 'wss://' : 'ws://';
    const socket = new WebSocket(scheme + location.host + '/ws', [TOKEN_PREFIX + state.token, TOKEN_PROTOCOL]);
    state.socket = socket;
    // 应用层心跳：仅应用帧刷新会话闲置（协议层 ping/pong 不刷新）。
    state.heartbeat = setInterval(() => {
      if (socket.readyState === WebSocket.OPEN) { socket.send(JSON.stringify({ type: 'ping' })); }
    }, 60000);
    socket.onmessage = (event) => {
      let message;
      try { message = JSON.parse(event.data); } catch { return; }
      handleEvent(message);
    };
    socket.onclose = () => {
      if (state.socket === socket) { state.socket = null; }
    };
  }

  async function closeCompat() {
    const status = byId('close-compat-status');
    if (!state.token) { status.textContent = '请先输入 PIN 后再关闭'; return; }
    const response = await fetch('/compat', {
      method: 'POST',
      headers: { 'Authorization': 'Bearer ' + state.token, 'Content-Type': 'application/json' },
      body: JSON.stringify({ enabled: false }),
    }).catch(() => null);
    if (!response) { status.textContent = '无法连接本地桌面端'; return; }
    if (response.ok) { status.textContent = '明文 HTTP 兼容档已关闭'; return; }
    if (response.status === 401) { onUnauthorized(); return; }
    status.textContent = '请求来源未通过本地来源校验，已拒绝访问：请在桌面端关闭';
  }

  function handleEvent(message) {
    switch (message.type) {
      case 'session': {
        if (state.verified === 'mismatch') { return; }
        // 服务端可降级旧证书核验，但绝不凭 PIN/WS 成功升级未经人工核验的页面。
        if (message.verified !== true || state.verified !== true) {
          state.verified = false;
          storage.remove(VERIFIED_KEY);
        }
        renderBadge();
        renderPanels();
        return;
      }
      case 'certificate_changed': {
        if (isHttps) {
          if (typeof message.fingerprint === 'string' && /^[0-9a-f]{64}$/.test(message.fingerprint)) {
            // 只更新文本节点，完整保留 4×4×4 分组；不得把事件内容作为 HTML 注入。
            byId('fingerprint').querySelectorAll('.fp-a, .fp-m, .fp-b').forEach((group, index) => {
              group.textContent = message.fingerprint.slice(index * 4, index * 4 + 4);
            });
          }
          enterMismatch();
          byId('verify-status').textContent = '本机地址变化，证书已重签。请重新打开门户并核对新指纹。';
        }
        return;
      }
      case 'pin_locked': {
        byId('lock-banner').hidden = false;
        byId('lock-until').textContent = message.locked_until_ms ? localTime(message.locked_until_ms) : '';
        clearSession('PIN 连续错误 5 次，已锁定 60 秒并作废当前令牌');
        return;
      }
      case 'pin_unlocked': {
        byId('lock-banner').hidden = true;
        return;
      }
      case 'compat_enabled': {
        const bar = byId('compat-bar');
        bar.dataset.enabled = '1';
        bar.hidden = false;
        return;
      }
      case 'compat_disabled': {
        const bar = byId('compat-bar');
        bar.dataset.enabled = '0';
        bar.hidden = true;
        return;
      }
      case 'upload_progress': {
        byId('upload-status').textContent = '发送中… ' + message.bytes + ' / ' + message.total + ' 字节';
        return;
      }
      case 'upload_completed': {
        byId('upload-status').textContent = '已发送到桌面端：' + message.file + '（' + message.bytes + ' 字节）';
        return;
      }
      case 'upload_aborted': {
        byId('upload-status').textContent = '发送中断，未写入任何文件';
        return;
      }
      case 'server_stopping': {
        byId('upload-status').textContent = '本地桌面端已停止 Web 门户';
        clearSession();
        return;
      }
      default: {
        // 未知事件类型忽略。
      }
    }
  }

  function restoreSession() {
    state.token = storage.get(TOKEN_KEY);
    const verifiedFingerprint = storage.get(VERIFIED_KEY);
    if (isHttps && verifiedFingerprint === boot.fingerprint) {
      state.verified = true;
    } else {
      state.verified = false;
      storage.remove(VERIFIED_KEY);
    }
    renderBadge();
    if (!state.token) { renderPanels(); return; }
    fetch('/authorized', { headers: { 'Authorization': 'Bearer ' + state.token } })
      .then((response) => {
        if (response.status === 204) { connectSocket(); } else { onUnauthorized(); }
        renderPanels();
      })
      .catch(() => { renderPanels(); });
  }

  byId('verify-btn').addEventListener('click', verifyFingerprint);
  byId('pin-btn').addEventListener('click', submitPin);
  byId('pin').addEventListener('keydown', (event) => { if (event.key === 'Enter') { submitPin(); } });
  byId('upload-btn').addEventListener('click', uploadFile);
  // 「立即关闭并切回 HTTPS」仅存在于 HTTPS 档页面（关闭须经回环对端的 POST /compat）。
  const closeCompatButton = byId('close-compat');
  if (closeCompatButton) { closeCompatButton.addEventListener('click', closeCompat); }
  renderBadge();
  restoreSession();
})();
