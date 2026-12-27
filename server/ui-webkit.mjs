// macOS 上正式程序的窗口是系统 WebKit，不是 Chromium。这里把它包成 ui-audit.mjs 用的那几个调试接口，同一套检查两边都能跑：
// 屏幕外开一个系统 WebKit 窗口（ui-webkit.swift，现编现用，不抢焦点、不动真鼠标），页面的请求都走本机的转发口，拦哪些、放哪些仍由 ui-audit.mjs 定。
import { execFileSync, spawn } from 'node:child_process';
import http from 'node:http';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const APP = 'http://127.0.0.1:8787';
export async function open(dir) {
  const bin = join(dir, 'webkit'), paused = new Map(), asked = new Map(), sock = {};
  execFileSync('swiftc', [fileURLToPath(new URL('ui-webkit.swift', import.meta.url)), '-o', bin], { stdio: ['ignore', 'ignore', 'inherit'] });
  let n = 0, boot = '', mouse = Promise.resolve();
  const tell = o => sock.onmessage?.({ data: JSON.stringify(o) });
  const pass = (id, url) => {
    const { q, a, body } = paused.get(id), to = new URL(url || APP + q.url), headers = { ...q.headers, host: to.host };
    paused.delete(id);
    for (const k of ['origin', 'referer', 'accept-encoding']) delete headers[k];
    const u = http.request(to, { method: q.method, headers }, r => { const h = { ...r.headers }; delete h['content-security-policy']; a.writeHead(r.statusCode, h); r.pipe(a); });
    u.on('error', () => { if (!a.headersSent) a.writeHead(502); a.end(); });
    a.on('close', () => u.destroy());
    u.end(body);
  };
  const server = http.createServer((q, a) => {
    const got = [];
    q.on('data', c => got.push(c)).on('end', () => {
      const id = String(++n), body = Buffer.concat(got);
      paused.set(id, { q, a, body });
      if (/^\/($|\?|api\/|i18n-en|live-report\.js)/.test(q.url)) tell({ method: 'Fetch.requestPaused', params: { requestId: id, request: { url: APP + q.url, method: q.method, postData: body.toString() } } });
      else pass(id);
    });
  });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  const origin = `http://127.0.0.1:${server.address().port}`, chrome = spawn(bin, { stdio: ['pipe', 'pipe', 'inherit'] });
  createInterface({ input: chrome.stdout }).on('line', l => { const m = JSON.parse(l); asked.get(m.id)?.(m); asked.delete(m.id); });
  chrome.once('exit', () => { for (const r of asked.values()) r({ error: 'WebKit 退出了' }); server.close(); server.closeAllConnections(); });
  const ask = o => new Promise(r => { o.id = ++n; asked.set(o.id, r); chrome.stdin.write(JSON.stringify(o) + '\n'); });
  const run = {
    'Page.navigate': p => ask({ op: 'load', url: p.url.replace(APP, origin) }),
    'Page.addScriptToEvaluateOnNewDocument': p => { boot += `<script>${p.source}</script>`; },
    'Page.captureScreenshot': async p => ({ data: (await ask({ op: 'shot', type: p.format })).value }),
    'Emulation.setDeviceMetricsOverride': async p => {
      await ask({ op: 'size', w: p.width, h: p.height });
      if (p.screenWidth) await ask({ op: 'eval', js: `for (const [k, value] of [['availWidth', ${p.screenWidth}], ['availHeight', ${p.screenHeight}]]) Object.defineProperty(screen, k, { value, configurable: true })` });
    },
    'Runtime.evaluate': async p => {
      const m = await ask({ op: 'eval', js: p.expression });
      if (m.error) console.error('页面脚本出错：' + m.error + ' | ' + p.expression.replace(/\s+/g, ' ').slice(0, 160));
      return { result: { value: m.value == null ? undefined : JSON.parse(m.value) } };
    },
    'Input.dispatchMouseEvent': p => mouse = mouse.then(() => ask({ op: 'mouse', t: { mousePressed: 'down', mouseReleased: 'up', mouseMoved: p.buttons ? 'drag' : 'move' }[p.type], x: p.x, y: p.y, n: p.clickCount || 1 })),
    'Input.dispatchKeyEvent': p => p.type === 'keyDown' && p.key === 'Enter' && ask({ op: 'key', c: '\r', code: 36 }),
    'Fetch.continueRequest': p => pass(p.requestId, p.url),
    'Fetch.fulfillRequest': p => {
      const { a } = paused.get(p.requestId), headers = Object.fromEntries(p.responseHeaders.map(h => [h.name, h.value]));
      let body = Buffer.from(p.body, 'base64');
      // user-select 要带前缀：正式程序由 api/mod.rs 的 index_html 换，这里照做
      if (/html/.test(headers['Content-Type'])) body = body.toString().replaceAll('user-select:', '-webkit-user-select:').replace(/<head[^>]*>/, m => m + boot);
      paused.delete(p.requestId);
      a.writeHead(p.responseCode, headers).end(body);
    },
    'Browser.close': () => chrome.stdin.end(),
  };
  sock.send = async s => { const { id, method, params } = JSON.parse(s); tell({ id, result: await run[method]?.(params) || {} }); };
  return { chrome, sock };
}
