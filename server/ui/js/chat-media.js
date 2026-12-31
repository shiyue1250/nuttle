// ── 对话里的图片和视频 ──
// 回复里指到本机的图和视频不夹在表格和句子里：一组排成一排卡，同一高度，点开看大的、左右切换。
// 表格一行一张：字短的并排，字长的左图右文。一条视频带着封面图时，封面就是它的画面
const BC_MEDIA = { video: /\.(mp4|webm|mov|m4v)$/i, audio: /\.(mp3|wav|m4a|ogg|flac)$/i };
const BC_PIC = /!?\[([^\]\n]*)\]\(((?:file:\/\/|[A-Za-z]:[\\/]|\/)[^)\n]*\.(?:png|jpe?g|gif|webp|bmp|avif|mp4|webm|mov|m4v))\)/gi;
const bcPath = u => { const p = u.replace(/^file:\/\/(?:\/(?=[A-Za-z]:))?/, ''); try { return decodeURIComponent(p); } catch { return p; } };
const bcMediaUrl = p => '/api/agent/media?p=' + encodeURIComponent(p);
// 链接文字当标题：去掉「▶」「查看 / 点击播放」这些动作；只剩「视频 / 封面 / 预览」就当没写
const bcCap = t => {
  const s = t.replace(/[*`▶►]/g, '').trim().replace(/^(?:(?:点击|点此|直接|单独)*(?:查看|观看|打开)|(?:点击|点此|直接)+播放|播放(?=\s*[·:：|])|(?:watch|view|play|open|see)\b)[\s·:：|]*/i, '');
  return /^(?:新版?|旧版?|最新|完整)?(?:播放|预览|视频|图|图片|大图|原图|截图|封面图?|成片|原片|画面|文件|video|image|cover|poster|preview|clip|file)?$/i.test(s) ? '' : s;
};
// 从一段字里拿出图和视频。words：句子里提到的，链接文字留在原处
function bcTake(s, words) {
  const m = [], t = s.replace(BC_PIC, (_, n, u) => {
    const p = bcPath(u), c = bcCap(n);
    m.push({ p, v: BC_MEDIA.video.test(p), t: c, cover: /封面|cover|poster/i.test(n + p.split(/[\\/]/).pop()) });
    return words && c || '\x02';
  }).replace(/[，,、\s]*(?:例如|比如|参见|见|如)?\s*\x02/g, '').replace(/\*\*\s*\*\*/g, '').replace(/[（(][\s·｜|、,，/]*[）)]/g, '').replace(/[\s·｜|、,，/]+$/, '');
  return [m, t];
}
// 封面跟着它前面（或后面）那条视频；同一个文件只摆一次
const bcPair = m => m.reduce((a, x) => {
  const b = a.at(-1);
  if (x.cover && !x.v && b?.v && !b.poster) b.poster = x.p;
  else if (x.v && b?.cover && !b.v) a[a.length - 1] = { ...x, poster: b.p };
  else if (!a.some(y => y.p === x.p || y.poster === x.p)) a.push(x);
  return a;
}, []);
// 一格里的字：加粗、行内代码、换行；「成品」那一列的 #编号点了打开
const bcCell = (s, col = '') => mdInl(esc(s)).replace(/&lt;br\s*\/?&gt;/gi, '<br>').replace(/^#(\d{1,6})$/, (x, id) => /成品|作品|piece|output/i.test(col) ? `<a onclick="pcGo(${id})">${x}</a>` : x);
const bcRows = lines => lines.filter(l => !/^\s*\|?(\s*:?-{2,}:?\s*\|)+\s*:?-*:?\s*\|?\s*$/.test(l)).map(l => l.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map(c => c.trim().replace(/\\\|/g, '|')));
const bcAr = new Map();   // 地址 → 宽高比：重画时先占好宽度
// tile：「图片与文件」里的小格，比例固定，视频滚到眼前才读
function bcFace(x, label, tile) {
  const u = x.u || bcMediaUrl(x.p), n = x.t || x.p.split(/[\\/]/).pop(), ar = !tile && bcAr.get(u);
  return `<button type="button" class="bc-cv" data-u="${esc(u)}" title="${esc(n)}"${ar ? ` style="--ar:${ar}"` : ''} onclick="bcSee(this)">${x.v
    ? `<video ${tile ? 'data-' : ''}src="${esc(u)}#t=0.5"${x.poster ? ` poster="${esc(bcMediaUrl(x.poster))}"` : ''} muted playsinline preload="metadata" onloadedmetadata="bcFit(this)" onerror="bcOff(this)"></video><i class="bc-pl">${ndsIcon('tri')}</i><i class="bc-du"></i>`
    : `<img src="${esc(u)}" alt="${esc(n)}" loading="lazy" onload="bcFit(this)" onerror="bcOff(this)">`}${label ? `<i class="bc-lb">${esc(label)}</i>` : ''}</button>`;
}
function bcFit(el) {
  const b = el.closest('.bc-cv'), w = el.videoWidth || el.naturalWidth, h = el.videoHeight || el.naturalHeight, s = Math.round(el.duration || 0), d = b?.querySelector('.bc-du');
  if (b && h) { const ar = +(w / h).toFixed(4); bcAr.set(b.dataset.u, ar); b.style.setProperty('--ar', ar); }
  if (d && s) d.textContent = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}
// 没画出来：文件还在（这台电脑解不了的视频）就给名字，点了用默认程序放；不在了写明
async function bcOff(el) {
  const b = el.closest('.bc-cv') || el, u = b.dataset.u || el.getAttribute('src'), p = bcPath(u.split('?p=')[1] || ''), t = b.dataset.t || b.title, r = await fetch(u, { method: 'HEAD' }).catch(() => 0);
  b.outerHTML = r?.ok ? bcFile(p, esc(t)) : `<span class="bc-gone" title="${esc(p)}"><span>${esc(t)}</span><small>${L(['文件已不在', 'File is gone'])}</small></span>`;
}
// 回复里指到的别的本机文件：点了用默认程序打开（网页进浏览器）。存回复时已补成完整路径，还是相对的就是没找到，只写名字
const bcAbs = p => /^(?:[A-Za-z]:[\\/]|\/(?:Users|home|Volumes|private|tmp|var|opt|mnt)\/)/.test(p);
const bcFile = (p, t) => bcAbs(p) ? `<button type="button" class="bc-file" data-p="${esc(p)}" title="${esc(p)}" onclick="postT('/api/agent/file',{p:this.dataset.p})">${ndsIcon('doc')}<span>${t}</span></button>` : t;
function bcSee(b) {
  const box = b.closest('.cf-list'), all = [...(box || b.closest('.bc-a') || b.parentNode).querySelectorAll('.bc-cv')].filter(x => !x.closest('[data-ev][hidden]'));
  picOpen(all.map(x => x.dataset.u), all.indexOf(b), box && all.map(x => x.title), box && (i => cfGo(all[i])));
}
// 一组卡。items：{ t 标题, s 小字, kv [[列名, 字]], m 图和视频 }
const bcShelf = (items, rows) => `<div class="${rows ? 'bc-rows' : 'bc-shelf'}${items.length > 1 ? ' many' : ''}">${items.map(it => `<figure class="bc-it"><div class="bc-cvs">${it.m.map(x => bcFace(x, it.m.length > 1 && (x.col || x.t))).join('')}</div>${it.t || it.s || it.kv?.length ? `<figcaption>${it.t ? `<b>${bcCell(it.t.replace(/\*\*/g, ''))}</b>` : ''}${rows ? it.kv.map(([k, v]) => `<p>${it.kv.length > 1 ? `<small>${esc(k)}</small>` : ''}${bcCell(v, k)}</p>`).join('') : it.s ? `<small>${it.s}</small>` : ''}</figcaption>` : ''}</figure>`).join('')}</div>`;
// 带图和视频的表格：第一格有字的当标题（编号、时长不算），其余的跟在下面
function bcCards([head, ...body]) {
  const names = body.flatMap(r => bcTake(r.join('|'))[0].map(x => x.t)), same = body.length > 1 && new Set(names).size === 1;   // 每行都写同一句「对比视频」：不当标题
  const items = body.map(r => {
    const m = [], kv = [];
    head.forEach((h, i) => { const [x, t] = bcTake(r[i] || ''), n = !same && x.map(y => y.t).filter(t => t && !(i && /\.\w{2,4}$/.test(t))).join(' · '); m.push(...x.map(y => ({ ...y, col: h }))); if (t || n) kv.push([h, [n, t].filter(Boolean).join(' ')]); });
    const plain = s => s.replace(/\*\*|`/g, ''), k = kv.findIndex(([, v]) => !/^(?:#?\d+[.、]?|[\d.,:：]+\s*(?:秒|分钟?|小时|s|sec|min|MB|KB|GB|px|%|万)?)$/i.test(plain(v))), t = kv.splice(Math.max(0, k), 1)[0]?.[1] || '';
    return { t, kv, m: bcPair(m), n: Math.max(plain(t).length, plain(kv.map(x => x[1]).join(' · ')).length), s: kv.map(([h, v]) => bcCell(v, h)).join(' · ') };
  });
  return bcShelf(items, items.some(x => x.n > 34 || !x.m.length));
}
// 把一段回复里的图和视频换成占位行（\x01 序号），卡放进 out；其余的字原样留给正文去画
function bcLay(s, out) {
  if (s.search(BC_PIC) < 0) return s;
  const L = s.split('\n'), R = [], T = /^\s*\|.*\|\s*$/, LI = /^\s*(?:[-*]|\d+\.)\s+/;
  const fen = mdFence();
  let open = null, end = 0, brief = false;   // open：上一组卡还能不能接着放（中间只隔空行）；brief：这一段列表里带图的都是短短一句
  const add = items => { if (open) open.push(...items); else { out.push(open = [...items]); R.push('\x01' + (out.length - 1)); } };
  const text = l => { R.push(l); if (l.trim()) open = null; };
  for (let i = 0; i < L.length; i++) {
    const l = L[i];
    if (fen(l)) { text(l); continue; }
    if (T.test(l)) {
      let j = i; while (j < L.length && T.test(L[j])) j++;
      const b = L.slice(i, j); i = j - 1;
      if (b.join('\n').search(BC_PIC) < 0) b.forEach(text); else { out.push(bcCards(bcRows(b))); R.push('\x01' + (out.length - 1)); open = null; }
      continue;
    }
    if (l.search(BC_PIC) < 0) { text(l); continue; }
    const cut = x => { const li = x.match(LI)?.[0] || '', [m, t] = bcTake(x.slice(li.length)), rest = t.replace(/^[\s·｜|、,，/]+/, ''); return { li, m, rest, cap: rest.replace(/\*\*/g, '').replace(/[：:\s—-]+$/, '') }; };
    const { li, m, rest, cap } = cut(l), only = bcPair(m);
    if (li && i >= end) {
      for (end = i + 1; end < L.length && (LI.test(L[end]) || !L[end].trim() || /^\s{2,}\S/.test(L[end]));) end++;
      brief = L.slice(i, end).filter(x => x.search(BC_PIC) >= 0).map(cut).every(x => x.li && x.cap.length <= 34 && !/\]\(/.test(x.cap));
    }
    if (!cap.replace(/\[[^\]]*\]\([^)]*\)/g, '').replace(/[\s·｜|、,，/*]+/g, '')) { add(only.map(x => ({ t: x.t, m: [x] }))); if (rest) text(rest); }   // 这一行只有链接
    else if (li && brief) add([{ t: cap, m: only }]);   // 列表里短短一句带着图：这句就是标题
    else { text(li + bcTake(l.slice(li.length), true)[1]); add(only.map(x => ({ t: only.length > 1 ? x.t : '', m: [x] }))); }   // 句子照旧，图排在下面
  }
  return R.join('\n');
}
