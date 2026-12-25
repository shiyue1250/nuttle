let ndsMeeting=null;
const ndsMiniLive=m=>m&&m===ndsMeeting&&(fcMQ.matches||!!meetingBoard&&view==='pj')&&m.gen===teamPageGeneration&&resumeAllowed()&&m.scope===teamPageScope?.namespace;
const ndsMiniStatus=s=>{$('ndsMeetNote').textContent=s||W('已存为本机草稿 · 未发送','Local draft · Not sent');};
function ndsMiniReset(){
  clearTimeout(ndsMeeting?.timer);ndsMeeting=null;
  if(!$('ndsMeetDraft'))return;
  $('ndsMeetDraft').value=$('ndsMeetQuery').value='';
  $('ndsMeetTo').replaceChildren();$('ndsMeetHits').replaceChildren();
  $('ndsMeetDraft').disabled=$('ndsMeetTo').disabled=$('ndsMeetQuery').disabled=$('ndsMeetAsk').disabled=true;
  $('ndsMeetRetry').hidden=true;
  ndsMiniStatus(W('读取会话…','Loading conversations…'));
}
// 小窗只有一页：平时是动态，在上面的框里打了字才换成找到的原话，底下是要引用到的会话；引用了才露出草稿（会话读不到时露出原因）
const ndsFinding=()=>!!meetingBoard||$('focus').classList.contains('finding');
function ndsMiniPanel(brief){
  $('focus').classList.toggle('finding',!brief);
  ndsMiniFoot();
  if(brief)renderFocus();
}
const ndsMiniFoot=()=>$('focus').classList.toggle('noting',!!meetingBoard||!$('ndsMeetRetry').hidden||ndsFinding()&&!!$('ndsMeetDraft').value);
function ndsMiniSetup(){
  const el=$('ndsMeet');
  el.innerHTML=`<section class="nds-meet-scroll">
    <div class="nds-meet-search">${ndsIcon('search')}<input type="search" id="ndsMeetQuery" disabled></div>
    <div id="ndsMeetHits"></div>
  </section>
  <footer>
    <div class="nds-meet-line"><label for="ndsMeetTo">${W('会话','Chat')}</label><nt-select id="ndsMeetTo" disabled></nt-select></div>
    <textarea id="ndsMeetDraft" disabled spellcheck="true" aria-label="${W('小窗草稿','Mini window draft')}" placeholder="${W('记下要追问的问题…','Note a follow-up question…')}"></textarea>
    <div class="nds-meet-line">
      <small id="ndsMeetNote" role="status"></small>
      <button type="button" id="ndsMeetRetry" class="nds-link" hidden>${W('重新读取','Reload')}</button>
      <button type="button" id="ndsMeetAsk" class="btn-ok" disabled>${W('继续追问','Continue')} ${ndsIcon('arrow')}</button>
    </div>
  </footer>`;
  $('fcWideB').firstElementChild.textContent=W('回到大窗','Expand');
  const max=()=>{const b=$('winMax');b.dataset.t||=b.title;b.title=fcMQ.matches?W('回到大窗 (F8)','Expand (F8)'):b.dataset.t;};max();
  $('ndsMeetTo').onchange=()=>ndsMiniSwitch(+$('ndsMeetTo').value);
  $('ndsMeetQuery').oninput=e=>{if(e.isComposing||ndsTyping())return;const on=!!meetingBoard||!!$('ndsMeetQuery').value.trim();if(!meetingBoard)ndsMiniPanel(!on);if(on)ndsMiniSearch();};
  $('ndsMeetQuery').addEventListener('compositionend',()=>{if(ndsFinding())ndsMiniSearch();});
  $('ndsMeetQuery').onkeydown=e=>{if(!e.isComposing&&!ndsTyping()&&e.keyCode!==229&&e.key==='Enter'){e.preventDefault();if(ndsFinding())ndsMiniSearch(true);}};
  const box=$('ndsMeetDraft');
  box.addEventListener('compositionstart',()=>{if(ndsMeeting)ndsMeeting.composing=true;});
  box.addEventListener('compositionend',()=>{if(ndsMeeting){ndsMeeting.composing=false;ndsMiniSave();}});
  box.oninput=e=>{if(!e.isComposing)ndsMiniSave();};
  box.onselect=box.onkeyup=box.onpointerup=()=>ndsMiniRemember();
  $('ndsMeetAsk').onclick=()=>ndsMiniExpand(true);
  $('ndsMeetRetry').onclick=()=>ndsMiniStart(true);
  document.addEventListener('keydown',e=>{
    if(e.key!=='F8'||e.repeat||e.defaultPrevented||e.isComposing||e.keyCode===229||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||
      document.querySelector('dialog[open],:popover-open,details.more[open]')||smp||fcSwapping||ndsTyping()||ndsMeeting?.composing)return;
    e.preventDefault();e.stopPropagation();
    if(meetingBoard)ndsMiniExpand(true);
    else if(fcMQ.matches)ndsMiniExpand(false);
    else if(resumeAllowed())focusMode(true);
  },true);
  fcMQ.addEventListener('change',()=>{
    max();
    if(meetingBoard){
      if(fcMQ.matches)meetingBoard.slot.after($('ndsMeet'));
      else $('meetingDesk').querySelector('aside').append($('ndsMeet'));
      ndsMiniPanel(false);return;
    }
    if(fcMQ.matches)ndsMiniStart();
    else{ndsMiniReset();if(resumePending?.fromMeeting)requestAnimationFrame(resumeRestore);}
  });
  if(fcMQ.matches)ndsMiniStart();
}
async function ndsMiniStart(reload=false){
  const prior=ndsMeeting?.row?.key;
  ndsMiniReset();
  if(!fcMQ.matches&&!meetingBoard)return;
  if(!meetingBoard)ndsMiniPanel(true);
  const m=ndsMeeting={gen:teamPageGeneration,scope:teamPageScope?.namespace,history:new Map(),ticket:0};
  const failed=err=>{
    if(m!==ndsMeeting||!fcMQ.matches&&!meetingBoard)return;
    ndsMiniStatus(err);$('ndsMeetRetry').hidden=false;ndsMiniFoot();
  };
  if(!resumeAllowed())return failed(W('小窗需在个人空间使用','The mini window works in your personal space'));
  try{
    if(!m.scope){
      await teamScopeReady();
      if(m!==ndsMeeting||!resumeAllowed())return;
      m.gen=teamPageGeneration;m.scope=teamPageScope?.namespace;
    }
    const data=await resumeRead();
    if(!ndsMiniLive(m))return;
    m.data=data;m.rows=data.rows;m.epoch=teamPageScope?.epoch;
    const to=$('ndsMeetTo');
    to.innerHTML=m.rows.map((row,i)=>`<option value="${i}">${esc(row.title)}</option>`).join('');
    const current=reload&&prior?m.rows.findIndex(r=>r.key===prior):-1;
    const here=meetOwnerIndex(m);
    const i=current>=0?current:Math.max(0,here);
    to.disabled=false;
    ndsMiniSwitch(i);
  }catch(e){failed(e.message);}
}
function ndsMiniRemember(){
  const m=ndsMeeting;if(!ndsMiniLive(m)||!m.row||m.composing)return;
  const box=$('ndsMeetDraft');
  m.history.set(m.row.key,{start:box.selectionStart,end:box.selectionEnd,direction:box.selectionDirection,query:$('ndsMeetQuery').value,selected:m.hit&&kpIdentity(m.hit)});
}
function ndsMiniConflict(message){
  $('ndsMeetRetry').hidden=false;
  $('ndsMeetAsk').disabled=true;
  ndsMiniStatus(message);ndsMiniFoot();
}
function ndsMiniSave(){
  const m=ndsMeeting;if(!ndsMiniLive(m)||!m.row||m.composing||m.expanding)return false;
  const box=$('ndsMeetDraft'),text=box.value;
  if(box.disabled)return false;
  try{
    const read=ndsQuoteRead(m.row);
    if(read.saved!==m.draft.saved||read.text!==m.draft.text){
      ndsMiniConflict(W('原草稿有变化。先复制文字再重新读取。','Draft changed. Copy your edits before reloading.'));return false;
    }
    if(text!==read.text){
      if(text)localStorage.setItem(m.row.key,text);else localStorage.removeItem(m.row.key);
      if(read.box)read.box.value=text;
      m.draft={saved:text,text,box:read.box};m.edited=true;
    }
    ndsMiniRemember();
    $('ndsMeetRetry').hidden=true;$('ndsMeetAsk').disabled=false;
    ndsMiniStatus();ndsMiniButton();ndsMiniFoot();return true;
  }catch(e){
    ndsMiniConflict(W('未保存，需先复制文字。','Not saved. Copy your text first.')+' '+e.message);
    return false;
  }
}
function ndsMiniSwitch(index){
  const m=ndsMeeting;if(!ndsMiniLive(m)||!m.rows[index])return;
  const to=$('ndsMeetTo'),box=$('ndsMeetDraft');
  if(m.row&&!box.disabled&&!ndsMiniSave()){to.value=String(m.rows.indexOf(m.row));return;}
  const row=m.row=m.rows[index];
  m.edited=false;to.value=String(index);to.title=row.title;
  const pos=m.history.get(row.key);
  box.value='';box.disabled=$('ndsMeetAsk').disabled=true;
  $('ndsMeetRetry').hidden=true;
  try{
    const draft=m.draft=ndsQuoteRead(row);
    box.value=draft.text;box.disabled=$('ndsMeetAsk').disabled=false;
    const saved=pos||draft.box||row.position;
    const a=saved?.selectionStart??saved?.start??box.value.length,b=saved?.selectionEnd??saved?.end??a;
    box.setSelectionRange(a,b,saved?.direction||saved?.selectionDirection);
    if(b===box.value.length)box.scrollTop=box.scrollHeight;
    ndsMiniStatus();
  }catch(e){ndsMiniConflict(e.message);}
  const q=$('ndsMeetQuery');
  q.disabled=false;
  if(!meetingBoard){   // 小窗里找的是全部记下的；换草稿放在哪个会话，不动已经找到的
    q.placeholder=W('查找记下的内容','Search saved items');q.setAttribute('aria-label',q.placeholder);
    ndsMiniFoot();ndsMiniButton();return;
  }
  q.value=pos?.query||'';m.pid=row.pid;
  meetScope(m,row);
  if(!box.disabled)box.focus({preventScroll:true});
  ndsMiniSearch(true,pos?.selected);
}
async function ndsMiniExpand(ask){
  const m=ndsMeeting;
  if(fcSwapping||m?.expanding||m?.composing||ndsTyping())return;
  const dock=!!meetingBoard&&!fcMQ.matches;
  if(!ndsMiniLive(m)||!m.row||!ndsFinding()||$('ndsMeetDraft').disabled)return dock?meetClose():focusMode(false);
  if(!ndsMiniSave())return;
  if(!dock&&!ask&&!m.edited&&view!=='as'&&view!=='bot')return focusMode(false);
  const row=m.row,pos=m.history.get(row.key);
  const el=$('ndsMeetDraft');
  m.expanding=true;el.readOnly=true;$('ndsMeetTo').disabled=true;
  try{
    const data=await resumeRead();
    if(!ndsMiniLive(m))return;
    if(!data.rows.some(x=>x.key===row.key&&x.pid===row.pid&&x.sid===row.sid))throw Error(W('此会话已不可用','This chat is unavailable'));
    const live=ndsQuoteRead(row);
    if(live.text!==el.value||live.saved!==m.draft.saved)throw Error(W('草稿有变化，需重新读取','Draft changed. Reload first.'));
    const value=el.value;
    if(row.page==='bot'){if(view!=='bot')tab('bot');if(btTab!=='chat')btTabSet('chat');}
    else if(view!=='as'||ses.sid!==row.sid){ses.ag=agData=data.ag;pj=data.projects;asOpen(row.pid,row.sid);}
    const pending=resumePending={...row,start:pos.start,end:pos.end,direction:pos.direction,fromMeeting:true,text:value};
    if(!dock)await focusMode(false);
    if(resumePending===pending&&!fcMQ.matches)requestAnimationFrame(resumeRestore);
    else if(resumePending===pending&&fcMQ.matches){
      // Delayed resize: keep the guarded selection until the change event.
      setTimeout(()=>{if(resumePending===pending&&fcMQ.matches)resumePending=null;},4000);
    }
  }catch(e){if(ndsMiniLive(m))ndsMiniConflict(e.message);}
  finally{m.expanding=false;el.readOnly=false;if(ndsMiniLive(m))$('ndsMeetTo').disabled=false;}
}
function ndsMiniSearch(now=false,selected=''){
  const m=ndsMeeting;
  if(!ndsMiniLive(m)||!m.row)return;
  const turn=++m.ticket,row=m.row,q=$('ndsMeetQuery').value.trim(),hits=$('ndsMeetHits');
  clearTimeout(m.timer);
  m.q=q;m.hit=null;m.part='';m.results=[];m.busy=false;
  hits.innerHTML=`<small role="status">${W('正在查找原话…','Looking up sources…')}</small>`;
  m.timer=setTimeout(async()=>{
    try{
      const [list,notes]=await Promise.all([meetRead(m,q),meetingBoard&&!meetingBoard.sources&&q?meetRead(m,''):null]);
      if(!ndsMiniLive(m)||m.ticket!==turn||row!==m.row)return;
      if(!Array.isArray(list))throw Error(W('无法读取原话','Sources unavailable'));
      const inScope=x=>x&&ndsOriginalText(x)&&(!m.pid||x.project_id===m.pid);
      m.results=list.filter(inScope);
      if(meetingBoard&&(!q||notes))meetNotes(m,notes?notes.filter(inScope):m.results);
      ndsMiniPick(Math.max(0,m.results.findIndex(x=>kpIdentity(x)===selected)));
    }catch(e){
      if(!ndsMiniLive(m)||m.ticket!==turn)return;
      hits.innerHTML=`<p role="alert">${esc(e.message)}</p><button class="mini" type="button" onclick="ndsMiniSearch(true)">${W('重试','Retry')}</button>`;
    }
  },now?0:120);
}
function ndsMiniPick(index,part=''){
  const m=ndsMeeting;if(!ndsMiniLive(m))return;
  const x=m.hit=m.results[index],hits=$('ndsMeetHits');
  m.part=part;m.busy=false;++m.ticket;
  meetActive(m);
  if(!x){
    hits.innerHTML=`<div class="nds-meet-none">${ndsIcon('search')}<strong>${W('未找到原话','No matching sources')}</strong><p>${W('更换关键词，或在下方继续撰写','Try other words or keep writing below')}</p></div>`;
    return;
  }
  const text=part||ndsOriginalText(x);
  hits.innerHTML=`<article>
    <div class="nds-meet-line" translate="no"><b>${esc(x.author||srcKind(x.platform,x.kind))}</b>
      <small>${esc(meetTime(x.time))}</small><span>${esc(x.author?meetSourceName(x):'')}</span></div>
    <p id="ndsMeetText" translate="no" tabindex="0">${wxEmo(esc(text))}</p>
    ${x.source_truncated&&!part?`<small>${W('内容较长，仅显示节选','Long source. Excerpt shown.')}</small>`:''}
    <div class="nds-meet-line">
      <button type="button" class="nds-link" id="ndsMeetOriginal">${part?W('恢复整条','Show full selection'):W('原话','Original')+' ↗'}</button>
      <button type="button" id="ndsMeetCite" class="ghost-pill"></button>
    </div>
    <small role="alert" id="ndsMeetAlert"></small>
  </article>`+m.results.map((r,i)=>r===x?'':`<button type="button" class="nds-meet-another" onclick="ndsMiniPick(${i})">
    <span translate="no">${wxEmo(esc([r.author,ndsOriginalText(r).slice(0,175)].filter(Boolean).join(' · ')))}</span><i>›</i></button>`).join('');
  hits.parentElement.scrollTop=0;
  const body=$('ndsMeetText');
  const mark=()=>{
    const piece=ndsSelection(body,x);
    if(ndsMiniLive(m)&&m.hit===x&&piece&&piece!==text)ndsMiniPick(index,piece);
  };
  body.onpointerup=mark;
  body.onkeyup=e=>{if(e.shiftKey&&e.key.startsWith('Arrow'))mark();};
  $('ndsMeetCite').onclick=()=>ndsMiniCite(m,x);
  $('ndsMeetOriginal').onclick=()=>{
    if(!ndsMiniLive(m)||m.hit!==x)return;
    if(part)return ndsMiniPick(index);
    if(meetingBoard?.room)return ffEnter({...meetingBoard.room,mid:x.id});
    if(x.chat&&x.platform==='wechat-local')wxGoto(x.chat,x.time,x.title,x.id);
    else ndsMiniOriginal(m,x);
  };
  ndsMiniButton();
}
async function ndsMiniOriginal(m,x){
  const q={platform:x.platform,kind:x.kind,id:x.id};
  try{
    const r=await req(thApi(q));
    if(!ndsMiniLive(m)||m.hit!==x)return;
    if(!r||r.error)throw Error(r?.error||W('无法读取原话','Source unavailable'));
    openThread(q,r);
  }catch(e){if(ndsMiniLive(m)&&m.hit===x)$('ndsMeetAlert').textContent=e.message;}
}
function ndsMiniButton(){
  const m=ndsMeeting,x=m?.hit,b=$('ndsMeetCite');
  if(!b||!ndsMiniLive(m)||!x)return;
  const exists=$('ndsMeetDraft').value.includes(ndsCiteText(x,m.part||ndsOriginalText(x)));
  b.disabled=!!(exists||m.busy||m.expanding||$('ndsMeetDraft').disabled||!$('ndsMeetRetry').hidden);
  b.textContent=exists?W('已在草稿','In draft'):m.busy?W('核对中…','Checking…'):m.part||x.source_truncated?W('引用选段','Quote excerpt'):W('引用到会话','Quote in chat');
  if(meetingBoard)b.insertAdjacentHTML('afterbegin',ndsIcon(exists?'check':'quote'));
}
async function ndsMiniCite(m,x){
  if(!ndsMiniLive(m)||m.hit!==x||m.busy||m.composing||$('ndsMeetCite').disabled)return;
  const row=m.row,turn=m.ticket,box=$('ndsMeetDraft'),before=box.value;
  const quote=ndsCiteText(x,m.part||ndsOriginalText(x));
  const valid=()=>ndsMiniLive(m)&&turn===m.ticket&&m.hit===x&&row===m.row;
  if(before.includes(quote))return;
  m.busy=true;ndsMiniButton();$('ndsMeetAlert').textContent='';
  try{
    const [data,hits]=await Promise.all([resumeRead(),meetRead(m,m.q)]);
    if(!valid())return;
    if(!hits.some(r=>ndsSameSource(r,x))||!data.rows.some(r=>r.key===row.key&&r.sid===row.sid&&r.pid===row.pid))
      throw Error(W('原话或会话有变化，需重新查找','The source or chat changed. Search again.'));
    if(m.expanding||m.composing||before!==box.value)throw Error(W('草稿正在编辑，稍后重试','The draft is being edited. Try again.'));
    box.value=[before,quote].filter(Boolean).join('\n\n')+'\n';
    box.setSelectionRange(box.value.length,box.value.length);
    if(!ndsMiniSave()){box.value=before;return;}
    box.focus({preventScroll:true});box.scrollTop=box.scrollHeight;
  }catch(e){if(valid())$('ndsMeetAlert').textContent=e.message;}
  finally{if(valid()){m.busy=false;ndsMiniButton();}}
}
