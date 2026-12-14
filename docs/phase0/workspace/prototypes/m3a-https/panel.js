// SPDX-License-Identifier: MIT OR Apache-2.0
const byId = id => document.getElementById(id);
const status = text => { byId('status').textContent = text; };
const operations = byId('operations');
let token, controller, socket;
byId('secure').textContent = `Secure Context = ${window.isSecureContext}`;
function reset() {
  operations.disabled = true;
  token = undefined;
  byId('pin').value = '';
  controller?.abort();
  socket?.close();
  byId('trust-status').textContent = '尚未核对，禁止 PIN / 上传';
}
for (const id of ['trusted', 'observed']) byId(id).oninput = reset;
byId('verify').onclick = () => {
  reset();
  const trusted = byId('trusted').value;
  const match = location.protocol === 'https:' && /^[0-9a-f]{64}$/.test(trusted)
    && trusted === byId('observed').value && trusted === byId('expected').textContent;
  operations.disabled = !match;
  byId('trust-status').textContent = match ? '指纹一致' : '指纹不匹配或连接非 HTTPS，已中止';
};
function action(id, run) {
  byId(id).onclick = async () => {
    try {
      if (operations.disabled || (!token && id !== 'login')) throw Error('请先核对指纹并登录');
      await run();
    } catch (error) { status(error.message); }
  };
}
async function post(path, body, type, signal) {
  const headers = { 'Content-Type': type };
  if (token) headers.Authorization = `Bearer ${token}`;
  const response = await fetch(path, {method: 'POST', headers, body, signal, redirect: 'error'});
  if (!response.ok) throw Error(`HTTP ${response.status}`);
  return response.json();
}
action('login', async () => {
  const pin = byId('pin').value;
  byId('pin').value = '';
  if (!/^[0-9]{6}$/.test(pin)) throw Error('请输入六位 PIN');
  token = undefined;
  const data = await post('/pin', pin, 'text/plain');
  if (operations.disabled || !/^[a-f0-9]{64}$/.test(data.token)) throw Error('登录中止');
  token = data.token;
  status(`已登录 generation=${data.generation}`);
});
action('upload', async () => {
  const file = byId('file').files[0];
  if (!file || controller) throw Error('请选择文件并等待当前上传结束');
  controller = new AbortController();
  try {
    const result = await post('/upload', file, 'application/octet-stream', controller.signal);
    status(`已上传 ${result.bytes} 字节，SHA-256 ${result.sha256}`);
  } finally { controller = undefined; }
});
action('cancel', () => controller?.abort());
action('websocket', () => {
  socket?.close();
  const ws = new WebSocket(`wss://${location.host}/ws`, ['p0', `p0-token.${token}`]);
  socket = ws;
  ws.onopen = () => ws.send('p0-echo');
  ws.onmessage = event => { status(`回声 ${event.data}`); ws.close(); };
  ws.onerror = () => status('WS 连接失败');
});
action('clipboard', async () => { await navigator.clipboard.writeText('p0-clipboard'); status('已复制'); });
for (const enabled of [true, false]) action(enabled ? 'http-on' : 'http-off', async () => {
  if (enabled && (!byId('risk').checked || !confirm('HTTP 明文无防篡改加密，非 Secure Context。确认开启？'))) {
    throw Error('未确认，保持关闭');
  }
  byId('risk').checked = false;
  const acknowledgement = enabled ? 'I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT' : '';
  const data = await post('/compat', JSON.stringify({enabled, acknowledgement}), 'application/json');
  status(data.enabled ? `HTTP ${data.http_address}` : 'HTTP 已关闭');
});
