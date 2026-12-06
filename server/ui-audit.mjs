// 界面细节审计（DESIGN.md §12 P10、P11）：嵌套圆角是否同心、按钮 / 胶囊是否被挤到文字截断。
// 用法：先开着囤囤鼠（开发版或测试包，8787），再 node server/ui-audit.mjs [平台/类型/编号]
//   1280 与 400 宽各逐页（首页 / Bot / 知识 / 数据 / 下载 / 平台 / 设置）检查；给了编号再打开那条详情一起查。
//   没有发现时输出 []，有就逐条列出元素路径、实际圆角、应有圆角。只查当前数据下看得见的元素。
// 按协作约定：Chrome 加 --no-proxy-server、用临时配置目录，跑完删掉。
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const prof = mkdtempSync(join(tmpdir(), 'nuttle-ui-audit-'));
const bin = ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', 'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe'].find(existsSync);
const chrome = spawn(bin, ['--headless=new', '--remote-debugging-port=9334', '--no-proxy-server', `--user-data-dir=${prof}`, '--window-size=1280,860', 'about:blank'], { stdio: 'ignore' });
const sleep = ms => new Promise(r => setTimeout(r, ms));
let ws;
for (let i = 0; i < 40 && !ws; i++) {
  await sleep(250);
  try { ws = (await (await fetch('http://127.0.0.1:9334/json')).json()).find(x => x.type === 'page')?.webSocketDebuggerUrl; } catch {}
}
const sock = new WebSocket(ws);
await new Promise(r => sock.onopen = r);
let id = 0;
const pend = {};
sock.onmessage = e => { const m = JSON.parse(e.data); pend[m.id]?.(m); delete pend[m.id]; };
const cmd = (method, params = {}) => new Promise(r => { pend[++id] = r; sock.send(JSON.stringify({ id, method, params })); });
const ev = async js => (await cmd('Runtime.evaluate', { expression: js, awaitPromise: true, returnByValue: true })).result?.result?.value;

// 在页面里跑：P10 嵌套圆角——子元素某个角离最近一个有圆角、有底色或边框的祖先的同一个角很近（横竖内缩都 < 外圆角）时，
// 应有圆角 = 外圆角 − 边框 − 内缩，差 2px 以上算不同心；P11 HUG——按钮 / 胶囊内容比自己宽（被挤了）
const AUDIT = `(() => {
  const name = e => (e.id ? '#' + e.id : '') + (typeof e.className === 'string' && e.className.trim() ? '.' + e.className.trim().split(/\\s+/).join('.') : '') || e.tagName.toLowerCase();
  const path = e => { const p = []; for (let x = e; x && p.length < 3 && x !== document.body; x = x.parentElement) p.unshift(name(x)); return p.join(' > '); };
  const vis = e => { const r = e.getBoundingClientRect(); return r.width > 4 && r.height > 4 && getComputedStyle(e).visibility !== 'hidden' && e.offsetParent !== null; };
  const out = [];
  for (const e of document.querySelectorAll('body *')) {
    if (!vis(e)) continue;
    const cs = getComputedStyle(e), r = parseFloat(cs.borderTopLeftRadius) || 0;
    if (r > 0 && r < 500) {
      for (let a = e.parentElement; a && a !== document.body; a = a.parentElement) {
        const as = getComputedStyle(a), R = parseFloat(as.borderTopLeftRadius) || 0;
        if (!(R > 0 && (as.backgroundColor !== 'rgba(0, 0, 0, 0)' || parseFloat(as.borderTopWidth) > 0))) continue;
        if (R >= 500) break;
        const er = e.getBoundingClientRect(), ar = a.getBoundingClientRect(), B = parseFloat(as.borderTopWidth) || 0;
        // 四个角里离外框角最近的那个；横竖两个方向都靠近才算共用一个角（只贴着左边、离角很远的行不算）
        const dl = er.left - ar.left, dr = ar.right - er.right, dt = er.top - ar.top, db = ar.bottom - er.bottom;
        const inset = Math.min(Math.max(dl, dt), Math.max(dr, dt), Math.max(dl, db), Math.max(dr, db)) - B;
        const want = Math.max(0, R - B - inset);
        if (inset >= 0 && inset < R && Math.abs(want - r) >= 2) out.push({ k: 'P10 同心圆角', el: path(e), r, outer: path(a), R, B, inset: +inset.toFixed(1), want: +want.toFixed(1) });
        break;
      }
    }
    if ((e.tagName === 'BUTTON' || /\\b(chip|stt|ref)\\b/.test(e.className)) && e.scrollWidth > e.clientWidth + 1 && cs.overflow !== 'visible')
      out.push({ k: 'P11 HUG 被挤', el: path(e), text: e.innerText.slice(0, 20), sw: e.scrollWidth, cw: e.clientWidth });
  }
  return out;
})()`;

const all = {};
const add = (page, list) => { for (const o of list || []) (all[o.k + o.el] ||= { ...o, pages: [] }).pages.push(page); };
const ref = process.argv[2];
// 宽窗口与小窗（§18 第 7 条的 1280 与 400）各走一遍
for (const [w, h] of [[1280, 860], [400, 760]]) {
  await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: false });
  await cmd('Page.navigate', { url: 'http://127.0.0.1:8787/' });
  await sleep(4000);
  for (const t of ['ov', 'bot', 'kb', 'pr', 'dl', 'mk', 'sc']) { await ev(`tab('${t}')`); await sleep(1800); add(`${t}@${w}`, await ev(AUDIT)); }
  if (ref) {
    const [platform, kind, ...rest] = ref.split('/');
    await ev("tab('pr')");
    await sleep(800);
    await ev(`openThread(${JSON.stringify({ platform, kind, id: rest.join('/') })})`);
    await sleep(3000);
    add(`detail@${w}`, await ev(AUDIT));
  }
}
console.log(JSON.stringify(Object.values(all), null, 1));
sock.close();
chrome.kill();
await sleep(500);
rmSync(prof, { recursive: true, force: true });
