function dsSearch(d,p){
  return [W('查找本次会话','Search conversation'),dsField(W('消息或委托','Messages or jobs'),'query',p.form.query,'search')+'<div id="dsMatches" class="ds-list"></div>',''];
}


function dsFilter(query){
  const needle=query.toLocaleLowerCase().trim();
  $('dsBody').querySelectorAll('[data-ds-list]>.ds-cell').forEach(el=>el.hidden=!el.textContent.toLocaleLowerCase().includes(needle));
}
// 搜整个会话（同「图片与文件」用的那一份记录），新的在前；委托卡片只有对话区里有，从那里找
async function dsFind(d,p){
  const say=()=>p.form.query.trim().toLocaleLowerCase(),term=say(),box=$('dsMatches'),c=cfOf(d.k);
  if(term&&!c.all){put(box,tmLoadingState());c.err='';await cfLoad(c);}
  if(!dsLive(d)||d.page!==p||!box.isConnected||term!==say())return;
  if(term&&!cfFresh(c))return put(box,dsNote(c.err||W('读取失败','Could not load')));
  const has=t=>t.toLocaleLowerCase().includes(term),jobs=!term?[]:[...$(d.k+'Feed')?.querySelectorAll('.ds-job')||[]].map(el=>({el,txt:el.textContent.trim()}));
  const rows=!term?[]:c.all.map(e=>({id:e.id,at:e.at,txt:(cfRow(c,e)?.text||'').replace(/!?\[([^\]\n]*)\]\([^)\n]*\)/g,'$1').replace(/^\s*(?:[-*+]|#+|>)\s+/gm,'').replace(/[*`#>|]+|\s+/g,' ').trim()})).reverse();
  p.matches=[...jobs,...rows].filter(x=>has(x.txt));
  put(box,p.matches.map((x,n)=>{
    const at=x.txt.toLocaleLowerCase().indexOf(term);
    return dsItem(x.txt.slice(Math.max(0,at-25),at+70),x.el?W('委托','Job'):fuRel(x.at,true),'match:'+n);
  }).join('')||(term?dsNote(W('没有匹配的内容','No results')):''));
}
function dsChanged(e){
  const el=e.target,d=ds,k=el.dataset.df;
  if(!k||!dsLive(d))return;
  const p=d.page,f=p.form;
  if((p.type==='copy'||p.type==='skill')&&k!=='approved'){
    f.approved=false;
    const ok=$('dsBody').querySelector('[data-df=approved]');if(ok)ok.checked=false;
  }
  const v=el.type==='checkbox'?el.checked:el.type==='number'?(el.value===''?null:Number(el.value)):el.value;
  if(k==='filter'){p.filter=v;return dsFilter(v)}
  if(k==='query'){f.query=v;return dsFind(d,p)}
  const [a,b,c,h]=k.split('.');
  let redraw=false;
  if(a==='include'){
    if(v)p.selected.add(b);else p.selected.delete(b);
    if(!p.selected.has(f.lead))f.lead=[...p.selected][0]||'';
    redraw=true;
  }else if(a==='branches'||a==='need'){
    const branch=a==='branches'?f.branches[Number(b)]:f;
    if(a==='need'||c==='need'){
      const n=Number(a==='need'?b:h);
      branch.needs=v?[...new Set([...branch.needs,n])]:branch.needs.filter(x=>x!==n);
    }else{
      if(c==='peer')redraw=true;
      if(c==='member'){
        const previous=dsMember(d,branch.member);
        if(!branch.work||branch.work===previous?.role)branch.work=dsMember(d,v)?.role||'';
        redraw=true;
      }
      branch[c]=v;
    }
  }else{
    f[a]=v;
    if(a==='crew'&&p.type==='brief'){
      const g=d.data.crews.find(x=>x.id===v);
      if(g)f.crewRev=g.rev;else delete f.crewRev;
      if(g){
        const ids=g.all?g.members:[g.lead];
        f.branches=ids.map(id=>f.branches.find(x=>x.member===id)||dsBranch(d,id));f.branches.forEach(x=>x.needs=[]);
        f.independent=f.branches.length>1;
      }
      redraw=true;
    }
    if(a==='source'){p.route=null;redraw=true}
    if(p.type==='handoff'&&(['to','attach'].includes(a)||a.startsWith('share_')))redraw=true;
    if(a==='toCrew'){f.member='';redraw=true}
    if(a==='workerId'||a==='member'||a==='peer')redraw=true;
  }
  if(redraw){const top=$('dsBody').scrollTop;dsDraw(d,top);$('dsBody').querySelector('[data-df="'+CSS.escape(k)+'"]')?.focus({preventScroll:true})}
}
function dsSchedule(d,p){
  if(p.type==='job'&&!p.doc.branches.some(x=>dsLocalBusy(x.state))||p.type==='mail'&&!dsLocalBusy(p.doc.state)||!['job','mail'].includes(p.type))return;
  dsPoll=setTimeout(async()=>{
    if(!dsLive(d)||p!==d.page)return;
    if(d.lock||document.hidden)return dsSchedule(d,p);
    try{
      const fresh=await dsApi(d,p.type==='job'?'job':'peer.view',{id:p.id});
      if(!dsLive(d)||p!==d.page)return;
      if(d.lock||fresh.rev===p.doc.rev)return dsSchedule(d,p);
      p.doc=fresh;
      dsDraw(d,$('dsBody').scrollTop);await dsReload(d);
    }catch(err){dsFail(d,err)}
  },1450);
}
function dsToDetail(d,type,doc,i=0){
  if(!dsLive(d))return;
  const from=d.history.findLastIndex(p=>p.type===type&&p.id===doc.id);
  if(from>=0)d.history.length=from;
  dsGo(d,{type,id:doc.id,doc,i},true);
}
async function dsJobChange(d,p,action,options={}){
  const doc=await dsApi(d,action,{...options,...dsBase(p)});
  if(!dsLive(d))return;
  dsToDetail(d,'job',doc,p.i);await dsReload(d);
}
async function dsPrepare(d,p,verb,extra={}){
  const body={...dsBase(p),verb,...extra,...(p.route?{route:p.route.route,channel:p.route.channel}:{})};
  const preview=await dsApi(d,'preview',body);if(!dsLive(d))return;
  if(preview.peer&&!preview.route)throw Error(W('先核对接单设备','Check the worker device first'));
  dsGo(d,{type:'preview',doc:p.doc,i:p.i,preview,body:{...body,op:wfId(),approval:preview.approval,approved:true}});
}
async function dsConfirm(d,p){
  const f=p.form,c=p.cmd,x=p.doc.branches[p.i];
  if(c==='follow')return dsPrepare(d,p,'follow',{question:f.question});
  if(['review','consult'].includes(c)){
    if(f.source==='')throw Error(W('选择答复成员','Select a respondent'));
    const target=Number(f.source);
    if(p.doc.branches[target]?.peer){
      if(!p.route?.route||p.route.index!==target)throw Error(W('先核对答复成员的接单权限','Check the respondent’s device first'));
    }
    return dsPrepare(d,{...p,i:target},c,{source:p.i,question:f.question});
  }
  if(c==='offer'&&!f.member)throw Error(W('选择接手成员','Select the receiving member'));
  return dsJobChange(d,p,c,{...f,op:x.latest});
}
async function dsAction(d,action){
  const [cmd,a,b]=action.split(':'),p=d.page,f=p.form,k=d.k,j=p.doc,x=j?.branches?.[p.i];
  if(cmd==='reload')return dsOpen(k,p.type,p);
  if(cmd==='enter-room')return dsRoomOpen(k,a);
  if(p.type==='handoff'&&cmd.startsWith('room-'))return dsRoomAct(d,p,cmd,a);
  if(cmd==='back')return dsBack(d);
  if(p.type==='digest')return dsDigestCmd(d,p,cmd,a);
  if(p.type==='recover')return dsTaskCmd(d,p,cmd);
  if(cmd==='refresh'){
    await dsReload(d);if(!dsLive(d))return;
    if(p.type==='job'||p.type==='mail')return dsDetail(d,p.type,p.id,p.i,true);
    return dsDraw(d);
  }
  if(cmd==='nav')return dsGo(d,{type:a},['members','crews','history','devices','templates'].includes(p.type));
  if(cmd==='adjust'){f.adjust=!f.adjust;return dsDraw(d);}
  if(cmd==='flow')return wfOpen(k);
  if(['member','crew','policy'].includes(cmd))return dsGo(d,{type:cmd,id:a});
  if(cmd==='new-member'||cmd==='new-crew')return dsGo(d,{type:cmd.slice(4)});
  if(cmd==='template')return dsGo(d,{type:'copy',id:a});
  if(cmd==='new-template')return dsGo(d,{type:'copy'});
  if(cmd==='new-job')return dsGo(d,{type:'brief'});
  if(cmd==='job'||cmd==='mail')return dsDetail(d,cmd,a,Number(b||0));
  if(cmd==='match'){
    const x=p.matches[Number(a)],el=x?.el;
    dsClose();if(x?.id)return chatJump(k,x.id,'',f.query.trim().toLocaleLowerCase());el?.scrollIntoView({block:'center'});if(el?.isConnected){el.tabIndex=-1;el.focus({preventScroll:true})}return;
  }
  if(cmd==='device-open'){dsClose();return cyManage()}
  if(cmd==='online'){const live=await req('/api/devices/access');if(dsLive(d)){d.online=live?.devices||[];dsDraw(d)}return}
  if(cmd==='skills'){dsClose();return skOpen()}
  if(cmd==='model'){dsClose();return llmOpen()}
  if(cmd==='save-member'){
    if(!f.name.trim()||!f.role.trim()||!d.data.models.some(m=>m.key===f.model))throw Error(W('填写名称、职责和模型','Enter a name, role and model'));
    if(f.skill&&!d.data.skills.some(x=>x.id===f.skill))throw Error(W('重新选择技能','Choose the skill again'));
    const m=await dsApi(d,'member.save',f);wfShelfRemember(d,p,m);await dsReload(d);
    return dsGo(d,{type:'brief',probe:true,ids:[m.id]},true);
  }
  if(cmd==='probe'||cmd==='ask')return dsGo(d,{type:'brief',probe:cmd==='probe',ids:[a]});
  if(cmd==='ask-crew')return dsGo(d,{type:'brief',crew:a});
  if(cmd==='enable'||cmd==='disable'){
    const m=p.type==='job'?dsMember(d,x.member):f;
    await dsApi(d,'member.enable',{id:m.id,rev:m.rev,enabled:cmd==='enable',probe:a});
    await dsReload(d);return dsGo(d,{type:'member',id:m.id},true);
  }
  if(cmd==='save-crew'){
    await dsApi(d,'crew.save',{...f,members:[...p.selected]});await dsReload(d);
    return dsGo(d,{type:'crews'},true);
  }
  if(cmd==='remove-crew'||cmd==='remove-template'){
    const crew=cmd==='remove-crew',item=crew?f:d.data.templates.find(x=>x.id===p.id);
    if(!p.confirmed){p.confirmed=true;$('dsAlert').textContent=W('再次点击删除，已有委托会保留','Click again to delete. Existing jobs will remain.');return}
    await dsApi(d,crew?'crew.delete':'template.delete',{id:item.id,rev:item.rev});
    if(!crew&&dsValid(d)&&wf&&wfLive(wf)&&wf.k===k&&wf.shelf){
      wf.shelf.items=wf.shelf.items.filter(t=>t.template!==item.id);wfShelfRefresh(wf);
    }
    await dsReload(d);
    return dsGo(d,{type:crew?'crews':'templates'},true);
  }
  if(cmd==='remove-branch'){
    f.branches.splice(Number(a),1);
    for(const v of f.branches)v.needs=v.needs.filter(n=>n!==Number(a)).map(n=>n>Number(a)?n-1:n);
    if(f.branches.length<2)f.independent=false;
    return dsDraw(d,$('dsBody').scrollTop);
  }
  if(cmd==='preset'){
    const persons=dsPeople(d);
    if(a==='crew'){
      const g=d.data.crews.find(g=>g.members.filter(id=>dsMember(d,id)?.enabled).length>1);
      if(!g)throw Error(W('先建一个至少两位成员的工作组','Create a group with at least two members first'));
      const ids=g.members.filter(id=>dsMember(d,id)?.enabled);
      f.crew=g.id;f.crewRev=g.rev;f.preset='crew';
      // 研究 → 写作 → 独立复核：复核由第三位（不足三位时回到第一位以外的人）来做
      const roles=[[W('整理需求与资料','Research the brief'),W('需求提纲','Outline')],[W('撰写','Write'),W('初稿','Draft')],[W('独立复核','Independent review'),W('复核意见','Review notes')]];
      f.branches=roles.map(([work,output],i)=>({...dsBranch(d,ids[i===2?(ids.length>2?2:0):i%ids.length],work),output,needs:i?[i-1]:[]}));
      if(f.branches[2].member===f.branches[1].member)f.branches[2].member=ids.find(id=>id!==f.branches[1].member);
      f.independent=false;
    }else{
      const m=persons[0];
      if(!m)throw Error(W('没有启用的成员','No enabled member'));
      f.crew='';delete f.crewRev;f.preset='solo';f.independent=false;
      f.branches=[{...dsBranch(d,m.id,W('整理材料，完成后交还给我','Gather the material and hand it back')),output:W('材料清单与要点','Material list and key points')}];
    }
    return dsDraw(d,$('dsBody').scrollTop);
  }
  if(cmd==='add-branch'){
    const g=d.data.crews.find(x=>x.id===f.crew);
    const people=dsPeople(d).filter(m=>!g||g.members.includes(m.id));
    const m=people.find(m=>!f.branches.some(x=>x.member===m.id))||people[0];
    if(!m)throw Error(W('没有启用的成员','No enabled member'));
    f.branches.push(dsBranch(d,m.id));
    dsDraw(d,$('dsBody').scrollTop);$('dsBody').querySelectorAll('.ds-box:last-of-type')[0]?.scrollIntoView({block:'center'});return;
  }
  if(cmd==='create-job'){
    const doc=await dsApi(d,'job.create',f);
    if(!dsLive(d))return;
    dsRoomSent(p.groupDraft);
    if(p.draft!=null&&dsInput(k)?.value===p.draft&&CHAT[k].dk()===d.key){
      dsInput(k).value='';chatInput(k,dsInput(k));
    }
    dsToDetail(d,'job',doc);await dsReload(d);
    if(dsLive(d))$(k+'Feed')?.querySelector('.ds-cards')?.scrollIntoView({block:'nearest'});
    return;
  }

  if(cmd==='branch')return dsGo(d,{type:'job',id:j.id,i:Number(a),doc:j},true);
  if(cmd==='local-here')return dsGo(d,{type:'act',cmd:'retarget',i:p.i,doc:j,route:p.route,preset:{peer:'',shareMaterial:false}});
  if(cmd==='activity'){const el=$('dsEvents');el.open=true;el.scrollIntoView({block:'nearest'});return}
  if(cmd==='act')return dsGo(d,{type:'act',cmd:a,i:p.i,doc:j,route:p.route});
  if(cmd==='confirm-act')return dsConfirm(d,p);
  if(cmd==='take'||cmd==='resume'||cmd==='pause')return dsJobChange(d,p,cmd);
  if(cmd==='probe-device'||cmd==='respondent'){
    const index=cmd==='respondent'?Number(f.source):p.i;
    const route=await dsApi(d,'peer.probe',{...dsBase(p),index,approved:true});
    if(dsLive(d)){p.route={...route,index};dsDraw(d,$('dsBody').scrollTop)}
    return;
  }
  if(cmd==='preview')return dsPrepare(d,p,a);
  if(cmd==='approved'){
    let doc;
    try{doc=await dsApi(d,p.incoming?'peer.run':p.preview.peer?'peer.send':'run',p.body);}
    catch(e){
      // 并行、用量或设备暂时不可用：请求留在队里，恢复后重新核对批准（NDS 29 busy / budget）
      if(!p.incoming&&/Parallel limit|token threshold|Device unreachable|等待其他分支|用量阈值|暂时不可达/i.test(rawErr(e))){
        const left=await dsApi(d,'wait',{...dsBase({doc:p.doc,i:p.i}),note:rawErr(e)}).catch(()=>null);
        if(left&&dsLive(d)){dsToDetail(d,'job',left,p.i);await dsReload(d);return toast(W('已排在队里，恢复后重新核对本步','Kept in the queue. Review this step again once it can run.'));}
      }
      throw e;
    }
    const current=p.incoming?await dsApi(d,'peer.view',{id:doc.id}):doc;
    dsToDetail(d,p.incoming?'mail':'job',current,p.i);
    return dsReload(d);
  }
  if(cmd==='remote-check'||cmd==='remote-stop'){
    return dsJobChange(d,p,cmd==='remote-stop'?'peer.stop':'peer.check',{op:x.attempts.at(-1).op});
  }
  if(cmd==='policy-save'||cmd==='revoke'){
    await dsApi(d,cmd==='revoke'?'peer.revoke':'peer.policy',{...f,approved:true});await dsReload(d);
    return dsGo(d,{type:'devices'},true);
  }
  if(cmd==='mail-preview'){
    const body={id:j.id,rev:j.rev},preview=await dsApi(d,'peer.preview',body);
    return dsGo(d,{type:'preview',incoming:true,preview,body:{...body,approved:true,approval:preview.approval}});
  }
  if(['mail-stop','mail-decline','mail-release'].includes(cmd)){
    const doc=await dsApi(d,cmd==='mail-stop'?'peer.stopLocal':cmd==='mail-decline'?'peer.decline':'peer.release',{id:j.id,rev:j.rev,summary:f.summary,approved:true});
    const current=await dsApi(d,'peer.view',{id:doc.id});
    dsToDetail(d,'mail',current);return dsReload(d);
  }
  if(cmd==='deliver'||cmd==='to-project'||cmd==='to-item')return dsDeliverTo(d,p,cmd,a);
  if(cmd==='save'||cmd==='link'||cmd==='compare'){
    const attempt=j.branches[p.i].attempts[Number(a)];
    const [review,draft]=cmd==='link'?await Promise.all([resumeRead(),dsApi(d,'output.preview',{...dsBase(p),op:attempt.op,piece:attempt.piece})]):[];
    if(!dsLive(d))return;
    return dsGo(d,{type:'save',doc:j,i:p.i,n:Number(a),compare:cmd==='compare',link:cmd==='link',projects:review?.projects.projects||[],draft});
  }
  if(cmd==='save-output'){
    const target=p.projects?.find(q=>Number(q.id)===Number(f.project));
    if(p.link&&!target)throw Error(W('选择项目','Select a project'));
    return dsJobChange(d,p,p.link?'output.link':'output.save',{...f,project:Number(f.project),approved:true,approval:p.draft?.approval,projectName:target?.name});
  }
  if(cmd==='piece'){dsClose();return pcOpen(Number(a))}
  if(cmd==='extract-job'){
    const text=j.branches.map((v,n)=>(n+1)+'. '+W('分工','Assignment')+' '+(n+1)+'\n'+W('补充本次要求','Add instructions here.')+
      (v.needs.length?'\n'+W('等验收后使用步骤 ','Use accepted step ')+v.needs.map(m=>m+1).join(', '):'')).join('\n\n');
    return dsGo(d,{type:'copy',name:W('协作方法','Collaboration method'),text});
  }
  if(cmd==='reuse'){
    const item=d.data.templates.find(x=>x.id===p.id);
    if(item.flow){dsClose();return wfOpen(k,{name:item.name,text:wfPaperText(item)})}
    return dsGo(d,{type:'brief',text:item.text,title:item.name});
  }
  if(cmd==='share-copy'){
    const item=d.data.templates.find(x=>x.id===p.id);
    return dsGo(d,{type:'copy',sharing:true,name:item.name,text:wfPaperText(item)});
  }
  if(cmd==='share-text'){
    if(!f.approved||!f.name.trim()||!f.text.trim()||wfPaperRisk(f.text)||wfPaperRisk(f.name))throw Error(W('先脱敏并核对内容','Redact and review the content first'));
    await navigator.clipboard.writeText(f.name+'\n\n'+f.text);
    if(dsLive(d))$('dsAlert').textContent=W('已复制核对过的文本，尚未发送','Reviewed text copied. Nothing sent.');
    return;
  }
  if(cmd==='save-template'||cmd==='skill-create'){
    if(!f.approved)throw Error(W('先核对内容并勾选确认','Review the content and check the box first'));
    if(wfSecret(f.text)||wfSecret(f.name)||wfSecret(f.description||''))throw Error(W('疑似包含凭据，移除后重试','Remove possible credentials first'));
    if(cmd==='skill-create'){
      const item=await dsApi(d,'skill.create',f);wfShelfRemember(d,p,item);if(!dsLive(d))return;
      sk=null;p.item=item;dsDraw(d);return;
    }
    await dsApi(d,'template.save',f);await dsReload(d);return dsGo(d,{type:'templates'},true);
  }
}
$('dsBody').addEventListener('input',dsChanged);
$('dsPanel').addEventListener('cancel',e=>{e.preventDefault();const d=ds;if(d&&!d.lock&&d.history.length)Promise.resolve(dsBack(d)).catch(err=>dsFail(d,err));else dsClose()});
$('dsPanel').addEventListener('click',async e=>{
  const target=e.target.closest('[data-ds]'),d=ds;
  if(!target||!d||target.disabled)return;
  const action=target.dataset.ds;
  if(action==='close')return dsClose();
  if(d.lock||!dsLive(d))return;
  d.lock=true;target.disabled=true;$('dsAlert').textContent='';$('dsPanel').setAttribute('aria-busy','true');
  try{await dsAction(d,action)}
  catch(err){dsFail(d,err)}
  finally{d.lock=false;target.disabled=false;if(d===ds)$('dsPanel').removeAttribute('aria-busy')}
});


function dsRoster(k){
  const data=dsCacheFor(k)?.data;
  return data?[...data.members.filter(m=>m.enabled).map(m=>({...m,kind:'member'})),...data.crews.map(g=>({...g,kind:'crew'}))]:[];
}
function dsAtHide(){
  if(!dsAt)return;
  const k=dsAt.k,t=dsInput(k),el=$(k+'DsAt');dsAt=null;
  if(el){el.hidden=true;el.replaceChildren()}
  t?.removeAttribute('aria-activedescendant');t?.removeAttribute('aria-controls');t?.removeAttribute('aria-expanded');
}
function dsAtShow(k,manual=false){
  const t=dsInput(k),el=$(k+'DsAt');
  if(!t||!el)return;
  const before=t.value.slice(0,t.selectionStart),match=before.match(/(?:^|\s)@([^\s@]*)$/u);
  if(!manual&&!match)return dsAtHide();
  if(!dsContext(k))return manual&&toast(W('先选择会话','Choose a conversation first'));
  dsAtHide();
  const q=(match?.[1]||'').toLocaleLowerCase();
  const rows=dsRoster(k).filter(m=>[m.name,m.role,m.skillName].some(s=>s?.toLocaleLowerCase().includes(q)));
  if(!manual&&q&&!rows.length)return;
  const choices=[...rows,{kind:'directory',name:W('管理成员与工作组','Manage collaborators')}];
  dsAt={k,choices,index:0,from:match?before.lastIndexOf('@'):0,end:match?before.length:0,key:CHAT[k].dk(),text:t.value};
  el.hidden=false;t.setAttribute('aria-controls',el.id);t.setAttribute('aria-expanded','true');
  el.innerHTML=choices.map((m,i)=>`<button type="button" class="ds-cell" id="${k}DsAt${i}" role="option" tabindex="-1" onmousedown="event.preventDefault()" onclick="dsAtPick(${i})">${m.id?dsFace(m.lead||m.id,30):'＋'}<span class="ds-grow"><b class="ds-cut">${esc(m.name)}</b><span class="ds-meta">${esc(m.kind==='crew'?W('工作组','Group'):m.role||'')}</span></span></button>`).join('');
  dsAtSelect(0);if(manual)t.focus({preventScroll:true});
}
function dsAtSelect(i){
  const {k,choices}=dsAt;dsAt.index=(i+choices.length)%choices.length;
  const el=$(k+'DsAt');
  [...el.children].forEach((b,n)=>b.setAttribute('aria-selected',String(n===dsAt.index)));
  const selected=el.children[dsAt.index];dsInput(k).setAttribute('aria-activedescendant',selected.id);selected.scrollIntoView({block:'nearest'});
}
function dsAtPick(i){
  if(!dsAt)return;
  const {k,choices,key,text,from,end}=dsAt,m=choices[i],t=dsInput(k);
  dsAtHide();
  if(!m||!t||key!==CHAT[k].dk()||text!==t.value)return;
  if(m.kind==='directory')return dsOpen(k);
  const lead=text.slice(0,from),tail=text.slice(end);
  const token='@'+m.name+' ';
  const prefix=lead.trim()&&!/^(\s*@[^\s]+\s+)*$/u.test(lead);
  const value=prefix?token+lead+tail:lead+token+tail;
  t.value=value;
  t.focus();const pos=prefix?value.length:from+token.length;t.setSelectionRange(pos,pos);
  chatInput(k,t);dsAtHide();
}
function dsAtKey(k,e){
  if(dsAt?.k!==k)return false;
  if(!$(k+'DsAt')||$(k+'DsAt').hidden){dsAtHide();return false}
  if(e.key==='Escape'){e.preventDefault();e.stopPropagation();dsAtHide();return true}
  if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();dsAtSelect(dsAt.index+(e.key==='ArrowDown'?1:-1));return true}
  if(e.key==='Enter'||e.key==='Tab'&&!e.shiftKey){e.preventDefault();dsAtPick(dsAt.index);return true}
  return false;
}
function dsAddress(k,draft){
  const contacts=dsRoster(k).sort((a,b)=>b.name.length-a.name.length),ids=[];
  let text=draft.trim(),crew='';
  while(text.startsWith('@')){
    const matches=contacts.filter(m=>text.startsWith('@'+m.name)&&(!text[m.name.length+1]||/\s/u.test(text[m.name.length+1])));
    if(!matches.length)break;
    const m=matches[0];
    if(matches[1]?.name===m.name)return {ambiguous:true};
    if(m.kind==='crew'){
      crew=crew||m.id;ids.push(...(m.all?m.members:[m.lead]));
    }else ids.push(m.id);
    text=text.slice(m.name.length+1).trimStart();
  }
  if(ids.length)return {ids:[...new Set(ids)],crew:contacts.find(g=>g.id===crew&&ids.every(id=>g.members.includes(id)))?.id||'',text,draft};
}
async function dsIntercept(k,draft){
  if(!draft?.trimStart().startsWith('@')||!dsContext(k))return false;
  const ctx=dsContext(k);
  try{
    const known=dsAddress(k,draft);
    const data=await dsApi(ctx,'load');
    if(!dsValid(ctx)||dsInput(k)?.value!==draft||view!==dsPage(k))return true;
    dsInstall(ctx,data);
    const where=dsAddress(k,draft);
    const prefix=draft.trimStart();
    const inactive=data.members.filter(m=>!m.enabled).some(m=>[prefix,where?.text].some(s=>s&&(s==='@'+m.name||s.startsWith('@'+m.name+' ')||s.startsWith('@'+m.name+'\n'))));
    if(inactive||known&&(!where||JSON.stringify(known.ids)!==JSON.stringify(where.ids))){
      toast(W('成员已停用或名单已更新，需重新点名','Member disabled or roster changed. Choose again.'));
      return true;
    }
    if(!where)return false;
    if(where.ids?.some(id=>!data.members.some(m=>m.enabled&&m.id===id))){
      toast(W('工作组中有成员不可用，需调整分工','A group member is unavailable. Review the assignment first.'));
      return true;
    }
    if(where.ambiguous){toast(W('成员与组同名，需从目录选择','Member and group share a name. Choose in the directory.'));return true}
    const attached=k==='bc'?bcAtt.length:ses.imgs.length;
    if(attached||localStorage[CHAT[k].dk()+':skill']){
      toast(W('先移除附件或已选技能。委托仅使用核对后的文字。','Remove attachments or a selected skill first. Only reviewed text can be assigned.'));return true;
    }
    await dsOpen(k,'brief',where);return true;
  }catch(e){toast(e.message);return true}
}
document.addEventListener('pointerdown',e=>{if(dsAt&&!e.target.closest('.ds-chooser,.ds-mention'))dsAtHide()},true);
