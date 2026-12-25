function ndsBotFrame(){
  const page=$('page-bot'),search=page.querySelector('#btPane .pj-search');
  page.classList.toggle('nds-talking',btTab==='chat');page.dataset.section=btTab;
  page.querySelector('h2').textContent=W('囤囤鼠 Bot','Nuttle Bot');
  if(search&&!search.hasAttribute('aria-label'))search.setAttribute('aria-label',search.placeholder);
}
function ndsWelcome(ready){
  return `<div class="as-empty">${agMark('pi',28)}<h2>${ready?W('今天从哪里开始？','What shall we work on?'):W('先写下你想做的事','What would you like to do?')}</h2>${ndsSuggestOn()?`<div class="nds-prompts">${sgHtml()}</div>`:''}${smp?'':`<button type="button" class="nds-link" onclick="gpStart('p1')">${W('体验示例','Try an example')}</button>`}</div>`;
}
function ndsPrompt(text){
  if(!bcBusy&&ndsSuggestOn())ndsInsertPrompt('bc',text);
}
function ndsBrief(k){
  const input=dsInput(k),text=input?.value.trim();
  if(!dsContext(k))return;
  const cache=dsCacheFor(k);
  if(cache?.data&&!cache.data.members.some(m=>m.enabled))return dsOpen(k,'members');
  dsOpen(k,'brief',{text:text||''});
}
function ndsChatSetup(){
  document.addEventListener('keydown',e=>{
    if(e.key!=='Escape'||e.isComposing||e.defaultPrevented||document.querySelector('dialog[open],details.more[open]'))return;
    if(view==='bot'&&btSide){btSideSet(null);e.preventDefault();$('bcIn')?.focus({preventScroll:true});}
    else if(view==='as'&&ses.pane){asPaneGo();e.preventDefault();$('asTx')?.focus({preventScroll:true});}
  });
}
// Ability center and workflow use the conversation's bound executor and local book.
function wfRunsForGroup(d){
  return d.book.runs.flatMap((r,i)=>wfIn(r,wfGroup(d.book))?[i]:[]).reverse();
}
function ndsWorkflowOverview(d){
  const b=d.book,g=wfGroup(b),versions=wfVersions(b,g),runs=wfRunsForGroup(d),btn=wfButton;
  const rows=versions.slice().reverse().map(({v,n})=>`<article class="nds-flow-version"><strong>${esc(v.name)}</strong><small>V${n+1} · ${v.steps.length} ${W('步','steps')}</small>
    <p>${esc(v.goal)}</p><footer>${btn(W('查看步骤','View steps'),'readVersion:'+n)}${btn(W('打开副本','Edit copy'),'version:'+n)}${btn(W('试跑','Plan run'),'use:'+n,n===versions.at(-1).n)}</footer></article>`).join('');
  const hist=runs.map(n=>{
    const r=b.runs[n],steps=wfSteps(r);
    return `<button type="button" class="wf-item" data-w="ndsResume:${n}"><i>${n+1}</i><span>${esc(r.plan.name)}<small>${esc(r.plan.goal)} · ${steps.length} ${W('步','steps')}</small></span>${ndsIcon('next')}</button>`;
  }).join('');
  return [
    wfPane(`<h2>${W('流程与版本','Workflows and versions')} · ${versions.length}</h2>
      ${b.draft?`<button type="button" class="wf-item act" data-w="tab:edit">${ndsIcon('edit')}<span>${esc(b.draft.name)}<small>${W('继续编辑草案','Continue editing draft')}</small></span>${ndsIcon('next')}</button>`:''}
      ${rows||`<div class="nds-empty">${ndsIcon('layers')}<strong>${W('暂无已保存的版本','No saved versions')}</strong><span>${W('导入一份方法，核对每步交付后保存','Import instructions and review each output before saving')}</span></div>`}`,
      btn(W('查看市场示例','Explore examples'),'tab:market')+btn(W('导入技能','Import skill'),'tab:import',!versions.length)),
    wfPane(`<h2>${W('本组试跑记录','Group run history')} · ${runs.length}</h2>${hist||`<div class="nds-empty">${ndsIcon('timer')}<span>${W('选择已保存的版本，先制定试跑计划','Choose a saved version to plan your first run')}</span></div>`}`,btn(W('管理工作组','Manage groups'),'tab:groups'))
  ];
}
function ndsWorkflowNav(d){
  const b=d.book,g=wfGroup(b),p=d.page,r=b.runs[d.run];
  const drafting=['import','edit','confirm'].includes(p);
  const stages=drafting?[['import',W('选择来源','Sources')],['edit',W('审阅拆分','Review steps')],['confirm',W('确认交付','Delivery')]]:
    [['import',W('导入技能','Import')],['edit',W('编辑步骤','Edit steps')],['plan',W('试跑计划','Plan')],['run',W('交回与验收','Review')]];
  const section=['groups','copy','rule','updates'].includes(p)?'groups':['market','paper'].includes(p)?'market':p==='compare'?'compare':'overview';
  const disabled={edit:!b.draft,confirm:!b.draft,plan:!(d.v>=0),run:!r};
  const slot=(id,title)=>`<button type="button" data-w="tab:${id}" aria-current="${p===id}" class="ghost-pill${p===id?' act':''}" ${disabled[id]?'disabled':''}>${title}</button>`;
  $('wfBar').innerHTML=ndsCapNav(section)+`<button type="button" class="nds-link" data-w="close">${ndsIcon('back')}${d.k==='bc'?W('回到对话','Back to chat'):W('回到项目会话','Back to project')}</button>`;
  const heading=({overview:W('工作流程','Workflows'),groups:W('工作组','Groups'),import:W('从技能生成工作流程','Build a workflow'),
    edit:W('审阅拆分','Review steps'),confirm:W('确认交付','Review delivery'),reading:W('工作流程','Workflow')+' · V'+(d.reading+1),plan:W('试跑计划','Plan a run'),run:r?.plan?.name||W('试跑与验收','Run review'),
    compare:W('方案对比','Compare runs'),market:W('技能市场','Skills library'),copy:W('复用流程','Reuse workflow'),
    rule:W('适配规则','Adaptations'),updates:W('核对版本','Review version'),paper:W('整理分享','Prepare example'),improve:W('按反馈改进','Revise with feedback')})[p]||W('能力中心','Capabilities');
  $('ndsFlowHead').innerHTML=`<div class="nds-flow-name"><h1>${esc(heading)}</h1><button type="button" class="nds-link" data-w="tab:groups">${ndsIcon('users')}<span>${esc(ndsGroupName(g))}</span></button>${dsContext(d.k)?`<button type="button" class="nds-link" onclick="dsOpen('${d.k}')">${ndsIcon('users')}<span>${W('协作成员','Members')}</span></button><button type="button" class="nds-link" onclick="ndsBrief('${d.k}')">${ndsIcon('send')}<span>${W('发起委托','Delegate')}</span></button>`:''}</div>
    <div class="nds-flow-steps" data-steps="${drafting}">${stages.filter(([id])=>drafting||!disabled[id]&&!(id==='import'&&['overview','groups'].includes(p))).map(t=>slot(...t)).join('')}</div>`;
}
// Team material previews never reuse an object across identities or projects.
let ndsTeamTab='library',ndsMaterial=null;
function ndsTeamRevoke(){
  ndsMaterial?.controller.abort();ndsMaterial=null;
  tmPersonRequest?.abort();tmPersonRequest=null;
  if(tmDocDraft&&(!tmDocCurrent(tmDocDraft)||view!=='tm'))tmDocClose(true);
  $('ndsMaterialPreview')?.replaceChildren();
}
function ndsTeamSection(next){
  if(ndsTeamTab===next||view!=='tm')return;
  tmLibrary.query='';tmLibrary.project='';tmLibrary.kind='';tmLibrary.item=null;tmLibrary.detail=false;
  ndsTeamRevoke();ndsTeamTab=next;tmLibraryViewState=null;
  $('drTmLibraryRead')?.close();tmRender();
}
function ndsTeamReadable(t){
  return (t?.library||[]).filter(o=>o.readable&&(!o.scope_project||
    (t.projects||[]).some(p=>p.obj===o.scope_project&&p.readable)));
}
async function ndsPreviewMaterial(t,cur){
  const host=$('ndsMaterialPreview');
  if(!host)return;
  const signature=JSON.stringify([tmLibrary.scope,cur.obj,cur.kind,cur.scope_project,cur.updated,cur.ver,cur.mine,cur.sharer,tmStudioProjects(t).map(p=>[p.obj,p.material_refs])]);
  if(ndsMaterial?.host===host&&ndsMaterial.signature===signature)return;
  ndsTeamRevoke();
  const state=ndsMaterial={...tmCorpContext(t.id),host,signature,controller:new AbortController()};
  const live=()=>ndsMaterial===state&&host.isConnected&&tmTab==='lib'&&tmLibSel===cur.obj&&tmCorpLive(state)&&
    ndsTeamReadable(tmTeam()).some(m=>m.obj===cur.obj&&m.kind===cur.kind&&(m.scope_project||null)===(cur.scope_project||null)&&m.updated===cur.updated&&m.ver===cur.ver);
  if(!live()){ndsTeamRevoke();return;}
  host.textContent=W('正在读取资料…','Loading material…');
  try{
    const res=await fetch('/api/teams/object?'+new URLSearchParams({team:t.id,obj:cur.obj}),{signal:state.controller.signal});
    if(!res.ok)throw Error();
    const o=await res.json();if(!live())return;
    if(!o?.meta?.readable||o.team!==t.id||o.meta.obj!==cur.obj||o.meta.kind!==cur.kind||o.meta.ver!==cur.ver||(cur.updated!=null&&o.meta.updated!==cur.updated)||(o.meta.scope_project||null)!==(cur.scope_project||null))throw Error();
    const data=o.data;
    if(!data){host.textContent=W('等待其他成员的设备上线同步','Waiting for another member’s device to sync');return;}
    const text=x=>typeof x==='string'?x.trim():'';
    if($('tmStudio')&&cur.kind==='topic'&&data.document_schema===1){
      state.meta=o.meta;state.doc=data;state.team=t.id;
      tmDocDisplay(state,cur);
      tmDocReferences(state,cur);
      return;
    }
    const lines=cur.kind==='topic'?[data.need,data.summary,...(data.claims||[]).map(x=>x.title||x.text||x.claim)]
      :cur.kind==='favs'?(data.items||[]).map(x=>[text(x.title),text(x.note)].filter(Boolean).join(' · '))
      :cur.kind==='follows'?[...(data.authors||[]).map(x=>x.name||x.author),...(data.keywords||[]).map(x=>x.keyword||x)]:[];
    const clean=lines.map(text).filter(Boolean);
    host.innerHTML=clean.length?clean.map(s=>`<p translate="no">${esc(s)}</p>`).join(''):esc(W('打开资料查看完整内容','Open the material for full details'));
    if($('tmStudio')){state.meta=o.meta;tmDocReferences(state,cur);}
  }catch{
    if(!live())return;
    host.textContent=W('无法预览。刷新团队资料，核对访问范围。','Preview unavailable. Refresh to check access.');
    const retry=document.createElement('button');
    retry.className='nds-link';retry.textContent=W('重新读取','Retry');
    retry.onclick=()=>{if(live()){ndsTeamRevoke();tmLoad();}};host.append(retry);
  }
}
function ndsReaderSetup(){
  const search=$('ndsTopicQ');
  search.placeholder=W('搜索主题','Search topics');
  search.setAttribute('aria-label',search.placeholder);
}
function ndsFilterTopics(){
  const list=$('kbList').querySelector('.pane-scroll');if(!list)return;
  const term=$('ndsTopicQ').value.trim().toLocaleLowerCase();
  const rows=[...list.querySelectorAll('.list-nav-btn')];
  rows.forEach(el=>el.hidden=!!term&&!el.querySelector('span')?.textContent.toLocaleLowerCase().includes(term));
  let msg=list.querySelector('.nds-empty');
  const empty=term&&!rows.some(el=>!el.hidden);
  if(empty&&!msg){
    msg=document.createElement('div');msg.className='nds-empty';msg.textContent=W('没有匹配的主题','No matching topics');
    list.append(msg);
  }
  if(msg)msg.hidden=!empty;
}
function ndsBriefState(){
  const hint=$('ndsDigestHint');
  hint.textContent=W('先预览资料范围，再决定何时生成和投递','Review the source scope before setting a delivery time');
  $('ndsBriefLayout').classList.toggle('editing',!$('cardDigest').hidden);
}
