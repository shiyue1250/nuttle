function ndsRecordsStart(){
  const empty=prOk?.empty&&!prTotal&&!prStale&&!prOk.kw&&!prFav&&!smp;
  $('page-pr').classList.toggle('nds-no-records',!!empty);
  $('ndsNoRecords').hidden=!empty;
  if(!empty)return;
  put($('ndsNoRecords'),`${ndsIcon('layers')}<strong>${W('暂无记录','No records yet')}</strong>
    <span>${W('接入常用的应用或文件夹后，可在此查找并引用原话','Connect an app or folder to find and cite sources here')}</span>
    <div class="acts"><button type="button" class="btn-ok" onclick="srcOpen()">${W('来源管理','Manage sources')}</button>
    <button type="button" class="ghost-pill" onclick="gpStart('g3')">${W('体验示例','Try sample')}</button></div>`);
}
function ndsChatAbility(id){
  if(view!=='bot')tab('bot');
  if(view!=='bot')return;
  if(btTab!=='chat')btTabSet('chat');
  if(!resumeAllowed()||!teamPageScope){btTabSet('caps');return;}
  return abilityOpen('bc',id);
}
function ndsCapabilityFilter(input){
  const box=$('btPane').querySelector('[data-nds-skills]');
  if(!box)return;
  const q=input.value.trim().toLocaleLowerCase();
  const items=[...box.querySelectorAll('[data-skill-id]')];
  for(const row of items)row.hidden=!!q&&!row.textContent.toLocaleLowerCase().includes(q);
  for(const group of box.querySelectorAll('.dd-grp-lbl')){
    let node=group.nextElementSibling;
    while(node?.matches('[data-skill-id]')&&node.hidden)node=node.nextElementSibling;
    group.hidden=!node?.matches('[data-skill-id]');
  }
  $('ndsNoSkills').hidden=items.some(r=>!r.hidden);
}
function ndsCapabilitySync(){
  const input=$('ndsSkillFilter');if(!input)return;
  if(input.value!==ndsCapTerm)input.value=ndsCapTerm;
  ndsCapabilityFilter(input);
}
let ndsCapTerm='';

function ndsWindowLabel(label){
  if(LANG!=='en'||!label)return label;
  return String(label).replace(/(\d+)\s*小时/g,'$1 h').replace(/(\d+)\s*天/g,(_,n)=>n+(+n===1?' day':' days')).replace(/（/g,' (').replace(/）/g,')');
}
function ndsGroupName(g){
  return g.id==='local'&&['默认组','Default'].includes(g.name)?W('默认组','Default'):g.name;
}
function ndsSpaceStatus(connection){
  const space=$('ndsSpace');
  if(!space)return;
  const team=view==='tm'&&!connection&&tm?.namespace===teamPageScope?.namespace?tmTeam():null;
  const custom=team&&svcAlias(teamPageScope?.namespace,'team:'+team.id);
  const label=custom||svcAlias(connection?.namespace_id||teamPageScope?.namespace,'home')||
    (connection?W('企业空间','Company space'):W('我的空间','My space'));
  space.querySelector('span').textContent=label;
  space.querySelector('i').innerHTML=ndsIcon(connection?'users':'person');
  ndsLabel(space,label+' · '+W('切换空间','Switch workspace'));
}
// Suggestions belong to this personal space. They never create assistant turns.
function ndsSuggestKey(){
  return teamPageScope?.namespace&&resumeAllowed()?resumeKey(SG_KEY):null;
}
function ndsSuggestOn(){
  if(smp)return true;
  const key=ndsSuggestKey();
  try{return !!key&&localStorage.getItem(key+':off')!=='1';}
  catch{return false;}
}
function ndsSuggestReset(){
  Object.assign(sg,{list:[],picked:null,seq:(sg.seq||0)+1});
}
function ndsTogglePrompts(){
  const key=ndsSuggestKey();if(!key)return;
  const off=ndsSuggestOn();
  try{
    if(off)localStorage.setItem(key+':off','1');
    else localStorage.removeItem(key+':off');
    if(ndsSuggestOn()===off)throw Error();
    ndsSuggestReset();
    if(off)$('botPane').querySelector('.nds-prompts')?.remove();
    sgRow();
  }catch{
    sgRow();toast(W('无法保存建议设置，检查本机存储后重试','Could not save suggestions. Check local storage and retry.'));
  }
}
// One way to navigate capabilities from both a personal and a project conversation.
// 能力中心分两个面板（技能类 / 流程类），左栏共用这一份
const CAP_SEC=['skills','methods','plugins','services'];
function ndsCapNav(cur){
  return [['skills','boxes',W('技能','Skills')],['methods','star',W('我的方法','My methods')],['plugins','tiles',W('插件','Plugins')],['services','cloud',W('外部服务','External services')],['market','search',W('技能市场','Library')],
    ['overview','fork',W('工作流程','Workflows')],['groups','users',W('工作组','Groups')],['compare','sliders',W('方案对比','Compare')]]
    .map(([id,icon,t])=>`${id==='overview'?'<hr>':''}<button type="button" data-cap="${id}" aria-current="${id===cur}" onclick="ndsCapGo('${id}')">${ndsIcon(icon)}<span>${t}</span></button>`).join('');
}
const ndsCapMark=id=>{for(const b of $('ndsLibraryTabs').querySelectorAll('[data-cap]'))b.setAttribute('aria-current',String(b.dataset.cap===id));};
async function ndsCapGo(id){
  const cap=CAP_SEC.includes(id),d=wf;
  if($('abilityPanel').open)return cap?ndsCapabilitySection(id):ndsLibraryRoute(id);
  if(!d||!wfLive(d)||d.busy)return;
  d.busy=true;
  try{
    await wfAction(d,cap?'ndsTools':'tab:'+id);
    if(cap&&id!=='skills')await ndsCapabilitySection(id);
  }catch(err){wfNotify(d,err.message||String(err));}
  finally{d.busy=false;}
}
function ndsLibraryTitle(d){
  $('ndsLibraryTabs').innerHTML=ndsCapNav('skills');
  $('abilityClose').innerHTML=ndsIcon('back')+(d.k==='bc'?W('回到对话','Back to chat'):W('回到项目会话','Back to project'));
  $('abilityClose').setAttribute('aria-label',$('abilityClose').textContent);
}
function ndsLibraryReset(){
  ndsReleaseManaged();
  $('ndsLibraryTabs').replaceChildren();$('abilityClose').textContent='×';
  if($('wfPanel').hasAttribute('data-library'))wfClose();
}
function ndsLibraryClose(){
  if(ndsLeaveManaged())$('abilityPanel').close();
}
function ndsLeaveManaged(){
  const el=ndsManaged?.el;
  if(!el)return true;
  if(drDirtySet.has(el.id)&&[...el.querySelectorAll('input,nt-select,textarea')].some(x=>x.offsetParent&&!x.closest('[data-nodirty]'))){
    if(!confirm(W('放弃尚未保存的修改？','Discard unsaved changes?')))return false;
  }
  ndsReleaseManaged();
  return true;
}
function ndsReleaseManaged(){
  const state=ndsManaged;
  if(!state)return;
  const {el,marker}=state;
  ndsManaged=null;
  el.removeEventListener('close',state.closed);
  if(el.open)el.close();
  drDirtySet.delete(el.id);
  el.removeAttribute('data-ability-section');
  if(el.id==='drExt'){
    ++extFormN;$('extTok').value='';
  }
  marker.replaceWith(el);
  const content=$('abilityContent');
  delete content.dataset.manage;
  ndsCapMark('skills');
}
async function ndsCapabilitySection(section){
  const d=abilityCtx;
  if(!d||!abilityLive(d)||!d.k||d.leaving||!resumeAllowed())return;
  if(ndsManaged?.section===section)return;
  const hadManager=!!ndsManaged;
  if(!ndsLeaveManaged())return;
  if(section==='skills'){
    if(hadManager)return abilityOpen(d.k);
    return ndsLibraryRoute('skills');
  }
  const item=({methods:['drSkill',mmOpen],plugins:['drPiPackages',ppOpen],services:['drExt',extOpen],manage:['drSkill',skOpen]})[section];
  if(!item)return;
  const [id,load]=item,el=$(id),content=$('abilityContent');
  if(el.open)return;
  const marker=document.createComment(id),state={el,d,section,marker};
  ++d.seq;ndsManaged=state;
  el.before(marker);el.dataset.abilitySection=section;
  content.dataset.manage=section;content.append(el);
  ndsCapMark(section==='manage'?'skills':section);
  state.closed=()=>{
    if(el.open||state!==ndsManaged)return;
    ndsReleaseManaged();
    if(abilityLive(d))abilityOpen(d.k);
  };
  el.addEventListener('close',state.closed);
  $('abilityAlert').textContent='';
  content.scrollTop=0;
  try{
    await load();
    if(ndsManaged===state&&abilityLive(d)&&el.open)el.querySelector('.dbd')?.scrollTo(0,0);
  }catch(e){
    if(ndsManaged===state&&abilityLive(d))$('abilityAlert').textContent=e.message;
  }
}
function ndsLibraryScreen(d,last){
  const tags=Array.from(new Set(d.items.map(x=>x.cat).filter(Boolean))).sort();
  const menu=`<button class="ghost" onclick="dsOpen('${d.k}','templates')">${W('协作方法','Collaboration methods')}</button>
    <button class="ghost" onclick="abilityQuestions()">${W('常用提问','Saved prompts')}</button>
    <button class="ghost" onclick="caseOpen('${d.k}')">${W('实操案例','Cases')}</button>
    ${d.k==='bc'?`<button class="ghost" onclick="$('abilityPanel').close();skAskBot()">${W('让囤囤鼠装技能','Ask Bot to install a skill')}</button>`:''}
    <button class="ghost" onclick="$('abilityPanel').close();bmOpen()">${W('长期记忆','Long-term memory')}</button>
    <button class="ghost" onclick="bcEngine()">${W('本机运行环境（Pi）','Pi runtime')}</button>
    <button class="ghost" onclick="$('abilityPanel').close();drOpen('drPolicy')">${W('AI 权限','AI permissions')}</button>`;
  return `<div id="ndsLibraryFilters">
      ${[['all',W('全部','All')],['on',W('已启用','Enabled')],['check',W('待处理','Needs review')],['off',W('已停用','Disabled')]].map(([id,title])=>[id,title,d.items.filter(x=>id==='all'||ndsSkillState(x)===id).length]).filter(([id,,n])=>n||id==='all').map(([id,title,n])=>`<button type="button" class="ghost-pill" aria-pressed="${id==='all'}" data-filter="${id}" onclick="abilityCtx.filter='${id}';abilityList()">${title} <small>${n}</small></button>`).join('')}
      ${last?`<small class="nds-last-use" title="${esc(last.executor||'')} · ${esc(last.digest?.slice(0,10)||'')}">${W('上次提交','Last request')} · ${esc(last.name)} · ${last.ok?W('已收到回执','Acknowledged'):W('先核对会话','Check conversation')}</small>`:''}
      <nt-select id="ndsLibraryCategory" aria-label="${W('技能分类','Skill category')}" onchange="abilityList()"><option value="">${W('全部分类','All categories')}</option>${tags.map(t=>`<option value="${esc(t)}">${esc(t)}</option>`).join('')}</nt-select>
      <input id="abilityQ" type="search" placeholder="${W('搜索技能、用途或命令','Search name, usage or command')}" aria-label="${W('查找技能或命令','Search skills')}" oninput="abilityList()">
      <button type="button" class="nds-link" onclick="ndsCapabilitySection('manage')">${W('管理技能','Manage skills')}</button>${agMore(menu)}
    </div>
    <div class="nds-skillspace"><div id="abilityList"></div><article id="ndsSkillView" tabindex="0"></article></div>`;
}
function ndsSkillOverview(d,q){
  return d.items.length?dsMiss(W('没有匹配的技能','No matching skills'),"ndsLibraryRoute('skills')"):
    dsNone('layers',W('暂无已安装的技能','No installed skills'),W('从技能市场选取模板，或导入本机已有的技能','Browse templates or import instructions from this computer'),`<button type="button" class="btn-ok" onclick="ndsLibraryRoute('market')">${W('打开技能市场','Browse library')}</button>`);
}
function ndsSkillState(x){
  if(x.on&&!x.cmd)return 'check';
  return x.on?'on':'off';
}
function ndsLibraryCard(x,i){
  const mode=ndsSkillState(x);
  return `<button type="button" class="ability-item" data-skill-index="${i}" onclick="abilityInspect(${i})">
    <span class="nds-library-card"><b translate="no">${esc(x.name)}<code>${esc([x.cmd&&'/'+x.cmd,x.cat,x.version].filter(Boolean).join(' · '))}</code></b>
      <small translate="no">${esc(x.desc||'')}</small>
      ${mode==='on'?'':`<em>${mode==='check'?W('待处理','Review'):W('已停用','Disabled')}</em>`}</span>
  </button>`;
}
function ndsLibraryList(d,q){
  const mode=d.filter||'all',tag=$('ndsLibraryCategory')?.value;
  const cards=d.items.map((x,i)=>[x,i]).filter(([x])=>(mode==='all'||ndsSkillState(x)===mode)&&(!tag||x.cat===tag)&&
    [x.name,x.cmd,x.desc,x.cat,x.cmd&&'/'+x.cmd].join(' ').toLowerCase().includes(q));
  d.index=null;
  $('abilityAlert').textContent='';
  for(const el of $('ndsLibraryFilters').querySelectorAll('[data-filter]'))el.setAttribute('aria-pressed',String(mode===el.dataset.filter));
  const list=$('abilityList'),stage=$('ndsSkillView');
  list.parentElement.classList.remove('nds-reading-skill');
  stage.replaceChildren();stage.hidden=true;
  list.innerHTML=cards.length?cards.map(([x,i])=>ndsLibraryCard(x,i)).join(''):ndsSkillOverview(d,q);
  list.scrollTop=0;
}
function ndsLibraryReturn(){
  const d=abilityCtx;if(!d||!abilityLive(d))return;
  const i=d.index,pos=d.position;
  abilityList();
  if(Number.isInteger(i)){
    const list=$('abilityList');
    list.scrollTop=pos||0;
    const item=list.querySelector('[data-skill-index="'+i+'"]');
    item?.focus({preventScroll:true});item?.scrollIntoView({block:'nearest'});
  }else $('abilityQ')?.focus();
}
function ndsBrowseSkills(d){
  if(!wfLive(d))return;
  const panel=$('wfPanel');
  panel.dataset.library='';panel.inert=true;
  return abilityOpen(d.k);
}
function ndsLibrarySuspended(d){
  return $('wfPanel').hasAttribute('data-library')&&wf&&wfLive(wf)&&wf.k===d.k&&wf.key===d.key+':workflow:1'?wf:null;
}
async function ndsLibraryRoute(page,extra){
  const d=abilityCtx;
  if(!d||!abilityLive(d)||!d.k||!resumeAllowed()||d.leaving)return;
  const managed=!!ndsManaged;
  if(!ndsLeaveManaged())return;
  if(page==='skills'){
    if(managed)return abilityOpen(d.k);
    if(!$('abilityQ'))return abilityOpen(d.k);
    $('abilityQ').value='';d.filter='all';if($('ndsLibraryCategory'))$('ndsLibraryCategory').value='';
    abilityList();$('abilityQ').focus();return;
  }
  let book=ndsLibrarySuspended(d);
  if(book&&(book.writeFailed||book.raw!==localStorage.getItem(book.key))){
    $('abilityAlert').textContent=W('工作流程已变化，返回会话后重新打开','Workflows changed. Return to chat and reopen.');return;
  }
  if(page==='import'&&book&&(book.files.length||book.paste.trim())&&!(await askOk(W('用所选技能替换当前导入材料？','Replace the current import with this skill?'))))return;
  d.leaving=true;
  try{
    if(book){
      $('wfPanel').removeAttribute('data-library');$('wfPanel').inert=false;
      $('abilityPanel').close();
      if(page==='overview'&&['overview','import','plan','run','edit'].includes(book.page))return;
      if(page==='groups'&&['groups','copy','rule','updates'].includes(book.page))return;
      if(page==='import'){book.paste='';book.files=[{...extra}];book.sourceIndex=0;book.whole=false;}
    }else{
      // wf 在 wfOpen 读完流程本之后才赋值：要等它返回再跳页签，否则第一次跳转停在导入页
      try{await wfOpen(d.k,page==='import'?extra:null);}catch(err){return toast(err.message);}
      book=wf;
      if(!book||!wfLive(book)||book.key!==d.key+':workflow:1'||page==='import')return;
    }
    if(!wfLive(book))return;
    if(page==='rule'){
      book.busy=true;
      try{
        const ref=extra;
        const now=await wfCurrent(ref);
        if(!wfLive(book))return;
        if(now.digest!==ref.digest)throw Error(W('技能已更新，重新查看说明后再适配','The skill changed. Read its instructions before adapting it.'));
        book.rule={ref,text:now.text};book.page='rule';wfDraw(book);
      }finally{book.busy=false;}
    }else{
      book.busy=true;
      try{await wfAction(book,'tab:'+page);}
      finally{book.busy=false;}
    }
  }catch(err){
    if(book&&wfLive(book))wfNotify(book,err.message);
    else if(abilityLive(d))$('abilityAlert').textContent=err.message;
  }finally{d.leaving=false;}
}
