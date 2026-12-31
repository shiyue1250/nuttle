// 界面检查：每个页面、每个弹窗都打开一遍，量版式（圆角、被挤、被切、叠字、对不齐、要横向滚动……，逐条见下面与 ui-look.js）。
// 用法：先开着囤囤鼠（开发版或测试包，8787），再 node server/ui-audit.mjs [平台/类型/编号]，约 12 分钟；给了编号再打开那条详情一起查。
//   没有发现时输出 []，有就逐条列出哪类问题、哪个元素、哪些画面。只查当前数据下看得见的；没数据、没登录开不了的列在「没检查」里，不算通过。
// node server/ui-audit.mjs part 1/3：只走其中一份；三份同时开就是全量，约 4 分钟（内存紧就分两份）。端口自动分配，几份互不影响。
// node server/ui-audit.mjs only 弹窗编号,画面名：只打开 ui-look.js 里点名的几个，改完一处马上看。
// node server/ui-audit.mjs fail [弹窗编号,画面名]：让所有读取都失败再走一遍：要写出原因，不许一直转圈、空白，也不许说成「暂无」。
// node server/ui-audit.mjs slow [弹窗编号,画面名]：读取先压着不回，看这时的画面：不许空白，也不许先写「暂无」、读到以后又没了。
// node server/ui-audit.mjs demo [演示号,演示号]：把演示引导逐步走到底（默认 7 套全走，约 4 分钟）。
//   改版后某一步点不到、画面里露出真实数据，界面都不会报错，只有真走一遍才知道；改过界面就跑一次。
// node server/ui-audit.mjs idle [页,页]：每页先进一次，再各停 20 秒，按「次数 × 耗时」列出后台请求（默认 8 页，约 4 分钟）。
//   一页合计超过 1.5 秒（约 0.075 核）算不达标：开着不动也在反复重取，界面上看不出来，只会让电脑一直热。
// node server/ui-audit.mjs drag [画面名,画面名]：按住拖动能不能移动窗口。每个画面沿顶部整条、左栏真按真拖一遍，再逐项按：点一下仍是点、
//   选字 / 输入框 / 滚动条 / 看板卡片 / 左右滑 / 拉高输入框各归各用；列出每个画面有多大地方能拖。1/3、2/3、3/3 同时开约 1 分半。
// node server/ui-audit.mjs first [画面名,画面名] [截图目录]：第一眼有多少东西。每个画面和弹窗数一屏里能点的、开关和选择、字行、几屏长；
//   1/3、2/3、3/3 同时开约 2 分钟。达不达标由上面的全量检查判（「第一眼太多」），这里只列数字。
// WEBKIT=1 node server/ui-audit.mjs …（只在 Mac 上，要有 Xcode 命令行工具）：同一套换成系统 WebKit 跑。macOS 上正式程序的窗口就是它，
//   有些写法 Chromium 认、它不认（箭头、选字、裁切），在 Chrome 里看不出来；Mac 重编前跑一次。
// 界面取磁盘上的 ui/ 与 i18n-en.js（改完不用重编就能查），数据取正在运行的囤囤鼠。
// 只读：写请求全拦下，自动整理（auto=1）不触发，跑一遍不改用户数据、不花额度。
// 按协作约定：Chrome 加 --no-proxy-server、用临时配置目录，跑完删掉。
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { page as src } from './ui-page.cjs';

const prof = mkdtempSync(join(tmpdir(), 'nuttle-ui-audit-'));
const sleep = ms => new Promise(r => setTimeout(r, ms));
let chrome, sock;
if (process.env.WEBKIT) ({ chrome, sock } = await (await import('./ui-webkit.mjs')).open(prof));
else {
  const bin = ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', 'C:/Program Files/Google/Chrome/Application/chrome.exe',
    'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe'].find(existsSync);
  chrome = spawn(bin, ['--headless=new', '--remote-debugging-port=0', '--no-proxy-server', '--disable-component-update', '--disable-features=OptimizationGuideModelDownloading', `--user-data-dir=${prof}`, '--window-size=1280,860', 'about:blank'], { stdio: 'ignore' });
  let ws;
  for (let i = 0; i < 40 && !ws; i++) {
    await sleep(250);
    try { ws = (await (await fetch(`http://127.0.0.1:${readFileSync(join(prof, 'DevToolsActivePort'), 'utf8').split('\n')[0]}/json`)).json()).find(x => x.type === 'page')?.webSocketDebuggerUrl; } catch {}
  }
  sock = new WebSocket(ws);
  await new Promise(r => sock.onopen = r);
}
process.once('exit', () => chrome.kill());   // 中途报错也不留下浏览器
let id = 0, failing = false, held = null, dragged = 0;
const asked = {};   // 读取失败时，每个接口被要了几次
const pend = {};
// 用 POST 但只读的几个动作放行，不然转发、复盘、流程这些画面打开就是报错，量不到东西
const READ = new Set(['forward.list', 'forward.read', 'flowbook.get', 'load', 'recent', 'brief.open', 'brief.read', 'control.folders', 'capture.list', 'capture.inspect', 'outbox.open', 'outbox.preview']);
const reads = q => { try { return !failing && q.method === 'POST' && READ.has(JSON.parse(q.postData || '{}').action); } catch { return false; } };
sock.onmessage = e => {
  const m = JSON.parse(e.data);
  if (m.method === 'Input.dragIntercepted') dragged++;
  if (m.method === 'Fetch.requestPaused') {   // 界面语言由本脚本定，去掉「跟上应用设置」那一句
    const { requestId, request: q } = m.params, disk = { '/': ['', 'text/html'], '/i18n-en.js': ['i18n-en.js', 'text/javascript'], '/live-report.js': ['live-report.js', 'text/javascript'], '/i18n-en-err.json': ['i18n-en-err.json', 'application/json'] }[new URL(q.url).pathname],
      font = new URL(q.url).pathname.match(/^\/vendor\/\w+-latin\.woff2$/)?.[0];
    if (font) return cmd('Fetch.fulfillRequest', { requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: 'font/woff2' }], body: readFileSync(new URL('.' + font, import.meta.url)).toString('base64') });
    if (disk) return cmd('Fetch.fulfillRequest', { requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: disk[1] + '; charset=utf-8' }], body: Buffer.from((disk[0] ? readFileSync(new URL(disk[0], import.meta.url), 'utf8') : src).replace('syncLang(state.ui_lang);', '')).toString('base64') });
    if (failing && q.method === 'GET' && !/^\/api\/(state|events|usage)$/.test(new URL(q.url).pathname) && (asked[new URL(q.url).pathname] = (asked[new URL(q.url).pathname] || 0) + 1)) return cmd('Fetch.fulfillRequest', { requestId, responseCode: 500, responseHeaders: [{ name: 'Content-Type', value: 'application/json' }], body: btoa('{"error":"audit: read failed"}') });
    if (held && q.method === 'GET' && !/^\/api\/(state|events|usage)$/.test(new URL(q.url).pathname)) return held.push(() => cmd('Fetch.continueRequest', { requestId, ...(q.url.includes('auto=1') && { url: q.url.replace('auto=1', 'auto=0') }) }));
    if (reads(q)) return cmd('Fetch.continueRequest', { requestId });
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

const LOOK = readFileSync(new URL('ui-look.js', import.meta.url), 'utf8');
// 载入页面、等它就绪、装上 ui-look.js；返回一级页面清单
async function load(w, h, lang) {
  await ev(`localStorage.setItem('ui_lang', '${lang}')`);
  await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: false });
  await cmd('Page.navigate', { url: 'http://127.0.0.1:8787/' });
  await sleep(2500);
  let pages;   // 换语言后页面可能再载入一次，等它就绪
  for (let i = 0; i < 40 && !pages; i++) { await sleep(250); pages = await ev("typeof PAGES === 'object' && typeof LANG === 'string' && LANG === '" + lang + "' && typeof pj === 'object' && !!pj && PAGES"); }
  if (pages) { await ev("document.documentElement.classList.add('tauri');" + LOOK); await ev('audit.learn()'); }
  return pages;
}
// 打开 VIEWS 或 OPEN 里的一个，等它静下来再跑 js；返回 { why: 没有数据 } / { bad: 打不开 } / { list }
const visit = (kind, key, js) => ev(`(async () => {
  audit.tidy(); await audit.calm(1500);
  let r; try { r = await Promise.race([Promise.resolve(audit.${kind}[${JSON.stringify(key)}]()).then(x => ({ x })), new Promise(r => setTimeout(r, 45000, {}))]); } catch (e) { return { bad: e.message }; }
  if (typeof r.x === 'string' && r.x) return { why: r.x };
  await audit.calm();
  if ('${kind}' === 'OPEN' && !document.getElementById(${JSON.stringify(key)})?.open) return { bad: '没有打开', tip: $('toast').textContent };
  return { list: ${js} };
})()`);
const picked = process.argv[3]?.split(',');
// 第一眼：一屏里能点的、开关和选择、字行、字数，和总共几屏长（DESIGN.md「先收起来」）。来做决定、改设置的画面，能点的超过 30 个或长过两屏半就报「第一眼太多」，
// 按项目、按天、按类收成几行（render.js 的 lkFold）。下面这些是来找东西、比较、读内容的，密度就是用处，不查；新画面不在这里就会被查
const DENSE = new Set(['pr', '最近记下', '会话的图片与文件', '会话里的文件', 'Bot 的图片与文件', '查找会话内容', 'dl', 'pc', 'pj', 'mk', 'ep', '经验 things', '项目完成', 'drSkill', 'drFollowMgr', 'dlgFollow', 'dlgGtPick', 'dlgPjGrp', 'dlgIface', 'resumeDialog', 'dlgMedia', 'dlgView',   // 找、比较
  'wx', 'bot', 'Bot chat', '一个群聊', '一个会话', '会话旁的步骤', '小组', '会中小窗', '会话旁的成品', '群的今天', '合并转发', '回放评论', 'dlgThread',   // 聊天与评论
  '分析结果', '直播复盘', '项目汇报', '读一份成品', 'prReview', 'dlgVer', 'dlgKnCh']);   // 读一篇
const FIRST = `(() => { const L = document.querySelector('.side')?.getBoundingClientRect().right || 0, m = document.querySelector('dialog[open]') || document.querySelector('.main'), H = innerHeight;
      const see = e => { const r = e.getBoundingClientRect(); return r.width > 2 && r.height > 2 && r.top < H - 8 && r.bottom > 56 && r.right > L && r.left < innerWidth && e.checkVisibility({ opacityProperty: true, visibilityProperty: true }); };
      const act = [...m.querySelectorAll('button,a,[onclick],input,select,nt-select,textarea,[role=button],summary')].filter(e => see(e) && !e.closest('[data-bar]') && !e.disabled && getComputedStyle(e).pointerEvents !== 'none');
      const w = document.createTreeWalker(m, NodeFilter.SHOW_TEXT), r = document.createRange(), lines = new Set(); let n = 0;
      while (w.nextNode()) { const t = w.currentNode, e = t.parentElement; if (!t.data.trim() || e.closest('[data-bar],option,script,style') || !see(e)) continue; r.selectNodeContents(t); for (const q of r.getClientRects()) if (q.top < H - 8 && q.bottom > 56) { lines.add(Math.round(q.top / 6) + ':' + Math.round(q.left / 200)); } n += t.data.trim().length; }
      const sc = [...m.querySelectorAll('*'), m].filter(e => e.scrollHeight > e.clientHeight + 4 && /auto|scroll/.test(getComputedStyle(e).overflowY) && e.clientHeight > 200).map(e => e.scrollHeight / e.clientHeight);
      return { 可点: act.length, 开关和选择: act.filter(e => e.matches('input,select,nt-select,textarea')).length, 字行: lines.size, 字: n, 几屏长: +Math.max(1, ...sc).toFixed(1) }; })()`;
const FEW = k => `(r => r.可点 > 30 || r.几屏长 > 2.5 ? [{ k: '第一眼太多', el: ${JSON.stringify(k)} + '：能点的 ' + r.可点 + ' 个，' + r.几屏长 + ' 屏长。按组收起来；来找东西、读内容的画面写进 server/ui-audit.mjs 的 DENSE' }] : [])(${FIRST})`;
// 一级页面、里层画面、每个弹窗依次打开，各做一次 fn(画面名)；第 3 个参数可以是画面名，或 1/2 这样的份数
async function walk(pages, fn, dialogs) {
  const all = await ev('({ VIEWS: Object.keys(audit.VIEWS), OPEN: Object.keys(audit.OPEN) })'), part = process.argv[3]?.match(/^(\d)\/(\d)$/);
  const list = [...pages.map(k => ['', k]), ...all.VIEWS.map(k => ['VIEWS', k]), ...(dialogs ? all.OPEN.map(k => ['OPEN', k]) : [])];
  for (const [i, [kind, k]] of list.entries()) {
    if (part ? i % part[2] !== part[1] - 1 : picked && !picked.includes(k)) continue;
    if (!kind) await ev(`(async () => { audit.tidy(); tab('${k}'); await audit.calm(); })()`);
    else { const r = await visit(kind, k, '[]'); if (r?.why || !r?.list) { console.log('SKIP', k, r?.why || r?.bad || ''); continue; } }
    await fn(k);
  }
}
if (process.argv[2] === 'fail') {
  // 先正常载入，再让读取全部失败。弹窗打开时不读数据的，没有报错也算对
  const JUDGE = `(() => { const d = [...document.querySelectorAll('dialog[open]')].pop(), top = d || document.querySelector('.main'), t = top.innerText + $('toast').textContent, out = [];
    if ([...top.querySelectorAll('.tm-loading-spinner')].some(e => e.checkVisibility())) out.push('一直在读取');
    const own = [], w = document.createTreeWalker(top, NodeFilter.SHOW_TEXT);   // 界面自己写的字，不含用户的内容；项目卡是读到了才有的
    while (w.nextNode()) { const e = w.currentNode.parentElement; if (e.checkVisibility() && !e.closest('[translate=no],.pj-cd')) own.push(w.currentNode.data); }
    if (!t.includes('audit: read failed') && !/重试|重新读取/.test(t)) { if (t.trim().length < 12 && d?.id !== 'dlgPic') out.push('空白'); const m = own.join(' ').match(/.{0,8}(暂无|尚未(?!确认|完成)|未配置|未设置|已不在).{0,8}/); if (m) out.push('没读到却写成「' + m[0].trim() + '」'); }
    return out; })()`;
  let bad = 0;
  const pages = await load(1240, 880, 'zh'), keys = await ev('({ VIEWS: Object.keys(audit.VIEWS), OPEN: Object.keys(audit.OPEN) })');
  failing = true;
  // 没读到就不打开的，提示里要写原因；「打开」这一步自己先读数据的，读不到就开不了
  const say = (key, r) => {
    const loop = Object.entries(asked).filter(([, n]) => n > 12).map(([p, n]) => `没读到就反复重取 ${p}，${n} 次`); for (const k in asked) delete asked[k];
    if (!loop.length && (r?.why || r?.tip || r?.bad?.includes('audit: read failed'))) return;
    const l = loop.concat(r?.why || r?.tip ? [] : r?.bad ? [r.bad] : Array.isArray(r?.list) ? r.list : ['脚本出错 ' + JSON.stringify(r)]); if (l.length) bad++; console.log(l.length ? 'FAIL' : 'PASS', key, l.join('；')); };
  const again = async r => { if (!r?.list?.length) return r; await sleep(2500); return { list: await ev(JUDGE) }; };   // 慢一点不算，过两秒半还这样才算
  if (!picked) for (const t of pages) say(t, await again({ list: await ev(`(async () => { audit.tidy(); tab('${t}'); await audit.calm(); return ${JUDGE}; })()`) }));
  for (const kind of ['VIEWS', 'OPEN']) for (const key of keys[kind]) if (!picked || picked.includes(key)) say(key, await again(await visit(kind, key, JUDGE)));
  await end();
  process.exit(bad ? 1 : 0);
}
if (process.argv[2] === 'slow') {
  const NONE = `(() => { const top = [...document.querySelectorAll('dialog[open]')].pop() || document.querySelector('.main'), out = [], w = document.createTreeWalker(top, NodeFilter.SHOW_TEXT);
    while (w.nextNode()) { const e = w.currentNode.parentElement, t = w.currentNode.data.trim(); if (/暂无|尚未(?!确认|完成)|未配置|未设置|已不在/.test(t) && e.checkVisibility() && !e.closest('[translate=no]')) out.push(t.slice(0, 24)); }
    return { id: top.id, none: out, blank: top.innerText.trim().length < 12 && !top.querySelector('.tm-loading,[aria-busy=true],[role=status],img') }; })()`;
  const letGo = async () => { const l = held || []; held = null; for (const f of l) f(); await ev('audit.quick = false; audit.calm(8000)'); };
  let bad = 0;
  const pages = await load(1240, 880, 'zh'), keys = await ev('({ VIEWS: Object.keys(audit.VIEWS), OPEN: Object.keys(audit.OPEN) })');
  // 压着读取打开，看一眼；放行以后再看一眼：先写了「暂无」、读到以后没了的，就是抢着写的
  const look = async open => {
    await ev('audit.tidy(); audit.calm(1500)'); held = []; await ev('audit.quick = true; 0');
    const r = await ev(`Promise.race([Promise.resolve().then(() => ${open}).then(x => ({ x }), e => ({ x: e.message })), new Promise(r => setTimeout(r, 1500, {}))])`); await sleep(700);
    const a = await ev(NONE); await letGo(); const b = await ev(NONE);
    return { why: typeof r?.x === 'string' && r.x, at: a?.id, l: [...(a?.blank ? ['空白'] : []), ...(a?.none || []).filter(t => a.id === b?.id && !b.none.includes(t)).map(t => `先写「${t}」，读到以后没了`)] };
  };
  const say = (key, r) => { if (r.l.length) bad++; console.log(r.l.length ? 'FAIL' : r.why ? 'SKIP' : 'PASS', key, r.l.join('；') || r.why || ''); };
  if (!picked) for (const t of pages) say(t, await look(`tab('${t}')`));
  for (const kind of ['VIEWS', 'OPEN']) for (const key of keys[kind]) {
    if (picked && !picked.includes(key)) continue;
    const go = `audit.${kind}[${JSON.stringify(key)}]()`;
    let r = await look(go);
    if (r.why || kind === 'OPEN' && r.at !== key) { await ev(go); await ev('audit.calm()'); r = await look(go); }   // 要先有别的数据才开得了：正常开一遍，再压着开
    say(key, r);
  }
  await end();
  process.exit(bad ? 1 : 0);
}

if (process.argv[2] === 'first') {
  const pages = await load(1240, 880, 'zh'), dir = process.argv[4];
  await walk(pages, async k => {
    const r = await ev(FIRST);
    console.log(k + '\t' + Object.entries(r || {}).map(([a, b]) => a + ' ' + b).join('\t'));
    if (dir) { const p = await cmd('Page.captureScreenshot', { format: 'jpeg', quality: 70 }); writeFileSync(join(dir, k.replace(/[\\/ ]/g, '_') + '.jpg'), Buffer.from(p.result.data, 'base64')); }
  }, true);
  await end();
  process.exit(0);
}
if (process.argv[2] === 'drag') {
  // 桌面窗口的接口换成记数的假接口；拖动用 CDP 的真实鼠标事件，走和用户一样的一整套处理
  await cmd('Page.addScriptToEvaluateOnNewDocument', { source: `window.__moves = 0; window.__TAURI_INTERNALS__ = { invoke: async c => { if (c.endsWith('start_dragging')) __moves++; } };
    document.addEventListener('mousedown', e => { if (!e.button && e.target.hasAttribute('data-tauri-drag-region')) { e.preventDefault(); e.stopImmediatePropagation(); __moves++; } });` });   // 后一段照 Tauri 自带的拖动区写：同一次按住两边都动就会数成 2
  await cmd('Page.enable');
  const pages = await load(1240, 880, 'zh'), size = (width, height, screenWidth = 1920, screenHeight = 1080) => cmd('Emulation.setDeviceMetricsOverride', { width, height, screenWidth, screenHeight, deviceScaleFactor: 1, mobile: false });
  await size(1240, 880);   // 屏幕比窗口大，才不算最大化
  const mouse = (type, x, y, o) => cmd('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1, ...o });
  const drag = (x, y, dx = 24, dy = 0, o) => {   // 按下、拖开、松手；连着发，只等最后一个
    mouse('mouseMoved', x, y, { button: 'none', buttons: 0 }); mouse('mousePressed', x, y, o);
    if (dx || dy) for (const k of [0.25, 0.6, 1]) mouse('mouseMoved', x + dx * k, y + dy * k, o);
    return mouse('mouseReleased', x + dx, y + dy, { ...o, buttons: 0 });
  };
  const press = async (...a) => { await ev('__moves = 0'); await drag(...a); return ev('__moves'); };   // 返回移动窗口的次数
  let bad = 0
  const say = (ok, name, more = '') => { if (!ok) bad++; console.log(ok ? 'PASS' : 'FAIL', name, more); };
  const name = `(e => (e.id && '#' + e.id || e.textContent.trim().slice(0, 10) || e.className || e.tagName) + '')`;
  const over = `view + '|' + [...document.querySelectorAll('dialog[open],:popover-open')].map(e => e.id || e.className).filter(x => !['toast', 'capNote'].includes(x)).join()`;   // 自己弹出来的提示不算
  // 顶部整条、左栏每一行：除了输入框，按哪里都要能拖，而且不许顺带点开东西。左栏每页一样，只在第一个画面按
  let side = true;
  const strip = async key => {
    const pts = await ev(`(() => { const p = []; for (let x = 20; x < innerWidth - 8; x += 40) p.push([x, 28]); if (${side}) for (let y = 76; y < innerHeight - 8; y += 34) p.push([90, y]);
      return p.map(([x, y]) => { const e = document.elementFromPoint(x, y); return [x, y, !e || e.closest('input,textarea,dialog') ? '' : ${name}(e)]; }).filter(x => x[2]); })()`);
    const was = await ev(over), miss = []; side = false;
    await ev('__moves = 0'); await Promise.all(pts.map(([x, y]) => drag(x, y)));
    if (await ev('__moves') !== pts.length) for (const [x, y, w] of pts) { const m = await press(x, y); if (m !== 1) miss.push(`${x},${y} ${w} 移动 ${m} 次`); }
    const now = await ev(over); if (was !== now) miss.push('拖的时候点开了东西：' + was + ' → ' + now);
    const area = await ev(`(() => { const L = document.querySelector('.side')?.getBoundingClientRect().right || 0, s = { 顶部: [0, 0], 左栏: [0, 0], 正文: [0, 0] };
      for (let y = 4; y < innerHeight; y += 12) for (let x = 4; x < innerWidth; x += 12) { const e = document.elementFromPoint(x, y); if (!e) continue; const c = s[y < 56 ? '顶部' : x < L ? '左栏' : '正文']; c[1]++; if (e.hasAttribute('data-tauri-drag-region') || !winKeep({ target: e, clientX: x, clientY: y })) c[0]++; }
      return Object.entries(s).map(([k, [a, b]]) => k + ' ' + Math.round(a * 100 / (b || 1)) + '%').join('  '); })()`);
    say(!miss.length, key, area + (miss.length ? '  ' + miss.join('；') : ''));
  };
  await walk(pages, strip);
  // 逐项按：点一下仍是点；按住拖动本来有用处的，各归各用
  if (!/^[^1]\//.test(process.argv[3] || '')) {
    const at = (js, fx = 0.5, fy = 0.5) => ev(`(() => { const e = ${js}, r = e?.getBoundingClientRect(); return r?.width ? [r.left + (${fx} < 0 ? r.width + ${fx} : ${fx} <= 1 ? r.width * ${fx} : ${fx}), r.top + r.height * ${fy}] : null; })()`);
    const one = s => `document.querySelector(${JSON.stringify(s)})`, item = async (n, p, moves, js, dx, dy, o) => { if (!p) return say(false, n, '画面里没有'); const m = await press(...p, dx, dy, o); await sleep(120); const r = js ? await ev(js) : true; say(m === moves && !!r, n, m === moves && r ? '' : `移动 ${m} 次，结果 ${JSON.stringify(r)}，按在 ${await ev(`(e => e && e.outerHTML.slice(0, 120))(document.elementFromPoint(${p}))`)}`); };
    // 看得见的一段字：[按下的横坐标, 纵坐标]；正文画得慢，等它出来
    const words = `(async () => { for (let i = 0; i < 24; i++) { const w = document.createTreeWalker(document.querySelector('.main'), NodeFilter.SHOW_TEXT), r = document.createRange();
      while (w.nextNode()) { const t = w.currentNode, e = t.parentElement, s = getComputedStyle(e); if (t.data.trim().length < 8 || s.cursor === 'pointer' || s.webkitUserSelect === 'none' || e.closest('button,a,summary,[data-bar],textarea')) continue;
        r.selectNodeContents(t); const q = r.getClientRects()[0]; if (q && q.top > 100 && q.bottom < innerHeight - 60 && q.width > 100) return [q.left + 4, q.top + q.height / 2]; }
      await new Promise(r => setTimeout(r, 250)); } })()`;
    await visit('VIEWS', '读一份成品', '[]');
    await item('正文的字：选中，不移动', await ev(words), 0, `getSelection().toString().length > 3`, 120);
    await ev('getSelection().removeAllRanges()');
    await item('字边上 6 像素：也算选字', await ev(`${words}.then(w => w && [w[0] - 10, w[1]])`), 0, `getSelection().toString().length > 3`, 120);
    await ev('getSelection().removeAllRanges()');
    const sc = `[...document.querySelectorAll('.main *')].filter(e => e.scrollHeight > e.clientHeight + 200 && /auto|scroll/.test(getComputedStyle(e).overflowY)).sort((a, b) => b.clientHeight - a.clientHeight)[0]`;
    await ev(`(e => { e.style.scrollBehavior = 'auto'; e.scrollTop = 0; e.scrollTop = 30; window.__top = e.scrollTop; })(${sc})`); await sleep(200);   // 滚一下：macOS 的滚动条滚过才露出来
    await item('滚动条：滚动，不移动', await ev(`(e => { const r = e.getBoundingClientRect(); const w = e.offsetWidth - e.clientWidth; return [r.left + e.clientLeft + e.clientWidth + (w > 2 ? w / 2 : -5), r.top + 24]; })(${sc})`), 0, `(${sc}).scrollTop > window.__top`, 0, 160);
    await ev(`(e => { e.scrollTop = 1e7; })(${sc})`);
    await visit('VIEWS', '一个会话', '[]');
    await item('正文两边的空白：移动', await ev(`(() => { const r = document.querySelector('#asMain').getBoundingClientRect(); return [r.left + 30, r.top + r.height / 2]; })()`), 1, `!getSelection().toString()`, 60);
    await ev(`(() => { const t = document.querySelector('#asMain textarea,#asIn'); t.value = '按住拖动选中这几个字'; })()`);
    await item('输入框：选字，不移动', await at(`document.querySelector('#asMain textarea,#asIn')`, 14, 0.3), 0, `(t => { const n = t.selectionEnd - t.selectionStart; t.value = ''; return n > 2; })(document.querySelector('#asMain textarea,#asIn'))`, 90);
    const h0 = await ev(`getComputedStyle(document.documentElement).getPropertyValue('--in-h')`), grip = await at(one('#asMain .bc-grip'), 0.25);
    await item('输入框上沿：拉高，不移动', grip, 0, `getComputedStyle(document.documentElement).getPropertyValue('--in-h') !== ${JSON.stringify(h0)}`, 0, -60);
    await ev(`localStorage.removeItem('inH');document.documentElement.style.removeProperty('--in-h')`);
    if (!process.env.WEBKIT) await item('右键：不移动', await ev(`(() => { const r = document.querySelector('#asMain').getBoundingClientRect(); return [r.left + 30, r.top + r.height / 2]; })()`), 0, '', 60, 0, { button: 'right', buttons: 2 });
    await size(940, 620); await visit('VIEWS', '小组', '[]');   // 窗口缩到最小，成员那一排才排不下
    const sl = `[...document.querySelectorAll('.slide')].find(e => e.scrollWidth > e.clientWidth + 20 && e.getBoundingClientRect().width)`;
    if (await ev(`!!(${sl})`)) { await ev(`(${sl}).scrollLeft = 0`); await item('横着排不下的一排：左右滑，不移动', await at(sl, 0.6), 0, `(${sl}).scrollLeft > 20`, -80); } else console.log('SKIP', '左右滑：没有排不下的一排');
    await size(1240, 880);
    // 点一下、手抖 5 像素：都是点
    for (const [n, dx] of [['点一下：打开那一页', 0], ['手抖 5 像素：还是点', 5]]) { await ev(`(async () => { audit.tidy(); tab('sc'); await audit.calm(); })()`); await item(n, await at(one('#navOv')), 0, `view === 'ov'`, dx); }
    await item('按着「设置」拖：移动，不打开', await at(one('#navSc')), 1, `view === 'ov'`, 60);
    await ev(`document.querySelector('#navSc').focus()`); for (const type of ['keyDown', 'keyUp']) await cmd('Input.dispatchKeyEvent', { type, key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, ...(type === 'keyDown' && { text: '\r' }) });
    say(await ev(`view === 'sc'`), '拖完再按回车：照常打开');
    // 弹窗：标题、灰色背景拖着移动，弹窗不关；背景点一下照旧关
    await visit('OPEN', 'drPolicy', '[]');
    const dlg = `document.getElementById('drPolicy').open`;
    await item('弹窗标题：移动，弹窗还在', await at(one('#drPolicy .dhd'), 0.6), 1, dlg, 60);
    await item('弹窗外的灰色背景：移动，弹窗还在', [300, 500], 1, dlg, 60);
    await item('灰色背景点一下：关上', [300, 500], 0, `!${dlg}`, 0);
    // 最大化时只认顶部
    await size(1240, 880, 1240, 880);
    await ev(`(async () => { audit.tidy(); tab('sc'); await audit.calm(); })()`);
    await item('最大化：正文空白不移动', [900, 820], 0, '', 60);
    await item('最大化：顶部仍能移动', [700, 28], 1, '', 60);
    if (process.env.WEBKIT) { console.log('SKIP 右键、看板卡片：WebKit 会弹系统菜单、开系统拖放，屏幕外做不了'); await end(); process.exit(bad ? 1 : 0); }
    // 放在最后：拦下的拖放没有松手，之后的鼠标都归它
    await visit('VIEWS', '项目看板', '[]');
    await cmd('Input.setInterceptDrags', { enabled: true }); dragged = 0;
    const card = await at(one('.lk-tk[draggable=true]')), m0 = card && await press(...card, 60, 30);
    if (!card) console.log('SKIP', '看板卡片：没有能拖的卡片'); else say(!m0 && dragged === 1, '看板卡片：拖卡片，不移动', !m0 && dragged === 1 ? '' : `移动 ${m0} 次，拖卡片 ${dragged} 次`);
  }
  await end();
  process.exit(bad ? 1 : 0);
}

const all = {};
const add = (page, list) => { for (const o of list || []) (all[o.k + o.el] ||= { ...o, pages: [] }).pages.push(page); };
const only = process.argv[2] === 'only', part = process.argv[2] === 'part' && process.argv[3].split('/').map(Number), ref = only || part ? '' : process.argv[2], unseen = {};
const mineOf = i => !part || i % part[1] === part[0] - 1, first = !only && mineOf(0);   // 分份走时：逐个画面轮着分，只做一次的几项归第一份
// 表单里的控件（含用 form="…" 挂上去的）不能和函数同名：表单上的内联处理函数会先找到控件，点「保存」没反应（企业统一登录曾因此存不了）
for (const [form] of src.matchAll(/<form\b[\s\S]*?<\/form>|<[a-z-]+\b[^>]*\bform="[^"]+"[^>]*>/g))
  for (const [tag] of form.matchAll(/<(?:button|input|select|textarea|nt-select|fieldset|output)\b[^>]*>/g))
    for (const [, n] of tag.matchAll(/\b(?:id|name)="([\w$]+)"/g)) if (src.includes(`function ${n}(`)) add('源码', [{ k: '控件与函数同名', el: '#' + n }]);
// 宽窗口与小窗（§18 第 7 条的 1280 与 400）各走一遍
if (first) for (const [w, h] of [[1280, 860], [400, 760]]) {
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
    const n = getComputedStyle(e).fontFamily; if (!/^"?(Niphra|Nuttle Mono)/.test(n)) f[n.slice(0, 30)] ??= e.id || e.className || e.tagName; }
  return Object.entries(f).map(([n, el]) => ({ k: '字体不一致', el: el + ' ' + n })); })()`;
// 应用里不许要横向滚动才看得见的东西（鼠标滚轮滚不动）：设置页的分类曾在最小窗口里藏掉 9 个。代码块、终端、成品里的表格、回答里 6 列以上的表格（列多时宁可滚，不把一句话挤成一竖条）除外
// 两端带箭头的（look/small-parts.css 里 .slide 那一组）看得出还有，不算
const SIDE = `[...document.querySelectorAll('.app *, dialog[open] *')].filter(e => e.clientWidth > 60 && e.scrollWidth > e.clientWidth + 2 && !e.closest('pre,.xterm,textarea,input') && !(e.firstElementChild?.tagName === 'TABLE' && (e.closest('.pc-pv') || e.matches('.bc-tw') && e.querySelectorAll('th').length > 5)) && !audit.arrows(e) && /auto|scroll/.test(getComputedStyle(e).overflowX) && e.checkVisibility()).map(e => ({ k: '要横向滚动', el: (e.id || e.className) + ' ' + e.clientWidth + '/' + e.scrollWidth }))`;
// 数字、日期、价格不许折成两行：接口表的「次数」到五位数曾折成「1234 / 5」
const WRAP = `(() => { const out = [], w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), r = document.createRange();
  while (w.nextNode()) { const n = w.currentNode, t = n.data.trim(), e = n.parentElement;
    if (t.length < 2 || t.length > 18 || !/^[¥$+−-]?\\d[\\d\u2060\u00a0.,:%/−-]*( ?[万亿KM])?$/.test(t) || !e.getClientRects().length || !e.checkVisibility({ contentVisibilityAuto: true }) || e.closest('pre,.xterm')) continue;   // 滚在屏幕外还没画的，宽度按 0 算，量了不作数
    r.selectNodeContents(n); const l = [...r.getClientRects()];
    if (!e.closest('.wx-bubble,.pc-pv') && l.length > 1 && l.at(-1).top - l[0].top > l[0].height / 2) out.push({ k: '数字折行', el: (e.closest('[id]')?.id || '') + ' ' + e.tagName + '.' + e.className }); }
  return out; })()`;
// 标题栏在真实窗口里要给窗口按钮留位置（Windows 在右上角；macOS 是左上角的红黄绿，占到横 74、竖 29）：默认大小与最小窗口、中英文各走一遍，各项不许压在一起（英文项目看板的搜索框曾盖住「来源」）
const BAR = `(() => { const c = [...document.querySelectorAll('.win-bar,.main [data-bar]')].filter(e => e.checkVisibility()).flatMap(b => [...b.querySelectorAll('h1,h2,button,summary,input,nt-select,.num,small')]).filter(e => e.checkVisibility() && e.getClientRects().length && !e.closest('.more-pop') && getComputedStyle(e).opacity !== '0');
  const l = c.filter(e => !c.some(x => x !== e && x.contains(e))).map(e => [e.id || e.textContent.trim().slice(0, 12) || e.className, e.getBoundingClientRect()]).filter(x => x[1].width).sort((a, b) => a[1].left - b[1].left);
  return l.flatMap(([n, r], i) => l[i + 1]?.[1].left < r.right - 1 || (document.documentElement.matches('.mac') ? r.left < 78 && r.top < 30 : r.right > innerWidth - 136) ? [{ k: '标题栏重叠', el: n + ' / ' + (l[i + 1]?.[0] || '窗口按钮') }] : []); })()`;
// 不用两头全圆的胶囊，也不用带底色的小标签（DESIGN §3.2、§5）：按钮、页签、状态、计数都不套。开关、头像、图片上的字、成品正文里的表格卡片除外
// 对话里带底色的块只给你说的、输入框、要你拿主意的（DESIGN §7）；代码、图和文件、派活块、报告卡是内容自己的样子，除外
const FEED = `[...document.querySelectorAll('.bc-feed *')].filter(e => { const c = getComputedStyle(e).backgroundColor;
  return e.offsetWidth > 160 && e.offsetHeight > 24 && !/, 0\\)$|rgb\\(255, 255, 255\\)/.test(c) && e.checkVisibility() && !e.closest('.bc-u,.group-me,.as-ask,pre,code,.bc-file,.bc-cv,.cj,.rp-card,.plan,.as-pcs,button,table'); })
  .map(e => ({ k: '对话里多出来的底色', el: (e.closest('[id]')?.id || '') + ' ' + e.tagName + '.' + e.className }))`;
const PILL = `[...document.querySelectorAll('.main *, dialog[open] *')].filter(e => { const s = getComputedStyle(e), h = e.offsetHeight, w = e.offsetWidth;
  if (h < 12 || h > 44 || w < h + 7 || !e.checkVisibility() || e.closest('.track,svg,canvas,.lk-cv,.lk-pv,.av,.driver-popover,.bc-a,.bc-cv,.pc-pv')) return false;
  const see = c => !/, 0\\)$/.test(c), bg = see(s.backgroundColor), line = parseFloat(s.borderTopWidth) > 0 && see(s.borderTopColor);
  return (bg || line) && (parseFloat(s.borderTopLeftRadius) >= h / 2 - 1 || bg && h <= 26 && w < 160 && e.children.length < 3 && e.textContent.trim() && !/^(BUTTON|KBD|INPUT|CODE|MARK)$/.test(e.tagName)); })
  .map(e => ({ k: '胶囊或底色标签', el: (e.closest('[id]')?.id || '') + ' ' + e.tagName + '.' + e.className + ' ' + e.textContent.trim().slice(0, 8) }))`;
for (const lang of ['zh', 'en']) {
  for (const [w, h] of [[1240, 880], [940, 620]]) {
    const pages = await load(w, h, lang), at = t => `${t}@${w} ${lang}`;
    if (!pages) { add(`${w} ${lang}`, [{ k: '页面没打开', el: lang }]); continue; }
    if (!only) for (const t of pages.filter((_, i) => mineOf(i))) { await ev(`tab('${t}')`); await sleep(500); for (const c of [BAR, FONT, SIDE, WRAP, PILL, FEED]) add(at(t), await ev(c)); }
    if ((lang === 'zh') !== (w === 1240)) continue;   // 里层画面与弹窗看两头：默认大小的中文、最小窗口的英文
    if (!only) for (const t of pages.filter((_, i) => mineOf(i))) add(at(t), await ev(`(async () => { tab('${t}'); await audit.calm(); return [...audit.look()${lang === 'zh' && !DENSE.has(t) ? `, ...${FEW(t)}` : ''}]; })()`));
    const keys = await ev('({ VIEWS: Object.keys(audit.VIEWS), OPEN: Object.keys(audit.OPEN) })');
    for (const kind of ['VIEWS', 'OPEN']) for (const [i, key] of keys[kind].entries()) {
      if (only ? !picked?.includes(key) : !mineOf(i)) continue;
      const r = await visit(kind, key, `[...audit.look(), ...${BAR}, ...${SIDE}, ...${WRAP}, ...${PILL}, ...${FEED}${lang === 'zh' && !DENSE.has(key) ? `, ...${FEW(key)}` : ''}]`);
      if (r?.why) unseen[key] = r.why; else add(at(key), r?.list || [{ k: '打不开', el: key + ' ' + (r?.bad || '脚本出错') }]);
    }
    // 新加的弹窗没写怎么打开，就等于没检查
    if (lang === 'zh') { Object.assign(unseen, await ev('audit.SKIP')); add('源码', await ev(`[...document.querySelectorAll('dialog[id]')].filter(d => !audit.OPEN[d.id] && !audit.SKIP[d.id]).map(d => ({ k: '弹窗不在名单里', el: d.id + '：在 server/ui-look.js 的 OPEN 里写明怎么打开' }))`)); }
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
if (Object.keys(unseen).length) console.error('没检查：' + Object.entries(unseen).map(([k, w]) => `${k}（${w}）`).join('、'));
process.exitCode = Object.keys(all).length ? 1 : 0;
await end();
