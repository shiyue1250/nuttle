// ── 数据页内容视图（对照）：日常是「找到一条、读懂、回原文」——
//    默认一行一条：完整标题 + 摘要 + 作者 / 发布时间 / 少量互动；全部字段、列筛选与排序在「表格」里。两种视图同一个结果集（同一次取数）
let prView = (() => { try { return localStorage.getItem('prView') || 'list'; } catch { return 'list'; } })(), prKwT = 0;
function prSetView(v) { prView = v; try { localStorage.setItem('prView', v); } catch {} render(); prHdSync(); $('prV-' + v)?.focus(); }
// 视图 / 筛选、趋势两个展开开关（记住开合）；改过的视图、收藏写在按钮上，收着也看得到当前条件
const prOpen = (() => { try { return JSON.parse(localStorage.getItem('prPanels') || '{}'); } catch { return {}; } })();
function prPanel(k) { prOpen[k] = !prOpen[k]; try { localStorage.setItem('prPanels', JSON.stringify(prOpen)); } catch { } prHdSync(); }
// 搜索只在要用时占一行；有词就一直留着
function prFind() {
  const b = $('prFind'), on = b.getAttribute('aria-pressed') !== 'true';
  b.setAttribute('aria-pressed', on);
  if (on) { prHdSync(); return $('prKw').focus(); }
  if ($('prKw').value) { $('prKw').value = ''; pagePr = 1; return loadPr(); }
  prHdSync();
}
// 刚记下｜群聊｜下载 共用一条栏；正在下载的条数写在「下载」后面
const recTabs = k => [['pr', W('刚记下', 'Captured')], ['wx', W('群聊', 'Chats')], ['dl', W('下载', 'Downloads') + (state?.downloads_active ? `<span class="num">${state.downloads_active}</span>` : '')]].map(([v, t]) => `<button type="button" aria-pressed="${v === k}" onclick="tab('${v}')">${t}</button>`).join('');
function prHdSync() {
  $('page-pr').classList.toggle('find',!!$('prKw').value||$('prFind').getAttribute('aria-pressed')==='true');
  $('btnFav').textContent=W('只看收藏','Starred only');$('btnFav').setAttribute('aria-pressed',prFav);
  $('prPagePick').textContent=L(['选中本页','Select page']);
  $('prKw').setAttribute('aria-label',W('搜索原文、群名或发言人','Search text, chats or authors'));
  $('prMulti').textContent=W('多选','Select');
  $('cardFlow').hidden = !prOpen.trend;
  $('btnTrend').textContent = prOpen.trend ? L(['收起趋势', 'Hide trend']) : L(['近 14 天趋势', '14-day trend']);
}
// 记下时间（v19）：今天 / 昨天按进库那天筛（同趋势图点柱子），近 7 天按进库时间起点筛；和趋势图点的那一天互斥
function prTimeF(v) {
  const d0 = new Date().setHours(0, 0, 0, 0) / 1000;
  return { today: [{ field: '_first_seen', op: 'day', value: d0, text: L(['今天', 'Today']) }], yday: [{ field: '_first_seen', op: 'day', value: d0 - 86400, text: L(['昨天', 'Yesterday']) }],
    week: [{ field: '_first_seen', op: 'gte', value: d0 - 6 * 86400, text: L(['近 7 天', 'Last 7 days']) }] }[v] || [];
}
function prTimeSet(v) {
  prFilters = [...prFilters.filter(f => f.field !== '_first_seen'), ...prTimeF(v)];
  pagePr = 1; loadPr();
}
function prKwIn() { clearTimeout(prKwT); prKwT = setTimeout(() => { pagePr = 1;  loadPr(); }, 120); }   // 停手 0.12 秒再搜
// 从卡的列里认出标题 / 摘要 / 作者 / 时间 / 封面 / 互动数；认不出标题就不给内容视图（只有表格），不硬套文章列表
function prRoles() {
  const has = c => columns.includes(c), str = c => !['image', 'unix_s', 'int', 'duration_s', 'kind'].includes(colTypes[c]);
  const pick = (names, ok = () => true) => names.find(c => has(c) && ok(c));
  const title = pick(['chat_name', 'title', 'name', 'subject'], str) || pick(['desc','content','text','body'], str) ||
    (prOk?.src==='*'&&products.some(r=>r.chat_name||prBodyText(r,null))?'chat_name':null);
  if (!title) return null;
  return { title, text: pick(['content', 'desc', 'text', 'summary', 'body', 'abstract'], c => str(c) && c !== title),
    author: columns.find(c => /author|nickname|user_?name|creator/.test(c) && str(c)),
    time: pick(['create_time', 'publish_time', 'pub_time']) || columns.find(c => colTypes[c] === 'unix_s'),
    cover: columns.find(c => colTypes[c] === 'image'), nums: columns.filter(c => colTypes[c] === 'int').slice(0, 3) };
}
// 摘要只机械去掉平台的「#…[话题]#」标记（全文与表格原值不动，不生成 AI 摘要）；只剩标签的就不出摘要
const prEmpty = () => {
  const q = prOk?.kw || '', cut = q || prFav || prFilters.length;
  return cut ? dsMiss(q ? L([`没有匹配「${q}」的内容`, `Nothing matches “${q}”`]) : prFav && !prFilters.length ? W('暂无收藏','Nothing starred') : W('没有匹配的内容','No matches'), 'prClear()')
    : dsNone('layers', W('该来源暂无数据','Nothing from this source yet'));
};
function prClear() { prFilters = []; prPj = ''; prFav = false; $('prKw').value = ''; $('prTime').value = ''; pagePr = 1; loadPr(); }
// 预览里不放长网址（邮件的跟踪链接能占满整行）；整条只有网址的照旧显示
const prTeaser = s => { const t = String(s ?? '').replace(/#[^#\n]*?\[话题\]#/g, ' ').replace(/\s+/g, ' ').trim(); return t.replace(/\s?\(https?:\/\/[^\s)]*\)?|https?:\/\/\S{24,}/g, ' ').replace(/\s+/g, ' ').trim() || t; };
// 作者 / 号：公众号认号（biz，显示号名，不认署名），其余平台认作者 id；没有 id 的不给入口
const auOf = (p, r) => p === 'weixin-mp' ? (r.biz ? { id: String(r.biz), name: String(r.account || r.author || r.biz) } : null)
  : r.author_id != null && r.author_id !== '' ? { id: String(r.author_id), name: String(r.author || r.author_id) } : null;
const auLink = (p, k, a) => `<a class="pr-acc" role="button" tabindex="0" title="${esc(L([`看「${a.name}」囤下的全部内容`, `Everything kept from ${a.name}`]))}" onclick="event.stopPropagation();prAuthor(${jsq(p)},${jsq(k)},${jsq(a.id)},${jsq(a.name)})" onkeydown="keyAct(event,this)">${esc(a.name)}</a>`;
async function prAuthor(p, k, id, name) {
  if (!prSrcs.length) prSrcs = (await req('/api/products?source=&page=1&size=1').catch(() => null))?.sources || [];
  const s = prSrcs.find(x => x.platform === p && x.entity === k) || prSrcs.find(x => x.platform === p);
  if (!s) return toast(L(['数据中暂无该平台的内容', 'Nothing from this platform yet']));
  if (dlgThread.open) dlgThread.close();
  prWant = s.name; prFocus = null; pagePr = 1; prSel.clear(); prSort = null; prFav = false; $('prKw').value = '';
  prFilters = [{ field: p === 'weixin-mp' ? 'biz' : 'author_id', op: 'eq', value: id, text: name, author: p, kind: k }];
  if (view === 'pr') loadPr(); else tab('pr');
}
// Keep the table's shared column subset independent of list text and reader freshness.
function prBodyText(r,roles) {
  for(const key of [roles?.text,'content','text','body','desc','summary','abstract']){
    if(!key)continue;
    const value=r[key];
    if(typeof value==='string'&&value.trim())return value.trim();
  }
  return '';
}
// 列表里一条的时间：默认按记下的先后排，就写记下多久了（内容自己的时间放悬停）；换成别的排序时写内容自己的时间
function prWhen(r, col, t) {
  const own = t == null ? '' : (colTypes[col] === 'unix_s' || col === 'create_time' && +t > 1e9 && +t < 1e11) && Number.isFinite(+t) ? fmtAgo(+t) : String(t), kept = !prSort && +r.__last_seen;
  return kept ? { s: fmtAgo(kept), tip: own && W('发布 ', 'Posted ') + own } : { s: own, tip: '' };
}
const PR_ICON = { mail: 'mail', video: 'tri', live: 'circlePlay', message: 'chat', chat: 'chat' }, prGlyph = k => ndsIcon(PR_ICON[k] || 'doc');
// 一条记录在列表和卡片里用的是同一套：标题、正文开头、谁、封面、时间
function prFace(r, ro) {
  const v = c => c && r[c] != null && r[c] !== '' ? r[c] : null, msg = r.__kind === 'message', when = prWhen(r, ro.time, v(ro.time));
  // 没有标题的（纯图笔记等）用正文开头当标题，不露内部编号；群里的一句话，这句话就是标题
  const teaser = prTeaser(prBodyText(r, ro)), own = !msg && v(ro.title), title = String(own || (msg && teaser) || r.chat_name || teaser || r.__id);
  const by = auOf(r.__platform, r)?.name || String(v(ro.author) ?? ''), who = msg ? [by, r.chat_name].filter(Boolean).join(' · ') : by || appOf(r.__platform, r.__kind).name;
  const can = prKey(r);
  return { v, msg, when, teaser, own, title, who, can, sel: can && prSel.has(can), fav: isFav(r.__tags), cov: v(ro.cover) || (typeof r.cover === 'string' && r.cover) };
}
function prItem(r, ro, lbl, dl, hl) {
  const { msg, when, title, who, can, sel, fav, cov } = prFace(r, ro);
  return `<div class="pr-it lk-it data-row${sel ? ' sel' : ''}${hl}" data-p="${esc(r.__platform)}" data-k="${esc(r.__kind)}" data-i="${esc(r.__id)}" tabindex="0" onkeydown="if(event.target===this&&event.key==='Enter')this.click()">`
    + `<button type="button" class="chk-btn${sel ? ' on' : ''}" aria-label="${esc(L(['选中', 'Select']))}" aria-pressed="${!!sel}" ${can ? '' : 'disabled'} onclick="event.stopPropagation();prPick(${jsq(prKey(r))},!this.classList.contains('on'));render()">${sel ? '✓' : ''}</button>`
    + `<div class="data-row-main"><div class="data-row-t${msg ? ' nds-record-teaser' : ''}" translate="no" title="${esc(title.slice(0, 300))}">${wxEmo(esc(title.slice(0, 200)))}</div><div class="data-row-sub" translate="no" title="${esc(appOf(r.__platform, r.__kind).name + ' · ' + kindName(r.__kind))}">${prGlyph(r.__kind)}<span>${esc(who)}</span><time title="${esc(when.tip)}">${esc(when.s)}</time>${r.__registered === true ? `<i title="${W('已登记', 'Linked')}">✓</i>` : ''}${fav ? '<i>★</i>' : ''}</div></div>`
    + (cov ? `<img src="${esc(cimg(cov))}" referrerpolicy="no-referrer" loading="lazy" alt="" onerror="this.remove()">` : '')
    + `<button type="button" class="star-btn${fav ? ' on' : ''}" hidden onclick="event.stopPropagation();toggleTag(${jsq(r.__platform)},${jsq(r.__kind)},${jsq(r.__id)},'收藏',${fav ? 1 : 0})"></button></div>`;
}
// 成品绑定项目与记录的个人引用分开处理。
async function pcGroupProject() {
  const ids=[...pcG.sel];
  if(!ids.length||smp)return;
  const d=abilityStart('',L(['成品归入项目','Assign pieces to a project']));
  try{
    const data=await req('/api/projects');
    if(!abilityLive(d))return;
    $('abilityContent').innerHTML=`<p>${L([`选中 ${ids.length} 份`,`${ids.length} selected`])}</p>
      <nt-select id="pcGroupTarget" aria-label="${L(['项目','Project'])}"><option value="">${L(['选择项目','Choose project'])}</option>${data.projects.map(x=>`<option value="${+x.id}">${esc(x.name)}</option>`).join('')}</nt-select>
      <div class="dv-doc">${ids.map(id=>esc(pc.items.find(x=>x.id===id)?.title||'#'+id)).join('\n')}</div>
      <div class="ability-actions go"><button class="btn-ok" id="pcGroupSave">${L(['归入项目','Assign'])}</button></div>`;
    $('pcGroupSave').onclick=async ev=>{
      const target=+$('pcGroupTarget').value;
      if(!target||!abilityLive(d))return;
      ev.target.disabled=true;
      const failed=[];
      for(const id of ids){
        if(!abilityLive(d))break;
        try{
          const result=await postJ('/api/pieces',{id,project_id:target});
          if(result.error||result.id!==id)throw Error();
          if(abilityLive(d))pcG.sel.delete(id);
        }catch{failed.push(id);}
      }
      if(!abilityLive(d))return;
      $('abilityPanel').close();
      if(failed.length)toast(L([`有 ${failed.length} 份未确认，已保留选择`,`${failed.length} unconfirmed pieces remain selected`]));
      pcLoad();
    };
  }catch(err){if(abilityLive(d))$('abilityAlert').textContent=err.message;}
}

function prCard(r, ro, lbl, dl, hl) {
  const { v, when, teaser, own, title, who, can, sel, fav, cov } = prFace(r, ro);
  const num = x => Number.isFinite(+x) ? Number(x).toLocaleString() : String(x);
  const stat = ro.nums.filter(c => v(c) != null && typeof v(c) !== 'object' && lbl[c]).slice(0, 2).map(c => `${esc(lbl[c])} ${esc(num(v(c)))}`).join(' · ');
  // 没封面的：封面位置放正文开头；这一条没有自己的标题时，下面写是谁的，不把同一句写两遍
  const page = !cov && teaser && (!own || teaser !== title), name = page && !own ? who : title;
  return `<article class="lk-oc pr-it${sel ? ' sel' : ''}${hl}" data-p="${esc(r.__platform)}" data-k="${esc(r.__kind)}" data-i="${esc(r.__id)}" tabindex="0" onkeydown="if(event.target===this&&event.key==='Enter')this.click()"><span class="lk-cv">`
    + (cov ? `<img src="${esc(cimg(cov))}" referrerpolicy="no-referrer" loading="lazy" alt="" onerror="this.remove()">` : page ? lkSheet(teaser.slice(0, 240)) : `<span class="lk-nocv">${appIco(appOf(r.__platform, r.__kind))}</span>`)
    + `<button type="button" class="chk-btn${sel ? ' on' : ''}" aria-label="${esc(L(['选中', 'Select']))}" ${can ? '' : 'disabled'} onclick="event.stopPropagation();prPick(${jsq(prKey(r))},!this.classList.contains('on'));render()">${sel ? '✓' : ''}</button></span>`
    + `<b translate="no" title="${esc(title.slice(0, 300))}">${wxEmo(esc(name.slice(0, 200)))}</b><small translate="no"><i>${stat || esc(name === who ? appOf(r.__platform, r.__kind).name : who)}</i><span title="${esc(when.tip)}">${esc(when.s)}</span><button type="button" class="star-btn${fav ? ' on' : ''}" aria-label="${esc(L(['收藏', 'Star']))}" onclick="event.stopPropagation();toggleTag(${jsq(r.__platform)},${jsq(r.__kind)},${jsq(r.__id)},'收藏',${fav ? 1 : 0})">${fav ? '★' : '☆'}</button></small></article>`;
}
let epVisible=[],epPage=[],epProof=null,epBusy=false;
function epTab(t) {
  $('epSeg').querySelectorAll('button').forEach(b=>{b.classList.toggle('act',b.dataset.t===t);b.setAttribute('aria-pressed',String(b.dataset.t===t));});
  const sites=t==='site';
  $('viewEp').hidden=sites;$('discover').hidden=!sites;
  $('epFilters').hidden=$('epActions').hidden=$('epBox').querySelector('.pane-foot').hidden=sites;
  $('epFileOpen').hidden=!sites;
  if(sites){epProof=null;renderDiscover();}
  else render();
}
function epFilter(reset=false){
  if(reset){$('kw').value=$('epSource').value=$('epAge').value='';searchContent();}
  pageEp=1;epProof=null;$('viewEp').scrollTop=0;render();
}
function epProofView(e){
  const d=epProof;
  if(!d||d.host!==e.host||d.path!==e.path)return '';
  const current=d.id===e.latest_id;
  const row=d.value;
  const status=!current?W('已有新请求，需重新核对','New request. Check again.'):d.error||(!row?W('正在核对…','Checking…'):'');
  const parse=!row?'':row.state==='unreadable'?W('格式不符','Unsupported format'):row.state==='unmapped'?W('缺少映射','No mapping'):
    !row.items?W('未提取到条目','No extracted items'):W('提取 '+row.items+' 条',row.items+' extracted');
  const found=!row?.items?W('没有可入库条目','No items to save'):!row.found?W('未入库','Not found'):W('已入库 '+row.found+' / '+row.items,row.found+' / '+row.items+' saved');
  const ctrl=`<button class="ghost-pill" type="button" onclick="epCheck(this,true)">${W('重新核对','Recheck')}</button>`;
  const raw=`<button type="button" class="ghost-pill" onclick="epRaw(this)">${W('查看原始记录','View raw record')}</button>`;
  return `<tr class="ep-detail"><td colspan="7"><div class="ep-proof" aria-live="polite">
      <div class="ep-address" translate="no">${esc(e.host+e.path)}</div>
      ${status?`<p>${esc(status)}</p>`:`<div class="ep-results">
       <span>${W('最新请求','Last request')}<b>${esc(thTime(row.ts))}</b></span>
       <span>${W('解析','Parsing')}<b>${parse}</b></span><span>${W('存储','Storage')}<b>${found}</b></span></div>`}
      <div class="ep-proof-actions">${ctrl}${raw}
        ${platOf(e.host)?`<button type="button" class="nds-link" onclick="epMapping(this)">${W('查看接口设置','Interface settings')}</button>`:''}
      </div></div></td></tr>`;
}
function epFrom(el){
  const i=el.closest('tr')?.dataset.index??el.closest('tr')?.previousElementSibling?.dataset.index;
  return epPage[+i];
}
function epRaw(el){
  const e=epFrom(el);if(!e)return;
  const kw=$('kw').value.trim().toLowerCase();
  viewRaw(e.path,kw&&hitsKw===kw&&hits[e.host+e.path]?kw:null,e.host);
}
function epMapping(el){
  const e=epFrom(el),p=e&&platOf(e.host);
  if(p)openIfaces(p.host);
}
async function epCheck(el,refresh=false){
  const e=epFrom(el);if(!e||view!=='ep')return;
  if(!refresh&&epProof&&epProof.host===e.host&&epProof.path===e.path){epProof=null;render();return;}
  const d=epProof={host:e.host,path:e.path,id:e.latest_id,generation:teamPageGeneration};
  render();
  try{
    if(!d.id)throw Error(W('本次缺少可核对的请求','Request details unavailable'));
    if(!teamPageScope)await teamScopeReady();
    if(!resumeAllowed()||view!=='ep'||d!==epProof||d.generation!==teamPageGeneration)return;
    const {namespace,epoch}=teamPageScope;
    d.value=await postJ('/api/bot/desk',{action:'capture.inspect',namespace,epoch,id:d.id});
  }catch(e){d.error=e.message;}
  if(view==='ep'&&d===epProof&&d.generation===teamPageGeneration)render();
}
function epEnabled(e){
  return !!(e.host&&e.path&&platOf(e.host));
}
async function epCapture(on,el){
  if(epBusy||smp||view!=='ep')return;
  const list=(el?[epFrom(el)]:epVisible).filter(e=>e&&epEnabled(e)&&!!e.muted===on);
  if(!list.length)return;
  const start=teamPageGeneration;
  const items=list.map(({host,path})=>({host,path}));
  if(!el){
    const title=on?W('开启范围内的接口？','Enable these interfaces?'):W('停止采集所选接口？','Pause these interfaces?');
    const message=W('当前筛选范围内共 '+items.length+' 个接口。保留历史记录，网站开关和全局暂停仍然有效。',items.length+' interfaces in the current results. Saved data, site preferences and global pause stay unchanged.');
    if(await ask({title,msg:message,input:false,ok:on?W('开启','Enable'):W('停采','Pause')})===null)return;
  }
  if(view!=='ep'||start!==teamPageGeneration||epBusy)return;
  epBusy=true;render();
  try{
    await postJ('/api/interface',{items,enabled:on});
    if(view!=='ep'||start!==teamPageGeneration)return;
    const keys=new Set(items.map(x=>JSON.stringify([x.host,x.path])));
    for(const row of state.endpoints)if(keys.has(JSON.stringify([row.host,row.path])))row.muted=!on;
    toast(on?W('已开启 '+items.length+' 个接口',items.length+' interfaces enabled'):W('已停采 '+items.length+' 个接口',items.length+' interfaces paused'));
  }catch(e){toast(e.message);}
  finally{epBusy=false;if(view==='ep'){render();poll();}}
}
async function epClear(e=null){
  if(epBusy||smp||!state)return;
  const count=e?+e.hits:state.stats.raw,through=e?+e.through:state.stats.raw_until;
  if(!count||!through||e&&(!e.host||!e.path))return toast(W('暂无可清理的原始记录','No raw records to clear'));
  const title=e?W('清空该接口的原始记录？','Clear this interface?'):W('清理全部原始记录？','Clear all raw records?');
  const target=e?e.host+e.path:W('全部站点和接口 · '+fmtBytes(state.stats.bytes),'All sites and interfaces · '+fmtBytes(state.stats.bytes));
  const msg=target+'\n'+W('将备份并清理 '+count+' 条原始记录，已解析的数据保留。清理后无法从这些记录重新解析。','Back up and clear '+count+' raw records. Parsed data stays. Re-parsing these records will no longer be possible.');
  const start=teamPageGeneration,from=view;
  if(await ask({title,msg,input:false,danger:true,ok:W('清理','Clear')})===null)return;
  if(start!==teamPageGeneration||view!==from||epBusy)return;
  const args=new URLSearchParams({expected:count,through,...e?{host:e.host,path:e.path}:{all:'1'}});
  epBusy=true;
  try{
    const result=await req('/api/raw?'+args,{method:'DELETE'});
    epProof=null;
    toast(W('已清理 '+result.deleted+' 条原始记录。',result.deleted+' raw records cleared.'));
  }catch(e){toast(e.message);}
  finally{epBusy=false;poll();}
}
function epRows(kw){
  const endpoints=state.endpoints||[];
  const sources=$('epSource'),selected=sources.value;
  const hosts=new Set(endpoints.map(e=>e.host).filter(Boolean));
  for(const x of state.platforms||[])if(x.host&&x.enabled)hosts.add(x.host);
  put(sources,`<option value="">${W('全部站点','All sites')}</option>`+[...hosts].sort().map(host=>`<option value="${esc(host)}">${esc(host)}</option>`).join(''));
  if(selected&&hosts.has(selected))sources.value=selected;
  const host=sources.value,age=+$('epAge').value,after=age?Date.now()/1000-age:0;
  sources.title=host||W('全部站点','All sites');
  const hit=e=>hitsKw&&hitsKw===kw?hits[e.host+e.path]:null;
  const matches=e=>(!host||e.host===host||host.startsWith('*.')&&hostIn(e.host,[host]))&&
    (!age||e.last_ts>=after)&&(!kw||(e.path+e.host).toLowerCase().includes(kw)||hit(e));
  const rows=epVisible=endpoints.filter(matches);
  const page=epPage=pager(rows,'ep');
  const available=rows.filter(epEnabled),active=available.filter(e=>!e.muted).length;
  const filtered=!!(kw||host||age);
  $('epEnable').disabled=epBusy||active===available.length||!!smp;
  $('epDisable').disabled=epBusy||active===0||!!smp;
  $('epPurge').disabled=epBusy||!state.stats.raw||!!smp;
  $('epEnable').textContent=filtered?W('采集筛选结果','Enable results'):W('全部采集','Enable all');
  $('epDisable').textContent=filtered?W('停采筛选结果','Pause results'):W('全部停采','Pause all');
  const empty=`<tr><td colspan="7" class="ep-empty">${$('kw').hasAttribute('aria-busy')?tmLoadingState(['搜索中…','Searching…']):filtered?dsMiss(W('没有匹配的请求','No matching requests'),'epFilter(true)'):dsNone('database',W('尚未收到请求','No requests yet'),W('检查来源是否开启，再在对应网站刷新页面','Check that the source is on, then refresh the website'),pubButton(W('来源','Sources'),'srcOpen()'))}</td></tr>`;
  put($('epBody'),page.length?page.map((e,i)=>{
    const h=hit(e),label=ifaceLabel(e)?.text;
    const mapped=e.mapped?(staleFor(e)?W('映射待核对','Check mapping'):W('已映射','Mapped')):W('无匹配映射','No mapping');
    const on=!e.muted,can=epEnabled(e);
    const toggle=can?`<button type="button" role="switch" aria-checked="${on}" class="track" aria-label="${esc(W('采集 ','Capture ')+e.host+e.path)}" ${epBusy||smp?'disabled':''} onclick="epCapture(${!on},this)"><span class="knob"></span></button>`:'—';
    const detail=epProofView(e);
    const more=wkMore(`<button class="ghost" onclick="exportJson(${jsq(e.path)},${jsq(e.host)})" ${!e.path||!e.host?'disabled':''}>${W('导出接口记录','Export this interface')}</button>
      <button class="ghost" onclick="viewMedia(${jsq(e.path)},${jsq(e.host)})">${W('媒体','Media')}</button>
      ${e.mapped?`<button class="ghost" onclick="exportCard(${jsq(e.path)})">${W('导出映射卡','Export mapping')}</button>`:''}
      <hr class="wk-hr"><button class="ghost danger-t" onclick="clearRaw(${jsq(e.host)},${jsq(e.path)},${+e.through||0})" ${!e.path||!e.host||!e.through?'disabled':''}>${W('清空此接口…','Clear this interface…')}</button>`);
    return `<tr data-index="${i}">
      <td><b class="ell" translate="no" title="${esc(e.host)}">${esc(e.host||'—')}</b></td>
      <td><div class="mono ell" title="${esc(e.path)}" translate="no">${esc(e.path)}</div>${h?`<div class="snippet" translate="no">${hl(h.snippet,kw)}</div>`:''}</td>
      <td class="ta-c num">${e.hits}</td>
      <td><div class="ell" title="${esc(label||mapped)}">${esc(label||mapped)}</div>
        ${label?`<small>${mapped}</small>`:''}${h?`<small>${W('内容命中 ','Matches ')+Number(h.hits)}</small>`:''}</td>
      <td class="ta-c"><time title="${esc(thTime(e.last_ts))}">${fmtAgo(e.last_ts)}</time></td>
      <td class="ta-c">${toggle}${can&&!platOf(e.host).enabled?`<small>${W('站点关闭','Site off')}</small>`:''}</td>
      <td><div class="acts"><button type="button" class="ghost-pill" aria-expanded="${!!detail}" onclick="epCheck(this)">${detail?W('收起','Less'):W('核对','Check')}</button>${more}</div></td>
    </tr>${detail}`;
  }).join(''):empty);
  $('epFootN').textContent=!rows.length&&$('kw').hasAttribute('aria-busy')?'\u00a0':W(rows.length+' 条接口 · 启用 '+active+' / '+available.length,rows.length+' interfaces · '+active+' / '+available.length+' enabled');
  $('epSeg').querySelector('[data-t="ep"]').textContent=W('已发现接口 ('+endpoints.length+')','Interfaces ('+endpoints.length+')');
}
function clearRaw(host,path,through){
  const e=epPage.find(e=>e.host===host&&e.path===path&&e.through===through);
  if(!e)return toast(W('记录已更新，需重新核对','The list changed. Check again.'));
  epClear(e);
}
function render() {
  if (!state) return;
  $('prHead').hidden=!products.length;
  if(view==='pr')ndsRecordsStart();
  const kw = $('kw').value.trim().toLowerCase();
  if (view === 'ep') {
    epRows(kw);
  } else if (view === 'pr' && !prOk && !smp) {
    $('prViewSeg').hidden = $('prTable').hidden = true; $('prList').hidden = false;
    put($('prList'), prStale ? '' : tmLoadingState(['读取中…', 'Loading…']));
  } else if (view === 'pr' && kind === 'product') {
    ndsRecords([],null,'table');
    $('prViewSeg').hidden = $('prList').hidden = true; $('prTable').hidden = false;   // 商品是字段表，不套内容视图
    $('prKw').placeholder = L(['找商品名或店铺', 'Find a product or shop']);
    const ps = products;   // 搜索与分页都已在服务端完成（title / shop / short_title 三列 LIKE）
    put($('prHead'), '<tr>' + PROD_COLS.map(c =>
      `<th class="${c.r?'r ':''}${c.sort?'sort ':''}${order===c.c?'on':''}"
           data-c="${c.c}" ${c.sort?`onclick="sortBy('${c.c}')"`:''}>${c.label}</th>`
    ).join('') + '</tr>');
    const pgP = pager(ps, 'pr');
    put($('prBody'), pgP.length ? pgP.map(p => '<tr>' + PROD_COLS.map(c => {
      const v = c.c === 'short_title' ? (p.short_title || p.title) : p[c.c];
      const txt = (v === null || v === undefined || v === '') ? '—'
                : (c.fmt ? c.fmt(v) : v);
      return `<td translate="no" class="${c.r?'r ':''}${c.cls||''}" title="${esc(c.c==='short_title'?p.title:'')}">${esc(txt)}</td>`;
    }).join('') + '</tr>').join('')
      : `<tr><td colspan="${PROD_COLS.length}" class="empty">${prEmpty()}</td></tr>`);
  } else if (view === 'pr') {
    // 实体：列名由数据本身决定；第一列是标签按钮 —— 人唯一介入的位置，一次点击，不弹框
    const rs = products;   // 搜索与分页都已在服务端完成（实体按 data 列 LIKE）
    // 卡给了列名就用卡的，否则显示字段名
    const lbl = colLabels && (colLabels[LANG === 'en' ? 'en' : 'zh'] || colLabels.zh) || {};
    // 这一页整列都空的列不显示（「下载」「正文」「发布时间」一整列「—」只是噪音）；正在按它排序或筛选的照留
    let cols = columns.filter(c => prSort?.field === c || prFilters.some(f => f.field === c) || rs.some(r => r[c] != null && r[c] !== ''));
    const isRes = kind === 'resource', dl = prDownloadable && rs.some(r => r.__rid), allSrc = $('src').value === '*';
    const th = c => {
      const sorted = prSort && prSort.field === c, filtered = prFilters.some(f => f.field === c);
      return `<th data-field="${esc(c)}" style="white-space:nowrap"><span class="thl" translate="no" onclick="prSortBy(${jsq(c)})">${esc(lbl[c] || c)}${sorted ? `<span class="ar">${prSort.desc ? '↓' : '↑'}</span>` : ''}</span>`
        + (colTypes[c] === 'image' ? '' : `<button class="th-f${filtered ? ' on' : ''}" onclick="prFilterOpen(event,${jsq(c)})" title="筛选">${ndsIcon('down')}</button>`) + '</th>';
    };
    const selectable = !isRes || dl;
    // 标题那一列占满剩下的宽，其余各列只占内容的宽；收藏了的在标题前标 ★（收藏在点开的内容里），悬停那一行给原网页的入口
    const name = prRoles()?.title, lead = cols.includes(name) ? name : cols.find(c => !['image', 'int', 'duration_s', 'unix_s', 'kind'].includes(colTypes[c]));
    // 先是认得出这一条的几列（封面、标题、作者、时间、各项数字），其余字段排在后面，默认宽度下不用横着滚
    const by = prRoles()?.author, rank = c => colTypes[c] === 'image' ? 0 : c === lead ? 1 : c === by ? 2 : colTypes[c] === 'unix_s' ? 3 : colTypes[c] === 'int' ? 4 : 5;
    if (!isRes) cols = cols.sort((a, b) => rank(a) - rank(b));
    put($('prHead'), '<tr>' + (selectable ? `<th style="width:1%"><input type="checkbox" aria-label="${L(['选中本页','Select page'])}" ${rs.length && rs.every(r => prSel.has(prKey(r))) ? 'checked':''} onclick="prPickPage(this.checked)"></th>` : '')
      + (allSrc ? `<th style="white-space:nowrap">${L(['来源', 'Source'])}</th>` : '') + cols.map(th).join('') + '</tr>');
    const pgR = pager(rs, 'pr');
    const hl = r => prFocus && (prFocus.rid ? r.__rid === prFocus.rid : r.__id === prFocus.id && (!prFocus.platform || r.__platform===prFocus.platform&&r.__kind===prFocus.kind)) ? ' hl' : '';
    put($('prBody'), pgR.length ? pgR.map(r => (prThread
        ? `<tr class="clickrow${hl(r)}" data-p="${esc(r.__platform)}" data-k="${esc(r.__kind)}" data-i="${esc(r.__id)}">`
        : `<tr class="${hl(r)}">`)
      + (selectable ? `<td><input type="checkbox" aria-label="${L(['选中','Select'])}" ${prKey(r) ? '' : 'disabled'} ${prSel.has(prKey(r)) ? 'checked' : ''} onclick="prPick(${jsq(prKey(r))},this.checked)"></td>` : '')
      + (allSrc ? `<td style="white-space:nowrap">${esc(appOf(r.__platform, r.__kind).name)} · ${esc(kindName(r.__kind))}</td>` : '') + cols.map(c => {
      let v = r[c];
      const t = colTypes[c];
      if (v != null && v !== '') {
        // 封面链接过期、本地又没存过：留一块同样大小的底色，不显示破图框
        if (t === 'image') return `<td><img src="${esc(cimg(v))}" referrerpolicy="no-referrer" loading="lazy" alt="" style="width:64px;height:40px;object-fit:cover;border-radius:4px;display:block"
          onerror="this.replaceWith(Object.assign(document.createElement('span'),{className:'pr-noimg',title:L(['封面链接已过期','Cover link expired'])}))"></td>`;
        if (t === 'unix_s') v = thTime(v);
        // 能转成数才格式化；平台给的约数（「1.2万」）原样显示，不当 NaN、不改成精确数（R76-01，同详情 thNum）
        if (t === 'duration_s' && Number.isFinite(+v)) v = !+v ? '' : Math.floor(v / 60) + ':' + String(Math.floor(v % 60)).padStart(2, '0');
        if (t === 'int' && Number.isFinite(+v)) v = Number(v).toLocaleString();
        if (t === 'kind') v = kindName(v);
        if (v === true || v === false) v = v ? L(['是', 'Yes']) : L(['否', 'No']);
      }
      if (v && typeof v === 'object') v = JSON.stringify(v);
      if (c === lead) return `<td class="lead" translate="no"><div>${isFav(r.__tags) ? `<i title="${L(['已收藏', 'Starred'])}">★</i>` : ''}<span title="${esc(v || '')}">${esc(v || '—')}</span>${itUrl(r.__platform, r.__id, r) ? extLink(itUrl(r.__platform, r.__id, r), '↗', 'olink', L(['打开原网页', 'Open original page'])) : ''}${dl && r.__rid ? dlCell({ id: r.__rid, download: r.__download }) : ''}</div></td>`;
      if (t === 'unix_s') return `<td class="ell" title="${esc(v || '')}">${esc(String(v || '—').replace(new Date().getFullYear() + '/', ''))}</td>`;
      return `<td class="${t === 'int' || t === 'duration_s' ? 'r ' : ''}ell" translate="no">${esc(v == null || v === '' ? '—' : v)}</td>`;   // 空值与 0 分开：空写「—」，0 照写
    }).join('') + '</tr>').join('')
      : `<tr><td colspan="${cols.length + 2}" class="empty">${prEmpty()}</td></tr>`);
    // Chat sources can provide the message directly without a separate discussion thread.
    const messages=kind==='record'&&pgR.length&&pgR.every(r=>r.__kind==='message'&&prKey(r));
    const ro = !isRes && (prThread||messages) && prRoles(), asList = !!ro && prView !== 'table';
    $('prViewSeg').hidden = !ro;
    const vw = !ro ? 'table' : prView === 'table' ? 'table' : prView === 'card' ? 'card' : 'list';
    ['list', 'card', 'table'].forEach(k => { const b = $('prV-' + k); b.classList.toggle('act', k === vw); b.setAttribute('aria-pressed', k === vw); });
    $('prList').classList.toggle('cards', vw === 'card');
    $('prList').hidden = !asList; $('prTable').hidden = asList;
    $('prKw').placeholder = W('搜索原文、群名或发言人','Search text, chats or authors');
    const previousFocus=asList&&ndsRecordFocus();
    // 列表一次一段：头尾各一行去更新的、更早的；卡片和表格仍用分页栏
    const turn = (n, t) => vw === 'list' && n > 0 && n <= Math.ceil(prTotal / PAGE) && n !== pagePr ? `<button type="button" class="lk-rest" onclick="goPage('pr',${n})">${t}</button>` : '';
    $('prPager').hidden = vw === 'list';
    if (asList) put($('prList'), pgR.length ? turn(pagePr - 1, W('更新的', 'Newer')) + pgR.map(r => (prView === 'card' ? prCard : prItem)(r, ro, lbl, dl, hl(r))).join('') + turn(pagePr + 1, W('更早的', 'Older')) : prEmpty());
    ndsRecords(pgR,ro,vw,previousFocus);
    const hit = prFocusScroll && (asList ? $('prList').querySelector('.pr-it.hl') : $('prBody').querySelector('tr.hl'));
    if (hit) {
      prFocusScroll=false;hit.scrollIntoView({block:'center'});
      if(prFocus?.scroll!=null)$('viewPr').scrollTop=prFocus.scroll;
      if(prFocus?.reading&&ndsReader&&!ndsTwoCols.matches)ndsFocusMessage(true);
    }
  } else if (view === 'mk') {
    renderMarket();
  }
  // 换了一批数据（来源 / 页码 / 筛选 / 排序 / 搜索）才淡入；实时采集进来的新行不算，免得表格一直闪
  if (view === 'pr') {
    const key = [$('src').value, pagePr, JSON.stringify(prFilters), JSON.stringify(prSort), prFav].join('|');
    if (key !== prShown) { prShown = key; fadeIn($('prBody')); }
  }
}

// ── 标注原语 ──
// 表头排序：同一列再点一次换方向
function prSortBy(c) {
  prSort = prSort && prSort.field === c ? { field: c, desc: !prSort.desc } : { field: c, desc: true };
  pagePr = 1; loadPr();
}
function prSetFilter(f) {
  prFilters = prFilters.filter(x => !(x.field === f.field && (x.op === f.op || (f.op === 'eq' || f.op === 'like') && (x.op === 'eq' || x.op === 'like'))));
  if (f.value !== '' && f.value !== null && f.value !== undefined) prFilters.push(f);
  pagePr = 1; $('thPop')?.remove(); loadPr();
}
function prDropFilter(i) {
  const from=prFilters[i]?.from;
  if(from){
    const c=from.cond;
    prWant=c.src;prPj=c.pj;prFav=c.fav;prSort=c.sort;prFilters=from.filters;
    $('prKw').value=c.kw;$('prTime').value=from.period;pagePr=from.page;
    prFocus={...from.key,reading:from.reading,scroll:from.scroll};prFocusScroll=true;
  }else{const x=prFilters[i];prFilters=prFilters.filter(f=>f!==x&&(x.field!=='_first_seen'||f.field!==x.field));pagePr=1;}   // 一段时间是起止两条，一起去掉
  loadPr();
}
// 数据页概览条：这个来源近 14 天每天新囤（点柱子只看那一天，再点取消）
// 原来左边的「构成」比例条与上面的来源下拉重复（只有一个来源时就是一根满条），删掉
function renderPrOv(r) {
  const cur = r.sources.find(s => s.name === r.source);
  $('prOv').hidden = r.kind !== 'record' || !r.days || !cur;
  if ($('prOv').hidden) return;
  const day = prFilters.find(f => f.field === '_first_seen')?.value;
  const dl = i => { const d = new Date((r.days.day0 + i * 86400) * 1000); return `${d.getMonth() + 1}/${d.getDate()}`; };
  const max = Math.max(1, ...r.days.n), sum = r.days.n.reduce((a, n) => a + n, 0);
  put($('prOv'), `<div class="pr-days"><span class="lb" title="${esc(L(['近 14 天新囤的条数，点柱子只看那一天', 'Kept in the last 14 days — click a bar for that day']))}">${L([`14 天 ${sum.toLocaleString()}`, `14d ${sum.toLocaleString()}`])}</span>
      <div class="pr-bars">${r.days.n.map((n, i) => { const t = r.days.day0 + i * 86400;
        return `<button class="${t === day ? 'act' : ''}" style="--h:${n ? Math.max(6, 100 * n / max) : 0}%" ${n ? `onclick="prDay(${t},${jsq(dl(i))})"` : 'disabled'} title="${esc(dl(i))} · ${n.toLocaleString()}"><i></i></button>`; }).join('')}</div>
      <div class="fw-ax"><span>${dl(0)}</span><span>${L(['今天', 'Today'])}</span></div></div>`);
}
function prDay(t, text) {
  const had = prFilters.find(f => f.field === '_first_seen')?.value === t;
  prFilters = prFilters.filter(f => f.field !== '_first_seen').concat(had ? [] : [{ field: '_first_seen', op: 'day', value: t, text }]);
  pagePr = 1; loadPr();
}
function renderChips() {
  const lbl = colLabels && (colLabels[LANG === 'en' ? 'en' : 'zh'] || colLabels.zh) || {};
  $('prChips').hidden = !prFilters.length && !prPj && !prFav;
  const a = prFilters.length === 1 && prFilters[0].author ? prFilters[0] : null, ref = a && `nuttle:${a.author}/author/${a.value}`;
  const by = (t, go) => `<span class="chip" translate="no">${esc(t)}<button class="bd-x" aria-label="${W('去掉', 'Remove')}" onclick="${go}">✕</button></span>`;
  put($('prChips'), (prFav ? by(W('收藏', 'Starred'), 'prFav=false;pagePr=1;loadPr()') : '') + (prPj ? by(pcPjName(+prPj) || '#' + prPj, "prPjSet('')") : '') + prFilters.map((f, i) => f.field === '_first_seen' && !f.text ? '' : f.from?`<button type="button" class="ghost-pill" onclick="prDropFilter(${i})">${ndsIcon('back')}${esc(f.text)}</button>`:`<span class="chip" translate="no">${esc(f.author ? (f.author === 'weixin-mp' ? L(['公众号', 'Account']) : L(['作者', 'Author'])) : f.field === '_keys' ? W('原话','Source') : f.field === '_first_seen' ? L(['新囤', 'Kept']) : lbl[f.field] || f.field)}${W('：', ': ')}${esc(f.text)} <a onclick="prDropFilter(${i})" role="button" tabindex="0" onkeydown="keyAct(event,this)">✕</a></span>`).join('')
    + (prFilters.length > 1 ? `<a class="sub" style="cursor:pointer;align-self:center" onclick="prFilters=[];pagePr=1;loadPr()" role="button" tabindex="0" onkeydown="keyAct(event,this)">清除全部</a>` : '')
    + (a ? `<button class="mini" data-ref="${esc(`「${a.text}」${ref}`)}" title="${esc(ref)}" onclick="refCopy(this)">${W('复制引用编号','Copy reference')}</button>` : ''));
}
// 筛选弹层：文字列 = 包含 + 常见值（带条数）；数字 / 时长 = 最小、最大；时间 = 起止日期
async function prFilterOpen(ev, c) {
  ev.stopPropagation();
  $('thPop')?.remove();
  const t = colTypes[c], pop = document.createElement('div');
  pop.className = 'th-pop'; pop.id = 'thPop';
  const trig = ev.target;
  const cur = op => prFilters.find(f => f.field === c && f.op === op)?.value ?? '';
  const toDate = v => v ? new Date(v * 1000).toISOString().slice(0, 10) : '';
  if (t === 'int' || t === 'duration_s') {
    const unit = t === 'duration_s' ? W('（秒）',' (s)') : '';
    pop.innerHTML = `<div class="row"><input id="fpMin" type="number" placeholder="${W('最小','Min')}${unit}" value="${esc(cur('gte'))}"><span>—</span><input id="fpMax" type="number" placeholder="${W('最大','Max')}${unit}" value="${esc(cur('lte'))}"></div>
      <button class="mini pri" id="fpOk">确定</button>`;
    pop.querySelector('#fpOk').onclick = () => {
      const a = pop.querySelector('#fpMin').value, b = pop.querySelector('#fpMax').value;
      prFilters = prFilters.filter(x => x.field !== c);
      if (a !== '') prFilters.push({ field: c, op: 'gte', value: +a, text: '≥ ' + a });
      if (b !== '') prFilters.push({ field: c, op: 'lte', value: +b, text: '≤ ' + b });
      pagePr = 1; pop.remove(); loadPr();
    };
    pop.querySelectorAll('input').forEach(i => i.onkeydown = e => { if (e.key === 'Enter') pop.querySelector('#fpOk').click(); });
  } else if (t === 'unix_s') {
    pop.innerHTML = `<div class="row"><input id="fpMin" type="date" required aria-required="false" placeholder="${W('开始日期', 'From')}" value="${toDate(cur('gte'))}"><span>—</span><input id="fpMax" type="date" required aria-required="false" placeholder="${W('结束日期', 'To')}" value="${toDate(cur('lte') && cur('lte') - 86399)}"></div>
      <button class="mini pri" id="fpOk">确定</button>`;
    pop.querySelector('#fpOk').onclick = () => {
      const a = pop.querySelector('#fpMin').value, b = pop.querySelector('#fpMax').value;
      const sec = d => Math.floor(new Date(d + 'T00:00:00').getTime() / 1000);
      prFilters = prFilters.filter(x => x.field !== c);
      if (a) prFilters.push({ field: c, op: 'gte', value: sec(a), text: W('从 ','From ') + a });
      if (b) prFilters.push({ field: c, op: 'lte', value: sec(b) + 86399, text: W('到 ','To ') + b });
      pagePr = 1; pop.remove(); loadPr();
    };
    pop.querySelectorAll('input').forEach(i => i.onkeydown = e => { if (e.key === 'Enter') pop.querySelector('#fpOk').click(); });
  } else {
    pop.innerHTML = `<div class="row"><input id="fpKw" placeholder="包含…" value="${esc(cur('like'))}"><button class="mini pri" id="fpOk">确定</button></div>
      <div class="vals" id="fpVals"><span class="sub">读取中…</span></div>`;
    const kw = pop.querySelector('#fpKw');
    const ok = () => prSetFilter({ field: c, op: 'like', value: kw.value.trim(), text: W('包含 ','Contains ') + kw.value.trim() });
    pop.querySelector('#fpOk').onclick = ok;
    kw.onkeydown = e => { if (e.key === 'Enter') ok(); };
    setTimeout(() => kw.focus(), 30);
    // 边打字边找：先在已经取到的值里当帧筛，停 150 ms 再请服务端按这个词找（常见值前 50 个之外的也找得到）
    const name = v => String(t === 'kind' ? kindName(v) : v);
    let vs = [], seq = 0, tmr;
    const show = list => {
      const el = pop.querySelector('#fpVals');
      if (!el) return;
      el.innerHTML = list.length ? list.map((v, i) => `<a data-i="${i}" translate="no"><span>${esc(name(v.value))}</span><b>${v.n}</b></a>`).join('') : '<span class="sub">无可选值</span>';
      el.querySelectorAll('a').forEach(a => a.onclick = () => { const v = list[+a.dataset.i].value; prSetFilter({ field: c, op: 'eq', value: v, text: name(v) }); });
    };
    const load = word => {
      const my = ++seq, q = new URLSearchParams({ source: $('src').value, field: c, q: word, filters: JSON.stringify(prFilters.map(({ field, op, value }) => ({ field, op, value }))) });
      fetch('/api/products/values?' + q).then(r => r.json()).then(r => { if (my === seq) show(vs = r.values || []); })
        .catch(e => { const el = pop.querySelector('#fpVals'); if (el && my === seq) el.innerHTML = `<span class="sub">${esc(L(['获取失败：', 'Failed: ']) + e.message)}</span>`; });
    };
    kw.oninput = () => {
      const w = kw.value.trim().toLowerCase();
      show(vs.filter(v => name(v.value).toLowerCase().includes(w)));
      clearTimeout(tmr);
      tmr = setTimeout(() => load(kw.value.trim()), 150);
    };
    load('');
  }
  document.body.appendChild(pop);
  placeMenu(pop, trig);
}
document.addEventListener('click', e => {
  const p = $('thPop');
  if (p && !p.contains(e.target) && !(smp && e.target.closest?.('#smpDock'))) p.remove();
});
// 收藏：界面上唯一的标记，底层是标签「收藏」，Agent 用 query_entities(tag='收藏') 读取
const isFav = tags => (tags || []).some(t => t.tag === '收藏');
const favBtn = (platform, kind, id, tags) => `<button class="fav${isFav(tags) ? ' on' : ''}" title="${isFav(tags) ? '取消收藏' : '收藏'}"
  onclick="toggleTag(${jsq(platform)},${jsq(kind)},${jsq(id)},'收藏',${isFav(tags) ? 1 : 0})">${isFav(tags) ? '★' : '☆'}</button>`;
async function toggleTag(platform, kind, id, tag, on) {
  // 表里这一行先改掉、作废路上的旧结果：不然定时刷新先回来，刚点亮的星又灭回去
  const row = products.find(p => p.__platform === platform && p.__kind === kind && p.__id === id);
  if (row) { row.__tags = on ? (row.__tags || []).filter(t => t.tag !== tag) : [...(row.__tags || []), { tag }]; prSeq++; }
  const r = await fetch('/api/entity/tag', { method: on ? 'DELETE' : 'POST',
    headers:{'content-type':'application/json'}, body: JSON.stringify({ platform, kind, id, tag }) }).then(r => r.json());
  if (r.error) toast(r.error);
  // 详情开着：刷新（收藏的可能是视频本身，也可能是其中一条评论）
  if (dlgThread.open && th) { const y = $('thList').scrollTop; await openThread({ platform: th.platform, kind: th.kind, id: th.id, keepScroll: 1 }); $('thList').scrollTop = y; }
  poll();
}
async function exportEntities() {
  const r = await post('/api/export', { kind: 'entities', source: $('src').value });
  r.file ? toast(L([`已导出 ${r.rows} 条`, `Exported ${r.rows}`]), { label: L(['打开', 'Open']), run: openExports }) : toast(L(['导出失败：', 'Export failed: ']) + (r.error || ''));
}
