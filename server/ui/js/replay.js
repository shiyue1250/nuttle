// Live sessions and playback use a single position in recording seconds.
let mediaDesk=null;
function mdvLive(d){
  return !!d&&mediaDesk===d&&d.gen===teamPageGeneration&&view==='pr'&&resumeAllowed();
}
function mdvStop(){
  const host=$('mediaDesk');
  if(!host)return;
  for(const el of host.querySelectorAll('video,audio')){
    el.onloadedmetadata=el.ontimeupdate=el.onerror=el.onended=null;
    el.pause();el.removeAttribute('src');el.load();
  }
}
function mdvClose(){
  const d=mediaDesk;if(!d)return;
  mediaDesk=null;clearTimeout(d.filterTimer);mdvStop();
  $('mediaDesk').replaceChildren();$('mediaDesk').hidden=true;
  if(view==='pr')ndsTrailSync();
}
function mdvStart(mode){
  if(!resumeAllowed())return;
  const origin=mediaDesk?.origin||view;
  if(view!=='pr')tab('pr');
  if(view!=='pr')return;
  ffClose();mdvClose();
  const d=mediaDesk={mode,gen:teamPageGeneration,origin,seq:0,searchSeq:0,filter:'',account:'',items:[],history:new Map(),position:0};
  $('mediaDesk').hidden=false;
  $('mediaDesk').innerHTML=`<header id="mdvHead" class="sub-hd" data-bar></header><div id="mdvPair"></div>`;
  ndsTrailSync();
  return d;
}
function mdvBack(){
  const d=mediaDesk;
  if(!mdvLive(d))return;
  if(d.mode==='player'&&d.returnReport){
    mdvStop();
    d.mode='live';d.returnReport=false;
    mdvReportShell(d);mdvList(d);mdvShow(d);
    $('mdvSessions').scrollTop=d.listTop||0;$('mdvReport').scrollTop=d.reportTop||0;
    ndsTrailSync();return;
  }
  const origin=d.origin;
  mdvClose();
  if(origin!=='pr')tab(origin);
}
function mdvHead(d,label,extra='',n=''){
  $('mdvHead').innerHTML=deskBar(esc(label),extra,n);
}
function mdvInfo(el,msg,retry=''){
  if(el)el.innerHTML=`<div class="nds-empty" role="status">${ndsIcon('play')}<strong>${esc(msg)}</strong>${retry}</div>`;
}
const mdvVal=n=>n!==null&&n!==''&&Number.isFinite(+n)&&+n>=0?+n:null;
const mdvClock=s=>{
  const t=Math.max(0,Math.floor(+s||0)),digits=n=>String(n).padStart(2,'0');
  return (t>=3600?digits(Math.floor(t/3600))+':':'')+digits(Math.floor(t/60)%60)+':'+digits(t%60);
};
const mdvNum=n=>n==null?W('未提供','Unavailable'):Number(n).toLocaleString(LANG==='en'?'en-US':'zh-CN');
const mdvKey=g=>JSON.stringify([g.key,g.id]);
const mdvTime=(v,brief=false)=>v?new Date(+v*1000).toLocaleString(LANG==='en'?'en-GB':'zh-CN',
  {month:'short',day:'numeric',...(brief?{}:{hour:'2-digit',minute:'2-digit',hour12:false})}):'—';
const mdvWho=g=>g.author||appOf(g.key,'live').name;
const mdvText=x=>[x?.content,x?.text,x?.message,x?.desc,x?.title].find(t=>typeof t==='string'&&t.trim())||'';
const mdvAuthor=x=>x.author||x.nickname||x.from||x.user_name||'';
const mdvSort=(a,b)=>(a.at??Infinity)-(b.at??Infinity);
const mdvStep=(rows,t)=>{let i=rows.length;while(--i>=0)if(rows[i].at!=null&&rows[i].at<=t+.05)return i;return -1;};
async function mdvReport(group){
  const d=mdvStart('live');if(!d)return;
  mdvReportShell(d);
  await mdvLoadList(d,group);
}
function mdvReportShell(d){
  mdvHead(d,W('直播复盘','Live recap'),'','<span class="num" id="mdvCount"></span>');
  $('mdvPair').className='mdv-report';
  $('mdvPair').innerHTML=`<aside id="mdvPanel" class="mdv-panel"><h3>${W('场次','Sessions')}</h3>
    <nt-select id="mdvAccount" aria-label="${W('直播账号','Host')}" onchange="mdvFilter(true)"></nt-select>
    <input id="mdvQuery" type="search" autocomplete="off" maxlength="120" aria-label="${W('搜索场次','Search sessions')}" value="${esc(d.filter)}"
      placeholder="${W('搜名称或日期，如 1212','Name or date, e.g. 1212')}" oninput="mdvFilter(false)">
    <div id="mdvSessions"></div></aside><section id="mdvReport" class="mdv-panel"></section>`;
  mdvInfo($('mdvReport'),W('正在加载直播记录…','Loading recorded sessions…'));
}
async function mdvLoadList(d,group,more=false){
  if(!mdvLive(d)||d.mode!=='live')return;
  const seq=++d.searchSeq;
  try{
    const r=await req('/api/live/list?desk=1&offset='+(more?d.offset:0)+'&q='+encodeURIComponent(d.filter));
    if(!mdvLive(d)||seq!==d.searchSeq||d.mode!=='live')return;
    if(!Array.isArray(r.items))throw Error(W('暂时无法读取场次','Could not load sessions'));
    d.items=more?[...d.items,...r.items]:r.items;d.more=!!r.more;d.offset=(more?d.offset:0)+r.items.length;
    if(group&&!d.filter&&!d.items.some(x=>mdvKey(x)===mdvKey(group)))d.items.unshift(group);
    if(!d.items.some(x=>mdvWho(x)===d.account))d.account='';
    mdvList(d);
    const next=group?d.items.find(x=>mdvKey(x)===mdvKey(group)):d.items.find(x=>!d.account||mdvWho(x)===d.account);
    if(next&&(!more||!d.session))await mdvSession(d,next);
    else if(!d.items.length){
      ++d.seq;d.session=null;d.record=null;
      mdvInfo($('mdvReport'),d.filter?W('没有匹配的场次','No matching sessions'):W('暂无直播记录','No recorded sessions'),
        d.filter?pubButton(W('清除搜索','Clear search'),'mdvResetQuery()','ghost-pill'):pubButton(W('管理直播来源','Manage sources'),"srcOpen()",'ghost-pill','database'));
    }
  }catch(e){
    if(mdvLive(d)&&seq===d.searchSeq&&d.mode==='live')mdvInfo($('mdvReport'),e.message,pubButton(W('重试','Retry'),'mdvLoadList(mediaDesk)','ghost-pill'));
  }
}
function mdvFilter(account){
  const d=mediaDesk;if(!mdvLive(d)||d.mode!=='live')return;
  clearTimeout(d.filterTimer);
  if(account){
    d.account=$('mdvAccount').value;
    mdvList(d);$('mdvSessions').scrollTop=0;
    const g=d.items.find(x=>!d.account||mdvWho(x)===d.account);if(g)mdvSession(d,g);
  }else{
    d.filter=$('mdvQuery').value.trim();++d.searchSeq;++d.seq;
    d.filterTimer=setTimeout(()=>mdvLoadList(d),180);
  }
}
function mdvResetQuery(){
  $('mdvQuery').value='';mdvFilter(false);
}
function mdvList(d){
  if(!mdvLive(d)||d.mode!=='live')return;
  const sel=$('mdvAccount');
  const hosts=Array.from(new Set(d.items.map(mdvWho)));
  sel.innerHTML=`<option value="">${W('全部账号','All hosts')}</option>`+hosts.map(x=>`<option value="${esc(x)}">${esc(x)}</option>`).join('');
  sel.value=d.account;
  const box=$('mdvSessions'),top=box.scrollTop;
  let count=0;
  box.innerHTML=d.items.map((g,i)=>{
    if(d.account&&mdvWho(g)!==d.account)return '';
    count++;
    const title=g.title||W('未命名直播','Untitled session');
    const peak=+g.peak>0?W('峰值 '+mdvNum(g.peak)+' 人','Peak '+mdvNum(g.peak)):'',
      note=g.expired?W('回放过期','Replay expired'):g.recording?W('记录中','Recording'):'';
    return `<button type="button" class="mdv-session" aria-pressed="${d.session&&mdvKey(g)===mdvKey(d.session)?'true':'false'}" onclick="mdvSession(mediaDesk,mediaDesk.items[${i}])">
      <small translate="no">${esc(mdvTime(g.ts,true))} · ${esc(mdvWho(g))}</small><b translate="no">${esc(title)}</b>
      ${peak||note?`<small>${esc([peak,note].filter(Boolean).join(' · '))}</small>`:''}</button>`;
  }).join('')+(d.more?pubButton(W('更多场次','More sessions'),'mdvLoadList(mediaDesk,null,true)','nds-link'):'');
  box.scrollTop=top;
  if(!count)box.innerHTML=`<p>${W('没有匹配的场次','No matching sessions')}${d.filter?pubButton(W('清除搜索','Clear search'),'mdvResetQuery()','nds-link'):''}</p>`;
  const recent=d.items.length&&d.items.every(x=>x.ts&&Date.now()/1000-x.ts<7*86400);
  $('mdvCount').textContent=(recent?W('最近 7 天 · ','Last 7 days · '):'')+W(count+' 场直播',count+' sessions')+(d.more?' +':'');
}
function mdvRemember(d){
  if(!d.confirmed||!d.session)return;
  d.history.set(mdvKey(d.session),d.confirmed);
}
async function mdvSession(d,g){
  if(!mdvLive(d)||d.mode!=='live'||!g)return;
  mdvRemember(d);
  const seq=++d.seq;
  d.session=g;d.record=null;d.at=undefined;d.confirmed=null;mdvList(d);
  mdvInfo($('mdvReport'),W('正在读取口播和场次数据…','Loading session…'));
  try{
    const record=await mdvGetLive(g);
    if(!mdvLive(d)||d.mode!=='live'||seq!==d.seq)return;
    d.record=record;
    g.author=record.author;g.title=record.title;g.peak=record.peak;
    d.confirmed=d.history.get(mdvKey(g))||null;
    try{d.confirmed=localStorage.getItem(mdvProofKey(record))||d.confirmed;}catch{}
    if(d.confirmed!==record.proof)d.confirmed=null;
    mdvList(d);mdvShow(d);$('mdvReport').scrollTop=0;
  }catch(e){
    if(mdvLive(d)&&seq===d.seq&&d.mode==='live')mdvInfo($('mdvReport'),e.message,pubButton(W('重试','Retry'),'mdvSession(mediaDesk,mediaDesk.session)','ghost-pill'));
  }
}
async function mdvDigest(value){
  if(!crypto?.subtle)return '';
  const data=new TextEncoder().encode(JSON.stringify(value));
  const tag=await crypto.subtle.digest('SHA-256',data);
  return Array.from(new Uint8Array(tag),b=>b.toString(16).padStart(2,'0')).join('');
}
const mdvProofKey=record=>'nds:live-review:'+record.handle;
function mdvPointList(rows,kind){
  return rows.map(x=>({at:mdvVal(x.offset),id:String(x.id||''),who:mdvAuthor(x),text:mdvText(x),
    likes:mdvVal(x.like_count??x.likes??x.digg_count)??0,kind})).filter(x=>x.text).sort(mdvSort);
}
async function mdvGetLive(g){
  const ref={platform:g.key,kind:'live',id:g.id};
  const query='?id='+encodeURIComponent(ref.id);
  const [thread,sum,local]=await Promise.all([
    req('/api/thread?'+new URLSearchParams({...ref,skip:'live_member'})),req('/api/live/summary'+query),req('/api/live/files'+query)
  ]);
  if(thread.id!==ref.id||thread.platform!==g.key||thread.kind!=='live'||!thread.item)
    throw Error(W('无法读取这场直播，需重新选择','This session is unavailable'));
  const info=thread.item,children=kind=>thread.children?.find(x=>x.kind===kind)?.items||[];
  const replay=!!info.replay&&g.key==='wechat-miniapp';
  const spoken=children('live_speech');
  let files=local,archive=false;
  if(replay){
    const alt=await req('/api/live/files'+query+'&replay=1').catch(()=>null);
    if(alt&&(alt.audio||alt.video?.length||(!local.audio&&!local.video?.length&&spoken.some(x=>x.origin==='replay')))){
      files=alt;archive=true;
    }
  }
  const speech=mdvPointList(spoken.filter(x=>archive?x.origin==='replay':x.origin!=='replay'),'speech');
  const comments=mdvPointList(children('live_comment'),'comment');
  const mo=sum?.moments||{},minutes=mo.minutes||[];
  const views=(mo.online||[]).filter(x=>mdvVal(x.offset)!=null&&mdvVal(x.viewers)!=null)
    .map(x=>({at:+x.offset,value:+x.viewers})).sort(mdvSort);
  const top=views.reduce((best,x)=>!best||x.value>best.value?x:best,null);
  const sold=minutes.map(x=>({at:x.m*60,value:(x.sold||[]).reduce((n,s)=>n+(mdvVal(s[1])||0),0)})).filter(x=>x.value>0);
  const best=sold.reduce((a,b)=>!a||b.value>a.value?b:a,null);
  const total=sold.reduce((a,b)=>a+b.value,0);
  const peak=mdvVal(mo.online_max??info.online_max??g.peak);
  const seconds=mdvVal(archive?info.replay?.duration:info.audio_secs)||mdvVal(info.audio_secs)||mdvVal(g.secs)||
    (info.end>info.start?info.end-info.start:0);
  const end=Math.max(1,seconds,speech.at(-1)?.at||0,views.at(-1)?.at||0,comments.at(-1)?.at||0,best?.at||0);
  const script=speech.filter(x=>x.at!=null);
  const points=script.length?script:comments.filter(x=>x.at!=null);
  const quote=top?script[mdvStep(script,top.at)]:null;
  const handle=await mdvDigest([teamPageScope?.namespace,g.key,g.id]);
  const proof=quote&&handle?await mdvDigest([handle,archive,quote.id,quote.at,quote.text,top.at,top.value]):'';
  return {ref,thread,g,live:true,handle,proof,files,archive,recording:!!(info.recording||files.recording),speech,comments,views,top,best,total,
    peak:peak>0?Math.max(peak,top?.value||0):top?.value??null,orders:mdvVal(info.orders),seconds,end,script,points,quote,
    summary:sum?.text||'',title:info.title||g.title||W('直播记录','Live session'),author:info.author||mdvWho(g),
    replayError:info.replay?.error,expires:g.expired||info.replay?.expired};
}
function mdvChart(r){
  if(!r.top)return '';
  const {top,views}=r,peak=Math.max(1,top.value);
  const x=p=>(p.at/r.end*640).toFixed(2),y=p=>(111-p.value/peak*96).toFixed(2);
  const runs=[];
  for(const p of views){
    const prev=runs.at(-1)?.at(-1);
    if(!prev||Math.floor(p.at/60)-Math.floor(prev.at/60)>1)runs.push([]);
    runs.at(-1).push(p);
  }
  const plot=runs.map(points=>{
    const line=points.map(p=>x(p)+','+y(p)).join(' ');
    if(points.length===1)return `<circle cx="${x(points[0])}" cy="${y(points[0])}" r="3" fill="var(--brand)"/>`;
    return `<polygon points="${x(points[0])},111 ${line} ${x(points.at(-1))},111" fill="var(--brand-soft)"/>
       <polyline points="${line}" stroke="var(--brand)" fill="none" vector-effect="non-scaling-stroke" stroke-width="2.5"/>`;
  }).join('');
  const label=mdvClock(top.at)+' · '+W('在线 ','Online ')+mdvNum(top.value);
  return `<div class="mdv-note mdv-plot"><div class="mdv-line"><b class="grow">${W('在线人数','Viewers')}</b>
    ${pubButton(mdvClock(top.at)+' · '+(r.files.audio||r.files.video?.length?W('回听峰值','Replay peak'):W('查峰值口播','Peak speech')),
      'mdvWatch('+top.at+')','nds-link','play')}</div>
    <div class="mdv-chart"><svg viewBox="0 0 640 112" preserveAspectRatio="none" role="img" aria-label="${esc(label)}">
      <path d="M0 19H640 M0 65H640 M0 111H640" stroke="var(--line)" fill="none"/>${plot}
      <path d="M${x(top)} ${y(top)}V111" stroke="var(--brand)" stroke-dasharray="4 4"/></svg>
      <button type="button" style="left:${x(top)/6.4}%;top:${y(top)/1.12}%" aria-label="${esc(label)}" title="${esc(label)}" onclick="mdvWatch(${top.at})"></button>
    </div>
    <div class="mdv-line"><small>00:00</small><small>${mdvClock(r.end/2)}</small><small>${mdvClock(r.end)}</small></div>
    ${runs.length>1?`<small>${W('未采到的时段留空','Gaps indicate missing readings')}</small>`:''}</div>`;
}
function mdvKeyTimes(r){
  const list=r.points;
  if(list.length<=6)return list;
  const keep=new Set([0,list.length-1]);
  for(const t of [r.top?.at,r.best?.at,r.seconds*.25,r.seconds*.5]){
    if(t!=null)keep.add(Math.max(0,mdvStep(list,t)));
  }
  return [...keep].sort((a,b)=>a-b).map(i=>list[i]);
}
function mdvShow(d){
  const r=d.record;
  if(!r||!mdvLive(d))return;
  const peak=r.top?.at||0;
  const verified=!!r.proof&&r.proof===d.confirmed;
  const stat=(label,val)=>`<div><small>${esc(label)}</small><h2>${esc(val)}</h2></div>`;
  const suffix=(n,z,e)=>mdvNum(n)+(n!=null&&(LANG!=='en'||e)?' '+W(z,e):'');
  const sales=r.orders!=null?stat(W('成交订单','Orders'),suffix(r.orders,'单','')):r.total?
    stat(W('记录销量','Recorded sales'),suffix(r.total,'件','units')):'';
  const keyTimes=mdvKeyTimes(r);
  const topIdx=mdvStep(keyTimes,d.at??peak);
  const note=r.recording?W('记录中 · 当前可查 ','Recording · ')+r.speech.length+W(' 段口播',' transcribed'):r.expires?W('回放过期，仅显示已保留的内容','Replay expired. Saved content only.'):
    W('按开播后时间定位','From session start');
  $('mdvReport').innerHTML=`<header class="mdv-line"><div class="grow"><small translate="no">${esc([r.author,mdvTime(r.thread.item.start||r.g.ts)].join(' · '))}</small><h2 translate="no">${esc(r.title)}</h2></div>
      ${pubButton(W('导出与分享','Export & share'),'mdvExport()','ghost-pill','send')}</header>
    <div class="mdv-line mdv-stats">${r.peak!=null?stat(W('在线峰值','Peak viewers'),suffix(r.peak,'人','')):''}${sales}
    ${r.seconds?stat(W('记录时长','Recorded length'),r.seconds%60?mdvClock(r.seconds):Math.floor(r.seconds/60)+W(' 分钟',' min')):''}
    ${r.best?pubButton(mdvClock(r.best.at)+' '+W('销量峰值','Peak sales')+' · '+r.best.value+W(' 件 ↗',' ↗'),'mdvWatch('+r.best.at+')','nds-link'):''}</div>
    ${mdvChart(r)}
    <div class="mdv-line mdv-key"><h3 class="grow">${W('关键时刻','Key moments')}</h3><small>${esc(note)}</small></div>
    ${keyTimes.map((x,i)=>`<button type="button" class="mdv-item" onclick="mdvWatch(${x.at})" aria-pressed="${i===topIdx}">
      <b>${mdvClock(x.at)}</b><span class="grow" translate="no">${wxEmo(esc(x.text))}</span>${ndsIcon(r.expires?'book':'circlePlay')}</button>`).join('')||
      `<p>${esc(r.replayError||W('暂无时间标记，可查看现有回放和评论','No time codes. Check the recording or comments.'))}</p>`}
    <section class="mdv-note"><div class="mdv-line"><b class="grow">${W('复盘结论','Review')}</b>
      ${r.quote?`<span class="mdv-pill">${verified?W('已核对口播','Verified'):W('待核对','To verify')}</span>`:''}</div>
      ${r.summary?`<div class="mdv-md" translate="no">${skMd(r.summary)}</div>`:`<p>${esc(r.quote?W('在线峰值所在口播为「'+r.quote.text+'」','At the online peak · '+r.quote.text):W('此场暂无总结','No saved summary'))}</p>`}
      ${r.quote?`<small>${W('按逐分钟在线人数定位。仅凭峰值无法判断成交原因。','Minute readings do not establish the cause of sales.')}</small>
        ${pubButton(W('核对 ','Check ')+mdvClock(peak)+W(' 原话 ↗',' transcript ↗'),'mdvWatch('+peak+')','nds-link')}`:''}
    </section>
    <div class="mdv-line mdv-report-tools">
      ${pubButton(W('回放与评论','Replay & comments'),'mdvWatch(0)','ghost-pill','play')}
      ${pubButton(W('录制与场次详情','Recording & details'),'mdvOriginal()','nds-link','list')}
      ${pubButton(W('刷新','Refresh'),'mdvSession(mediaDesk,mediaDesk.session)','nds-link','reset')}
    </div>`;
}
function mdvOriginal(){
  const d=mediaDesk;if(!mdvLive(d)||!d.record)return;
  const r=d.record;
  if(!r.ref)return;
  $('mdvVideo')?.pause();
  openThread({...r.ref,inDepth:true},null,()=>mdvLive(d)&&d.record===r);
}
async function mdvExport(){
  const d=mediaDesk,r=d?.record;
  if(!mdvLive(d)||!r?.live||!teamPageScope)return;
  const m=ndsActionStart('media',W('预览可见内容','Visible content'));
  const live=()=>mdvLive(d)&&d.record===r&&ndsActionLive(m);
  const host=$('ndsActionBody'),foot=$('ndsActionTools');
  const {namespace,epoch}=teamPageScope;
  const fetchReport=(format,key)=>postJ('/api/bot/desk',{namespace,epoch,action:'outbox.live',live_id:r.ref.id,platform:r.ref.platform,
    format,key,confirmed:!!key});
  const paint=async format=>{
    host.textContent=W('正在读取…','Loading…');foot.hidden=true;foot.replaceChildren();
    try{
      const report=await fetchReport(format);
      if(!live())return;
      host.innerHTML=`<h3>${esc(report.title)}</h3><div class="mdv-note" translate="no">${esc(report.body)}</div>
        <p>${W('仅导出统计摘要，不含原视频、口播、成员评论与账号。分享前仍需核对项目和可见成员。','Only the measured totals are included. Review the project and its members before sharing.')}</p>
        <label>${W('本机导出格式','Export format')}<nt-select aria-label="${W('导出格式','Format')}">
          ${['PDF','Markdown','TXT'].map(t=>`<option ${format===t?'selected':''}>${t}</option>`).join('')}</nt-select></label>
        <p role="status" id="mdvExportNote"></p>`;
      const choice=host.querySelector('nt-select');choice.onchange=()=>paint(choice.value);
      foot.hidden=false;
      ndsOption(foot,W('取消','Cancel'),ndsActionReset).className='ghost-pill';
      const save=ndsOption(foot,W('导出报告','Export report'),async()=>{
        if(!live())return;
        save.disabled=choice.disabled=share.disabled=true;
        try{
          const data=await fetchReport(format,report.key);
          if(!live())return;
          $('mdvExportNote').textContent=W('已保存至 ','Saved to ')+data.path;
          choice.disabled=share.disabled=false;
        }catch(e){
          if(!live())return;
          choice.disabled=share.disabled=save.disabled=false;errIn($('mdvExportNote'),e.message);
        }
      });
      save.className='ghost-pill';save.id='mdvSaveReport';
      const share=ndsOption(foot,W('分享至项目…','Share to project…'),async()=>{
        if(!live())return;
        share.disabled=save.disabled=choice.disabled=true;
        try{
          const fresh=await fetchReport(format);
          if(!live())return;
          if(fresh.key!==report.key)return paint(format);
          ndsActionReset();
          const gen=teamPageGeneration;
          tmTab='lib';
          await tab('tm');
          if(gen!==teamPageGeneration||view!=='tm')return;
          const t=tmTeam(),projects=t&&tm.signed_in&&tm.realm==='public'?tmStudioProjects(t):[];
          if(!projects?.length)return toast(W('需先进入可写的团队项目。未分享。','Open a writable team project. Nothing shared.'));
          tmTab='lib';tmRender();tmEditMaterial();
          const draft=tmDocDraft;
          if(!tmDocCurrent(draft))return;
          Object.assign(draft,{title:fresh.title,body:fresh.body,project:draft.project||projects[0].obj,
            projectOnly:true,dirty:true});
          tmDocFormShow(draft);$('tmDocOwner').focus();
        }catch(e){
          if(live()){share.disabled=save.disabled=choice.disabled=false;errIn($('mdvExportNote'),e.message);}
          else toast(e.message);
        }
      });
      share.className='btn-ok';share.id='mdvShareReport';
    }catch(e){
      if(live())mdvInfo(host,e.message,pubButton(W('重新读取','Retry'),'mdvExport()','ghost-pill'));
    }
  };
  paint('PDF');
}
const mdvAssetType=path=>{
  const name=String(path||'');
  if(/\.(mp4|m4v|webm|mkv|mov|avi|flv)$/i.test(name))return 'video';
  if(/\.(wav|mp3|aac|m4a|flac|ogg|opus)$/i.test(name))return 'audio';
  if(/\.(png|webp|gif|jpe?g|avif|bmp)$/i.test(name))return 'image';
  return '';
};
const mdvAssetLabel=kind=>({video:W('视频','Video'),audio:W('音频','Audio'),image:W('图片','Images')})[kind];
const mdvFileName=path=>String(path||'').split(/[\\/]/).pop();
function mdvGoodAsset(t){return t.state==='done'&&t.exists&&t.id>0&&!!mdvAssetType(t.path);}
async function mdvPlayer(fileId=0){
  const d=mdvStart('player');if(!d)return;
  mdvHead(d,W('回放与评论','Replay & comments'),pubButton(W('下载任务','Downloads'),"tab('dl')",'ghost-pill','download'));
  $('mdvPair').className='mdv-loading';
  mdvInfo($('mdvPair'),W('正在读取媒体…','Opening media…'));
  try{
    const r=await req('/api/downloads?state=done');
    if(!mdvLive(d))return;
    d.library=(r.items||[]).filter(mdvGoodAsset);
    const file=fileId?d.library.find(x=>x.id===+fileId):d.library.find(x=>mdvAssetType(x.path)==='video')||d.library[0];
    if(file)return await mdvLoadFile(d,file);
    if(!fileId){
      const broadcasts=await req('/api/live/list?desk=1');
      if(!mdvLive(d))return;
      if(broadcasts.items?.length){
        const content=await mdvGetLive(broadcasts.items[0]);
        if(!mdvLive(d))return;
        d.record=content;d.session=content.g;d.items=broadcasts.items;d.offset=d.items.length;d.more=broadcasts.more;
        d.returnReport=true;mdvWatch(0);return;
      }
    }
    mdvInfo($('mdvPair'),W('没有可播放的本机媒体','No local media available'),pubButton(W('下载任务','Downloads'),"tab('dl')",'btn-ok','download'));
  }catch(e){if(mdvLive(d))mdvInfo($('mdvPair'),e.message,pubButton(W('重新读取','Retry'),'mdvPlayer('+Number(fileId)+')','ghost-pill'));}
}
function mdvPickFile(){
  const d=mediaDesk;if(!mdvLive(d))return;
  const m=ndsActionStart('choose',W('切换媒体','Switch media'));
  const host=$('ndsActionBody');
  for(const f of d.library||[]){
    ndsOption(host,ndsIcon(mdvAssetType(f.path)==='image'?'tiles':'play')+`<span><span class="mdv-pick" translate="no">${esc(f.title||mdvFileName(f.path))}</span><small>${esc([fmtBytes(+f.bytes||0),fmtAgo(f.updated||f.created)].join(' · '))}</small></span>`+ndsIcon('next'),()=>{
      if(!mdvLive(d)||!ndsActionLive(m))return;
      ndsActionReset();mdvLoadFile(d,f).catch(e=>{if(mdvLive(d))toast(e.message);});
    });
  }
}
async function mdvLoadFile(d,file){
  const seq=++d.seq;
  const t=file.resource_id?await req('/api/thread?resource='+file.resource_id).catch(()=>null):null;
  if(!mdvLive(d)||seq!==d.seq)return;
  const link='/api/downloads/file?id='+Number(file.id);
  const thread=t?.resource?.id===file.resource_id&&t.resource.file_url===link?t:null;
  const ref=thread?{platform:t.platform,kind:t.kind,id:t.id}:null;
  const parts=ref?await req('/api/parts?'+new URLSearchParams(ref)).catch(()=>null):null;
  if(!mdvLive(d)||seq!==d.seq)return;
  const comments=(thread?.children||[]).filter(c=>c.kind?.includes('comment')).flatMap(c=>c.items||[]);
  const clips=parts?.shots||[],speech=clips.filter(x=>x.speech).map(x=>({at:mdvVal(x.t0),text:x.speech,who:W('作者','Author')}))
    .filter(x=>x.at!=null).sort(mdvSort);
  const images=ref?clips.map((x,i)=>({kind:'image',at:mdvVal(x.t0)||0,name:'shot-'+(i+1)+'.jpg',
    url:'/api/parts/frame?'+new URLSearchParams(ref)+'&n='+(i+1)})):[];
  d.record={thread,ref,file,live:false,title:file.title||thread?.item?.title||mdvFileName(file.path),
    speech,script:speech,comments:mdvPointList(comments,'comment'),end:mdvVal(clips.at(-1)?.t1)||0,images,
    summary:parts?.summary||thread?.item?.summary||'',author:mdvAuthor(thread?.item||{}),link};
  d.session=null;d.returnReport=false;mdvWatch(0);
}
function mdvAssets(r){
  if(!r.live){
    return [{kind:mdvAssetType(r.file.path),url:r.link,name:mdvFileName(r.file.path),at:0},...r.images];
  }
  const suffix='?id='+encodeURIComponent(r.ref.id)+(r.archive?'&replay=1':'');
  const list=(r.files.video||[]).map(v=>({kind:'video',url:'/api/live/video'+suffix+'&n='+Number(v.n),
    at:mdvVal(v.offset)||0,name:'live-'+Number(v.n)+'.mp4'}));
  if(r.files.audio)list.push({kind:'audio',url:'/api/live/audio'+suffix,at:0,name:'live.aac'});
  return list;
}
function mdvWatch(at=0){
  const d=mediaDesk,r=d?.record;
  if(!mdvLive(d)||!r)return;
  if(d.mode==='live'){
    d.listTop=$('mdvSessions').scrollTop;d.reportTop=$('mdvReport').scrollTop;d.returnReport=true;
  }
  mdvStop();d.mode='player';++d.searchSeq;clearTimeout(d.filterTimer);
  d.assets=mdvAssets(r);d.at=+at||0;d.selected=new Set();d.broken=new Set();d.tab=r.speech.length?'script':r.comments.length?'comments':'digest';
  d.order='hot';d.cue=-2;d.rows=[];d.playNext=false;
  const video=d.assets.filter(x=>x.kind==='video'&&x.at<=d.at).at(-1);
  d.asset=video||d.assets.find(x=>x.kind==='audio')||d.assets[0]||null;
  ndsTrailSync();
  mdvHead(d,W('回放与评论','Replay & comments'),
     (!d.returnReport&&d.library?.length>1?pubButton(W('切换媒体','Switch media'),'mdvPickFile()','nds-link','swap'):'')+
     pubButton(W('下载任务','Downloads'),"tab('dl')",'ghost-pill','download'));
  $('mdvPair').className='mdv-watch';
  $('mdvPair').innerHTML=`<section id="mdvView" class="mdv-panel">
      <header class="mdv-line"><h2 translate="no" class="grow">${esc(r.title)}</h2><div id="mdvKinds" class="mdv-switch"></div></header>
      <div id="mdvScreen"></div><div id="mdvControl"></div><div id="mdvCaption"></div>
      <div id="mdvAssets" class="mdv-line"></div><footer id="mdvTools" class="mdv-line"></footer>
    </section><section id="mdvSidebar" class="mdv-panel">
      <div id="mdvTabs" class="mdv-line"></div><div id="mdvCues"></div><div id="mdvSource"></div>
    </section>`;
  mdvMount(d);mdvSidebar(d);mdvTools(d);
}
function mdvType(d){
  const kinds=[...new Set(d.assets.map(x=>x.kind))];
  return kinds.map(t=>`<button type="button" aria-pressed="${d.asset?.kind===t}" onclick="mdvChange('${t}')">${mdvAssetLabel(t)}</button>`).join('');
}
function mdvChange(kind,index=-1){
  const d=mediaDesk;if(!mdvLive(d))return;
  const group=d.assets.filter(x=>x.kind===kind);
  const asset=d.assets[index]||group.filter(x=>x.at<=d.at).at(-1)||group[0];
  if(!asset)return;
  d.asset=asset;d.broken.delete(asset);d.cue=-2;
  if(asset.kind==='image'){d.at=asset.at;d.tab=d.record.comments.length?'comments':d.tab;}
  mdvMount(d);mdvSidebar(d);mdvTools(d);
}
function mdvMount(d){
  const r=d.record,x=d.asset;
  mdvStop();
  const panel=$('mdvScreen'),controls=$('mdvControl');
  panel.replaceChildren();controls.replaceChildren();
  $('mdvKinds').innerHTML=mdvType(d);$('mdvKinds').hidden=!d.assets.length;
  const valid=()=>mdvLive(d)&&d.mode==='player'&&r===d.record&&d.asset===x;
  const missing=err=>{
    if(!valid())return;
    if(x)d.broken.add(x);
    panel.replaceChildren();
    const note=document.createElement('div');
    note.innerHTML=`${ndsIcon('play')}<p>${esc(err)}</p>${x?pubButton(W('重新加载','Retry'),"mdvChange('"+x.kind+"',"+d.assets.indexOf(x)+")",'ghost-pill','reset'):''}`;
    panel.append(note);controls.replaceChildren();mdvCaption(d);mdvTools(d);
  };
  if(!x)return missing(r.expires?W('回放已过期，仍可核对已保存的文字','Playback expired. Read the saved text.'):
    W('本机没有回放文件，仍可按时间核对原文','No recording. Review the saved timeline.'));
  if(x.kind==='image'){
    const img=document.createElement('img');img.id='mdvPhoto';img.alt=x.name;
    img.onerror=()=>{if(img.isConnected)missing(W('图片损坏或已移除','Image unavailable'));};
    panel.append(img);img.src=x.url;
    const i=d.assets.indexOf(x),pics=d.assets.filter(a=>a.kind==='image');
    if(pics.length>1){
      for(const step of [-1,1]){
        const btn=ndsOption(controls,ndsIcon(step===-1?'back':'next'),()=>mdvChange('image',i+step));
        btn.className='ghost-pill';btn.disabled=d.assets[i+step]?.kind!=='image';
        ndsLabel(btn,step===-1?W('上一张','Previous'):W('下一张','Next'));
        if(step===-1)controls.append((pics.indexOf(x)+1)+' / '+pics.length);
      }
    }
    mdvCaption(d);return;
  }
  const player=document.createElement(x.kind);
  player.id='mdvVideo';player.preload=x.kind==='video'?'auto':'metadata';player.setAttribute('playsinline','');
  const current=()=>valid()&&player.isConnected;
  if(x.kind==='audio'){
    const title=document.createElement('div');
    title.innerHTML=ndsIcon('audio')+`<p translate="no">${esc(r.title)}</p>`;
    panel.append(title);
  }
  panel.append(player);
  controls.innerHTML=`<button type="button" id="mdvPlay" class="nds-icon" onclick="mdvPlayToggle()" aria-label="${W('播放','Play')}">${ndsIcon('play')}</button>
    <span id="mdvNow"></span><input id="mdvScrub" type="range" min="0" step=".1" max="${Math.max(1,r.end)}" value="${d.at}" aria-label="${W('播放进度','Playback position')}" oninput="mdvSeek(+this.value,true)">
    <span id="mdvEnd">${mdvClock(r.end)}</span>
    <button type="button" id="mdvMute" class="nds-icon" onclick="mdvMuteToggle()" aria-label="${W('静音','Mute')}">${ndsIcon('audio')}</button>
    ${x.kind==='video'?`<button class="nds-icon" type="button" aria-label="${W('全屏','Full screen')}" onclick="mdvFullscreen()">${ndsIcon('expand')}</button>`:''}`;
  const state=()=>{
    if(!current())return;
    $('mdvPlay').innerHTML=ndsIcon(player.paused?'play':'pause');
    ndsLabel($('mdvPlay'),player.paused?W('播放','Play'):W('暂停','Pause'));
  };
  player.onloadedmetadata=()=>{
    if(!current())return;
    const duration=Number.isFinite(player.duration)?player.duration:0;
    if(duration){
      const last=d.assets.filter(t=>t.kind===x.kind).at(-1)===x;
      if(last||!r.end)r.end=duration+x.at;
      $('mdvScrub').max=Math.max(r.end,x.at+duration);$('mdvEnd').textContent=mdvClock(r.end);
    }
    const proposed=d.at-x.at;
    if(proposed>=0&&(!duration||proposed<=duration)){
      try{player.currentTime=proposed;}catch{}
    }else{
      d.at=x.at;
      toast(W('此段没有对应画面，已定位到文件开头','This segment starts at a different time'));
    }
    mdvTick(d,true);
    if(d.playNext){d.playNext=false;player.play().catch(()=>state());}
  };
  player.onclick=mdvPlayToggle;player.onplay=player.onpause=state;
  player.ontimeupdate=()=>{
    if(!current())return;
    d.at=player.currentTime+x.at;mdvTick(d);
  };
  player.onended=()=>{
    if(!current())return;
    const next=d.assets[d.assets.indexOf(x)+1];
    if(next?.kind===x.kind){
      d.asset=next;d.at=next.at;d.playNext=true;mdvMount(d);mdvTools(d);
    }else state();
  };
  player.onerror=()=>{if(current())missing(W('无法播放该文件。可重新加载，或选择其他媒体。','Cannot play the file. Retry or switch media.'));};
  player.src=x.url;mdvTick(d,true);
}
function mdvFullscreen(){ndsFullscreen($('mdvVideo'));}
// 各处视频共用。不直接放大原视频：它在页面深处，窗口每变一次尺寸整页都要重算（长会话 0.5～1 秒，屏幕停在旧画面）。
// 放一个同源视频到最外层全屏，其余页面锁住；退出时把进度、声音还给原视频
function ndsFullscreen(p,fail=()=>toast(W('暂时无法全屏播放','Full screen unavailable'))){
  if(!p||document.querySelector('.nds-fs'))return;
  if(!p.requestFullscreen)return fail();
  const root=document.documentElement,v=document.createElement('video'),play=!p.paused;
  v.className='nds-fs';v.controls=true;v.src=p.currentSrc||p.src;v.currentTime=p.currentTime;
  v.muted=p.muted;v.volume=p.volume;v.playbackRate=p.playbackRate;
  p.pause();
  (p.closest('dialog[open]')||document.body).append(v);   // 模态框外的元素点不了，所以跟着原视频所在的框
  let host=v;while(host.parentElement!==document.body)host=host.parentElement;
  host.classList.add('fs-host');root.classList.add('fs-on');
  let over=false;
  const end=()=>{
    if(over)return;over=true;
    const go=!v.paused&&!v.ended;
    if(v.readyState)p.currentTime=v.currentTime;
    p.muted=v.muted;p.volume=v.volume;p.playbackRate=v.playbackRate;
    v.remove();host.classList.remove('fs-host');root.classList.remove('fs-on');
    if(go)p.play().catch(()=>{});
  };
  // 退出：等窗口缩回来再放开页面，只重算一次
  v.addEventListener('fullscreenchange',()=>{if(document.fullscreenElement)return;addEventListener('resize',end,{once:true});setTimeout(end,400);});
  if(play)v.play().catch(()=>{});
  v.requestFullscreen().catch(()=>{end();fail();});
}
function mdvPlayToggle(){ndsTogglePlayback($('mdvVideo'));}
function ndsTogglePlayback(p){
  if(!p||p.controls)return;
  if(!p.paused)p.pause();
  else p.play().catch(()=>{if(p.isConnected)toast(W('暂时无法播放','Playback unavailable'));});
}
function mdvMuteToggle(){
  const p=$('mdvVideo');if(!p)return;
  p.muted=!p.muted;
  $('mdvMute').innerHTML=ndsIcon(p.muted?'muted':'audio');
  ndsLabel($('mdvMute'),p.muted?W('打开声音','Unmute'):W('静音','Mute'));
}
function mdvSeek(t,scrub=false){
  const d=mediaDesk;if(!mdvLive(d)||d.mode!=='player'||!Number.isFinite(t))return;
  const p=$('mdvVideo'),x=d.asset;
  d.at=Math.max(0,t);
  if(!scrub)p?.pause();
  if(x){
    const at=d.assets.filter(y=>y.kind===x.kind&&y.at<=t).at(-1);
    if(at&&x!==at){
      d.playNext=!!(scrub&&p&&!p.paused);d.asset=at;
      mdvMount(d);mdvTools(d);
    }else if(p&&p.readyState&&(!Number.isFinite(p.duration)||d.at-x.at<=p.duration)){
      try{p.currentTime=Math.max(0,d.at-x.at);}catch{}
    }
  }
  mdvTick(d,true);
}
function mdvCaption(d){
  const r=d.record,i=mdvStep(r.speech,d.at),line=r.speech[i];
  const caption=$('mdvCaption');
  if(d.asset?.kind==='image'||!r.speech.length&&!r.recording){caption.replaceChildren();return;}
  caption.innerHTML=line?`<small>${mdvClock(line.at)} · ${esc(line.who||r.author||(r.live?W('主播','Host'):W('作者','Author')))}</small>
    <p translate="no">${esc(line.text)}</p>`:`<small>${mdvClock(d.at)}</small>
    <p>${r.recording?W('口播转写中，可先查看评论','Transcribing. Read the comments while waiting.'):W('当前时刻没有口播文本','No transcript at this position')}</p>`;
}
function mdvTick(d,force=false){
  if($('mdvNow'))$('mdvNow').textContent=mdvClock(d.at);
  if($('mdvScrub'))$('mdvScrub').value=String(d.at);
  const i=mdvStep(d.record.speech,d.at);
  if(force||i!==d.cue){d.cue=i;mdvCaption(d);mdvProof(d);}
  else if(i<0&&$('mdvCaption').firstElementChild)$('mdvCaption').firstElementChild.textContent=mdvClock(d.at);
  if(!$('mdvCues'))return;
  const active=d.tab==='script'?d.record.speech[i]:d.tab==='comments'?d.record.comments[mdvStep(d.record.comments,d.at)]:null;
  const target=d.rows?.indexOf(active);
  if(force||d.current!==target){
    d.current=target;
    $('mdvCues').querySelectorAll('button').forEach((btn,j)=>btn.setAttribute('aria-pressed',String(j===target)));
    const row=$('mdvCues').children[target];
    if(row&&d.tab==='script'&&!$('mdvSidebar').matches(':hover')){
      const root=$('mdvSidebar'),a=row.getBoundingClientRect(),b=root.getBoundingClientRect();
      if(a.top<b.top||a.bottom>b.bottom)root.scrollTop+=a.top-b.top-b.height*.35;
    }
  }
}
function mdvSidebar(d,tab=d.tab){
  if(!mdvLive(d))return;
  const r=d.record;
  d.tab=tab;
  const labels=[['script',W('口播','Script')],['comments',W('评论','Comments')],['digest',W('总结','Summary')]];
  $('mdvTabs').innerHTML=`<div class="mdv-switch">${labels.map(([k,label])=>`<button type="button" aria-pressed="${k===tab}" onclick="mdvSidebar(mediaDesk,'${k}')">${label}</button>`).join('')}</div>
    ${tab==='comments'?`<nt-select aria-label="${W('排序评论','Sort comments')}" id="mdvOrder" onchange="mediaDesk.order=this.value;mdvSidebar(mediaDesk)">
      <option value="hot" ${d.order==='hot'?'selected':''}>${W('按热度','Top')}</option>
      <option value="time" ${d.order==='time'?'selected':''}>${W('按时间','Time')}</option></nt-select>`:''}`;
  const rows=d.rows=tab==='script'?r.speech:tab==='comments'?[...r.comments].sort(d.order==='time'?mdvSort:(a,b)=>b.likes-a.likes):[];
  if(tab==='digest'){
    const summary=typeof r.summary==='string'?r.summary:'';
    $('mdvCues').innerHTML=`<div class="mdv-note"><b>${W('总结','Summary')}</b>
      ${summary?`<div class="mdv-md" translate="no">${skMd(summary)}</div>`:`<p>${W('暂无总结','No saved summary')}</p>`}
      ${r.script.length?pubButton(W('查看口播','Review speech'),"mdvSidebar(mediaDesk,'script')",'nds-link','talks'):''}
      ${!summary&&r.ref?pubButton(W('打开详情','View details'),'mdvOriginal()','nds-link','next'):''}</div>`;
  }else{
    const lines=rows.map(x=>{
      const title=tab==='comments'?[x.who,x.likes?W(x.likes+' 赞',x.likes+' likes'):''].filter(Boolean).join(' · '):'';
      return `<button class="mdv-item" type="button" ${x.at==null?'disabled':`onclick="mdvSeek(${x.at})"`}>
        ${x.at==null?'':`<b>${mdvClock(x.at)}</b>`}<span class="grow" translate="no">${title?`<small>${esc(title)}</small>`:''}${wxEmo(esc(x.text))}</span></button>`;
    }).join('');
    $('mdvCues').innerHTML=lines||`<p>${esc(tab==='comments'?W('暂无评论','No comments yet'):r.replayError||W('暂无口播内容','No transcript yet'))}</p>`;
  }
  $('mdvSidebar').scrollTop=0;
  mdvTick(d,true);
}
function mdvProof(d){
  const box=$('mdvSource');if(!box)return;
  const r=d.record;
  if(!r.live){
    const post=mdvText(r.thread?.item)||r.title;
    box.innerHTML=`<div class="mdv-note"><b>${r.ref?W('原帖','Original post'):W('本机素材','Local file')} · <span translate="no">${esc(r.author||r.title)}</span></b>
      <p translate="no">${esc(post)}</p>
      ${r.ref&&r.images?.length&&mdvAssetType(r.file?.path)==='video'?pubButton(W('按节奏挑镜头','Choose shots'),'mdvShots()','nds-link','next'):''}
      ${r.ref?pubButton(W('查看原帖','Open original'),'mdvOriginal()','nds-link','book'):''}
      </div>`;
    return;
  }
  const yes=r.proof&&d.confirmed===r.proof;
  const verify=r.quote&&d.cue>=0&&r.speech[d.cue]===r.quote&&d.tab==='script';
  const ctl=yes?`<span class="mdv-pill">${W('已核对 ','Verified ')+mdvClock(r.top.at)+W(' 口播',' transcript')}</span>`:
    verify&&r.proof?pubButton(W('确认已核对','Mark verified'),'mdvVerify()','ghost-pill','check'):
    pubButton(W('定位 ','Open ')+mdvClock(r.top?.at)+W(' 原话',' transcript'),"mdvSidebar(mediaDesk,'script');mdvSeek("+Number(r.top?.at||0)+")",'nds-link','arrow');
  box.innerHTML=`<div class="mdv-note">
    <b>${r.top?W('核对峰值口播','Check peak transcript'):W('场次详情','Session')}</b>
    <p>${r.top?W('按逐分钟在线人数定位。口播和评论不能证明成交原因。','Minute readings and speech do not prove a cause of sales.'):
       W('当前场次没有在线人数曲线','No minute readings for this session')}</p>
    ${r.quote?ctl:''}
    ${!r.quote||r.recording?pubButton(W('录制与场次详情','Recording & details'),'mdvOriginal()','nds-link','list'):''}</div>`;
}
async function mdvVerify(){
  const d=mediaDesk,r=d?.record;
  if(!mdvLive(d)||!r?.proof||d.tab!=='script'||r.speech[d.cue]!==r.quote)return;
  try{
    const again=await mdvGetLive(r.g);
    if(!mdvLive(d)||r!==d.record||d.mode!=='player'||d.tab!=='script'||r.speech[d.cue]!==r.quote)return;
    if(r.proof!==again.proof)throw Error(W('口播或读数已变化，需刷新场次后重新核对','The session changed. Review again.'));
    d.confirmed=r.proof;mdvRemember(d);
    try{localStorage.setItem(mdvProofKey(r),r.proof);}catch{toast(W('本次窗口内记住核对状态','Saved for this session'));}
    mdvProof(d);
  }catch(e){if(mdvLive(d))toast(e.message);}
}
async function mdvShots(){
  const d=mediaDesk,r=d?.record;
  if(!mdvLive(d)||!r?.ref)return;
  if(!r.images?.length)return mdvOriginal();
  await sbOpen(r.ref);
}
function mdvTools(d){
  if(!mdvLive(d)||d.mode!=='player')return;
  const r=d.record;
  const selected=[...d.selected].filter(x=>!d.broken.has(x));
  const labels={};
  const many=d.assets.length>1;   // 只有一个文件时不用勾选，直接下载
  $('mdvAssets').innerHTML=r.live||!many?'':d.assets.map((x,i)=>{
    labels[x.kind]=(labels[x.kind]||0)+1;
    const name=x.kind==='image'?W('图 ','Image ')+labels[x.kind]:mdvAssetLabel(x.kind);
    return `<div class="mdv-asset"><input type="checkbox" aria-label="${esc(name)}" onchange="mdvToggle(${i},this.checked)" ${d.selected.has(x)?'checked':''} ${d.broken.has(x)?'disabled':''}>
      <button type="button" aria-pressed="${d.asset===x}" onclick="mdvChange('${x.kind}',${i})">${esc(name)}</button></div>`;
  }).join('');
  const count=selected.length;
  $('mdvTools').innerHTML=`<small class="grow" translate="no">${esc(r.live?
    (r.expires?W('回放过期，保留原文','Replay expired. Text available.'):r.recording?W('记录中','Recording'):r.author):'')}</small>
    ${r.live?pubButton(W('场次详情','Session details'),'mdvOriginal()','ghost-pill','list'):`
      <button class="${many?'ghost-pill':'btn-ok'}" type="button" onclick="mdvSaveAssets(false)" ${!d.asset||d.broken.has(d.asset)?'disabled':''}>${many?W('下载当前','Download this one'):W('下载','Download')}</button>
      ${many?`<button class="btn-ok" type="button" onclick="mdvSaveAssets(true)" ${!count?'disabled':''}>${W('下载已选 ','Save selected ')+count}</button>`:''}`}`;
}
function mdvToggle(i,on){
  const d=mediaDesk;if(!mdvLive(d))return;
  if(on)d.selected.add(d.assets[i]);else d.selected.delete(d.assets[i]);
  mdvTools(d);
}
async function mdvSaveAssets(batch){
  const d=mediaDesk,r=d?.record;
  if(!mdvLive(d)||r.live||d.saving)return;
  const group=batch?[...d.selected].filter(x=>!d.broken.has(x)):[d.asset];
  if(!group.length)return;
  d.saving=true;
  const valid=()=>mdvLive(d)&&d.record===r;
  try{
    let sent=0;
    for(const part of group){
      if(!valid())break;
      if(!part||!d.assets.includes(part)||!part.url.startsWith('/api/'))continue;
      const res=await fetch(part.url,{method:'HEAD'}).catch(()=>null);
      if(!valid())break;
      if(!res?.ok){d.broken.add(part);continue;}
      const link=document.createElement('a');
      link.href=part.url;link.download=part.name;document.body.append(link);link.click();link.remove();sent++;
    }
    if(valid()){
      mdvTools(d);
      toast(sent===group.length?W('已提交 '+sent+' 个下载请求','Requested '+sent+' downloads'):W('有文件已不可用，需重新加载媒体','Some files are unavailable. Reload the media.'));
    }
  }finally{d.saving=false;}
}
