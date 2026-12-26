// ── 轮询 ──
// 工作台停着时每 10 轮（约 30 秒）重算一次：你的 AI 经 MCP 交回的拆解、新刷到的对标都能自己出来
let indTick = 0;
// 3 秒一轮，上一轮还没走完（机器忙、接口慢）就跳过这一轮，不叠请求（叠满浏览器对本机的 6 个连接，整个界面不更新）
let pollBusy = false;
let pollAsked = false;   // 点了什么要刷新：下一轮不省
// 首页、「刚记下」定时那一轮要不要重取：点了什么、进了新记录、有下载在跑、或隔够了 every（原来开着不动也每 3 秒整份取一次）
const pollSeen = {};
function pollDue(k, every) {
  const s = state.stats || {}, sig = [s.raw, s.entities, s.products, state.resources].join(), x = pollSeen[k];
  if (x?.sig === sig && !smp && !pollAsked && !state.downloads_active && Date.now() - x.at < every) return false;
  pollSeen[k] = { sig, at: Date.now() };
  return true;
}
async function poll(auto) {
  if (!auto) pollAsked = true;
  if (pollBusy) return;
  if (document.hidden && ++pollHid % 4) return;   // 窗口藏着：12 秒一轮（通知、拆镜头排队还要它），露出来马上补一轮
  pollBusy = true;
  try { await pollOnce(); } finally { pollBusy = false; }
}
let pollN = 0, pollHid = 0;
document.addEventListener('visibilitychange', () => { if (!document.hidden && state) { poll(); wxLive(); } });
async function pollOnce() {
  if (view === 'ov' && ind && !ind.demo && !document.hidden && ++indTick % 10 === 0) indHome();
  if (drvTour && drvOn()) return;   // 多步导览进行中不重绘，否则高亮框对不上被换掉的元素；单个提示不影响刷新
  try {
    // 接口清单和映射卡有一千多条、两百多 KB：只在用到它们的页面、以及每隔 100 轮（约 5 分钟）取一次，其余各轮取不带它们的小份（原来每 3 秒整份取、整份解析，每轮卡界面约 0.1 秒）
    const full = !state?.endpoints || view === 'ep' || view === 'mk' || ++pollN % 100 === 0;
    const w = wseq, s = await (await fetch('/api/state' + (full ? '' : '?lite=1'))).json();
    if (!full) { s.endpoints = state.endpoints; s.mappings = state.mappings; }
    // 取的路上有写请求发出或回来、或刚发的写还没回来：这份是写之前的状态，不用它、沿用上一份（不然刚翻过去的开关会闪回来）。
    // 只是不用这份状态，这一轮别的照常刷新（原来整轮退出，数据页的表格要等下一轮甚至几轮，清空筛选等了五六秒）
    if (!state || !(w !== wseq || (writes && Date.now() - wlast < 3000))) state = s;
    for (const k of ['team', 'enterprise', 'phone']) document.body.classList.toggle('no-' + k, state.features?.[k] === false);
    capPill(state.paused);
    syncLang(state.ui_lang);
    if (state.open) openThread(state.open);   // 微信转发导入的聊天记录
    capPoll();   // 刚记下的通知
    if (state.shotq_ready) sqTick();   // 拆镜头队列有已下好的视频在排队
    cyPair(state.carry_pair);   // 多端同步配对：验证码弹到最前面
    liveRec(state.live_rec);   // 正在记录的视频号直播
    liveVideoOn = !!state.live_video;   // 同时录画面
    if (view === 'ov' || fcMQ.matches) { if (pollDue('ov', 10000)) loadHome(); }
    else {
      if (view === 'pr' && Date.now() - homeAt > 60000) loadHome();   // 数据页顶上的近 14 天带（一分钟一次）
      if (Date.now() - flAt > 60000) loadFollows();   // 不在首页时侧栏「首页」角标也要跟上
    }   // 不在首页时侧栏「首页」角标也要跟上
    if (fcMQ.matches && fcPage === 'dl') fcRefresh().then(renderFocus);
    renderAgent();
    if (view !== 'pr' && Date.now() - sideAt > (view === 'mk' ? 10000 : 60000)) {
      sideAt = Date.now();
      fetch('/api/products?size=1').then(r => r.json()).then(r => r.sources && renderSideSrc(r.sources)).catch(() => {});
    }
    guideTick();
    sideTick();
    if (view === 'ep') renderDiscover();   // 只在那一页画（原来每 3 秒在所有页面后台重画一遍，每次 30~60 毫秒）
    renderSettings();
    renderAlert();
    renderIfaces();
    if (view === 'dl') loadDownloads();
    // 导航角标：进行中的下载条数；设置页的下载目录
    $('nDl').textContent = state.downloads_active || '';
    if (view === 'pr' || view === 'dl') put($('prTabs'), recTabs(view));
    // 输入框只在点「更改」时出现、那时才填，轮询只更新显示的路径
    $('dlDirText').textContent = state.download_dir || state.download_dir_effective || '';
    // 微信看门狗兜底：SSE 断线时，靠 3 秒轮询对比 wx_last_change 也能补刷（实时主路径是下面的 wxSSE）
    if (state.wx_last_change !== undefined) {
      if (wxLastChange === undefined) wxLastChange = state.wx_last_change;   // 首次只记基线，不触发
      else if (state.wx_last_change !== wxLastChange) { wxLastChange = state.wx_last_change; wxLive(); }
    }
    if ((view === 'mk' || view === 'sc' && $('scCap').classList.contains('cur')) && !market && !mkRead && !mkIssue) loadMarket();
    const pr = view === 'pr' && pollDue('pr', 30000);
    pollAsked = false;
    if (pr) await loadPr();
    render();
    if (dlgThread.open) refreshThread();
    if (dlgIn.open && (inJob?.status === 'waiting' || (inJob?.run && !inJob.run.error))) openIn(inCur, true);   // 等 Agent 交回 / 模型跑完
    if (view === 'in' && ins) inTickJobs();
  } catch {
    renderAlert('服务未响应，需重开囤囤鼠');
  }
}
// 数据页取数（从 poll 拆出）：筛选、排序、翻页、搜索、换来源直接调它取数重画，不先等 /api/state，也不会被轮询那一轮跳过
// 数据页按现在的来源、收藏、筛选、排序取一页（loadPr 与「分析这些内容」共用）
// 条件快照（R76-02）：屏幕上的结果、计数和「下载 / 分析筛选结果」都按「最后一次成功取数」的条件 prOk，不按输入框里正在改的
const prCond = () => ({ src: prWant ?? $('src').value, kw: $('prKw').value.trim(), filters: prFilters.map(({ field, op, value, text }) => ({ field, op, value, text })), fav: prFav, pj: prPj, sort: prSort ? { ...prSort } : null });
let prOk = null, prStale = null;   // prStale：新条件没取成（{ msg }），屏幕上仍是 prOk 的结果
const prQuery = (page, size, c = prCond()) => `/api/products?order_by=${order}&source=${encodeURIComponent(c.src)}&tag=${encodeURIComponent(c.fav ? '收藏' : '')}`
  + `&page=${page}&size=${size}&keyword=${encodeURIComponent(c.kw)}` + (c.pj ? `&project=${c.pj}` : '')   // 搜索在服务端、对整个来源（原来固定传空）
  + `&filters=${encodeURIComponent(JSON.stringify(c.filters.map(({ field, op, value }) => ({ field, op, value }))))}`
  + (c.sort ? `&sort=${encodeURIComponent(c.sort.field)}&desc=${c.sort.desc ? 1 : 0}` : '');
// 没取成：就地说清屏幕上还是哪批结果、给重试，并停用依赖整个结果集的下载 / 分析（只闪一下提示条不够，R76-02）
function prStateShow() {
  const e = $('prState'), s = prStale;
  e.hidden = !s;
  $('btnDlAll').disabled = $('btnAnalyze').disabled = !!s;
  e.classList.toggle('pr-state', !!prOk);
  if (!s) return;
  if (!prOk) return void put(e, dsErr(s.msg, 'prBusy=null;loadPr()'));   // 一条都没读到过：整页写原因
  const what = prOk.kw ? L([`「${prOk.kw}」的 `, `“${prOk.kw}”: `]) : prOk.filters.length || prOk.fav ? L(['之前条件下的 ', 'previous filter: ']) : '';
  put(e, `<b>${L(['未能更新', 'Couldn’t update'])}</b>${W('：', ': ')}${esc(s.msg)}${L([`。以下仍是${esc(what)}${prTotal.toLocaleString()} 条`, `. Still showing ${esc(what)}${prTotal.toLocaleString()} results`])} · <a class="olink" onclick="prBusy=null;loadPr()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`);
}
async function loadPr() {
  prHdSync();
      const cond = prCond(), src = cond.src;
      // 分页和页内搜索都在服务端：只有这样翻页才不受 300 条上限，搜索也才作用于全部数据而非当前页
      const url = prQuery(pagePr, PAGE, cond) + '&follow=1'
        + (prWant == null && !$('src').options.length ? '&auto=1' : '');   // 第一次打开：落到条数最多的来源
      // 同一个请求还在路上就不再发：接口慢过 3 秒的轮询间隔时，否则每次结果都被下一轮作废，数据页一直空着
      if (url === prBusy) return;
      const seq = ++prSeq;
      prBusy = url;
      // 当帧反馈（规范 U3）：条件已经改了，标签、箭头、按钮先按新条件画；表格在新数据回来前标进行中
      renderChips(); render(); prSelLabel();   // 条件一变，操作条的已选数当帧更新
      $('prBody').setAttribute('aria-busy', 'true'); $('prList').setAttribute('aria-busy', 'true');   // 内容视图也标进行中（原来只标在隐藏的表格上）
      let r;
      const fail = msg => { if (seq !== prSeq) return; prStale = { msg }; prStateShow(); render(); };
      try { r = await (await fetch(url)).json(); }
      catch (e) { return fail(e.message); }
      finally { if (prBusy === url) prBusy = null; if (seq === prSeq) { $('prBody').removeAttribute('aria-busy'); $('prList').removeAttribute('aria-busy'); } }
      if (r.error) return fail(r.error);
      // 等回来时来源已经换了（用户切了、或首页点进来要换）：这份是过期的，丢掉
      // 后发的请求（打字 / 翻页 / 定时刷新交错）已经出发：这份是旧条件的结果，丢掉
      if (seq !== prSeq || src !== (prWant ?? $('src').value)) return;
      prOk = { ...cond, src: r.source ?? cond.src, empty: !r.sources?.some(x=>x.n>0) }; prStale = null; prStateShow();   // 结果、计数、条件一起换
      products = r.list; prTotal = r.total || 0; kind = r.kind; columns = r.columns || [];
      // 「全部内容」的表格：各来源字段拼在一起没法看，只留共有的几列；来源列在画表时补。公众号写号名（同 auOf），没标题的写正文开头
      if (r.source === '*') {
        columns = ['title', 'author', 'create_time'].filter(c => columns.includes(c));
        for (const x of products) { x.title ||= prTeaser(x.content || x.desc).slice(0, 80); if (x.__platform === 'weixin-mp') x.author = x.account || x.author; }
        r.labels = { zh: { title: '标题', author: '作者', create_time: '发布时间' }, en: { title: 'Title', author: 'Author', create_time: 'Published' } };   // 各来源叫法不同（主播、UP 主……），合在一起用通用的
      }
      colLabels = r.labels; colTypes = r.types || {}; prThread = !!r.thread; prDownloadable = !!r.downloadable;
      $('btnFav').style.display = kind === 'record' ? '' : 'none';
      prHdSync();
      renderChips();
      $('btnDlAll').hidden = !prDownloadable || !!cond.pj;   // 按项目筛时不给「全部下载」：下载接口不认项目，会下成整个来源
      $('btnClearParsed').hidden = kind === 'resource' || r.source === '*';
      prSelLabel();
      $('btnDlAll').textContent = L([`全部下载 ${prTotal.toLocaleString()} 条`, `Download all ${prTotal.toLocaleString()}`]);
      platLabels(r.sources);
      // 商品单独算一个平台，不再按采集规则拆开（所有商品来源合成一项）；服务端没商品时会自动落到实体最多的来源
      const named = r.sources.filter(s => s.name && s.kind !== 'product');
      const hasProducts = r.sources.some(s => s.kind === 'product');
      const grp = new Map();
      for (const s of named) { const c = catOf(s.platform) || CATALOG.find(c => (c.plugins || []).includes(s.plugin)), g = c ? L(c.name) : srcLabel(s); grp.has(g) ? grp.get(g).push(s) : grp.set(g, [s]); }
      const tot = ss => ss.reduce((a, s) => a + s.n, 0);
      const opts = [...grp].sort((a, b) => tot(b[1]) - tot(a[1])).map(([g, ss]) => `<optgroup label="${esc(g)}">${ss.map(s =>
        `<option value="${esc(s.name)}">${esc(srcLabel(s))}${W(`（${s.n}）`, ` (${s.n})`)}</option>`).join('')}</optgroup>`)
        .concat(hasProducts ? [`<option value="">${L(['商品', 'Product'])}</option>`] : []);
      const recs = named.filter(s => s.kind === 'record' && s.entity !== 'chat' && s.entity !== 'favorite'); if (recs.length > 1) opts.unshift(`<option value="*">${L(['全部来源', 'All sources'])}</option>`);
      // 比原始字符串而不是 innerHTML：英文界面会翻译 DOM，比 innerHTML 永远不等，下拉框每 3 秒被重建（展开即被关掉）
      put($('src'), opts.join(''));
      $('src').value = r.source ?? src;
      {
        {
          // 只列有内容的项目；一个也没有就不出这个下拉
          const ps = (r.projects || []).filter(x => x.n > 0).sort((a, b) => b.n - a.n || a.id - b.id);   // 后端给的顺序不固定，这里排死，否则下拉每轮被重建
          if (ps.length && !pj) await req('/api/projects').then(x => pj = x).catch(() => {});
          $('prProj').hidden = !ps.length;
          put($('prProj'), `<option value="">${L(['全部项目', 'All projects'])}</option>` + ps.map(x => `<option value="${x.id}">${esc((pj?.projects || []).find(p => p.id === x.id)?.name || '#' + x.id)}${W(`（${x.n}）`, ` (${x.n})`)}</option>`).join(''));
          $('prProj').value = prPj;
        }
      }
      prWant = null;  // 已按它取数并切过去（过期的结果在上面就丢弃了，不会把它覆盖回去）
      renderSideSrc(r.sources); prSrcs = r.sources;
      renderPrOv(r);
      $('src').style.display = named.length + hasProducts ? '' : 'none';
      // 通用表的列是动态的，商品专用的「下载本页主图」就没意义了；导出写清导出的是什么（不受筛选影响，导整个来源）
      $('btnCovers').hidden = kind !== 'product';
      $('btnAnalyze').hidden = !prThread || !prTotal;   // 能点开看评论的来源才有（帖子、视频、笔记、文章）
      const srcN = kind === 'product' ? r.sources.filter(s => s.kind === 'product').reduce((a, s) => a + s.n, 0) : r.sources.find(s => s.name === $('src').value)?.n ?? prTotal;
      $('btnExport').hidden = kind === 'resource';
      $('btnExport').title = kind === 'product' ? L([`导出全部商品（${srcN.toLocaleString()} 个）`, `Export all products (${srcN.toLocaleString()})`])
        : L([`导出该来源（${srcN.toLocaleString()} 条）`, `Export this source (${srcN.toLocaleString()})`]);
      render();
}

