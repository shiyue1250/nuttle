let forwardDesk=null;
function ffLive(d){
  return !!d&&d===forwardDesk&&d.gen===teamPageGeneration&&(d.overlay||resumeAllowed())&&
    d.ns===teamPageScope?.namespace&&d.epoch===teamPageScope?.epoch&&
    (d.overlay?dlgRec.open&&wxShown():view==='pr');
}
function ffClose(){
  const d=forwardDesk;
  if(!d)return;
  forwardDesk=null;
  clearTimeout(d.timer);
  if(d.overlay&&dlgRec.open)dlgRec.close();
  const pane=$('ffThread');pane.replaceChildren();pane.inert=false;pane.hidden=true;
  if(d.overlay)$('page-pr').prepend(pane);
  if(!d.overlay&&view==='pr')ndsTrailSync();
}
function ffCall(d,action,args={}){
  if(!ffLive(d))throw Error(W('工作区已变化','Workspace changed'));
  return postJ('/api/bot/desk',{action:'forward.'+action,namespace:d.ns,epoch:d.epoch,...args});
}
function ffRoot(overlay=false){
  if(!overlay)mdvClose();
  ffClose();
  const d=forwardDesk={overlay,gen:teamPageGeneration,ns:teamPageScope?.namespace,epoch:teamPageScope?.epoch,
    levels:[],person:'',topic:'',confirm:false,seq:0,list:[],filter:'',loaded:0};
  if(overlay){dlgRec.append($('ffThread'));dlgRec.showModal();}
  $('ffThread').hidden=false;
  $('ffThread').innerHTML=`<header id="ffHead" class="sub-hd" data-bar></header><div id="ffStream" tabindex="0"></div><footer id="ffFoot"></footer>`;
  if(!overlay)ndsTrailSync();
  return d;
}
function ffLabelTime(t){
  if(!t||!Number.isFinite(+t))return W('时间缺失','Time unavailable');
  const today=new Date();today.setHours(0,0,0,0);
  const yesterday=new Date(today);yesterday.setDate(yesterday.getDate()-1);
  const ms=t*1000;
  if(ms>=today.getTime()&&ms<today.getTime()+86400000)return W('今天 ','Today ')+briefTime(t,'local',true);
  if(ms>=yesterday.getTime()&&ms<today.getTime())return W('昨天 ','Yesterday ')+briefTime(t,'local',true);
  return thTime(t);
}
function ffExitButton(){
  return `<button class="nds-icon" type="button" aria-label="${W('关闭','Close')}" onclick="ffClose()">${ndsIcon('close')}</button>`;
}
function ffEmpty(d,message,retry){
  if(!ffLive(d))return;
  $('ffHead').innerHTML=deskBar(W('合并转发','Forwarded chats'),d.overlay?ffExitButton():'');
  $('ffStream').innerHTML=`<div class="nds-empty" role="status">${ndsIcon('chat')}<strong>${esc(message)}</strong>
    ${retry?pubButton(W('重新读取','Reload'),'ffEnter()','ghost-pill','reset'):''}
    ${pubButton(W('来源','Sources'),"srcOpen()",'btn-ok','database')}</div>`;
  $('ffFoot').replaceChildren();
}
async function ffEnter(target=null){
  if(!resumeAllowed())return;
  const origin=forwardDesk?.origin||view;
  if(view!=='pr')tab('pr');
  if(view!=='pr')return;
  if(!teamPageScope)await teamScopeReady();
  if(!teamPageScope||!resumeAllowed()||view!=='pr')return;
  const d=ffRoot();d.origin=origin;
  $('ffStream').innerHTML=`<div class="nds-empty" role="status">${W('正在读取群聊…','Opening group…')}</div>`;
  if(target)return ffRead(d,target);
  try{
    const result=await ffCall(d,'list');
    if(!ffLive(d)||d.seq)return;
    d.list=result.items;d.more=result.more;
    if(!result.items.length)return ffEmpty(d,W('暂无已记录的群聊','No recorded groups yet'),false);
    await ffRead(d,result.items[0]);
  }catch(e){ffEmpty(d,e.message,true);}
}
async function ffRead(d,group,offset=0){
  if(!ffLive(d))return;
  const seq=++d.seq;
  const {platform,chat}=group;
  try{
    const r=await ffCall(d,'read',{platform,chat,offset});
    if(!ffLive(d)||seq!==d.seq)return;
    const top=$('ffStream').scrollTop,old=$('ffStream').scrollHeight;
    const root={title:r.title,from:platform==='wechat-chat'?W('微信 · 导入群聊','WeChat · Imported group'):W('微信 · 群聊','WeChat · Group'),items:r.items};
    if(offset&&d.room?.room===r.room){
      const ids=new Set(d.levels[0].items.map(x=>x.id));
      root.items=[...r.items.filter(x=>!ids.has(x.id)),...d.levels[0].items];
    }else{
      d.topic=r.terms.find(t=>t.type==='topic')?.name||root.items.map(x=>(x.text||'').match(/#([^#\s]{1,40})#?/)?.[1]).find(Boolean)||'';
    }
    d.room=r;d.loaded=offset+r.items.length;d.levels=[root];d.choosing=false;
    ffRender(d);
    if(offset)$('ffStream').scrollTop=top+$('ffStream').scrollHeight-old;
    else{
      // 没指定哪一条：直接到最近一条转发；这一页没有转发就停在最新消息
      const i=group.mid?root.items.findIndex(m=>m.id===group.mid):root.items.findLastIndex(m=>m?.record?.length);
      if(i>=0)ffJump(i);
      else if(group.mid)toast(W('本页没有该记录，可查看更早消息','Check earlier messages for this record'));
      else $('ffStream').scrollTop=$('ffStream').scrollHeight;
    }
  }catch(e){if(ffLive(d)&&seq===d.seq)ffEmpty(d,e.message,true);}
}
function ffChoose(){
  const d=forwardDesk;
  if(!ffLive(d)||d.overlay||d.busy)return;
  d.levels[0].top=$('ffStream').scrollTop;d.choosing=true;
  $('ffHead').innerHTML=deskBar(W('选择群聊','Select a group'),`<input type="search" id="ffSearch" autocomplete="off" maxlength="80" placeholder="${W('搜索已记录的群聊','Search recorded groups')}" oninput="ffFilter(this.value)">`);
  $('ffFoot').replaceChildren();
  $('ffSearch').focus();ffFilter('');
}
function ffFilter(q,more=false){
  const d=forwardDesk;if(!ffLive(d)||!d.choosing)return;
  const seq=++d.seq;
  clearTimeout(d.timer);
  d.timer=setTimeout(async()=>{
    try{
      const r=await ffCall(d,'list',{q,offset:more?d.list.length:0});
      if(!ffLive(d)||!d.choosing||seq!==d.seq)return;
      d.list=more?[...d.list,...r.items]:r.items;
      const stream=$('ffStream'),top=more?stream.scrollTop:0;
      stream.innerHTML=d.list.length?d.list.map((g,i)=>`<button type="button" class="ff-into ff-group" onclick="ffRead(forwardDesk,forwardDesk.list[${i}])">
        ${ndsIcon(g.expanded?'talks':'chat')}<span><b translate="no">${esc(g.title)}</b>
        <small>${esc([g.expanded?W('含转发','Forwarded messages'):'',ffLabelTime(g.time),W(g.count+' 条消息',g.count+' messages')].filter(Boolean).join(' · '))}</small></span>
        ${ndsIcon('next')}</button>`).join('')+ (r.more?pubButton(W('查看更多','More'),"ffFilter($('ffSearch').value,true)",'nds-link'):''):
        `<p role="status">${W('未找到群聊','No groups found')}</p>`;
      stream.scrollTop=top;
    }catch(e){if(ffLive(d)&&seq===d.seq)errIn($('ffStream'),e.message);}
  },q?180:0);
}
function ffBack(){
  const d=forwardDesk;if(!ffLive(d)||d.busy)return;
  ++d.seq;
  if(d.choosing)d.choosing=false;
  else if(d.levels.length>1)d.levels.pop();
  else{ffClose();if(d.origin&&d.origin!=='pr')tab(d.origin);return;}
  ffRender(d);
}
function ffJump(i){
  const el=$('ffStream')?.querySelector('[data-index="'+i+'"]');
  if(!el)return;
  el.scrollIntoView({block:'center'});el.focus({preventScroll:true});
  el.classList.add('ff-focus');setTimeout(()=>el.classList.remove('ff-focus'),1500);
}
function ffInto(i){
  const d=forwardDesk;if(!ffLive(d)||d.busy)return;
  const level=d.levels.at(-1),m=level.items[i];
  if(!Array.isArray(m?.record))return;
  level.top=$('ffStream').scrollTop;level.index=i;
  d.levels.push({title:recTitle(m),from:ffSender(m)+' · '+ffLabelTime(m.time),items:m.record});
  ffRender(d);
}
const ffSender=m=>m.from?m.from+W('转发',' forwarded'):W('转发者缺失','Unknown sender');
function ffRender(d){
  if(!ffLive(d))return;
  const level=d.levels.at(-1),depth=d.levels.length-1+(d.overlay?1:0);
  d.person='';d.confirm=false;d.choosing=false;
  const prev=d.overlay&&d.levels.length>1?`<button class="nds-icon" type="button" title="${W('返回上一层','Previous level')}" aria-label="${W('返回上一层','Previous level')}" onclick="ffBack()">${ndsIcon('back')}</button>`:'';
  $('ffHead').innerHTML=`<div class="sub-hd-l">${prev}${!depth?`<button class="ff-title" type="button" title="${W('切换群聊','Choose a group')}" onclick="ffChoose()"><span translate="no">${esc(level.title)}</span>${ndsIcon('down')}</button>`:
    `<h2 class="sub-title" translate="no">${esc(level.title)}</h2>`}<span class="num">${esc(level.from)}</span></div><div class="sub-hd-r">${d.overlay?ffExitButton():''}</div>`;
  const ids=new Map(level.items.map((x,i)=>[x?.id,i]).filter(([id])=>id));
  const list=level.items.map((x,i)=>{
    if(!x||!x.text&&!x.record?.length)return `<p class="ff-missing">${W('此条原文缺失，作者与内容无法核实','Original missing. Author and content cannot be verified.')}</p>`;
    const author=x.from||W('作者缺失','Unknown author'),title=x.text||'';
    const nested=Array.isArray(x.record)&&x.record.length;
    const marker=title.indexOf('[聊天记录]');
    const body=nested?marker>=0?title.slice(0,marker).trim():title===recTitle(x)?'':title:title;   // 卡片上已经有标题，不再写一遍
    const q=x.quote,idx=q?.id?ids.get(q.id):undefined;
    const quote=q?.text?`<button type="button" class="ff-quote" translate="no" ${idx===undefined?'disabled':`onclick="ffJump(${idx})"`}>${wxEmo(esc([q.from,q.text].filter(Boolean).join(' · ')))}</button>`:'';
    const missing=!nested&&marker===0?`<small class="ff-missing">${W('仅保留了转发文字，原始层级缺失','Only saved text is available')}</small>`:'';
    return `<article data-index="${i}" tabindex="-1">
      <button type="button" class="ff-meta" ${!x.from||!d.room?'disabled':`onclick="ffMember(${i})"`}>
       <b translate="no">${esc(author)}</b>${esc(ffLabelTime(x.time))}${ndsIcon('person')}
       ${x.labels?.length?`<span class="ff-tag">${W('已关注','Following')} · ${esc(x.labels.join('、'))}</span>`:''}</button>
      ${body?`<p translate="no">${wxEmo(esc(body))}${quote}</p>`:quote}
      ${nested?`<button type="button" class="ff-into" onclick="ffInto(${i})">
        ${ndsIcon('talks')}<span><b translate="no">${esc(recTitle(x))}</b><small>${W(nested+' 条消息',nested+' messages')} · ${esc(ffSender(x))}</small></span>${ndsIcon('next')}</button>`:''}
      ${missing}</article>`;
  });
  const stream=$('ffStream');
  stream.innerHTML=(!depth&&d.room?.more?pubButton(W('更早的消息','Older messages'),'ffRead(forwardDesk,forwardDesk.room,forwardDesk.loaded)','nds-link','up'):'')+
    (list.join('')||`<p class="ff-missing">${W('群聊中没有可读取的消息','No messages are available')}</p>`);
  ffFooter(d);
  stream.scrollTop=level.top||0;
  if(level.index!=null)stream.querySelector('[data-index="'+level.index+'"] .ff-into')?.focus({preventScroll:true});
}
function ffMember(i){
  const d=forwardDesk;if(!ffLive(d)||d.busy||!d.room)return;
  d.person=d.levels.at(-1).items[i].from;d.confirm=false;ffFooter(d);
}
function ffTopics(){
  const d=forwardDesk;if(!ffLive(d)||d.busy||!d.room)return;
  if(d.person||d.confirm){d.person='';d.confirm=false;return ffFooter(d);}
  const f=$('ffFoot'),terms=d.room.terms;
  f.innerHTML=`<form class="ff-line"><input class="grow" type="text" required maxlength="80" placeholder="${W('输入要关注的话题','Topic to follow')}" value="${esc(d.topic)}">
    ${pubButton(W('取消','Cancel'),'ffFooter(forwardDesk)','nds-link')}<button class="btn-ok" type="submit">${W('下一步','Next')}</button></form>
    ${terms.length?`<div class="ff-line ff-labels">${terms.map((t,i)=>`<button class="ghost-pill" type="button" onclick="ffTerm(${i})">
      ${t.type==='author'?ndsIcon('person'):'#'}${esc(t.name)}</button>`).join('')}</div>`:''}`;
  const box=f.querySelector('input');box.focus();box.select();
  f.querySelector('form').onsubmit=e=>{
    e.preventDefault();if(!box.value.trim()||!ffLive(d))return;
    d.topic=box.value.trim();d.person='';
    d.confirm=!terms.some(t=>t.name===d.topic&&t.type==='topic');ffFooter(d);
  };
}
function ffTerm(i){
  const d=forwardDesk;if(!ffLive(d)||d.busy)return;
  const item=d.room.terms[i];
  if(item.type==='author')d.person=item.name;
  else {d.person='';d.topic=item.name;}
  d.confirm=false;ffFooter(d);
}
function ffFooter(d){
  if(!ffLive(d))return;
  const target=d.person||d.topic||'',name=d.person?'author':'topic';
  const on=d.room?.terms.some(x=>x.type===name&&x.name===target);
  const next=on?W('取消关注','Unfollow'):d.person?W('关注成员','Follow member'):W('关注话题','Follow topic');
  const mini=pubButton(W('会中小窗','Mini window'),'ffMini()','nds-link','up');
  $('ffFoot').innerHTML=d.confirm?`<div class="ff-line"><div class="grow">
    <b>${W('关注','Follow ')}${esc(target)}?</b>
    <small>${d.person?W('只标记此群今后收到的该成员消息，按显示名匹配，不补采历史或私聊','Only future messages with this display name in this group'):
    W('只标记此群今后收到的相关消息，不补采历史或私聊','Only future matches in this group. No private chats or history.')}</small></div>
    ${pubButton(W('取消','Cancel'),"forwardDesk.confirm=false;ffFooter(forwardDesk)",'nds-link')}
    ${pubButton(W('确认关注','Confirm'),'ffWatch(true)','btn-ok')}</div>`:
    `<div class="ff-line">${d.room?`<button class="nds-link" type="button" onclick="ffTopics()"># ${esc(d.topic||W('选择话题','Choose topic'))}</button>
       ${d.person?`<b translate="no">${esc(d.person)}</b>`:''}<span class="grow"></span>
       ${pubButton(next,on?'ffWatch(false)':target?'forwardDesk.confirm=true;ffFooter(forwardDesk)':'ffTopics()','ghost-pill')}`:
       `<span class="grow">${esc(d.roomError||W('转发原文','Forwarded messages'))}</span>`}${mini}</div>`;
}
async function ffWatch(on){
  const d=forwardDesk;if(!ffLive(d)||!d.room||d.busy)return;
  const r=d.room;
  d.busy=true;$('ffThread').inert=true;
  try{
    const {platform,chat,room,revision}=r;
    const result=await ffCall(d,'watch',{platform,chat,room,revision,type:d.person?'author':'topic',name:d.person||d.topic,on,approved:true});
    if(!ffLive(d))return;
    r.revision=result.rev;r.terms=result.terms;
    d.confirm=false;
    if(!on){
      for(const row of d.levels[0].items){
        if(row?.labels)row.labels=row.labels.filter(n=>r.terms.some(t=>t.name===n));
      }
      if(!d.overlay&&d.levels.length===1){
        const name=d.person;d.levels[0].top=$('ffStream').scrollTop;ffRender(d);d.person=name;
      }
    }
    ffFooter(d);toast(on?W('将标记本群的新消息','New matches will be marked'):W('已取消关注','Unfollowed'));
  }catch(e){if(ffLive(d))toast(e.message);}
  finally{d.busy=false;if(d===forwardDesk)$('ffThread').inert=false;}
}
function ffMini(){
  const d=forwardDesk;if(!ffLive(d)||d.busy)return;
  if(d.overlay)ffClose();
  if(d.room)meetBoardOpen(d.room);
}
async function recOpen(m){
  if(!m||!Array.isArray(m.record))return;
  const d=ffRoot(true);
  d.levels=[{title:recTitle(m),from:ffSender(m)+' · '+ffLabelTime(m.ts),items:m.record}];
  ffRender(d);
  if(wxRemote||!wxConvoU?.endsWith('@chatroom')||!d.ns||!ffLive(d))return;
  try{
    const r=await ffCall(d,'read',{platform:'wechat-local',chat:wxConvoU});
    if(!ffLive(d)||r.chat!==wxConvoU)return;
    d.room=r;d.topic=r.terms.find(t=>t.type==='topic')?.name||'';
    ffRender(d);
  }catch(e){
    if(ffLive(d)){d.roomError=e.message;ffFooter(d);}
  }
}
dlgRec.addEventListener('cancel',e=>{if(forwardDesk?.overlay&&forwardDesk.levels.length>1){e.preventDefault();ffBack();}});
dlgRec.addEventListener('close',()=>{if(forwardDesk?.overlay&&!dlgRec.open)ffClose();});
