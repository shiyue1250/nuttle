// First use is opt-out per space. The starter page contains no customer records.
let ndsWelcomeRequested=false,ndsSkippedSpace=null;
function ndsWelcomeKey(){return teamPageScope?resumeKey('workbenchStarted'):'';}
function ndsWelcomeEligible(){
  const key=ndsWelcomeKey();
  if(!key||!resumeAllowed()||smp||demo?.on||fcMQ.matches||view!=='ov'||nw.sub)return false;
  if(ndsWelcomeRequested)return true;
  if(!state?.stats||!home||state.guide?.hide_list||state.use?.bot_asked||state.use?.llm||state.stats.raw!==0||
    state.stats.entities!==0||ndsSkippedSpace===key||!nw.pieces||nw.pieces.length||
    !fuData||fuData?.items?.length||fuData?.projects?.length||nw.ag?.sessions?.length||nw.ag?.projects?.length)return false;
  try{return !localStorage.getItem(key)&&!chatDraft(CHAT.bc.dk())&&!localStorage.getItem(CHAT.bc.dk()+':media');}
  catch{return false;}
}
function ndsWelcomePaint(){
  const area=$('ndsStartPage'),on=ndsWelcomeEligible();
  area.hidden=!on;$('nwHome').classList.toggle('nds-first',on);
  if(!on)return;
  const jump=(kind,glyph,title,sub)=>`<button type="button" onclick="ndsStart('${kind}',this)">
    <i>${ndsIcon(glyph)}</i><span><b>${title}</b><small>${sub}</small></span>${ndsIcon('next')}</button>`;
  put(area,`<div class="nds-welcome-top"><h1>${W('此刻','Now')}</h1>
     <button type="button" class="nds-link" onclick="ndsStart('skip',this)">${W('先去工作台','Go to workbench')} ${ndsIcon('arrow')}</button></div>
    <div class="nds-welcome-main"><section><div class="nds-intro">
      <div><img src="${esc(document.querySelector('.brand .mark').src)}" width="32" height="32" alt="">${W('你好，我是囤囤鼠','Hi, I’m Nuttle')}</div>
      <h2>${W('从一条消息开始','Start with a message')}</h2>
      <p>${W('选择一条消息整理成笔记，之后可从笔记返回原话','Turn a message into a note; you can return to the source from the note')}</p>
      <div class="nds-intro-actions">
        <button class="btn-ok" type="button" onclick="ndsStart('connect',this)">${ndsIcon('add')} ${W('接入第一个来源','Connect a source')}</button>
        <button class="ghost-pill" type="button" onclick="ndsStart('example',this)">${ndsIcon('play')} ${W('体验示例','Try a sample')}</button>
      </div>
      <small>${W('示例使用虚构消息，退出后会回到你的工作台','The sample uses fictional messages. Exit to return to your workspace.')}</small>
    </div>
    <div class="nds-memo-art" aria-hidden="true"><div class="nds-book-demo">
       <strong>${ndsIcon('book')} ${W('读书会备忘','Book club notes')}</strong>
       <span>${ndsIcon('timer')} ${W('周六　下午三点','Saturday · 3pm')}</span>
       <span>${ndsIcon('users')} ${W('二楼小厅','Upstairs lounge')}</span>
       <span>${ndsIcon('check')} ${W('带一本最近在读的书','Bring a recent read')}</span></div>
       <div class="nds-slip">${W('“周六的读书会改到下午三点…”','“Let’s meet at three on Saturday…”')}</div>
       <svg viewBox="0 0 420 310" fill="none" aria-hidden="true"><g stroke="currentColor" stroke-linecap="round" stroke-width="2">
         <path d="M268 282Q329 264 368 187M314 257Q344 259 361 251M330 240Q330 223 326 209"/>
         <path fill="currentColor" d="M354 211Q352 182 384 164Q384 193 354 211Z"/>
         <path fill="var(--line-2)" d="M330 233Q308 216 322 190Q341 208 330 233Z"/>
         <path fill="var(--brand-soft)" d="M343 230Q379 202 394 215Q376 239 343 230Z"/>
         <path fill="currentColor" d="M336 256Q367 231 385 246Q366 266 336 256Z"/></g></svg>
    </div></section>
    <footer><strong>${W('也可以直接开始','Or start here')}</strong><div>
      ${jump('write','edit',W('写一篇成品','Write a piece'),W('手动记录，无需模型','Write without a model'))}
      ${jump('ask','chat',W('问囤囤鼠 Bot','Ask Nuttle Bot'),W('从一个问题开始','Start a conversation'))}
    </div></footer></div>`);
}
function ndsGoWelcome(){
  ndsWelcomeRequested=true;
  if($('drGuide').open)drClose('drGuide');
  nw.sub='';
  if(view!=='ov')tab('ov');
  nwRender();$('ndsStartPage').querySelector('button')?.focus();
}
function ndsMarkStarted(){
  ndsWelcomeRequested=false;
  const key=ndsWelcomeKey();
  if(key){ndsSkippedSpace=key;try{localStorage.setItem(key,'1');}catch{}}
  ndsWelcomePaint();
}
async function ndsStart(action,btn){
  if(!ndsWelcomeEligible())return;
  clearTimeout(guideStartTimer);
  if(action==='example'){ndsWelcomeRequested=false;gpStart('g4');return;}
  if(action==='write'){
    const generation=teamPageGeneration;
    const t=await askPop(btn,{title:W('成品标题','Piece title'),ok:W('开始写作','Start writing')});
    if(t==null||!ndsWelcomeEligible()||generation!==teamPageGeneration||btn.disabled)return;
    btn.disabled=true;
    try{
      const r=await postJ('/api/pieces',{title:t.trim()||W('未命名','Untitled'),kind:'article'});
      if(!r?.id||generation!==teamPageGeneration||view!=='ov')return;
      ndsMarkStarted();nw.piecesAt=0;pcEdit(r.id);
    }catch(err){if(generation===teamPageGeneration)toast(err.message);}
    finally{btn.disabled=false;}
    return;
  }
  ndsMarkStarted();
  if(action==='connect')srcOpen();
  else if(action==='ask'){tab('bot');btTabSet('chat');}
  else{kpOpen();nwRender();}
}
function ndsGuideProgress(n,total){
  const welcome=$('ndsShowWelcome');
  welcome.hidden=!resumeAllowed()||!!smp||!!demo?.on||fcMQ.matches;
  welcome.textContent=W('查看开始页','Open welcome page');
  $('ndsGuideBar').value=n;$('ndsGuideBar').max=total;
  $('ndsGuideBar').setAttribute('aria-label',W('上手进度','Getting started progress'));
  $('ndsGuideSummary').textContent=W('连接来源后，在「刚记下」选择原话，或先查看示例','Connect a source, then choose an original in Captured, or explore a sample first');
}
