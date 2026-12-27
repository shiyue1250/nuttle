// 来源名：插件资源用市场目录里的平台名（如「X」「抖音」）
// 轮询每 3 秒重画一遍；内容没变就不碰 DOM —— 悬停、动画、选中的文字不会被打断，也省掉无谓的重排
const calm = matchMedia('(prefers-reduced-motion: reduce)');
// 这三块打开时要藏起同页其它内容。写成 :has(#x:not([hidden]))>:not(#x) 会让浏览器每次界面变动都重算全页（实测一次约 65 ms，全应用都慢），所以由这里打标记
// 最外层容器（html / body / .app / .main / 首页）的状态标记：样式里写 .main:is(.at-pr,原来的条件)，不写 .main:has(原来的条件)。
// 挂在大容器上的 :has() 每条都要扫一遍整棵页面树，任何页面插一个元素就重算 25~67 毫秒（2026-12-22 实测）。:is() 里留着原条件只为保持优先级不变
const atHosts = [document.documentElement, document.body, document.querySelector('.app'), document.querySelector('.main'), document.getElementById('page-ov')];
const atPages = [...document.querySelectorAll('.page')], atDlgs = document.getElementsByTagName('dialog');
// 各页自己身上的状态（只管当前页），同样用标记代替 #page-xx:has(…)
const atIn = {
  ep: { 'at-viewEp': '#viewEp:not([hidden])' },
  kb: { 'at-kbReview': '#kbReview:not([hidden])', 'at-kbTopics': '#kbTopicsView:not([hidden])', 'at-knAsk': '#knView>.kn-as-hd', 'at-review': '.review-work:not([hidden])' },
  pc: { 'at-pub': '#pubWorkspace:not([hidden])', 'at-pc-read': '.pc-read-wrap' },
  pj: { 'at-meeting': '#meetingDesk:not([hidden])', 'at-week': '#pjWeek:not([hidden])' },
  tm: { 'at-studio': '#tmStudio' },
};
let atNow = new Set();
function atMark() {
  const el = id => document.getElementById(id), up = id => { const e = el(id); return !!e && !e.hidden; }, on = new Set();
  const pg = atPages.find(p => p.classList.contains('act')), k = pg?.id.slice(5), c = n => pg.classList.contains(n);
  if (pg) {
    on.add('at-' + k);
    for (const n in atIn[k]) pg.classList.toggle(n, !!pg.querySelector(atIn[k][n]));
    if (k === 'as' || (k === 'bot' && c('nds-talking'))) on.add('at-talk');
    if (k === 'pc') {
      if (up('pubWorkspace') && pg.contains(el('pubWorkspace'))) on.add('at-pub');
      for (const [n, q] of [['at-pc-heading', '.pc-heading'], ['at-pc-read', '.pc-read-wrap']]) if (pg.querySelector(q)) on.add(n);
    }
    if (k === 'pr') { if (c('has-ffThread')) on.add('at-ffThread'); if (c('has-mediaDesk')) on.add('at-mediaDesk'); if (c('nds-no-records')) on.add('at-norec'); }
    if (k === 'sc') { if (c('has-sendDesk')) on.add('at-sendDesk'); }
  }
  if (up('demoHome')) on.add('at-demo');
  if (document.body.classList.contains('smp-on')) on.add('at-smp');
  for (const d of atDlgs) if (d.open) { on.add('at-dlg'); break; }
  const off = [...atNow].filter(x => !on.has(x)), add = [...on].filter(x => !atNow.has(x));
  atNow = on;
  if (off.length || add.length) for (const h of atHosts) { h.classList.remove(...off); h.classList.add(...add); }
}
new MutationObserver(atMark).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'hidden', 'open'] });
atMark();
for (const id of ['ffThread', 'mediaDesk', 'sendDesk']) { const el = document.getElementById(id), pg = el.closest('.page'); new MutationObserver(() => pg.classList.toggle('has-' + id, !el.hidden && pg.contains(el))).observe(el, { attributes: true, attributeFilter: ['hidden'] }); }
// 动效 token 的值：JS 动画也只用 :root 那一套——时长回毫秒，曲线回原文
const motionV = {}, motion = n => motionV[n] ??= (v => /m?s$/.test(v) ? parseFloat(v) * (v.endsWith('ms') ? 1 : 1000) : v)(getComputedStyle(document.documentElement).getPropertyValue(n).trim());
// 上浮淡入（方案 6.9 术语表）：内容整块换掉时（换来源、换分页、切分析、切分栏、评论换排序）
function fadeIn(el) {
  if (!calm.matches) el.animate([{ opacity: 0, transform: 'translateY(6px)' }, { opacity: 1, transform: 'none' }], { duration: motion('--t-slow'), easing: motion('--ease') });
}
// 数字滚动：从旧值走到新值，等宽数字不抖；同一个 key 第一次只记下不动；减少动效时直接换
const numPrev = new Map();
function rollNum(el, key, to) {
  const from = numPrev.get(key);
  numPrev.set(key, to);
  if (!el || from == null || from === to || calm.matches) return;
  const dur = motion('--t-mid'), t0 = performance.now(), fmt = n => Math.round(n).toLocaleString();
  const step = t => { const p = Math.min(1, (t - t0) / dur); el.textContent = fmt(from + (to - from) * (1 - (1 - p) ** 3)); if (p < 1) requestAnimationFrame(step); };
  el.textContent = fmt(from);
  requestAnimationFrame(step);
}
// 对勾描绘（方案 6.9「成功」）：就地在按钮里画一笔 ✓ 换上结果，轻回弹，2.5 秒后恢复；同一件事不再弹提示条
// 问号说明（DESIGN §16 问号收起）：点 ? 弹出 data-tip，再点或点别处收起；抽屉、弹窗里要挂进那个对话框才盖得住
document.addEventListener('click', e => {
  const b = e.target.closest?.('.qm');
  let p = $('qmPop');
  const was = p?._for;
  if (p) { p.remove(); was?.classList.remove('on'); }
  if (!b || b === was) return;
  e.preventDefault(); e.stopPropagation();
  const tip = (LANG === 'en' && b.dataset.tipEn) || b.dataset.tip;
  if (!tip) return;
  p = Object.assign(document.createElement('div'), { id: 'qmPop', className: 'qm-pop', textContent: tip });
  p._for = b; b.classList.add('on');
  ([...document.querySelectorAll('dialog[open]')].pop() || document.body).append(p);
  const r = b.getBoundingClientRect(), w = Math.min(320, innerWidth - 16);
  p.style.maxWidth = w + 'px';
  p.style.left = Math.max(8, Math.min(r.left, innerWidth - w - 8)) + 'px';
  p.style.top = (r.bottom + 6 + p.offsetHeight > innerHeight ? r.top - 6 - p.offsetHeight : r.bottom + 6) + 'px';
}, true);
// 弹窗、抽屉关掉时，里面在播的视频 / 音频一并停掉（详情里播着视频关掉弹窗也一样）
document.addEventListener('close', e => e.target.querySelectorAll?.('video, audio').forEach(m => m.pause()), true);
function okMark(btn, text) {
  if (!btn || btn._ok) return;
  const orig = btn.innerHTML;
  btn._ok = 1;
  btn.innerHTML = `<svg class="okm" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3.2 3L13 4.5"/></svg>${esc(text)}`;
  setTimeout(() => { if (btn.isConnected) btn.innerHTML = orig; btn._ok = 0; }, 2500);
}
// 内容没变就不重写。上次写下的首尾两个节点都不在了，说明中间被别处直接改写过（innerHTML 的「读取中…」），要重画，不然会一直停在那句上
function putSame(el, html) { return el._h === html && (!html || el._a?.parentNode === el || el._z?.parentNode === el) && !offStuck(el); }
// 点击处理常把按钮设成不可点、改成「处理中…」，等请求回来重画时恢复；没办成时内容没变，重画跳过，就一直点不了。
// 请求回来了还点不了的记在 offBack（见 fetch-scope.js），画它的那一块不算没变，照样重写
const offBack = new Set();
const offStuck = el => !writes && [...offBack].some(x => {
  if (!x.disabled || !x.isConnected) { offBack.delete(x); return false; }
  let p = x.parentElement; while (p && p._h == null && p._src == null) p = p.parentElement;
  return p === el;
});
// 上一次提交报的错说的是旧内容，改了任何一格就收起。先于各处自己的 input 处理：边输边校验的会接着写回去；带「重试」的不动
document.addEventListener('input', e => { for (const p of (e.target.closest('dialog,.main-area') || document).querySelectorAll('[id$=Error],[id$=Err]')) if (p.textContent && !p.firstElementChild) p.textContent = ''; }, true);
function putMark(el, html) { el._h = html; el._a = el.firstChild; el._z = el.lastChild; }
// 收起来的一组：一行写名字、几件、最要紧的一句，点开才列里面的。k 是认它的记号；by 相同的一次只开一组
const lkFold = (k, name, body, { n = '', end = '', by = '', open = false, on = '' } = {}) => `<details class="lk-fd" data-k="${esc(k)}"${by ? ` name="${by}"` : ''}${open ? ' open' : ''}${on ? ` ontoggle="${on}"` : ''}><summary><b translate="no">${name}</b><span class="num">${n}</span>${end}</summary>${body}</details>`;
const lkOpen = d => { if (d) { d.open = d._by = true; requestAnimationFrame(() => d.scrollIntoView({ block: 'nearest' })); } };
// 人点开 / 收起过的折叠块，后台重画后照旧：有记号的按记号认；没有的先按标题整句认，再按去掉数字的标题认，同名的几块数目没变才按次序对上
function foldKeep(old, now) {
  const key = (d, loose) => d.dataset.k ? 'k:' + d.dataset.k : d.className + (d.querySelector(':scope>summary')?.textContent || '').replace(loose ? /[\d\s.,]+/g : /\s+/g, '');
  for (const o of old) if (o._by) for (const loose of [false, true]) {
    const k = key(o, loose), a = old.filter(d => key(d, loose) === k), b = now.filter(d => key(d, loose) === k);
    if (a.length === b.length) { const d = b[a.indexOf(o)]; d.open = o.open; d._by = true; break; }
  }
}
function put(el, html) {
  if (putSame(el, html)) return;
  // 后台刷新时正开着的菜单（⋯、筛选）换到新画的同一个上接着开；人点出来的重画不管，菜单照常收起
  const M = ':is(.more-pop,.fl-menu,.flt-pop)', quiet = window.event?.type !== 'click', open = quiet && el.querySelector('details[open]>' + M)?.innerHTML;
  const which = quiet ? 'details' : 'details[data-k]', folds = [...el.querySelectorAll(which)];   // 有记号的，人点出来的重画也照旧开着
  el.innerHTML = html; putMark(el, html);
  if (folds.some(d => d._by)) foldKeep(folds, [...el.querySelectorAll(which)]);
  const pop = open && [...el.querySelectorAll('details>' + M)].find(p => p.innerHTML === open);
  if (pop) { const d = pop.parentNode; d._entered = true; pop.style.animation = 'none'; d.open = true; menuPlace(d); }
}
// 横着排不下的一排（小组成员、页签）：滚轮、按住拖都能左右滑；没显示完的那头自己出箭头（::scroll-button，见 look/small-parts.css 的 .slide）
function slideBy(e, el) {
  if (e.ctrlKey || Math.abs(e.deltaX) > Math.abs(e.deltaY) || el.scrollWidth <= el.clientWidth + 1) return;
  e.preventDefault(); el.scrollBy({ left: e.deltaMode ? e.deltaY * 30 : e.deltaY, behavior: 'instant' });
}
function slideDrag(e, el) {
  if (e.pointerType !== 'mouse' || e.button || el.scrollWidth <= el.clientWidth + 1) return;
  const x = e.clientX, s = el.scrollLeft;
  winGrab = null;   // 这次按住归左右滑，不移动窗口
  el.onpointermove = m => {
    if (!m.buttons) { el.onpointermove = null; return; }
    if (!el.hasPointerCapture(m.pointerId) && Math.abs(m.clientX - x) < 5) return;   // 手抖一下仍算点
    el.setPointerCapture(m.pointerId); el.scrollTo({ left: s - (m.clientX - x), behavior: 'instant' });
  };
}
// 没有 ::scroll-button 的浏览器（macOS 的系统 WebKit），箭头是这一排自己的 ::before / ::after：点在露着的箭头上，往那边滚一屏
if (!CSS.supports('selector(::scroll-button(*))')) addEventListener('click', e => {
  const el = e.target, b = el.getBoundingClientRect?.(), left = b && e.clientX < b.left + 28;
  if (!left && !(e.clientX > b?.right - 28)) return;
  const s = getComputedStyle(el, left ? '::before' : '::after');
  if (s.positionAnchor !== '--slide' || s.visibility !== 'visible') return;
  e.preventDefault(); e.stopPropagation();
  el.scrollBy({ left: el.clientWidth * (left ? -.85 : .85), behavior: 'smooth' });
}, true);
// 输入框上沿的拖动条：往上拖把输入框拉高（会话页和 Bot 页共用一个高度，记在本机）；双击回到随内容自动长高
function inGrip(e) {
  const root = document.documentElement.style, set = h => { if (h) root.setProperty('--in-h', h + 'px'); else root.removeProperty('--in-h'); try { h ? localStorage.setItem('inH', h) : localStorage.removeItem('inH'); } catch {} };
  if (!e) return set(0);
  const g = e.currentTarget, tx = g.parentNode.querySelector('textarea'), y0 = e.clientY, h0 = tx.offsetHeight;
  winGrab = null;
  g.setPointerCapture(e.pointerId); g.classList.add('on');
  g.onpointermove = m => set(Math.round(Math.min(innerHeight * 0.6, Math.max(30, h0 + y0 - m.clientY))));
  g.onpointerup = g.onpointercancel = () => { g.onpointermove = null; g.classList.remove('on'); };
}
try { const h = +localStorage.getItem('inH'); if (h) document.documentElement.style.setProperty('--in-h', h + 'px'); } catch {}
// 同 put，但里面那个输入框（id）原样留着不重建：只换它周围的东西、沿途外壳只对齐属性。
// 整块重写会把正在用的输入框换成新的，输入法打到一半的拼音就断了（会话页每 2.5 秒刷一次、Bot 干活时每来一步刷一次）
// stay：这一层里还要原地留着的一个兄弟（对话区的选择器）。留着时返回新画出来、没放进页面的那一个，由调用方把差别补到留着的那个上
function putKeep(el, html, id, stay) {
  if (putSame(el, html)) return;
  const live = el.querySelector('#' + id), t = document.createElement('template'), folds = [...el.querySelectorAll('details[data-k]')];
  const done = () => { putMark(el, html); if (folds.some(d => d._by)) foldKeep(folds, [...el.querySelectorAll('details[data-k]')]); };
  t.innerHTML = html;
  const next = live && t.content.querySelector('#' + id), chain = [];
  for (let a = live, b = next; a && b && a !== el; a = a.parentNode, b = b.parentNode) { if (a.tagName !== b.tagName) break; chain.push([a, b]); }
  const top = chain[chain.length - 1];
  if (!top || top[0].parentNode !== el || top[1].parentNode !== t.content) { el.innerHTML = html; done(); return; }   // 结构对不上：照旧整块换
  let kept = null;
  for (const [a, b] of chain) {
    for (const x of [...a.attributes]) if (!b.hasAttribute(x.name)) a.removeAttribute(x.name);
    for (const x of b.attributes) if (a.getAttribute(x.name) !== x.value) a.setAttribute(x.name, x.value);
    const kids = [...b.parentNode.childNodes], i = kids.indexOf(b);
    const so = stay && [...a.parentNode.children].find(x => x !== a && x.matches(stay)), j = so ? kids.findIndex(x => x.nodeType === 1 && x !== b && x.matches(stay)) : -1;
    if (so && j >= 0 && j < i && (so.compareDocumentPosition(a) & 4)) {
      while (so.previousSibling) so.previousSibling.remove();
      while (so.nextSibling !== a) so.nextSibling.remove();
      while (a.nextSibling) a.nextSibling.remove();
      so.before(...kids.slice(0, j)); a.before(...kids.slice(j + 1, i)); a.after(...kids.slice(i + 1));
      kept = kids[j]; continue;
    }
    while (a.previousSibling) a.previousSibling.remove();
    while (a.nextSibling) a.nextSibling.remove();
    a.before(...kids.slice(0, i)); a.after(...kids.slice(i + 1));
  }
  done();
  return kept;
}
