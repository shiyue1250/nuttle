// Keep the original chat mounted under the workgroup. The input and history
// are scoped to the selected group and the originating project conversation.
let dsRoom=null;
const dsRoomDrafts=new Map();
const dsRoomActive=r=>r&&dsRoom===r&&dsValid(r)&&view===dsPage(r.k)&&(r.k==='bc'?btTab==='chat':ses.mode!=='term');
const dsRoomGroup=r=>r?.data?.crews.find(g=>g.id===r.id);
function dsRoomClose(focus=true){
  const r=dsRoom;
  if(!r)return;
  dsRoom=null;
  r.el.parentNode?.classList.remove('in-workgroup');
  r.el.remove();
  if(view===dsPage(r.k)&&dsValid(r))dsMount(r.k);
  if(focus&&dsValid(r)&&view===dsPage(r.k))dsInput(r.k)?.focus({preventScroll:true});
}
function dsRoomOpen(k,id){
  const ctx=dsContext(k),cache=dsCacheFor(k),g=cache?.data?.crews.find(g=>g.id===id);
  const col=$(k==='bc'?'botPane':'asMain').parentNode;
  if(!ctx||!g||view!==dsPage(k))return toast(W('工作组已变化，重新打开后再试','The group changed. Reopen it and try again.'));
  if($('dsPanel').open)dsClose();
  dsRoomClose(false);dsAtHide();btSideSet(null);
  const el=document.createElement('section');
  el.className='workgroup';
  const key=JSON.stringify([ctx.namespace,ctx.epoch,ctx.room,id]);
  const r=dsRoom={...ctx,id,el,data:cache.data,draftKey:key,seq:0,entries:[],draft:dsRoomDrafts.get(key)||{text:''}};
  el.innerHTML=`<header></header>
    <div class="group-feed" tabindex="0" aria-label="${W('组内会话','Group conversation')}"></div>
    <div class="group-issue" role="status" hidden></div>
    <footer><div class="group-choices"></div>
      <div class="group-compose"><textarea rows="1" aria-label="${W('给工作组发消息','Message this group')}"></textarea>
        <div><button type="button" class="ds-flat" onclick="dsRoomEdit()"></button>
        <button type="button" class="group-send" onclick="dsRoomSend()" disabled>${ndsIcon('up')}</button></div></div></footer>`;
  col.classList.add('in-workgroup');col.append(el);
  r.input=el.querySelector('textarea');r.feed=el.querySelector('.group-feed');
  r.input.value=r.draft.text;
  r.input.oninput=()=>dsRoomInput(r);
  r.input.onkeydown=e=>{
    if(e.key==='Enter'&&!e.isComposing&&e.keyCode!==229&&!e.shiftKey&&!e.ctrlKey&&!e.altKey&&!e.metaKey){
      e.preventDefault();dsRoomSend();
    }
  };
  dsMount(k);
  r.input.focus({preventScroll:true});
}
function dsRoomEdit(){
  if(dsRoomActive(dsRoom))dsOpen(dsRoom.k,'crew',{id:dsRoom.id});
}
function dsRoomMark(id){
  const r=dsRoom,m=r&&dsMember(r,id);
  if(!dsRoomActive(r)||!dsRoomGroup(r)?.members.includes(id))return;
  if(!m?.enabled)return toast(W('该成员已停用','This member is disabled'));
  const name='@'+m.name, s=r.input.value.trimStart();
  if(!s.includes(name+' '))r.input.value=s.replace(/@[^\s@]*$/,'')+(s&&!/\s$/.test(s)?' ':'')+name+' ';
  r.input.focus({preventScroll:true});dsRoomInput(r);
}
function dsRoomRecipients(r){
  const g=dsRoomGroup(r);
  if(!g)return {};
  // 可以点名字，也可以点职责（@研究 @复核）；同一职责有两位成员时要点名字
  const people=g.members.map(id=>dsMember(r,id)).filter(Boolean).flatMap(m=>[{id:m.id,name:m.name},...(m.role&&m.role!==m.name?[{id:m.id,name:String(m.role).trim()}]:[])]).filter(m=>m.name).sort((a,b)=>b.name.length-a.name.length);
  const source=r.input.value.trim(),ids=new Set();
  let text='',start=0,index=0;
  while((index=source.indexOf('@',index))>=0){
    const tail=source.slice(index+1);
    if(index>0&&!/[\s，。！？、:：]/u.test(source[index-1])){index++;continue;}
    const found=people.filter(m=>tail.startsWith(m.name)&&(!tail[m.name.length]||/[\s，。！？、@:：]/u.test(tail[m.name.length])));
    if(!found.length||found.some(x=>x.name===found[0].name&&x.id!==found[0].id))return {error:W('点名对象不明确，需核对组内成员','Check the names of the people you mentioned')};
    const m=found[0];
    ids.add(m.id);
    text+=source.slice(start,index);
    start=index+=1+m.name.length;
  }
  const to=g.all?[...ids]:[g.lead];
  if(to.some(id=>!dsMember(r,id)?.enabled))return {error:W('所选成员已停用，草稿已保留','A selected member is unavailable. Draft kept.')};
  return {ids:to,text:(text+source.slice(start)).trim()};
}
function dsRoomInput(r){
  if(!dsRoomActive(r))return;
  const d=r.draft,box=r.input;
  if(d.text!==box.value){d.text=box.value;d.op='';}
  if(d.text)dsRoomDrafts.set(r.draftKey,d);else dsRoomDrafts.delete(r.draftKey);
  box.style.height='auto';box.style.height=Math.min(138,box.scrollHeight)+'px';
  const btn=r.el.querySelector('.group-send');
  btn.disabled=!d.text.trim()||r.busy||!r.ready;
  const {ids}=dsRoomRecipients(r);
  ndsLabel(btn,ids?.length?W('核对委托','Review assignment'):W('记入本组','Post to group'));
}
function dsRoomNotice(r,text,retry=false){
  const host=r.el.querySelector('.group-issue');
  host.hidden=!text;host.textContent=text;
  if(retry)ndsOption(host,W('重试','Retry'),()=>{if(dsRoomActive(r))dsRefresh(r.k,true);});
}
function dsRoomHead(r,g){
  const el=r.el,lead=dsMember(r,g.lead),k=r.k;
  const action=(fn,ico,label,attr='')=>`<button type="button" class="nds-icon" ${attr} title="${esc(label)}" aria-label="${esc(label)}" onclick="${fn}">${ndsIcon(ico)}</button>`;
  const members=g.members.map(id=>dsMember(r,id)).filter(Boolean);
  const meta=g.members.length+W(' 位成员',' members')+' · '+(lead?lead.name+W(' 负责汇总',' leads'):W('需重新选择组长','Choose a lead'));
  put(el.querySelector('header'),action('dsRoomClose()','back',W('回到原会话','Return to chat'))+
    `<div class="ds-grow"><button type="button" class="group-title" onclick="dsOpen('${k}','crews')"><b class="ds-cut" translate="no">${esc(g.name)}</b><svg class="as-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg></button><small class="ds-cut">${esc(meta)}</small></div>
    <button type="button" class="ghost-pill" onclick="dsOpen('${k}','handoff',{from:dsRoom.id})">${ndsIcon('send')}${W('跨组派活','Handoff')}</button>`+
    action('dsRoomEdit()','users',W('管理工作组','Edit group'))+
    (k==='bc'?action('btTkToggle()','panel',W('任务与成员','Tasks & members'),'data-group-rail'):''));
  put(el.querySelector('.group-choices'),members.map(m=>`<button type="button" class="ghost-pill" onclick="dsRoomMark(${jsq(m.id)})" ${!m.enabled?'disabled':''}>${dsFace(m.id,21)}<span class="ds-cut" translate="no">@${esc(m.name)}</span></button>`).join(''));
  el.querySelector('.group-compose .ds-flat').textContent=g.all?W('@ 回复 · 仅被点名时','@ Replies · When mentioned'):W('@ 回复 · 仅组长','@ Replies · Lead only');
  r.input.placeholder=g.all?W('可同时点名多人，例如 ','Mention one or more members, e.g. ')+members.slice(0,2).map(m=>'@'+m.name).join(' ')+' …':W('写给组长，发送前可核对分工…','Write to the group lead. Review before assigning…');
  dsRoomInput(r);
}
function dsRoomSync(k,c){
  const r=dsRoom;
  if(!r||r.k!==k)return;
  if(!dsRoomActive(r))return dsRoomClose(false);
  if(c?.loading)return;
  if(!c?.data||c.failed){r.seq++;r.ready=false;r.snapshot=null;r.feed.replaceChildren();dsRoomNotice(r,W('未能读取工作组','Could not load your group'),true);dsRoomInput(r);return;}
  r.data=c.data;
  const g=dsRoomGroup(r);
  if(!g){dsRoomClose();toast(W('工作组已移除','Group removed'));return;}
  dsRoomHead(r,g);
  if(r.snapshot===c)return;
  r.snapshot=c;
  dsRoomRead(r);
}
async function dsRoomRead(r,older=false){
  const seq=++r.seq;
  try{
    const resp=await dsApi(r,'room.timeline',{crew:r.id,before:older?r.before:null});
    if(!dsRoomActive(r)||r.seq!==seq)return;
    if(!Array.isArray(resp?.entries))throw Error(W('暂时无法读取组内记录','Group history is unavailable'));
    const key=x=>x.job||x.id;
    if(!older&&r.entries.length>36){
      const i=r.entries.findIndex(x=>key(x)===key(resp.entries[0]||{}));
      if(i>=0){resp.entries=r.entries.slice(0,i).concat(resp.entries);resp.before=r.before;}
    }
    r.before=resp.before;
    r.entries=older?[...resp.entries,...r.entries]:resp.entries;
    dsRoomPaint(r,older);r.ready=true;
    dsRoomNotice(r,'');
  }catch(e){
    if(!dsRoomActive(r)||seq!==r.seq)return;
    r.ready=false;
    r.feed.replaceChildren();r.snapshot=null;
    dsRoomNotice(r,e.message||W('需重新读取组内记录','Reload group history'),true);
  }finally{if(dsRoomActive(r))dsRoomInput(r);}
}
function dsReceiptState(x){
  return ({offered:W('等待接单','Awaiting response'),declined:W('已拒收','Declined'),taken:W('已接单','Taken'),delivered:W('已交回','Delivered')})[x.state]||'';
}
function dsRoomPaint(r,older=false){
  const box=r.feed,last=box.scrollHeight-box.scrollTop,atEnd=last-box.clientHeight<52||!r.ready;
  const rows=r.entries.map(x=>{
    const at=`<time>${esc(dsTime(x.created))}</time>`;
    if(x.to){
      return at+`<div class="group-receipt">${ndsIcon('swap')}<div><b>${esc(x.fromName)} → ${esc(x.toName)} · ${dsReceiptState(x)}</b>
        <p>${esc(x.answer||x.text)}</p><button type="button" class="ds-flat" onclick="dsRoomTicket(${jsq(x.id)})">${W('查看交接记录','View handoff')} ${ndsIcon('next')}</button></div></div>`;
    }
    const job=x.job&&r.data.jobs.find(j=>j.id===x.job&&j.crew===r.id);
    if(x.job&&!job)return '';
    const people=job?.participants||[];
    const mentions=people.map(m=>'@'+m.name).join(' ');
    const me=`<p class="group-me">${esc((mentions?mentions+'　':'')+x.text)}</p>`;
    if(!job)return at+me;
    const open=i=>`dsOpen('${r.k}','job',{id:${jsq(x.job)},i:${i}})`;
    const replies=people.map((m,i)=>`<div class="group-turn">${dsFace(m.member,36)}
      <button type="button" class="group-turn-copy" onclick="${open(i)}"><b translate="no">${esc(m.name)}</b><small>${esc(dsDevice(r,m.peer))} · ${esc(dsWord(m.state))}</small>
      ${m.summary?`<p>${esc(m.summary)}${m.summary.length>=135?'…':''}</p>`:''}</button>
      ${dsRoomGroup(r).members.includes(m.member)?`<button type="button" class="nds-icon" aria-label="${esc(W('回复','Reply to ')+m.name)}" onclick="dsRoomMark(${jsq(m.member)})">${ndsIcon('reply')}</button>`:''}</div>`).join('');
    return at+me+replies+`<button type="button" class="ghost-pill" onclick="${open(ndsJobIndex(job))}">${ndsIcon('fork')}${W('查看委托进度','View progress')}</button>`;
  }).join('');
  const html=(r.before?`<button type="button" class="ds-flat" onclick="this.disabled=true;dsRoomRead(dsRoom,true)">${W('查看更早记录','Load earlier entries')}</button>`:'')+(rows||`<div class="group-intro">${ndsIcon('users')}<b>${esc(dsRoomGroup(r).name)}</b><span>${dsRoomGroup(r).all?W('记录想法，点名成员后可发起委托','Leave a note, or mention members to assign work'):W('写下目标，核对后交给组长','Write a goal, then confirm it for the lead')}</span></div>`);
  if(r.html!==html||box.childElementCount===0){
    r.html=html;box.innerHTML=html;
    if(older)box.scrollTop=box.scrollHeight-last;
    else if(atEnd||r.toEnd)box.scrollTop=box.scrollHeight;
  }
  r.toEnd=false;
}
async function dsRoomSend(){
  const r=dsRoom;
  if(!dsRoomActive(r)||!r.ready||r.busy||!r.input.value.trim())return;
  const g=dsRoomGroup(r),{ids,text,error}=dsRoomRecipients(r);
  if(error||!text)return dsRoomNotice(r,error||W('尚未填写提问内容','Add your question'));
  const draft=r.input.value;
  r.busy=true;dsRoomInput(r);
  try{
    dsRoomNotice(r,'');
    if(ids.length){
      await dsOpen(r.k,'brief',{crew:g.id,crewRev:g.rev,ids,text,groupDraft:{key:r.draftKey,text:draft}});
    }else{
      if(!r.draft.op)r.draft.op=wfId();
      await dsApi(r,'room.note',{id:r.draft.op,crew:g.id,crewRev:g.rev,text:draft});
      dsRoomSent({key:r.draftKey,text:draft});
      if(!dsRoomActive(r))return;
      r.toEnd=true;
      await dsRoomRead(r);
      toast(W('已记入本组，点名成员后才会收到回复','Saved to the group. Mention someone for a reply.'));
    }
  }catch(e){
    if(dsRoomActive(r))dsRoomNotice(r,e.message,true);
  }finally{
    r.busy=false;
    if(dsRoomActive(r)){dsRoomInput(r);if(!$('dsPanel').open)r.input.focus({preventScroll:true});}
  }
}
function dsRoomSent(d){
  if(!d||dsRoomDrafts.get(d.key)?.text!==d.text)return;
  dsRoomDrafts.delete(d.key);
  if(dsRoomActive(dsRoom)&&dsRoom.draftKey===d.key&&dsRoom.input.value===d.text){
    dsRoom.toEnd=true;dsRoom.input.value='';dsRoomInput(dsRoom);
  }
}
function dsRoomTicket(id){
  const r=dsRoom;
  if(!dsRoomActive(r))return;
  const entry=r.entries.find(x=>x.id===id);
  if(entry?.to)dsOpen(r.k,'handoff',{entry,from:r.id});
}
function dsRoomForm(d,p){
  const f=p.form,rec=p.entry,from=d.data.crews.find(g=>g.id===p.from);
  if(!from)return [W('工作组已移除','Group removed'),dsNote(W('需重新选择工作组','Choose a group again')),''];
  if(rec){
    const incoming=rec.to===p.from;
    // 拒收原因放最上面；补充重发保留原请求，逐轮列出上次的拒收原因和补充说明（NDS 30 refused）
    let body=dsTitle(esc(rec.fromName)+' → '+esc(rec.toName))+dsNote(dsReceiptState(rec)+W(` · 已发送 ${rec.tries||1} 次`,` · sent ${rec.tries||1}×`)+' · '+rec.leadName+' · '+dsTime(rec.updated));
    if(rec.state==='declined'&&rec.answer)body+=`<div class="dv-note w">${ndsIcon('alert')}<span><b>${W('对方退回','Declined by the receiving group')}</b><small>${esc(rec.answer)}</small></span></div>`;
    body+=dsTitle(W('交接要求','Brief'))+dsNote(rec.text);
    if(rec.summary)body+=dsTitle(W('方向摘要','Summary'))+dsNote(rec.summary);
    for(const [n,r] of (rec.rounds||[]).entries())body+=dsTitle(W(`第 ${n+2} 次补充`,`Supplement ${n+2}`))+dsNote(W('上次拒收：','Previously declined: ')+(r.declined||'—')+'\n'+r.supplement);
    if(rec.answer&&rec.state!=='declined')body+=dsTitle(W('交回草稿','Draft'))+dsNote(rec.answer);
    const other=d.data.crews.find(g=>g.id===(incoming?rec.crew:rec.to));
    let tools=other?dsFlat(incoming?W('回到发起组','Origin group'):W('查看接收组','Receiving group'),'enter-room:'+other.id):'';
    if(incoming&&['offered','taken'].includes(rec.state)){
      const pending=rec.state==='offered',lead=dsMember(d,rec.lead);
      const blocked=from.lead!==rec.lead||!lead?.enabled;
      body+=dsField(pending?W('拒收时需说明原因','Reason if declining'):W('要交回的草稿','Draft to return'),'reply',f.reply,'area');
      if(blocked)body+=dsNote(W('组长已变化或停用，需先核对成员','Lead unavailable or changed. Review members first.'));
      else if(!pending)body+=dsBtn(W('由组长起草','Ask the lead to draft'),'room-ask');
      tools=pending?dsBtn(W('拒收','Decline'),'room-reply:decline')+dsBtn(W('接单','Take'),'room-reply:take',true,blocked):dsBtn(W('交回发起组','Return draft'),'room-reply:deliver',true,blocked);
    }
    if(!incoming&&rec.state==='declined'){
      body+=dsField(W('补充说明，针对拒收原因','Supplement addressing the reason'),'reply',f.reply,'area');
      tools+=dsBtn(W('补充后重发','Resend with supplement'),'room-resend',true);
    }
    return [W('交接记录','Handoff details'),body,tools];
  }
  const choices=d.data.crews.filter(x=>x.id!==from.id);
  if(!choices.length)return [W('跨组派活','Handoff'),dsNote(W('先创建另一个工作组','Create another group first')),dsBtn(W('新建工作组','New group'),'new-crew',true)];
  const target=choices.find(x=>x.id===f.to),lead=target&&dsMember(d,target.lead);
  const body=dsPick(W('从 ','From ')+from.name+W(' 交给',' to'),'to',f.to,choices.map(g=>[g.id,g.name]))+
    dsNote((lead?.name||'—')+' · '+(lead?.enabled?W('由组长确认是否接单','The lead can accept this handoff'):W('组长不可用','Lead unavailable')))+
    dsField(W('交接要求','Brief'),'text',f.text,'area')+
    dsCheck(W('附上方向摘要','Include a summary'),'attach',f.attach)+
    (f.attach?dsField(W('确认要附上的摘要','Review the summary to include'),'summary',f.summary,'area'):'')+
    // 逐份勾选允许交给对方的成果（NDS 30 transfer）：本组已验收的委托，勾上的才附摘录，没勾的对方看不到
    (()=>{const done=d.data.jobs.filter(x=>(x.crew===from.id||x.groups?.includes(from.id))&&x.state==='accepted'&&!x.probe).slice(0,8);
      // 勾上的当场显示要附的摘录（与发送时取的同一段：已验收分工的最后交回，前 600 字）
      return done.length?dsTitle(W('允许交给对方的成果','Results the other group may see'))+done.map(x=>dsCheck(dsJobName(x,d),'share_'+x.id,f['share_'+x.id])
        +(f['share_'+x.id]?(p.excerpts?.[x.id]!=null?`<pre class="ds-excerpt" translate="no">${esc(p.excerpts[x.id]||W('（没有交回正文）','(No returned text)'))}</pre>`:(dsRoomExcerpt(d,p,x.id),dsNote(W('正在读取摘录…','Loading excerpt…')))):'')).join(''):'';})()+
    // 交接范围随勾选变化（NDS 30 transfer）
    `<div class="dv-note n">${ndsIcon('shield')}<span><b>${W('本次交接只含','This handoff only includes')}</b><small>${esc([W('交接要求','the brief'),f.attach?W('方向摘要','the summary'):'',Object.keys(f).some(k=>k.startsWith('share_')&&f[k])?W('勾选成果的摘录','excerpts of the ticked results'):''].filter(Boolean).join(W('、',', ')))}${W('；不含私聊、其他讨论、原始资料和设备权限。两组可查看同一份回执。','. No private chats, other messages, source data or device access. Both groups see the same receipt.')}</small></span></div>`;
  return [W('跨组派活','Handoff'),body,dsBtn(W('发送并查看接收组','Send and open group'),'room-send',true,!lead?.enabled)];
}
// 跨组交接里勾选的成果：取一次摘录放在页面状态里，取到后重画
async function dsRoomExcerpt(d,p,id){
  p.excerpts=p.excerpts||{};
  if(id in p.excerpts)return;
  p.excerpts[id]=null;
  try{const job=await dsApi(d,'job',{id});if(!dsLive(d)||d.page!==p)return;
    p.excerpts[id]=job.branches.filter(b=>b.state==='accepted').map(b=>b.attempts?.at(-1)?.text||'').join('\n').trim().slice(0,600);}
  catch{p.excerpts[id]='';}
  if(dsLive(d)&&d.page===p)dsDraw(d,$('dsBody').scrollTop);
}
async function dsRoomAct(d,p,cmd,a){
  const f=p.form,entry=p.entry;
  if(!dsRoomActive(dsRoom)||dsRoom.id!==p.from)throw Error(W('需重新打开工作组','Reopen the group'));
  if(cmd==='room-ask')return dsGo(d,{type:'brief',crew:p.from,ids:[entry.lead],text:entry.text,steps:[entry.text],sourceSummary:entry.summary});
  let result;
  if(cmd==='room-send'){
    const to=d.data.crews.find(g=>g.id===f.to),from=d.data.crews.find(g=>g.id===p.from);
    if(f.attach&&!f.summary.trim())throw Error(W('尚未填写方向摘要','Add the summary'));
    const picked=Object.keys(f).filter(k=>k.startsWith('share_')&&f[k]).map(k=>k.slice(6));
    if(picked.length>3)throw Error(W('最多附 3 份成果','Attach up to 3 results'));
    let shared='';
    for(const id of picked){
      const job=await dsApi(d,'job',{id});if(!dsLive(d))return;
      const text=job.branches.filter(b=>b.state==='accepted').map(b=>b.attempts?.at(-1)?.text||'').join('\n').trim();
      shared+=`\n【${dsJobName(job,d)}】\n${text.slice(0,600)}`;
    }
    const summary=((f.attach?f.summary:'')+shared).trim();
    if(summary.length>2400)throw Error(W('摘要与成果摘录合计超过 2400 字，减少勾选或缩短摘要','Summary and excerpts exceed 2400 characters'));
    result=await dsApi(d,'room.handoff',{id:f.id,crew:p.from,crewRev:from.rev,to:to.id,toRev:to.rev,text:f.text,summary});
  }else if(cmd==='room-resend'){
    result=await dsApi(d,'room.resend',{id:entry.id,crew:p.from,rev:entry.rev,text:f.reply});
  }else{
    result=await dsApi(d,'room.answer',{id:entry.id,crew:p.from,rev:entry.rev,decision:a,text:a==='take'?'':f.reply});
  }
  if(!dsLive(d))return;
  const target=a==='deliver'||a==='decline'||cmd==='room-resend'?result.crew:result.to;
  if(!dsRoomActive(dsRoom))return dsClose();
  dsRoomOpen(d.k,target);
  toast(dsReceiptState(result));
}
function dsQuickAsk(k,id){
  if(dsRoomActive(dsRoom)&&dsRoom.k===k)return dsRoomMark(id);
  const m=dsRoster(k).find(x=>x.id===id);
  if(!dsInput(k)||!m)return dsOpen(k,'brief',{ids:[id]});
  dsAtShow(k,true);
  const n=dsAt?.choices.findIndex(c=>c.id===id);
  if(n>=0)dsAtPick(n);
}
function dsMount(k){
  const c=dsCacheFor(k),feed=$(k+'Feed'),rail=k==='bc'&&btTkOn()?$('btTk'):null;
  if(view!==dsPage(k))return;
  if(rail&&!rail.hidden)ndsJobTask(k,rail,c?.data);
  dsRoomSync(k,c);
  if(!c?.data){feed?.querySelector('.ds-cards')?.remove();rail?.querySelector('.ds-mini')?.remove();if(!c?.failed)return}
  if((k==='bc'&&btCur)||(k==='as'&&ses.mode==='term'))rail?.querySelector('.ds-mini')?.remove();
  if(rail&&!rail.hidden&&!((k==='bc'&&btCur)||(k==='as'&&ses.mode==='term'))){
    let el=rail.querySelector('.ds-mini');
    if(!el){el=document.createElement('section');el.className='ds-mini';(rail.querySelector('.tr-body')||rail).append(el)}
    const html=c.failed?`<button type="button" class="ds-flat" onclick="dsOpen('${k}')">${W('重试读取协作记录','Retry loading collaboration')}</button>`:c.data?dsMini(k,c):'';
    if(el._ds!==html){el.innerHTML=html;el._ds=html}
  }
  if(feed&&c?.data){
    let cards=feed.querySelector('.ds-cards');
    const html=dsCards(k,c.data);
    if(!html&&!cards)return;
    const bottom=feed.scrollHeight-feed.scrollTop-feed.clientHeight<40;
    if(!cards){cards=document.createElement('div');cards.className='ds-cards';feed.append(cards)}
    if(cards._ds!==html){cards.innerHTML=html;cards._ds=html;if(bottom)feed.scrollTop=feed.scrollHeight}
  }
}
function dsNextBranch(job){
  const rows=job.branches;
  for(const state of ['decision','offered','unconfirmed','unknown','review','returned','stale']){
    const i=rows.findIndex(x=>x.state===state);
    if(i>=0)return i;
  }
  const ready=rows.findIndex(x=>x.state==='queued'&&x.needs.every(n=>rows[n]?.state==='accepted'));
  return ready>=0?ready:Math.max(0,rows.findIndex(x=>!['accepted','stopped','declined'].includes(x.state)));
}
// 打开一项委托：个人助理的回 Bot，项目会话的回原会话；会话已不可见就停在提示，不换到别的会话。不带 j = 看待接的单
async function dsJobGo(j){
  const gen=teamPageGeneration;
  try{
    if(!j||!j.room||j.room==='personal'){tab('bot');btTabSet('chat');return dsOpen('bc',j?'job':'devices',j?{id:j.id,next:true}:{});}
    const data=await resumeRead(j.room.split(':')[2]);if(gen!==teamPageGeneration)return;
    const r=data.rows.find(x=>dsSameRoom(x,j));
    if(!r)return toast(W('发起这项委托的会话已不可访问','The conversation that started this job is unavailable'));
    agSet(data.ag);pj=data.projects;asOpen(r.pid,r.sid);
    if(dsLocation('as')===j.room)return dsOpen('as','job',{id:j.id,next:true});
  }catch(e){toast(e.message)}
}
// 成品 → 原委托
async function pcJobGo(piece){
  const scope=teamPageScope,gen=teamPageGeneration;if(!scope)return;
  try{
    const j=await postJ('/api/bot/desk',{action:'job.by_piece',piece,namespace:scope.namespace,epoch:scope.epoch});
    if(gen===teamPageGeneration)return dsJobGo(j);
  }catch(e){toast(rawErr(e).includes('404')||/missing|不存在|Not found/i.test(rawErr(e))?W('未找到交付该成品的委托','No job delivered this piece'):e.message)}
}


function dsSafeTip(message){
  const s=String(message||'');
  if(/quota|余额|额度|429|limit exceeded/i.test(s))return W('额度或频率受限。先核对服务商额度与账单。','Check provider quota, rate limits and billing.');
  if(/401|credential|api.?key|token|密钥|凭据|未登录/i.test(s))return W('前往模型设置核对凭据。切勿在会话中发送密钥。','Check credentials in model settings. Keep keys out of chat.');
  if(/tool|permission|审批|权限|授权|工具/i.test(s))return W('核对工具权限或待处理的批准。只授权本次需要的操作。','Review pending approvals and tool permissions. Allow only what is needed.');
  if(/timeout|offline|disconnect|中断|断开|超时|连接/i.test(s))return W('连接中断。先核对已有结果，未收到回执的操作可能已执行。','Connection interrupted. Check for results first. A missing response does not prove the action was skipped.');
  return W('核对结果和执行记录后再决定是否重试','Check saved results and execution history before retrying');
}
