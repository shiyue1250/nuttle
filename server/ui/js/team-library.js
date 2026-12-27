async function tmAct(b, done) {
  const generation = teamPageGeneration;
  const r = await post('/api/teams', b).catch(e => ({ error: e.message }));
  if (generation !== teamPageGeneration) return null;
  if (r.need_login) { loginPop(); return null; }
  if (r.error) { toast('✗ ' + r.error); return null; }
  tm = r;
  if (view === 'tm') tmRender();
  if (view === 'wk' && wkCur === -2) wkTmPage();
  if (done) toast(done);
  loadHome();
  return r;
}
// 资料页签能共享的：知识主题；收藏、关注清单一人一份，共享过的不再列。empty = 空状态里的实体按钮
function tmLibActs(t, empty) {
  const mine = k => Object.entries(tm.shares || {}).some(([src, v]) => src === k + ':0' && v.team === t.id);
  const c = empty ? 'ghost-pill' : 'ghost', a = empty ? 'this' : "this.closest('details')";
  return (tm?.realm==='enterprise'?`<button class="${c}" onclick="tmAdminOpen('hosted',{team:${jsq(t.id)},project:null})">${L(['AI 来源','AI sources'])}</button>`:'')+`<button class="${empty ? 'btn-ok' : 'ghost'}" onclick="tmShareTopic(${a})">${L(['共享知识主题…', 'Share a topic…'])}</button>`
    + (mine('favs') ? '' : `<button class="${c}" onclick="tmShareMine('favs',${a})">${L(['共享收藏…', 'Share saved items…'])}</button>`)
    + (mine('follows') ? '' : `<button class="${c}" onclick="tmShareMine('follows',${a})">${L(['共享关注清单…', 'Share follow list…'])}</button>`);
}
// 团队页（重做）：页签在页头（同知识页「主题 / 事物」），右边只放当前页签的一个动作，团队级的收进 ⋯；
// 空的时候一句标题、一行说明、动作；成员是一张卡片（头像 + 名字 + 身份 · 加入日期，同在做「成员与客户」）
let tmMaterialState=null,tmMaterialReadSeq=0;
function tmMaterialReset(){tmMaterialState=null;tmMaterialReadSeq++;drDirtySet.delete('drTmMaterials');const d=$('drTmMaterials');if(d?.open)d.close();put($('tmMaterialsBody'),'');put($('tmMaterialsFoot'),'');}
$('drTmMaterials').addEventListener('close',()=>{if(!$('drTmMaterials').open)tmMaterialReset();});
$('drTmMaterials').addEventListener('cancel',e=>{if(tmMaterialState?.busy)e.preventDefault();});
function tmMaterialLive(s){return !!s&&tmMaterialState===s&&$('drTmMaterials').open&&view===s.view&&tmCorpLive(s);}
function tmMaterialAfterWait(s){if(tmMaterialLive(s))return true;if(tmMaterialState===s)tmMaterialReset();return false;}
function tmMaterialWritable(){return tm?.realm!=='enterprise'||tm.enterprise_writable;}
function tmMaterialRows(o=tmObj){const meta=tmObjectMeta(o?.team,o?.meta?.obj)||o?.meta;return (meta?.materials||(tm?.teams||[]).find(t=>t.id===o?.team)?.library||[]).filter(m=>m.readable&&(m.scope_project===o?.meta?.obj||m.reference&&m.visibility==='team'));}
const tmMaterialRefCommands=new Map();
function tmMaterialRefId(c,action,material,base){const key=JSON.stringify([c.namespace,c.generation,c.team,c.obj,action,material,base]);if(!tmMaterialRefCommands.has(key)){if(tmMaterialRefCommands.size>=128)tmMaterialRefCommands.delete(tmMaterialRefCommands.keys().next().value);tmMaterialRefCommands.set(key,tmCorpKey());}return tmMaterialRefCommands.get(key);}
function tmTable(head,rows,empty,kind=''){
  return `<table class="tm-table ${kind}"><thead><tr>${head.map(([label,cls])=>`<th scope="col" class="${cls||''}">${L(label)}</th>`).join('')}</tr></thead><tbody>${rows||`<tr><td class="tm-empty" colspan="${head.length}">${empty}</td></tr>`}</tbody></table>`;
}
function tmProjectMaterials(){
  const o=tmObj,host=$('tmProjectMaterials');if(!o||!host)return;const rows=tmMaterialRows(o),can=tmMaterialWritable()&&!o.ctx?.readonly&&!['archived','unassigned'].includes(o.meta.enterprise?.state);
  if(tmMaterialViewState&&!rows.some(m=>m.obj===tmMaterialViewState.material)){tmMaterialViewState=null;$('drTmMaterialRead')?.close();}
  const row=m=>`<tr><td><button class="tm-row-title" title="${esc(m.title||'')}" onclick="tmMaterialRead(${jsq(m.obj)})">${esc(m.title||L(['资料','Material']))}</button></td><td translate="no">${tmFrom(m)||'—'}</td><td>${m.updated?esc(tsTime(m.updated)):'—'}</td><td>${L(m.reference?['全队可见','Whole team']:['项目成员','Project members'])}</td><td class="tm-col-actions"><button class="ghost mini" onclick="tmMaterialRead(${jsq(m.obj)})">${L(['阅读','Read'])}</button>${can&&((m.reference?m.ref_actor:m.owner)===tm.me||o.meta.owner===tm.me)?`<button class="ghost mini danger-t" onclick="tmMaterialRevoke(${jsq(m.obj)},this)">${L(m.reference?['移除引用','Unlink']:['删除','Delete'])}</button>`:''}</td></tr>`;
  put(host,`<div class="tm-table-toolbar"><p class="sub">${L(['项目资料 · '+rows.length+' 份','Project materials · '+rows.length])}</p>${can?`<button class="mini" onclick="tmMaterialCreate()">${L(['新建资料','New material'])}</button><button class="mini" onclick="tmMaterialOpen()">${L(['从已有资料共享','Share existing'])}</button>`:''}</div>${tmTable([[['名称','Name'],''],[['创建人','Created by'],'tm-col-person'],[['更新时间','Updated'],'tm-col-time'],[['可见范围','Audience'],'tm-col-status'],[['操作','Actions'],'tm-col-actions']],rows.map(row).join(''),L(['暂无资料。新建一份，或从已有资料共享。','No materials yet. Create one or share existing materials.']),'tm-material-table')}`);
}
const tmWhoIs = user => { for (const t of tm?.teams || []) { const m = (t.members || []).find(m => m.user === user); if (m?.nick) return m.nick; } return '#' + user; };
let tmMaterialViewState=null;
async function tmMaterialRead(obj){
  const root=tmObj,c=tmCorpContext(root?.team,root?.meta?.obj);if(!tmCorpLive(c)||!tmMaterialRows(root).some(m=>m.obj===obj))return;
  const s={...c,material:obj};tmMaterialViewState=s;const d=tmEnsureDrawer('drTmMaterialRead',L(['资料详情','Material details']));put(d.querySelector('.dbd'),tmLoadingState(['正在读取资料…','Loading material…']));put(d.querySelector('.dft'),'');drOpen('drTmMaterialRead');
  const live=()=>tmMaterialViewState===s&&tmCorpLive(s)&&d.open;
  try{const o=await req(`/api/teams/object?team=${encodeURIComponent(c.team)}&obj=${encodeURIComponent(obj)}`);if(!live())return;
    const current=tmMaterialRows().find(m=>m.obj===obj);if(!o?.meta?.readable||!current||(!current.reference&&o.meta.scope_project!==c.obj)||(current.reference&&o.meta.visibility!=='team'))throw new Error(L(['资料已撤销或不在当前项目范围内','Material was revoked or is outside this project']));
    const render={topic:tmTopicHtml,favs:tmFavsHtml,follows:tmFollowsHtml}[o.meta.kind];if(!render)throw new Error(L(['不支持的资料类型','Unsupported material type']));put(d.querySelector('.dbd'),render(o));
  }catch(e){if(live())put(d.querySelector('.dbd'),errBar(L(['无法读取这份资料','Couldn’t load this material']),e.message,`tmMaterialRead(${jsq(obj)})`));}
}
async function tmMaterialRefresh(c){
  if(!tmCorpLive(c))return;if(view==='tm')await tmRender();else await wkTmPage();
  if(tmCorpLive(c)&&tmObj?.meta?.obj===c.obj&&$('tsMaterialTab'))tsProjectTab('materials');
}
async function tmMaterialRevoke(obj,anchor){
  const root=tmObj,c=tmCorpContext(root?.team,root?.meta?.obj),m=tmMaterialRows(root).find(m=>m.obj===obj);if(!m||!tmCorpLive(c)||!tmMaterialWritable()||(m.reference?m.ref_actor:m.owner)!==tm.me&&root.meta.owner!==tm.me)return;
  const yes=await askPop(anchor,{title:L(m.reference?['移除此项目的资料引用？','Remove this material reference?']:['撤销此项目的资料共享？','Revoke this project material?']),msg:L(m.reference?['仅移除此项目的引用。团队资料原件、全队阅读权限及其它项目的引用保留。','Only this project reference is removed. The original team material, whole-team access and other project references remain.']:['项目成员将不能再读取这份共享资料；个人原件及共享到其它项目的资料保留。','Project members will lose access to this shared material. The personal original and shares to other projects remain.']),actions:[['no',L(['取消','Cancel'])],['yes',L(m.reference?['移除引用','Remove reference']:['撤销共享','Revoke share']),'danger']]});
  if(yes!=='yes'||!tmCorpLive(c))return;const body=m.reference?{material_ref:{team:c.team,project:c.obj,material:obj,action:'unlink',base:m.ref_revision,request_id:tmMaterialRefId(c,'unlink',obj,m.ref_revision)}}:{unshare:{team:c.team,obj}};const r=await tmAct(body);if(r)await tmMaterialRefresh(c);
}
async function tmMaterialOpen(){
  const o=tmObj;if(!o?.meta||!tmMaterialWritable()||['archived','unassigned'].includes(o.meta.enterprise?.state)||!tmCorpLive(tmCorpContext(o.team,o.meta.obj)))return;
  const s={...tmCorpContext(o.team,o.meta.obj),view,title:o.meta.title,scope:'project',selected:new Set(),topics:null,error:'',busy:false};tmMaterialState=s;drOpen('drTmMaterials');tmMaterialRender();
  try{const k=await req('/api/kb');if(!tmMaterialAfterWait(s))return;s.topics=k.topics||[];}catch(e){if(tmMaterialAfterWait(s))s.error=e.message;}
  if(tmMaterialLive(s))tmMaterialRender();
}
function tmMaterialChoices(s){const t=(tm?.teams||[]).find(t=>t.id===s.team),root=t?.projects?.find(p=>p.obj===s.obj);const refs=s.scope==='project'?(t?.library||[]).filter(m=>m.readable&&m.visibility==='team'&&!m.scope_project).map(m=>{const r=root?.material_refs?.find(r=>r.id===m.obj);return {key:'ref:'+m.obj,reference:true,material:m.obj,name:(m.title||L(['团队资料','Team material']))+' · '+L(['引用 · 保留全队可见','Reference · remains visible to the whole team']),base:r?.revision||0,linked:!!r?.active};}):[];return [...(s.topics||[]).map(t=>({key:'topic:'+t.id,kind:'topic',id:t.id,name:t.name})),{key:'favs:0',kind:'favs',id:0,name:L(['公开网页收藏','Saved public webpages'])},{key:'follows:0',kind:'follows',id:0,name:L(['关注的作者与关键词','Followed authors and keywords'])},...refs];}
function tmMaterialPick(key,on){const s=tmMaterialState;if(!tmMaterialLive(s)||s.busy||!tmMaterialChoices(s).some(x=>x.key===key))return;if(on)s.selected.add(key);else s.selected.delete(key);tmMaterialRender();}
function tmMaterialScope(value){const s=tmMaterialState;if(!tmMaterialLive(s)||s.busy||!['project','team'].includes(value))return;s.scope=value;if(value==='team')for(const key of s.selected)if(key.startsWith('ref:'))s.selected.delete(key);tmMaterialRender();}
async function tmMaterialReload(){const s=tmMaterialState;if(!tmMaterialLive(s)||s.busy)return;s.busy=true;tmMaterialRender();try{const r=await post('/api/teams',{refresh:true});if(!tmMaterialAfterWait(s))return;if(r.error)throw new Error(r.error);tm=r;for(const x of tmMaterialChoices(s))if(x.linked)s.selected.delete(x.key);s.error=tmMaterialWritable()?'':L(['当前账号只读，不能修改资料','The current account is read-only']);}catch(e){if(tmMaterialAfterWait(s))s.error=e.message;}if(tmMaterialAfterWait(s)){s.busy=false;tmMaterialRender();}}
function tmMaterialRender(){
  const s=tmMaterialState;if(!tmMaterialLive(s))return;$('tmMaterialsTitle').textContent=L(['共享资料','Share materials']);$('tmMaterialsError').hidden=!s.error;$('tmMaterialsError').textContent=s.error;$('tmMaterialsClose').disabled=s.busy;
  put($('tmMaterialsBody'),`<p translate="no">${esc(s.title)}</p><p class="sub">${L(['只共享选中的资料，个人原件保留', 'Only what you select is shared; originals stay'])}</p><label class="set-row"><span>${L(['共享到','Share with'])}</span><nt-select ${s.busy?'disabled':''} onchange="tmMaterialScope(this.value)"><option value="project"${s.scope==='project'?' selected':''}>${L(['此项目成员','This project’s members'])}</option><option value="team"${s.scope==='team'?' selected':''}>${L(['团队资料 · 全队可见','Team library · whole team'])}</option></nt-select></label>${s.topics===null?`<p class="sub" role="status">${L(['正在读取本机资料列表…','Loading your material list…'])}</p>`:tmMaterialChoices(s).map(x=>`<label class="set-row"><span translate="no">${esc(x.name)}${x.linked?' · '+L(['已引用','Already referenced']):''}</span><input type="checkbox" ${s.selected.has(x.key)||x.linked?'checked':''} ${s.busy||x.linked?'disabled':''} onchange="tmMaterialPick(${jsq(x.key)},this.checked)"></label>`).join('')}`);
  put($('tmMaterialsFoot'),`<button class="mini" ${s.busy?'disabled':''} onclick="drClose('drTmMaterials')">${L(['取消','Cancel'])}</button>${s.error?`<button class="mini" ${s.busy?'disabled':''} onclick="tmMaterialReload()">${L(['刷新范围','Refresh audience'])}</button>`:''}<button class="pri" ${s.busy||!tmMaterialWritable()||s.topics===null||!tmMaterialChoices(s).some(x=>s.selected.has(x.key)&&!x.linked)?'disabled':''} onclick="tmMaterialSave()">${L(s.busy?['正在共享…','Sharing…']:['共享所选资料','Share selected'])}</button>`);
}
async function tmMaterialSave(){
  const s=tmMaterialState;if(!tmMaterialLive(s)||s.busy||!tmMaterialWritable()||!s.selected.size)return;const scope=s.scope,selected=tmMaterialChoices(s).filter(x=>s.selected.has(x.key)&&!x.linked);if(!selected.length)return;
  const yes=await askPop($('tmMaterialsFoot'),{title:L(['确认共享范围','Confirm sharing audience']),msg:(s.scope==='project'?L(['新共享的本人资料仅此项目当前及后续加入的成员可读；引用已有团队资料仍全队可见','New personal shares are limited to current and future project members; referenced team materials remain visible to the whole team']):L(['团队所有成员可读，资料进入团队资料库；不会标为仅项目成员可见','All team members can read these materials in the team library; they are not limited to this project']))+'\n'+selected.map(x=>x.name).join(W('、', ', ')),actions:[['no',L(['取消','Cancel'])],['yes',L(['确认共享','Confirm share']),'pri']]});
  if(yes!=='yes')return;if(!tmMaterialAfterWait(s)||!tmMaterialWritable()||s.scope!==scope)return;s.busy=true;s.error='';tmMaterialRender();
  try{for(const x of selected){if(!tmMaterialAfterWait(s))return;const body=x.reference?{material_ref:{team:s.team,project:s.obj,material:x.material,action:'link',base:x.base,request_id:tmMaterialRefId(s,'link',x.material,x.base)}}:{share:{team:s.team,kind:x.kind,id:x.id,...(s.scope==='project'?{scope_project:s.obj}:{})}};const r=await post('/api/teams',body);if(!tmMaterialAfterWait(s))return;if(r.error)throw new Error(r.error);tm=r;s.selected.delete(x.key);}
    if(!tmMaterialLive(s))return;drDirtySet.delete('drTmMaterials');tmMaterialReset();toast(L(['所选资料已共享','Selected materials shared']));
    if(s.scope==='project')await tmMaterialRefresh(s);else if(tmCorpLive(s)){tmCur=s.team;tmTab='lib';tmSel=null;tab('tm');}
  }catch(e){if(tmMaterialAfterWait(s)){s.error=e.message;s.busy=false;tmMaterialRender();}}
}
const tmLibrary = { scope:null, query:'', kind:'' };
const tmLibraryKinds = () => [['', L(['全部资料','All materials'])], ['topic', L(['知识主题','Topics'])], ['favs', L(['对标与素材','Benchmarks'])], ['follows', L(['关注清单','Follow lists'])]];
function tmLibraryScope(t) {
  const scope=JSON.stringify([tm?.realm,tm?.namespace||'',teamPageGeneration,t.id]);
  if(tmLibrary.scope!==scope){tmLibSel=null;ndsTeamTab='library';ndsTeamRevoke();Object.assign(tmLibrary,{scope,query:'',kind:'',project:'',item:null,detail:false});}
}
let tmLibSel = null;
function tmLibraryRow(o) {
  const name={favs:L([`${tmFrom(o)} 的收藏`,`${tmFrom(o)}’s saved items`]),follows:L([`${tmFrom(o)} 的关注清单`,`${tmFrom(o)}’s follow list`])}[o.kind]||esc(o.title||L(['资料','Material']));
  const kind=tmLibraryKinds().find(([k])=>k===o.kind)?.[1]||L(['资料','Material']);
  return `<tr><td><button class="tm-row-title" onclick="tmLibraryRead(${jsq(o.obj)})">${name}</button></td><td>${kind}</td><td translate="no">${tmFrom(o)||'—'}</td><td>${o.updated?esc(tsTime(o.updated)):'—'}</td><td>${L(o.scope_project?['项目成员','Project members']:['全队可见','Whole team'])}</td><td class="tm-col-actions"><button class="ghost mini" onclick="tmLibraryRead(${jsq(o.obj)})">${L(['阅读','Read'])}</button>${tmLibraryCanDelete(o)?`<button class="ghost mini danger-t" onclick="tmLibraryDelete(${jsq(o.obj)},this)">${L(['删除','Delete'])}</button>`:''}</td></tr>`;
}
function tmLibraryCanDelete(o){return tmMaterialWritable()&&(o.mine||tmTeam()?.role==='owner');}
// Personal teams have one permission-filtered list for project and general
// materials. Company projects continue to use their own capability checks.
let tmPersonRequest=null,tmPersonFilter=null;
const tmStudioProjects=t=>(t?.projects||[]).filter(p=>p.readable&&p.authority!=='enterprise');
const tmStudioProject=(t,obj)=>tmStudioProjects(t).find(p=>p.obj===obj);
const tmPeople=(t,scope)=>{
  const group=scope?tmStudioProject(t,scope):null;
  const ids=new Set((group?.members||[]).map(m=>m?.user??m));
  return (t?.members||[]).filter(m=>m.left==null&&(!scope||ids.has(m.user)));
};
const tmStudioLabel=(t,obj)=>obj?tmStudioProject(t,obj)?.title||W('项目资料','Project material'):W('团队通用','Whole team');
const tmMemberIn=(p,u)=>p.owner===u||(p.members||[]).some(m=>(m?.user??m)===u);
const tmStudioKinds=o=>tmLibraryKinds().find(([k])=>k===o.kind)?.[1]||W('资料','Material');
const tmStudioName=o=>({favs:W('公开网页收藏','Saved webpages'),follows:W('关注清单','Follow list')})[o.kind]||o.title||tmStudioKinds(o);
let tmDocDraft=null;
function tmDocCurrent(d){
  if(!d||d!==tmDocDraft||!tmCorpLive(d)||tmTab!=='lib'||tm?.realm!=='public'||tm.me!==d.user||!tm.signed_in)return false;
  const t=tmTeam();
  return (!d.object||ndsTeamReadable(t).some(x=>x.obj===d.object&&x.mine&&x.sharer===d.user&&x.authority!=='enterprise'&&(x.scope_project||null)===d.project))&&
    (!d.project||!!tmStudioProject(t,d.project));
}
async function tmDocClose(force=false){
  const d=tmDocDraft;
  if(!d)return;
  if(!force&&(d.busy||d.dirty&&await ask({title:W('放弃未保存的资料？','Discard this unsaved document?'),input:false,ok:W('放弃','Discard'),danger:true})===null))return;
  tmDocDraft=null;
  $('tmDocSheet').close();$('tmDocForm').replaceChildren();$('tmDocFooter').replaceChildren();$('tmDocError').textContent='';
}
$('tmDocSheet').addEventListener('cancel',e=>{e.preventDefault();tmDocClose();});
function tmEditMaterial(edit=false){
  const t=tmTeam(),state=ndsMaterial;
  if(!t||view!=='tm'||tmTab!=='lib'||tm.realm!=='public'||!tm.signed_in||tmDocDraft||teamNeedsReopen)return;
  if(edit&&(!tmDocEditable(state,t)||state.index||tmLibSel!==state.meta.obj))return;
  const object=edit?state.meta.obj:null,source=edit?state.doc:null;
  const project=edit?state.meta.scope_project||null:tmStudioProject(t,tmLibrary.project)?.obj||null;
  const d=tmDocDraft={...tmCorpContext(t.id),user:tm.me,object,project,base:edit?state.meta.ver:0,
    title:source?.name||'',body:source?.summary||'',id:tmCorpKey(),dirty:false,busy:false,review:null};
  if(!tmDocCurrent(d)){tmDocClose(true);return;}
  ndsLabel($('tmDocExit'),W('关闭','Close'));
  $('tmDocExit').disabled=false;$('tmDocError').textContent='';
  tmDocFormShow(d);
  $('tmDocSheet').showModal();$('tmDocName').focus();
}
function tmDocVisibility(d){
  const t=tmTeam(),members=tmPeople(t,d.project);
  const scope=tmStudioLabel(t,d.project);
  return `<div class="team-audience"><b translate="no">${esc(scope)}</b> · ${d.project?W('仅项目成员可见','Project members only'):W('团队成员可见','Visible to every member')}<p translate="no">${esc(members.map(m=>m.nick||'#'+m.user).join(L(['、',', ']))||'—')}</p></div>`;
}
function tmDocFormShow(d){
  if(!tmDocCurrent(d))return;
  d.review=null;
  const t=tmTeam();
  $('tmDocHeading').textContent=d.object?W('编辑资料','Edit material'):W('新建资料','New material');
  const form=$('tmDocForm');
  form.innerHTML=`<label>${W('标题','Title')}<input type="text" id="tmDocName" autocomplete="off" value="${esc(d.title)}" required maxlength="80" placeholder="${W('资料名称','Material name')}"></label>
   <label>${W('归属','Shared with')}<nt-select id="tmDocOwner" ${d.object?'disabled':''}><option value="">${W('团队通用','Whole team')}</option>
     ${tmStudioProjects(t).map(p=>`<option value="${esc(p.obj)}" ${d.project===p.obj?'selected':''}>${esc(p.title)}</option>`).join('')}</nt-select></label>
   <label>${W('内容','Content')}<textarea rows="10" maxlength="10000" id="tmDocText" required placeholder="${W('输入正文','Write the document')}">${esc(d.body)}</textarea></label>
   <div id="tmDocPeople">${tmDocVisibility(d)}</div>`;
  if(d.projectOnly)$('tmDocOwner').querySelector('option[value=""]')?.remove();
  const changed=()=>{
    if(!tmDocCurrent(d)||d.busy)return;
    d.title=$('tmDocName').value;d.body=$('tmDocText').value;d.dirty=true;d.id=tmCorpKey();
    if(!d.object)d.project=$('tmDocOwner').value||null;
    $('tmDocPeople').innerHTML=tmDocVisibility(d);
  };
  $('tmDocName').oninput=changed;$('tmDocText').oninput=changed;$('tmDocOwner').onchange=changed;
  form.onsubmit=e=>{
    e.preventDefault();if(!tmDocCurrent(d)||d.busy)return;
    if(!d.title.trim()||!d.body.trim()){$('tmDocError').textContent=W('尚未填写标题和正文','Enter both a title and content');return;}
    if(d.object&&tmTeam().library.find(x=>x.obj===d.object)?.ver!==d.base)return tmDocConflict(d);
    tmDocConfirm(d);
  };
  $('tmDocFooter').innerHTML=`<button type="button" class="ghost-pill" onclick="tmDocClose()">${W('取消','Cancel')}</button><button class="btn-ok" type="submit" form="tmDocForm">${W('核对可见范围','Check visibility')}</button>`;
}
function tmDocConfirm(d){
  if(!tmDocCurrent(d))return;
  if(d.projectOnly&&(!d.project||!tmStudioProjects(tmTeam()).some(p=>p.obj===d.project))){
    $('tmDocError').textContent=W('尚未选择可写的项目','Choose a writable project');return;
  }
  const users=tmPeople(tmTeam(),d.project).map(m=>m.user).sort((a,b)=>a-b);
  if(!users.includes(d.user)||!users.every(x=>Number.isSafeInteger(x)&&x>0)){$('tmDocError').textContent=W('可见成员不完整，需刷新团队','Incomplete audience. Refresh the team.');return;}
  d.review=users;
  $('tmDocError').textContent='';
  $('tmDocHeading').textContent=W('确认保存范围','Confirm visibility');
  const form=$('tmDocForm');
  form.innerHTML=`<h3 translate="no">${esc(d.title)}</h3>${tmDocVisibility(d)}<div class="team-proof" translate="no">${esc(d.body)}</div>`;
  form.onsubmit=e=>{e.preventDefault();tmDocPublish(d);};
  $('tmDocFooter').innerHTML=`<button type="button" class="ghost-pill">${W('返回编辑','Edit')}</button><button type="submit" form="tmDocForm" id="tmDocSave" class="btn-ok">${d.object?L([`保存第 ${d.base+1} 版`,`Save version ${d.base+1}`]):W('创建并共享','Create and share')}</button>`;
  $('tmDocFooter').firstElementChild.onclick=()=>tmDocFormShow(d);
  $('tmDocFooter').firstElementChild.focus();
}
async function tmDocConflict(d){
  if(!tmDocCurrent(d)||!d.object)return;
  try{
    const item=await req('/api/teams/object?'+new URLSearchParams({team:d.team,obj:d.object}));
    if(!tmDocCurrent(d))return;
    const m=item.meta,doc=item.data;
    if(item.team!==d.team||!m?.readable||!m.mine||m.obj!==d.object||m.sharer!==tm.me||doc?.document_schema!==1||doc.author!==tm.me||
      (m.scope_project||null)!==d.project||m.ver!==doc.version||!(m.ver>d.base))throw Error(W('无法核对新版，需保留草稿并刷新','Keep the draft and refresh to check the new version'));
    $('tmDocHeading').textContent=W('核对资料变更','Review changes');
    $('tmDocError').textContent='';
    $('tmDocForm').innerHTML=`<h3>${L([`当前第 ${m.ver} 版`,`Current version ${m.ver}`])} · ${esc(doc.name)}</h3><div class="team-proof" translate="no">${esc(doc.summary)}</div>
      <h3>${W('我的草稿','My draft')} · ${esc(d.title)}</h3><div class="team-proof" translate="no">${esc(d.body)}</div>`;
    $('tmDocForm').onsubmit=e=>e.preventDefault();
    $('tmDocFooter').innerHTML=`<button type="button" class="ghost-pill">${W('继续保留草稿','Keep draft')}</button><button type="button" class="btn-ok">${W('基于新版合并','Merge into latest')}</button>`;
    $('tmDocFooter').firstElementChild.onclick=()=>tmDocFormShow(d);
    $('tmDocFooter').lastElementChild.onclick=()=>{
      if(!tmDocCurrent(d))return;
      d.base=m.ver;d.id=tmCorpKey();
      tmDocFormShow(d);
      const before=document.createElement('details');before.open=true;before.className='team-compare';
      before.innerHTML=`<summary>${W('对照当前版本','Compare latest')} · ${esc(doc.name)}</summary><div class="team-proof" translate="no">${esc(doc.summary)}</div>`;
      $('tmDocForm').prepend(before);
    };
  }catch(e){if(tmDocCurrent(d))$('tmDocError').textContent=e.message;}
}
async function tmDocPublish(d){
  if(!tmDocCurrent(d)||d.busy||!d.review)return;
  const users=tmPeople(tmTeam(),d.project).map(m=>m.user).sort((a,b)=>a-b);
  if(JSON.stringify(users)!==JSON.stringify(d.review)){
    tmDocFormShow(d);$('tmDocError').textContent=W('成员已改变，需重新核对','Members changed. Check again.');return;
  }
  const busy=on=>{d.busy=on;$('tmDocExit').disabled=on;for(const b of $('tmDocFooter').children)b.disabled=on;};
  busy(true);$('tmDocError').textContent='';
  try{
    const r=await postJ('/api/teams',{material_document:{team:d.team,project:d.project,object:d.object,base:d.base,people:d.review,title:d.title,body:d.body,request_id:d.id}});
    if(!tmDocCurrent(d))return;
    const ack=r?.document;
    if(!ack?.object||!Number.isSafeInteger(ack.version)||d.object&&ack.object!==d.object)throw Error(W('保存回执不完整，需核对团队','Incomplete receipt. Check the team.'));
    tmDocClose(true);ndsTeamTab='library';tmLibSel=ack.object;
    Object.assign(tmLibrary,{query:'',kind:'',project:'',detail:true});$('tmBody').dataset.studio='';
    await tmLoad();
    if(d.generation!==teamPageGeneration||view!=='tm'||tmTeam()?.id!==d.team)return;
    const current=ndsTeamReadable(tmTeam()).find(x=>x.obj===ack.object);
    toast(current&&current.ver>=ack.version?L([`已保存第 ${ack.version} 版`,`Version ${ack.version} saved`]):W('已收到保存回执，等待资料同步','Saved. Waiting for the team to sync.'));
  }catch(e){
    if(!tmDocCurrent(d))return;
    $('tmDocError').textContent=e.message;
    await tmLoad();
    if(tmDocCurrent(d)&&d.object&&tmTeam().library.find(m=>m.obj===d.object)?.ver>d.base)await tmDocConflict(d);
  }finally{if(d===tmDocDraft)busy(false);}
}
function tmStudioScope(){
  const t=tmTeam();if(!t||view!=='tm')return;
  const pj=ndsTeamTab==='projects',m=ndsTeamReadable(t).find(x=>x.obj===tmLibSel),owner=pj?tmLibrary.item:tmLibrary.project||m?.scope_project;
  const list=tmStudioProjects(t),cur=tmStudioProject(t,owner)||!pj&&list[0];
  if(!cur)return tmAccessOpen(t.id,pj&&owner||'');
  if(pj||list.length===1)return tsScopeOpen({team:t.id,obj:cur.obj});
  const d=ndsActionStart('choose',W('共享范围','Sharing scope'));
  for(const p of [cur,...list.filter(p=>p.obj!==cur.obj)]){
    ndsOption($('ndsActionBody'),ndsIcon('folder')+`<span translate="no">${esc(p.title)}<small>${L([`${tmPeople(t,p.obj).length} 名参与人`,`${tmPeople(t,p.obj).length} participants`])}</small></span>`+ndsIcon('next'),()=>{
      if(ndsActionLive(d)&&tmTeam()?.id===t.id&&tmStudioProject(tmTeam(),p.obj)){ndsActionReset();tsScopeOpen({team:t.id,obj:p.obj});}
    });
  }
}
function tmDocDisplay(state,cur){
  if(ndsMaterial!==state||!state.host.isConnected||tmLibSel!==cur.obj)return;
  const d=state.doc;
  const versions=[d,...(Array.isArray(d.history)?d.history:[])];
  const edition=$('tmEdition');
  if(versions.length>1){
    put(edition,`<nt-select id="tmDocVersion" aria-label="${W('历史版本','Version history')}">${versions.map((v,i)=>
      `<option value="${i}">${L([`第 ${+v.version} 版`,`Version ${+v.version}`])}${!i?W(' · 当前',' · Current'):''}</option>`).join('')}</nt-select>`);
    $('tmDocVersion').onchange=()=>show(+$('tmDocVersion').value);
  }else edition.textContent=L([`第 ${+d.version} 版`,`Version ${+d.version}`]);
  function show(index){
    const version=versions[index];
    if(!version||ndsMaterial!==state||!state.host.isConnected||tmLibSel!==cur.obj)return;
    state.index=index;
    $('tmDocTitle').textContent=version.name||cur.title;
    $('tmDocRead').hidden=true;
    $('tmDocEdit').hidden=!!index||!tmDocEditable(state,tmTeam());
    $('tmDocRefs').hidden=!!index;
    state.host.innerHTML=(index?`<div class="team-history">${W('正在查看历史版本','Viewing a previous version')} · ${esc(tsTime(version.summary_at))}<button class="nds-link" type="button" onclick="$('tmDocVersion').value='0';$('tmDocVersion').onchange()">${W('回到当前版本','View current')}</button></div>`:'')+
      String(version.summary||'').split(/\n\s*\n/).map(block=>{
        const [h,...lines]=block.split('\n');return lines.length?`<h3 translate="no">${esc(h)}</h3><p translate="no">${esc(lines.join('\n'))}</p>`:`<p translate="no">${esc(h)}</p>`;
      }).join('');
    state.host.closest('article').scrollTop=0;
  }
  show(0);
}
function tmDocEditable(state,t){
  const m=state?.meta;
  return !!(t&&m&&m.kind==='topic'&&state.doc?.document_schema===1&&state.doc.author===tm.me&&state.team===t.id&&
    m.mine&&m.sharer===tm.me&&m.owner===tm.me&&m.authority!=='enterprise'&&tm.realm==='public'&&tmMaterialWritable()&&
    ndsTeamReadable(t).some(x=>x.obj===m.obj&&x.mine&&x.ver===m.ver&&(x.scope_project||null)===(m.scope_project||null)));
}
function tmDocReferences(state,cur){
  const area=$('tmDocRefs'),t=tmTeam();
  if(!area||!t||cur.scope_project||cur.visibility!=='team'||state!==ndsMaterial||!tmCorpLive(state))return;
  const projects=tmStudioProjects(t);
  if(!projects.length)return;
  area.innerHTML=`<h3>${W('项目引用','Project references')}${tmTip(['引用始终是最新版；移除引用后团队原件保留','A reference always shows the latest version; unlinking keeps the team original'])}</h3>`;
  for(const p of projects){
    const ref=p.material_refs?.find(r=>r.id===cur.obj);
    const div=document.createElement('div');
    div.innerHTML=`<span translate="no">${esc(p.title)}</span>`;
    area.append(div);
    const name=ref?.active?W('移除引用','Unlink'):W('引用到项目','Link to project');
    const b=ndsOption(div,name,async()=>{
      const project=tmStudioProject(tmTeam(),p.obj);
      if(ndsMaterial!==state||!tmCorpLive(state)||!project||tmLibSel!==cur.obj||!tmMaterialWritable())return;
      const prior=project.material_refs?.find(r=>r.id===cur.obj);
      if((prior?.revision||0)!==(ref?.revision||0)||!!prior?.active!==!!ref?.active){tmStudioRefresh(tmTeam());return;}
      const action=ref?.active?'unlink':'link',base=ref?.revision||0;
      const request_id=tmMaterialRefId({...state,obj:p.obj},action,cur.obj,base);
      b.disabled=true;
      try{
        const r=await tmAct({material_ref:{team:t.id,project:p.obj,material:cur.obj,action,base,request_id}});
        if(!r||!tmCorpLive(state))return;
        const result=tmStudioProject(tmTeam(),p.obj)?.material_refs?.find(x=>x.id===cur.obj);
        if(!!result?.active===(action==='link')&&result?.revision>base)toast(action==='link'?W('已引用到项目','Linked to project'):W('引用已移除，团队原件保留','Reference removed, original kept'));
        else toast(W('刷新项目后可核对引用状态','Refresh the project to check its references'));
      }finally{if(b.isConnected)b.disabled=false;}
    });
    b.className='nds-link';
  }
}
function tmPersonDetail(t,m,back,stage){
  const history=m.left!=null,owner=t.role==='owner',projects=tmStudioProjects(t).filter(p=>tmMemberIn(p,m.user));
  ndsTeamRevoke();
  const actions=!history&&owner&&m.user!==tm.me?wkMore(`<button class="ghost" onclick="tmTransfer(${+m.user},this.closest('details'))">${W('转让所有者…','Make owner…')}</button><button class="ghost danger-t" onclick="tmRemove(${+m.user},this.closest('details'))">${W('移出团队…','Remove member…')}</button>`):'';
  const invited=owner?(t.invited||[]).map(i=>`<div class="team-project"><span translate="no">${esc(i.email)}</span><button class="nds-link" onclick="tmAct({revoke:{team:${jsq(t.id)},invite:${jsq(i.id)}}})">${W('撤销邀请','Revoke invite')}</button></div>`).join(''):'';
  put(stage,`<article tabindex="0">${back}<div class="team-byline">${ndsIcon('person')}${history?W('已离开','Former member'):tmMemberRole(m)} <span>${esc(wkDay(history?m.left:m.joined))} ${history?W('离开','Left'):W('加入','Joined')}</span></div>
    <h2 translate="no">${esc(m.nick)}</h2><div class="team-meta">${esc(t.name)} · ${L([`${projects.length} 个可见项目`,`${projects.length} visible projects`])}
      ${m.new_device?`<span class="tm-dev">${esc(wkDay(m.new_device))} ${W('登记了新电脑','New device')}</span>`:''}</div>
    <div class="team-person-projects"><h3>${history?W('项目与交接','Handoffs'):W('项目与待跟进事项','Projects and open items')}</h3>
      ${projects.map((p,i)=>`<section><div class="team-project">${ndsIcon('folder')}<b translate="no">${esc(p.title)}</b><button type="button" class="nds-link" onclick="tmPersonBoard(${jsq(t.id)},${jsq(p.obj)},${jsq(m.user)})">${W('项目看板','Project board')} ↗</button></div><div data-person-work="${i}">${W('读取中…','Loading…')}</div></section>`).join('')||`<p>${W('没有可查看的项目','No visible projects')}</p>`}
    </div>${invited?`<h3>${W('邀请中','Invited')}</h3>${invited}`:''}</article>
    <footer><span>${W('仅列出你能查看的项目','Only projects you can access')}</span><button class="ghost-pill" onclick="tmAccessOpen(${jsq(t.id)})">${W('访问申请','Access requests')}</button>${actions}</footer>`);
  const named=t.members.filter(x=>x.nick===m.nick).length===1;
  tmStudioWork(t,stage,projects,(it,e)=>e.assignee!=null?e.assignee===m.user:named&&m.nick&&m.nick===it.owner,()=>'',m.user);
}
// 团队项目：负责人、参与人、没完的事项；没参与的只能申请
function tmProjectDetail(t,p,back,stage){
  ndsTeamRevoke();
  const people=tmPeople(t,p.obj),nick=u=>u===tm.me?W('我','Me'):t.members.find(m=>m.user===u)?.nick||'';
  const own=Object.entries(tm.shares||{}).find(([k,v])=>/^project:\d+$/.test(k)&&v.team===t.id&&v.obj===p.obj&&!v.parent)?.[0].slice(8);
  const lead=L([`负责人 ${tmWho(p.owner_nick,p.owner_left)}`,`Lead ${tmWho(p.owner_nick,p.owner_left)}`]);
  if(!p.readable)return put(stage,`${back}<div class="nds-empty">${ndsIcon('lock')}<b translate="no">${esc(p.title||'')}</b><p>${lead} · ${W('仅参与者可见','Participants only')}</p><button class="btn-ok" onclick="tmAccessOpen(${jsq(t.id)},${jsq(p.obj)})">${W('申请访问','Request access')}</button></div>`);
  put(stage,`<article tabindex="0">${back}<div class="team-byline">${ndsIcon('person')}<span>${lead}</span><span>${esc(thTime(p.updated))}</span></div>
    <h2 translate="no">${esc(p.title||'')}</h2><div class="team-meta">${ndsIcon('users')} <span translate="no">${esc(people.map(m=>m.nick).join(W('、', ', ')))}</span></div>
    <div class="team-person-projects"><h3>${W('待跟进事项','Open items')}</h3><section><div data-person-work="0">${W('读取中…','Loading…')}</div></section></div></article>
    <footer><span>${W('仅项目成员可见','Project members only')}</span><button class="ghost-pill" onclick="wkTmGo(${jsq(t.id)},${jsq(p.obj)})">${W('项目看板','Project board')} ↗</button>${own?wkMore(`<button class="ghost" onclick="tmShare('project',${own},this.closest('details'))">${W('改参与人…','Change people…')}</button><button class="ghost danger-t" onclick="tmUnshare(${jsq(t.id)},${jsq(p.obj)},this.closest('details'))">${W('取消共享…','Stop sharing…')}</button>`):''}</footer>`);
  tmStudioWork(t,stage,[p],()=>true,(it,e)=>e.assignee!=null?nick(e.assignee):it.owner||'');
}
// 逐个项目读没完的事项，填进详情里的 data-person-work；who = 只看这个人时，他得还在项目里
function tmStudioWork(t,stage,projects,pick,by,who=null){
  const controller=tmPersonRequest=new AbortController(),ctx=tmCorpContext(t.id),item=tmLibrary.item;
  let next=0;
  async function inspect(){
    while(next<projects.length&&!controller.signal.aborted){
      const i=next++,p=projects[i],host=stage.querySelector('[data-person-work="'+i+'"]');
      const live=()=>!controller.signal.aborted&&tmCorpLive(ctx)&&tmPersonRequest===controller&&host?.isConnected&&tmLibrary.item===item&&tmStudioProject(tmTeam(),p.obj)?.readable;
      try{
        const res=await fetch('/api/teams/object?'+new URLSearchParams({team:t.id,obj:p.obj}),{signal:controller.signal});
        if(!res.ok)throw Error();
        const o=await res.json();if(!live())return;
        if(o.team!==t.id||o.meta?.obj!==p.obj||!o.meta.readable||o.meta.kind!=='project'||!Array.isArray(o.data?.items)||who!=null&&!tmMemberIn(o.meta,who))throw Error();
        const items=o.data.items.map(it=>[it,tmEff(it)]).filter(([it,e])=>!wkFin(e.status)&&pick(it,e));
        host.innerHTML=items.map(([it,e])=>`<p><span translate="no">${esc(it.title)}</span><small translate="no">${[esc(by(it,e)),esc(wkSt(e.status))].filter(Boolean).join(' · ')}</small></p>`).join('')||esc(W('暂无待跟进事项','No open items'));
      }catch{if(live())host.textContent=W('暂时无法查看事项，需刷新团队','Refresh the team to check open items');}
    }
  }
  for(let i=0;i<Math.min(3,projects.length);i++)inspect();
}
function tmPersonBoard(team,obj,id){
  const t=tmTeam(),p=tmStudioProject(t,obj),m=t?.members?.find(m=>String(m.user)===id);
  if(t?.id!==team||!m||!p||!tmMemberIn(p,m.user))return;
  tmPersonFilter={ref:team+'/'+obj,gen:teamPageGeneration,user:m.user};
  wkTmGo(team,obj);
}
function tmStudioMount(t,status){
  const el=$('tmBody'),kind=ndsTeamTab,people=kind==='members',pj=kind==='projects',count=ndsTeamReadable(t).length;
  const projects=tmStudioProjects(t);
  if(tmLibrary.project&&!projects.some(p=>p.obj===tmLibrary.project)&&!(tmLibrary.project==='general'&&!people))tmLibrary.project='';
  const tabs=[['library',W('资料','Materials'),count],['members',W('成员','Members'),tmPeople(t).length],['projects',W('项目','Projects'),(t.projects||[]).filter(p=>p.authority!=='enterprise').length]];
  const hint=pj?W('查找项目或负责人','Find project or lead'):people?W('查找成员','Find member'):W('查找资料或作者','Find material or author');
  const options=[['',W('全部归属','Any project')],...(!people?[['general',W('团队通用','Whole team')]]:[]),...projects.map(p=>[p.obj,p.title])];
  const signature=JSON.stringify([tmLibrary.scope,kind,tabs,options]);
  const reset=!$('tmStudio')||el.dataset.studio!==signature;
  if(reset){
    ndsTeamRevoke();el._h=null;el.dataset.studio=signature;
    el.innerHTML=`<div id="tmLibraryStatus"></div><div id="tmStudio">
      <section class="team-index">
        <div id="ndsTeamNav" class="nds-team-nav"><div class="seg-pill">${tabs.map(([key,title,n])=>
          `<button type="button" class="${key===kind?'act':''}" aria-pressed="${key===kind}" onclick="ndsTeamSection('${key}')">${title} <small>${n}</small></button>`).join('')}</div></div>
        <div class="team-find"><input id="tmLibraryQuery" type="search" value="${esc(tmLibrary.query)}" maxlength="200" placeholder="${hint}" aria-label="${hint}" oninput="tmStudioFilter()">
          ${pj?'':`<nt-select class="lk-sel" id="tmStudioOwner" onchange="tmStudioFilter()" aria-label="${W('筛选归属','Filter by project')}">${options.map(([v,label])=>`<option value="${esc(v)}"${v===tmLibrary.project?' selected':''}>${esc(label)}</option>`).join('')}</nt-select>`}
          ${people||pj?'':`<nt-select class="lk-sel" id="tmLibraryKind" aria-label="${W('资料类型','Material type')}" onchange="tmStudioFilter()">${tmLibraryKinds().map(([v,n])=>`<option value="${esc(v)}"${tmLibrary.kind===v?' selected':''}>${esc(n)}</option>`).join('')}</nt-select>`}
        </div>
        <div id="tmLibraryRows" class="pane-scroll nds-material-list"></div>
      </section>
      <section id="tmStudioDetail" aria-label="${W('团队详情','Team details')}"></section></div>`;
  }
  put($('tmLibraryStatus'),status);
  tmStudioRefresh(t);
}
function tmStudioFilter(){
  if(!$('tmStudio')||!tmTeam()||view!=='tm')return;
  tmLibrary.query=$('tmLibraryQuery').value.slice(0,200);
  tmLibrary.project=$('tmStudioOwner')?.value||'';
  tmLibrary.kind=$('tmLibraryKind')?.value||'';tmLibrary.detail=false;
  tmStudioRefresh(tmTeam());
}
function tmStudioChoose(id){
  if(!$('tmStudio')||!tmTeam()||view!=='tm')return;
  if(ndsTeamTab==='members')tmLibrary.item=tmTeam().members.find(m=>String(m.user)===String(id))?.user;else if(ndsTeamTab==='projects')tmLibrary.item=id;else tmLibSel=id;
  tmLibrary.detail=true;tmStudioRefresh(tmTeam());
  if(innerWidth<=810)$('tmStudioDetail').querySelector('.team-back')?.focus();
}
function tmStudioBack(){
  tmLibrary.detail=false;$('tmStudio').classList.remove('picked');
  $('tmLibraryRows').querySelector('[aria-current=true]')?.focus();
}
function tmStudioClear(){
  $('tmLibraryQuery').value='';if($('tmStudioOwner'))$('tmStudioOwner').value='';
  if($('tmLibraryKind'))$('tmLibraryKind').value='';
  tmStudioFilter();
}
function tmStudioRefresh(t){
  if(!$('tmStudio')||!t||t.id!==tmTeam()?.id||view!=='tm')return;
  const people=ndsTeamTab==='members',pj=ndsTeamTab==='projects',q=tmLibrary.query.trim().toLocaleLowerCase(),project=tmLibrary.project;
  const docs=ndsTeamReadable(t),projects=tmStudioProjects(t);
  const projectFor=o=>!project||(project==='general'?!o.scope_project:o.scope_project===project||!o.scope_project&&tmStudioProject(t,project)?.material_refs?.some(r=>r.active&&r.id===o.obj));
  const match=fields=>!q||fields.some(v=>String(v||'').toLocaleLowerCase().includes(q));
  const list=pj?(t.projects||[]).filter(p=>p.authority!=='enterprise'&&match([p.title,p.owner_nick])).sort((a,b)=>Number(!!b.readable)-Number(!!a.readable))
    :people?(t.members||[]).filter(m=>(!project||projects.some(p=>p.obj===project&&tmMemberIn(p,m.user)))&&match([m.nick,m.role])).sort((a,b)=>Number(a.left!=null)-Number(b.left!=null))
    :docs.filter(o=>projectFor(o)&&(!tmLibrary.kind||o.kind===tmLibrary.kind)&&match([o.title,o.owner_nick,o.sharer_nick,tmStudioKinds(o),tmStudioLabel(t,o.scope_project)]));
  const key=o=>people?o.user:o.obj,selected=people||pj?tmLibrary.item:tmLibSel;
  const cur=list.find(o=>key(o)===selected)||list[0];
  if(people||pj)tmLibrary.item=cur?key(cur):null;else tmLibSel=cur?.obj??null;
  const host=$('tmLibraryRows'),stage=$('tmStudioDetail');
  const old=host.scrollTop,focused=host.contains(document.activeElement);
  const icon=o=>people?'person':pj?(o.readable?'folder':'lock'):({favs:'keep',follows:'users',topic:'book'})[o.kind]||'folder';
  const lead=o=>L([`负责人 ${tmWho(o.owner_nick,o.owner_left)}`,`Lead ${tmWho(o.owner_nick,o.owner_left)}`]);
  const info=o=>pj?lead(o)+' · '+(o.readable?L([`${(o.members||[]).length} 人参与`,`${(o.members||[]).length} people`]):W('仅参与者可见','Participants only')):
    people?(o.left?W('已离开','Former member'):tmMemberRole(o)+' · '+L([`${projects.filter(p=>tmMemberIn(p,o.user)).length} 个项目`,`${projects.filter(p=>tmMemberIn(p,o.user)).length} projects`])):
    [esc(tmStudioLabel(t,o.scope_project)),tmFrom(o),o.updated?esc(thTime(o.updated)):null].filter(Boolean).join(' · ');
  const noMatch=q||project||tmLibrary.kind;
  const empty=noMatch?W('没有匹配的结果','No matches'):pj?W('暂无团队项目','No team projects yet'):people?W('暂无成员','No members'):W('暂无可阅读的资料','No readable materials yet');
  put(host,list.map(o=>`<button type="button" class="team-row" aria-current="${o===cur}" onclick="tmStudioChoose(${jsq(key(o))})"><i>${ndsIcon(icon(o))}</i><span translate="no"><b>${esc(people?o.nick||W('成员','Member'):pj?o.title||W('（等待钥匙）','(waiting for key)'):tmStudioName(o))}</b><small>${info(o)}</small></span>${ndsIcon('next')}</button>`).join('')||
    (noMatch?dsMiss(empty,'tmStudioClear()'):''));   // 一条都没有时由右侧说明并给出「新建」，同一句话不写两遍
  host.scrollTop=old;
  if(focused)host.querySelector('[aria-current=true]')?.focus({preventScroll:true});
  $('tmStudio').classList.toggle('picked',!!cur&&!!tmLibrary.detail);
  if(tmLibraryViewState&&!docs.some(o=>o.obj===tmLibraryViewState.material)){tmLibraryViewState=null;$('drTmLibraryRead')?.close();}
  const back=`<button class="nds-link team-back" onclick="tmStudioBack()">${ndsIcon('back')}${W('返回列表','Back to list')}</button>`;
  if(!cur){
    ndsTeamRevoke();
    put(stage,noMatch?'':dsNone(people?'users':'folder',empty,'',people?'':pj?`<button type="button" class="btn-ok" onclick="tmNewProject(this)">${W('新建项目','New project')}</button>`:
      `<button type="button" class="btn-ok" onclick="tmEditMaterial()">${W('新建资料','New material')}</button>`));return;
  }
  if(people)return tmPersonDetail(t,cur,back,stage);
  if(pj)return tmProjectDetail(t,cur,back,stage);
  const scope=cur.scope_project,p=scope&&tmStudioProject(t,scope);
  const visibility=scope?W('仅项目成员可见','Project members only'):W('团队成员可见','Team members');
  const version=cur.ver>0?L([`第 ${cur.ver} 版`,`Version ${cur.ver}`]):'';
  const users=tmPeople(t,scope);
  put(stage,`<article tabindex="0">${back}<div class="team-byline">${ndsIcon(scope?'folder':'users')}<span translate="no">${esc(tmStudioLabel(t,scope))}</span><span id="tmEdition">${version}</span></div>
    <h2 translate="no" id="tmDocTitle">${esc(tmStudioName(cur))}</h2>
    <div class="team-meta">${tmFrom(cur)||'—'}${cur.updated?' · '+esc(thTime(cur.updated)):''} · ${ndsIcon('users')} <span title="${esc(users.map(m=>m.nick).join(W('、', ', ')))}">${L([`${users.length} 人可见`,`${users.length} can view`])}</span></div>
    <div id="ndsMaterialPreview" aria-live="polite"></div><div id="tmDocRefs"></div></article>
    <footer><span>${visibility}</span>${p?`<button class="ghost-pill" onclick="wkTmGo(${jsq(t.id)},${jsq(p.obj)})">${W('项目看板','Project board')} ↗</button>`:''}
    <button class="ghost-pill" id="tmDocRead" onclick="tmLibraryRead(${jsq(cur.obj)})">${W('阅读全文','Read more')}</button>
    <button class="ghost-pill" id="tmDocEdit" hidden onclick="tmEditMaterial(true)">${ndsIcon('edit')}${W('编辑资料','Edit material')}</button>
    ${tmLibraryCanDelete(cur)?wkMore(`<button class="ghost danger-t" onclick="tmLibraryDelete(${jsq(cur.obj)},this)">${W('取消共享…','Stop sharing…')}</button>`):''}</footer>`);
  ndsPreviewMaterial(t,cur);
}
function tmLibraryToolbar(t) {
  const readable=ndsTeamReadable(t);
  return `<div class="tm-library-tools"><strong>${L(['团队资料','Team library'])}</strong><span class="grow"></span><nt-select id="tmLibraryKind" aria-label="${L(['资料类型','Material type'])}" onchange="tmLibrarySearch()">${tmLibraryKinds().map(([kind,label])=>`<option value="${kind}"${tmLibrary.kind===kind?' selected':''}>${label} · ${readable.filter(o=>!kind||o.kind===kind).length}</option>`).join('')}</nt-select><input id="tmLibraryQuery" type="search" maxlength="200" value="${esc(tmLibrary.query)}" placeholder="${L(['搜索资料或来源人','Search materials or owners'])}" aria-label="${L(['搜索已授权资料','Search authorized materials'])}" oninput="tmLibrarySearch()"><div id="ndsShareTools"></div></div>`;
}
function tmLibrarySearch(clear=false) {
  const t=tmTeam();if(view!=='tm'||tmTab!=='lib'||!t||!$('tmLibraryRows'))return;
  tmLibraryScope(t);const input=$('tmLibraryQuery'),select=$('tmLibraryKind');if(clear){input.value='';select.value='';}
  tmLibrary.query=input.value.slice(0,200);tmLibrary.kind=tmLibraryKinds().some(([k])=>k===select.value)?select.value:'';tmLibraryRefresh(t);
}
function tmLibraryRefresh(t) {
  const host=$('tmLibraryRows');if(!host)return;const readable=ndsTeamReadable(t),q=tmLibrary.query.trim().toLocaleLowerCase();
  const share=$('ndsShareTools');
  if(share){
    share.hidden=!tmMaterialWritable();
    put(share,share.hidden?'':dropMenu(L(['＋ 共享资料','+ Share material']),tmLibActs(t,false)));
  }
  const list=readable.filter(o=>(!tmLibrary.kind||o.kind===tmLibrary.kind)&&(!q||[o.title,o.owner_nick,o.sharer_nick,tmLibraryKinds().find(([k])=>k===o.kind)?.[1]].some(v=>String(v||'').toLocaleLowerCase().includes(q))));
  const empty=readable.length?L(['没有找到相关资料','No matching materials']):L(tmMaterialWritable()?['暂无资料，使用“共享资料”添加。','No materials yet. Use Share material to add one.']:['暂无可阅读的团队资料','No team materials available to read']);
  // 原型 renderTeam 的资料页签：左共享资料列表，右选中那份的说明与动作（阅读在抽屉里）
  if (!list.some(o => o.obj === tmLibSel)) tmLibSel = list[0]?.obj ?? null;
  const nm = o => ({favs:L([`${tmFrom(o)} 的收藏`,`${tmFrom(o)}’s saved items`]),follows:L([`${tmFrom(o)} 的关注清单`,`${tmFrom(o)}’s follow list`])}[o.kind]||esc(o.title||L(['资料','Material'])));
  const kd = o => tmLibraryKinds().find(([k])=>k===o.kind)?.[1]||L(['资料','Material']), cur = list.find(o => o.obj === tmLibSel);
  put(host, !list.length ? (tm.err&&!readable.length?dsErr(tm.err,'tmLoad()'):q||tmLibrary.kind?dsMiss(empty,'tmLibrarySearch(true)'):dsNone('folder',empty)) : `<section class="pane-split even tm-lib-split"><div class="pane-scroll nds-material-list" style="padding:10px;gap:4px;border-right:1px solid var(--line)">${list.map(o => `<button class="list-nav-btn${o.obj === tmLibSel ? ' act' : ''}" aria-current="${o.obj===tmLibSel}" onclick="tmLibSel=${jsq(o.obj)};tmLibrarySearch()"><div style="font-weight:700;font-size:13.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" translate="no">${nm(o)}</div><div style="font-size:11.5px;color:var(--ink-3);overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${kd(o)} · ${L(['来自 ','from '])}${tmFrom(o)||'—'}${o.updated?' · '+esc(tsTime(o.updated)):''}</div></button>`).join('')}</div>`
    + `<section class="nds-material"><article class="pane-scroll" tabindex="0"><div class="nds-material-from"><span class="lvl-badge">${kd(cur)}</span>${L(cur.scope_project?['项目成员可见','Project members']:['全队可见','Whole team'])}</div>
      <h2 translate="no">${nm(cur)}</h2><div class="sub">${L(['来自 ','From '])}${tmFrom(cur)||'—'}${cur.updated?' · '+esc(tsTime(cur.updated)):''}</div><div id="ndsMaterialPreview" aria-live="polite"></div></article>
      <footer><button class="btn-ok" onclick="tmLibraryRead(${jsq(cur.obj)})">${L(['阅读这份资料','Read this material'])}</button>${tmLibraryCanDelete(cur)?`<button class="btn-no danger-t" onclick="tmLibraryDelete(${jsq(cur.obj)},this)">${L(['删除','Delete'])}</button>`:''}</footer></section></section>`);
  if(cur)ndsPreviewMaterial(t,cur);else ndsTeamRevoke();
  put($('tmLibraryFooter'),L([`共 ${list.length} 份资料${q||tmLibrary.kind?' · 已筛选':''}`,`${list.length} materials${q||tmLibrary.kind?' · filtered':''}`]));
  if(tmLibraryViewState&&!readable.some(o=>o.obj===tmLibraryViewState.material)){tmLibraryViewState=null;$('drTmLibraryRead')?.close();}
}
let tmLibraryViewState=null;
function tmLibraryReadLive(s){return tmLibraryViewState===s&&tmCorpLive(s)&&tmTab==='lib'&&$('drTmLibraryRead')?.open;}
async function tmLibraryRead(obj){
  const t=tmTeam(),m=t?.library?.find(m=>m.obj===obj&&m.readable);if(view!=='tm'||tmTab!=='lib'||!m)return;const s={...tmCorpContext(t.id),material:obj};if(!tmCorpLive(s))return;
  tmLibraryViewState=s;const d=tmEnsureDrawer('drTmLibraryRead',L(['资料详情','Material details']));put(d.querySelector('.dbd'),tmLoadingState(['正在读取资料…','Loading material…']));put(d.querySelector('.dft'),'');drOpen('drTmLibraryRead');
  try{const o=await req(`/api/teams/object?team=${encodeURIComponent(s.team)}&obj=${encodeURIComponent(obj)}`);if(!tmLibraryReadLive(s))return;
    const current=tmTeam()?.library?.find(m=>m.obj===obj&&m.readable);if(!o?.meta?.readable||o.meta.obj!==obj||!current||!ndsTeamReadable(tmTeam()).some(m=>m.obj===obj&&m.ver===o.meta.ver)||(current.scope_project||null)!==(o.meta.scope_project||null))throw Error(L(['资料已撤销或访问范围已改变','Material was revoked or its scope changed']));
    const render={topic:tmTopicHtml,favs:tmFavsHtml,follows:tmFollowsHtml}[o.meta.kind];if(!render)throw Error(L(['不支持的资料类型','Unsupported material type']));put(d.querySelector('.dbd'),render(o));
  }catch(e){if(tmLibraryReadLive(s))put(d.querySelector('.dbd'),`<p class="danger-t" role="alert">${esc(e.message)}</p>`);}
}
async function tmLibraryDelete(obj,anchor){
  const t=tmTeam(),m=t?.library?.find(m=>m.obj===obj&&m.readable),c=tmCorpContext(t?.id);if(tmTab!=='lib'||!m||!tmCorpLive(c)||!tmLibraryCanDelete(m))return;
  const yes=await askPop(anchor,{title:L(['从团队删除这份共享资料？','Remove this shared material from the team?']),msg:W('删除后团队成员将不能再阅读。独立资料的正文和历史版本也会删除。','Members will lose access. For an independent document, its contents and revisions will be removed.'),actions:[['no',L(['取消','Cancel'])],['yes',L(['删除','Delete']),'danger']]});
  if(yes!=='yes'||tmTab!=='lib'||!tmCorpLive(c))return;const current=tmTeam()?.library?.find(m=>m.obj===obj&&m.readable);if(!current||!tmLibraryCanDelete(current))return;await tmAct({unshare:{team:c.team,obj}},W('已从团队移除','Removed from team'));
}
