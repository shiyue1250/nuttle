// Project source sharing: UI state only; the service remains authoritative.
let tsScope = null, tsScopeSeq = 0, tsRead = null, tsReadSeq = 0, tsReading = false, tsReadPending = false, tsReadTask = null;
const tsObjectUrls = new Set();
function tsReadCancel(directory = false) {
  tsReadSeq++; tsReadTask?.controller.abort(); tsReadTask = null; tsReading = false; tsReadPending = false;
  if(directory && tsRead?.directoryTask){tsRead.directoryTask.abort();tsRead.directoryTask=null;}
}
function tsReleaseMedia() { tsRead?.mediaObserver?.disconnect();if(tsRead){tsRead.mediaController?.abort();tsRead.mediaController=null;tsRead.mediaJobs=new Map();tsRead.mediaQueue=Promise.resolve();}if(typeof picList!=='undefined'&&picList.some(u=>tsObjectUrls.has(u))){dlgPic.close();$('picImg').src='';picList=[];} for (const u of tsObjectUrls) URL.revokeObjectURL(u); tsObjectUrls.clear();document.querySelectorAll('#tsReadHost .ts-media img,#tsReadHost .ts-media video,#tsReadHost .ts-media audio').forEach(el=>el.remove()); }
const tsMediaTypes = () => [['images', L(['图片', 'Images'])], ['audio', L(['语音', 'Audio'])], ['video', L(['视频', 'Video'])], ['files', L(['文件', 'Files'])]];
const tsQuery = (path, data) => path + '?' + new URLSearchParams(Object.entries(data).filter(([,v]) => v !== null && v !== undefined));
async function tsRequest(url, body, options = {}) {
  const controller = new AbortController(), timeout = setTimeout(() => controller.abort(), 30000);
  const cancel = () => controller.abort();
  if(options.signal?.aborted)controller.abort();else options.signal?.addEventListener('abort',cancel,{once:true});
  try {
    const r = await fetch(url, { signal: controller.signal, ...(body ? { method: 'POST', headers: {'content-type':'application/json'}, body: JSON.stringify(body) } : {}) });
    const t = await r.text(); let value;
    try { value = JSON.parse(t); } catch { if (r.ok) throw new Error(L(['服务响应无法读取', 'Could not read the service response'])); value = {error: t}; }
    if (!r.ok) { const e = new Error(oneLang(value.error) || L(['读取失败', 'Request failed'])); e.raw = value.error; e.status = r.status; throw e; }
    return value;
  } catch(e) { if (e.name === 'AbortError' && !options.signal?.aborted) throw new Error(L(['读取超时，可重新读取', 'Request timed out. Retry to read again.'])); throw e; }
  finally { clearTimeout(timeout); options.signal?.removeEventListener('abort',cancel); }
}
const tsTime = n => Number.isFinite(+n) && +n > 0 ? new Date(+n * 1000).toLocaleString(LANG === 'en' ? 'en-US' : 'zh-CN') : L(['未知', 'Unknown']);
const tsMineProject = o => Object.entries(tm?.shares || {}).find(([k,v]) => k.startsWith('project:') && v.team === o.team && (v.parent || v.obj) === o.meta.obj)?.[0].split(':')[1];
const tsStatus = (g, offline = false) => !g ? L(['未共享', 'Not shared']) : g.state === 'revoked' ? L(['已撤销', 'Revoked']) : g.read_source === 'local' ? L(g.state === 'paused' ? ['本机 · 共享已暂停','Local · sharing paused'] : ['本机来源','Local source']) : g.waiting_key ? L(['等待来源钥匙', 'Waiting for source key']) : g.state === 'paused' ? L(['已暂停', 'Paused']) : offline ? L(['无法更新', 'Update unavailable']) : g.downloading ? L(['正在补齐', 'Loading history']) : !g.heartbeat || Date.now()/1000 - g.heartbeat > 45 ? L(['来源离线', 'Source offline']) : L(['同步正常', 'Syncing']);
function tsScopeFrame(body, foot = '') {
  put($('tsScopeBody'), body); put($('tsScopeFoot'), foot); $('tsScopeError').textContent = '';
}
async function tsScopeOpen(project) {
  if (!tm) await tmFetch();
  const corporate=project&&typeof project==='object',target=corporate?{team:project.team,obj:project.obj}:+project;
  const shared = corporate?null:tm?.shares?.['project:' + project];
  if (!corporate&&!shared) { await tmShare('project', +project, document.activeElement); await tmFetch(); if (!tm?.shares?.['project:' + project]) return; }
  const seq = ++tsScopeSeq;
  tsScope = {project: corporate?null:+project,target,corporate,seq, draft: null}; drOpen('drTmSources');
  $('tsScopeTitle').textContent = L(['共享范围', 'Sharing scope']);
  $('drTmSources').setAttribute('aria-label', L(['共享范围', 'Sharing scope']));
  tsScopeFrame(`<p class="sub">${L(['正在读取共享范围…', 'Loading sharing scope…'])}</p>`);
  try {
    const query=corporate?target:{project};
    const directory = await tsRequest(tsQuery('/api/teams/sources', {...query, refresh: 0}));
    const o = await tsRequest(tsQuery('/api/teams/object', {team: directory.team, obj: directory.obj}));
    if (seq !== tsScopeSeq || !$('drTmSources').open) return;
    Object.assign(tsScope, {directory, canBind:corporate&&o.meta.authority==='enterprise'&&['active','handoff'].includes(o.meta.enterprise?.state), members: (o.members || []).filter(x => (o.meta.members || []).some(m => (typeof m === 'number' ? m : m.user) === x.user)), title: o.meta.title});
    tsScopeList();
    const opened=tsScope;
    tsRequest(tsQuery('/api/teams/sources',{...query,refresh:1})).then(fresh=>{
      if(tsScope!==opened||seq!==tsScopeSeq||!$('drTmSources').open||opened.draft)return;
      opened.directory=fresh;tsScopeList();
    }).catch(e=>{if(tsScope===opened&&seq===tsScopeSeq&&$('drTmSources').open&&!opened.draft)$('tsScopeError').textContent=e.message;});
  } catch(e) {
    if (seq !== tsScopeSeq || !$('drTmSources').open) return;
    tsScopeFrame(`<p class="tm-warn" role="alert">${esc(e.message)}</p>`, `<button onclick="tsScopeReopen()">${L(['重新读取', 'Retry'])}</button>`);
  }
}
function tsScopeReopen(){if(tsScope)return tsScopeOpen(tsScope.target)}
function tsCorpScope(team,obj){return tsScopeOpen({team,obj})}
async function tsScopeUnbind(index,anchor){
  const current=tsScope,b=current.directory.bound[index];if(!b?.anchor||b.anchor>=0)return;
  const answer=await askPop(anchor,{title:L(['解除本机来源绑定？','Unlink this local source?']),msg:L(['停止从本机同步新增消息，已共享历史按原授权保留。如需停止成员继续读取，需另行撤销共享。','Stops new messages from this computer. Shared history retains its authorization. Revoke sharing separately to stop further reads.']),actions:[['no',L(['取消','Cancel'])],['yes',L(['解绑并停发','Unlink and stop']),'danger']]});
  if(answer!=='yes'||tsScope!==current)return;
  try{await tsRequest('/api/teams/sources',{unbind:{anchor:b.anchor,confirm:true}});if(tsScope===current&&$('drTmSources').open)tsScopeReopen()}catch(e){if(tsScope===current)$('tsScopeError').textContent=e.message}
}
function tsScopeList() {
  tsScope.draft = null; drDirtySet.delete('drTmSources');
  const d = tsScope.directory;
  const writable=tm?.realm!=='enterprise'||tm.enterprise_writable;
  const failed=[...new Set((d.bound||[]).map(b=>b.local?.last_error).filter(Boolean))],common=d.offline?d.error:failed.length===1?failed[0]:'';
  tsScopeFrame(`<h3 translate="no">${esc(tsScope.title)}</h3>`
    + (tm?.realm==='enterprise'&&d.team?`<button class="mini" onclick="tsScopeHosted()">${L(['企业 AI 来源设置','Enterprise AI sources'])}</button>`:'')
    + (writable&&d.team&&d.obj?`<div class="kb-h">${L(['关联资料','Related materials'])}</div><button class="mini" onclick="tsScopeMaterials()">${L(['选择项目资料…','Choose project materials…'])}</button>`:'')
    + (d.offline||common ? `<p class="tm-warn" role="status">${esc(tr(common) || L(['无法更新，显示本机记录', 'Could not update; showing local records']))}</p>` : '')
    + `<div class="kb-h">${L(['已绑定群聊', 'Linked chats'])} ${tmTip(['项目协作已共享，群消息要逐个开启','Project collaboration is shared; chat messages are shared one chat at a time'])}</div>`
    + ((d.bound || []).length ? d.bound.map((b,i) => {
      const g = d.grants.find(g => g.id === b.local?.id), local = b.local;
      return `<div class="ts-source-row"><div class="grow"><b translate="no">${esc(b.name)}</b><p class="sub">${b.bound===0?L((g||local)?.state==='revoked'?['已解绑 · 已撤销共享','Unlinked · sharing revoked']:['已解绑，历史按原授权保留','Unlinked; history retains its authorization']):local?.binding_lost ? L(['来源已改变，需重新确认', 'Source changed. Confirm again.']) : local?.pending_state ? L(['状态变更待同步', 'State change pending sync']) : tsStatus(g || local, d.offline)}</p>${local?.last_error && local.last_error!==common ? `<p class="tm-warn">${esc(tr(local.last_error))}</p>` : ''}</div>${writable&&b.bound!==0?`<button class="mini" onclick="tsScopeEdit(${i})">${L(['共享设置', 'Sharing'])}</button>`:''}${b.anchor<0&&b.bound!==0?`<button class="mini" onclick="tsScopeUnbind(${i},this)">${L(['解绑','Unlink'])}</button>`:''}`
        + (writable && local && local.state !== 'revoked' ? wkMore(`${!local.binding_lost&&b.bound!==0 ? `<button class="ghost" onclick="tsScopeState(${i},'${local.state === 'active' ? 'paused' : 'active'}')">${local.state === 'active' ? L(['暂停新增', 'Pause updates']) : L(['恢复同步', 'Resume sync'])}</button>` : ''}<button class="ghost danger-t" onclick="tsScopeState(${i},'revoked')">${L(['撤销共享…', 'Revoke sharing…'])}</button>`) : '') + '</div>';
    }).join('') : `<p class="sub">${L(['此项目尚未绑定群聊', 'No chats are linked to this project'])}</p>`), `${tsScope.corporate&&tsScope.canBind&&tm?.corporate_writable?`<button onclick="tsScopeBind()">${L(['绑定群或会话','Link chats'])}</button>`:''}`);
}
async function tsScopeMaterials(){
  const d=tsScope?.directory,namespace=tm?.namespace,generation=teamPageGeneration;if(!d?.team||!d.obj)return;
  await drClose('drTmSources');if($('drTmSources').open||tm?.namespace!==namespace||teamPageGeneration!==generation)return;
  tmCur=d.team;tmSel=d.obj;tmTab='pj';if(view!=='tm')await tab('tm');await tmRender();
  if(tm?.namespace===namespace&&teamPageGeneration===generation&&tmObj?.team===d.team&&tmObj.meta?.obj===d.obj)tmMaterialOpen();
}
async function tsScopeEdit(index, keepDraft = false) {
  const current=tsScope,entry=current?.directory.bound[index];if(!current||!entry)return;
  current.previewSeq=(current.previewSeq||0)+1;
  const existing=current.directory.grants.find(g=>g.id===entry.local?.id);
  if(entry.local?.id&&entry.local.state!=='revoked'&&(!existing||existing.audience_unknown)){
    tsScopeFrame(`<p class="sub">${L(['正在核对已有共享范围…','Checking the existing sharing scope…'])}</p>`);
    try{
      const fresh=await tsRequest(tsQuery('/api/teams/sources',{...(current.corporate?current.target:{project:current.project}),refresh:1}));
      if(tsScope!==current||!$('drTmSources').open)return;
      const grant=fresh.grants.find(g=>g.id===entry.local?.id);
      if(!grant||grant.audience_unknown)throw new Error(L(['未取得当前授权范围，需重新读取','Current sharing scope is unavailable. Reload it.']));
      const next=fresh.bound.findIndex(b=>b.platform===entry.platform&&b.chat_id===entry.chat_id&&(b.anchor??current.project)===(entry.anchor??current.project));
      if(next<0)throw new Error(L(['群聊绑定已改变，需重新读取','The chat binding changed. Reload it.']));
      current.directory=fresh;return tsScopeEdit(next,keepDraft);
    }catch(e){if(tsScope===current&&$('drTmSources').open){tsScopeList();$('tsScopeError').textContent=e.message;}return;}
  }
  tsScope.previewSeq=(tsScope.previewSeq||0)+1;
  const b = tsScope.directory.bound[index], g = tsScope.directory.grants.find(g => g.id === b.local?.id);
  tsScope.index = index;
  if (!keepDraft) tsScope.draft = {project: b.anchor??tsScope.project, platform: b.platform, chat_id: b.chat_id, base: b.local?.version || 0, since: g?.since ?? b.local?.since ?? Math.floor(Date.now()/1000), audience: g?.audience ?? null, media: Object.fromEntries(tsMediaTypes().map(([k]) => [k, g?.media?.[k] === true])), confirm: true};
  const cfg = tsScope.draft;
  tsScopeFrame(`<h3 translate="no">${esc(b.name)}</h3><form id="tsScopeForm" class="ts-source-form" onsubmit="event.preventDefault();tsScopePreview()">
    <label>${L(['消息起点', 'History starts'])}<nt-select id="tsSinceMode" onchange="$('tsSinceCustom').hidden=this.value!=='custom'">${[[g || b.local || keepDraft ? 'keep' : 'now', g || b.local || keepDraft ? L(['保留当前起点', 'Keep current start']) : L(['开启后新消息', 'New messages only'])], ['week', L(['最近 7 天', 'Last 7 days'])], ['month', L(['最近 30 天', 'Last 30 days'])], ['custom', L(['自选时间', 'Choose a time'])]].map(([v,n]) => `<option value="${v}">${n}</option>`).join('')}</nt-select></label>
    <label id="tsSinceCustom" hidden>${L(['开始时间', 'Start time'])}<input type="datetime-local" id="tsSinceDate"></label>
    <p class="sub">${L(['当前起点：', 'Current start: '])}${esc(tsTime(cfg.since))}</p>
    <label>${L(['可阅读成员', 'Readers'])}<nt-select id="tsAudience" onchange="$('tsPeople').hidden=this.value==='all'"><option value="all">${L(['跟随项目成员', 'Follow project membership'])}</option><option value="selected"${cfg.audience ? ' selected' : ''}>${L(['指定成员', 'Selected members'])}</option></nt-select></label>
    <div id="tsPeople"${cfg.audience ? '' : ' hidden'}>${tsScope.members.map(m => `<label class="ts-check"><input type="checkbox" name="tsPerson" value="${+m.user}"${cfg.audience?.includes(m.user) ? ' checked' : ''}><span translate="no">${esc(m.nick)}</span></label>`).join('')}</div>
    <fieldset><legend>${L(['共享附件', 'Shared attachments'])}</legend>${tsMediaTypes().map(([k,n]) => `<label class="ts-check"><input name="tsMedia" type="checkbox" value="${k}"${cfg.media[k] ? ' checked' : ''}>${n}</label>`).join('')}</fieldset>
    <div id="tsScopePreview" hidden></div></form>`, `<button onclick="drBack('drTmSources',tsScopeList)">${L(['返回', 'Back'])}</button><button class="pri" id="tsScopeSave" onclick="tsScopePreview()">${L(['预览范围', 'Review scope'])}</button>`);
}
async function tsScopePreview() {
  const current=tsScope,namespace=tm?.namespace,generation=teamPageGeneration,sequence=current.previewSeq=(current.previewSeq||0)+1;let preview;
  const live=()=>tsScope===current&&current.previewSeq===sequence&&$('drTmSources').open&&namespace===tm?.namespace&&generation===teamPageGeneration;
  try {
    const cfg = tsScope.draft, now = Math.floor(Date.now()/1000), mode = $('tsSinceMode').value;
    cfg.since = mode === 'keep' ? cfg.since : mode === 'now' ? now : mode === 'week' ? now - 7*86400 : mode === 'month' ? now - 30*86400 : Math.floor(new Date($('tsSinceDate').value).getTime()/1000);
    if (!Number.isFinite(cfg.since) || cfg.since < 0 || cfg.since > now) throw new Error(L(['选择有效的历史起点', 'Choose a valid history start']));
    cfg.audience = $('tsAudience').value === 'all' ? null : [...$('tsPeople').querySelectorAll('input:checked')].map(x => +x.value);
    if (cfg.audience && !cfg.audience.length) throw new Error(L(['至少选择一位可阅读成员', 'Select at least one reader']));
    cfg.media = Object.fromEntries(tsMediaTypes().map(([k]) => [k, !!$('tsScopeForm').querySelector(`input[name="tsMedia"][value="${k}"]:checked`)]));
    const names = cfg.audience ? tsScope.members.filter(x => cfg.audience.includes(x.user)).map(x => x.nick).join(W('、', ', ')) : L(['当前和后续加入的项目成员', 'Current and future project members']);
    const media = tsMediaTypes().filter(([k]) => cfg.media[k]).map(([,n]) => n).join(W('、', ', ')) || L(['不共享附件', 'No attachments']);
    preview = $('tsScopePreview'); preview.hidden = false;const form=$('tsScopeForm');form.querySelectorAll('input,nt-select').forEach(x=>x.disabled=true);$('tsScopeError').textContent='';put(preview,`<p class="sub" role="status">${L(['正在统计本机已采集的消息与附件…','Estimating collected messages and attachments…'])}</p>`);put($('tsScopeFoot'),`<button onclick="tsScopeEdit(tsScope.index,true)">${L(['返回修改','Edit scope'])}</button>`);const estimated=await tsRequest('/api/teams/sources',{preview:structuredClone(cfg)});if(!live()||form!==$('tsScopeForm'))return;for(const key of ['count','estimated_message_bytes','known_media_bytes','selected_media_count','unknown_media_count'])if(!Number.isSafeInteger(estimated[key])||estimated[key]<0)throw new Error(L(['消息预估回复不完整，需升级或重新读取','The estimate response is incomplete; upgrade or retry.']));
    put(preview, `<div class="kb-h">${L(['确认共享范围', 'Confirm sharing scope'])} ${tmTip(['只统计这台电脑已采集的数据，加密后的大小和之后新增的会有出入','Counts only what this computer has collected. Encrypted sizes and later messages will differ'])}</div><dl class="kv">${[
      [L(['消息起点', 'History starts']), esc(tsTime(cfg.since))], [L(['可阅读成员', 'Readers']), `<span translate="no">${esc(names)}</span>`], [L(['共享附件', 'Shared attachments']), esc(media)],
      [L(['已采集消息', 'Collected messages']), estimated.count], [L(['消息约', 'Messages, about']), fmtBytes(estimated.estimated_message_bytes)],
      [L(['附件约', 'Attachments, about']), fmtBytes(estimated.known_media_bytes) + (estimated.unknown_media_count ? L([`，另有 ${estimated.unknown_media_count} 个大小未知`, `, plus ${estimated.unknown_media_count} of unknown size`]) : '')]
    ].map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join('')}</dl>${cfg.base ? `<p class="sub">${L(['保存后会重新同步所选历史', 'Saving re-syncs the selected history'])}</p>` : ''}`);
    $('tsScopeForm').querySelectorAll('input,nt-select').forEach(x => x.disabled = true);
    drDirty('drTmSources'); $('tsScopeError').textContent = '';
    put($('tsScopeFoot'), `<button onclick="tsScopeEdit(tsScope.index,true)">${L(['返回修改', 'Edit scope'])}</button><button class="pri" onclick="tsScopeSave(this)">${L(['保存范围', 'Save scope'])}</button>`);
    preview.scrollIntoView({block:'nearest'});
  } catch(e) {if(!live())return;$('tsScopeError').textContent=preview?'':e.message;if(preview){put(preview,`<p class="tm-warn" role="alert">${L(['没有保存。','Not saved. '])}${esc(tr(e.message))}</p>`);put($('tsScopeFoot'),`<button onclick="tsScopeEdit(tsScope.index,true)">${L(['返回修改','Edit scope'])}</button><button class="mini" onclick="tsScopePreview()">${L(['重新预估','Retry estimate'])}</button>`);}}
}
async function tsScopeSave(button) {
  const current = tsScope, cfg = structuredClone(current.draft); button.disabled = true;
  try {
    const result = await tsRequest('/api/teams/sources', {configure: cfg});
    if (tsScope !== current || !$('drTmSources').open) return;
    drDirtySet.delete('drTmSources');
    const b = current.directory.bound[current.index]; b.local = {...b.local, ...result.grant};
    tsScopeFrame(`<h3>${L(['共享范围已保存', 'Sharing scope saved'])}</h3><p class="sub">${result.sync_pending ? L(['消息同步待完成', 'Message sync is pending']) : L(['来源在线采集后，消息自动同步', 'Messages sync automatically while the source collects them'])}</p>${result.sync_error ? `<p class="tm-warn">${esc(result.sync_error)}</p>` : ''}`, `<button class="pri" onclick="tsScopeReopen()">${L(['查看范围', 'View scope'])}</button>`);
  } catch(e) { if (tsScope === current && $('drTmSources').open) { $('tsScopeError').textContent = e.message; button.disabled = false; } }
}
function tsScopeState(index, state) {
  const b = tsScope.directory.bound[index], local = b.local;
  const label = state === 'revoked' ? L(['撤销共享', 'Revoke sharing']) : state === 'paused' ? L(['暂停新增', 'Pause updates']) : L(['恢复同步', 'Resume sync']);
  tsScopeFrame(`<h3 translate="no">${esc(b.name)}</h3><p>${state === 'revoked' ? L(['撤销后成员无法继续读取此来源。已经导出或离线保存的内容无法收回。', 'Revocation blocks further reads. Previously exported or offline copies cannot be withdrawn.']) : state === 'paused' ? L(['停止同步新增消息，已共享历史仍可阅读', 'Stop syncing new messages. Shared history remains readable.']) : L(['按原有范围恢复同步', 'Resume syncing within the existing scope'])}</p>`, `<button onclick="tsScopeList()">${L(['返回', 'Back'])}</button><button class="${state === 'revoked' ? 'danger' : 'pri'}" onclick="tsScopeSetState(${index},'${state}',this)">${label}</button>`);
}
async function tsScopeSetState(index, state, button) {
  const current = tsScope, local = current.directory.bound[index].local; button.disabled = true;
  try { await tsRequest('/api/teams/sources', {state:{id:local.id, version:local.version, state, confirm:true}}); if (tsScope === current && $('drTmSources').open) tsScopeReopen(); }
  catch(e) { if (tsScope === current && $('drTmSources').open) { $('tsScopeError').textContent = e.message; button.disabled = false; } }
}
function tmLoadingState(label){return `<div class="tm-loading" role="status" aria-live="polite" aria-busy="true"><span class="tm-loading-spinner" aria-hidden="true"></span><span>${esc(L(label))}</span></div>`;}
const tsTabSeg = () => `<span class="seg"><button class="act" id="tsWorkTab" onclick="tsProjectTab('work')">${L(['事项', 'Items'])}</button><button id="tsChatTab" onclick="tsProjectTab('chats')">${L(['群聊', 'Chats'])}</button><button id="tsMaterialTab" onclick="tsProjectTab('materials')">${L(['资料','Materials'])}</button><button id="tsActivityTab" onclick="tsProjectTab('activity')">${L(['动态','Activity'])}</button></span>`;
function tsScopeBtn(o) {
  const project = tsMineProject(o);
  return o.meta.authority==='enterprise'?`<button class="mini" onclick="tsCorpScope(${jsq(o.team)},${jsq(o.meta.obj)})">${L(['共享范围','Sharing scope'])}</button>`:project ? `<button class="mini" onclick="tsScopeOpen(${+project})">${L(['共享范围', 'Sharing scope'])}</button>` : '';
}
function tsProjectTabs(o,heading='') {
  return `<div class="ts-project-tabs">${heading}${tsTabSeg()}<span class="grow"></span>${tsScopeBtn(o)}</div><div id="tsReadHost" hidden></div><div id="tmProjectMaterials" hidden></div>`;
}
let tmProjectTabState={};
function tsProjectTab(tab,source=null,sourceObject=null) {
  tsReadCancel(true);tsReleaseMedia();
  if(tmObj)tmProjectTabState={namespace:tm?.namespace,team:tmObj.team,obj:tmObj.meta.obj,tab};
  const chats = tab === 'chats',materials=tab==='materials',activity=tab==='activity'; $('tmProjectWork').hidden = chats||materials||activity; $('tsReadHost').hidden = !chats;$('tmProjectMaterials').hidden=!materials;if($('tmProjectActivity'))$('tmProjectActivity').hidden=!activity;if($('wkBdR')&&view==='wk')$('wkBdR').hidden=chats||materials||activity;tmMaterialReadSeq++;
  $('tsWorkTab').classList.toggle('act', !chats&&!materials&&!activity); $('tsChatTab').classList.toggle('act', chats);$('tsMaterialTab').classList.toggle('act',materials);$('tsActivityTab')?.classList.toggle('act',activity);
  if(materials)tmProjectMaterials();
  if (!chats) { tsReadSeq++; tsReleaseMedia(); return; }
  const o = tmObj;
  tsRead = {team:o.team, obj:sourceObject||o.meta.obj, viewObj:o.meta.obj, user:tm.me, source, requiredSource:!!source, page:0, high:null};
  tsReadLoad();
}
const tsReadLive = state => tsRead === state && tm?.me === state.user && $('tsReadHost')?.offsetParent && ((view === 'tm' && tmSel === (state.viewObj||state.obj) && tmCur === state.team) || (view === 'wk' && wkTm === state.team + '/' + (state.viewObj||state.obj)));
async function tsReadLoad(quiet = false, reuseDirectory = quiet) {
  const state = tsRead; if (!state || !tsReadLive(state)) return;
  if(!quiet&&!reuseDirectory&&state.directoryTask){state.directoryTask.abort();state.directoryTask=null;}
  if (tsReadTask) { if(quiet){tsReadPending=true;return;} tsReadCancel(); }
  const task = {state,controller:new AbortController()};tsReadTask=task;
  tsReading = true; const seq = ++tsReadSeq;
  const read = url => tsRequest(url,undefined,{signal:task.controller.signal});
  if (!quiet) put($('tsReadHost'), tmLoadingState(['正在读取共享群聊…','Loading shared chats…']));
  try {
    let dir = (reuseDirectory && state.dir) || await read(tsQuery('/api/teams/sources', {team:state.team, obj:state.obj, refresh:0}));
    const cachedDirectory=!!dir.grants.length;
    if(!cachedDirectory){dir=await read(tsQuery('/api/teams/sources',{team:state.team,obj:state.obj,refresh:1}));state.directoryChecked=Date.now();}
    if (seq !== tsReadSeq || !tsReadLive(state)) return;
    state.dir = dir;
    if(state.requiredSource&&!dir.grants.some(g=>g.id===state.source))throw new Error(L(['引用的群来源已不在当前授权范围内','The cited chat source is no longer authorized']));
    if (!dir.grants.some(g => g.id === state.source)) { state.source = dir.grants[0]?.id || null; state.page = 0; state.high = null; }
    const grant = dir.grants.find(g => g.id === state.source);
    const marker=JSON.stringify([grant?.id,grant?.version,grant?.read_source||'shared']);
    if(state.readMarker!==marker){tsReleaseMedia();state.media={};state.readMarker=marker;state.page=0;state.high=null;}
    let messages = null;
    if (grant && !grant.waiting_key && grant.state !== 'revoked') {
      const query = {team:state.team, obj:state.obj, id:state.source, version:grant.version, size:50, page:state.page || 1, latest:state.page?0:1, high_water_seq:state.high};
      messages = await read(tsQuery('/api/teams/messages', query));
    }
    if (seq !== tsReadSeq || !tsReadLive(state)) return;
    const key = JSON.stringify([state.source, messages?.list, messages?.page, messages?.total, messages?.high_water_seq, tsStatus(messages?.grant || grant, messages?.offline || dir.offline), dir.grants.map(g => [g.id,g.version,g.meta?.name,g.waiting_key,g.media,tsStatus(g,dir.offline)])]);
    if (!quiet || key !== state.renderKey) { state.messages = messages; state.renderKey = key; tsReadDraw(); }
    if(cachedDirectory)tsReadRefreshDirectory(state);
  } catch(e) { if (seq === tsReadSeq && tsReadLive(state)) { state.messages = null; state.renderKey = null; tsReleaseMedia(); put($('tsReadHost'), `<p class="tm-warn" role="alert">${esc(e.message)}</p><button onclick="tsReadLoad()">${L(['重新读取', 'Retry'])}</button>`); } }
  finally { if(tsReadTask===task){tsReadTask=null;tsReading=false;if(tsReadPending){tsReadPending=false;tsReadLoad(true);}} }
}
function tsReadRefreshDirectory(state){
  if(state.directoryTask || Date.now()-(state.directoryChecked||0)<5000)return;
  const controller=new AbortController();state.directoryTask=controller;state.directoryChecked=Date.now();
  tsRequest(tsQuery('/api/teams/sources',{team:state.team,obj:state.obj,refresh:1}),undefined,{signal:controller.signal}).then(dir=>{
    if(state.directoryTask!==controller||!tsReadLive(state))return;
    const changed=JSON.stringify(state.dir)!==JSON.stringify(dir);
    state.freshDirectory=dir;state.dir=dir;
    const grant=dir.grants.find(g=>g.id===state.source);
    const marker=JSON.stringify([grant?.id,grant?.version,grant?.read_source||'shared']);
    if(marker!==state.readMarker){
      tsReadCancel();tsReleaseMedia();state.messages=null;state.renderKey=null;state.high=null;state.page=0;
      tsReadLoad();
    }else if(changed && state.messages)tsReadDraw();
  }).catch(()=>{}).finally(()=>{if(state.directoryTask===controller)state.directoryTask=null;});
  // Message/media endpoints remain authoritative for access. Slow checks never queue behind a poll.
}
function tsReadChoose(index) {
  const target=tsRead?.dir?.grants?.[index];if(!target||!tsReadLive(tsRead))return;
  tsReadCancel();tsRead.requiredSource=false; tsRead.source = target.id; tsRead.page = 0; tsRead.high = null;
  tsRead.messages = null; tsRead.renderKey = null; tsReleaseMedia();
  put($('tsReadHost'), tmLoadingState(['正在读取共享群聊…','Loading shared chats…']));
  tsReadLoad(false,true);
}
function tsReadPage(page) { tsReadCancel(); tsReleaseMedia(); tsRead.page = page; tsRead.high = tsRead.messages.high_water_seq; tsReadLoad(false,true); }
function tsReadLatest() { tsReadCancel(); if(tsRead.page)tsReleaseMedia(); tsRead.page = 0; tsRead.high = null; tsReadLoad(false,true); }
function tsReadDraw() {
  tsRead?.mediaObserver?.disconnect();
  const kept=new Map([...document.querySelectorAll('#tsMessageList .ts-media[data-media-id]')].filter(el=>el.querySelector('img,video,audio')).map(el=>[el.dataset.mediaId,[...el.querySelectorAll('img,video,audio')]]));
  const s = tsRead, dir = s.dir, g = dir.grants.find(g => g.id === s.source), m = s.messages;
  if (!g) return put($('tsReadHost'), dsNone('chat', L(['暂无共享群聊', 'No shared chats']), L(['来源人开启共享后，消息显示在此', 'Messages appear after the source owner enables sharing'])));
  const prior = $('tsMessageList'), oldTop = prior?.scrollTop || 0, atEnd = !prior || prior.scrollHeight - prior.clientHeight - oldTop < 40;s.stickToEnd=atEnd;
  put($('tsReadHost'), `<div class="ts-reader${dir.grants.length===1?' single':''}"><aside class="ts-chat-list">${dir.grants.map((x,i) => `<button class="kb-t${x.id === s.source ? ' act' : ''}" onclick="tsReadChoose(${i})"><b translate="no">${esc(x.meta?.name || L(['等待来源钥匙', 'Waiting for source key']))}</b><span>${tsStatus(x,dir.offline)}</span></button>`).join('')}</aside><section class="ts-chat-main"><div class="ts-read-head"><b translate="no">${esc(g.meta?.name || L(['共享群聊', 'Shared chat']))}</b><span class="grow"></span><span class="sub">${tsStatus(m?.grant || g, m?.offline || dir.offline)}</span></div>`
    + ((m?.offline || dir.offline) ? `<p class="tm-warn">${L(['以下为已同步历史，最新消息暂未更新', 'Showing synced history. New messages are not yet available.'])}</p>` : '')
    + (g.state === 'paused' ? `<p class="sub">${L(['已暂停新增，历史仍可阅读', 'Updates paused. History remains readable.'])}</p>` : '')
    + `<div id="tsMessageList" class="ts-messages wx-convo" onscroll="if(tsRead)tsRead.stickToEnd=this.scrollHeight-this.clientHeight-this.scrollTop<40">${g.waiting_key ? `<p class="sub">${L(['等待来源电脑上线递交共享钥匙', 'Waiting for the source computer to deliver the sharing key'])}</p>` : !m?.list?.length ? `<p class="sub">${L(['授权范围内暂无已同步消息', 'No messages have synced within this scope yet'])}</p>` : tsChatMessages(m.list,g)}</div>
    <div class="ts-read-foot"><span class="sub">${g.state==='paused'?L(['已暂停新增','Updates paused']):m?.read_source==='local'||g.read_source==='local'?L(['本机实时读取','Reading local messages']):m?.offline||dir.offline?L(['已同步历史','Synced history']):L(['自动同步中 · 约5秒检查','Syncing · checked about every 5s'])}${m ? ` · ${m.total} ${L(['条消息', 'messages'])}` : ''}</span><span class="grow"></span>${m && m.page > 1 ? `<button class="mini" onclick="tsReadPage(${m.page-1})">${L(['上一页', 'Previous'])}</button>` : ''}${m && m.page*50 < m.total ? `<button class="mini" onclick="tsReadPage(${m.page+1})">${L(['下一页', 'Next'])}</button>` : ''}<button class="mini" onclick="tsReadLatest()">${L(['最新消息', 'Latest'])}</button></div></section></div>`);
  for(const el of document.querySelectorAll('#tsMessageList .ts-media[data-media-id]'))if(kept.has(el.dataset.mediaId)){const nodes=kept.get(el.dataset.mediaId);if(!nodes.every(node=>el.contains(node)))el.append(...nodes);}
  const visibleUrls=new Set([...document.querySelectorAll('#tsMessageList .ts-media img,#tsMessageList .ts-media video,#tsMessageList .ts-media audio')].map(node=>node.src));
  for(const url of tsObjectUrls)if(!visibleUrls.has(url)){if(picList.includes(url)){$('dlgPic').close();$('picImg').src='';picList=[];}URL.revokeObjectURL(url);tsObjectUrls.delete(url);}
  tsObserveImages(s,g);
  if ($('tsMessageList')) $('tsMessageList').scrollTop = atEnd ? $('tsMessageList').scrollHeight : oldTop;
}
const tsMediaKind=type=>({'图片':'images',image:'images',images:'images','语音':'audio',audio:'audio','视频':'video','小视频':'video',video:'video','文件':'files',file:'files',files:'files'})[type];
function tsChatMessages(messages,grant){
  let last=0;
  return messages.map((m,i)=>{
    const at=+m.ts||0,gap=!last||at-last>=300;last=at;
    if(m.system||['系统','系统消息','撤回','system','10000','10002'].includes(String(m.type)))return `<div class="wx-sys" translate="no">${esc(m.text||L(['系统消息','System message']))}</div>`;
    const kind=tsMediaKind(m.type),placeholder=kind==='images'&&grant.media?.images&&/^\[?(图片|image)\]?$/i.test((m.text||'').trim());
    const link=/^https?:\/\//i.test(m.url||'')?wxLinkCard(m):'';
    return `${gap&&at?`<div class="wx-sys">${esc(tsTime(at))}</div>`:''}<article class="wx-msg${m.self===true?' me':''}" data-message="${esc(m.message_id)}" translate="no">${m.self===true?'':`<span class="wx-from">${esc(m.nickname||L(['未知成员','Unknown sender']))}</span>`}${link||(placeholder?'':`<span class="wx-bubble">${wxEmo(esc(m.text||''))}</span>`)}${tsMessageMedia(m,grant,i)}</article>`;
  }).join('');
}
function tsObserveImages(state,grant){
  if(!grant.media?.images||!$('tsMessageList'))return;
  state.mediaObserver=new IntersectionObserver(entries=>{for(const entry of entries)if(entry.isIntersecting){state.mediaObserver.unobserve(entry.target);if(!tsReadLive(state))continue;const index=+entry.target.dataset.index,button=entry.target.querySelector('button');if(button&&!button.disabled)tsMediaList(index,button);}},{root:$('tsMessageList'),rootMargin:'120px'});
  (state.messages?.list||[]).forEach((m,i)=>{const el=$('tsMedia'+i);if(tsMediaKind(m.type)==='images'&&el&&!el.querySelector('img')){el.dataset.index=String(i);state.mediaObserver.observe(el);}});
}
function tsMessageMedia(message, grant, index) {
  const kind = tsMediaKind(message.type);
  if (!kind) return '';
  return `<div class="ts-media" id="tsMedia${index}" data-media-id="${esc(message.message_id)}">${grant.media?.[kind] ? `<button class="mini" onclick="tsMediaList(${index},this)">${L(['查看附件', 'View attachment'])}</button>` : `<span class="sub">${L(['附件未共享', 'Attachment not shared'])}</span>`}</div>`;
}
function tsMediaLive(state,source,marker,index,id){return tsReadLive(state)&&state.source===source&&state.readMarker===marker&&state.messages?.list?.some(message=>message.message_id===id);}
function tsMediaList(index,button){
  const state=tsRead,source=state.source,marker=state.readMarker,id=state.messages?.list?.[index]?.message_id;
  if(!id||!tsMediaLive(state,source,marker,index,id))return;
  state.mediaJobs ||= new Map();state.mediaController ||= new AbortController();
  button.disabled=true;
  if(state.mediaJobs.has(id))return state.mediaJobs.get(id);
  const signal=state.mediaController.signal,jobs=state.mediaJobs;
  const job=(state.mediaQueue||Promise.resolve()).catch(()=>{}).then(()=>{
    if(!signal.aborted&&tsMediaLive(state,source,marker,index,id)){const current=state.messages.list.findIndex(message=>message.message_id===id);const target=$('tsMedia'+current)?.querySelector('button');if(target)return tsMediaListLoad(current,target,signal);}
  }).finally(()=>{if(jobs.get(id)===job)jobs.delete(id);});
  jobs.set(id,job);state.mediaQueue=job;return job;
}
async function tsMediaListLoad(index, button, signal) {
  const state = tsRead, source=state.source, marker=state.readMarker, message = state.messages.list[index],kind=tsMediaKind(message.type); button.disabled = true;
  try {
    const data = {team:state.team, obj:state.obj, id:state.source, message_id:message.message_id};
    const r = await tsRequest(tsQuery('/api/teams/media',data),undefined,{signal});
    if (!tsMediaLive(state,source,marker,index,message.message_id)) return;
    index=state.messages.list.findIndex(row=>row.message_id===message.message_id);
    state.media = {...state.media, [message.message_id]: r.list};
    put($('tsMedia'+index), r.list.length ? r.list.map((x,j) => `<button class="mini" onclick="tsMediaOpen(${index},${j},this)">${esc(x.name)} · ${fmtBytes(x.bytes)}</button>`).join(' ') : `<span class="sub">${L(['附件尚未同步', 'Attachment not yet synced'])}</span> <button class="mini" onclick="tsMediaList(${index},this)">${L(['重新读取', 'Retry'])}</button>`);
      if(kind==='images')for(let part=0;part<r.list.length;part++){if(r.list[part].kind==='images'){const target=$('tsMedia'+index)?.querySelectorAll('button')[part];if(target)await tsMediaOpen(index,part,target,signal);}}
  } catch(e) { if (!signal?.aborted && tsMediaLive(state,source,marker,index,message.message_id) && $('tsMedia'+index)) { put($('tsMedia'+index), `<span class="tm-warn">${esc(e.message)}</span> <button class="mini" onclick="tsMediaList(${index},this)">${L(['重新读取', 'Retry'])}</button>`); } }
}
async function tsMediaOpen(index, part, button, signal = tsRead?.mediaController?.signal) {
  const state = tsRead, source=state.source, marker=state.readMarker, message = state.messages.list[index], media = state.media[message.message_id][part]; button.disabled = true;
  try {
    const r = await fetch(tsQuery('/api/teams/media',{team:state.team,obj:state.obj,id:state.source,message_id:message.message_id,object:media.object}),{signal});
    if (!r.ok) { let t = await r.text(); try { t = JSON.parse(t).error || t; } catch {} throw new Error(oneLang(t)); }
    const blob = await r.blob();
    if (!tsMediaLive(state,source,marker,index,message.message_id)) return;
    index=state.messages.list.findIndex(row=>row.message_id===message.message_id);
    if (blob.size !== media.bytes) throw new Error(L(['附件大小不匹配', 'Attachment size does not match']));
    const url = URL.createObjectURL(blob); tsObjectUrls.add(url);
    const node = document.createElement(media.kind === 'images' ? 'img' : media.kind === 'audio' ? 'audio' : media.kind === 'video' ? 'video' : 'a');
    if(media.kind==='images')node.addEventListener('load',()=>{const box=$('tsMessageList');if(box&&state.stickToEnd&&tsReadLive(state))box.scrollTop=box.scrollHeight;},{once:true});
    if (media.kind === 'files') { node.href = url; node.download = media.name; node.textContent = L(['下载文件', 'Download file']); $('tsMedia'+index).append(node); node.click(); }
    else { node.src = url; if (media.kind === 'images') {node.alt = media.name;node.onclick=()=>{const fresh=state.dir?.grants?.find(g=>g.id===state.source);if(tsMediaLive(state,source,marker,index,message.message_id)&&fresh?.media?.images&&state.messages.list.some(m=>m.message_id===message.message_id))picOpen([url],0,[media.name]);};} else node.controls = true; $('tsMedia'+index).append(node); }
    button.disabled = media.kind !== 'files';
  } catch(e) { if (!signal?.aborted && tsMediaLive(state,source,marker,index,message.message_id) && button.isConnected) { button.disabled = false; const err = document.createElement('span'); err.className = 'tm-warn'; err.textContent = e.message; button.after(err); } }
}
setInterval(() => { if (!tsRead || !tsReadLive(tsRead)) { tsReadCancel(true);tsReleaseMedia(); return; } if (!document.hidden && !tsRead.page) tsReadLoad(true); }, 2500);

