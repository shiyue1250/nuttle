// ── 聚焦模式：窗口窄于 640px 时整页换成这个视图（拖窄窗口也一样）；侧栏按钮让应用把窗口缩过去 ──
const fcMQ = matchMedia('(max-width:640px)');
let fcTop = false;
fcMQ.addEventListener('change', () => {
  if (fcMQ.matches) loadHome(); else if (fcPage) { fcPage = null; $('fcBody')._h = null; }
  // 手动拖过 640px 时换布局：新布局淡入一下（按钮切换时由 focusMode 自己播，不重复）
  if (!fcSwapping) fcEnter();
});
// 换形不硬切：窗口整体淡出 → 透明时一次换好位置大小 → 淡入（应用里做）；这里在淡入的同时让内容轻微放大淡入
let ndsIMEBox=null;
document.addEventListener('compositionstart',e=>{ndsIMEBox=e.target;},true);
// 单行输入框：拼音没选定之前不触发 input，选定后补一次。否则打到一半的拼音也拿去搜，会重画输入框的那几处还会把拼音打断
document.addEventListener('input',e=>{if(e.isComposing&&e.target.tagName==='INPUT')e.stopImmediatePropagation();},true);
document.addEventListener('compositionend',e=>{
  if(ndsIMEBox===e.target)ndsIMEBox=null;
  if(e.target.tagName==='INPUT')e.target.dispatchEvent(new Event('input',{bubbles:true}));
},true);
const ndsTyping=()=>!!ndsIMEBox?.isConnected;
let fcSwapping = false;
async function focusMode(on) {
  if(fcSwapping||ndsTyping())return;
  fcSwapping = true;
  try { await postJ('/api/window', { focus: on, top: on && fcTop }); } catch (e) { toast(e.message); }
  fcSwapping = false;
  if (on) loadHome();
  fcEnter();
}
function fcEnter() {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  document.querySelector('.app').animate([{ opacity: 0, transform: 'scale(.985)' }, { opacity: 1, transform: 'none' }], { duration: motion('--t-mid'), easing: motion('--ease') });
}
// 小窗里点到整页的内容：窗口先变大，不然页面开在看不见的地方
const fcWide = () => { if (fcMQ.matches && !ndsMeeting?.expanding && navigator.userActivation?.isActive) focusMode(false); };
async function focusTop() {
  fcTop = !fcTop;
  try { await postJ('/api/window', { focus: true, top: fcTop }); } catch (e) { fcTop = !fcTop; return toast(e.message); }
  fcTopUI();
}
function fcTopUI() {
  $('fcTopBtn').textContent = fcTop ? L(['取消置顶', 'Unpin']) : L(['置顶（保持在最上层）', 'Keep on top']);
}
// ── 聚焦小页面：工具条（搜索、平台）进入时画一次，轮询只刷新 #fcList，打字不被打断 ──
let fcPage = null, fcDT;
const fcD = { plat: '', kw: '', page: 1, list: [], more: false };
let fcDl = null, fcDlBad = '';
const FC_TITLE = { data: ['刚记下', 'Captured'], dl: ['下载', 'Downloads'] };
function fcOpen(p) {
  if (fcMQ.matches) ndsMiniPanel(true);
  fcPage = p; $('focus').classList.toggle('sub', !!p);
  $('fcBody')._h = null;
  if (!p) return renderFocus();
  const tabs = fcTabs();
  if (!tabs.includes(fcD.plat)) fcD.plat = tabs[0] || '';
  $('fcBody').innerHTML = `<div class="fc-sub"><button type="button" class="nds-icon" onclick="fcOpen(null)" aria-label="${L(['返回', 'Back'])}">${ndsIcon('back')}</button><b>${L(FC_TITLE[p])}</b></div>
    ${p === 'data' ? `<div class="fc-tools"><input id="fcKw" placeholder="${L(['搜索标题或正文', 'Search titles and text'])}" value="${esc(fcD.kw)}" oninput="fcD.kw=this.value;clearTimeout(fcDT);fcDT=setTimeout(() => fcData(), 120)">
      <span class="seg" id="fcChips"></span></div>` : ''}
    <div id="fcList"></div>`;
  pgTo(0, 0);
  if (p === 'data') fcData(); else fcRefresh().then(renderFocus);
  renderFocus();
}
let fcSeq = 0;
async function fcData(more) {
  fcD.page = more ? fcD.page + 1 : 1;
  const my = ++fcSeq;
  const [p, kind] = fcD.plat.split('|');
  let bad = '';
  fcD.busy = true;
  const got = p ? await req(`/api/find?platform=${encodeURIComponent(p)}&kind=${encodeURIComponent(kind || '')}&q=${encodeURIComponent(fcD.kw.trim())}&page=${fcD.page}`).catch(e => { bad = e.message; return []; }) : [];
  if (my !== fcSeq) return;   // 换平台 / 打字期间又发了新的：这份是旧条件的
  fcD.busy = false;
  if (bad && more) { fcD.page--; return toast(bad); }
  fcD.bad = bad;
  fcD.list = more ? fcD.list.concat(got) : got;
  fcD.more = got.length === 20;
  renderFocus();
}
// 下载随轮询刷新（进度、状态在变）；数据只在换平台 / 搜索 / 加载更多时取
async function fcRefresh() {
  if (fcPage === 'dl') try { fcDl = (await req('/api/downloads?state=')).items; fcDlBad = ''; } catch (e) { fcDlBad = fcDl ? '' : e.message; }
}
const fcRing = pct => `<svg viewBox="0 0 36 36"><circle r="15.915" cx="18" cy="18" stroke="var(--line)"/><circle r="15.915" cx="18" cy="18" stroke="var(--accent)" stroke-linecap="round" stroke-dasharray="${pct} ${100 - pct}"/></svg>`;
function fcPageList() {
  const empty = t => `<div class="empty" style="padding:12px 0">${t}</div>`;
  if (fcPage === 'data') {
    const tabs = fcTabs();
    put($('fcChips'), tabs.length > 1 ? tabs.map(k => `<button class="${k === fcD.plat ? 'act' : ''}" onclick="fcD.plat=${jsq(k)};fcData()" translate="no">${esc(fcTabName(k))}</button>`).join('') : ''); $('fcChips')?.querySelector('.act')?.scrollIntoView({ block: 'nearest', inline: 'center' });
    // 每行都有图：有封面用封面，没有用这个应用的图标（方案 6.7：不能只写「图片」两个字）
    return fcD.bad ? errBar('', fcD.bad, 'fcData()') : !fcD.list.length && fcD.busy ? tmLoadingState() : fcD.list.length ? fcD.list.map(e => `<div class="fc-row" onclick="homeOpen('entity',${jsq(e.platform)},${jsq(e.kind)},${jsq(e.id)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">
        <span class="th">${e.cover ? `<img src="${esc(cimg(e.cover))}" referrerpolicy="no-referrer" loading="lazy" alt="">` : appIco(appOf(e.platform, e.kind))}</span>
        <div style="min-width:0"><div class="tt" translate="no">${wxEmo(esc(e.title || noTitle()))}</div><div class="mt">${[kindName(e.kind), e.author, e.time ? fmtAgo(e.time) : ''].filter(Boolean).map(esc).join(' · ')}</div></div></div>`).join('')
      + (fcD.more ? `<div style="text-align:center;padding-top:var(--sp-2)"><button class="ghost mini" onclick="fcData(true)">${L(['加载更多', 'Load more'])}</button></div>` : '')
      : empty(fcD.kw.trim() ? L(['未找到', 'Nothing found']) : L(['该平台暂无内容', 'Nothing from this platform yet']));
  }
    const ST = { queued: ['排队', 'Queued'], downloading: ['下载中', 'Downloading'], processing: ['解密中', 'Decrypting'], done: ['已完成', 'Done'], failed: ['失败', 'Failed'] };
    return fcDlBad ? errBar('', fcDlBad, 'fcRefresh().then(renderFocus)') : !fcDl ? tmLoadingState() : fcDl.length ? fcDl.map(d => {
      const pct = d.total ? Math.min(100, Math.floor(100 * d.bytes / d.total)) : 0, ok = d.state === 'done' && d.exists, busy = ['queued', 'downloading', 'processing'].includes(d.state);
      // 已完成的用封面，进行中才画进度环；点整行打开文件，右边只留「文件夹」/「重试」
      const lead = busy ? `<span class="th fc-ring">${fcRing(pct)}</span>` : `<span class="th">${d.cover ? `<img src="${esc(cimg(d.cover))}" referrerpolicy="no-referrer" loading="lazy" alt="">` : ''}</span>`;
      const act = ok ? `<button class="ghost mini" onclick="event.stopPropagation();dlOpen(${d.id},true)">${L(['文件夹', 'Folder'])}</button>`
        : d.state === 'failed' || d.state === 'done' ? `<button class="mini" onclick="event.stopPropagation();dlRetry(${d.id})">${L(['重试', 'Retry'])}</button>` : '';
      return `<div class="fc-row fc-row3"${ok ? ` onclick="dlOpen(${d.id})" title="${L(['打开文件', 'Open file'])}"` : ''} role="button" tabindex="0" onkeydown="keyAct(event,this)">${lead}
        <div style="min-width:0"><div class="tt" translate="no">${esc(d.title || '')}</div>
          <div class="mt">${busy ? `<span class="stt on busy">${L(ST[d.state])}</span><span>${pct}%</span>` : d.state === 'failed' ? `<span class="stt bad" title="${esc(oneLang(d.error) || '')}">${L(ST.failed)}</span>`
            : ok ? `<span>${L(['已完成', 'Done'])}${d.album ? ' · ' + dlNotes(d) : d.total ? ' · ' + fmtBytes(d.total) : ''}</span>` : `<span>${L(['文件已不存在', 'File is gone'])}</span>`}</div></div>${act}</div>`;
    }).join('') : empty(L(['暂无下载', 'No downloads']));
}
// 小窗的页签（方案 6.7：页签和内容同源）：一个来源一个——平台 + 内容类型，按条数排；名字用来源名
// （微信本机的收藏、会话分开；小红书几个接口的笔记合成一个「小红书」）。来源清单还没取到时先用首页最近几条的
function fcTabs() {
  const m = new Map();
  for (const s of sideSources) if (s.kind === 'record' && !['comment', 'message'].includes(s.entity)) m.set(s.platform + '|' + s.entity, (m.get(s.platform + '|' + s.entity) || 0) + s.n);
  if (!m.size) for (const e of home?.recent_entities || []) m.set(e.key + '|' + e.kind, 0);
  return [...m].sort((a, b) => b[1] - a[1]).map(([k]) => k);
}
function fcTabName(t) {
  const [p, kind] = t.split('|'), ss = sideSources.filter(s => s.kind === 'record' && s.platform === p && s.entity === kind);
  return ss.length === 1 ? srcLabel(ss[0]) : appOf(p, kind).name;
}
let fcIndBusy = false;
// 小窗的行业卡：一行数（同首页口径与时段）+ 主卡前 5 + 第一张侧卡（评论需求）前 3；行点了打开详情，「全部」回完整窗口
function fcInd(h) {
  const cs = h.cards || [], main = cs.find(c => c.place === 'main') || cs[0], ask = cs.filter(c => c !== main)[0], st = h.stats || {};
  const kpis = [[st.videos, ['刷到的对标', 'benchmarks seen']], [st.rising, ['起量', 'rising']], [h.range ? h.split : null, ['已拆解', 'broken down']], [ask?.total, [txt(ask?.title) || '', txt(ask?.title) || '']]]
    .filter(([v]) => v != null).map(([v, l]) => `<div><b>${(+v || 0).toLocaleString()}</b><span>${esc(L(l))}</span></div>`).join('');
  const row = (it, i, rank) => {
    const m = it.metric, ml = m && IND_METRIC[m.field];
    const meta = [it.parent ? L([`对《${it.parent}》`, `on “${it.parent}”`]) : platName(it.platform), it.at ? fmtAgo(it.at) : ''].filter(Boolean).join(' · ');
    return `<div class="ib-li" data-o="${esc(JSON.stringify({ platform: it.platform, kind: it.kind, id: it.id }))}" tabindex="0">${rank ? `<span class="ib-rk${i < 3 ? ' top' : ''}">${i + 1}</span>${it.cover ? `<img class="ib-cv" src="${esc(cimg(it.cover))}" referrerpolicy="no-referrer" loading="lazy" alt="">` : ''}` : '<span class="dot"></span>'}
      <div><b translate="no">${esc(it.title || '—')}</b><small translate="no">${esc(meta)}</small></div>${ml ? `<em>${L(ml)} ${indNum(m.value)}</em>` : ''}</div>`;
  };
  const card = (c, n, rank) => c ? `<div class="card fc-ib"><header><h2>${esc(txt(c.title))}</h2>${c.total ? `<b class="cnt">${c.total}</b>` : ''}</header><div class="body">${c.items.length
      ? c.items.slice(0, n).map((it, i) => row(it, i, rank)).join('') + (c.total > n ? `<button class="ghost mini fc-all" onclick="focusMode(false)">${L(['全部', 'All'])}</button>` : '')
      : `<div class="empty" style="padding:6px 0">${esc(txt(c.empty) || L(['暂无内容', 'Nothing yet']))}</div>`}</div></div>` : '';
  const range = h.range && !ind?.demo ? `<span class="sub">${L(IND_RANGE[indRange] || IND_RANGE.today)}</span>` : '';
  return `${kpis ? `<div class="card fc-kpi-c"><header><h2>${esc(txt(ind.list?.find(x => x.id === ind.current)?.name) || L(['工作台', 'Workbench']))}</h2>${range}</header><div class="body"><div class="fc-kpi">${kpis}</div></div></div>` : ''}
    ${card(main, 5, true)}${card(ask, 3, false)}`;
}
function renderFocus() {
  if (!fcMQ.matches || !state || !home) return;
  if (!$('fcMark').src) $('fcMark').src = document.querySelector('.brand .mark').src;
  if (state.win_top !== undefined && fcTop !== state.win_top) { fcTop = state.win_top; fcTopUI(); } // 启动时恢复的置顶
  const pb = problem(state), last = state.recent?.[0]?.ts;
  // 顶栏和窗口按钮同一行：采集状态（点一下暂停 / 恢复；出问题时写问题）、回到大窗；其余在「⋯」里
  const lastT = last ? ' · ' + L(['最近一条 ', 'last ']) + fmtAgo(last) : '';
  put($('fcSt'), (pb ? `<span class="stt bad" title="${esc(pb[3])}">${esc(pb[2])}</span>`
    : `<button type="button" class="cap-pill${state.paused ? ' off' : ''}" onclick="toggleCapture()" title="${esc((state.paused ? L(['已暂停采集，点击恢复', 'Capture is paused — click to resume']) : L(['正在采集，点击暂停', 'Capturing — click to pause'])) + lastT)}"><i></i><span>${state.paused ? L(['已暂停', 'Paused']) : L(['记录中', 'Recording'])}</span></button>`));
  // 切换工作台、下载、置顶都在「⋯」（演示里不显示工作台）
  put($('fcIndMenu'), (ind && !ind.demo && ind.list?.length ? [{ id: '', name: L(['默认工作台', 'Default']) }].concat(ind.list).map(x => `<button class="ghost${x.id === (ind.current || '') ? ' act' : ''}" onclick="indSet(${jsq(x.id)})">${esc(x.id ? txt(x.name) : x.name)}</button>`).join('') : '')
    + `<button class="ghost" onclick="fcOpen('dl')">${L(FC_TITLE.dl)}</button>`);
  if (fcPage) return put($('fcList'), fcPageList());
  // 行业工作台的小窗：等你拍板 → 这段时间的数 → 起量对标前 5 → 评论需求前 3；个人的群聊、刚记下不放
  const indMode = !!(ind?.current || ind?.demo);
  if (indMode && (!indLast || Date.now() - indLast.at > 60000) && !fcIndBusy) { fcIndBusy = true; indHome().finally(() => { fcIndBusy = false; renderFocus(); }); }
  if (indMode && indLast) return put($('fcBody'), nwNodH() + fcInd(indLast.h));
  const dls = (home.downloads || []).filter(d => ['queued', 'downloading', 'processing'].includes(d.state));
  // 刚记下：最近六份（聊天在「群聊」里）
  const es = (home.recent_entities || []).filter(e => e.kind !== 'chat' && (e.title || e.cover)).slice(0, 6);
  put($('fcBody'), nwGoH(true) + nwNodH()
    + (dls.length ? nwHd(L(['下载中', 'Downloading'])) + dls.map(d => { const pct = d.total ? Math.floor(100 * d.bytes / d.total) : 0;
      return `<div class="lk-ln fc-dl">${fcRing(pct)}<span class="lk-x"><b translate="no">${esc(d.title || '')}</b></span><span class="lk-r num">${pct}%</span></div>`; }).join('') : '')
    + nwWxH()
    + nwHd(L(['刚记下', 'Captured']), nwLink(L(['全部', 'All']), "fcOpen('data')"))
    + (es.map(e => `<button type="button" class="lk-ln" onclick="homeOpen('entity',${jsq(e.key)},${jsq(e.kind)},${jsq(e.id)})">${e.cover ? `<img class="fc-cv" src="${esc(cimg(e.cover))}" referrerpolicy="no-referrer" loading="lazy" alt="">` : `<span class="fc-cv">${appIco(appOf(e.key, e.kind))}</span>`}<span class="lk-x"><b translate="no">${wxEmo(esc(String(e.title || kindName(e.kind)).slice(0, 200)))}</b><small>${esc(appOf(e.key, e.kind).name)}</small></span><time>${e.ts ? fmtAgo(e.ts) : ''}</time></button>`).join('')
      || `<p class="lk-none">${L(['暂无内容', 'Nothing yet'])}</p>`));
}

