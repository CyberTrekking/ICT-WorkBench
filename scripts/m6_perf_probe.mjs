#!/usr/bin/env node
// M6 前端渲染代理 / 分页 canvas 可重跑测量脚本（R-30 B1/B2 解除用）。
//
// 重要口径（输出里原样回显）：
//   * 这不是原生窗口、不是 Tauri 的 WKWebView、不是真实 537 行列表滚动。
//   * 测量对象 = 已构建 ui-tauri/dist + 最小 Tauri API 桩，在 Chromium headless shell
//     1280×824 下的前端渲染代理；只作 L3 外观/渲染漂移代理指标，
//     **不构成旧 §10.4「滚动帧率 ≥55 FPS」达标**（旧指标未验收）。
//   * fps 模式：在默认首屏 `.refine-scroll` 里注入 3000px 占位 div，rAF 驱动
//     scrollTop 以 600 px/s 连续滚动，预热 300 ms 后记录 2 s 的帧间隔。
//   * canvas 模式：glass 模式下 light/dark 逐页计数 DOM 中 <canvas> 与
//     [data-glass-host]（出方案 / 型号规格 / 替代图谱 / 规则经验 / 设置）。
//   * 本脚本只读 dist 与本机 Chromium，不改仓库业务文件；临时 profile 自动清理。
//
// 用法：
//   node scripts/m6_perf_probe.mjs --mode canvas [--angle metal|swiftshader]
//   node scripts/m6_perf_probe.mjs --mode fps [--angle metal|swiftshader] [--duration-ms 2000]
//   node scripts/m6_perf_probe.mjs --mode all
// 输出：单行 JSON；退出码 0 表示测量完成。

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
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

const argv = process.argv.slice(2);
const opt = (name, dflt) => { const i = argv.indexOf(name); return i >= 0 && i + 1 < argv.length ? argv[i + 1] : dflt; };
const MODE = opt('--mode', 'all');
const ANGLE = opt('--angle', 'metal');
const DURATION_MS = Number(opt('--duration-ms', '2000'));
const HTTP_PORT = Number(opt('--http-port', '8793'));
const DEBUG_PORT = Number(opt('--debug-port', '9335'));
const PROFILE = fs.mkdtempSync(path.join(os.tmpdir(), 'ictwb-m6-perf-'));

const MIME = { html: 'text/html', js: 'text/javascript', css: 'text/css', png: 'image/png', svg: 'image/svg+xml', woff2: 'font/woff2' };
const server = http.createServer((req, res) => {
  const p = req.url.split('?')[0];
  const f = path.join(DIST, p === '/' ? 'index.html' : p);
  // 防目录穿越：只允许读 DIST 下的文件。
  if (!f.startsWith(DIST)) { res.statusCode = 403; res.end('forbidden'); return; }
  try {
    const data = fs.readFileSync(f);
    res.setHeader('Content-Type', MIME[f.split('.').pop()] || 'application/octet-stream');
    res.end(data);
  } catch { res.statusCode = 404; res.end('nf'); }
});
await new Promise((resolve) => server.listen(HTTP_PORT, '127.0.0.1', resolve));

const angleArgs = ANGLE === 'metal'
  ? ['--enable-webgl', '--ignore-gpu-blocklist', '--enable-gpu', '--use-gl=angle', '--use-angle=metal']
  : ['--enable-webgl', '--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader'];
const chrome = spawn(CHROME, [
  `--remote-debugging-port=${DEBUG_PORT}`, '--headless=new', '--no-sandbox',
  ...angleArgs,
  `--user-data-dir=${PROFILE}`,
  '--window-size=1280,824', '--hide-scrollbars', 'about:blank',
], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const cleanup = async () => {
  try { chrome.kill(); } catch {}
  try { server.close(); } catch {}
  // Chromium 退出前会继续占用 profile 目录，等进程退出并重试删除，避免遗留临时目录（R-30 第二轮 N-2-5）。
  for (let i = 0; i < 20; i += 1) {
    await sleep(100);
    try { fs.rmSync(PROFILE, { recursive: true, force: true }); } catch {}
    if (!fs.existsSync(PROFILE)) break;
  }
  try { fs.rmSync(PROFILE, { recursive: true, force: true }); } catch {}
};

const THEMES = ['light', 'dark'];
const NAV_LABELS = ['型号规格', '替代图谱', '规则经验'];

async function getTarget() {
  for (let i = 0; i < 60; i += 1) {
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
  let id = 0;
  const pending = new Map();
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
  };
  const send = (method, params = {}) => new Promise((res) => {
    const n = ++id;
    pending.set(n, res);
    ws.send(JSON.stringify({ id: n, method, params }));
  });
  const evalJs = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.text || 'evaluate failed');
    return r.result?.result?.value;
  };

  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 824, deviceScaleFactor: 1, mobile: false });
  const stub = `(() => {
    try { localStorage.setItem('ictwb.display.transparency', '1'); } catch {}
    const noop = () => {};
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: noop };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
      transformCallback: () => 1, unregisterCallback: noop, convertFileSrc: (p) => p,
      invoke: async (cmd) => {
        if (cmd === 'engine_status') return { status: 'ok', rows: [], error: '', db_path: 'ictwb.db', sku_count: 537 };
        if (cmd === 'settings_snapshot') return { model_integrity_ok: true, model_version: 'builtin-normalizer-v1', model_sha256: '6201e00f', strict_validation: true, has_official_source: false, defaults: {} };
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

  // 首次加载到同源，便于后续改 localStorage。
  await send('Page.navigate', { url: `http://127.0.0.1:${HTTP_PORT}/` });
  await sleep(1200);

  const GPU_INFO_EXPR = `(() => {
    try {
      const c = document.createElement('canvas');
      const gl = c.getContext('webgl2') || c.getContext('webgl');
      if (!gl) return { ok: false, reason: 'no webgl' };
      const ext = gl.getExtension('WEBGL_debug_renderer_info');
      return {
        ok: true,
        vendor: ext ? gl.getParameter(ext.UNMASKED_VENDOR_WEBGL) : gl.getParameter(gl.VENDOR),
        renderer: ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER),
        version: gl.getParameter(gl.VERSION),
      };
    } catch (e) { return { ok: false, reason: String(e) }; }
  })()`;

  async function loadTheme(theme) {
    await evalJs(`(() => { localStorage.setItem('ictwb.display.appearance', ${JSON.stringify(theme)}); localStorage.setItem('ictwb.display.transparency', '1'); location.reload(); return true; })()`);
    await sleep(2600);
    const state = await evalJs(`JSON.stringify({ theme: document.documentElement.dataset.theme, surface: document.documentElement.dataset.surface, canvases: document.querySelectorAll('canvas').length, hosts: document.querySelectorAll('[data-glass-host]').length, refine: !!document.querySelector('.refine-scroll') })`);
    return JSON.parse(state);
  }

  async function clickNav(label) {
    const ok = await evalJs(`(() => {
      const b = [...document.querySelectorAll('.side-nav button')].find((x) => x.getAttribute('aria-label') === ${JSON.stringify(label)});
      if (!b) return false; b.click(); return true;
    })()`);
    await sleep(550);
    return Boolean(ok);
  }

  async function countPage(name) {
    const raw = await evalJs(`JSON.stringify({ canvases: document.querySelectorAll('canvas').length, hosts: document.querySelectorAll('[data-glass-host]').length, surface: document.documentElement.dataset.surface })`);
    return { name, clickOk: true, ...JSON.parse(raw) };
  }

  const result = {
    probe: 'm6_perf_probe',
    ok: true,
    mode: MODE,
    angleRequested: ANGLE,
    viewport: '1280x824@1x',
    dist: DIST,
    chrome: CHROME,
    metricNote: '前端渲染代理指标（Chromium headless + Tauri 桩，非原生窗口/非 WKWebView，不构成旧「滚动帧率 ≥55 FPS」达标）；仅作 L3 前端渲染漂移/分页 canvas 计数',
  };
  result.gpu = await evalJs(`JSON.stringify(${GPU_INFO_EXPR})`).then(JSON.parse);

  if (MODE === 'canvas' || MODE === 'all') {
    const canvasData = {};
    for (const theme of THEMES) {
      const st = await loadTheme(theme);
      const pages = [await countPage('出方案')];
      for (const label of NAV_LABELS) {
        const clicked = await clickNav(label);
        const c = await countPage(label);
        c.clickOk = clicked;
        pages.push(c);
      }
      const gear = await evalJs(`(() => { const b = document.querySelector('.gear-btn'); if (!b) return false; b.click(); return true; })()`);
      const settings = await countPage('设置');
      settings.clickOk = Boolean(gear);
      pages.push(settings);
      canvasData[theme] = { ...st, pages };
    }
    result.canvas = canvasData;
  }

  if (MODE === 'fps' || MODE === 'all') {
    const fpsData = {};
    for (const theme of THEMES) {
      const st = await loadTheme(theme);
      const fpsExpr = `(async () => {
        const sc = document.querySelector('.refine-scroll');
        if (!sc) return { ok: false, reason: '.refine-scroll not found' };
        const spacer = document.createElement('div');
        spacer.id = '__m6_spacer';
        spacer.style.cssText = 'height:3000px;flex:none;background:linear-gradient(180deg,#eef2f8,#dfe7f2);';
        sc.appendChild(spacer);
        sc.scrollTop = 0;
        const maxScroll = sc.scrollHeight - sc.clientHeight;
        const dur = ${DURATION_MS};
        // 预热 300ms：让玻璃 canvas 与滚动容器稳定，不计入帧统计。
        await new Promise((resolve) => {
          const w0 = performance.now();
          const tickWarm = (t) => { if (t - w0 >= 300) resolve(); else requestAnimationFrame(tickWarm); };
          requestAnimationFrame(tickWarm);
        });
        sc.scrollTop = 0;
        const stats = await new Promise((resolve) => {
          let frames = 0, first = null, last = null, prev = null, maxGap = 0;
          const start = performance.now();
          const tick = (t) => {
            if (first === null) first = t;
            if (prev !== null) { const g = t - prev; if (g > maxGap) maxGap = g; }
            prev = t; last = t; frames += 1;
            const elapsed = t - start;
            if (elapsed >= dur) {
              resolve({ frames, first, last, maxGap, elapsed });
            } else {
              sc.scrollTop = Math.min(maxScroll, (elapsed / 1000) * 600);
              requestAnimationFrame(tick);
            }
          };
          requestAnimationFrame(tick);
        });
        spacer.remove();
        const durationMs = stats.last - stats.first;
        return {
          ok: true,
          frames: stats.frames,
          durationMs: Math.round(durationMs * 10) / 10,
          fps: Math.round((stats.frames / (durationMs / 1000)) * 10) / 10,
          maxGapMs: Math.round(stats.maxGap * 10) / 10,
          scrollRangePx: maxScroll,
          injectedPlaceholderPx: 3000,
          scrollContainer: '.refine-scroll',
          scrollSpeedPxPerSec: 600,
          canvases: document.querySelectorAll('canvas').length,
          hosts: document.querySelectorAll('[data-glass-host]').length,
        };
      })()`;
      const fpsRaw = await evalJs(fpsExpr);
      fpsData[theme] = { ...st, ...fpsRaw };
    }
    result.fps = fpsData;
  }

  console.log(JSON.stringify(result));
  try { ws.close(); } catch {}
  await cleanup();
  process.exit(0);
} catch (e) {
  console.error(String(e));
  await cleanup();
  process.exit(1);
}