// ── 会话里的图片与文件：右边一栏，按类型分开、按天排，点开看大图，能回到当时那条消息。项目会话与 Bot 同一套 ──
// 整个会话取一次（最长的约 0.5 MB、0.1 秒），之后的新消息从对话区已有的记录里接上；「查找会话内容」搜的也是这一份
let cf = {};
function cfOf(k) {
  const key = [k, k === 'as' ? ses.sid : '', teamPageGeneration].join();
  if (cf.key !== key || cf.smp !== smp) cf = { k, key, smp, id: k === 'as' ? ses.sid : '', all: null, err: '', busy: null, tab: '', q: '' };
  return cf;
}
function cfLoad(c) {
  return c.all ? Promise.resolve(c.all) : c.busy ||= req(c.k === 'as' ? `/api/agent/session?id=${c.id}&limit=4000` : '/api/bot/chat?limit=20000')
    .then(r => { c.all = (c.k === 'as' ? r.events : r.items).filter(e => e.kind !== 'delta'); c.err = ''; }, e => { c.err = e.message; })
    .then(() => { c.busy = null; return c.all; });
}
const cfLive = c => (c.k === 'as' ? ses.hist?.events : bc?.items) || [];
// 接上新消息；中间隔得太久、接不上了就重取
function cfFresh(c) {
  const live = cfLive(c), last = c.all?.at(-1)?.id || 0;
  if (c.k === 'bc' && bc && !live.length) c.all = [];   // 记录删光了
  if (c.all && live[0]?.id > last + 1) c.all = null;
  if (c.all) c.all.push(...live.filter(e => e.id > last && e.kind !== 'delta'));
  return c.all;
}
// 一条记录 → { me 是不是你说的, text, pics 你发的图 }；步骤、待办不算
function cfRow(c, e) {
  if (c.k === 'as') {
    if (e.kind !== 'text' && e.kind !== 'me') return null;
    const me = e.kind === 'me', pics = [], crew = me && asCrewMsg(e);
    if (crew?.h) return { me: false, text: [crew.h.replace(/<[^>]+>/g, ''), ...crew.list].join('\n'), pics };
    return { me: me && !crew, text: String(crew ? crew.text : e.text || '').replace(/^\s*\[\[img:(.+)\]\]\s*$/gm, (_, p) => { if (me) pics.push('/api/agent/img?f=' + encodeURIComponent(p.split(/[\\/]/).pop())); return ''; }).trim(), pics };
  }
  if (e.role !== 'user' && e.role !== 'assistant' || e.pending) return null;
  const v = e.msg?.content, l = Array.isArray(v) ? v : [{ type: 'text', text: v || '' }];
  return { me: e.role === 'user', text: l.filter(x => x.type === 'text').map(x => x.text).join('\n'), pics: l.filter(x => x.type === 'image_url').map(x => '/api/bot/file?n=' + encodeURIComponent((x.image_url?.url || '').replace(/^file:/, ''))) };
}
const CF_FILE = /!?\[([^\]\n]*)\]\(((?:file:\/\/|[A-Za-z]:[\\/]|\/)[^)\n]*)\)/g;
// 链接上没写名字时，用同一行的字当标题：表格取第一格有字的，列表取那一句；太长的不用
const cfCap = l => { const t = l.replace(/^\s*(?:[-*>]|\d+[.、)]|#+)\s+/, '').replace(CF_FILE, '').split('|').map(s => s.replace(/\*\*|`/g, '').replace(/^[\s:：—-]+|[\s:：—-]+$/g, '')).find(s => /[\p{L}]/u.test(s)) || ''; return t.length > 40 ? '' : t; };
// 全部记录 → { v 视频, i 图片, a 音频, f 文件 }，新的在前。同一个文件只留一份，时间按最后一次给你的算：
// AI 常把新版存成同一个文件名，按第一次算，新版会沉在旧日子里
function cfItems(all, c) {
  const got = new Map(), base = s => s.split(/[\\/]|\?[fn]=/).pop(), named = x => x?.t && x.t !== base(x.p || '') ? x.t : '';
  // 你发的图存成「时间-编号」的名字，AI 再提到时认回是同一张；后来只写了文件名的，留着之前写的标题
  const add = (p, x) => { const mine = /^\d{10}-[0-9a-f]{12,}\.\w+$/.test(base(p)), key = mine ? base(p) : p, o = got.get(key); got.delete(key); got.set(key, { ...x, t: mine ? L(['你发的图', 'Your image']) : named(x) || named(o) || '', poster: x.poster || o?.poster }); };
  for (const e of all) {
    const r = cfRow(c, e); if (!r) continue;
    for (const u of r.pics) add(u, { g: 'i', u, t: L(['你发的图', 'Your image']), at: e.at, ev: e.id });
    if (r.me) continue;
    const fen = mdFence();
    for (const l of r.text.split('\n')) {
      if (fen(l) || !l.includes('](')) continue;
      const m = bcPair(bcTake(l)[0]), cap = m.length === 1 && !m[0].t ? cfCap(l) : '';
      for (const x of m) add(x.p, { g: x.v ? 'v' : 'i', p: x.p, v: x.v, poster: x.poster, t: x.t || cap, at: e.at, ev: e.id });
      for (const [, t, u] of l.matchAll(CF_FILE)) {
        const p = bcPath(u).replace(/#L?\d.*$|(?::\d+)+$/, '');
        if (!bcAbs(p) || BC_MEDIA.video.test(p) || /\.(png|jpe?g|gif|webp|bmp|avif)$/i.test(p)) continue;
        const n = p.split(/[\\/]/).filter(Boolean).pop() || p, a = BC_MEDIA.audio.test(p);
        add(p, { g: a ? 'a' : 'f', p, n, t: a ? t.replace(/[*`]/g, '').trim() : '', at: e.at, ev: e.id });
      }
    }
  }
  const out = { v: [], i: [], a: [], f: [] };
  for (const x of [...got.values()].reverse()) out[x.g].push(x);
  return out;
}
console.assert((g => g.v.length === 1 && g.v[0].ev === 3 && g.v[0].t === '成片 v2' && g.i.map(x => x.ev).join() === '2,1' && g.i[0].t === '封面' && g.f.length === 1 && g.f[0].n === 'a b.md' && g.a[0].t === '旁白')(cfItems([
  { id: 1, at: 1, kind: 'me', text: '看看\n[[img:D:/x/1.png]]' }, { id: 2, at: 2, kind: 'text', text: '[成片 v2](D:/x/a.mp4)\n- 封面：[查看](D:/x/c.png)\n```\n[x](D:/x/no.png)\n```\n[旁白](D:/x/n.mp3) [文档](D:/x/a%20b.md:12)' }, { id: 3, at: 3, kind: 'text', text: '[播放](D:/x/a.mp4)' }], { k: 'as' })), 'cfItems');
const cfHm = at => new Date(at * 1000).toTimeString().slice(0, 5);
const cfName = x => x.t || x.n || x.p.split(/[\\/]/).pop();
const CF_TABS = [['v', ['视频', 'Videos']], ['i', ['图片', 'Images']], ['a', ['音频', 'Audio']], ['f', ['文件', 'Files']]];
// 这一栏的抬头和内容；没读到就先去读，读完重画
function cfPane(k) {
  const c = cfOf(k), t = L(['图片与文件', 'Media and files']);
  if (!cfFresh(c)) {
    if (!c.err && !c.busy) cfLoad(c).then(() => cfOf(k) === c && cfDraw(k));
    return { t, h: c.err ? dsErr(c.err, `cfOf('${k}').err='';cfDraw('${k}')`) : tmLoadingState() };
  }
  if (c.n !== c.all.length) { c.n = c.all.length; c.g = cfItems(c.all, c); }   // 归类要读完整个会话的字，没有新消息不重算
  const g = c.g, tabs = CF_TABS.filter(([id]) => g[id].length), on = tabs.find(([id]) => id === c.tab)?.[0] || tabs[0]?.[0], list = g[on] || [];
  if (!on) return { t, h: dsNone('doc', L(['暂无图片与文件', 'No media or files yet'])) };
  const go = x => `<button type="button" class="cf-go" onclick="cfGo(this)" title="${L(['回到对话', 'Show in chat'])}"><time>${cfHm(x.at)}</time><span>${L(['回到对话', 'Show in chat'])}</span></button>`;
  const cell = x => on === 'f' ? `<div class="cf-r" data-ev="${x.ev}"><button type="button" class="cf-n" data-p="${esc(x.p)}" title="${esc(x.p)}" onclick="postT('/api/agent/file',{p:this.dataset.p})">${ndsIcon('doc')}<b translate="no">${esc(cfName(x))}</b><small translate="no">${esc(x.p.split(/[\\/]/).at(-2) || '')}</small></button>${go(x)}</div>`
    : on === 'a' ? `<div class="cf-au" data-ev="${x.ev}"><b translate="no">${esc(cfName(x))}</b>${bcAudio(x.p, esc(cfName(x)))}${go(x)}</div>`
    : `<div class="cf-c" data-ev="${x.ev}">${bcFace(x, '', true)}<b translate="no">${esc(cfName(x))}</b>${go(x)}</div>`;
  let day = null, h = '';
  for (const x of list) {
    const d = fuDay0(new Date(x.at * 1000)) / 1000;
    if (d !== day) { h += `${day == null ? '' : '</div></section>'}<section><h4>${fuRel(d)}</h4><div class="${on === 'f' || on === 'a' ? 'cf-l' : 'cf-g'}">`; day = d; }
    h += cell(x);
  }
  return { t, h: `<div class="cf-list"><div class="cf-hd"><div class="seg-pill" role="tablist">${tabs.map(([id, n]) => `<button type="button" role="tab" aria-selected="${id === on}" class="${id === on ? 'act' : ''}" onclick="cfTab('${k}','${id}')">${L(n)}<span class="num">${g[id].length}</span></button>`).join('')}</div>${list.length > 24 ? `<input type="search" placeholder="${L(['按名字找', 'Find by name'])}" aria-label="${L(['按名字找', 'Find by name'])}" oninput="cfOf('${k}').q=this.value;cfFilter(this.closest('.cf-list'))">` : ''}</div>${h}</div></section></div>` };
}
const cfDraw = k => k === 'as' ? view === 'as' && asPane() : view === 'bot' && btTkRender();
function cfTab(k, id) { const c = cfOf(k); c.tab = id; c.q = ''; cfDraw(k); $(k === 'as' ? 'asPane' : 'btTk').querySelector('.as-pb').scrollTop = 0; }
// 画完以后：视频滚到眼前才读（一次读几十条会占满连接），正在找的字填回去
const cfEye = new IntersectionObserver(l => { for (const e of l) if (e.isIntersecting) { e.target.src = e.target.dataset.src; cfEye.unobserve(e.target); } });
function cfAfter(el, k) {
  el.querySelectorAll('video[data-src]:not([src])').forEach(v => cfEye.observe(v));
  const q = el.querySelector('.cf-hd input'), c = cfOf(k);
  if (q && c.q && !q.value) { q.value = c.q; cfFilter(q.closest('.cf-list')); }
}
function cfFilter(box) {
  const w = (box.querySelector('.cf-hd input')?.value || '').trim().toLowerCase();
  for (const x of box.querySelectorAll('[data-ev]')) x.hidden = !!w && !x.textContent.toLowerCase().includes(w);
  for (const s of box.querySelectorAll('section')) s.hidden = !s.querySelector('[data-ev]:not([hidden])');
}
const cfGo = b => { const x = b.closest('[data-ev]'); return chatJump(cf.k, +x.dataset.ev, x.querySelector('.bc-cv')?.dataset.u); };
// 停在某条消息上：对话区没取到那么早就取到那一条为止；那条没单独显示的（干活时的短句）停在它后面最近的一条。
// u：那条里的哪张图、哪条视频；q：那条里的哪几个字（小写）——长消息有几屏高，要停在字上
async function chatJump(k, id, u, q) {
  const as = k === 'as', c = cfOf(k), feed = () => $(as ? 'asFeed' : 'bcFeed');
  if (innerWidth < 1200) as ? ses.pane && asPaneGo() : btSide && btSideSet(null);
  if (!(cfLive(c)[0]?.id <= id) || !as && !bcOlder && id <= (bc.since || 0)) {
    const all = await cfLoad(c); if (cfOf(k) !== c || !all) return c.err && toast(c.err);
    const need = Math.ceil((all.length - all.findIndex(e => e.id >= id) + 60) / 400) * 400;   // 多取一点：接着来新消息时这一条不会从顶上掉出去
    if (as) { ses.lim = Math.max(ses.lim || 400, need); await asLoad(); } else { bcOlder = true; bcLimit = Math.max(bcLimit, need); await bcLoad(true); renderBots(); }
    if (cfOf(k) !== c) return;
  }
  const f = feed(), rows = [...f?.querySelectorAll('[data-message],[data-ev]') || []], at = x => +(x.dataset.message ?? x.dataset.ev), el = rows.find(x => at(x) >= id) || rows.at(-1);
  if (!el) return;
  let to = u && [...el.querySelectorAll('.bc-cv')].find(x => x.dataset.u === u) || el, spot = to;
  if (q) for (let w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT), n; n = w.nextNode();) {
    const i = n.data.toLocaleLowerCase().indexOf(q); if (i < 0) continue;
    spot = document.createRange(); spot.setStart(n, i); spot.setEnd(n, i + q.length); to = n.parentElement.closest('p,li,td,h1,h2,h3,h4,pre,.bc-u') || to; break;
  }
  if (to !== el) for (let d; d = to.closest('details:not([open])');) d.open = true;   // 那几个字收在里面：展开
  f.classList.add('all');   // 屏幕外的高度是估的：先整段排一遍再对齐（同 feedTo）
  const b = spot.getBoundingClientRect(), box = f.getBoundingClientRect();
  f.scrollTop += b.top - box.top - Math.max(24, (box.height - b.height) / 2);
  f._end = false; feedFit(f, 1);
  requestAnimationFrame(() => requestAnimationFrame(() => f.classList.remove('all')));
  to.animate([{ boxShadow: '0 0 0 3px var(--brand)' }, { boxShadow: '0 0 0 3px var(--brand)', offset: .6 }, { boxShadow: '0 0 0 3px transparent' }], { duration: 1800 });
}
