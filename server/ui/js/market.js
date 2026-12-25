// ── 市场：一张卡 = 一个平台的采集能力。背后可能是平台包（映射卡）+ 插件，一起装、一起停、一起卸。
// 说明文字由我们统一撰写（简洁的书面语，不出现技术词）；目录外的插件 / 平台包退回它自己的名称与说明 ──
// 平台：清单由后端 /api/platforms 下发（一个平台一个总入口，下面挂模块）。
// CATALOG 保持原来的形状（id / letter / name / desc / packs / plugins），首页、侧栏、详情、洞察照旧按它反查平台名
let CATALOG = [], PLATS = null, catalogSeq = 0, mkRead = null, mkIssue = '';
// 仅在整份清单可用时替换。平台详情、配方和开发者工具共用这份数据。
async function mkQuery(url, field, options) {
  const controller = new AbortController(), timer = setTimeout(() => controller.abort(), 30000);
  try {
    const res = await fetch(url, { ...options, signal: controller.signal });
    if (!res.ok) throw new Error('catalog');
    const data = await res.json();
    if (!Array.isArray(data?.[field]) || data[field].some(x => !x || typeof x !== 'object') ||
        (field !== 'items' && data.error)) throw new Error('catalog');
    return data;
  } finally { clearTimeout(timer); }
}
async function readPlatforms() {
  const data = await mkQuery('/api/platforms', 'platforms');
  const items = data.platforms.map(p => {
    if (typeof p.id !== 'string' || typeof p.name?.en !== 'string' || typeof p.name.zh !== 'string' || !p.desc || !Array.isArray(p.parts) || !Array.isArray(p.updates) ||
        (p.days && !Array.isArray(p.days))) throw new Error('platform');
    return { id: p.id, letter: p.letter, name: [p.name.zh, p.name.en], desc: [p.desc.zh, p.desc.en],
      packs: [...new Set(p.parts.flatMap(m => m.packs || []))], plugins: [...new Set(p.parts.flatMap(m => m.plugins || []))] };
  });
  return { data, items };
}
async function loadPlatforms() {
  const seq = ++catalogSeq;
  try {
    const { data, items } = await readPlatforms();
    if (seq !== catalogSeq) return;
    PLATS = data; CATALOG = items;
    renderMarket();
  } catch {
    if (seq === catalogSeq && view === 'mk') mkFeedback('local');
  }
}
// 平台包 id（实体的 platform）或平台 id → 平台
const catOf = p => CATALOG.find(c => c.id === p || (c.packs || []).includes(p) || (c.plugins || []).includes(p));
// 英文里数量是 1 时把复数名词改回单数（1 sessions → 1 session）。只认计数用的名词，别的 -s 结尾不动
const EN1 = /(^|[\s>(·“"+])1((?:<\/\w+>)? (?:AI |more |new |selected |open |saved |unread |running |original |possible )?)(models|commands|edits|items|days|hours|minutes|seconds|weeks|months|times|messages|sources|quotes|emails|comments|shots|members|posts|capabilities|chats|tokens|projects|records|steps|findings|solutions|pieces|images|replies|attachments|groups|lives|pages|seats|results|chars|characters|notes|schedules|topics|versions|requests|calls|platforms|things|shares|files|asks|participants|materials|clips|segments|searches|terms|devices|endpoints|interfaces|excerpts|roles|downloads|favorites|hits|passages|memories|skills|tasks|keyframes|suggestions|notices|reminders|merges|decisions|checks|tools|reads|batches|runs|pairs|questions|assessments|folders|sessions|products|videos|beats|people|sites|plugins|accounts|jobs|analyses|likes|views|errors|lines|words|rules|cases)\b/g;
const en1 = s => typeof s === 'string' && s.includes('1') ? s.replace(EN1, (m, a, q, n) => a + '1' + q + (n === 'people' ? 'person' : n === 'analyses' ? 'analysis' : n.endsWith('ies') ? n.slice(0, -3) + 'y' : /(?:ch|sh|x|ss)es$/.test(n) ? n.slice(0, -2) : n.slice(0, -1))) : s;
const L = pair => LANG === 'en' ? en1(pair[1] || pair[0]) : pair[0];
const zu = s => LANG === 'en' ? '' : s;   // 只有中文要写的量词（份、条…）；L 的英文留空会退回中文
// 图标字：英文界面用英文名首字母
const letterOf = it => LANG === 'en' ? [...L(it.name)][0].toUpperCase() : it.letter;
let plugins = null, pluginStore = null, mkBusy = '';
function mkFeedback(issue = '') {
  mkIssue = issue;
  $('mkNotice').hidden = !issue;
  if (!issue) return;
  const message = issue === 'local'
    ? (PLATS ? L(['未能读取完整清单，已保留当前列表', 'Could not load all sources. The current list is still available.'])
             : L(['未能读取采集来源', 'Could not load sources']))
    : L(['部分来源未能更新，仍可查看本机清单', 'Some sources could not be updated. You can still use the local list.']);
  $('mkMessage').textContent = message;
  $('mkRetry').textContent = issue === 'update' ? L(['重新检查', 'Check again']) : L(['重试', 'Retry']);
}
function mkReadReset() {
  ++catalogSeq; mkRead = null; mkFeedback();
}
async function loadMarket(refresh = false) {
  const task = mkRead = { generation: teamPageGeneration, sample: smp };
  const current = () => mkRead === task && task.generation === teamPageGeneration && task.sample === smp;
  mkFeedback();
  let partial = false;
  if (refresh) toast(L(['正在检查…', 'Checking…']));
  try {
    if (refresh) {
      try {
        await mkQuery('/api/market/refresh', 'installed', { method:'POST', headers:{'content-type':'application/json'}, body:'{}' });
      } catch { partial = true; }
      if (!current()) return false;
    }
    // 安装或开关操作可能在此期间单独刷新平台。更晚的结果优先。
    const seq = ++catalogSeq;
    const [packs, addOns, index] = await Promise.all([
      mkQuery('/api/market', 'installed'), mkQuery('/api/plugins', 'installed'), readPlatforms(), wxLoad()
    ]);
    if (!current()) return false;
    if ([packs.available, packs.skills, addOns.bundled].some(v => v != null && !Array.isArray(v))) throw new Error('catalog');
    if (seq === catalogSeq) { PLATS = index.data; CATALOG = index.items; }
    if (!PLATS) throw new Error('platform');
    market = packs; plugins = addOns;
    renderMarket();
    try {
      const store = await mkQuery('/api/plugins/store' + (refresh ? '?refresh=1' : ''), 'items');
      if (!current()) return false;
      if (store.error) partial = true;
      if (!store.error || store.items.length || !pluginStore) pluginStore = store;
    } catch { partial = true; }
    if (!current()) return false;
    if (partial) mkFeedback(refresh ? 'update' : 'store');
    else if (refresh && !mkIssue) toast(L(['已是最新', 'Up to date']));
    renderMarket();
    return true;
  } catch {
    if (current()) {
      mkFeedback('local');
      if (!PLATS) renderMarket();
    }
    return false;
  } finally {
    if (mkRead === task) mkRead = null;
  }
}
// 版本比较：只在来源版本更新时提示更新（防止旧索引把新版本「更新」回旧版本）
function newer(a, b) {
  const p = v => String(v || '0').split(/[.-]/).map(x => parseInt(x) || 0);
  const x = p(a), y = p(b);
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0);
  return false;
}
function mkItems() {
  if (!market || !plugins) return [];
  const instPack = Object.fromEntries(market.installed.map(p => [p.id, p]));
  const availPack = Object.fromEntries((market.available || []).map(p => [p.id, p]));
  const instPlug = Object.fromEntries(plugins.installed.map(p => [p.id, p]));
  const srcPlug = Object.fromEntries([...(plugins.bundled || []), ...(pluginStore?.items || [])].map(p => [p.id, p]));
  const inCat = (k, id) => CATALOG.some(c => (c[k] || []).includes(id));
  const items = CATALOG.map(c => ({ ...c, packs: c.packs || [], plugins: c.plugins || [] }));
  // 目录外的：名称用它自己的，说明统一用一句白话（作者写的说明常带技术词，不直接展示）
  const extra = (p, k) => ({ id: k + ':' + p.id, letter: [...(p.name || p.label || p.id)][0], name: [p.name || p.label || p.id, p.name_en || p.name || p.label || p.id],
    desc: ['采集在该平台浏览过的内容', 'Collects what you view on this platform.'], packs: k === 'pack' ? [p.id] : [], plugins: k === 'plugin' ? [p.id] : [] });
  market.installed.filter(p => !inCat('packs', p.id)).forEach(p => items.push(extra(availPack[p.id] || p, 'pack')));
  // 只列装了的：商店里没进平台清单、也没装的插件不展示（如 official.xiaohongshu，小红书平台已用 nuttle.xiaohongshu）
  plugins.installed.filter(p => !inCat('plugins', p.id)).forEach(p => items.push(extra(p, 'plugin')));
  return items.map(it => {
    const comps = [...it.packs.map(id => ({ kind: 'pack', id, inst: instPack[id], src: availPack[id] })),
                   ...it.plugins.map(id => ({ kind: 'plugin', id, inst: instPlug[id], src: srcPlug[id] }))];
    const have = comps.filter(c => c.inst);
    const hosts = c => (availPack[c.id]?.hosts || []);
    // 状态还没取到（首次打开、导览进行中轮询暂停）时不判停用，免得误显示「已停用」
    const packOn = c => !state || hosts(c).every(h => state.platforms.some(p => p.host === h && p.enabled));
    return { ...it, comps, installed: have.length > 0, missing: comps.filter(c => !c.inst && c.src),
      enabled: have.every(c => c.kind === 'plugin' ? c.inst.enabled : packOn(c)),
      updates: have.filter(c => c.src && newer(c.src.version, c.inst.version)),
      // 场景：远端索引 + 已装版本自带的（远端还没发布的内置场景也要有），按 id 去重
      recipes: it.packs.flatMap(id => [...(availPack[id]?.recipes || []), ...(instPack[id]?.recipes || [])])
        .filter((r, i, a) => a.findIndex(x => x.id === r.id) === i) };
  }).filter(it => it.installed || it.missing.length);
}
// 清单外的插件 / 平台包（社区包、第三方商店插件）：只在「设置 → 开发者」里出现，沿用原来的单项卡片
function mkCard(it) {
    const busy = mkBusy === it.id;
    const [st, cls] = busy ? ['处理中…', 'on busy'] : !it.installed ? ['', ''] : it.updates.length ? ['有新版本', 'warn']
      : it.missing.length ? ['未完整安装', 'bad'] : it.enabled ? ['已启用', 'on'] : ['已停用', ''];
    const status = st ? `<span class="stt ${cls}">${st}</span>` : '';
    // 微信本地的开关与同步放在卡片的「设置」弹窗里（不放设置页）
    const wxRow = it.id === 'wechat-local' && it.installed ? `<div class="mk-rec"><span class="lbl">同步</span>
        <span class="nm">${esc(wxStatus ? !wxStatus.enabled ? '未开启' : wxStatus.last_sync ? '上次 ' + fmtAgo(+wxStatus.last_sync) : '尚未同步' : '')}</span>
        <button class="mini" onclick="wxOpen()">设置</button></div>` : '';
    // 微信聊天记录：在微信里多选消息 → 转发 → 其他应用，导出的 ZIP（或里面的 聊天记录.txt）从这里导入
    const wcRow = it.id === 'wechat-chat' && it.installed && !stHere() ? `<div class="mk-rec"><span class="lbl">导入</span>
        <span class="nm">在微信中多选消息 → 转发 → 其他应用，导出 ZIP</span>
        <button class="mini pri" onclick="wcImport()">导入</button></div>` : '';
    return `<div class="card mk-card${it.installed && !it.enabled ? ' off' : ''}">
      <div class="mk-top">
        <div class="mk-icon" aria-hidden="true" translate="no">${esc(letterOf(it))}</div>
        <div class="mk-id"><div class="mk-name" translate="no">${esc(L(it.name))}</div></div>
        <button class="ghost mk-fb" onclick="fbOpen(${jsq(it.id)})">反馈</button>
      </div>
      <div class="mk-rows"><div class="mk-desc" translate="no" title="${esc(L(it.desc))}">${esc(L(it.desc))}</div>${wxRow}${wcRow}</div>
      <div class="mk-foot">
        ${status}
        <div class="acts">${busy ? '' : !it.installed ? `<button class="mini pri" onclick="mkInstall(${jsq(it.id)})">安装</button>`
          : `${it.updates.length || it.missing.length ? `<button class="mini pri" onclick="mkInstall(${jsq(it.id)})">${it.updates.length ? '更新' : '补全'}</button>` : ''}
             <button class="mini${it.enabled ? '' : ' pri'}" onclick="mkToggle(${jsq(it.id)},${!it.enabled})">${it.enabled ? '停用' : '启用'}</button>
             <button class="mini danger" onclick="mkUninstall(${jsq(it.id)})">卸载</button>`}</div>
      </div></div>`;
}
// 平台需求信号：第一次打开「发现」时问一次；要发的内容原样给用户看
// 平台需求信号：第一次打开「发现」时问；是页面顶上一条横幅，要发的内容写成人话
let sigLater = false;
async function signalAsk() {
  const s = await req('/api/signal').catch(() => null);
  if (!s || s.consent || sigLater) return;
  const p = s.payload || {};
  put($('sigWhat'), [
    L([`已连接的平台（${(p.connected || []).length} 个）：`, `Connected platforms (${(p.connected || []).length}): `]) + ((p.connected || []).map(platName).join(L(['、', ', '])) || L(['无', 'none'])),
    L([`「发现」中已开启的网站（${(p.discovered || []).length} 个）：`, `Sites on in Discovery (${(p.discovered || []).length}): `]) + ((p.discovered || []).join(L(['、', ', '])) || L(['无', 'none'])),
    L([`版本 ${p.app_version || ''} 与随机安装编号（仅去重，不关联账号）`, `Version ${p.app_version || ''} and a random install ID (dedupe only, not tied to any account)`]),
  ].map(x => `<div translate="no">${esc(x)}</div>`).join(''));
  $('sigBanner').hidden = false;
}
async function sigAnswer(ok) {
  const r = await post('/api/signal', { consent: ok });
  if (r.error) return toast(r.error);
  $('sigBanner').hidden = true;
  toast(ok ? L(['已同意 · 可在「设置 → 关于 → 高级接口」更改', 'On · change it under Settings → About → Advanced interfaces']) : L(['已设为不发送 · 可在「设置 → 关于 → 高级接口」更改', 'Won’t send · change it under Settings → About → Advanced interfaces']));
}
async function signalRow() {
  const s = await req('/api/signal').catch(() => null);
  if (!s) return;
  const on = s.consent === 'yes';
  put($('sigAct'), dvaSw(on, `postT('/api/signal',{consent:${!on}}).then(signalRow)`));
}
// again：平台页每次重画时调（只重画清单之外的插件），不再取信号（原来展开后每 3 秒取一次 /api/signal）
function devOpen(again) {
  if (!again) signalRow();
  if (!market) return loadMarket().then(ok => { if (ok && market) devOpen(again); });
  const ex = mkItems().filter(it => /^(pack|plugin):/.test(it.id));
  $('rowDevEx').hidden = !ex.length;
  put($('devExtras'), ex.map(mkCard).join(''));
}
// 来源的清单在「设置 › 采集」；点进去是这一个来源的功能开关、最近记下与卸载
let pfCur = null, pfBack = '';
const srcOpen = () => { pfCur = null; pfBack = ''; tab('mk'); };
let sampleSeq=0;
// 平台详情里直接列最近记下的几条。一个平台可能分几处存（公众号、视频号、微信本机），合起来按时间排
let pfRows=null, pfWant='';
async function pfRecent(id){
  const generation=teamPageGeneration,seq=++sampleSeq;
  // 刚打开应用时来源列表还空着（轮询每 10 秒才取一次），当场取一次
  if(!sideSources.length){const r=await req('/api/products?size=1').catch(()=>null);if(r?.sources){renderSideSrc(r.sources);sideAt=Date.now();}}
  const plats=[...new Set(sideSources.filter(s=>s.n&&s.platform&&(catOf(s.platform)||catOf(s.plugin))?.id===id).map(s=>s.platform))];
  const got=await Promise.all((plats.length?plats:[id]).map(p=>req('/api/find?platform='+encodeURIComponent(p)+'&q=&page=1').catch(()=>null)));
  if(seq!==sampleSeq||generation!==teamPageGeneration||view!=='mk'||id!==pfCur)return;
  pfRows={id,bad:got.every(r=>!r),rows:got.flatMap(r=>r||[]).sort((a,b)=>(b.time||0)-(a.time||0)).slice(0,8)};
  renderMarket();
}
const pfRecentHtml=id=>pfRows?.id!==id?`<div class="empty">${L(['读取中…','Loading…'])}</div>`:
  pfRows.bad?`<div class="empty">${L(['读取失败','Read failed'])} <button class="mini" onclick="pfRecent(${jsq(id)})">${L(['重试','Retry'])}</button></div>`:
  pfRows.rows.map(x=>`<button type="button" class="pf-rec" onclick="homeOpen('entity',${jsq(x.platform)},${jsq(x.kind)},${jsq(x.id)})">${appIco(appOf(x.platform,x.kind),'sm')}<b translate="no">${wxEmo(esc(x.title||kindName(x.kind)))}</b><small translate="no">${esc([x.author,x.time&&fmtAgo(x.time)].filter(Boolean).join(' · '))}</small></button>`).join('')||
  `<div class="empty">${L(['暂无记录','Nothing yet'])}</div>`;
function pfGo(id) {
  pfCur = id; pfWant = '';
  if (pfFind(id)?.parts.some(m => m.local === 'wechat-chat') && !stState) stLoad();
  tab('mk');
}
function catalogArchives(){
  // 只读历史单列。别把旧插件的记录计入当前能接入的平台。
  const live=new Set(PLATS.platforms.map(p=>p.id));
  return sideSources.filter(x=>x.n&&x.kind==='record'&&!live.has(x.platform)&&!live.has(catOf(x.platform)?.id));
}
// 来源清单：一行一个，写已记下多少、近 14 天每天新进多少；只有一项的直接开关，有几项的进去分别开（一个总开关会把原来关着的也打开）
function srcList() {
  const inst = PLATS.platforms.filter(p => p.installed), why = new Map(pfAttention(inst).map(a => [a.p.id, a.why])), all = [...inst].sort((a, b) => why.has(b.id) - why.has(a.id) || pfN(b) - pfN(a)).concat(PLATS.platforms.filter(p => !p.installed));
  $('mkTitle').textContent = L(['来源', 'Sources']); $('mkN').textContent = inst.length;
  put($('mkDetR'), agMore(`<button class="ghost" onclick="loadMarket(true)">${L(['检查更新', 'Check for updates'])}</button><button class="ghost" onclick="tab('sc');scGo('scCap',false,'diagnose',true)">${L(['采集诊断', 'Capture diagnostics'])}</button>`)
    + `<button type="button" class="btn-ok" onclick="flRemoteLoad(true);drOpen('drFollowMgr')">${L(['管理关注', 'Follows'])}</button>`);
  // 最近记下的是哪条、多久以前（首页那份数据里有）；点了看那一条，点别处进这个来源
  const newest = {};
  for (const x of home?.recent_entities || []) { const k = catOf(x.key)?.id; if (k && !(newest[k]?.ts >= x.ts)) newest[k] = x; }
  const last = x => x ? `<button type="button" class="lk-ls" title="${esc(x.title || '')}" onclick="event.stopPropagation();homeOpen('entity',${jsq(x.key)},${jsq(x.kind)},${jsq(x.id)})"><span translate="no">${wxEmo(esc(x.title || kindName(x.kind)))}</span><small>${fmtAgo(x.ts)}</small></button>` : '<span></span>';
  put($('mkBody'), `<div class="lk-tbl"><div class="lk-tr lk-th sr"><span>${L(['来源', 'Source'])}</span><span>${L(['最近记下', 'Latest'])}</span><span>${L(['已记下', 'Captured'])}</span><span>${L(['近 14 天', '14 days'])}</span><span></span></div>${all.map(p => {
    const on = p.parts.filter(m => m.installed && m.enabled).length, n = pfN(p), go = `pfGo(${jsq(p.id)})`;
    return `<div class="lk-tr sr${p.installed ? '' : ' off'}" role="button" tabindex="0" onclick="${go}" onkeydown="if(event.target===this)keyAct(event,this)"><span class="lk-nm">${pfIco(p)}<b translate="no">${esc(LP(p.name))}</b>${why.has(p.id) ? `<span class="stt bad">${esc(why.get(p.id))}</span>` : ''}</span>${last(newest[p.id])}<span class="lk-n num">${n ? n.toLocaleString() : ''}</span><span>${p.installed ? pfSpark(p) : ''}</span>
      <span class="sr-on" onclick="event.stopPropagation()">${mkBusy === p.id ? `<small>${L(['处理中…', 'Working…'])}</small>` : !p.installed ? `<button type="button" class="ghost-pill" onclick="pfInstall(${jsq(p.id)})">${L(['连接', 'Connect'])}</button>` : p.parts.length > 1 || p.parts[0].local === 'wechat-chat' ? `<button type="button" class="sc-n num" onclick="${go}">${on} / ${p.parts.length}</button>` : pfSw(p, p.parts[0])}</span></div>`;
  }).join('')}${catalogArchives().map(x => `<div class="lk-tr sr" role="button" tabindex="0" onclick="sideOpen(${jsq(x.name)})" onkeydown="keyAct(event,this)"><span class="lk-nm">${appIco(appOf(x.platform, x.entity))}<b translate="no">${esc(srcLabel(x))}</b></span><span></span><span class="lk-n num">${x.n.toLocaleString()}</span><span></span><span class="sr-on"><small>${L(['仅历史', 'History only'])}</small></span></div>`).join('')}</div>`);
  gdPlatChecked();   // 上手清单第 2 步：看过来源清单就算确认过
}
function renderMarket() {
  if (PLATS) $('scSrcN').textContent = PLATS.platforms.filter(p => p.installed).length;
  if (market && $('devTools').classList.contains('cur')) devOpen(true);
  if (view !== 'mk') return;
  if (!PLATS) return put($('mkBody'), mkIssue ? '' : `<div class="empty">${L(['读取中…', 'Loading…'])}</div>`);
  const cur = pfFind(pfCur);
  if (!cur) return srcList();
  $('mkN').textContent = '';
  put($('mkTitle'), pfIco(cur) + esc(LP(cur.name)));
  const { busy, one, missing } = pfState(cur), have = cur.parts.filter(m => m.installed).map(m => m.id), chat = /weixin|wechat|telegram|feishu/i.test(cur.id);
  put($('mkDetR'), busy ? '' : !cur.installed ? `<button class="btn-ok" onclick="pfInstall(${jsq(cur.id)})">${L(['连接', 'Connect'])}</button>`
    : (chat ? `<button class="btn-ok" onclick="flRemoteLoad(true);drOpen('drFollowMgr')">${W('管理关注','Follows')}</button>` : '')
      + (!cur.enabled ? `<button class="btn-ok" onclick="document.querySelector('#mkBody .track')?.click()">${L(['重新连接', 'Reconnect'])}</button>` : '')
      + (cur.updates.length || missing ? `<button class="btn-ok" onclick='pfInstall(${jsq(cur.id)},${JSON.stringify(missing ? [one.id] : have)})'>${missing ? L(['补全', 'Repair']) : L(['更新', 'Update'])}</button>` : '')
      + wkMore(`<button class="ghost" onclick="fbOpen(${jsq(cur.id)})">${L(['反馈此平台问题', 'Report a problem'])}</button><hr class="wk-hr"><button class="ghost danger-t" onclick="pfUninstall(${jsq(cur.id)})">${L(['卸载平台…', 'Uninstall…'])}</button>`));
  put($('mkBody'), pfDetail(cur));
  // 条数变了（开着这一页时又记下了新的）就再取一次
  const want = cur.installed && !smp ? cur.id + '|' + pfN(cur) : '';
  if (want && want !== pfWant) { pfWant = want; pfRecent(cur.id); }
}
const pfFind = id => PLATS?.platforms.find(p => p.id === id);
// 需要注意的平台：状态异常（识别异常 / 未完整安装 / 有新版本）在前，几天没新内容（同首页提醒 stalls()）在后
function pfAttention(inst) {
  const st = home && !smp ? stalls() : [], out = [];
  for (const p of inst) {
    const { st: s, cls } = pfState(p), stall = st.find(x => x.pf === p.id);
    if (cls === 'bad' || cls === 'warn') out.push({ p, why: s, cls });
    else if (stall) out.push({ p, why: L([`${stall.days} 天未采集到新内容`, `Nothing new for ${stall.days} days`]), cls: 'warn' });
  }
  return out.sort((a, b) => (a.cls === 'bad' ? 0 : 1) - (b.cls === 'bad' ? 0 : 1));
}
const LP = o => L([o?.zh || '', o?.en || '']);
// 一项的开关：没装的是关着的，打开 = 装上并开启
function pfSw(p, m) {
  const on = m.installed && m.enabled, at = `${jsq(p.id)},${jsq(m.id)}`;
  const go = !m.installed ? `pfInstall(${jsq(p.id)},[${jsq(m.id)}])` : m.local === 'mail' ? `mlToggle(${at},${!on})` : m.local === 'files' ? `fiToggle(${at},${!on})`
    : m.local === 'http' ? `hcToggle(${at},${jsq((m.packs || [])[0] || '')},${!on})` : `pfPart(${at},${!on})`;
  return `<span class="track${on ? ' on' : ''}" role="switch" aria-checked="${on}" aria-label="${esc(LP(m.name))}" tabindex="0" title="${on ? '已开启，点击关闭' : '已关闭，点击开启'}"
         onclick="${go}" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>`;
}
// 模块行：都是开关（没装的是关着的开关，打开 = 装上并开启，别一处按钮一处开关）；
// 导出导入 → 导入；微信本机数据开着时给查看入口（查看收藏 / 看聊天记录）
function pfMod(p, m) {
  const more = m.local === 'mail' ? ['mlOpen()', '设置'] : m.local === 'files' ? ['fiOpen()', '设置'] : m.local === 'http' ? [`hcOpen(${jsq((m.packs || [])[0] || '')})`, '设置'] : m.local === 'feishu' ? ['fsOpen()', '设置']
    : m.local === 'wechat-local' && m.enabled ? m.scope === 'favorites' ? ['wxFavView()', L(['看收藏', 'View favorites'])] : ['wxOpen()', L(['看聊天记录', 'View chats'])] : null;
  const ctl = !m.installed ? pfSw(p, m) : m.local === 'wechat-chat' ? (stHere() ? '' : `<button class="mini" onclick="wcImport()">导入</button>`)
    : (more ? `<button class="mini" onclick="${more[0]}">${more[1]}</button>` : '') + pfSw(p, m);
  const fwd = L(['在微信转发菜单里显示囤囤鼠', 'Show Nuttle in WeChat’s Forward menu']);
  return `<div class="mk-mod${m.installed && m.enabled ? '' : ' off'}"><div class="nm"><b translate="no">${esc(LP(m.name))}</b></div><div class="acts">${ctl}</div></div>`
    + (m.local === 'wechat-chat' && m.installed && stState?.supported !== false ? `<div class="mk-mod${stState?.here ? '' : ' off'}" title="${esc(L(['在微信中多选消息 → 转发 → 「其他应用」，列表中显示囤囤鼠', 'In WeChat: select messages → Forward → “Other apps”, and Nuttle is in the list']))}"><div class="nm"><b>${fwd}</b></div><div class="acts"><span class="track${stState?.here ? ' on' : ''}" role="switch" aria-checked="${!!stState?.here}" aria-label="${fwd}" tabindex="0" onclick="stOpen()" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span></div></div>` : '');
}
function pfState(p) {
  const busy = mkBusy === p.id, single = p.parts.length === 1 && !p.parts[0].local, one = p.parts[0];
  const missing = single && p.installed && !one.installed;
  const [st, cls] = busy ? [L(['处理中…','Working…']), 'on busy'] : !p.installed ? ['', ''] : p.parts.some(m => m.warn) ? [L(['识别异常','Recognition problem']), 'bad'] : p.enabled && srcIssues().some(x => x.pf === p.id) ? [L(['连接异常','Connection problem']), 'bad'] : p.updates.length ? [L(['有新版本','Update available']), 'warn']
    : missing ? [L(['未完整安装','Incomplete installation']), 'bad'] : p.enabled ? [L(['已启用','Enabled']), 'on'] : [L(['已停用','Disabled']), ''];
  return { busy, single, one, missing, st, cls };
}
const pfLetter = p => LANG === 'en' ? [...p.name.en][0].toUpperCase() : p.letter;
// 平台图标：品牌标志，没有标志的写一个字（同「最近记下」）
const pfIco = (p, cls) => appIco({ ...appOf(p.id === 'weixin' ? 'wechat-chat' : p.id), t: pfLetter(p) }, cls);
// 条数和侧栏「我的数据」用同一个口径：这个平台在「数据」页里能打开的各来源加起来；
// 侧栏数据还没到时先用服务端计数
const pfN = p => smp?.g === 'g3' ? p.counts?.entities || 0 : sideSources.length ? sideSources.filter(s => s.kind !== 'product' && (catOf(s.platform) || catOf(s.plugin))?.id === p.id).reduce((a, s) => a + s.n, 0)
  : (p.counts?.entities || 0) + (p.counts?.resources || 0);
// 近 14 天每天新进多少；14 天都没有就不画
function pfSpark(p) {
  const d = p.days || [], max = Math.max(0, ...d);
  return max ? `<span class="pf-spark" title="${esc(L([`近 14 天新增 ${d.reduce((a, n) => a + n, 0).toLocaleString()} 条`, `${d.reduce((a, n) => a + n, 0).toLocaleString()} new in 14 days`]))}">${d.map(n => `<i style="height:${n ? Math.max(12, 100 * n / max) : 4}%;background:${n ? 'var(--brand-bright)' : 'var(--line)'}"></i>`).join('')}</span>`
    : '';
}
// 详情：一个平台的全部模块（只有一个模块的平台也列出来，开关就在这一行）、连接 / 更新 / 卸载。
// 平台卡只管装和开：「可以让 AI 做的事」挪到设置 → 囤囤鼠 MCP（renderRecipes）
function pfDetail(p) {
  const { single, st } = pfState(p), d = p.days || [], today = d.at(-1) || 0, sum = d.reduce((a, n) => a + n, 0);
  const word = !p.installed ? L(['未连接', 'Not connected']) : !p.enabled ? L(['已暂停', 'Paused']) : st && st !== L(['已启用','Enabled']) ? esc(st) : L(['运行中', 'Running']);
  return `<div class="lk-h">${word}${p.installed ? `<span class="num">${L([`今日 ${today.toLocaleString()} · 近 14 天 ${sum.toLocaleString()}`, `${today.toLocaleString()} today · ${sum.toLocaleString()} in 14 days`])}</span><span class="grow"></span>${pfSpark(p)}` : ''}</div>
    <p class="mk-desc" translate="no">${esc(LP(p.desc))}</p>${p.installed || !single ? p.parts.map(m => pfMod(p, m)).join('') : ''}
    ${p.installed && !smp ? `<div class="lk-h">${L(['最近记下', 'Just saved'])}<span class="grow"></span><span class="pf-data">${pfDataLinks(p)}</span></div>${pfRecentHtml(p.id)}` : ''}`;
}
// 已采集的内容（UX79-05）：按数据页的来源列出这个平台各有几条，点了进数据页那个来源。
// 数取自同一份来源列表（与卡上 pfN 同口径），点进去看到的数对得上；多来源各列一项。微信本机的聊天 / 收藏在模块行已有「看聊天记录 / 看收藏」，不重复
function pfDataLinks(p) {
  const ss = sideSources.filter(s => s.kind !== 'product' && s.n && s.platform !== 'wechat-local' && (catOf(s.platform) || catOf(s.plugin))?.id === p.id).sort((a, b) => b.n - a.n);
  const one = ss.length === 1;
  return ss.map(s => `<a class="olink" role="button" tabindex="0" onclick="sideOpen(${jsq(s.name)})" onkeydown="keyAct(event,this)" translate="no">${esc(one ? L(['已采集', 'Collected']) : srcLabel(s))} ${L([`${s.n.toLocaleString()} 条`, `${s.n.toLocaleString()} items`])} ›</a>`).join('');
}
async function pfAfter() { mkBusy = ''; await loadPlatforms(); renderMarket(); poll(); }
// 连接平台（parts 不传 = 全部不带风险说明的模块）；带风险说明的模块先确认
function catalogChoose(p) {
  const dialog=$('catalogConnect'), choices=$('catalogChoices'), save=$('catalogSave'), gen=teamPageGeneration;
  $('catalogConnectTitle').textContent=L(['选择要连接的功能','Choose features'])+' · '+LP(p.name);
  $('catalogConnectHint').textContent=L(['只启用勾选的功能。授权范围和风险见各项说明。','Only selected features will be enabled. Check the scope of each one.']);
  $('catalogCancel').textContent=L(['取消','Cancel']);
  save.textContent=L(['连接','Connect']);
  choices.innerHTML=p.parts.map((m,i)=>`<label><input type="checkbox" value="${i}" ${p.parts.length===1?'checked':''}><span><b>${esc(LP(m.name))}</b><small>${esc(LP(m.desc))}</small>${m.risk?`<small class="danger-t">${esc(LP(m.risk))}</small>`:''}</span></label>`).join('');
  const picked=()=>[...choices.querySelectorAll('input:checked')].map(el=>p.parts[+el.value].id);
  choices.onchange=()=>save.disabled=!picked().length;
  choices.onchange();
  save.onclick=()=>{
    if(gen!==teamPageGeneration || mkBusy || !picked().length)return;
    dialog.close();pfInstall(p.id,picked());
  };
  dialog.showModal();
}
async function pfInstall(id, parts) {
  const p = pfFind(id);
  if (!p) return;
  if(!parts && !p.installed && p.parts.length)return catalogChoose(p);
  const generation=teamPageGeneration;
  const risky = (parts || []).map(pid => p.parts.find(m => m.id === pid)).filter(m => m?.risk);
  if (risky.length) {
    if (await ask({ title: `开启「${LP(risky[0].name)}」？`, input: false, ok: '开启', msg: risky.map(m=>LP(m.name)+' · '+LP(m.risk)).join('\n') }) === null) return;
  }   // 没有风险的平台点了就连（可随时断开，不再先弹一遍卡片说明）
  if (generation!==teamPageGeneration || mkBusy) return;
  mkBusy = id; renderMarket();
  const r = await post('/api/platforms/install', parts ? { id, parts } : { id }).catch(e=>({error:e.message}));
  if(generation!==teamPageGeneration){mkBusy='';return;}
  toast(r.error || (p.installed ? L([`「${LP(p.name)}」已更新`, `${LP(p.name)} updated`]) : L([`已连接「${LP(p.name)}」· 数据只存本机`, `${LP(p.name)} connected — data stays on this computer`])));
  await pfAfter();
  if(!r.error && !p.installed && generation===teamPageGeneration)
    toast(L(['已连接，可在来源设置中调整功能','Connected. Adjust features in source settings.']),{label:L(['撤销','Undo']),run:()=>{if(generation===teamPageGeneration && pfFind(id)?.installed)pfUninstall(id);}});
  if (!r.error && parts?.some(pid => p.parts.find(m => m.id === pid)?.scope === 'favorites')) wxFavRead();
}
// 关「聊天与群聊」会删读进囤囤鼠的会话与消息（平台页、弹窗、卸载同一个规则）：先说清删多少
async function wxChatsOffOk(title, extra = '', ok = L(['关闭', 'Turn off'])) {
  const status = await req('/api/wechat-local').catch(() => null);
  if (!status?.stored) {
    toast(L(['暂时无法核对聊天副本，可重试', 'Could not check chat copies. Try again.']));
    return false;
  }
  const n = status.stored, quotes = status.linked_quotes || 0;
  // 没有可删的：关开关不用问；卸载这类本来就要确认的照常问
  if (!n.chats && !n.messages && !quotes) return !extra || await ask({ title, msg: extra, input: false, ok }) !== null;
  return await ask({ title, input: false, ok, danger: true, msg: (extra ? extra + '\n\n' : '') + L([
    `将删除本机保存的 ${n.chats} 个会话和 ${n.messages} 条消息副本，并清除事项中的 ${quotes} 条微信原话摘录。事项、手写备注、收藏和微信里的消息会保留。`,
    `This removes local copies of ${n.chats} chats and ${n.messages} messages, including ${quotes} linked quotes in tasks. Your tasks, notes, favorites and original WeChat messages will stay intact.`]) }) !== null;
}
async function pfPart(id, part, on) {
  const m = pfFind(id)?.parts.find(x => x.id === part);
  if (on && m?.risk && await ask({ title: `开启「${LP(m.name)}」？`, input: false, ok: '开启', msg: LP(m.risk) }) === null) return renderMarket();
  if (!on && m?.local === 'wechat-local' && m.scope !== 'favorites' && !await wxChatsOffOk(L([`关闭「${LP(m.name)}」？`, `Turn off “${LP(m.name)}”?`]))) return renderMarket();
  const r = await post('/api/platforms/part', { id, part, enabled: on });
  if (r.error) toast(r.error);
  await pfAfter();
  if (on && !r.error && m?.scope === 'favorites') wxFavRead();
}
async function pfUninstall(id) {
  const p = pfFind(id);
  const title = `卸载「${LP(p.name)}」？`, kept = '已采集的数据与已下载的视频均保留';
  if (p.parts.some(m => m.local === 'wechat-local' && m.scope !== 'favorites') ? !await wxChatsOffOk(title, kept, '卸载')
    : await ask({ title, msg: kept, input: false, ok: '卸载', danger: true }) === null) return;
  mkBusy = id; renderMarket();
  const r = await post('/api/platforms/uninstall', { id });
  toast(r.error || `已卸载「${LP(p.name)}」`);
  await pfAfter();
}
// AI 的申请：批准即执行，驳回就结束
async function apDecide(id, approve, btn) {
  btn.disabled = true; if (!btn.matches('.lk-ck')) btn.textContent = W('处理中…','Working…');
  const r = await post('/api/approvals/decide', { id, approve });
  const a = r.approval;
  toast(r.error || (a.state === 'failed' ? W('未完成：','Not done: ') + a.note : !approve ? W('已驳回','Declined') : a.action === 'visit' ? W('已在浏览器打开','Opened in your browser') : W('已批准','Approved')));
  await loadPlatforms(); loadHome();
}
const mkFind = id => mkItems().find(i => i.id === id);
// ── 反馈：每个平台一个入口；先存本机，联网后推到反馈服务器 ──
let fbFor = null, fbKind = 'request', fbDiagData = null, fbN = 0;
const FB_HINT = {
  request: ['例：记录 Reddit 帖子的投票变化', 'e.g. record vote changes on Reddit posts'],
  problem: ['在哪个页面、做了什么、看到什么', 'Which page, what you did, what you saw'],
};
function fbKindSet(k) {
  fbKind = k;
  document.querySelectorAll('#fbKind button').forEach(b => b.classList.toggle('act', b.dataset.k === k));
  $('fbText').placeholder = L(FB_HINT[k]);
  if (k === 'problem' && !$('fbDiag').checked) { $('fbDiag').checked = true; fbDiagShow(); }
}
function fbOpen(id, name) {
  // 不是平台的功能（如多设备同步）带上名字，反馈照样记在这个 id 下
  const it = mkFind(id) || (name ? { id, name } : null);
  if (!it) return;
  fbFor = it; fbDiagData = null; fbN++;   // 每打开一次换编号：旧的诊断 / 提交结果不落到新表单（84A）
  $('fbTitle').textContent = `反馈 · ${L(it.name)}`;
  $('fbText').value = ''; $('fbContact').value = ''; $('fbNote').textContent = '';
  $('fbDiag').checked = false; $('fbDiagView').hidden = true;
  fbKindSet('request');
  dlgFb.showModal();
  setTimeout(() => $('fbText').focus(), 30);
}
// 诊断信息（84A）：错误不当成诊断（原来出错的返回体也被当作诊断附上）；结果只用于发起它的那张反馈表单
async function fbDiagShow() {
  const on = $('fbDiag').checked;
  $('fbDiagView').hidden = !on;
  if (!on || !fbFor) return null;
  const comps = fbFor.comps || [], n = fbN;
  let r;
  try { r = await post('/api/feedback/diag', { platform: fbFor.id, packs: comps.filter(c => c.kind === 'pack').map(c => c.id), plugins: comps.filter(c => c.kind === 'plugin').map(c => c.id) }); } catch (e) { r = { error: e.message }; }
  if (n !== fbN) return null;
  if (r.error) { fbDiagData = null; $('fbDiagView').textContent = L([`诊断信息获取失败：${r.error}`, `Couldn’t collect diagnostics: ${r.error}`]); return null; }
  fbDiagData = r;
  $('fbDiagView').textContent = JSON.stringify(fbDiagData, null, 2);
  return r;
}
// 我提交过的反馈：打开时向服务器取回处理状态与回复；看过之后回复不再算新的
function fbMineOpen() { fbMineLoad(); if (!dlgFbMine.open) dlgFbMine.showModal(); }
// 读取：失败在弹窗里写原因 + 重试（只重读，不重发）；有上次内容就留着并标「未能更新」
let fbMine = null, fbMineSeq = 0;
async function fbMineLoad() {
  const seq = ++fbMineSeq;
  if (!fbMine) put($('fbMineBody'), `<span class="sub">${L(['读取中…', 'Loading…'])}</span>`);
  let r;
  try { r = await req('/api/feedback?seen=1'); } catch (e) { r = { error: e.message }; }
  if (seq !== fbMineSeq) return;
  const retry = `<a class="olink" role="button" tabindex="0" onclick="fbMineLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  if (r?.error || !r?.items) {
    const e = r?.error || L(['读取失败', 'Failed to load']);
    if (!fbMine) return put($('fbMineBody'), `<div class="wk-err" role="alert">${L(['无法读取我的反馈：', 'Couldn’t load your feedback: '])}${esc(e)} · ${retry}</div>`);
    return fbMineRender(fbMine, `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(e)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>`);
  }
  fbMine = r;
  if (home) { home.feedback_unread = 0; renderTodo(); }
  fbMineRender(r, '');
}
function fbMineRender(r, banner) {
  const st = f => f.status === 'pending' ? `<span class="stt warn">${L(['待发送', 'Pending'])}</span>`
    : f.status === 'failed' ? `<span class="stt bad" title="${esc(f.last_error || '')}">${L(['发送失败', 'Failed'])}</span>`
    : `<span class="stt${f.reply ? ' on' : ''}">${esc(f.server_status || L(['已送达', 'Delivered']))}</span>`;
  put($('fbMineBody'), banner + (r.items.length ? `<div class="mini-list">${r.items.map(f => {
    const c = CATALOG.find(c => c.id === f.platform);
    return `<div class="it"><div style="min-width:0"><div class="tt" translate="no" title="${esc(f.text)}">${esc(f.text)}</div>
      <div class="mt">${esc(c ? L(c.name) : f.platform)} · ${L(f.kind === 'problem' ? ['问题', 'Problem'] : ['需求', 'Request'])} · ${fmtAgo(f.created)} · ${st(f)}</div>
      ${f.reply ? `<div class="fb-reply${f.reply_seen ? '' : ' new'}" translate="no"><b>${L(['回复', 'Reply'])}</b>${f.replied_at ? ` <span class="sub">${fmtAgo(f.replied_at)}</span>` : ''}<br>${esc(f.reply)}</div>` : ''}</div></div>`;
  }).join('')}</div>` : dsNone('chat', L(['暂无反馈', 'No feedback yet']))));
}
// 提交：准备诊断也算提交的一部分——在第一个 await 之前就上锁（原来诊断慢时双击会发两条）；
// 提交时冻结平台 / 类型 / 文字 / 联系方式 / 要不要诊断；诊断没取到就不发、写清楚；失败原文留着；另开了表单，旧结果只提示
let fbBusy = false;
async function fbSend() {
  if (fbBusy) return;
  const text = $('fbText').value.trim();
  if (!text) { $('fbText').focus(); $('fbNote').textContent = '先填写内容'; return; }
  fbBusy = true; $('fbOk').disabled = true;
  const n = fbN, snap = { platform: fbFor.id, kind: fbKind, text, contact: $('fbContact').value.trim() }, wantDiag = $('fbDiag').checked;
  $('fbNote').textContent = '';
  try {
    let diag = null;
    if (wantDiag) {
      diag = fbDiagData || await fbDiagShow();
      if (n !== fbN) return;
      if (!diag) { $('fbNote').textContent = L(['诊断信息读取失败，反馈尚未发送：可再次发送，或取消勾选诊断后发送', 'Diagnostics failed, so nothing was sent: send again to retry, or untick diagnostics']); return; }
    }
    let r;
    try { r = await post('/api/feedback', { ...snap, diag }); } catch (e) { r = { error: e.message }; }
    if (n !== fbN || !dlgFb.open) return toast(r.error ? L([`上一条反馈未发出：${r.error}`, `The previous feedback wasn’t sent: ${r.error}`]) : L(['上一条反馈已提交', 'The previous feedback was submitted']));
    if (r.error) { $('fbNote').textContent = L([`未发出：${r.error}`, `Not sent: ${r.error}`]); return; }   // 原文留着，可再点发送
    dlgFb.close();
    toast(r.push && r.push.sent ? '反馈已发送' : '已存本机，联网后自动发送');
  } finally { fbBusy = false; $('fbOk').disabled = false; }
}
// 安装 / 更新 / 补全：装上缺的、更新旧的；安装前用一句白话说明会做什么
async function mkInstall(id) {
  const it = mkFind(id);
  if (!it) return;
  if (!it.installed) {
    const modifies = it.comps.some(c => c.kind === 'plugin' && (c.src?.sensitive || []).length);
    const ok = await ask({ title: W(`安装「${L(it.name)}」？`,`Install ${L(it.name)}?`), input: false, ok: W('安装','Install'),
      msg: L(it.desc)+'\n\n'+W('浏览该平台时，囤囤鼠识别其中的数据与视频，仅保存在本机','While you browse this platform, Nuttle recognises its data and videos and keeps them on this computer.')+(modifies ? '\n'+W('需读取并修改该平台网页','It reads and changes pages of this platform') : '') });
    if (ok === null) return;
  }
  mkBusy = id; renderMarket();
  try {
    for (const c of [...it.missing, ...it.updates]) {
      const r = c.kind === 'pack' ? await post('/api/market/install', { id: c.id })
        : await post('/api/plugins/install', c.src?.bundled ? { bundled: c.id } : { store: c.id });
      if (r.error) { toast(r.error); break; }
    }
  } finally { mkBusy = ''; }
  toast(L([`「${L(it.name)}」已${it.installed ? '更新' : '安装'}${(it.plugins || []).length ? '；开启系统代理后，浏览该平台即可采集' : ''}`, `${L(it.name)} ${it.installed ? 'updated' : 'installed'}${(it.plugins || []).length ? '. Turn on the system proxy, then browse the platform to capture' : ''}`]));
  await loadMarket(); poll();
}
async function mkToggle(id, enabled) {
  const it = mkFind(id);
  for (const c of it.comps.filter(c => c.inst)) {
    if (c.kind === 'plugin') await postT('/api/plugins/toggle', { id: c.id, enabled });
    else for (const host of (market.available || []).find(p => p.id === c.id)?.hosts || []) await postT('/api/platform', { host, enabled });
  }
  await poll(); loadMarket();
}
async function mkUninstall(id) {
  const it = mkFind(id);
  if (await ask({ title: `卸载「${L(it.name)}」？`, msg: '已采集的数据与已下载的视频均保留', input: false, ok: '卸载', danger: true }) === null) return;
  mkBusy = id; renderMarket();
  let bad = '';
  try {
    for (const c of it.comps.filter(c => c.inst)) {
      const calls = c.kind === 'plugin' ? [['/api/plugins', { id: c.id }, 'DELETE']]
        : [['/api/market/uninstall', { id: c.id }], ...((market.available || []).find(p => p.id === c.id)?.hosts || []).map(host => ['/api/platform', { host }, 'DELETE'])];
      for (const a of calls) bad ||= (await post(...a)).error || '';
    }
  } finally { mkBusy = ''; }
  toast(bad ? '✗ ' + bad : `已卸载「${L(it.name)}」`);
  await loadMarket(); poll();
}
// 「数据」表里点行（不点按钮）打开详情
document.addEventListener('click', e => {
  const tr = e.target.closest('#prBody tr.clickrow, #prList .pr-it[data-i]');   // 内容视图的行同样点开详情
  if (!tr || e.target.closest('button,a,input,nt-select')) return;
  if (ndsRecordClick(tr,e)) return;
  ndsOpenRecord(tr);
});
function ndsOpenRecord(tr, position) {
  const generation=teamPageGeneration, box=$('viewPr');
  const anchor=prAnchor={...tr.dataset,top:box.scrollTop,offset:tr.getBoundingClientRect().top,page:pagePr,cond:JSON.stringify(prCond())};
  // The same list can be repainted or another record selected while the full source loads.
  const selection=ndsReader?.nodes[ndsReader.idx]===tr?ndsReader.request:null;
  const active=()=>generation===teamPageGeneration && prAnchor===anchor && view==='pr' &&
    pagePr===anchor.page && JSON.stringify(prCond())===anchor.cond && (!selection||ndsReader?.request===selection);
  const failed=()=>{if(selection&&active())ndsReader.unavailable?.();};
  openThread({platform:anchor.p,kind:anchor.k,id:anchor.i},null,active,failed).then(()=>{
    if(active()&&dlgThread.open&&typeof position==='function')position();
  }).finally(()=>{
    if(prAnchor!==anchor||view!=='pr'||dlgThread.open||dlgWx.open)return;
    if(active())prRestoreAnchor();else prAnchor=null;
  });
}
