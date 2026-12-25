// Storyboard mode reads the edited transcript and references the original shot
// index. A partial edit has a different storage key from the full sequence.
let ndsShots=null;
function ndsShotPanel(rows,q,res){
  if(!rows.length)return `<div class="l2-panel-hd">${W('镜头清单','Shot list')}</div>`;
  const beats=sb.v.items.filter(x=>x.recipe==='shots'&&x.type==='beat'&&x.at?.shot&&x.fields?.role);
  const group=new Map(beats.map((b,i)=>[b.at.shot,{b,i}]));
  const enabled=!!(sb.v.shots?.length&&(sb.v.shot_revision||res?.file_url)&&resumeAllowed()&&teamPageScope);
  return `<div class="nds-shot-mode">
    <b>${W('镜头清单','Shot list')}</b>
    ${beats.length?`<div class="seg-pill" id="ndsShotGroup"><button class="act" aria-pressed="true" onclick="ndsGroupShots(false)">${W('按节拍','By beat')}</button><button aria-pressed="false" onclick="ndsGroupShots(true)">${W('仅镜头','Shots only')}</button></div>`:`<span class="nds-shot-total">${rows.length}</span>`}
    <button class="nds-link nds-find-shot" type="button" aria-expanded="false" aria-label="${W('搜索镜头','Find shot')}" onclick="ndsFindShot(this)">${ndsIcon('search')}</button>
    <button class="nds-link nds-back-shots" onclick="ndsShotView(false)">${W('返回清单','Back to list')}</button>
    <input class="pj-search" type="search" id="ndsShotQuery" placeholder="${W('搜索台词、画面','Find dialogue or visuals')}" aria-label="${W('搜索镜头','Find shot')}" oninput="ndsShotFilter()"></div>
    <div id="ndsShotRail" class="pane-scroll">${rows.map((x,i)=>{
      const name=x.fields.line||x.fields.visual||x.fields.role||L([`镜头 ${i+1}`,`Shot ${i+1}`]);
      const g=group.get(x.at.shot);
      const head=g?`<h4 class="nds-beat" translate="no">${String(g.i+1).padStart(2,'0')}　${esc(g.b.fields.role)}</h4>`:'';
      return `${head}<div class="nds-shot-row"><button type="button" data-shot="${i}" onclick="ndsGoShot(${i})" title="${esc(name)}">
       <img src="/api/parts/frame?${esc(String(q))}&amp;n=${+x.at.shot}" alt="" loading="lazy">
       <span><time>${fmtDur(x.at.t0)} · ${esc(x.fields.role||L([`镜头 ${i+1}`,`Shot ${i+1}`]))}</time><strong translate="no">${esc(name)}</strong></span></button>
       ${enabled?`<input type="checkbox" data-pick="${i}" aria-label="${W('选择镜头','Select shot')} ${i+1}" onchange="ndsPickShot()">`:''}</div>`;
    }).join('')}<p class="nds-empty" hidden>${W('没有匹配的镜头','No matching shots')}</p></div>
    ${enabled?`<div class="nds-shot-actions"><span id="ndsPickedShots" aria-live="polite"></span>
      <button class="nds-link" type="button" id="ndsClearShots" onclick="ndsClearShots()">${W('清空选择','Clear')}</button>
      <button type="button" class="btn-ok" id="ndsEditShots" disabled onclick="ndsEditShots()">${W('带入分镜','Edit selection')} ${ndsIcon('arrow')}</button></div>`:''}`;
}
function ndsShotView(table){
  const el=$('ndsStoryboard');
  if(!el)return;
  el.classList.toggle('nds-table',!!table);
  if(!table)ndsShots?.buttons[ndsShots.current]?.scrollIntoView({block:'nearest'});
}
function ndsShotPlayer(state){
  const v=state.video;
  if(!v)return;
  const bar=document.createElement('div');
  bar.className='nds-shot-transport';
  bar.innerHTML=`<button type="button" class="nds-icon" data-player="toggle"></button>
    <time></time><input type="range" min="0" step="0.05" value="0" disabled aria-label="${W('播放进度','Playback position')}"><time></time>
    <button type="button" class="nds-icon" data-player="audio"></button>
    <button type="button" class="nds-icon" data-player="full" aria-label="${W('全屏','Full screen')}">${ndsIcon('expand')}</button>`;
  const [toggle,audio,full]=bar.querySelectorAll('button');
  const [now,total]=bar.querySelectorAll('time'),seek=bar.querySelector('input');
  const duration=()=>Number.isFinite(v.duration)&&v.duration>0?v.duration:0;
  const clock=t=>fmtDur(t).padStart(5,'0');
  const paint=()=>{
    const end=duration(),pos=v.currentTime||0;
    now.textContent=clock(pos);
    total.textContent=end?clock(end):'--:--';
    seek.disabled=!end;
    seek.max=end||1;seek.value=pos;
    seek.setAttribute('aria-valuetext',clock(pos)+' / '+total.textContent);
  };
  const buttons=()=>{
    toggle.innerHTML=ndsIcon(v.paused?'play':'pause');
    audio.innerHTML=ndsIcon(v.muted?'muted':'audio');
    ndsLabel(toggle,v.paused?W('播放','Play'):W('暂停','Pause'));
    ndsLabel(audio,v.muted?W('打开声音','Unmute'):W('静音','Mute'));
    full.disabled=!v.requestFullscreen;
  };
  const abort=new AbortController(),opt={signal:abort.signal};
  state.removePlayer=()=>{abort.abort();bar.remove();v.controls=true;};
  toggle.onclick=()=>ndsTogglePlayback(v);
  audio.onclick=()=>{v.muted=!v.muted;};
  full.onclick=()=>ndsFullscreen(v);
  seek.oninput=()=>{if(duration())v.currentTime=Math.min(+seek.value,duration());};
  v.addEventListener('click',toggle.onclick,opt);
  for(const ev of ['loadedmetadata','durationchange','timeupdate','seeked'])v.addEventListener(ev,paint,opt);
  for(const ev of ['play','pause','volumechange'])v.addEventListener(ev,buttons,opt);
  v.addEventListener('error',()=>{state.removePlayer();},opt);
  if(v.error)return state.removePlayer();
  v.controls=false;v.after(bar);paint();buttons();
}
function ndsReleaseShots(){
  if(ndsShots?.video){
    ndsShots.removePlayer?.();
    ndsShots.video.removeEventListener('timeupdate',ndsShots.time);
    ndsShots.video.pause();
  }
  ndsShots=null;
}
function ndsMountShots(rows){
  const rail=$('ndsShotRail');
  if(!rail||!rows.length){ndsReleaseShots();return;}
  if(ndsShots?.rail===rail&&ndsShots.owner===sb)return;
  const prev=ndsShots, same=prev?.owner===sb&&prev.signature===sbCutSignature(sb.v.shots);
  const previous=same&&prev.rail.closest('#ndsStoryboard');
  const table=previous&&previous.classList.contains('nds-table');
  const query=previous?.querySelector?.('#ndsShotQuery')?.value;
  const flat=same&&prev.rail.classList.contains('flat');
  const selected=same?[...prev.rail.querySelectorAll('[data-pick]:checked')].map(el=>+el.dataset.pick):[];
  ndsReleaseShots();
  const state=ndsShots={owner:sb,signature:sbCutSignature(sb.v.shots),rows,rail,video:$('sbVid'),current:-1,buttons:[...rail.querySelectorAll('[data-shot]')]};
  for(const i of selected){const el=rail.querySelector('[data-pick="'+i+'"]');if(el)el.checked=true;}
  state.time=()=>{
    if(ndsShots!==state)return;
    const now=state.video?.currentTime||0;
    const idx=rows.findIndex(x=>now>=x.at.t0&&now<x.at.t1);
    if(idx>=0&&state.current!==idx)ndsMarkShot(idx);
  };
  state.video?.addEventListener('timeupdate',state.time);
  ndsShotPlayer(state);
  if(flat)ndsGroupShots(true);
  if(query){rail.parentElement.querySelector('.nds-find-shot').setAttribute('aria-expanded','true');$('ndsShotQuery').value=query;ndsShotFilter();}
  ndsShotView(table);ndsMarkShot(same?prev.current:0);ndsPickShot();
}
function ndsMarkShot(i){
  const state=ndsShots;
  if(!state?.buttons[i])return;
  state.buttons[state.current]?.removeAttribute('aria-current');
  state.current=i;
  const el=state.buttons[i];
  const row=state.rows[i];
  $('ndsShotStamp').textContent=(row.fields.line?W('原话','Dialogue'):W('镜头','Shot'))+' · '+fmtDur(row.at.t0);
  $('ndsShotLine').textContent=row.fields.line||row.fields.visual||row.fields.role||W('暂无台词','No dialogue');
  $('ndsShotStamp').parentElement.hidden=false;
  el.setAttribute('aria-current','true');
  if(!state.rail.matches(':hover,:focus-within')&&el.offsetWidth)el.scrollIntoView({block:'nearest'});
}
function ndsGoShot(i){
  if(ndsShots?.owner!==sb||view!=='sb'||!ndsShots.rows[i])return;
  ndsMarkShot(i);
  if(ndsShots.video)sbSeek(ndsShots.rows[i].at.t0);
  else{
    const blank=document.querySelector('#ndsStoryboard .sb-novid');
    if(blank){const image=ndsShots.buttons[i].querySelector('img').cloneNode();image.alt=ndsShots.buttons[i].textContent.trim();blank.replaceChildren(image);}
  }
}
function ndsFindShot(button){
  const on=button.getAttribute('aria-expanded')!=='true';
  button.setAttribute('aria-expanded',String(on));
  if(on)$('ndsShotQuery').focus();
  else{$('ndsShotQuery').value='';ndsShotFilter();}
}
function ndsGroupShots(flat){
  $('ndsShotRail').classList.toggle('flat',flat);
  $('ndsShotGroup')?.querySelectorAll('button').forEach((btn,i)=>{
    const on=!!i===flat;btn.classList.toggle('act',on);btn.setAttribute('aria-pressed',String(on));
  });
}
function ndsShotFilter(){
  if(!ndsShots)return;
  const term=$('ndsShotQuery').value.trim().toLowerCase();
  const {rail,rows,buttons}=ndsShots;
  buttons.forEach((el,i)=>{el.parentElement.hidden=!!term&&!Object.values(rows[i].fields).join(' ').toLowerCase().includes(term);});
  let matched=false;
  for(const node of Array.from(rail.children).reverse()){
    if(node.classList.contains('nds-shot-row'))matched=matched||!node.hidden;
    else if(node.classList.contains('nds-beat')){node.hidden=!matched;matched=false;}
  }
  rail.querySelector('p.nds-empty').hidden=buttons.some(el=>!el.parentElement.hidden);
}
function ndsSelectedShots(){
  return ndsShots?.owner===sb?[...ndsShots.rail.querySelectorAll('[data-pick]:checked')].map(el=>+el.dataset.pick):[];
}
function ndsPickShot(){
  if(!$('ndsPickedShots'))return;
  const ids=ndsSelectedShots(),n=ids.length;
  const total=ids.reduce((t,i)=>t+Math.max(0,sb.v.shots[i].t1-sb.v.shots[i].t0),0);
  $('ndsPickedShots').textContent=L([`已选 ${n} 镜 · ${fmtDur(total)}`,`${n} shots · ${fmtDur(total)}`]);
  $('ndsClearShots').disabled=!n;$('ndsEditShots').disabled=!n;
}
function ndsClearShots(){
  ndsShots?.rail.querySelectorAll('[data-pick]').forEach(el=>el.checked=false);ndsPickShot();
}
function ndsEditShots(){
  const ids=ndsSelectedShots();
  if(!ids.length||view!=='sb'||!ndsShots||ndsShots.signature!==sbCutSignature(sb.v.shots))return;
  sbCutOpen(ids);
}
