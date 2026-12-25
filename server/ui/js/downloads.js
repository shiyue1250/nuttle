// 来源列表（数据页、首页等用）。侧栏「我的数据」 撤掉：它和导航看着一样、没有层级，比例条的轨道随数字宽度伸缩，
// 飞书 2 条的条看着比微信 4000 条还长（用户截图）；各平台的条数改在「数据」页看
function renderSideSrc(sources) { sideSources = platLabels(sources); }
function sideOpen(name) { prWant = name; prFocus = null; pagePr = 1; prSel.clear(); prFilters = []; prSort = null; prFav = false; $('prKw').value = ''; tab('pr'); }
// 一个平台只剩一个来源（评论等子实体已并进详情）时，直接用平台名：「微信视频号」而不是「视频号视频」
function platLabels(sources) {
  const recs = sources.filter(s => s.kind === 'record');
  for (const s of recs) {
    // 一个平台下有多个来源（微信：公众号、视频号、收藏、聊天…）时用来源自己的名字，否则都叫「微信」分不清
    const c = catOf(s.platform);
    s.platLabel = c && recs.filter(x => catOf(x.platform) === c).length === 1 ? L(c.name) : '';
  }
  return sources;
}
function srcLabel(s) {
  if (s.platform === 'bot-web') return L(['网上 · Bot 抓取', 'Web · Read by Bot']);
  if (s.platLabel) return s.platLabel;
  if(s.platform==='wechat-local'&&s.entity==='message')return W('微信 · 聊天消息','WeChat · Messages');
  if (s.kind === 'resource') { const c = CATALOG.find(c => (c.plugins || []).includes(s.plugin)); return c ? L(c.name) : String(s.plugin || '').replace(/^official\./, ''); }
  // 没起过名字的来源：别把「phone · link」、整条接口地址直接摆出来
  if (s.label === s.platform + ' · ' + s.entity) return appOf(s.platform, s.entity).name + ' · ' + kindName(s.entity);
  if (s.platform === 'local' && s.label === s.name) return L(['其他', 'Other']) + ' · ' + String(s.name).split('/').filter(Boolean).pop();
  return (LANG === 'en' && s.label_en) || s.label || s.name;
}
// 下载管理：任务入库，统一查看、打开、重试、删除；进度随轮询刷新
let dlState='', dlSeq=0, dlPaused=null, dlParsing=false, dlCurrent=new Map();
// 出错的话留在链接框下面；办成了的弹一下就走
function dlNote(msg='',repair=false){
  put($('dlNote'),esc(msg)+(repair?` <button type="button" class="nds-link" onclick="dlComponents()">${W('管理组件','Manage components')}</button>`:''));
}
function dlMessage(msg,failed=false,repair=false){
  dlNote(failed?msg:'',failed&&repair);
  if(!failed)toast(msg);
}
function dlComponents(){
  tab('sc');
  scGo('scComp');
}
function dlIssue(message){
  if(/空间不足|空间不够|磁盘已满|磁盘空间|磁盘满|ENOSPC|not enough space|no space left|disk full|os error (?:112|28)\b/i.test(message))return 'disk';
  if(/缺少.{0,12}组件|组件.{0,16}(?:缺失|未装|未安装|找不到|启动失败|安装失败|缺少|不可用)|(?:ffmpeg|yt-dlp).{0,16}(?:missing|not found)|missing (?:video |media )?component/i.test(message))return 'component';
  return '';
}
async function dlQueueChange(btn){
  if(dlPaused===null||btn.getAttribute('aria-disabled')==='true')return;
  const next=!dlPaused,g=teamPageGeneration;
  btn.setAttribute('aria-disabled','true');
  try{
    const r=await postJ('/api/downloads',{paused:next});
    if(g!==teamPageGeneration)return;
    if(r.paused!==next)throw Error(W('无法确认队列状态','Unable to verify queue state'));
    dlPaused=r.paused;
    dlMessage(next?W('已暂停领取，正在下载的文件会继续','Queue paused. Active downloads will finish.'):W('已继续队列','Queue resumed'));
    await loadDownloads();
  }catch(e){if(g===teamPageGeneration)dlMessage(e.message,true);}
  finally{btn.setAttribute('aria-disabled',String(dlPaused===null));}
}
async function dlTab(s){
  dlState=s;
  $('dlList').setAttribute('aria-busy','true');
  try{await loadDownloads();}finally{$('dlList').removeAttribute('aria-busy');}
  fadeIn($('dlList'));
}
async function dlOriginal(id){
  const item=dlCurrent.get(id),rid=item?.resource_id,g=teamPageGeneration;
  const valid=()=>view==='dl'&&teamPageGeneration===g&&resumeAllowed()&&dlCurrent.get(id)?.resource_id===rid;
  if(!rid||!valid())return;
  try{
    const data=await req('/api/thread?resource='+rid);
    if(!valid())return;
    if(+data.resource?.id!==rid||!data.platform||!data.kind||!data.id)throw Error(W('未找到对应原帖','Source post unavailable'));
    return openThread({platform:data.platform,kind:data.kind,id:data.id},data,valid);
  }catch(e){if(valid())toast(e.message);}
}
// 小红书专辑（d.album）是一个文件夹：bytes / total 是篇数；下的时候能取消，下好了能更新、补视频
function dlNotes(d){
  const n=d.bytes||0,t=d.total||0;
  if(!t)return '';
  if(d.state!=='done')return W(`${n} / ${t} 篇`,`${n} / ${t} notes`);
  return W(`${n} 篇`,`${n} notes`)+(t>n?W(` · ${t-n} 篇已不可见`,` · ${t-n} unavailable`):'');
}
function dlRow(d){
  const al=d.album,id=+d.id,job=d.shot,done=d.state==='done'&&d.exists,gone=d.state==='done'&&!d.exists;
  const working=['downloading','processing'].includes(d.state),queued=d.state==='queued';
  const shotFailed=done&&job?.state==='fail';
  const err=tr((shotFailed?job.err:d.state==='failed'&&d.error)||'');
  const bad=gone||d.state==='failed'||shotFailed;
  const pct=d.total?Math.max(0,Math.min(100,Math.floor(100*d.bytes/d.total))):0;
  const title=d.title||W('（无标题）','(untitled)'),name=String(d.path||'').split(/[\\/]/).pop();
  const media=done&&d.resource_id>0&&/\.(mp4|mov|m4v|webm|mkv)$/i.test(name)&&resumeAllowed();
  let label=({
    queued:W('排队中','Queued'),downloading:al&&!d.total?W('读取中','Reading'):W('下载中','Downloading'),
    processing:d.plugin==='link'||/youtube/.test(d.plugin||'')?W('合成中','Merging'):W('解密中','Decrypting'),
    done:W('已完成','Complete'),failed:W('下载失败','Download failed')
  })[d.state]||d.state;
  if(gone)label=W('文件丢失','Missing file');
  else if(shotFailed)label=W('拆镜头失败','Shot detection failed');
  else if(d.issue==='disk')label=W('空间不足','Low disk space');
  else if(d.issue==='component')label=W('组件缺失','Missing component');
  else if(done&&job)label=({run:W('拆镜头中','Detecting shots'),wait:W('等待拆镜头','Shots queued'),done:W('拆镜头完成','Shots ready')})[job.state]||label;
  // 下好了、也没在拆镜头的不写状态：能播放就是好了；只有没完成和出错的才标
  if(done&&!job)label='';
  const size=al?dlNotes(d):d.total&&!done?`${fmtBytes(d.bytes||0)} / ${fmtBytes(d.total)}`:(d.bytes||d.total)?fmtBytes(d.bytes||d.total):'';
  const meta=[platName(d.plugin||''),al?al.owner:'',size,fmtAgo(d.updated||d.created)].filter(Boolean).join(' · ');
  const act=(call,text,cls='ghost-pill row-act-sm')=>`<button type="button" class="${cls}" onclick="${call}">${text}</button>`;
  const shots=media?act(`dlStoryboard(${+d.resource_id})`,W('原片与分镜','Source and shots'),'ghost'):'';
  const retry=shotFailed?act(`dlShotRetry(${id},this)`,W('重试拆镜头','Retry shots')):act(`dlRetry(${id},this)`,W('重试','Retry'));
  const primary=working?`<span class="dl-working"><progress max="100" ${d.total?`value="${pct}"`:''} aria-label="${esc(label)}"></progress>${d.total?pct+'%':''}</span>${al?act(`dlCancelOne(${id},this)`,W('取消','Cancel')):''}`:
    queued?act(`dlCancelOne(${id},this)`,W('取消排队','Cancel queued')):
    d.issue==='component'?act('dlComponents()',W('修复组件','Fix components')):
    d.issue==='disk'&&!shotFailed?act(`dlNewDir(${id},this)`,W('更换目录并重试','Change folder and retry')):
    bad?retry:mdvGoodAsset(d)?act(`mdvPlayer(${id})`,mdvAssetType(d.path)==='image'?W('查看','View'):W('播放','Play')):act(`dlOpen(${id})`,W('打开','Open'));
  const options=working||queued?'':wkMore(
    (bad&&d.issue?retry.replace('ghost-pill row-act-sm','ghost'):'')+
    (al?act(`openUrl(${jsq(al.url)})`,W('打开专辑','Open album'),'ghost'):d.resource_id>0&&resumeAllowed()?act(`dlOriginal(${id})`,W('查看原帖','Source post'),'ghost'):'')+
    (mdvGoodAsset(d)?act(`dlOpen(${id})`,W('用系统应用打开','Open externally'),'ghost'):'')+
    (done&&al?act(`dlRetry(${id},this)`,W('更新','Update'),'ghost'):'')+
    (al?.videos&&!al.video?act(`dlRetry(${id},this,true)`,W(`下载视频（${al.videos}）`,`Download videos (${al.videos})`),'ghost'):'')+
    (al&&bad&&d.exists?act(`dlOpen(${id})`,W('打开','Open'),'ghost'):'')+
    (done&&!al?act(`dlOpen(${id},true)`,W('打开所在文件夹','Show in folder'),'ghost')+shots:'')+
    act(`dlRemove(${id})`,W('移出列表','Remove from list'),'ghost')+
    (done||al&&d.exists?act(`dlDelFile(${id},this)`,W('删除文件…','Delete file…'),'ghost danger-t'):''));
  return `<article class="dl-row" data-did="${id}" data-q="${esc([title,platName(d.plugin||''),name,al?.owner].join(' ').toLowerCase())}">
    <span class="dl-cv" aria-hidden="true">${ndsIcon(al?'folder':/\.(mp4|mov|m4v|webm|mkv)$/i.test(name)?'play':'download')}${d.cover?`<img src="${esc(cimg(d.cover))}" alt="" loading="lazy" decoding="async" referrerpolicy="no-referrer" onerror="this.remove()">`:''}</span>
    <div class="dl-info"><b translate="no">${esc(title)}</b>
      <span title="${esc(d.path||'')}">${label?`<span class="nds-state${bad?' bad':working||queued?' busy':''}">${esc(label)}</span>${meta?' · ':''}`:''}${esc(meta)}</span>
      ${gone||err?`<span class="dl-error">${esc(gone?W('原文件已不存在，可重新下载','The original file is missing. Download it again.'):err)}</span>`:''}</div>
    <div class="dl-ops">${primary}${options}</div></article>`;
}
async function loadDownloads(){
  const seq=++dlSeq,g=teamPageGeneration,mode=dlState;
  const valid=()=>seq===dlSeq&&g===teamPageGeneration&&view==='dl';
  const query=['active','failed','done'].includes(mode)?mode:'';
  let r,shots;
  try{
    [r,shots]=await Promise.all([req('/api/downloads?state='+query),
      resumeAllowed()?req('/api/shotq').catch(()=>null):null]);
    if(!Array.isArray(r.items))throw Error(W('下载队列暂不可用','Queue unavailable'));
  }catch(e){
    if(valid()){
      dlMessage(e.message,true);
      put($('dlList'),`<div class="nds-empty"><button class="ghost-pill" onclick="loadDownloads()">${W('重试','Retry')}</button></div>`);
    }
    return;
  }
  if(!valid())return;
  const c=r.counts||{},shotsByRid=new Map((shots?.items||[]).map(job=>[job.rid,job]));
  dlPaused=typeof r.paused==='boolean'?r.paused:null;
  const rows=r.items.filter(d=>!dlHide.has(d.id)).map(d=>{
    const shot=shotsByRid.get(d.resource_id);
    const issue=dlIssue(d.state==='failed'?d.error:d.state==='done'&&d.exists&&shot?.state==='fail'?shot.err:'');
    return {...d,shot,issue};
  });
  const items=['component','disk'].includes(mode)?rows.filter(d=>d.issue===mode):rows;
  // 组件缺失、空间不足只在真有这种任务时才多出一格
  const n=k=>rows.filter(d=>d.issue===k).length;
  const tabs=[['',W('全部','All'),c.all],['active',W('进行中','Active'),c.active],['done',W('已完成','Complete'),c.done],['failed',W('失败','Failed'),c.failed],
    ['component',W('组件缺失','Components'),n('component')],['disk',W('空间不足','Disk space'),n('disk')]]
    .filter(([k,,n])=>!['component','disk'].includes(k)||n||k===mode).map(([k,name,n])=>[k,name+(n?' '+n:'')]);
  put($('dlSeg'),tabs.map(([key,name])=>`<button type="button" data-s="${key}" class="${key===mode?'act':''}" aria-pressed="${key===mode}" onclick="dlTab('${key}')">${name}</button>`).join(''));
  $('dlCancelQ').hidden=!c.queued;
  $('dlCancelQ').textContent=W(`移出排队 ${c.queued}`,`Remove queued (${c.queued})`);
  $('dlDir').title=W('保存到 ','Saved to ')+(r.dir||'');
  const sw=$('dlQueue');
  sw.classList.toggle('on',dlPaused===false);sw.setAttribute('aria-checked',String(dlPaused===false));sw.setAttribute('aria-disabled',String(dlPaused===null));
  put($('dlStatus'),dlPaused===null?W('服务待更新','Update required'):dlPaused?W('队列已暂停','Queue paused'):W('下载队列','Queue'));
  $('dlStatus').classList.toggle('warn',!!dlPaused);
  $('dlUrlBtn').disabled=dlParsing||dlPaused===null;
  $('dlUrl').placeholder=W('粘贴视频或小红书专辑链接','Paste a video or RedNote album link');
  $('dlUrl').setAttribute('aria-label',W('媒体链接','Media link'));
  $('dlQ').placeholder=W('搜索文件名、来源…','File or source…');
  $('dlQ').setAttribute('aria-label',W('搜索下载','Search downloads'));
  if(!dlParsing)$('dlUrlBtn').textContent=W('解析链接','Read link');
  if($('dlList').querySelector('details.more[open]'))return;
  dlCurrent=new Map(items.map(d=>[d.id,d]));
  // 一条都没有时不摆筛选、搜索和底栏
  const none=!c.all&&!mode;
  $('dlSeg').hidden=$('dlQ').hidden=$('dlFoot').hidden=$('dlClearB').hidden=none;
  const empty=none?dsNone('download',W('暂无下载任务','No downloads yet'),W('在上方粘贴链接，或从已浏览的原帖中勾选','Paste a link above, or choose media from posts you have viewed'),`<button type="button" class="ghost-pill" onclick="tab('pr')">${W('从原帖勾选媒体','Choose media from posts')}</button>`)
    :dsNone('download',W('没有这类下载任务','No matching downloads'));
  const focus=document.activeElement,row=focus?.closest('#dlList .dl-row');
  const index=row?[...row.querySelectorAll('button,summary')].indexOf(focus):-1;
  put($('dlList'),items.length?items.map(dlRow).join('')+`<div id="dlNoMatch" hidden>${dsMiss(W('没有匹配的下载','No matching downloads'),"$('dlQ').value='';dlFilterQ()")}</div>`:empty);
  if(index>=0&&!row.isConnected)$('dlList').querySelector(`[data-did="${row.dataset.did}"]`)?.querySelectorAll('button,summary')[index]?.focus({preventScroll:true});
  const more=[c.active?W(`进行中 ${c.active}`,`${c.active} active`):'',!shots&&resumeAllowed()?W('拆镜头状态未更新','Shot status unavailable'):''].filter(Boolean).join(' · ');
  put($('dlFoot'),`<span id="dlCount"></span><span>${more}</span>
    <button type="button" class="nds-link" onclick="tab('pr')">${W('从原帖勾选媒体','Choose media from posts')} ${ndsIcon('arrow')}</button>`);
  dlFilterQ();
}
function dlFilterQ(){
  const q=$('dlQ').value.trim().toLowerCase();
  let count=0;
  $('dlList').querySelectorAll('.dl-row').forEach(x=>{
    x.hidden=!!q&&!x.dataset.q.includes(q);
    if(!x.hidden)count++;
  });
  if($('dlNoMatch'))$('dlNoMatch').hidden=count>0;
  if($('dlCount'))put($('dlCount'),W(`${count} 条`,`${count} downloads`));
}
async function dlCancelOne(id,btn){
  const item=dlCurrent.get(id),running=item?.album&&item.state==='downloading';
  if(!item||!running&&item.state!=='queued'||btn.disabled)return;
  btn.disabled=true;
  try{
    await req('/api/downloads',{method:'DELETE',headers:{'content-type':'application/json'},body:JSON.stringify({id})});
    dlMessage(running?W('已取消，下好的保留在文件夹里','Cancelled. Finished notes stay in the folder.'):W('已取消排队，原始记录保留','Removed from queue. The original record is unchanged.'));
  }catch(e){dlMessage(e.message,true);}
  finally{btn.disabled=false;loadDownloads();poll();}
}
async function dlShotRetry(id,btn){
  const job=dlCurrent.get(id)?.shot;
  if(!job||job.state!=='fail'||btn.disabled||!resumeAllowed())return;
  btn.disabled=true;
  try{
    await postJ('/api/shotq',{add:[job]});
    dlMessage(W('已重新加入拆镜头队列','Shot detection requeued'));
    sqTick();loadDownloads();
  }catch(e){dlMessage(e.message,true);}
  finally{btn.disabled=false;}
}
async function dlNewDir(id,btn){
  const item=dlCurrent.get(id),g=teamPageGeneration;
  if(!item||item.issue!=='disk')return;
  const next=await askPop(btn,{title:W('更换下载目录','Change download folder'),
    msg:W('填写新的绝对路径。保存后更改后续下载的位置，并重试该文件。','Enter an absolute path. This changes the folder for future downloads and retries this file.'),
    value:state?.download_dir_effective||state?.download_dir||'',ok:W('保存并重试','Save and retry')});
  if(next===null||g!==teamPageGeneration||view!=='dl')return;
  if(!next.trim())return dlMessage(W('尚未填写目录路径','Enter a folder path'),true);
  try{
    await postJ('/api/settings',{download_dir:next.trim()});
    if(g===teamPageGeneration&&view==='dl')await dlRetry(id,btn);
  }catch(e){dlMessage(e.message,true);}
}
async function dlOpen(id, folder) { const r = await post('/api/downloads/open', { id, folder: !!folder }); if (r.error) toast(r.error); }
async function dlRetry(id,btn,video){
  if(btn?.disabled)return;
  if(btn)btn.disabled=true;
  const ok=dlCurrent.get(id)?.state==='done';
  try{await postJ('/api/downloads/retry',video?{id,video}:{id});dlMessage(ok?W('已加入下载队列','Added to the queue'):W('已提交重试','Retry submitted'));}
  catch(e){dlMessage(e.message,true,dlIssue(rawErr(e))==='component');}
  finally{if(btn)btn.disabled=false;loadDownloads();poll();}
}
// 移出列表能撤销（方案 6.3 铁律②）：先从列表里藏起来，提示条给「撤销」，6 秒后才真的删记录；文件不动
const dlHide = new Set();
function dlRemove(id) {
  dlHide.add(id); loadDownloads();
  const t = setTimeout(async () => {
    const r = await fetch('/api/downloads', { method: 'DELETE', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ id }) }).then(r => r.json()).catch(e => ({ error: e.message }));
    dlHide.delete(id);
    if (r.error) toast(r.error);
    loadDownloads(); poll();
  }, 6000);
  toast(L(['已移出列表，文件保留', 'Removed from the list — the file stays']), { label: L(['撤销', 'Undo']), run: () => { clearTimeout(t); dlHide.delete(id); loadDownloads(); } });
}
// 删除文件不可撤销：在这一行的「⋯」旁边确认（方案 6.3 决策树：不可撤销的单项用贴边小弹层）
async function dlDelFile(id, el) {
  const at = el.closest('.dl-row')?.querySelector('.more>summary') || el, al = dlCurrent.get(id)?.album;
  if (await askPop(at, { title: al ? L(['删除整个专辑文件夹？', 'Delete the whole album folder?']) : L(['删除该文件？', 'Delete this file?']), msg: L(['文件将从磁盘删除，无法恢复', 'The file is deleted from disk; this can’t be undone']), input: false, danger: true, ok: L(['删除文件', 'Delete file']) }) === null) return;
  const r = await fetch('/api/downloads', { method: 'DELETE', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ id, delete_file: true }) }).then(r => r.json()).catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  loadDownloads(); poll();
}
// 移出所有排队中的（批量下载后几百个排队原来撤不掉）；正在下的照常下完
async function dlCancelQueued() {
  if (await askPop(null, { title: L(['移出排队中的下载？', 'Remove queued downloads?']), msg: L(['正在下载的不受影响', 'Downloads in progress keep going']), input: false, danger: true, ok: L(['移出', 'Remove']) }) === null) return;
  const r = await post('/api/downloads/clear', { queued: true });
  if (r.error) return toast(r.error);
  toast(L([`已移出 ${r.removed} 个`, `Removed ${r.removed}`])); loadDownloads(); poll();
}
async function dlClear() {
  if (await ask({ title: L(['清空已结束的下载记录？', 'Clear finished downloads?']), msg: L(['已下载的文件保留', 'Downloaded files will stay on this computer.']), input: false, ok: L(['清空记录', 'Clear history']), danger: true }) === null) return;
  const r = await post('/api/downloads/clear', {});
  if (r.error) return toast(r.error);
  toast(L([`已清空 ${r.removed} 条`, `Cleared: ${r.removed}`])); loadDownloads();
}
// 打开下载目录（原来打不开没有任何提示）
const dlOpenDir = () => post('/api/downloads/open', { dir: true }).then(r => r.error && toast(r.error), e => toast(e.message));
let dlDirN = 0, dlDirBusy = false;   // dlDirN：第几次打开编辑（84A：取消再开后，旧响应不动新一次编辑）
function dlDirEditing(on) {
  $('dlDirView').hidden = on; $('dlDirActs').hidden = on; $('dlDirEdit').hidden = !on;
  if (on) { dlDirN++; $('dlDirNote').textContent = ''; }
  if (on) { $('dlDirInput').value = state.download_dir || state.download_dir_effective || ''; setTimeout(() => { $('dlDirInput').focus(); $('dlDirInput').select(); }, 20); }
}
// 保存：保存键与回车共用一把锁，只发一次；只确认发出去的路径——回来时还是这次编辑且没再改才收起，
// 又改了留在编辑区说明未存；失败保留输入；已取消 / 另开了编辑，旧结果只提示
async function saveDlDir() {
  if (dlDirBusy) return;
  dlDirBusy = true;
  const n = dlDirN, v = $('dlDirInput').value.trim(), note = t => { $('dlDirNote').textContent = t; };
  let r;
  try { r = await post('/api/settings', { download_dir: v }); } catch (e) { r = { error: e.message }; }
  dlDirBusy = false;
  const here = !$('dlDirEdit').hidden && dlDirN === n;
  if (r.error) return here ? note(L([`没有保存：${r.error}`, `Not saved: ${r.error}`])) : toast(L([`下载位置未更改：${r.error}`, `Download folder not changed: ${r.error}`]));
  poll();
  if (!here) return toast(L(['下载位置已更改', 'Download folder changed']));
  if ($('dlDirInput').value.trim() !== v) return note(L(['上次提交已保存，当前更改尚未保存', 'The last submit was saved; your newer changes aren’t']));
  dlDirEditing(false);
  toast(L(['下载位置已更改', 'Download folder changed']));
}
