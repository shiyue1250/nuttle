// ── 演示模式：「设置 → 关于」连点版本号 5 次输口令；进来后顶部一条、首页换成行业卡片、导航按行业改名 ──
// ── 行业工作台：切视角不切数据——侧栏叫法、首页行业卡片（用自己的数据现算）、「先接这几处」 ──
let demo = null, ind = null, NAV0 = {}, dmSel = '';
const IND_NAV = ['navOv', 'navWk', 'navKb', 'navPr'];
const navText = id => $(id) && [...$(id).childNodes].find(n => n.nodeType === 3 && n.textContent.trim());
const txt = v => v == null ? '' : typeof v === 'string' ? v : L([v.zh, v.en]);
function navApply(nav) {
  for (const id of IND_NAV) {
    const t = navText(id);
    if (!t) continue;
    if (!(id in NAV0)) NAV0[id] = t.textContent;
    t.textContent = nav?.[id] ? txt(nav[id]) : NAV0[id];
  }
}
async function indLoad() {
  const r = await req('/api/industry').catch(() => null);
  if (!r) return;
  ind = r;
  navApply(ind.nav);
  indMenuRender();
  indHome();
  // 打开应用时就在某个行业工作台：当启动画面放一次
  if (ind.current && !ind.demo && !matchMedia('(prefers-reduced-motion: reduce)').matches) indCut(indCutOf(ind, ind.current), async () => {});
}
function indMenuRender() {
  const sw = $('indSw');
  sw.hidden = !!ind.demo;
  const cur = ind.list.find(x => x.id === ind.current);
  sw.classList.toggle('on', !!cur);
  $('indSwT').textContent = cur ? txt(cur.name) : L(['默认工作台', 'Default']);
  put($('indMenu'), `<button class="${cur ? '' : 'act'}" onclick="indSet('')">${L(['默认工作台', 'Default'])}</button>
    ${ind.list.map(x => `<button class="${x.id === ind.current ? 'act' : ''}" onclick="indSet(${jsq(x.id)})">${esc(txt(x.name))}</button>`).join('')}
    <div class="sub"></div><button onclick="$('indSw').open=false;demoPick()">${L(['看演示…', 'See a demo…'])}</button>`);
}
document.addEventListener('click', e => { if ($('indSw').open && !e.target.closest('#indSw')) $('indSw').open = false; });
// 个人 ↔ 行业工作台切换：每个去处放自己的过场，在过场遮住时换好界面，过场退开就是新界面（不再让卡片重新落位：嫌最后闪一下多余）。没有通用转场
// 短剧 = 场记板（行业包 transition.style = clapper）；个人与没配过场的行业 = 汇入（数据点汇进囤囤鼠，写去处）
// 。点一下或 Esc 跳过；系统「减少动态效果」直接换
async function indSet(id) {
  $('indSw').open = false;
  let next;
  try { next = await postJ('/api/industry', { id }); } catch (e) { return toast(e.message); }
  const apply = async () => {
    ind = next;
    navApply(ind.nav);
    indMenuRender();
    await indHome();
    if (view !== 'ov') tab('ov');
    renderFocus();   // 小窗跟着换（不等下一轮轮询）
  };
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return apply();
  indCut(indCutOf(next, id), apply);
}
// 放哪个过场、写什么：行业包 transition（title 没有用行业名）；默认工作台写「默认工作台」
const indCutOf = (d, id) => {
  const x = (d.list || []).find(x => x.id === id);
  return x ? { ...x.transition, title: x.transition?.title || x.name } : { title: { zh: '默认工作台', en: 'Default' } };
};
// 场记板 3 秒：1.1 秒合上 + 一声，1.8 秒在黑场里换界面；汇入 2.4 秒：1 秒图标弹出 + 一声，1.2 秒换界面
const IND_CUTS = { clapper: { el: 'indCut', sfx: 1120, swap: 1800, end: 3000 }, hub: { el: 'indHub', sfx: 1000, swap: 1200, end: 2400 } };
function indCut(tr, apply) {
  const c = IND_CUTS[tr.style] || IND_CUTS.hub, el = $(c.el), timers = [];
  let applied = false, done = false;
  const swap = async () => { if (!applied) { applied = true; await apply(); } };
  const end = async () => {
    if (done) return;
    done = true;
    timers.forEach(clearTimeout);
    removeEventListener('keydown', key, true);
    await swap();
    el.hidden = true;
  };
  const key = e => { if (e.key === 'Escape') { e.preventDefault(); end(); } };
  if (c.el === 'indCut') $('indCutT').textContent = txt(tr.title);
  else {
    $('indHubT').textContent = txt(tr.title);
    $('indHubI').src = document.querySelector('.brand .mark').src;
    // 四周 28 个数据点，每次位置随机
    el.querySelectorAll('.ih-c i').forEach(x => x.remove());
    for (let i = 0; i < 28; i++) {
      const r = 28 + Math.random() * 16, t = Math.random() * Math.PI * 2, d = document.createElement('i');
      d.style.cssText = `--x:${(Math.cos(t) * r).toFixed(1)}vw;--y:${(Math.sin(t) * r).toFixed(1)}vh;--d:${(Math.random() * 0.25).toFixed(2)}s`;
      el.querySelector('.ih-c').prepend(d);
    }
  }
  el.onclick = end;
  addEventListener('keydown', key, true);
  el.hidden = false;   // 从 display:none 显示出来，CSS 动画会从头放
  if (tr.sfx !== 'none') timers.push(setTimeout(c.el === 'indCut' ? indClap : indChime, c.sfx));
  timers.push(setTimeout(swap, c.swap), setTimeout(end, c.end));
}
// 汇入的提示音：两个上行的轻音，Web Audio 合成
function indChime() {
  try {
    const a = new AudioContext(), t = a.currentTime;
    [[660, 0], [990, 0.09]].forEach(([f, dt]) => {
      const o = a.createOscillator(), g = a.createGain();
      o.type = 'sine'; o.frequency.value = f;
      g.gain.setValueAtTime(0.0001, t + dt); g.gain.exponentialRampToValueAtTime(0.25, t + dt + 0.02); g.gain.exponentialRampToValueAtTime(0.0001, t + dt + 0.45);
      o.connect(g).connect(a.destination); o.start(t + dt); o.stop(t + dt + 0.5);
    });
    setTimeout(() => a.close(), 900);
  } catch { /* 没有声音设备：只有画面 */ }
}
// 场记板合上的声音：噪声加低频一敲，Web Audio 合成
function indClap() {
  try {
    const a = new AudioContext(), t = a.currentTime, n = a.createBuffer(1, Math.floor(a.sampleRate * 0.25), a.sampleRate), d = n.getChannelData(0);
    for (let i = 0; i < d.length; i++) d[i] = (Math.random() * 2 - 1) * Math.pow(1 - i / d.length, 7);
    const s = a.createBufferSource(), f = a.createBiquadFilter(), g = a.createGain();
    s.buffer = n; f.type = 'bandpass'; f.frequency.value = 1900; f.Q.value = 0.9;
    g.gain.setValueAtTime(0.9, t); g.gain.exponentialRampToValueAtTime(0.001, t + 0.22);
    s.connect(f).connect(g).connect(a.destination); s.start(t);
    const o = a.createOscillator(), og = a.createGain();
    o.frequency.setValueAtTime(150, t); o.frequency.exponentialRampToValueAtTime(48, t + 0.12);
    og.gain.setValueAtTime(0.55, t); og.gain.exponentialRampToValueAtTime(0.001, t + 0.15);
    o.connect(og).connect(a.destination); o.start(t); o.stop(t + 0.16);
    setTimeout(() => a.close(), 700);
  } catch { /* 没有声音设备：只有画面 */ }
}
const IND_METRIC = { like_count: ['点赞', 'likes'], like_num: ['点赞', 'likes'], view_count: ['播放', 'views'], read_num: ['阅读', 'reads'], collect_count: ['收藏', 'saves'], forward_count: ['转发', 'shares'], share_count: ['分享', 'shares'] };
const indNum = v => new Intl.NumberFormat(LANG === 'en' ? 'en' : 'zh-CN', { notation: 'compact', maximumFractionDigits: 1 }).format(+v);
const indGo = p => pfGo(p);
// 行业首页（照 business.nuttle.dev 短剧工作台那一屏做，用自己的真实数据）：
// 左 = 主卡（起量的对标，热度点 + 同一尺度的点赞条）· 中 = 拆过的对标（关键帧格子 + 画面 / 台词两条轨）· 右 = 其余卡（评论需求…）· 底 = 近 14 天大数字 + 折线、先接这几处
// off：还没接的平台（空态才给「去接入」，已接的只说刷一刷就有）
function indCard(c, cls, off) {
  const rows = c.items.map((it, i) => {
    const m = it.metric, ml = m && IND_METRIC[m.field];
    const meta = [it.parent ? L([`对《${it.parent}》`, `on “${it.parent}”`]) : platName(it.platform), it.at ? fmtAgo(it.at) : ''].filter(Boolean).join(' · ');
    return `<div class="ib-li" data-o="${esc(JSON.stringify({ platform: it.platform, kind: it.kind, id: it.id }))}" tabindex="0">${cls === 'ib-main' ? `<span class="ib-rk${i < 3 ? ' top' : ''}">${i + 1}</span>${it.cover ? `<img class="ib-cv" loading="lazy" src="${esc(cimg(it.cover))}" alt="" onerror="this.style.visibility='hidden'">` : '<i class="ib-cv"></i>'}` : `<span class="dot${i === 0 && m ? ' hot' : ''}"></span>`}
      <div><b translate="no">${esc(it.title || '—')}</b><small translate="no">${esc(meta)}</small></div>${ml ? `<em>${L(ml)} ${indNum(m.value)}</em>` : ''}</div>`;
  });
  const n = cls === 'ib-main' ? 10 : 6;
  return `<section class="${cls}"><h3 class="lk-h">${esc(txt(c.title))}<span class="num">${c.total || ''}</span></h3>
    ${rows.length ? rows.slice(0, n).join('') + (rows.length > n ? `<details class="ib-rest"><summary class="lk-rest">${L([`其余 ${rows.length - n} 条`, `${rows.length - n} more`])}</summary>${rows.slice(n).join('')}</details>` : '') : `<div class="ib-empty">${esc(txt(c.empty) || L(['暂无内容', 'Nothing yet']))}${c.empty?.platform && off.has(c.empty.platform) ? `<button class="mini" onclick="indGo(${jsq(c.empty.platform)})">${L(['连接', 'Connect'])}</button>` : ''}</div>`}</section>`;
}
// 拆解进度格（选的，官网「生产中」那种格子）：一格一条对标——拆过亮绿、下载好暗绿、下载中呼吸、下载失败红、只刷到空格。
// 点格子：拆过的进分镜页，其余打开那条（去下载 / 拆镜头）；红格直接重试下载
const IND_STAGE = { shots: ['已拆镜头', 'Broken down'], dl: ['已下载，待拆', 'Downloaded'], busy: ['下载中', 'Downloading'], bad: ['下载失败，点击重试', 'Download failed — click to retry'], seen: ['只刷到过', 'Only seen'] };
const IND_RANGE = { today: ['今天', 'Today'], yesterday: ['昨天', 'Yesterday'], '7d': ['近 7 天', 'Last 7 days'] };
let indRange = (() => { try { return localStorage.getItem('indRange') || 'today'; } catch { return 'today'; } })();
let indGridItems = [];
const IND_BEAT = /钩子|冲突|反转|悬念|促单|引出商品|抛出问题|转折|号召|hook|conflict|twist|cliff|call to buy|product|question|turn|call to action/i;
const indBeats = bs => (bs || []).map(([r, t]) => `${esc(r)} ${fmtDur(+t)}`).join(' → ');
// 中卡：上面进度格，下面「最近拆过」几条（点进分镜页）
function indGrid(c, recent) {
  indGridItems = (c?.items || []).filter(x => x.stage);
  const its = indGridItems, k = s => its.filter(x => x.stage === s).length, bad = k('bad');
  const cells = its.map((x, i) => `<i class="s-${x.stage}" style="--k:${i}" data-g="${i}" tabindex="0" title="${esc(x.title || '')} · ${L(IND_STAGE[x.stage])}"></i>`).join('')
    + '<i class="none"></i>'.repeat(Math.max(0, 20 - its.length));
  const rec = (recent || []).slice(0, 3).map(r => `<div class="ib-li" data-sb="${esc(JSON.stringify({ platform: r.platform, kind: r.kind, id: r.id }))}" tabindex="0">
      <div><b translate="no">${esc(r.title || '—')}</b><small translate="no">${L([`${r.shots} 镜`, `${r.shots} shots`])} · ${fmtDur(+r.dur || 0)}${r.beats?.length ? ` · ${indBeats(r.beats)}` : ''}</small></div><em>${L(['看分镜', 'Storyboard'])} ›</em></div>`).join('');
  return `<section class="ib-grid"><h3 class="lk-h">${L(['对标 · 拆解进度', 'Benchmarks · progress'])}<span class="num"></span></h3>
    <div class="ib-cells">${cells}</div>
    <div class="ib-cap">${its.length ? `<b>${k('shots')} / ${its.length}</b> ${L(['条已拆', 'broken down'])} · ${L([`已下载待拆 ${k('dl') + k('busy')}`, `${k('dl') + k('busy')} downloaded`])}${bad ? ` · <em>${L([`${bad} 条失败，点红格重试`, `${bad} failed — click a red cell to retry`])}</em>` : ''}`
      : L(['该时段暂无起量对标', 'No rising benchmarks in this period'])}</div>
    <div class="ib-lg"><span><i class="s-shots"></i>${L(['已拆', 'Done'])}</span><span><i class="s-dl"></i>${L(['已下载', 'Downloaded'])}</span><span><i class="s-bad"></i>${L(['失败', 'Failed'])}</span><span><i class="s-seen"></i>${L(['只刷到', 'Seen'])}</span></div>
    ${rec ? `<h3 class="lk-h">${L(['最近拆过', 'Recently broken down'])}</h3>${rec}` : ''}</section>`;
}
async function indCell(i) {
  const x = indGridItems[i];
  if (!x) return;
  if (x.stage === 'shots') return sbOpen(x);
  if (x.stage === 'bad' && x.rid) {
    const r = await post('/api/downloads', { resource_id: x.rid });
    if (r.error) return toast(r.error);
    toast(L(['已重新开始下载', 'Download restarted']));
    return setTimeout(indHome, 1500);
  }
  homeOpen('entity', x.platform, x.kind, x.id);
}
function indRangeSet(r) {
  indRange = r;
  try { localStorage.setItem('indRange', r); } catch {}
  indHome();
}
// 横条：一张卡里同一尺度（P9）；[名字, 数, 右侧文字]
const indBars = (rows, cls = '') => rows.length ? `<div class="ib-bars ${cls}">${rows.map(([n, v, r], i, a) => `<div class="ib-br"><span translate="no">${esc(n)}</span><i><i style="width:${(100 * v / Math.max(1, ...a.map(x => x[1]))).toFixed(0)}%"></i></i><b>${r}</b></div>`).join('')}</div>` : '';
let indLast = null;   // 最近一次行业首页数据：小窗复用
async function indHome(again) {
  const h = await req('/api/industry/home?range=' + indRange).catch(() => null);
  if (!h && indLast) return;   // 一次没读到：画着的留着
  // 服务端按它当前的行业返回；行业在别处被切了（小窗、另一个页面、MCP），先让本窗口整体跟上再画，
  // 否则个人界面里会冒出工作台卡片（截图）
  if (!again && !ind?.demo && (h?.id || '') !== (ind?.current || '')) {
    const n = await req('/api/industry').catch(() => null);
    if (n) { ind = n; navApply(ind.nav); indMenuRender(); }
    return indHome(true);
  }
  indLast = h ? { h, at: Date.now() } : null;
  const el = $('demoHome');
  if (!h) { el.hidden = true; return put(el, ''); }
  const cs = h.cards || [], main = cs.find(c => c.place === 'main') || cs[0], side = cs.filter(c => c !== main), src = h.sources || [];
  const off = new Set(src.filter(x => !x.on).map(x => x.platform));
  const st = h.stats || {}, ask = side[0];
  const kpi = (v, l) => `<div class="ib-kpi"><b>${(+v || 0).toLocaleString()}</b><span>${l}</span></div>`;
  // 推荐的平台里还没接的，带去接入
  const gap = demo?.on ? [] : src.filter(x => !x.on), srcs = gap.length ? `<div class="ib-src">${gap.map(x => `<button type="button" class="lk-more" onclick="indGo(${jsq(x.platform)})">${L(['接入', 'Connect'])} ${esc(txt(x.name) || LP(x.name))}</button>`).join('')}</div>` : '';
  // 演示里示例数据的时间是固定的，按时段切换没有意义
  const seg = h.range && !demo?.on ? `<span class="seg">${Object.entries(IND_RANGE).map(([k, v]) => `<button class="${k === indRange ? 'act' : ''}" onclick="indRangeSet('${k}')">${L(v)}</button>`).join('')}</span>` : '';
  const card = (t, body, n = '') => `<section><h3 class="lk-h">${t}<span class="num">${n}</span></h3>${body}</section>`;
  const none = `<div class="ib-empty">${L(['该时段暂无', 'Nothing in this period'])}</div>`;
  // 对标账号：这段时间谁的视频起量（按总赞）——官网「8 个账号」那一列
  const acc = card(L(['对标账号', 'Accounts']), (st.authors || []).length ? st.authors.map(a => `<div class="ib-ac"><b translate="no">${esc(a.name)}</b><small>${L([`${a.videos} 条`, `${a.videos} videos`])} · ${L(['赞', 'likes'])} ${indNum(a.likes)}</small></div>`).join('') : none, st.accounts || '');
  const tags = card(L(['热门话题', 'Hot topics']), indBars((st.tags || []).map(([t, c]) => ['#' + t, c, L([`${c} 条`, `${c}`])])) || none);
  const DL = [['15 秒内', '< 15s'], ['15–60 秒', '15–60s'], ['1–3 分钟', '1–3 min'], ['3 分钟以上', '3 min+']];
  const dur = card(L(['起量视频时长', 'Video length']), (st.durations || []).some(d => d.videos)
    ? indBars(st.durations.map((d, i) => [L(DL[i]), d.videos, `${d.videos} · ${L(['均赞', 'avg'])} ${indNum(d.avg_likes)}`]), 'wide') : none);
  // 顶上这段时间的数；左边起量榜，右边拆解进度、评论需求、对标账号、热门话题、视频时长
  put(el, `<div class="sub-hd" data-bar><div class="sub-hd-l"><h2 class="sub-title">${esc(txt(h.name) || txt(demo?.name) || '')}</h2></div></div>
    <div class="ib-row"><div class="ib-kpis">${kpi(st.videos, L(['刷到的对标', 'benchmarks seen']))}${kpi(st.rising, L(['起量（赞过万）', 'rising (10k+ likes)']))}${h.range ? kpi(h.split, L(['已拆解', 'broken down'])) : ''}${ask ? kpi(ask.total, esc(txt(ask.title))) : ''}</div>${srcs}${seg}</div>
    <div class="ib">${main ? indCard(main, 'ib-main', off) : ''}<div>${h.range ? indGrid(main, h.recent) : ''}${side.map(c => indCard(c, 'ib-ask', off)).join('')}${h.stats ? acc + tags + dur : ''}</div></div>`);
  el.hidden = false;
}
