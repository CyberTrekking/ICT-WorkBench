#!/usr/bin/env node
// B 版视觉基线（无头 Chromium 渲染已构建的 ui-tauri/dist + Tauri API 桩）。
// 为何不用原生窗口：本机会话锁屏（CGSSessionScreenIsLocked=true）时
// screencapture / CGWindowList 取不到真实应用窗口，脚本会如实返回 ENV_LOCKED。
// 这是可复现的前端渲染参考：同一 dist 重拍字节级一致。它不包含原生标题栏，
// 也不替代原生 App 实拍。现行 golden 已按用户 2026-12-26 确认切换为原生首屏；
// 本脚本仅作 L3 前端外观漂移参考（含默认 q_place 场景问题桩以对齐首屏布局）。
// 用法：node scripts/visual_golden_headless.mjs [--out PATH] [--theme system|light|dark] [--transparency 1|0]
import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const DIST = path.join(ROOT, 'ui-tauri', 'dist');
const HOME = process.env.HOME || '';
const CHROME_CANDIDATES = [
  process.env.ICTWB_HEADLESS_CHROME,
  path.join(HOME, 'Library/Caches/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-mac-arm64/chrome-headless-shell'),
].filter(Boolean);
const CHROME = CHROME_CANDIDATES.find((p) => fs.existsSync(p));
if (!CHROME) { console.error('CHROME_NOT_FOUND'); process.exit(2); }

const args = process.argv.slice(2);
const opt = (name, dflt) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : dflt; };
const OUT = opt('--out', path.join(ROOT, '临时', 'visual-headless.png'));
const THEME = opt('--theme', 'system');
const TRANSPARENCY = opt('--transparency', '1');
const HTTP_PORT = Number(opt('--http-port', '8791'));
const DEBUG_PORT = Number(opt('--debug-port', '9333'));

const MIME = { html: 'text/html', js: 'text/javascript', css: 'text/css', png: 'image/png' };
const server = http.createServer((req, res) => {
  const p = req.url.split('?')[0];
  const f = path.join(DIST, p === '/' ? 'index.html' : p);
  try {
    const data = fs.readFileSync(f);
    res.setHeader('Content-Type', MIME[f.split('.').pop()] || 'application/octet-stream');
    res.end(data);
  } catch { res.statusCode = 404; res.end('nf'); }
}).listen(HTTP_PORT, '127.0.0.1');

const chrome = spawn(CHROME, [
  `--remote-debugging-port=${DEBUG_PORT}`, '--headless=new', '--no-sandbox',
  '--enable-webgl', '--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader',
  '--window-size=1280,824', '--hide-scrollbars', 'about:blank',
], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const cleanup = () => { try { chrome.kill(); } catch {} try { server.close(); } catch {} };

async function getTarget() {
  for (let i = 0; i < 50; i += 1) {
    try {
      const r = await fetch(`http://127.0.0.1:${DEBUG_PORT}/json/list`);
      const j = await r.json();
      const pg = j.find((t) => t.type === 'page');
      if (pg) return pg.webSocketDebuggerUrl;
    } catch {}
    await sleep(200);
  }
  throw new Error('no CDP target');
}
try {
  const ws = new WebSocket(await getTarget());
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 0; const pending = new Map();
  ws.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
  const send = (method, params = {}) => new Promise((res) => { const n = ++id; pending.set(n, res); ws.send(JSON.stringify({ id: n, method, params })); });
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 824, deviceScaleFactor: 1, mobile: false });
  const stub = `(() => {
  try { localStorage.setItem('ictwb.display.appearance', ${JSON.stringify(THEME)}); localStorage.setItem('ictwb.display.transparency', ${JSON.stringify(TRANSPARENCY)}); } catch {}
  const noop = () => {};
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: noop };
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
    transformCallback: () => 1, unregisterCallback: noop, convertFileSrc: (p) => p,
    invoke: async (cmd) => {
      if (cmd === 'engine_status') return { status: 'ok', rows: [], error: '', db_path: 'ictwb.db', sku_count: 537 };
      if (cmd === 'settings_snapshot') return { model_integrity_ok: true, model_version: 'builtin-normalizer-v1', model_sha256: '6201e00f', strict_validation: true, has_official_source: false, defaults: {}, ask_max_questions: 3, ask_questions: [{ id: 'q_place', text: '这里是做什么用的？', options: ['办公室', '学校 / 培训机构', '酒店 / 公寓', '商铺 / 门店', '工厂 / 仓库', '园区多栋', '住宅', '其他'] }] };
      if (cmd === 'get_official_source') return { brand_domains: '', api_base: '' };
      if (cmd === 'library_snapshot') return { skus: [], rules: [], cases: [], subs: [], price_sources: [] };
      if (cmd === 'external_cli_settings') return { enabled: false, consent: false, provider: 'doubao', doubao: { installed: false, logged_in: false, version: '' }, workbuddy: { installed: false, logged_in: false, version: '' } };
      if (cmd === 'local_llm_settings') return { enabled: false, provider: 'ollama', base_url: 'http://127.0.0.1:11434', model: '', providers: [{ id: 'ollama', label: 'Ollama', base_url: 'http://127.0.0.1:11434' }, { id: 'lmstudio', label: 'LM Studio', base_url: 'http://127.0.0.1:1234' }] };
      if (cmd === 'load_custom_background') return '';
      if (cmd === 'plugin:event|listen' || cmd === 'plugin:event|unlisten') return 1;
      if (cmd === 'plugin:window|is_maximized') return false;
      return null;
    },
  };
})();`;
  await send('Page.addScriptToEvaluateOnNewDocument', { source: stub });
  await send('Page.navigate', { url: `http://127.0.0.1:${HTTP_PORT}/` });
  await sleep(2500);
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  if (!shot.result?.data) throw new Error('capture failed');
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(OUT, Buffer.from(shot.result.data, 'base64'));
  const info = await send('Runtime.evaluate', {
    expression: `JSON.stringify({ title: document.title, theme: document.documentElement.dataset.theme, surface: document.documentElement.dataset.surface, canvases: document.querySelectorAll('canvas').length, width: innerWidth, height: innerHeight })`,
    returnByValue: true,
  });
  console.log(JSON.stringify({ status: 'PASS', out: OUT, info: JSON.parse(info.result.result.value) }));
  ws.close();
  cleanup();
  process.exit(0);
} catch (e) {
  console.error(String(e));
  cleanup();
  process.exit(1);
}
