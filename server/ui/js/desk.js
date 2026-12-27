// Local workflows share the conversation identity, never its composer or attachments.
const W=(zh,en)=>L([zh,en]);
// Match the four member illustrations in the shared collaboration design.
function dsFace(id,size=34){
  const n=(id||'').split('').reduce((a,c)=>a*31+c.charCodeAt(0)|0,0)&3;
  const fur=['#d29a59','#889686','#727e83','#d27d47'][n],shade=['#945f38','#637065','#455559','#a74f30'][n],ground=['#f7e9c9','#deebd9','#dce9e8','#f6e4d5'][n],cream='#fff5de',ink='#302e27';
  const path=(d,c)=>`<path d="${d}" fill="${c}"/>`;
  const ears=n===3?path('M10 34 8 8Q17 9 26 20H39L56 8 54 36',shade):n===1?path('M11 36 10 13 29 19 38 19 54 13 53 36',shade):[17,47].map(x=>`<circle cx="${x}" cy="20" r="10" fill="${fur}"/><circle cx="${x}" cy="21" r="6" fill="${shade}"/>`).join('');
  const eyes=[22,42].map(x=>`<ellipse cx="${x}" cy="35" rx="${n===1?4.5:2.65}" ry="${n===1?5:3.1}" fill="${n===2?'white':ink}"/><circle cx="${x-.75}" cy="33.6" r="1" fill="${n===2?ink:'white'}"/>`).join('');
  return `<svg class="ds-face" width="${size}" height="${size}" viewBox="0 0 64 64" aria-hidden="true">
    <rect width="64" height="64" rx="20" fill="${ground}"/>${ears}
    ${path('M17 59Q17 44 32 44T47 59Q35 66 17 59',shade)}${path('M9 36Q10 15 32 15T55 36Q59 53 32 54T9 36',fur)}
    ${path(n===3?'M6 38q17 -6 26 6 10 -12 26 -6 -8 16 -26 16T6 38':'M11 40Q9 18 32 28Q54 18 53 40Q52 53 32 53T11 40',cream)}
    ${n===2?path('M12 36Q18 25 29 33Q27 45 17 43ZM52 36Q46 25 35 33Q37 45 47 43Z',shade):''}
    ${n===0?`<g stroke="${ink}" fill="none" stroke-width="2.1"><circle cx="22" cy="35" r="8"/><circle cx="42" cy="35" r="8"/><path d="M30 34H34"/></g>`:''}${eyes}
    ${n===1?path('M27 40Q32 36 37 40L32 46Z','#db9638'):path('M28 42Q32 39 36 42Q32 48 28 42',ink)+`<path d="M32 44Q30 48 28 46M32 44Q34 48 36 46" fill="none" stroke="${ink}" stroke-width="1.2"/>`}
    ${n===2?'<path d="M8 34v-6a24 24 0 0 1 48 0v7M56 38q0 12-15 10M9 33v9m46-9v9" stroke="#33454c" fill="none" stroke-width="4" stroke-linecap="round"/>':''}
    ${path('M24 55h16l-8 6Z',cream)}</svg>`;
}


const dsWords={
 paused:['已暂停','Paused'],pause:['暂停','Pause'],resume:['恢复','Resume'],limits:['调整限制','Adjust limits'],retarget:['改设备','Change device'],research:['只交研究结果','Research only'],reassign:['更新成员','Update member'],'output.save':['已存草稿','Draft saved'],'output.link':['已关联','Linked'],
 queued:['待安排','Queued'],running:['执行中','Running'],attention:['等你决定','Needs you'],review:['待验收','Review'],accepted:['已验收','Accepted'],ended:['已结束','Ended'],expired:['已到期','Expired'],
 sentBack:['已退回','Returned'],returned:['待补交','Revision due'],stale:['需重做','Outdated'],decision:['待选择','Decision'],offered:['待接手','Offered'],declined:['已拒收','Declined'],stopping:['停止中','Stopping'],stopped:['已停止','Stopped'],unknown:['结果待核对','Check outcome'],
 sending:['送达中','Sending'],sent:['待对方接单','Awaiting worker'],remote_running:['对方执行中','Remote running'],remote_review:['待对方回传','Awaiting summary'],unconfirmed:['送达待核对','Check receipt'],stop_pending:['停止待确认','Confirm stop'],
 waiting:['待接单','Incoming'],released:['已允许回传','Released'],submit:['执行分工','Run'],follow:['追问','Follow up'],consult:['请教','Consult'],accept:['验收','Accept'],return:['退回','Return'],append:['追加新版','New version'],resolve:['已选择','Resolved'],offer:['转派','Transfer'],take:['接手','Take over'],decline:['拒收','Declined'],stop:['停止','Stop'],closeUnknown:['已核对','Checked']
};
const dsWord=s=>dsWords[s]?L(dsWords[s]):W('待核对','Check');
const dsOp=s=>s==='review'?W('复核','Cross-check'):dsWord(s);
const dsTime=t=>fmtAt(t)||'—';
const dsBadge=s=>`<span class="ds-mark ${['accepted','released','running','remote_running'].includes(s)?'good':['review','returned','attention','waiting','decision','remote_review','offered'].includes(s)?'ask':['stale','expired','unknown','unconfirmed','stop_pending'].includes(s)?'bad':''}">${esc(dsWord(s))}</span>`;
const dsBtn=(t,a,pri=false,off=false)=>`<button type="button" class="${pri?'btn-ok':'ghost-pill'}" data-ds="${esc(a)}" ${off?'disabled':''}>${esc(t)}</button>`;
const dsFlat=(t,a)=>`<button type="button" class="ds-flat" data-ds="${esc(a)}">${esc(t)}</button>`;
const dsField=(t,k,v='',mode='',opts='')=>`<label class="ds-field">${esc(t)}${mode==='area'||mode==='large'?`<textarea data-df="${k}" class="${mode==='large'?'ds-large':''}" ${opts}>${esc(v??'')}</textarea>`:`<input type="${mode||'text'}" data-df="${k}" value="${esc(String(v??''))}" ${opts}>`}</label>`;
const dsPick=(t,k,value,items)=>`<label class="ds-field">${esc(t)}<nt-select data-df="${k}">${items.map(([id,label,off])=>`<option value="${esc(String(id))}" ${String(id)===String(value)?'selected':''} ${off?'disabled':''}>${esc(label)}</option>`).join('')}</nt-select></label>`;
const dsCheck=(label,k,on)=>`<label class="ds-check"><input type="checkbox" data-df="${esc(k)}" ${on?'checked':''}><span>${esc(label)}</span></label>`;
const dsNote=t=>`<div class="ds-note ds-copy">${esc(t)}</div>`;
// 搜索 / 筛选没有结果也只有一种样子：一句话加「清除筛选」
const dsMiss=(t,clear)=>dsNone('search',t,'',`<button type="button" class="ghost-pill" onclick="${clear}">${W('清除筛选','Clear filters')}</button>`);
// 空状态只有这一种样子（DESIGN §12 空态）：图标、一句「暂无…」、最多一行说明、动作排一行（主按钮在前）；只有一句时不加粗，用在小格子里
const dsNone=(icon,t,body='',acts='')=>`<div class="nds-empty">${ndsIcon(icon)}${body||acts?`<strong>${esc(t)}</strong>`:`<span>${esc(t)}</span>`}${body?`<span>${esc(body)}</span>`:''}${acts?`<div class="acts">${acts}</div>`:''}</div>`;
// 没读到也只有两种样子：整页、整栏用 dsErr（图标、原因、重试），弹窗和一小块用 errBar（一条：什么没读到、原因、重试）；设置里一行的值用 errTiny。「暂无…」只在真的读到了才写
const dsErr=(why,js='')=>dsNone('alert',why||W('读取失败','Could not load'),'',js?`<button type="button" class="ghost-pill" onclick="${js}">${W('重试','Retry')}</button>`:'');
const errBar=(what,why,js)=>`<div class="wk-err" role="alert">${what&&what+W('：',': ')}${esc(oneLang(why)||W('读取失败','Could not load'))} · <a class="olink" role="button" tabindex="0" onclick="${js}" onkeydown="keyAct(event,this)">${W('重试','Retry')}</a></div>`;
const errTiny=(why,js)=>`${W('读取失败','Failed to load')} · <a class="olink" role="button" tabindex="0" title="${esc(oneLang(why)||'')}" onclick="${js}" onkeydown="keyAct(event,this)">${W('重试','Retry')}</a>`;
const dsLong=t=>`<pre class="ds-long" translate="no">${esc(t||'—')}</pre>`;
const dsTitle=(t,action='')=>`<div class="ds-row"><h3 class="ds-grow">${esc(t)}</h3>${action}</div>`;
const dsItem=(title,sub,a,face='',tail='›')=>`<button type="button" class="ds-cell" data-ds="${esc(a)}">${face}<span class="ds-grow"><b class="ds-cut">${esc(title)}</b>${sub?`<span class="ds-meta">${esc(sub)}</span>`:''}</span>${tail}</button>`;
const dsAll=(d,key)=>d.data?.[key]||[];
const dsPeople=d=>dsAll(d,'members').filter(x=>x.enabled);
const dsMember=(d,id)=>dsAll(d,'members').find(x=>x.id===id);
const dsDevice=(d,id)=>!id?W('本机','This device'):dsAll(d,'devices').find(x=>x.id===id)?.name||id;
const dsLocation=k=>k==='bc'?'personal':ses.sid?`project:${encodeURIComponent(ses.pid??'')}:${encodeURIComponent(ses.sid)}`:'';
const dsRoomName=k=>k==='bc'?W('个人对话','Personal chat'):$('asTitle')?.textContent||W('项目会话','Project chat');
const dsInput=k=>$(k==='bc'?'bcIn':'asTx');
const dsPage=k=>k==='bc'?'bot':'as';
let ds=null,dsCache={},dsAt=null,dsPoll=null,dsWatchTimer;
function dsContext(k){
  if(!CHAT[k]||!resumeAllowed()||!teamPageScope)return;
  const room=dsLocation(k);if(!room)return;
  const {namespace,epoch}=teamPageScope;
  return {k,room,namespace,epoch,gen:teamPageGeneration,key:CHAT[k].dk(),label:dsRoomName(k)};
}
function dsValid(d){
  const t=d&&dsContext(d.k);
  return !!t&&d.gen===t.gen&&d.key===t.key&&d.namespace===t.namespace&&d.epoch===t.epoch&&d.room===t.room;
}
function dsLive(d){return d===ds&&$('dsPanel').open&&dsValid(d)}
function dsApi(d,action,body={}){
  if(!dsValid(d))throw Error(W('会话已切换','Conversation changed'));
  return postJ('/api/bot/desk',{...body,action,room:d.room,namespace:d.namespace,epoch:d.epoch});
}
function dsCacheFor(k){const c=dsCache[k];return dsValid(c)?c:null}
function dsInstall(d,data){
  if(!dsValid(d))return;
  const ctx=dsContext(d.k);dsCache[d.k]={...ctx,data,at:Date.now()};
  if(dsLive(d))d.data=data;
  if(view===dsPage(d.k)){dsMount(d.k);dsWatch(ctx,data)}
}
function dsWatch(ctx,data){
  clearTimeout(dsWatchTimer);
  if(!data||!dsValid(ctx)||view!==dsPage(ctx.k))return;
  const busy=data.jobs.some(j=>j.participants?.some(m=>dsLocalBusy(m.state)))||data.inbox?.some(item=>dsLocalBusy(item.state));
  if(!busy&&!data.policies?.length&&!data.devices?.length)return;
  dsWatchTimer=setTimeout(()=>{
    dsWatchTimer=null;
    if(!dsValid(ctx)||view!==dsPage(ctx.k)||document.hidden)return;
    if(ctx.k==='bc'&&btTab!=='chat'||ctx.k==='as'&&ses.mode==='term')return;
    dsRefresh(ctx.k,true);
  },busy?3000:30000);
}
document.addEventListener('visibilitychange',()=>{
  if(!document.hidden){
    if(view==='bot'&&btTab==='chat')dsRefresh('bc',true);
    else if(view==='as'&&ses.mode!=='term')dsRefresh('as',true);
  }
});
function dsRefresh(k,force=false){
  const ctx=dsContext(k);if(view!==dsPage(k))return;
  if(!ctx){delete dsCache[k];dsMount(k);return}
  const c=dsCacheFor(k);
  if(c?.loading||(!force&&c&&Date.now()-c.at<12000)){dsMount(k);if(!c?.loading&&!dsWatchTimer)dsWatch(ctx,c?.data);return}
  const entry=dsCache[k]={...ctx,data:c?.data,loading:true,at:Date.now()};
  dsMount(k);
  dsApi(ctx,'load').then(data=>{
    if(dsCache[k]===entry&&dsValid(ctx))dsInstall(ctx,data);
  }).catch(()=>{if(dsCache[k]===entry){entry.failed=true;entry.loading=false;dsMount(k)}});
}
function dsClose(){
  const d=ds;ds=null;clearTimeout(dsPoll);
  $('dsPanel').close();$('dsBody').replaceChildren();$('dsFoot').replaceChildren();$('dsHeading').textContent='';$('dsAlert').textContent='';
  if(d&&dsValid(d)&&d.returnTo?.isConnected)d.returnTo.focus({preventScroll:true});
}
function dsReset(){
  dsRoomClose(false);dsRoomDrafts.clear();
  tg=tgInitial();$('tgList').replaceChildren();$('tgMain').replaceChildren();$('tgFoot').replaceChildren();
  knReviewSeq++;knDrafts.clear();pubDesk=null;pubDrafts.clear();$('pubWorkspace').hidden=true;['pubHead','pubMain','pubFoot','pubSide'].forEach(id=>$(id).replaceChildren());kn.sub=null;kn.recs=null;kn.preferLast=false;kn.recsBusy=null;
  if(dlgKnCv.open)dlgKnCv.close();
  $('knView').replaceChildren();
  dsClose();dsCache={};clearTimeout(dsWatchTimer);dsWatchTimer=null;dsAtHide();
  document.querySelectorAll('.ds-cards,.ds-mini').forEach(el=>el.remove());
}
async function dsOpen(k,screen='members',seed={}){
  const ctx=dsContext(k);
  if(!ctx)return toast(W('先打开可用的会话','Open an accessible conversation first'));
  dsAtHide();
  const d=ds={...ctx,page:{type:screen,...seed},history:[],returnTo:document.activeElement,data:null};
  $('dsHeading').textContent=W('协作','Collaboration');
  $('dsBody').innerHTML=tmLoadingState();$('dsFoot').replaceChildren();$('dsAlert').textContent='';
  $('dsExit').setAttribute('aria-label',W('关闭','Close'));$('dsBack').setAttribute('aria-label',W('返回','Back'));$('dsBack').hidden=true;
  if(!$('dsPanel').open)$('dsPanel').showModal();
  try{
    const data=await dsApi(d,'load');if(!dsLive(d))return;
    dsInstall(d,data);
    if(screen==='job'||screen==='mail')await dsDetail(d,screen,seed.id,seed.next?null:seed.i||0,true);
    else if(screen==='recover'){await dsTaskRead(d,d.page);dsDraw(d)}
    else if(screen==='digest')await dsDigestPreview(d,d.page);
    else {dsInit(d,d.page);dsDraw(d)}
  }catch(err){dsFail(d,err)}
}
function dsFail(d,e){
  if(!dsLive(d))return;
  if(!d.drawn)return void($('dsBody').innerHTML=dsErr(e.message||String(e),'dsOpen(ds.k,ds.page.type,ds.page)'));
  $('dsAlert').textContent=e.message||String(e);
}
function dsGo(d,page,replace=false){
  if(!dsLive(d))return;
  if(!replace){d.page.top=$('dsBody').scrollTop;d.history.push(d.page)}
  d.page=page;dsInit(d,page);dsDraw(d);
}
function dsBack(d){
  if(!d.history.length)return dsClose();
  const p=d.page=d.history.pop();
  if(['job','mail'].includes(p.type))return dsDetail(d,p.type,p.id,p.i,true);
  dsDraw(d,p.top||0);
}
async function dsReload(d){
  const data=await dsApi(d,'load');if(dsLive(d))dsInstall(d,data);
}
async function dsDetail(d,type,id,i=0,replace=false){
  const data=await dsApi(d,type==='job'?'job':'peer.view',{id});if(!dsLive(d))return;
  if(type==='job'&&i===null)i=dsNextBranch(data);
  dsGo(d,{type,id,i,doc:data},replace);
}
function dsRender(d,title,body,foot='',top=0){
  const main=$('dsBody');
  $('dsHeading').textContent=title;$('dsBack').hidden=!d.history.length;$('dsAlert').textContent='';
  d.drawn=true;main.innerHTML=body;$('dsFoot').innerHTML=foot;main.scrollTop=top;
}
function dsDraw(d,top=0){
  if(!dsLive(d))return;
  const p=d.page;
  clearTimeout(dsPoll);
  const render=({digest:dsDigest,handoff:dsRoomForm,recover:dsRecover,members:dsDirectory,crews:dsDirectory,devices:dsDirectory,history:dsDirectory,templates:dsDirectory,member:dsProfile,crew:dsGroup,brief:dsBrief,job:dsJob,preview:dsPreview,act:dsDecide,mail:dsMail,policy:dsPolicy,copy:dsCopy,skill:dsSkill,save:dsSaveOutput,deliver:dsDeliverable,search:dsSearch})[p.type];
  const [title,body,foot]=render(d,p);
  dsRender(d,title,body,foot,top);
  dsSchedule(d,p);
}


function dsInit(d,p){
  const people=dsPeople(d),crew=d.data.crews.find(g=>g.id===p.crew);
  if(p.type==='handoff'){
    p.form={id:wfId(),to:d.data.crews.find(g=>g.id!==p.from)?.id||'',text:'',summary:'',attach:false,reply:''};
    return;
  }
  if(p.type==='member'){
    const item=dsMember(d,p.id);
    if(!item&&p.exampleKey&&p.id)throw Error(W('助理清单已变化，需刷新示例','Member list changed. Refresh examples.'));
    p.form=wfClone(item||{id:wfId(),rev:0,name:p.name||'',role:p.role||'',model:p.exampleKey?'':d.data.models[0]?.key||'',skill:''});
  }else if(p.type==='crew'){
    const g=d.data.crews.find(g=>g.id===p.id);
    p.form=wfClone(g||{id:wfId(),rev:0,name:'',lead:people[0]?.id||'',all:true,members:[]});
    p.selected=new Set(p.form.members);
  }else if(p.type==='brief'){
    const chosen=p.ids|| (crew?(crew.all?crew.members:[crew.lead]):[people[0]?.id].filter(Boolean));
    if(p.crewRev&&(!crew||p.crewRev!==crew.rev||chosen.some(id=>!crew.members.includes(id)||!dsMember(d,id)?.enabled)))
      throw Error(W('成员已变化，需重新点名。草稿已保留。','Group changed. Mention members again. Draft kept.'));
    const names=chosen.map(id=>dsMember(d,id)?.name||'');
    const title=p.probe?W('试用','Test')+' · '+names[0]:(p.text||p.title||'').slice(0,64);
    const goal=p.probe?W('请说明你的职责，并指出以下练习缺少的依据。有人说某个新功能会让用户更满意。','Describe your role and the evidence missing from this practice claim. A new feature will make users happier.'):(p.text||'');
    const criteria=p.probe?W('说明依据缺口，避免虚构','Identify gaps without making up facts'):p.criteria||W('回答目标，列出依据和待核对项','Address the goal, list evidence and flag gaps');
    p.form={id:wfId(),title,goal,criteria,probe:!!p.probe,crew:crew?.id||'',parallel:Math.min(3,Math.max(1,chosen.length)),minutes:60,limit:Math.max(4,chosen.length*3),tokens:0,
      independent:chosen.length>1&&!p.flowVersion,branches:chosen.map((id,i)=>{const st=p.steps?.[i];return typeof st==='object'&&st?{...dsBranch(d,id,st.work),output:st.output||dsBranch(d,id).output,needs:st.needs||[]}:dsBranch(d,id,st)})};
    p.form.branches.forEach(x=>{if(p.peers?.[x.member])x.peer=p.peers[x.member]});
    if(crew)p.form.crewRev=crew.rev;
    if(p.sourceSummary&&p.form.branches[0])p.form.branches[0].material=p.sourceSummary;
  }else if(p.type==='policy'){
    const rule=d.data.policies.find(r=>r.id===p.id);
    p.form={id:rule.id,rev:rule.rev,workerId:rule.workerId||people[0]?.id||'',return:rule.return===true,once:rule.once===true};
  }else if(p.type==='act'){
    p.form={note:'',question:'',source:p.source??'',confirmed:false,...p.preset};
    if(p.cmd==='offer'){
      const x=p.doc.branches[p.i],next=people.find(m=>m.id!==x.member);
      Object.assign(p.form,dsBranch(d,next?.id||''),{needs:[...x.needs],work:x.work,output:x.output});
    }
  }else if(p.type==='copy'){
    if(p.exampleRev!==undefined&&!d.data.templates.some(x=>x.id===p.id&&x.rev===p.exampleRev))throw Error(W('示例已变化，需刷新','Example changed. Refresh.'));
    p.form={id:wfId(),rev:0,name:p.name||'',text:p.text||'',flow:!!p.flow,approved:false};
  }else if(p.type==='skill'){
    p.form={name:p.name||'',description:p.description||'',text:p.text||'',op:wfId(),approved:false};
  }else if(p.type==='mail'){p.form={summary:''}}
  else if(p.type==='search'){p.form={query:''}}
  else if(p.type==='save'){dsInitSave(d,p)}
}
function dsBranch(d,id,work=''){
  const m=dsMember(d,id);
  return {member:id,work:work||m?.role||'',output:W('判断、依据和下一步建议','Opinion, evidence and next steps'),material:'',needs:[],peer:''};
}
function dsTabs(d,current){
  const tabs=[['members',W('成员','Members'),d.data.members.length],['crews',W('工作组','Groups'),d.data.crews.length],['devices',W('设备','Devices'),d.data.devices.length],['history',W('委托','Jobs'),d.data.jobs.length],['templates',W('复用','Reuse'),d.data.templates.length]];
  return `<nav class="ds-nav">${tabs.map(([name,t,count])=>`<button type="button" data-ds="nav:${name}" aria-current="${current===name}">${t} ${count||''}</button>`).join('')}</nav>`;
}
function dsDirectory(d,p){
  const {members,crews,policies,devices,inbox,jobs,templates}=d.data;
  const search=dsField(W('查找','Find'),'filter',p.filter||'','search',`placeholder="${W('姓名、职责、任务或技能','Names, roles, jobs or skills')}"`);
  let body=dsTabs(d,p.type),cta='',title=W('协作成员','Collaborators');
  const add=dsBtn(W('＋ 新建 Bot','＋ New bot'),'new-member',true);
  const list=rows=>`<div class="ds-list" data-ds-list>${rows.join('')}</div>`;
  if(p.type==='members'){
    if(members.length)body+=search+list(members.map(m=>dsItem(m.name,m.role+(m.skillName?' · '+m.skillName:''),'member:'+m.id,dsFace(m.id,42),`<span class="ds-mark ${m.enabled?'good':''}">${m.enabled?W('可用','Ready'):m.tested?W('停用','Off'):W('待试用','Test first')}</span> ›`)));
    body+=members.length?dsNote(W('成员只收到分工预览中的文字','Members receive only the text shown in the assignment preview')):dsNone('users',W('暂无协作成员','No collaborators yet'));
    cta=add;
  }else if(p.type==='crews'){
    title=W('工作组','Workgroups');
    body+=list(crews.map(g=>dsItem(g.name,(g.all?W('点名回复','Mention to reply'):W('组长答复','Lead replies'))+' · '+g.members.map(id=>dsMember(d,id)?.name||'—').join(W('、', ', ')),'enter-room:'+g.id,dsFace(g.lead))));
    if(!crews.length)body+=dsNone('users',W('暂无工作组','No workgroups yet'));
    cta=dsPeople(d).length?dsBtn(W('＋ 新建工作组','＋ New group'),'new-crew',true):add;
  }else if(p.type==='devices'){
    title=W('设备与接单','Devices and requests');
    body+=dsTitle(W('配对设备','Paired devices'),dsFlat(W('设备互访','Device access'),'device-open'))+(devices.length?list(devices.map(x=>dsItem(x.name||x.id,'','device-open','',`<span class="ds-muted">${esc(dsDeviceState(d,x))}</span>`))):dsNote(W('尚未配对设备','No paired devices')));
    body+=dsTitle(W('接单范围','Work policies'));
    body+=policies.length?list(policies.map(r=>dsItem(r.name+' · '+dsDevice(d,r.from),r.room,'policy:'+r.id,'',dsBadge(r.pending?'waiting':r.active?'accepted':'stopped')+' ›'))):dsNote(W('未授权接单','No requests allowed'));
    body+=dsTitle(W('收到的委托','Incoming requests'));
    body+=inbox.length?list(inbox.map(m=>dsItem(m.name+' → '+m.worker,dsDevice(d,m.from)+' · '+dsTime(m.updated),'mail:'+m.id,'',dsBadge(m.state)+' ›'))):dsNote(W('暂无收件','No requests yet'));
    body+=`<span class="ds-muted">${W('接单只收文字，不含文件和工具权限','Requests carry text only, never files or tool access')}</span>`;
    cta=dsBtn(W('更新在线状态','Check availability'),'online');
  }else if(p.type==='templates'){
    title=W('跨项目复用','Reuse in another project');
    body+=list(templates.map(x=>dsItem(x.name,(x.flow?W('工作流程','Workflow'):W('案例','Case'))+' · '+dsTime(x.updated),'template:'+x.id)));
    if(!templates.length)body+=dsNone('layers',W('暂无可复用的方法','No reusable methods yet'));
    cta=dsBtn(W('新建方法草稿','Draft a method'),'new-template');
  }else{
    title=W('本次会话的委托','Conversation jobs');
    if(jobs.length)body+=search+list(jobs.map(x=>dsItem(dsJobName(x,d),dsTime(x.updated)+' · '+x.accepted+'/'+x.total,'job:'+x.id,'',dsBadge(x.state)+' ›')));
    else body+=dsNone('send',W('本会话暂无委托','No jobs in this conversation.'));
    cta=dsBtn(W('发起委托','New job'),'new-job',true);
  }
  if(p.filter)queueMicrotask(()=>dsFilter(p.filter));
  return [title,body,(p.type==='devices'?'':dsFlat(W('刷新','Refresh'),'refresh'))+(p.type!=='history'&&dsPeople(d).length?dsBtn(W('发起委托','New job'),'new-job'):'')+cta];
}


function dsDeviceState(d,x){
  const live=d.online?.find(y=>y.id===x.id);
  // 离线时写上次响应是多久前（NDS 29 offline）；seen 是这台最后一次来同步的时间
  const seen=typeof live?.seen==='number'&&live.seen>0?live.seen:0;
  return (live?.online===true?W('在线','Online'):live?.online===false?W('离线','Offline')+(seen?W(` · 上次响应在 ${fmtAgo(seen)}`,` · last seen ${fmtAgo(seen)}`):''):W('未核对','Unchecked'))+(live?.level&&live.level!=='none'?' · '+W('已开互访','Access granted'):'');
}
function dsProfile(d,p){
  const m=p.form;
  const trial=d.data.jobs.find(j=>j.probe&&j.state==='accepted'&&j.participants?.[0]?.member===m.id&&j.participants[0].profileRev===m.rev);
  const models=d.data.models.map(x=>[x.key,x.name?x.name+' · '+x.key:x.key]);
  const skills=d.data.skills.map(x=>[x.id,x.name]);
  const body=`<div class="ds-row">${dsFace(m.id,52)}<div class="ds-grow"><h3>${esc(m.name||W('新成员','New member'))}</h3><span class="ds-muted">${W('本机 · 只处理明确交给它的文字','Local · Receives only assigned text')}</span></div></div>`
    +dsField(W('名称','Name'),'name',m.name,'','maxlength="40"')+dsField(W('职责和回答要求','Role and response instructions'),'role',m.role,'area')
    +dsPick(W('个人模型','Personal model'),'model',m.model,[[ '',W('选择模型','Select model')],...models])
    +(!models.length?dsNote(W('先在模型设置中连接个人模型','Connect a personal model in settings first'))+dsBtn(W('配置模型','Configure model'),'model'):'')
    +dsPick(W('启用的技能','Enabled skill'),'skill',m.skill,[[ '',W('不使用技能','No skill')],...skills])
    +(m.skill&&!skills.some(([id])=>id===m.skill)?dsNote(W('原技能已不可用，需重新选择','Original skill unavailable. Select again.')):'')
    +dsNote(W('修改后须重新试用。预览并批准练习题后才会调用模型。','Changes need a fresh test. Practice prompts run only after you review and approve them.'))
    +(m.rev?dsTitle(W('最近参与','Recent jobs'))+`<div class="ds-list">${d.data.jobs.filter(j=>j.participants?.some(x=>x.member===m.id)).slice(0,5).map(x=>dsItem(dsJobName(x),dsTime(x.updated),'job:'+x.id,'',dsBadge(x.state))).join('')}</div>`:'');
  const buttons=m.rev?(m.enabled?dsFlat(W('停用','Disable'),'disable')+dsBtn(W('单独问','Ask directly'),'ask:'+m.id):trial?dsBtn(W('启用','Enable'),'enable:'+trial.id,true):dsBtn(W('试用','Test'),'probe:'+m.id)):'';
  return [m.rev?W('成员资料','Member details'):W('新建 Bot','New bot'),body,buttons+dsBtn(W('保存并试用','Save and test'),'save-member',!m.enabled,!models.length)];
}
function dsGroup(d,p){
  const g=p.form;
  const people=d.data.members.filter(m=>m.enabled||p.selected.has(m.id));
  const box=dsField(W('组名','Group name'),'name',g.name)+dsTitle(W('成员','Members'))
    +`<div class="ds-grid">${people.map(m=>dsCheck(m.name+(m.enabled?'':' · '+W('已停用','Off')),'include.'+m.id,p.selected.has(m.id))).join('')}</div>`
    +dsPick(W('组长','Lead'),'lead',g.lead,[[ '',W('选择组长','Select lead')],...people.filter(m=>p.selected.has(m.id)&&m.enabled).map(m=>[m.id,m.name])])
    +dsCheck(W('组内仅被点名的成员回复。关闭后仅由组长回复。','Only mentioned members reply in the group. Turn off to ask the lead instead.'),'all',g.all)
    +(g.rev?dsTitle(W('组内委托','Group jobs'))+`<div class="ds-list">${d.data.jobs.filter(x=>x.crew===g.id||x.groups?.includes(g.id)).map(x=>dsItem(dsJobName(x),dsTime(x.updated),'job:'+x.id,'',dsBadge(x.state))).join('')}</div>`:'');
  return [g.rev?W('工作组','Group'):W('新建工作组','New group'),box,(g.rev?dsFlat(W('删除组','Delete group'),'remove-crew')+dsBtn(W('进入会话','Join chat'),'enter-room:'+g.id):'')+dsBtn(W('保存组','Save group'),'save-crew',true)];
}
function dsBranchFields(d,p,x,i,transfer=false){
  const f=transfer?'':'branches.'+i+'.',draft=p.form;
  const g=d.data.crews.find(c=>c.id===(transfer?x.toCrew:draft.crew));
  const members=(draft.probe?[dsMember(d,x.member)]:dsPeople(d)).filter(m=>m&&(!g||g.members.includes(m.id)));
  const available=members.filter(m=>!transfer||m.id!==p.doc.branches[i].member);
  const targets=[[ '',W('本机','This device')],...d.data.devices.map(x=>[x.id,(x.name||x.id)+' · '+dsDeviceState(d,x)])];
  const options=(transfer?p.doc.branches:draft.branches).slice(0,i);
  return `<div class="ds-stack ds-box">
    <div class="ds-row">${dsFace(x.member)}<b class="ds-grow">${esc(dsMember(d,x.member)?.name||W('选择成员','Choose a member'))}</b>${!draft.probe&&!transfer&&draft.branches.length>1?dsFlat(W('移除','Remove'),'remove-branch:'+i):''}</div>
    ${transfer?dsPick(W('接手组','Receiving group'),'toCrew',x.toCrew||'',[['',W('直接转给成员','Transfer directly')],...d.data.crews.map(g=>[g.id,g.name])]):''}
    ${!draft.probe?`<div class="ds-grid">${dsPick(W('负责人','Owner'),f+'member',x.member,[['',W('选择成员','Choose a member')],...available.map(m=>[m.id,m.name])])}${dsPick(W('执行设备','Run on'),f+'peer',x.peer,targets)}</div>`:''}
    ${dsField(W('本次分工','Assignment'),f+'work',x.work,'area')}
    ${dsField(W('交付要求','Deliverable'),f+'output',x.output)}
    ${draft.probe?'':dsField(W('只给这位成员的材料，可留空','Material for this member only, optional'),f+'material',x.material,'area')}
    ${x.peer&&!draft.probe?dsCheck(W('允许把本步材料和上游交付交给这台设备（默认仅限本机）','Allow this step\'s material and upstream work on that device (local only by default)'),f+'shareMaterial',x.shareMaterial):''}
    ${options.length?`<details ${x.needs?.length?'open':''}><summary>${W('使用已验收的前置交付','Use accepted upstream work')}</summary><div class="ds-fields">${options.map((v,j)=>dsCheck((j+1)+' · '+(dsMember(d,v.member)?.name||'—')+' · '+v.output,f+'need.'+j,x.needs?.includes(j))).join('')}</div></details>`:''}
  </div>`;
}
function dsBrief(d,p){
  const f=p.form,persons=dsPeople(d);
  if(!f.probe&&!persons.length)return [W('发起委托','New job'),dsNote(W('先添加成员，试用通过后启用','Add a member, test them and enable them first')),dsBtn(W('查看成员','View members'),'nav:members',true)];
  const head=dsNote(d.label+' · '+W('不读取对话历史或附件。这里只创建委托，执行前逐项确认。','No chat history or attachments. Creating a job does not run it. Approve each request separately.'));
  // 两档预设（NDS 30 plan）：交给工作组（研究、写作与独立复核）/ 只交给个人助理（先整理材料，完成后交还）；之后照样可以逐项改
  const crew=d.data.crews.find(g=>g.members.filter(id=>dsMember(d,id)?.enabled).length>1);
  // 没有多人工作组时第一档也显示，置灰并说明先建组（不直接藏掉）
  const presets=f.probe||f.flowVersion?'':`<div class="ds-row">${dsBtn(W('交给工作组 · 研究、写作与独立复核','Group · research, writing and independent review'),'preset:crew',f.preset==='crew',!crew)}${dsBtn(W('只交给个人助理 · 先整理材料','Personal assistant · gather material first'),'preset:solo',f.preset==='solo')}</div>`;
  // 预期交付：几步、谁做、交出什么；不随委托交出的东西写清楚
  const expect=f.probe?'':dsTitle(W(`预期交付 · ${f.branches.length} 步`,`Expected delivery · ${f.branches.length} steps`))+`<div class="ds-list ds-expect">${f.branches.map((x,i)=>`<div class="ds-row"><span class="sub">${esc(dsMember(d,x.member)?.name||'—')}</span><b>${esc(x.work||'—')}</b><small>${esc(x.output||'')}${x.needs?.length?' · '+W('接 ','after ')+x.needs.map(n=>n+1).join(W('、', ', ')):''}</small></div>`).join('')}</div>`+dsNote(W('私人会话、项目资料与设备权限不随委托交出，只交上面写明的内容','Private chats, project files and device access are not handed over, only what is written above'));
  const body=head+presets+dsField(W('任务名','Job name'),'title',f.title)+dsField(W('共同目标','Shared goal'),'goal',f.goal,'area')+dsField(W('验收条件','Acceptance criteria'),'criteria',f.criteria,'area')
    +(!f.probe?dsPick(W('工作组','Group'),'crew',f.crew,[['',W('临时分工','Ad hoc')],...d.data.crews.map(x=>[x.id,x.name])]):'')
    // 预期交付先看（NDS 30 plan）；逐个分工的编辑和执行限制收进「调整」，需要时再展开
    +expect
    +(!f.probe&&!crew?dsNote(W('暂无两人以上的工作组。在「工作组」中建组后，才能交给工作组。','No group with two or more members yet. Create one under Groups to hand off to a group.')):'')
    +(f.probe?'':`<div class="ds-row">${dsFlat(W('从自己的 Skill 设计流程 ›','Design a workflow from your own skill ›'),'flow')}${dsFlat((f.adjust?W('收起分工与限制','Hide assignments and limits'):W('调整分工与限制','Adjust assignments and limits')),'adjust')}</div>`)
    +(f.probe||f.adjust?(!f.probe&&f.branches.length>1?dsCheck(W('先让不同成员独立判断，再开放互问','Gather independent opinions before consultation'),'independent',f.independent):'')
    +f.branches.map((x,i)=>dsBranchFields(d,p,x,i)).join('')
    +(!f.probe&&f.branches.length<12?dsBtn(W('＋ 添加分工','＋ Add assignment'),'add-branch'):'')
    +dsTitle(W('执行限制','Execution limits'))
    +`<div class="ds-grid">${dsField(W('最多批准次数','Approval limit'),'limit',f.limit,'number','min="1" max="100"') }${dsField(W('最多并行','Parallel limit'),'parallel',f.parallel,'number','min="1" max="6"')}${dsField(W('时限（分钟）','Minutes'),'minutes',f.minutes,'number','min="1" max="10080"')}${dsField(W('累计 Token 阈值（含缓存）','Total token threshold including cache'),'tokens',f.tokens,'number','min="0" max="100000000"')}</div>`
    +dsNote(W('设为 0 时不限量。设限后，用量未知或达标将暂停新调用。单次调用可能超出阈值，费用以服务商账单为准。','Zero disables the limit. Unknown usage or reaching the threshold pauses new calls. A single call may exceed it. Check your provider’s bill.')):'');
  return [f.probe?W('试用成员','Test member'):W('发起委托','New job'),body,dsBtn(W('建立委托','Create job'),'create-job',true)];
}


const dsPending=s=>['sending','sent','unconfirmed','remote_running','remote_review','stop_pending'].includes(s);
const dsLocalBusy=s=>['running','stopping'].includes(s);
const dsBase=(p)=>({id:p.doc.id,index:p.i,rev:p.doc.rev});
// 委托短编号 C-n：同一会话同一组内递增，两组可同号，所以带上组名
const dsJobName=(j,d)=>{const g=j.crew&&d?.data?.crews.find(c=>c.id===j.crew);return j.short?`C-${j.short}${g?' · '+g.name:''} · ${j.title}`:j.title};
// Pi reports uncached input, output, cache reads and cache writes separately.
const dsTokenFields=['input','output','cacheRead','cacheWrite'];
function dsUsageTotals(attempts){
  const sums={input:0,output:0,cacheRead:0,cacheWrite:0};
  let complete=0,known=0,hasValue=false;
  for(const a of attempts){
    let full=true;
    for(const k of dsTokenFields){
      const n=a.usage?.[k];
      if(!Number.isSafeInteger(n)||n<0){sums[k]=null;full=false;continue;}
      hasValue=true;known+=n;
      if(sums[k]!==null)sums[k]+=n;
    }
    if(full)complete++;
  }
  const valid=Number.isSafeInteger(known);
  return {sums,complete,known:hasValue&&valid?known:null,total:valid&&complete===attempts.length?known:null};
}
const dsTokenText=n=>Number.isSafeInteger(n)&&n>=0?n.toLocaleString():W('未知','Unknown');
function dsUsageDetail(t){
  const u=t.sums;
  return W('合计 ','Total ')+dsTokenText(t.total)+' Token · '+W('输入 ','Input ')+dsTokenText(u.input)+W(' · 输出 ',' · Output ')+dsTokenText(u.output)
    +W(' · 读缓存 ',' · Cache read ')+dsTokenText(u.cacheRead)+W(' · 写缓存 ',' · Cache write ')+dsTokenText(u.cacheWrite);
}
function dsUsage(u){return dsUsageDetail(dsUsageTotals([{usage:u}]));}
function dsLedger(j){
  const a=j.branches.flatMap(x=>x.attempts);
  const {total,known}=dsUsageTotals(a),partial=total===null;
  return `<span class="ds-muted">${W('已批准 ','Approved ')}${a.length}/${j.limit} · ${W('并行上限 ','Parallel limit ')}${j.parallel} · ${dsTime(j.deadline)} ${W('截止','due')}<br>${partial?W('已知用量 ','Known usage '):W('用量 ','Usage ')}${dsTokenText(total??known)}${j.tokens?' / '+j.tokens:''} Token ${partial?W('· 有未核对项','· Incomplete'):''}</span>`;
}
function dsResult(a,x,n,total){
  const review=x.history.filter(v=>v.op===a.op);
  const decision=review.filter(v=>['accept','return'].includes(v.verdict)).at(-1);
  const state=x.acceptedOp===a.op||decision?.verdict==='accept'?'accepted':decision?.verdict==='return'?'sentBack':a.state;
  const refs=v=>Array.isArray(v)&&v.length?`<ul>${v.map(s=>`<li>${esc(String(s))}</li>`).join('')}</ul>`:'';
  return `<section class="ds-box ds-stack" data-ds-result="${n}">
    <div class="ds-row">${dsFace(a.member,29)}<b class="ds-grow">${esc(a.name)} · V${n+1}</b>${dsBadge(state)}</div>
    <div class="ds-row"><span class="ds-muted">${esc(dsTime(a.ended||a.at))} · ${esc(a.worker||'')} ${esc(a.model||W('模型待核对','Check model'))} · ${dsUsage(a.usage)}</span></div>
    ${a.question?dsNote(a.question):''}${a.text?dsLong(a.text):''}
    ${a.reason?dsNote(oneLang(a.reason)):''}
    ${a.decision?dsNote(W('待你确认 · ','Decision · ')+a.decision):''}
    ${a.state==='review'?`<details><summary>${W('核对依据与缺口','Evidence and gaps')}</summary>
    <b>${W('成员提供的依据','Evidence supplied')}</b>${refs(a.evidence)||dsNote(W('未单列依据，需核对原始材料','No separate evidence. Check the source.'))}
    <b>${W('待补充','Gaps')}</b>${refs(a.missing)||dsNote(W('未列出缺口，需核对验收条件','No listed gaps. Verify the acceptance criteria.'))}</details>`:''}
    <details><summary>${W('批准内容与回执','Approved input and receipt')}</summary>
      ${dsLong(a.prompt)}<span class="ds-muted" translate="no">${esc(a.op)}<br>${esc(a.approval)}</span>
      ${a.raw&&a.raw!==a.text?dsLong(a.raw):''}
      ${a.inputs?.length?dsNote(W('引用版本 · ','Inputs · ')+a.inputs.join(' · ')):''}
      ${a.source?.op?dsNote(W('参考意见 · ','Consulted · ')+a.source.op):''}
      ${dsNote(W('价格与实际扣费以服务商账单为准','Pricing and actual charges depend on the provider bill'))}
    </details>
    ${review.map(h=>`<div class="ds-muted">${esc(dsTime(h.at))} · ${esc(dsOp(h.verdict))} · ${esc(h.note||'—')}</div>`).join('')}
    ${a.state==='review'&&!x.probe?`<div class="ds-row">${a.piece?dsBtn(W('打开草稿','Open draft')+' #'+a.piece,'piece:'+a.piece):dsBtn(W('另存成品','Save as draft'),'save:'+n)}
       ${dsBtn(W('交付到事项','Deliver to item'),'deliver:'+n)}
       ${a.piece&&!a.project?dsBtn(W('关联项目','Link project'),'link:'+n):''}
       ${a.project?`<span class="ds-muted">${W('已关联项目','Linked to project')} #${Number(a.project)}</span>`:''}
       ${n===total-1&&n?dsFlat(W('对比前版','Compare previous'),'compare:'+n):''}</div>`:''}
  </section>`;
}
function dsJob(d,p){
  const j=p.doc,i=p.i,x=j.branches[i],s=x.state;
  const person=dsMember(d,x.member);
  const wait=x.needs.filter(n=>j.branches[n]?.state!=='accepted');

  const canAsk=!j.probe&&s==='review'&&!j.paused&&(!j.independent||j.branches.filter(y=>!y.needs.length).every(y=>y.answers?.length||y.state==='stopped'));
  const others=j.branches.map((b,n)=>[b,n]).filter(([b,n])=>n!==i&&b.member!==x.member&&b.state==='review');
  const blocked=person?.rev!==x.profileRev||(!j.probe&&!person?.enabled);
  const pick=j.branches.map((v,n)=>`<button type="button" class="ds-unit ${n===i?'on':''}" data-ds="branch:${n}" aria-pressed="${n===i}">
     <span class="ds-row">${dsFace(v.member,32)}<b class="ds-grow">${n+1}. ${esc(v.work||v.name)}</b>${dsBadge(v.state)}</span>
     <span class="ds-muted">${esc([v.work?v.name:'',dsDevice(d,v.peer),v.output].filter(Boolean).join(' · '))}</span></button>`).join('');
  // 进度条与「交给这一步 → 交回」链条（NDS 30 crew）
  const done=j.branches.filter(v=>v.state==='accepted').length,total=j.branches.length;
  const chain=`<div class="ds-chain"><small>${W(`第 ${i+1} 步 / 共 ${total} 步`,`Step ${i+1} of ${total}`)}</small><span>${x.needs.length?esc(x.needs.map(n=>j.branches[n]?.output||j.branches[n]?.name).join(W('、', ', '))):W('委托说明','The brief')} → <b>${esc(x.output||'—')}</b></span></div>`;
  const stage=`<div class="ds-box ds-stack ds-neutral">
    ${dsTitle(dsJobName(j,d),dsBadge(j.state))}${j.goal===j.title?'':`<div class="ds-copy">${esc(j.goal)}</div>`}
    <div class="ds-prog" role="progressbar" aria-valuemin="0" aria-valuemax="${total}" aria-valuenow="${done}"><i style="width:${total?Math.round(done/total*100):0}%"></i></div><small class="ds-muted">${W(`已验收 ${done} / ${total}`,`${done} of ${total} accepted`)}</small>
    <details><summary>${W('验收条件与执行限制','Criteria and limits')}</summary>${dsLong(j.criteria)}
      <div class="ds-row">${dsLedger(j)}${!j.ended&&!j.probe?dsFlat(W('调整','Adjust'),'act:limits'):''}</div></details>
    <div class="ds-row">${dsFlat(W('刷新','Refresh'),'refresh')}${!j.ended&&!j.probe?dsFlat(j.paused?W('恢复后续','Resume'):W('暂停后续','Pause next steps'),j.paused?'resume':'pause'):''}${dsFlat(W('协作记录','Activity'),'activity')}${j.crew&&d.data.crews.some(g=>g.id===j.crew)?dsFlat(W('组内对话','Group chat'),'enter-room:'+j.crew):''}</div>
    ${j.paused?dsNote(W('暂停新增执行，已发出的任务仍可交回','Paused. Existing calls can still return.')):''}
  </div>`;
  let actions='',foot='',extra='';
  if(['queued','returned','stale'].includes(s)){
    if(wait.length)extra+=dsNote(W('等待前置验收 · ','Waiting for acceptance · ')+wait.map(n=>j.branches[n].name).join(W('、', ', ')));
    if(x.waiting)extra+=dsNote(W('排队中 · ','Queued · ')+oneLang(x.waiting.reason)+W('。恢复后点「预览执行」重新核对，不会自动开跑。',' Once it can run, preview again; it will not start on its own.'));
    if(blocked)extra+=dsNote(W('成员已变化，需转派或重新选择','Member changed. Reassign or choose again.'));
    if(x.peer)extra+=dsNote(W('申请仅含设备、会话编号和成员信息。对方允许接单和回传后，才可预览并发送正文。','The request includes only the device, conversation ID and member. The other device must allow jobs and replies before you preview and send text.'));
    const ready=!x.peer||p.route?.route;
    if(p.route?.route)extra+=dsNote(p.route.route.worker+' · '+p.route.route.model+' · '+(p.route.route.return?W('允许摘要回传','Summary allowed'):W('未允许回传','Return disabled')));
    if(p.route?.state==='restricted')extra+=dsNote(W('尚未获准，在接单机的设备页核对后重查','Permission pending. Check the worker device, then retry.'));
    if(x.peer)actions+=dsBtn(W('核对接单范围','Request policy'),'probe-device');
    // 设备离线（NDS 26）：还没发出的分工可以收回，改在本机做
    if(x.peer&&d.online?.find(y=>y.id===x.peer)?.online===false){
      extra+=dsNote(W('接单设备离线，此步骤尚未发出。可收回，改在本机执行。','The worker device is offline and nothing was sent. You can take this step back and run it here.'));
      actions+=dsBtn(W('改在本机执行','Run here instead'),'local-here');
    }
    foot=dsBtn(W('预览执行','Preview run'),'preview:submit',true,!!(wait.length||blocked||j.paused||!ready||p.route?.route?.return===false));
    if(!j.probe&&(x.peer||d.data.devices.length))actions+=dsFlat(W('改设备','Change device'),'act:retarget');
    if(blocked&&!j.probe)actions+=dsFlat(W('更新成员','Update member'),'act:reassign');
  }
  if(s==='review'){
    foot=dsBtn(W('退回补交','Request revision'),'act:return')+dsBtn(W('核对并验收','Review and accept'),'act:accept',true);
    if(j.branches.some(y=>y.needs?.includes(i)&&!['stopped','accepted'].includes(y.state)))actions+=dsFlat(W('未达门槛，只交研究结果','Below threshold: keep as research only'),'act:research');
    if(canAsk)actions+=dsBtn(W('追问','Follow up'),'act:follow')+(others.length?dsBtn(W('成员互问','Consult'),'act:consult')+dsBtn(W('交由他人复核','Cross-check'),'act:review'):'');
    if(!j.probe&&!canAsk&&j.independent)extra+=dsNote(W('收齐独立初判后可以互问','Consult after initial opinions arrive'));
  }
  if(s==='accepted'){
    if(j.probe){
      const enabled=person?.enabled&&person?.tested===j.id;
      foot=enabled?dsBtn(W('直接问','Ask directly'),'ask:'+x.member,true):person?.rev===x.profileRev?dsBtn(W('启用成员','Enable member'),'enable:'+j.id,true):dsBtn(W('查看成员','View member'),'member:'+x.member);
    }else{
      actions+=dsFlat(W('追加新版','Request new version'),'act:append');
      foot=dsBtn(W('提炼做法','Save method'),'extract-job',true);
    }
  }
  if(s==='decision'){extra+=dsNote(x.decision);foot=dsBtn(W('给出决定','Decide'),'act:resolve',true)}
  if(s==='offered'){extra+=dsNote((x.offer.crewName||'')+' · '+x.offer.name+'\n'+x.reason+'\n'+x.offer.work+'\n'+x.offer.output+'\n'+(x.offer.material||''));foot=dsBtn(W('拒收','Decline'),'act:decline')+dsBtn(W('接手分工','Take over'),'take',true)}
  if(s==='unknown'){extra+=dsNote(W('上次执行结果未知。核对服务商记录，系统不会重放。','No confirmed result. Check provider records. No automatic replay.'));foot=dsBtn(W('核对后关闭','Close after checking'),'act:closeUnknown')}
  if(dsPending(s)){
    extra+=dsNote(W('只查原操作的回执。停止请求也需等接单机确认。','Check the same operation. Stops require remote confirmation.'));
    foot=dsBtn(W('请求停止','Request stop'),'remote-stop')+dsBtn(W('核对原请求','Check the original request'),'remote-check',true);
  }
  if(!j.probe&&['queued','returned','review','stale'].includes(s))actions+=dsFlat(W('转派','Transfer'),'act:offer');
  if(!j.probe&&['queued','returned','review'].includes(s))actions+=dsFlat(W('等待决定','Hold for decision'),'act:decision');
  if(!dsPending(s)&&!['accepted','stopped','unknown','declined','stopping'].includes(s))actions+=dsFlat(W('停止分支','Stop branch'),'act:stop');
  const attempts=x.attempts.map((a,n)=>dsResult(a,{...x,probe:j.probe},n,x.attempts.length)).reverse();
  const previous=attempts.length>1?`<details id="dsPast"><summary>${W('以前版本与尝试','Earlier versions and attempts')} · ${attempts.length-1}</summary><div class="ds-stack">${attempts.slice(1).join('')}</div></details>`:'';
  const body=stage+dsTitle(W('本次分工','Assignments'))+`<div class="ds-grid">${pick}</div>`
    +dsTitle([...new Set([x.work,x.name,dsDevice(d,x.peer)].filter(Boolean))].join(' · '),total>1?'':dsBadge(s))+chain+`<details><summary>${W('分工、材料与模型','Scope, materials and model')}</summary>${dsLong([x.work,x.output,x.material,x.skill,x.peer?dsDevice(d,x.peer):x.model].filter(Boolean).join('\n\n'))}</details>`
    +(x.note?dsNote(x.note):'')+extra+(attempts[0]||'')+previous
    // 交付清单（NDS 30 proof）：每一步交回物，已验收的打勾
    +(total>1?dsTitle(W('交付清单','Deliverables'))+`<div class="ds-row ds-wrap">${j.branches.map(v=>`<span class="tg ${v.state==='accepted'?'n':'g'}">${v.state==='accepted'?ndsIcon('check'):''}${esc(v.output||v.name)}</span>`).join('')}</div>`:'')
    +`<div class="ds-row">${actions}</div><details id="dsEvents"><summary>${W('协作过程','Activity')} · ${j.events.length}</summary>${dsEvents(j)}</details>`;
  return [j.probe?W('试用结果','Member test'):W('协作过程','Collaboration'),body,foot];
}


function dsEvents(j){
  const items=j.events.slice().reverse().map(e=>`<div class="ds-cell"><div class="ds-grow"><b>${esc(e.name||j.branches[e.index]?.name||'')}${e.to?' → '+esc(e.to):''}</b> · ${esc(dsWord(e.type))}${e.note?`<div class="ds-copy">${esc(oneLang(e.note))}</div>`:''}<span class="ds-meta">${dsTime(e.at)} · ${esc(e.op||'')}</span></div></div>`);
  return items.join('')||dsNote(W('尚未执行','Nothing run yet'));
}
// 按钮写要做的事；状态词当动作说不通的几个单独写
const dsVerbs={decline:['拒收','Decline'],resolve:['确定选择','Confirm choice'],decision:['交由选择','Ask for a decision'],closeUnknown:['关闭','Close']};
function dsDecide(d,p){
  const j=p.doc,x=j.branches[p.i],f=p.form,c=p.cmd;
  const confirm=dsCheck(W('我已核对这次调整','I reviewed this change'),'confirmed',f.confirmed);
  let title=dsOp(c),body=dsTitle(x.name,dsBadge(x.state)),ok='';
  if(c==='offer'){
    body+=dsNote(W('仅转交下列分工和选定的输入。旧对话和原审批保留在发起处。','The recipient gets the brief and selected inputs only. Earlier chats and approvals stay here.'))
      +dsBranchFields(d,p,f,p.i,true)+dsField(W('转派原因','Reason for transfer'),'note',f.note,'area');
  }else if(c==='limits'){
    f.minutes??=Math.max(1,Math.ceil((j.deadline-Date.now()/1000)/60));
    for(const key of ['limit','parallel','tokens'])f[key]??=j[key];
    body+=dsLedger(j)+dsNote(W('新时限从现在计算。已发出的任务保留原截止时间。','The new deadline starts now. Dispatched work keeps its original deadline.'))
      +dsField(W('最多批准次数','Approval limit'),'limit',f.limit,'number')+dsField(W('并行上限','Parallel calls'),'parallel',f.parallel,'number')
      +dsField(W('Token 阈值，0 为不限','Token threshold, 0 for unlimited'),'tokens',f.tokens,'number')
      +dsField(W('从现在起的分钟数','Minutes from now'),'minutes',f.minutes,'number')+confirm;
  }else if(c==='retarget'){
    f.peer??=x.peer;
    f.shareMaterial??=x.shareMaterial===true;
    body+=dsPick(W('执行设备','Device'),'peer',f.peer,[[ '',W('本机','This device')],...d.data.devices.map(v=>[v.id,v.name||v.id])])+(f.peer&&(x.material||x.needs?.length)?dsCheck(W('允许把本步材料和上游交付交给这台设备（默认仅限本机）','Allow this step\'s material and upstream work on that device (local only by default)'),'shareMaterial',f.shareMaterial):'')+dsNote(W('仅更改未发出的分工。执行前须再次预览。','Only changes unsubmitted work. Preview again before sending.'));
  }else if(c==='reassign'){
    const m=dsMember(d,x.member);
    f.profileRev=m?.rev;
    body+=dsNote([m?.name,m?.role,m?.model,m?.skillName].filter(Boolean).join('\n'))+confirm;
  }else if(['consult','review','follow'].includes(c)){
    if(c!=='follow'){
      const targets=j.branches.flatMap((b,n)=>n!==p.i&&b.member!==x.member&&b.state==='review'?[[n,b.name+' · '+dsDevice(d,b.peer)]]:[]);
      body+=dsPick(W('答复成员','Ask'),'source',f.source,[['',W('选择待验收的另一位成员','Choose another member in review')],...targets]);
      if(!targets.length)body+=dsNote(W('可选择另一位已交回结果、仍待验收的成员答复','Choose another member whose response is still in review'));
      if(f.source!==''&&j.branches[Number(f.source)]?.peer){
        body+=dsBtn(W('核对接单范围','Request policy'),'respondent');
        if(p.route)body+=dsNote(p.route.route?.worker||W('尚未取得许可','Permission pending'));
      }
      body+=dsTitle(W('将附上这份意见','Include this opinion'))+dsLong(x.answers?.at(-1)?.text);
    }
    body+=dsField(W('你的问题或复核要求','Question or review request'),'question',f.question,'large');
    ok=W('核对输入','Check input');
  }else{
    if(['accept','return','append'].includes(c))body+=dsTitle(W('验收条件','Criteria'))+dsLong(j.criteria)+dsLong(x.answers?.at(-1)?.text);
    if(c==='accept')body+=dsNote(W('只验收当前交付。保存、关联与发布需另行操作。','Accept this version only. Saving, linking and publishing are separate.'));
    if(['return','append'].includes(c))body+=dsNote(W('保留原版本，依赖该版本的分工需重新检查','Previous versions stay available. Dependent work needs review.'));
    if(c==='stop')body+=dsNote(W('同时停止依赖本分支的未完成分工。已产生的调用可能计费。','Stops pending dependencies too. Existing calls may be billed.'));
    if(c==='research')body+=dsTitle(W('验收条件','Criteria'))+dsLong(j.criteria)+dsLong(x.answers?.at(-1)?.text)+dsNote(W('这一版作为研究结果交回，依赖它的后续步骤全部停止、不再开跑','This version is kept as research only; every step that depends on it stops and will not run.'));
    if(c==='closeUnknown')body+=confirm;
    if(c==='resolve')body+=dsLong(x.decision);
    body+=dsField(c==='decision'?W('待选内容','Decision needed'):c==='resolve'?W('选择与后续要求','Decision and next steps'):c==='accept'||c==='stop'||c==='research'?W('备注，可留空','Optional note'):W('原因或具体要求','Reason or instructions'),'note',f.note,'area');
  }
  return [title,body,dsBtn(ok||(dsVerbs[c]?L(dsVerbs[c]):title),'confirm-act',true)];
}
function dsPreview(d,p){
  const q=p.preview;
  const sending=!!q.peer;
  const info=sending?dsDevice(d,q.peer)+' · '+q.route.worker+' · '+q.route.model:q.model;
  return [W('确认这一次执行','Approve this run'),dsTitle(q.name,dsBadge('queued'))+dsNote(info+'\n'+W('截止 ','Due ')+dsTime(q.deadline))
    +dsTitle(sending?W('即将发给接单机的文字','Text for the worker device'):W('交给模型的文字','Text for the model'))
    +dsLong(q.text)
    +dsNote(sending?W('仅限本次发送。接单机须核对职责、技能和模型，不会自动执行。','Send this request once. The worker must review its own role, skill and model before execution.'):W('仅调用一次模型，可能产生费用。模型只收到上述文字和固定的纯文本作答要求，无聊天历史或工具。','One model call may incur charges. It receives the text above and fixed instructions to reply in plain text. No chat history or tools are included.'))
    +`<details><summary>${W('核对编号','Check identifier')}</summary>${dsLong(q.approval)}</details>`,
    dsBtn(W('取消','Cancel'),'back')+dsBtn(sending?W('确认发送','Send once'):W('批准一次','Approve once'),'approved',true)];
}


function dsPolicy(d,p){
  const r=d.data.policies.find(x=>x.id===p.id),f=p.form;
  const body=dsTitle(r.name)+dsNote(dsDevice(d,r.from))+`<details><summary>${W('核对编号','IDs')}</summary>${dsLong([r.from,r.room,r.member].join('\n'))}</details>`
    +dsPick(W('接单成员','Local worker'),'workerId',f.workerId,[['',W('选择成员','Select a member')],...dsPeople(d).map(m=>[m.id,m.name])])
    +dsCheck(W('允许逐次确认并回传摘要和用量','Allow reviewed summaries and usage receipts'),'return',f.return)
    +dsCheck(W('仅本次：只接这一单，用完需重新允许','This time only: accept one job, then ask again'),'once',f.once)
    +(r.once&&r.used?dsNote(W('「仅本次」授权已用掉，再次允许后才能接下一单','The one-time grant is used. Allow again to accept another job.')):'')
    +dsNote(W('仅允许上述设备、会话和成员提交文字，每项须手动确认。变更或撤销授权后，原授权下尚未回传的内容会被拦截。','Allow text jobs only from this device, conversation and member. Approve each job manually. Changing or revoking this grant blocks pending returns.'));
  return [W('核对接单范围','Check work policy'),body,dsBtn(r.pending?W('拒绝','Deny'):W('撤销','Revoke'),'revoke')+dsBtn(W('允许申请','Allow requests'),'policy-save',true,!dsPeople(d).some(m=>m.id===f.workerId))];
}
function dsMail(d,p){
  const m=p.doc,s=m.state;
  let body=dsTitle(m.name+' → '+m.route.worker,dsBadge(s))+dsNote([dsDevice(d,m.from),m.room,m.route.model,dsTime(m.deadline)].join(' · '))+dsLong(m.text);
  if(m.authorized===false)body+=dsNote(W('当前授权已失效，无法继续调用或回传','This authorization is no longer active. Calls and returns are blocked.'));
  if(m.result)body+=dsTitle(W('本机结果','Local result'))+dsLong(m.result.text||oneLang(m.result.reason))+dsNote(dsUsage(m.result.usage));
  let foot=dsFlat(W('刷新','Refresh'),'refresh');
  if(['waiting','review','unknown'].includes(s))foot+=dsBtn(W('拒收','Decline'),'mail-decline');
  if(s==='running')foot+=dsBtn(W('停止执行','Stop'),'mail-stop');
  if(s==='waiting')foot+=dsBtn(W('预览执行','Preview run'),'mail-preview',true,!m.authorized);
  if(s==='review'&&m.route.return){
    body+=dsField(W('只回传这段摘要和用量','Return only this summary and usage'),'summary',p.form.summary,'large')+dsNote(W('原文留在本机。允许后，发起端查回执时可以取回摘要。','The original stays here. The sender can retrieve the summary after approval.'));
    foot+=dsBtn(W('允许回传摘要','Release summary'),'mail-release',true,!m.authorized);
  }
  if(m.summary)body+=dsTitle(W('允许回传的摘要','Approved summary'))+dsLong(m.summary);
  return [W('收到的委托','Incoming request'),body,foot];
}
function dsCopy(d,p){
  const f=p.form,item=d.data.templates.find(x=>x.id===p.id);
  if(p.sharing)return [W('分享前核对','Review before sharing'),dsNote(W('仅复制核对过的文字。先移除隐私、路径与业务数据。','Copy reviewed text only. Remove private data, paths and business details.'))+dsField(W('名称','Name'),'name',f.name)+dsField(W('待分享的内容','Content for sharing'),'text',f.text,'large')+dsCheck(W('已脱敏','Redacted'),'approved',f.approved),dsBtn(W('复制核对后的内容','Copy reviewed text'),'share-text',true)];
  if(item)return [item.name,dsNote(d.label)+dsLong(wfPaperText(item))+dsNote(W('仅复制方法。在目标会话重选执行人、资料和设备。','Copy the method only. Choose new workers, materials and devices here.')),
    dsFlat(W('删除','Delete'),'remove-template')+dsBtn(W('分享前核对','Check before sharing'),'share-copy')+dsBtn(item.flow?W('用作流程草案','Use as workflow draft'):W('用于本会话','Use in this conversation'),'reuse',true)];
  return [W('提炼可复用的方法','Save a reusable method'),dsNote(W('仅本机同一身份的项目可用。先移除人名、对话、路径和业务数据。不会复制附件、授权、成员配置或执行历史。','Other projects under this account on this device can reuse the method. Remove names, chats, paths and business data. Attachments, permissions, profiles and run history stay here.'))
    +dsField(W('名称','Name'),'name',f.name)+dsField(W('只保留下次执行所需的方法','Instructions for the next run'),'text',f.text,'large')
    +dsCheck(W('用作工作流程草案','Use as a workflow draft'),'flow',f.flow)
    +dsCheck(W('已检查内容，可以在其他项目使用','Reviewed for reuse in other projects'),'approved',f.approved),dsBtn(W('保存方法','Save method'),'save-template',true)];
}
function dsSkill(d,p){
  const f=p.form;
  if(p.item)return [W('独立技能已保存','Standalone skill saved'),dsTitle(p.item.name)+dsNote(W('默认停用。启用后可在技能列表、成员配置和工作流程中选择。原步骤和已固定的版本保持不变。','Off by default. Enable it for use in skills, members and workflows. Existing steps and pinned versions are unchanged.')),dsBtn(W('管理技能','Manage skills'),'skills',true)];
  return [W('另存为独立技能','Save as standalone skill'),dsNote(W('另存为本机独立的 SKILL.md，默认停用。保存前需移除任务材料、凭据和路径。','Save a separate SKILL.md on this device. Remove task data, credentials and paths first. The skill starts disabled.'))
    +dsField(W('技能名','Skill name'),'name',f.name)+dsField(W('何时使用','When to use'),'description',f.description)+dsField(W('技能正文','Instructions'),'text',f.text,'large')
    +dsCheck(W('已核对可复用内容','Reviewed the reusable content'),'approved',f.approved),dsBtn(W('保存独立技能','Save skill'),'skill-create',true)];
}

function dsDeliverable(d,p){
  const a=p.doc.branches[p.i].attempts[p.n];
  let body=dsTitle(a.name+' · V'+(p.n+1))+dsLong(a.text)+dsNote(W('仅在个人项目起草。核对原话与验收条件后提交，另行验收。','Draft in a personal project. Check the quote and criteria before submission. Acceptance is separate.'));
  if(!p.project){
    body+=dsTitle(W('选择项目','Choose project'))+
      (p.projects.length?`<div class="ds-list">${p.projects.map(q=>`<div class="ds-cell"><b class="ds-grow ds-cut">${esc(q.name)}</b>${dsBtn(W('选择事项','Choose item'),'to-project:'+q.id)}</div>`).join('')}</div>`:dsNote(W('没有符合条件的个人项目','No eligible personal projects')));
  }else{
    body+=dsTitle(p.project.name)+
      (p.items.length?`<div class="ds-list">${p.items.map(it=>`<div class="ds-cell"><div class="ds-grow"><b class="ds-cut">#${Number(it.id)} · ${esc(it.title)}</b><div class="ds-meta">${esc([it.owner,fmtYmd(it.due),it.criteria].filter(Boolean).join(' · '))}</div></div>${dsBtn(W('核对并起草','Review and draft'),'to-item:'+it.id)}</div>`).join('')}</div>`:dsNote(W('项目暂无可交付的需求。先在群聊或项目中登记。','No eligible request. Log one from chat or the project first.')));
  }
  return [W('交付到事项','Deliver to item'),body,dsFlat(W('返回','Back'),'back')];
}
async function dsDeliverTo(d,p,cmd,id){
  const n=cmd==='deliver'?Number(id):p.n;
  const a=p.doc.branches[p.i]?.attempts[n];
  if(!a?.text||a.state!=='review'||p.doc.probe)throw Error(W('结果不可用，刷新后重试','Result unavailable. Refresh.'));
  if(cmd==='deliver'){
    const {projects:data}=await resumeRead();
    if(!dsLive(d)||p!==d.page)return;
    const projects=data.projects.filter(q=>!tm?.shares?.['project:'+q.id]&&(!a.project||a.project===q.id)&&(d.k==='bc'||Number(ses.pid)===q.id));
    return dsGo(d,{type:'deliver',doc:p.doc,i:p.i,n,projects});
  }
  if(cmd==='to-project'){
    const project=p.projects.find(q=>q.id===Number(id));
    if(!project)return;
    const data=await req('/api/work/project?id='+project.id);
    if(!dsLive(d)||p!==d.page||data.project?.id!==project.id)return;
    const items=data.items.filter(it=>it.kind==='need'&&it.project_id===project.id&&it.id>0&&!it.dismissed&&it.status!=='dropped');
    return dsGo(d,{...p,project,items});
  }
  const item=p.items.find(it=>it.id===Number(id));
  if(!item)return;
  await dvOpen(item.id,p.project.id,0,{id:p.doc.id,room:d.room,k:d.k,index:p.i,op:a.op,name:a.name,n,text:a.text});
}


