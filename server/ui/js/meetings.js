// The companion window edits the same workspace draft as the full composer.
// The only transient state kept here is search, an unfinished edit and the caret.
// The same editor can sit next to meeting notes or in the compact native window.
// Keep a single draft owner and re-read both the source and owner before quoting.
let meetingBoard=null;
function meetClose(){
  const d=meetingBoard;if(!d)return;
  meetingBoard=null;
  ndsMiniReset();
  d.slot.replaceWith($('ndsMeet'));
  const panel=$('meetingDesk');panel.replaceChildren();panel.hidden=true;
  if(view==='pj')ndsTrailSync();
}
function meetBoardOpen(room=null){
  if(!resumeAllowed()||pjReport?.saving||ndsTyping())return;
  if(fcMQ.matches){ndsMiniPanel(false);return;}
  if(meetingBoard){$('ndsMeetDraft').focus();return;}
  const origin={view,pid:view==='as'?ses.pid:view==='wk'?wkCur:view==='pj'?pjReport?.pid||pj?.cur:null,sid:view==='as'?ses.sid:null};
  if(view!=='pj')tab('pj');
  if(view!=='pj')return;
  if(pjReport)pjWeekClose(false);
  const slot=document.createComment('compact editor');
  const d=meetingBoard={room,origin,slot};
  const panel=$('meetingDesk');
  panel.innerHTML=`<header class="sub-hd" data-bar>${deskBar('','<button type="button" id="meetProject"></button>'+`<button type="button" id="meetForward">${W('合并转发','Forwarded chats')}</button><button type="button" aria-keyshortcuts="F8" onclick="ndsMiniExpand(true)">${W('回到大窗','Expand')} <kbd>F8</kbd></button>`)}</header>
  <section class="meet-notes" tabindex="0" id="meetCards"></section>
  <aside class="meet-dock" aria-label="${W('会中小窗','Mini window')}"></aside>`;
  panel.querySelector('h2').id='meetHeading';$('meetHeading').translate=false;
  $('meetHeading').textContent=room?.title||pj?.projects?.find(p=>p.id===origin.pid)?.name||W('会中小窗','Mini window');
  $('meetProject').textContent=W('查看项目列表','View projects');
  $('meetForward').onclick=()=>ffEnter(room);
  $('meetProject').onclick=()=>d.pid?wkGo(d.pid):tab('pj');
  $('ndsMeet').before(slot);
  panel.querySelector('aside').append($('ndsMeet'));
  panel.hidden=false;
  ndsTrailSync();
  meetWait();
  ndsMiniStart();
}
const meetWait=()=>{$('meetCards').innerHTML=tmLoadingState(['正在读取会议参考…','Loading references…']);};
function meetOwnerIndex(m){
  const o=meetingBoard?.origin;
  if(!o)return m.rows.findIndex(r=>view==='as'&&ses.sid?r.page==='as'&&r.sid===ses.sid&&r.pid===ses.pid:r.page==='bot');
  const exact=m.rows.findIndex(r=>o.view==='bot'||meetingBoard.room?r.page==='bot':r.page==='as'&&r.pid===o.pid&&(!o.sid||r.sid===o.sid));
  if(exact>=0)return exact;
  return m.rows.findIndex(r=>o.pid>0?r.page==='bot':r.page==='as');
}
function meetScope(m,row){
  const d=meetingBoard;
  if(!d)return;
  const list=m.data.projects.projects,prev=d.pid;
  const pick=row.pid||prev||d.origin.pid||m.rows.find(r=>r.pid)?.pid;
  const project=list.find(p=>p.id===pick)||(pick>0?null:list[0]);
  d.pid=d.room?null:project?.id;
  d.missing=!d.room&&!project&&pick>0;
  const name=d.missing?W('项目已不可用','Project unavailable'):d.room?.title||project?.name||W('刚记下','Captured');
  $('meetHeading').textContent=name;$('meetHeading').title=name;
  $('meetProject').textContent=d.pid?W('查看项目','Open project'):W('查看项目列表','View projects');
  $('ndsMeetQuery').placeholder=W('查找「'+name+'」中的原话','Search '+name);
  $('ndsMeetQuery').setAttribute('aria-label',$('ndsMeetQuery').placeholder);
  m.pid=d.pid;
  if(d.missing||!d.sources||prev!==d.pid){
    d.sources=null;
    meetWait();
  }
}
async function meetRead(m,q){
  const room=meetingBoard?.room;
  if(meetingBoard?.missing)return [];
  if(!room)return ndsOriginals(q,m.pid);
  const r=await postJ('/api/bot/desk',{action:'forward.read',namespace:m.scope,epoch:m.epoch,
    platform:room.platform,chat:room.chat,offset:0});
  if(!r||r.room!==room.room)throw Error(W('群聊已变更，需重新打开','The group changed. Open it again.'));
  return r.items.filter(x=>x.text?.trim()&&[x.text,x.from,r.title].join(' ').toLowerCase().includes(q.toLowerCase()))
    .map(x=>({platform:r.platform,kind:'message',chat:r.chat,id:x.id,author:x.from,title:r.title,time:x.time,
      source_text:x.text,source_version:r.room}));
}
function meetSourceName(x){
  const name=['wechat-chat','wechat-local'].includes(x.platform)?W('微信','WeChat'):srcKind(x.platform,x.kind);
  return [name,x.chat&&x.title&&x.title!==x.source_text?x.title:''].filter(Boolean).join(' · ');
}
function meetTime(t){
  if(!t)return '';
  const today=new Date();today.setHours(0,0,0,0);
  return t*1000>=today.getTime()&&t*1000<=Date.now()+60000?briefTime(t,'local',true):ffLabelTime(t);
}
function meetNotes(m,rows){
  const d=meetingBoard;
  if(!d||!ndsMiniLive(m))return;
  d.sources=rows;
  const cards=$('meetCards');
  const top=cards.scrollTop;
  cards.innerHTML=`<small>${W('会议参考 · 选中文本带到右侧核对','Select text to check it alongside your draft')}</small>`+
    (rows.length?rows.map(x=>`<article>
      <header translate="no"><b>${esc(x.author||srcKind(x.platform,x.kind))}</b>
        <small>${esc(meetTime(x.time))}</small><span>${wxEmo(esc(meetSourceName(x)))}</span></header>
      <p tabindex="0" translate="no">${wxEmo(esc(ndsOriginalText(x)))}</p>
      <button type="button" class="nds-link">${ndsIcon('quote')}<span></span></button></article>`).join(''):
      `<p>${W('当前没有可引用的原话','No sources to quote here yet')}</p>`);
  cards.querySelectorAll('article').forEach((node,i)=>{
    const body=node.querySelector('p');
    const pick=(part='')=>{
      if(!ndsMiniLive(m)||meetingBoard!==d||rows!==d.sources)return;
      clearTimeout(m.timer);
      $('ndsMeetQuery').value=m.q='';
      m.results=rows;ndsMiniPick(i,part);
    };
    const mark=()=>{const part=ndsSelection(body,rows[i]);if(part)pick(part);};
    body.onpointerup=mark;
    body.onkeyup=e=>{if(e.shiftKey&&e.key.startsWith('Arrow'))mark();};
    node.querySelector('button').onclick=()=>pick();
  });
  cards.scrollTop=top;
}
function meetActive(m){
  const d=meetingBoard;if(!d?.sources)return;
  $('meetCards').querySelectorAll('article').forEach((node,i)=>{
    const selected=!!m.hit&&kpIdentity(d.sources[i])===kpIdentity(m.hit);
    node.querySelector('button span').textContent=selected?W('重新选取整条','Select full source'):W('在小窗核对','Check in mini window');
    node.dataset.current=String(selected);
  });
}
