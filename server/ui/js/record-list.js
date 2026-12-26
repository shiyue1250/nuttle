// The side reader owns a page-local cursor. Opening the full source still uses
// the thread viewer, including its platform-specific target and return anchor.
let ndsReader=null;
const ndsTwoCols=matchMedia('(min-width: 980px) and (min-height: 535px)');
function ndsClearRecords() {
  if(!$('ndsRecords'))return;
  ndsReleaseRecord(ndsReader);
  ndsReader=null;
  $('ndsRecords').classList.remove('split','reading','direct');
  $('ndsDetail').hidden=true;
  $('ndsDetail').replaceChildren();
}
// Collection polling replaces the rows even when the selected source is unchanged.
// Counters, stars and list positions can move without ending the current reading.
function ndsRecordVersion(r,ro) {
  return JSON.stringify([r[ro.title],prBodyText(r,ro),r[ro.author],r[ro.time],r.account,r.chat_id,r.project_id]);
}
function ndsReleaseRecord(st) {
  if(!st)return;
  st.request?.abort();
  const q=ndsLookup?.quote;
  if(!st.current||!q?.direct||q.current!==st.current||!dlgK.open)return;
  ndsQuoteUnavailable(q);
}
function ndsRecordFocus() {
  const el=document.activeElement,tr=el?.closest('#prList .pr-it[data-i]');
  if(!tr)return null;
  const control=el.closest('.chk-btn')?'.chk-btn':el.closest('.star-btn')?'.star-btn':null;
  return {el,control,key:prKey({__platform:tr.dataset.p,__kind:tr.dataset.k,__id:tr.dataset.i})};
}
function ndsRecords(rows,roles,mode,focus) {
  const direct=!!rows?.length&&!prThread&&rows.every(r=>r.__kind==='message');
  if(!rows?.length||!roles||(mode!=='list'&&!(direct&&mode==='card'))||prStale||view!=='pr'){
    ndsClearRecords();return;
  }
  const nodes=[...$('prList').querySelectorAll('.pr-it')];
  if(nodes.length!==rows.length){ndsClearRecords();return;}
  const scope=JSON.stringify([teamPageGeneration,pagePr,prOk,smp?.g,LANG,!!(resumeAllowed()&&teamPageScope),direct,mode,ndsTwoCols.matches]);
  const old=ndsReader;
  const hit=prFocusScroll?nodes.findIndex(el=>el.classList.contains('hl')):-1;
  const keep=old?.scope===scope ? rows.findIndex(r=>prKey(r)===old.key) : -1;
  const idx=hit>=0?hit:Math.max(0,keep);
  if(focus&&!focus.el.isConnected&&old?.scope===scope&&!dlgK.open&&!dlgThread.open){
    const row=nodes[rows.findIndex(r=>prKey(r)===focus.key)];
    const target=(focus.control&&row?.querySelector(focus.control))||row||$('prKw');
    target.focus({preventScroll:true});
  }
  if(keep===idx&&old.version===ndsRecordVersion(rows[idx],roles)){
    const refreshed=old.rows[old.idx]!==rows[idx],nodeChanged=old.nodes[old.idx]!==nodes[idx];
    Object.assign(old,{rows,nodes,roles,idx});
    if(nodeChanged)nodes[idx].setAttribute('aria-current','true');
    if(refreshed||nodeChanged)old.sync();
    if(refreshed&&!prAnchor)old.refresh();
    return;
  }
  ndsReleaseRecord(old);
  ndsReader={rows,nodes,roles,scope,gen:teamPageGeneration,direct};
  const recordBox=$('ndsRecords');
  recordBox.classList.toggle('direct',direct);
  recordBox.classList.toggle('split',ndsTwoCols.matches&&mode==='list');
  recordBox.classList.remove('reading');
  $('ndsDetail').hidden=false;
  ndsSelectRecord(idx);
}
function ndsRecordClick(tr,e) {
  const idx=ndsReader?.nodes.indexOf(tr)??-1;
  if(idx<0)return false;
  ndsSelectRecord(idx);
  if(!$('ndsRecords').classList.contains('split'))ndsFocusMessage(true);
  return true;
}
// 窄窗口只放得下一栏：正在读那一条时，标题栏的返回回到列表
const prReads=()=>$('ndsRecords').classList.contains('reading')&&!$('ndsRecords').classList.contains('split');
function ndsFocusMessage(on){
  $('ndsRecords').classList.toggle('reading',on);ndsTrailSync();
  if(on)$('ndsDetail').querySelector('.lk-rd')?.focus({preventScroll:true});
  else ndsReader?.nodes[ndsReader.idx]?.focus({preventScroll:true});
}
$('ndsDetail').addEventListener('keydown',e=>{
  if(e.key==='Escape'&&$('ndsRecords').classList.contains('reading')){
    e.stopPropagation();e.preventDefault();ndsFocusMessage(false);
  }
});

function ndsRecordContext(button,panel,context,q,st,current,reset) {
  const open=button.getAttribute('aria-expanded')==='true';
  const term=panel.querySelector('input')?.value||'';
  const rows=(context||[]).filter(x=>x?.id&&typeof x.content==='string'&&x.content.trim());
  panel.replaceChildren();panel.hidden=true;
  button.hidden=rows.length<2;
  if(button.hidden){button.setAttribute('aria-expanded','false');button.onclick=null;return;}
  panel.innerHTML=`<div class="nds-near-query">
    ${ndsIcon('search')}<input type="search" placeholder="${W('搜索这段会话','Search nearby messages')}" aria-label="${W('搜索这段会话','Search nearby messages')}">
    <small class="num" role="status"></small>
    <button type="button" class="nds-icon" data-move="-1" aria-label="${W('上一个匹配','Previous match')}">${ndsIcon('back')}</button>
    <button type="button" class="nds-icon" data-move="1" aria-label="${W('下一个匹配','Next match')}">${ndsIcon('arrow')}</button></div><div class="nds-near-list"></div>`;
  const input=panel.querySelector('input'),list=panel.lastElementChild,counter=panel.querySelector('small');
  input.value=term;
  let matches=[],index=0;
  function move(step,focus=false){
    const n=matches.length;
    index=n?(index+step+n)%n:0;
    const target=matches[index];
    counter.textContent=(n?index+1:0)+' / '+n;
    panel.querySelectorAll('[data-move]').forEach(b=>b.disabled=n<2);
    list.querySelector('[aria-current]')?.removeAttribute('aria-current');
    if(!target)return;
    target.setAttribute('aria-current','true');
    list.scrollTop=Math.max(0,target.offsetTop-(list.clientHeight-target.clientHeight)/2);
    if(focus)target.focus({preventScroll:true});
  }
  function paint(){
    const term=input.value.trim().toLowerCase();
    matches=[];index=0;list.replaceChildren();
    for(const x of rows){
      const author=typeof x.author==='string'?x.author:'';
      if(term&&!(author+' '+x.content).toLowerCase().includes(term))continue;
      const b=document.createElement('button');
      b.type='button';
      b.innerHTML=`<small translate="no">${esc(author)} · ${esc(thTime(x.ts))}</small><span translate="no"></span>`;
      const span=b.lastElementChild;
      const pos=term?x.content.toLowerCase().indexOf(term):-1;
      if(pos<0)span.textContent=x.content;
      else {
        const m=document.createElement('mark');m.textContent=x.content.slice(pos,pos+term.length);
        span.append(x.content.slice(0,pos),m,x.content.slice(pos+term.length));
      }
      if(x.id===q.id){b.dataset.source='';if(!term)index=matches.length;}
      b.onclick=()=>{
        if(!current())return;
        const i=st.rows.findIndex(r=>r.__kind===q.kind&&r.__platform===q.platform&&String(r.__id)===String(x.id));
        if(i>=0){
          if(x.id!==q.id)ndsSelectRecord(i,false);
          st.nodes[i]?.scrollIntoView({block:'nearest'});
          $('ndsDetail').querySelector('article')?.focus({preventScroll:true});
          $('ndsDetail').querySelector('article').scrollTop=0;
        }else{
          // Retain the originating query, including any project filter, for the return action.
          const from={cond:prCond(),page:pagePr,key:q,period:$('prTime').value,reading:$('ndsRecords').classList.contains('reading'),scroll:$('viewPr').scrollTop,filters:[...prFilters]};
          prWant=prOk.src;prPj='';prFav=false;prSort=null;pagePr=1;$('prKw').value='';
          prFilters=[{field:'_keys',op:'eq',value:[q.platform+'/'+q.kind+'/'+x.id],text:W('前后文 · 返回原列表','Context · Return to list'),from}];
          prFocus={...q,id:x.id,reading:from.reading};prFocusScroll=true;$('prTime').value='';
          loadPr();
        }
      };
      list.append(b);matches.push(b);
    }
    if(!matches.length)list.textContent=W('这段会话没有匹配记录','No matching messages');
    move(0);
  }
  function toggle(expanded){
    if(!expanded&&reset){reset();return;}
    panel.hidden=!expanded;button.setAttribute('aria-expanded',String(expanded));
    button.innerHTML=ndsIcon('talks')+(expanded?W('收起前后文','Hide context'):W('查看前后文','Show context'))+' · '+rows.length;
    if(expanded)paint();
  }
  button.onclick=()=>toggle(panel.hidden);
  panel.querySelectorAll('[data-move]').forEach(b=>b.onclick=()=>move(+b.dataset.move));
  input.oninput=paint;
  input.onkeydown=e=>{
    if(e.key==='Enter'){e.preventDefault();move(e.shiftKey?-1:1);}
    if(e.key==='Escape'){e.stopPropagation();e.preventDefault();if(input.value){input.value='';paint();}else{toggle(false);button.focus();}}
  };
  toggle(open);
}

function ndsRecordLinks(box,detail,q,current,st){
  const {tasks=[],pieces=[],personal=[],rooms=[]}=detail.links;
  const target=tasks[0]||pieces.find(x=>x.project_id);
  const pid=target?.project_id||rooms[0]?.id||personal[0]?.id;
  const project=target?.project||rooms[0]?.name||personal[0]?.name;
  box.hidden=false;box.replaceChildren();
  const head=document.createElement('div');head.className='nds-rfollow-head';
  head.innerHTML=`<h3>${W('后续跟进','Follow-up')}</h3>`;
  box.append(head);
  if(pid&&project)ndsOption(head,ndsIcon('folder')+`<span translate="no">${esc(project)}</span>`+ndsIcon('arrow'),()=>{if(current())wkGo(pid);}).className='nds-link';
  if(personal.length){
    const links=document.createElement('div');links.className='nds-personal';
    links.textContent=W('个人引用','Personal links');
    for(const x of personal)ndsOption(links,esc(x.name),()=>{if(current())wkGo(x.id);}).className='nds-link';
    box.append(links);
  }
  for(const task of tasks){
    const b=ndsOption(box,`<span class="nds-has-task">${ndsIcon('check')}${W('已登记','Linked')}</span>
      <small class="num">#${task.id}</small><strong translate="no">${esc(task.title)}</strong>
      <span class="nds-rstate">${wkSt(task.status)}</span>${ndsIcon('arrow')}`,
      async()=>{
        if(!current())return;
        try{
          const data=await req('/api/work/project?id='+task.project_id);
          if(!current())return;
          if(!data.items?.some(x=>x.id===task.id))throw Error(W('事项已变化，需重新选择','Task changed. Please select it again.'));
          bdPg[task.project_id]=data;fuOpen(task.id,task.project_id);
        }catch(e){if(current())toast(e.message);}
      });
    b.className='nds-rfollow-task';
  }
  if(!tasks.length&&detail.can_register){
    const pop=$('ndsDetail').querySelector('.nds-ractions .more-pop');pop.querySelector('[data-reg]')?.remove();
    const b=ndsOption(pop,W('登记事项','Register task'),()=>{
      if(current()){box.hidden=false;ndsRecordForm(box,b,pid,detail,q,current,st);}
    });
    b.className='ghost';b.dataset.reg='';
  }
  for(const doc of pieces){
    const ver=doc.version?W(' · 第 '+doc.version+' 版',' · v'+doc.version):'';
    ndsOption(box,`${ndsIcon('book')}<span><small>${W('成品','Piece')} #${doc.id}${ver}</small><strong translate="no">${esc(doc.title||W('未命名','Untitled'))}</strong></span>${W('阅读成品','Read')}${ndsIcon('arrow')}`,()=>{
      if(!current())return;
      pc.mode='view';pc.sec=null;pc.want=doc.id;tab('pc');
    }).className='nds-rfollow-work';
  }
  const thread=tasks.find(x=>x.sid&&x.project_id&&!tm?.shares?.['project:'+x.project_id]);
  if(thread)ndsOption(box,ndsIcon('chat')+W('继续会话','Continue chat')+`<span translate="no">${esc(thread.session_title||thread.title)}</span>`+ndsIcon('arrow'),async()=>{
    try{
      const data=await resumeRead();
      if(!current())return;
      if(!data.rows.some(x=>x.sid===thread.sid&&x.pid===thread.project_id)||tm?.shares?.['project:'+thread.project_id])
        throw Error(W('会话已不可用','Chat unavailable'));
      pj=data.projects;agData=ses.ag=data.ag;asOpen(thread.project_id,thread.sid);
    }catch(e){if(current())toast(e.message);}
  }).className='nds-link nds-rfollow-chat';
  if(!tasks.length&&!pieces.length&&!personal.length&&!pid)box.hidden=true;
}

function ndsRecordForm(box,button,pid,detail,q,current,st){
  const form=document.createElement('form');
  const text=[...$('ndsPassage').childNodes].filter(n=>n.nodeType===3).map(n=>n.data).join('').trim()||$('ndsDetail').querySelector('h1')?.textContent||'';
  const hint=prTeaser(text).split(/[。！？\n]/)[0].slice(0,64);
  button.hidden=true;box.append(form);
  form.innerHTML=`<label>${W('项目','Project')}<nt-select name="project" required disabled></nt-select></label>
    <label>${W('登记方式','Action')}<nt-select name="target" disabled></nt-select></label>
    <label class="nds-rwide" data-new>${W('事项名称','Task title')}<input name="task" required maxlength="90"></label>
    <label data-new>${W('负责人','Owner')}<input name="owner" required maxlength="80"></label>
    <label data-new>${W('截止时间','Due date')}<input type="date" name="due" form="" required aria-required="false" placeholder="${W('选日期','Pick a date')}"></label>
    <div class="nds-rwide" role="status"></div>
    <div class="nds-rwide nds-rsubmit"><button type="button" class="ghost-pill">${W('取消','Cancel')}</button>
    <button class="btn-ok" type="submit" disabled>${W('确认登记','Confirm')}</button></div>`;
  const {project,target,task,owner}=form.elements,due=form.querySelector('[name=due]');   // 截止时间可以不填：不算进表单校验
  const cancel=form.querySelector('[type=button]'),submit=form.querySelector('[type=submit]'),status=form.querySelector('[role=status]');
  const live=()=>current()&&form.isConnected;
  let items=null,pending=false,seq=0;
  task.value=hint;owner.value=W('我','Me');
  const close=()=>{if(live()&&!pending){form.remove();button.hidden=false;button.focus();st.refresh();}};
  cancel.onclick=close;
  form.onkeydown=e=>{if(e.key==='Escape'){e.stopPropagation();e.preventDefault();close();}};
  function validate(){
    if(!items||pending)return;
    const adding=!!+target.value;
    form.querySelectorAll('[data-new]').forEach(el=>{el.hidden=adding;el.querySelector('input').disabled=adding;});
    const duplicate=!adding&&items.find(x=>x.title.trim()===task.value.trim());
    status.textContent=duplicate?
      W('已有同名事项 #'+duplicate.id+'，可修改名称或补充到已有事项。','Task #'+duplicate.id+' already exists. Rename it or add this source.'):
      W('仅登记在当前项目中，不会发送消息','Saved to this project. No message will be sent.');
    submit.textContent=adding?W('补充原文','Add source'):W('确认登记','Confirm');
    submit.disabled=!!duplicate||!project.value||(!adding&&(!task.value.trim()||!owner.value.trim()));
  }
  async function load(){
    const n=++seq;
    target.replaceChildren(new Option(W('新建事项','New task'),'0'));
    items=null;target.disabled=true;submit.disabled=true;
    if(!project.value){status.textContent=W('尚未选择项目','Choose a project');return;}
    status.textContent=W('正在读取事项…','Loading tasks…');
    try{
      const data=await req('/api/work/project?id='+project.value);
      if(n!==seq||!live())return;
      items=data.items||[];
      items.filter(x=>!['accepted','done','resolved','dropped','delivered'].includes(x.status)).forEach(x=>
        target.add(new Option(W('补充到 #','Add to #')+x.id+' · '+x.title,x.id)));
      target.disabled=false;validate();
    }catch(e){if(live()&&n===seq){errIn(status,e.message);ndsOption(status,W('重试','Retry'),load).className='nds-link';}}
  }
  form.oninput=validate;target.onchange=validate;project.onchange=load;
  const origin=teamPageGeneration,body={...q,revision:detail.revision};
  form.onsubmit=async e=>{
    e.preventDefault();
    if(!live()||pending||!items)return;
    validate();if(submit.disabled)return;
    const existing=items.find(x=>x.id===+target.value);
    const request={...body,project_id:+project.value,...(existing?
      {action:'append',item_id:existing.id,updated:existing.updated}:
      {action:'register',title:task.value.trim(),owner:owner.value.trim(),due:due.value})};
    pending=true;
    const controls=[...form.elements].filter(x=>!x.disabled);
    controls.forEach(x=>x.disabled=true);
    try{
      const result=await postJ('/api/projects/records',request);
      if(teamPageGeneration!==origin||!resumeAllowed())return;
      if(!result.ok||!result.id)throw Error(W('结果未确认，需重新核对','Refresh to confirm the change.'));
      const refresh=()=>{
        if(current())st.refresh();
        if(view==='pr')loadPr();
      };
      if(live()){form.remove();button.hidden=false;}
      refresh();
      toast((existing?W('原文已补充到 #','Source added to #'):W('已登记事项 #','Registered task #'))+result.id,{
        label:W('撤销','Undo'),run:async()=>{
          if(teamPageGeneration!==origin||!resumeAllowed())return;
          try{
            const done=await postJ('/api/projects/records',{...body,action:'undo',receipt:result.receipt,proof:result.proof});
            if(teamPageGeneration!==origin)return;
            if(!done.ok)throw Error(W('撤销未确认','Undo not confirmed'));
            refresh();toast(W('已撤销','Undone'));
          }catch(e){if(teamPageGeneration===origin)toast(e.message);}
        }});
    }catch(e){if(live())errIn(status,e.message);else if(teamPageGeneration===origin)toast(e.message);}
    finally{pending=false;if(live())controls.forEach(x=>x.disabled=false);}
  };
  status.textContent=W('正在读取项目…','Loading projects…');
  req('/api/work/projects').then(data=>{
    if(!live())return;
    const projects=(data.projects||[]).filter(p=>p.status==='active');
    if(!projects.length){status.textContent=W('暂无可登记的项目','No active project');return;}
    project.add(new Option(W('选择项目','Choose project'),''));
    projects.forEach(p=>project.add(new Option(p.name,p.id)));
    project.value=String(projects.some(p=>p.id===pid)?pid:projects.length===1?projects[0].id:'');
    project.disabled=false;project.focus({preventScroll:true});load();
  }).catch(e=>{if(live())errIn(status,e.message);});
  form.scrollIntoView({block:'nearest'});
}
function ndsSelectRecord(idx,move=false,retry=false) {
  const st=ndsReader;
  if(!st||st.gen!==teamPageGeneration||view!=='pr'||!st.rows[idx])return;
  const el=st.nodes[idx],r=st.rows[idx],ro=st.roles;
  if(move) {
    el.focus({preventScroll:true});
    el.scrollIntoView({block:'nearest'});
  }
  if(st.idx===idx&&!retry)return;
  ndsReleaseRecord(st);
  st.version=ndsRecordVersion(r,ro);
  st.idx=idx;st.key=prKey(r);
  st.nodes.forEach(n=>n===el?n.setAttribute('aria-current','true'):n.removeAttribute('aria-current'));
  const p=$('ndsDetail'),tag=appOf(r.__platform,r.__kind).name,q0={kind:el.dataset.k};
  const value=x=>['string','number'].includes(typeof x)?String(x).trim():'';
  const summary=prBodyText(r,ro),name=value(r[ro.title])||value(r.chat_name)||summary.slice(0,96)||tag;
  const direct=st.direct,message=r.__kind==='message';
  const useReader=!smp&&resumeAllowed();
  const pageURL=direct&&!useReader?prQuery(pagePr,PAGE,prOk):'';
  const currentSource=async()=>{
    if(useReader)return req(thApi(q)+'&reader=1'+(message?'&skip=reader_context':''),{signal:request.signal});
    if(!direct)return req(thApi(q),{signal:request.signal});
    const result=await req(pageURL);
    const item=result?.list?.find(x=>prKey(x)===prKey(r));
    return item?{...q,item,children:[]}:null;
  };
  const who=value(r[ro.author])||value(r.account)||tag;
  const time=ro.time&&(colTypes[ro.time]==='unix_s'||ro.time==='create_time'&&+r[ro.time]>1e9&&+r[ro.time]<1e11)&&Number.isFinite(+r[ro.time])?thTime(r[ro.time]):value(r[ro.time]);
  const live=q0.kind==='live',item=(a,t)=>`<button type="button" class="ghost" ${a}>${t}</button>`;
  p.innerHTML=`<article tabindex="0" class="lk-rd">
      ${message?'':`<h1 translate="no">${wxEmo(esc(name))}</h1>`}
      <div class="lk-mt">${prGlyph(r.__kind)}<b translate="no">${r.author_id||r.biz?auLink(r.__platform,r.__kind,auOf(r.__platform,r)||{id:'',name:who}):esc(who)}</b><time>${esc(time)}</time><span data-stats></span></div>
      <div id="ndsRecordGap" hidden></div>
      <div id="ndsPassage" translate="no"></div><p id="ndsRelated" hidden></p>
      <button class="lk-rest" type="button" data-near aria-expanded="false" aria-controls="ndsNearby" hidden></button><section id="ndsNearby" hidden></section>
      <section id="ndsRecordFollow" hidden></section><div id="ndsTalk"></div></article>
    <div class="nds-ractions">${resumeAllowed()&&teamPageScope?`<button type="button" class="btn-ok" data-cite onpointerdown="if(event.button===0)event.preventDefault()" disabled>${W('引用到会话','Quote in chat')}</button>`:''}
      <button class="nds-icon" type="button" data-mark>${ndsIcon('star')}</button>${live?`<button class="ghost-pill" type="button" data-open>${W('查看原文与讨论','Open full source')}</button>`:''}<span class="grow"></span>
      ${/^https?:/.test(value(r.url))?`<button type="button" class="nds-icon" title="${W('打开原网页','Open original page')}" aria-label="${W('打开原网页','Open original page')}" onclick="openUrl(${jsq(value(r.url))})">${ndsIcon('go')}</button>`:''}
      ${agMore((live?'':item('data-open',message?W('专注阅读','Read in focus'):W('查看原文与讨论','Open full source')))+item('data-copy disabled',W('复制原文','Copy text'))+(r.__rid?`<span class="lk-dl">${dlCell({id:r.__rid,download:r.__download})}</span>`:''))}</div>`;
  const body=$('ndsPassage'),info=$('ndsRelated'),nearby=$('ndsNearby'),follow=$('ndsRecordFollow');
  const near=p.querySelector('[data-near]'),open=p.querySelector('[data-open]'),pop=p.querySelector('.nds-ractions .more-pop');
  p.classList.toggle('nds-message',message);
  const fill=s=>{body.innerHTML=s&&(message||s!==name)?wxEmo(esc(s)):'';body.hidden=!body.textContent;};
  if(!retry)fill(summary);
  else p.querySelector('article').focus({preventScroll:true});
  const activeRow=()=>st.nodes[st.idx];
  const request=st.request=new AbortController();
  const current=st.current=()=>ndsReader===st&&st.request===request&&!request.signal.aborted&&
    teamPageGeneration===st.gen&&view==='pr';
  const star=p.querySelector('[data-mark]');
  p.querySelector('[data-open]').onclick=()=>{
    if(st!==ndsReader)return;
    if(message)ndsFocusMessage(true);else ndsOpenRecord(activeRow());
  };
  const copy=p.querySelector('[data-copy]');
  star.onclick=()=>{if(st===ndsReader)activeRow().querySelector('.star-btn')?.click();};
  const hideTeaser=()=>{
    const teaser=activeRow().querySelector('.nds-record-teaser');
    if(teaser){teaser.hidden=true;teaser.textContent='';}
  };
  let loading=false,shown=null,adjacent='',bindings='',repeat=false;
  st.sync=()=>{
    const row=st.rows[st.idx],fav=isFav(row.__tags);
    star.setAttribute('aria-pressed',fav);ndsLabel(star,fav?L(['取消收藏','Unstar']):L(['收藏','Star']));
    if(request.signal.aborted){hideTeaser();return;}
    if(shown===null)return;
    info.hidden=true;
  };
  const unavailable=st.unavailable=()=>{
    if(!current())return;
    ndsReleaseRecord(st);
    const cite=p.querySelector('[data-cite]');
    if(cite){cite.disabled=true;cite.onclick=null;}
    copy.disabled=true;copy.onclick=null;
    hideTeaser();fill('');info.hidden=false;
    for(const el of [nearby,follow,near]){el.replaceChildren();el.hidden=true;}
    near.onclick=null;open.disabled=true;
    info.textContent=L(['暂时无法读取原文。','Source unavailable.'])+' ';
    const retry=document.createElement('button');
    retry.type='button';retry.className='nds-link';retry.dataset.retrySource='';
    retry.textContent=W('重试','Retry');
    retry.onclick=()=>{if(st===ndsReader)ndsSelectRecord(st.idx,false,true);};
    info.append(retry);
  };
  const q={platform:el.dataset.p,kind:el.dataset.k,id:el.dataset.i};
  if(resumeAllowed()&&q.kind==='live'){
    const review=p.querySelector('[data-open]');
    review.innerHTML=ndsIcon('play')+W('直播复盘','Review session');
    review.onclick=()=>{if(current())mdvReport({key:q.platform,id:q.id});};
    ndsOption(pop,W('场次详情','Session details'),
      ()=>{if(current())ndsOpenRecord(activeRow());}).className='ghost';
  }
  const groupId=q.kind==='chat'?q.id:r.chat_id;
  if(resumeAllowed()&&groupId&&(q.platform==='wechat-local'&&String(groupId).endsWith('@chatroom')||
      q.platform==='wechat-chat'&&((r.participants||[]).length>=3||r.is_group))){
    const forward=ndsOption(pop,W('合并转发','Forwarded chats'),
      ()=>ffEnter({platform:q.platform,chat:groupId,mid:q.kind==='message'?q.id:null}));
    forward.className='ghost';
  }
  const fields=v=>[v.item?.title,v.item?.content,v.item?.text,v.item?.body,v.item?.desc,v.item?.summary,v.item?.abstract,...(v.children||[]).filter(g=>g.kind==='live_speech').flatMap(g=>(g.items||[]).map(x=>x.content))].map(value);
  const read=v=>fields(v).filter(Boolean);
  // Counts and other presentation metadata can change without changing a source.
  const revision=v=>JSON.stringify([v.platform,v.kind,v.id,v.reader?.revision,v.item?.author,v.item?.create_time,
    fields(v),...(v.children||[]).filter(g=>g.kind==='live_speech').flatMap(g=>(g.items||[]).map(x=>[x.id,x.offset,x.author]))]);
  // Keep reading and citing independent of a potentially long conversation query.
  let around=0;
  const prepareContext=(details,version)=>{
    const run=++around;
    const live=()=>current()&&around===run;
    const reset=()=>{if(live())prepareContext(details,version);};
    nearby.hidden=true;nearby.replaceChildren();
    near.setAttribute('aria-expanded','false');
    if(details.context!==null){
      ndsRecordContext(near,nearby,details.context,q,st,current);
      return;
    }
    near.hidden=false;
    near.innerHTML=ndsIcon('talks')+W('查看前后文','Show context');
    near.onclick=async()=>{
      if(!live())return;
      near.onclick=reset;
      near.setAttribute('aria-expanded','true');
      near.innerHTML=ndsIcon('talks')+W('收起前后文','Hide context');
      nearby.hidden=false;
      const state=document.createElement('p');
      state.setAttribute('role','status');
      state.textContent=W('正在读取这段会话…','Loading messages…');
      nearby.replaceChildren(state);
      try{
        const latest=await req(thApi(q)+'&reader=1',{signal:request.signal});
        if(!live())return;
        if(!latest?.reader||revision(latest)!==version)return unavailable();
        const rows=latest.reader.context;
        if(!Array.isArray(rows))throw new Error('Missing context');
        if(rows.filter(x=>x?.id&&typeof x.content==='string'&&x.content.trim()).length<2){
          state.textContent=W('该原话附近没有其他消息','No other messages nearby');
          return;
        }
        ndsRecordContext(near,nearby,rows,q,st,current,reset);
      }catch(error){
        if(!live())return;
        if([403,404,409].includes(error?.status))return unavailable();
        state.textContent=W('暂时无法读取前后文','Could not load nearby messages. ');
        const retry=document.createElement('button');
        retry.type='button';retry.className='nds-link';
        retry.textContent=W('重试','Retry');
        retry.onclick=()=>{if(live()){reset();near.focus({preventScroll:true});near.click();}};
        state.append(retry);
      }
    };
  };
  const show=data=>{
    const version=revision(data);
    const file=/^\/api\/downloads\/file\?id=(\d+)$/.exec(data.resource?.file_url||'');
    const it0=data.item||{},num=n=>Number.isFinite(+n)?(+n).toLocaleString():String(n);
    const talks=(data.children||[]).filter(g=>g.items?.length&&!/^live_|^message$/.test(g.kind));
    put(p.querySelector('[data-stats]'),[['like_count','赞','likes'],['comment_count','评论','comments'],['collect_count','收藏','saves'],['play_count','播放','plays'],['view_count','阅读','views'],['share_count','转发','shares']]
      .filter(x=>+it0[x[0]]>0).slice(0,3).map(x=>{const t=W(`${x[1]} ${num(it0[x[0]])}`,`${num(it0[x[0]])} ${x[2]}`);return x[0]==='comment_count'&&talks.length?`<button type="button" class="nds-link" onclick="$('ndsTalk').scrollIntoView({block:'start',behavior:'smooth'})">${esc(t)}</button>`:`<span>${esc(t)}</span>`;}).join(''));
    const details=data.reader;
    if(details){
      const context=JSON.stringify([details.revision,details.context]);
      const links=JSON.stringify([details.revision,details.links]);
      if(context!==adjacent){
        adjacent=context;
        prepareContext(details,version);
      }
      if(links!==bindings){
        if(!follow.querySelector('form')||shown!==version){
          bindings=links;
          ndsRecordLinks(follow,details,q,current,st);
        }
      }
    }
    if(shown===version){st.sync();return;}
    if(shown!==null&&ndsLookup?.quote?.current===current)return unavailable();
    shown=version;
    const it=data.item||{};
    const text=prBodyText(it,ro)||(!data.reader?summary:'')||value(it.title);
    fill(text);
    // 只在列表里刷到过的（小红书笔记、帖子）没有正文：放出记到的封面，写明没记到，给原网页的入口
    const gap=$('ndsRecordGap'),cover=q.kind!=='article'&&value(it.cover),bare=!message&&!prBodyText(it,ro)&&!['video','live'].includes(q.kind);
    put(gap,(cover?`<img src="${esc(cimg(cover))}" alt="" referrerpolicy="no-referrer" onerror="this.remove()">`:'')+
      (bare?textGap(value(it.url)):''));
    if(resumeAllowed()&&file&&gap.querySelector('img'))ndsOption(gap,ndsIcon('tri'),()=>{if(current())mdvPlayer(+file[1]);}).className='lk-play';
    else if(resumeAllowed()&&file)ndsOption(gap,ndsIcon('tri')+W('播放','Play'),()=>{if(current())mdvPlayer(+file[1]);}).className='ghost-pill';
    gap.hidden=!gap.innerHTML;
    // 讨论：每类先放 20 条，整棵在「查看原文与讨论」
    put($('ndsTalk'),!talks.length&&!message&&+it0.comment_count>0?`<h3 class="lk-h">${W('评论','Comments')}<span class="num">${num(it0.comment_count)}</span></h3>${talkGap(value(it.url))}`:talks.map(g=>{const l=g.items.filter(c=>value(c.content));return !l.length?'':`<h3 class="lk-h">${esc(kindName(g.kind))}<span class="num">${(g.captured??l.length).toLocaleString()}</span>${l.length>20?`<button type="button" class="lk-more" data-all>${W('全部','All')} ›</button>`:''}</h3>`
      +l.slice(0,20).map(c=>`<div class="lk-cm"><small><b translate="no">${esc(value(c.nickname)||value(c.author)||W('匿名','Anonymous'))}</b>${+c.like_count>0?`<span class="num">${W(`${num(c.like_count)} 赞`,`${num(c.like_count)} likes`)}</span>`:''}</small><span translate="no">${wxEmo(esc(value(c.content)))}</span></div>`).join('');}).join(''));
    $('ndsTalk').querySelectorAll('[data-all]').forEach(b=>b.onclick=()=>open.click());
    copy.disabled=!text;
    copy.onclick=async()=>{
      if(!current()||!text)return;
      try{
        const latest=await currentSource();
        if(!current())return;
        if(!latest||latest.error||revision(latest)!==version)return unavailable();
        await navigator.clipboard.writeText(text);
        if(current())toast(W('已复制原文','Text copied'));
      }catch{if(current())toast(W('复制失败，可重试','Could not copy. Try again.'));}
    };
    if(retry){
      const teaser=activeRow().querySelector('.nds-record-teaser');
      if(teaser){teaser.textContent=text.slice(0,140);teaser.hidden=!teaser.textContent;}
    }
    const quotes=(data.children||[]).find(g=>g.kind==='live_speech')?.items;
    if(quotes?.length){
      const lines=quotes.filter(x=>value(x.content)).sort((a,b)=>(+a.offset||0)-(+b.offset||0)).slice(0,8);
      if(lines.length){
        body.hidden=false;
        const panel=document.createElement('section');
        panel.className='nds-speech';
        panel.innerHTML=lines.map(x=>`<p><button type="button" class="nds-link num">${lvClock(+x.offset||0)}</button><span>${esc(value(x.content))}</span></p>`).join('');
        panel.querySelectorAll('button').forEach((button,i)=>{
          ndsLabel(button,L(['在原文中定位这段口播','Find this passage in the recording'])+' '+button.textContent);
          button.onclick=()=>{if(current())ndsOpenRecord(activeRow(),()=>{
            const line=[...$('thList').querySelectorAll('.lv-seg')].find(v=>v.querySelector('button')?.textContent===button.textContent&&v.querySelector('p')?.textContent.trim()===value(lines[i].content));
            if(line){line.scrollIntoView({block:'center'});line.querySelector('button')?.focus({preventScroll:true});}
          });};
        });
        body.append(panel);
      }
    }
    const cite=p.querySelector('[data-cite]');
    if(cite){
      cite.disabled=true;cite.onclick=null;
      const excerpts=read(data);
      if(excerpts.length){
        cite.disabled=false;
        cite.onclick=()=>{
          const selected=getSelection();
          const selection=selected?.rangeCount&&body.contains(selected.getRangeAt(0).commonAncestorContainer)?selText():'';
          const title=(selection&&excerpts.some(line=>line.includes(selection))?selection:
            excerpts.find(line=>line===text)||excerpts[0]).slice(0,1500);
          const recheck=async()=>{
            let same=false;
            try{
              const now=await currentSource();
              same=!!now&&!now.error&&revision(now)===revision(data)&&read(now).some(line=>line.includes(title));
            }catch{ /* A failed read cannot authorize reuse of cached text. */ }
            if(!same)unavailable();
            return same;
          };
          const links=data.reader?.links;
          const pid=links?.tasks?.[0]?.project_id||links?.pieces?.[0]?.project_id||links?.rooms?.[0]?.id||links?.personal?.[0]?.id||r.project_id;
          ndsQuoteRecord({t:'item',...q,author:who,title,project_id:pid},current,recheck);
        };
      }
    }
    st.sync();
  };
  // Keep checking access and current content without resetting an unchanged passage.
  st.refresh=async()=>{
    if(!current())return;
    if(loading){repeat=true;return;}
    loading=true;
    try{
      let data;
      if(useReader)data=await currentSource();
      else if(direct)data=retry?await currentSource():{...q,item:st.rows[st.idx],children:[]};
      else{
        const res=await fetch(thApi(q),{signal:request.signal});
        data=res.ok?await res.json():null;
      }
      if(!current())return;
      if(!data||data.error)return unavailable();
      show(data);
    }catch(err){if(err.name!=='AbortError')unavailable();}
    finally{loading=false;if(repeat){repeat=false;st.refresh();}}
  };
  st.refresh();
}
$('prList').addEventListener('keydown',e=>{
  if(e.ctrlKey||e.altKey||e.metaKey||e.shiftKey||!ndsReader)return;
  const i=ndsReader.nodes.indexOf(e.target);
  if(i<0||!['ArrowUp','ArrowDown','End','Home'].includes(e.key))return;
  e.preventDefault();
  ndsSelectRecord(({ArrowUp:i-1,ArrowDown:i+1,End:ndsReader.rows.length-1,Home:0})[e.key],true);
});
ndsTwoCols.addEventListener('change',()=>{if(view==='pr')render();else if(view==='wx'){wxFirst();ndsTrailSync();}});
