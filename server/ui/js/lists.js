// 分页控件画到 #<key>Pager。两种模式：
//   ep —— 客户端切片（数据来自 /api/state.endpoints，几十条，一次全拿）
//   pr —— 服务端分页（list 已是当前页，总数看 prTotal）
function pageBar(key, total, p, pages, label) {
  if(key==='pr')$('prPager').dataset.range=total?`${(p-1)*PAGE+1}–${Math.min(total,p*PAGE)} / ${total}`:'';
  put($(key + 'Pager'), pagerHtml({ total, page: p, label, go: `goPage('${key}',__P__)`, size: `pageSize(+this.value)` }));
}
// 分页栏（v19 §5.11，各页共用）：左 = 总数与本页范围；右 = 每页条数下拉 + 上一页 / 页码 / 下一页。go / size 是点页码、换每页条数时执行的语句
function pagerHtml({ total, page, size = '', go, label, per = PAGE, sizes = [25, 50, 100], unit = zu('条') }) {
  const pages = Math.max(1, Math.ceil(total / per)), cur = Math.min(Math.max(1, page), pages), a = total ? (cur - 1) * per + 1 : 0, b = Math.min(total, cur * per);
  const left = `<span class="pg-l num">${label || L([`共 ${total.toLocaleString()} 条`, `${total.toLocaleString()} items`])}${total > per ? L([` · 第 ${a.toLocaleString()}–${b.toLocaleString()} ${unit}`, ` · ${a.toLocaleString()}–${b.toLocaleString()}`]) : ''}</span>`;
  if (!total) return '';
  let ns = [];
  if (pages <= 6) ns = Array.from({ length: pages }, (_, i) => i + 1);
  else { ns = [1]; if (cur > 3) ns.push(0); for (let i = Math.max(2, cur - 1); i <= Math.min(pages - 1, cur + 1); i++) ns.push(i); if (cur < pages - 2) ns.push(0); ns.push(pages); }
  const btn = (n, t, dis, cls = '') => `<button type="button" class="pg-btn${cls}" ${dis ? 'disabled' : `onclick="${go.replace('__P__', n)}"`}${/\bact\b/.test(cls) ? ' aria-current="page"' : ''}>${t}</button>`;
  return left + `<span class="pg-r">${size && total > Math.min(...sizes) ? `<nt-select class="pg-size" aria-label="${L(['每页条数', 'Page size'])}" onchange="${size}">${sizes.map(n => `<option value="${n}"${n === per ? ' selected' : ''}>${L([`${n} ${unit}/页`, `${n} / page`])}</option>`).join('')}</nt-select>` : ''}`
    + (pages > 1 ? `<span class="pg-nums">${btn(cur - 1, '‹', cur <= 1)}${ns.map(n => n ? btn(n, n, false, n === cur ? ' act num' : ' num') : '<span class="pg-dots">…</span>').join('')}${btn(cur + 1, '›', cur >= pages)}</span>` : '') + '</span>';
}
function pageSize(n) { PAGE = n; try { localStorage.setItem('pageSize', n); } catch { } pageEp = pagePr = 1; view === 'ep' ? render() : loadPr(); }
// 数据表右边还有列没露出来时右缘渐隐（滚到头就去掉）
const prFade = () => { const w = $('viewPr'); w.classList.toggle('fade-r', w.scrollWidth - w.clientWidth - w.scrollLeft > 4); };
$('viewPr').addEventListener('scroll', prFade, { passive: true });
addEventListener('resize', () => { if (view === 'pr') prFade(); });
function pager(list, key) {
  if (key === 'pr') {
    const pages = Math.max(1, Math.ceil(prTotal / PAGE));
    pagePr = Math.min(pagePr, pages);
    // 「全部」还是「筛选后」直接写出来（有了搜索后「共 N 条」分不清是哪个范围）
    const narrowed = prOk && (prOk.kw || prOk.filters.length || prOk.fav);   // 按屏幕上这批结果的条件说，不按输入框
    const count = prTotal.toLocaleString();
    pageBar('pr', prTotal, pagePr, pages, narrowed ? L([`筛选后 ${count} 条`, `Filtered: ${count}`]) : L([`全部 ${count} 条`, `Total: ${count}`]));
    requestAnimationFrame(prFade);
    return list;                       // 服务端已经切好了
  }
  const pages = Math.max(1, Math.ceil(list.length / PAGE));
  pageEp = Math.min(pageEp, pages);
  pageBar('ep', list.length, pageEp, pages);
  return list.slice((pageEp - 1) * PAGE, pageEp * PAGE);
}
function goPage(key, p) {
  if (key === 'ep') { pageEp = p; render(); }
  else { pagePr = p; loadPr().then(() => { $('viewPr').scrollTop = 0; }); }         // 服务端分页：换页要重新取数
  $('page-' + key).scrollIntoView({ block: 'start', behavior: 'smooth' });
}
function sortBy(c) {
  order = c;
  document.querySelectorAll('th.sort').forEach(t =>
    t.classList.toggle('on', t.dataset.c === c));
  if (view === 'pr') loadPr();
}

// 转义后再标高亮，关键词本身也是先转义再进正则
// 先在原文里找、再分段转义：以前在转义后的文本上替换，搜 amp / lt 会把 &amp; 拆开，页面显示出乱码
// q 可以是一组词（微信对话里标关注的关键词）
function hl(text, q) {
  const s = (text ?? '').toString(), qs = [].concat(q || []).filter(Boolean);
  if (!qs.length) return esc(s);
  const re = new RegExp(qs.map(x => x.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|'), 'gi');
  let out = '', i = 0;
  for (const m of s.matchAll(re)) {
    out += esc(s.slice(i, m.index)) + `<mark>${esc(m[0])}</mark>`;
    i = m.index + m[0].length;
  }
  return out + esc(s.slice(i));
}
// 长文本（转义、标过高亮的 HTML）切成小块，屏幕外的块不排版：整段放进一个 pre 或文本框，50 万字打开要卡一秒多，1 MB 的响应卡十几秒。
// 每块 40 行；一行超过 8000 字的再切开，不切断标签和转义符
function longText(html) {
  const out = []; let b = [], n = 0;
  const flush = () => { if (b.length) out.push(b.join('\n') + (b.at(-1) ? '' : '\n')); b = []; n = 0; };
  for (const l of html.split('\n')) {
    if (l.length > 8000) { flush(); out.push(...l.match(/(?:<[^>]*>|&#?\w+;|[^]){1,4000}/g)); continue; }
    b.push(l);
    if (b.length >= 40 || (n += l.length) > 8000) flush();
  }
  flush();
  return out.map(x => `<div class="tx-b">${x}</div>`).join('');
}
// 八千字以上的正文：屏幕外的段落先不排版，打开时不卡；要按位置跳转的地方先加 tx-full 整篇排一次，落点才准。
// 只标最里层的纯文字段落：标在外层或带图的段落上，里面的外边距就不再和外面合并，版面会变高
function longBlocks(root) {
  root.classList.remove('tx-full');
  if (root.textContent.length < 8000) return;
  (function mark(e) { for (const c of e.children) c.querySelector('p,section,div,h1,h2,h3,h4,h5,h6,ul,ol,li,blockquote,pre,figure,table,hr') ? mark(c) : c.textContent && !c.querySelector('img') && c.classList.add('tx-s'); })(root);
}
// 滚到长文本里的一处：沿途的块先按估计高度占位，目标那块排好后位置会变，下一帧再对一次
const longSeek = e => { e.scrollIntoView({ block: 'center' }); requestAnimationFrame(() => e.scrollIntoView({ block: 'center' })); };
// 和 F12 网络面板的搜索一样：在所有响应正文里找，结果按接口聚合
// 从最新的往回搜，每次要一段（约 0.2 秒），搜到就先列出来，搜的时候输入框一直标进行中；至少 2 个字、停 400 ms 才搜；
// 换了词就不再往下要，回来的旧结果丢掉
let searchSeq = 0;
function searchContent() {
  clearTimeout(searchT);
  const kw = $('kw').value.trim().toLowerCase(), my = ++searchSeq;
  if (view !== 'ep' || kw.length < 2) { hits = {}; hitsKw = ''; $('kw').removeAttribute('aria-busy'); return; }
  searchT = setTimeout(async () => {
    const found = {}, show = () => view === 'ep' && render();
    $('kw').setAttribute('aria-busy', 'true');
    show();
    try {
      for (let next = ''; next != null;) {
        const r = await fetch(`/api/search?q=${encodeURIComponent(kw)}&before=${next}`).then(x => x.json());
        if (my !== searchSeq) return;
        if (r.error) throw Error(r.error);
        r.items.forEach(e => { const h = found[e.host + e.path]; if (h) h.hits += e.hits; else found[e.host + e.path] = e; });
        hits = found; hitsKw = kw; next = r.next;
        if (r.items.length && next != null) show();
      }
    } catch (e) { if (my !== searchSeq) return; toast(L(['搜索未完成：', 'Search failed: ']) + e.message); }
    $('kw').removeAttribute('aria-busy');
    show();
  }, 400);
}

