// 界面细节审计（DESIGN.md §12 P10、P11）：嵌套圆角是否同心、按钮 / 胶囊是否被挤到文字截断。
// 用法：先开着囤囤鼠（开发版或测试包，8787），再 node server/ui-audit.mjs [平台/类型/编号]
//   1280 与 400 宽各逐页（首页 / Bot / 知识 / 数据 / 下载 / 平台 / 设置）检查；给了编号再打开那条详情一起查。
//   没有发现时输出 []，有就逐条列出元素路径、实际圆角、应有圆角。只查当前数据下看得见的元素。
// node server/ui-audit.mjs demo [演示号,演示号]：把演示引导逐步走到底（默认 7 套全走，约 4 分钟）。
//   改版后某一步点不到、画面里露出真实数据，界面都不会报错，只有真走一遍才知道；改过界面就跑一次。
// node server/ui-audit.mjs idle [页,页]：每页先进一次，再各停 20 秒，按「次数 × 耗时」列出后台请求（默认 8 页，约 4 分钟）。
//   一页合计超过 1.5 秒（约 0.075 核）算不达标：开着不动也在反复重取，界面上看不出来，只会让电脑一直热。
// 界面取磁盘上的 ui/ 与 i18n-en.js（改完不用重编就能查），数据取正在运行的囤囤鼠。
// 只读：写请求全拦下，自动整理（auto=1）不触发，跑一遍不改用户数据、不花额度。
// 按协作约定：Chrome 加 --no-proxy-server、用临时配置目录，跑完删掉。
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, existsSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { page as src } from './ui-page.cjs';

const prof = mkdtempSync(join(tmpdir(), 'nuttle-ui-audit-'));
const bin = ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', 'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe'].find(existsSync);
const chrome = spawn(bin, ['--headless=new', '--remote-debugging-port=9334', '--no-proxy-server', '--disable-component-update', '--disable-features=OptimizationGuideModelDownloading', `--user-data-dir=${prof}`, '--window-size=1280,860', 'about:blank'], { stdio: 'ignore' });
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
sock.onmessage = e => {
  const m = JSON.parse(e.data);
  if (m.method === 'Fetch.requestPaused') {   // 界面语言由本脚本定，去掉「跟上应用设置」那一句
    const { requestId, request: q } = m.params, disk = { '/': ['', 'text/html'], '/i18n-en.js': ['i18n-en.js', 'text/javascript'], '/live-report.js': ['live-report.js', 'text/javascript'], '/i18n-en-err.json': ['i18n-en-err.json', 'application/json'] }[new URL(q.url).pathname],
      font = new URL(q.url).pathname.match(/^\/vendor\/\w+-latin\.woff2$/)?.[0];
    if (font) return cmd('Fetch.fulfillRequest', { requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: 'font/woff2' }], body: readFileSync(new URL('.' + font, import.meta.url)).toString('base64') });
    if (disk) return cmd('Fetch.fulfillRequest', { requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: disk[1] + '; charset=utf-8' }], body: Buffer.from((disk[0] ? readFileSync(new URL(disk[0], import.meta.url), 'utf8') : src).replace('syncLang(state.ui_lang);', '')).toString('base64') });
    return q.method === 'GET' ? cmd('Fetch.continueRequest', { requestId, ...(q.url.includes('auto=1') && { url: q.url.replace('auto=1', 'auto=0') }) })
      : cmd('Fetch.fulfillRequest', { requestId, responseCode: 409, responseHeaders: [{ name: 'Content-Type', value: 'application/json' }], body: btoa('{"error":"audit"}') });
  }
  pend[m.id]?.(m); delete pend[m.id];
};
const cmd = (method, params = {}) => new Promise(r => { pend[++id] = r; sock.send(JSON.stringify({ id, method, params })); });
const ev = async js => (await cmd('Runtime.evaluate', { expression: js, awaitPromise: true, returnByValue: true })).result?.result?.value;

// 在页面里跑：P10 嵌套圆角——子元素某个角离最近一个有圆角、有底色或边框的祖先的同一个角很近（横竖内缩都 < 外圆角）时，
// 应有圆角 = 外圆角 − 边框 − 内缩，差 2px 以上算不同心；
// 胶囊和圆按实际弧度算（短边的一半封顶）；内缩超过外圆角一半的不算，两条弧已经分得开；P11 HUG——按钮 / 胶囊内容比自己宽（被挤了）
const AUDIT = `(() => {
  const name = e => (e.id ? '#' + e.id : '') + (typeof e.className === 'string' && e.className.trim() ? '.' + e.className.trim().split(/\\s+/).join('.') : '') || e.tagName.toLowerCase();
  const path = e => { const p = []; for (let x = e; x && p.length < 3 && x !== document.body; x = x.parentElement) p.unshift(name(x)); return p.join(' > '); };
  const vis = e => { const r = e.getBoundingClientRect(); return r.width > 4 && r.height > 4 && getComputedStyle(e).visibility !== 'hidden' && e.offsetParent !== null; };
  const out = [];
  for (const e of document.querySelectorAll('body *')) {
    if (!vis(e)) continue;
    const arc = (x, c) => Math.min(parseFloat(c.borderTopLeftRadius) || 0, Math.min(x.offsetWidth, x.offsetHeight) / 2 || 0), cs = getComputedStyle(e), r = arc(e, cs);
    if (r > 0 && r < 500) {
      for (let a = e.parentElement; a && a !== document.body; a = a.parentElement) {
        const as = getComputedStyle(a), R = arc(a, as);
        if (!(R > 0 && (as.backgroundColor !== 'rgba(0, 0, 0, 0)' || parseFloat(as.borderTopWidth) > 0))) continue;
        if (R >= 500) break;
        const er = e.getBoundingClientRect(), ar = a.getBoundingClientRect(), B = parseFloat(as.borderTopWidth) || 0;
        // 四个角里离外框角最近的那个；横竖两个方向都靠近才算共用一个角（只贴着左边、离角很远的行不算）
        const dl = er.left - ar.left, dr = ar.right - er.right, dt = er.top - ar.top, db = ar.bottom - er.bottom;
        const inset = Math.min(Math.max(dl, dt), Math.max(dr, dt), Math.max(dl, db), Math.max(dr, db)) - B;
        const want = Math.max(0, R - B - inset);
        if (inset >= 0 && inset <= R / 2 && Math.abs(want - r) >= 2) out.push({ k: 'P10 同心圆角', el: path(e), r, outer: path(a), R, B, inset: +inset.toFixed(1), want: +want.toFixed(1) });
        break;
      }
    }
    if ((e.tagName === 'BUTTON' || /\\b(chip|stt|ref)\\b/.test(e.className)) && e.scrollWidth > e.clientWidth + 1 && cs.overflow !== 'visible')
      out.push({ k: 'P11 HUG 被挤', el: path(e), text: e.innerText.slice(0, 20), sw: e.scrollWidth, cw: e.clientWidth });
  }
  return out;
})()`;

await cmd('Fetch.enable', { patterns: ['http://127.0.0.1:8787/', '*/i18n-en*', '*/live-report.js*', '*/api/*'].map(urlPattern => ({ urlPattern })) });
// 让 Chrome 自己退：直接结束主进程会留下子进程占着临时目录，删不掉
const end = async () => { const gone = new Promise(r => chrome.once('exit', r)); cmd('Browser.close'); await Promise.race([gone, sleep(5000)]); chrome.kill(); rmSync(prof, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 }); };

// 在页面里跑：一套演示从头走到尾。真实的名字只在页面里比对，报告只说露出的是哪一类，不带内容；界面自己就有的词不算
const REAL = `(async () => {
  const get = p => fetch('/api/' + p).then(r => r.json()).catch(() => ({})), [pc, ag, pj, fl, kb, td, home] = await Promise.all(['pieces', 'agent', 'projects', 'follows', 'kb', 'work/today', 'home'].map(get));
  const src = await (await fetch('/')).text(), all = [['成品', pc.items], ['会话', ag.sessions], ['目录', ag.projects], ['项目', pj.projects], ['关注', fl.items], ['主题', kb.topics], ['事项', td.items], ['周报', home.work?.drafts], ['审批', home.approvals]];
  window.__real = all.flatMap(([k, l]) => (l || []).map(x => [String(x.title || x.name || '').trim(), k])).filter(([s]) => s.length > 3 && !src.includes(s));
  return __real.length; })()`;
const DEMO = id => `(async () => {
  const W = ms => new Promise(r => setTimeout(r, ms)), out = [], t = Date.now(); let last = -1;
  gpStart('${id}'); await W(1200);
  for (;;) {
    if (!gp) return [...out, '中途退出'];
    const st = GP['${id}'].steps[gp.i], no = '第 ' + (gp.i + 1) + ' 步「' + st.t + '」';
    if (gp.failed || Date.now() - t > 90000) return [...out, no + '走不下去：' + (gp.failed || '超过 90 秒')];
    if (!gp.acting && !smp?.st.busy) {
      if (gp.i !== last) {
        last = gp.i; await W(350);
        if (st.spot && !st.spot()?.getClientRects().length) out.push(no + '没有高亮目标');
        const mine = JSON.stringify(smp?.d || {}), txt = document.body.innerText;
        for (const k of new Set(__real.filter(([s]) => txt.includes(s) && !mine.includes(s)).map(x => x[1]))) out.push(no + '露出真实的' + k);
      }
      if (st.fin) break;
      gpAct();
    }
    await W(150);
  }
  smpOff(false); await W(900); return out;
})()`;
if (process.argv[2] === 'demo') {
  await cmd('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await cmd('Page.navigate', { url: 'http://127.0.0.1:8787/' });
  await sleep(5000);
  console.log('比对的真实名字', await ev(REAL), '个');
  let bad = 0;
  for (const id of process.argv[3]?.split(',') || await ev('Object.keys(GP)')) { const o = await ev(DEMO(id)); if (!o || o.length) bad++; console.log(o && !o.length ? 'PASS' : 'FAIL', id, (o || ['脚本出错']).join('；')); }
  await end();
  process.exit(bad ? 1 : 0);
}

if (process.argv[2] === 'idle') {
  await cmd('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await cmd('Page.navigate', { url: 'http://127.0.0.1:8787/' });
  await sleep(5000);
  // 先把每页进一遍：有的请求进过某页之后就在所有页面一直发
  for (const t of await ev('PAGES')) { await ev(`tab('${t}')`); await sleep(1000); }
  let bad = 0;
  for (const t of process.argv[3]?.split(',') || ['ov', 'pr', 'pj', 'as', 'pc', 'bot', 'kb', 'tm']) {
    await ev(`tab('${t}')`);
    await sleep(4000);
    await ev('performance.clearResourceTimings()');
    await sleep(20000);
    const l = await ev(`Object.values(performance.getEntriesByType('resource').filter(e => e.name.includes('/api/')).reduce((m, e) => {
      const u = new URL(e.name).pathname, x = m[u] ||= { u, n: 0, ms: 0 }; x.n++; x.ms += Math.max(0, e.responseStart - e.requestStart); return m; }, {})).sort((a, b) => b.ms - a.ms)`);
    const sum = l.reduce((n, x) => n + x.ms, 0);
    if (sum > 1500) bad++;
    console.log(sum > 1500 ? 'FAIL' : 'PASS', t, Math.round(sum) + ' ms', l.slice(0, 5).map(x => `${x.u} ×${x.n} ${Math.round(x.ms)}ms`).join('  '));
  }
  await end();
  process.exit(bad ? 1 : 0);
}

const all = {};
const add = (page, list) => { for (const o of list || []) (all[o.k + o.el] ||= { ...o, pages: [] }).pages.push(page); };
const ref = process.argv[2];
// 表单里的控件（含用 form="…" 挂上去的）不能和函数同名：表单上的内联处理函数会先找到控件，点「保存」没反应（企业统一登录曾因此存不了）
for (const [form] of src.matchAll(/<form\b[\s\S]*?<\/form>|<[a-z-]+\b[^>]*\bform="[^"]+"[^>]*>/g))
  for (const [tag] of form.matchAll(/<(?:button|input|select|textarea|nt-select|fieldset|output)\b[^>]*>/g))
    for (const [, n] of tag.matchAll(/\b(?:id|name)="([\w$]+)"/g)) if (src.includes(`function ${n}(`)) add('源码', [{ k: '控件与函数同名', el: '#' + n }]);
// 宽窗口与小窗（§18 第 7 条的 1280 与 400）各走一遍
for (const [w, h] of [[1280, 860], [400, 760]]) {
  await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: false });
  await cmd('Page.navigate', { url: 'http://127.0.0.1:8787/' });
  await sleep(4000);
  for (const t of ['ov', 'bot', 'kb', 'pr', 'dl', 'mk', 'sc']) { await ev(t === 'mk' ? "pfGo('weixin')" : `tab('${t}')`); await sleep(1800); add(`${t}@${w}`, await ev(AUDIT)); }
  if (ref) {
    const [platform, kind, ...rest] = ref.split('/');
    await ev("tab('pr')");
    await sleep(800);
    await ev(`openThread(${JSON.stringify({ platform, kind, id: rest.join('/') })})`);
    await sleep(3000);
    add(`detail@${w}`, await ev(AUDIT));
  }
}
// 全应用只用 --font 与 --mono 两套字体（DESIGN §2.1）；品牌字「Nuttle」除外
const FONT = `(() => { const f = {}, w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (w.nextNode()) { const e = w.currentNode.parentElement; if (!w.currentNode.data.trim() || !e.getClientRects().length || e.closest('.rail-name')) continue;
    const n = getComputedStyle(e).fontFamily; if (!/^"?(Niphra|Maple Mono)/.test(n)) f[n.slice(0, 30)] ??= e.id || e.className || e.tagName; }
  return Object.entries(f).map(([n, el]) => ({ k: '字体不一致', el: el + ' ' + n })); })()`;
// 应用里不许要横向滚动才看得见的东西（鼠标滚轮滚不动）：设置页的分类曾在最小窗口里藏掉 9 个。代码块、终端除外
const SIDE = `[...document.querySelectorAll('.app *, dialog[open] *')].filter(e => e.clientWidth > 60 && e.scrollWidth > e.clientWidth + 2 && !e.closest('pre,.xterm') && /auto|scroll/.test(getComputedStyle(e).overflowX) && e.checkVisibility()).map(e => ({ k: '要横向滚动', el: (e.id || e.className) + ' ' + e.clientWidth + '/' + e.scrollWidth }))`;
// 数字、日期、价格不许折成两行：接口表的「次数」到五位数曾折成「1234 / 5」
const WRAP = `(() => { const out = [], w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), r = document.createRange();
  while (w.nextNode()) { const n = w.currentNode, t = n.data.trim(), e = n.parentElement;
    if (t.length < 2 || t.length > 18 || !/^[¥$+−-]?\\d[\\d.,:%/−-]*( ?[万亿KM])?$/.test(t) || !e.getClientRects().length || e.closest('pre,.xterm')) continue;
    r.selectNodeContents(n); const l = [...r.getClientRects()];
    if (!e.closest('.wx-bubble') && l.length > 1 && l.at(-1).top - l[0].top > l[0].height / 2) out.push({ k: '数字折行', el: (e.closest('[id]')?.id || '') + ' ' + e.tagName + '.' + e.className }); }
  return out; })()`;
// 标题栏在真实窗口里要给右上角的窗口按钮留位置：默认大小与最小窗口、中英文各走一遍，各项不许压在一起（英文项目看板的搜索框曾盖住「来源」）
const BAR = `(() => { const c = [...document.querySelectorAll('.win-bar,.main [data-bar]')].filter(e => e.checkVisibility()).flatMap(b => [...b.querySelectorAll('h1,h2,button,summary,input,nt-select,.num,small')]).filter(e => e.checkVisibility() && e.getClientRects().length && !e.closest('.more-pop') && getComputedStyle(e).opacity !== '0');
  const l = c.filter(e => !c.some(x => x !== e && x.contains(e))).map(e => [e.id || e.textContent.trim().slice(0, 12) || e.className, e.getBoundingClientRect()]).filter(x => x[1].width).sort((a, b) => a[1].left - b[1].left);
  return l.flatMap(([n, r], i) => l[i + 1]?.[1].left < r.right - 1 || r.right > innerWidth - 136 ? [{ k: '标题栏重叠', el: n + ' / ' + (l[i + 1]?.[0] || '窗口按钮') }] : []); })()`;
// 不用两头全圆的胶囊，也不用带底色的小标签（DESIGN §3.2、§5）：按钮、页签、状态、计数都不套。开关、头像、图片上的字除外
const PILL = `[...document.querySelectorAll('.main *, dialog[open] *')].filter(e => { const s = getComputedStyle(e), h = e.offsetHeight, w = e.offsetWidth;
  if (h < 12 || h > 44 || w < h + 7 || !e.checkVisibility() || e.closest('.track,svg,canvas,.lk-cv,.lk-pv,.av,.driver-popover,.bc-a')) return false;
  const see = c => !/, 0\\)$/.test(c), bg = see(s.backgroundColor), line = parseFloat(s.borderTopWidth) > 0 && see(s.borderTopColor);
  return (bg || line) && (parseFloat(s.borderTopLeftRadius) >= h / 2 - 1 || bg && h <= 26 && w < 160 && e.children.length < 3 && e.textContent.trim() && !/^(BUTTON|KBD|INPUT|CODE|MARK)$/.test(e.tagName)); })
  .map(e => ({ k: '胶囊或底色标签', el: (e.closest('[id]')?.id || '') + ' ' + e.tagName + '.' + e.className + ' ' + e.textContent.trim().slice(0, 8) }))`;
for (const lang of ['zh', 'en']) {
  await ev(`localStorage.setItem('ui_lang', '${lang}')`);
  for (const [w, h] of [[1240, 880], [940, 620]]) {
    await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: false });
    await cmd('Page.navigate', { url: 'http://127.0.0.1:8787/' });
    await sleep(2500);
    let pages;   // 换语言后页面可能再载入一次，等它就绪
    for (let i = 0; i < 40 && !pages; i++) { await sleep(250); pages = await ev("typeof PAGES === 'object' && typeof LANG === 'string' && LANG === '" + lang + "' && PAGES"); }
    if (!pages) { add(`${w} ${lang}`, [{ k: '页面没打开', el: lang }]); continue; }
    await ev("document.documentElement.classList.add('tauri')");
    for (const t of pages) { await ev(`tab('${t}')`); await sleep(500); for (const c of [BAR, FONT, SIDE, WRAP, PILL]) add(`${t}@${w} ${lang}`, await ev(c)); }
  }
}
// 回复、知识、技能三处正文的排版：编号照原文、套着的代码块不被拆开、记号不露在字面上（曾把 2. 显示成 6.，--- 和 [x] 原样露着）
const MD = ['1. **甲**', '   - 乙', '     补一句', '2. 丙 `*.ts` 3 * 4', '', '---', '- [x] 丁', '- [ ] ~~戊~~', '', '> 说明：看 *这里*', '>', '> 3. 己', '', '```markdown', '## 块里的', '```json', '{}', '```', '```', '#### 庚'].join('\n');
add('正文排版', await ev(`(() => { const b = document.createElement('div'), out = [];
  for (const [n, f] of Object.entries({ mdLite, bcMd, skMd })) {
    b.innerHTML = f(${JSON.stringify(MD)});
    const got = [[...b.querySelectorAll('li[value]')].map(e => e.value).join(), b.querySelectorAll('pre').length, b.querySelector('pre')?.textContent.split('\\n').length, b.querySelectorAll('li.ck').length, b.querySelectorAll('hr,blockquote,s').length].join(' / ');
    b.querySelectorAll('pre,code').forEach(e => e.remove());
    const raw = b.innerText.match(/\\*\\*|---|\\[[ x]\\]|(^|\\n)>|##|~~|\x60/);
    if (got !== '1,2,3 / 1 / 4 / 2 / 3' || raw) out.push({ k: '正文排版', el: n + ' ' + got + (raw ? ' 露出 ' + raw[0] : '') });
  }
  return out; })()`));
console.log(JSON.stringify(Object.values(all), null, 1));
await end();
