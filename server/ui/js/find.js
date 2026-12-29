// ── ⌘K 命令面板（参照 Plenum）：一个输入框找到采集的内容、跳到页面、执行操作；右边预览，选中内容可直接复制给 Agent ──
let kpItems = [], kpSel = 0, kpBusy = false, kpSeq = 0;
const KP_CMDS = () => fcMQ.matches ? [
  [L(['动态', 'Activity']), 'home shouye dongtai activity', () => fcOpen(null)],
  [L(['刚记下', 'Captured']), 'data shuju captured gangjixia', () => fcOpen('data')],
  [L(['下载', 'Downloads']), 'download xiazai', () => fcOpen('dl')],
  [state?.paused ? L(['恢复采集', 'Resume capture']) : L(['暂停采集', 'Pause capture']), 'pause resume zanting huifu caiji', () => toggleCapture()],
  [L(['完整窗口', 'Full window']), 'expand zhankai wanzheng full', () => focusMode(false)],
] : [
  // 左栏的几页，加上左栏里没有的入口
  [L(['新会话', 'New chat']), 'new xinhuihua', () => sideNew()],
  ...(resumeOn() ? [[L(['接着做', 'Resume']), 'resume jiezhezuo zuijin', () => resumeShow()]] : []),
  [L(['此刻', 'Now']), 'home shouye cike now', () => tab('ov')],
  [L(['Bot', 'Bot']), 'bot jiqiren', () => tab('bot')],
  [L(['项目', 'Projects']), 'project xiangmu zaizuo', () => tab('pj')],
  [L(['经验', 'Experience']), 'knowledge zhishi jingyan', () => ndsInsightGo('topics')],
  [L(['成品', 'Pieces']), 'piece chengpin', () => tab('pc')],
  [L(['刚记下', 'Captured']), 'data shuju gangjixia captured', () => tab('pr')],
  [L(['下载', 'Downloads']), 'download xiazai', () => tab('dl')],
  [L(['来源', 'Sources']), 'source laiyuan platform pingtai plugin chajian', () => srcOpen()],
  [L(['团队', 'Team']), 'team tuandui', () => tab('tm')],
  [L(['设置', 'Settings']), 'settings shezhi', () => tab('sc')],
  [state?.paused ? L(['恢复采集', 'Resume capture']) : L(['暂停采集', 'Pause capture']), 'pause resume zanting huifu caiji', () => toggleCapture()],
  [L(['小窗', 'Mini window']) + ' · F8', 'focus jujiao xiaochuang mini', () => focusMode(true)],
  [L(['切换深色 / 浅色', 'Switch light or dark']), 'theme dark light shense qianse zhuti', () => ndsSwitchTheme()],
  [L(['引导与示例', 'Guide and demos']), 'help guide bangzhu yindao shili', () => gpMenu()],
];
// 打了字才列：左栏没有入口的页面，和设置里的每一行
const KP_MORE = () => fcMQ.matches ? [] : [
  [W('会中小窗','Meeting window'),'meeting huizhong xiaochuang',()=>meetBoardOpen()],
  [W('合并转发','Forwarded chats'),'forward zhuanfa hebing',()=>ffEnter()],
  [W('直播复盘','Live recap'),'live zhibo fupan',()=>mdvReport()],
  [W('回放与评论','Replay & comments'),'replay huifang pinglun',()=>mdvPlayer()],
  [W('图文物料','Article assets'),'package tuwen wuliao',()=>pubOpen('package')],
  [W('发布跟踪','Publishing'),'publish fabu genzong',()=>pubOpen('performance')],
  [W('项目周报','Project report'),'weekly zhoubao',()=>{tab('pj');if(view==='pj'&&!pjReport)pjWeekOpen();}],
  [W('简报与分析','Briefs & analysis'),'brief jianbao fenxi',()=>ndsInsightGo('in')],
  [W('事物','Things'),'things aliases shiwu bieming',()=>ndsInsightGo('things')],
  [W('需求评估','Request assessment'),'assess xuqiu pinggu',()=>ndsInsightGo('assess')],
  ...scFind(),
  [L(['设置','Settings'])+' · '+L(['版本与更新','Version & updates']),'gengxin banben 升级 upgrade',()=>{tab('sc');if(view==='sc')scGo('devTools');}],
  ...(PLATS?.platforms||[]).map(p=>[L(['来源','Sources'])+' · '+platName(p.id),p.id,()=>pfGo(p.id)]),
];
// 在微信对话框里按 Ctrl K：默认只搜这个会话存下的消息，点 × 搜全部；不另做对话框里的搜索框
let kpChat = '';
let kpPair=[],kpPairEpoch=0;
const kpIdentity=x=>JSON.stringify([x.platform,x.kind,x.id,x.chat]);
const kpByline=(x,t=x.time&&thTime(x.time))=>[srcKind(x.platform,x.kind),x.author,t].filter(Boolean).join(' · ');
function kpClear(){
  ndsLookup=null;
  dlgK.classList.remove('nds-direct-quote','nds-find-detail');
  $('ndsFindScope').replaceChildren();$('ndsFindCount').textContent='';
  ++kpSeq;++kpPairEpoch;kpPair=[];kpItems=[];kpFound=[];
  put($('fuCompare'),'');$('kpIn').value='';put($('kpPair'),'');put($('kpList'),'');put($('kpPrev'),'');
}
dlgK.addEventListener('close',()=>{if(!dlgK.open)kpClear();});
function kpCompare(i){
  const x=kpItems[i];
  if(!x||x.t!=='item')return;
  const j=kpPair.findIndex(r=>kpIdentity(r)===kpIdentity(x));
  if(j>=0)kpPair.splice(j,1);
  else if(kpPair.length<2)kpPair.push({...x,query:$('kpIn').value.trim()});
  else return toast(L(['需先移除一条对照内容','Remove one result first']));
  ++kpPairEpoch;kpPairRender();kpRender();
}
function kpPairRender(){
  put($('kpPair'),kpPair.map((x,i)=>`<article><div class="sub">${esc(kpByline(x))}</div>
    <b translate="no">${esc(x.title||noTitle())}</b>
    <button class="mini" onclick="kpReadPair(${i})">${L(['回原文','Open source'])}</button>
    <button class="mini" onclick="kpPair.splice(${i},1);++kpPairEpoch;kpPairRender();kpRender()">${L(['移除','Remove'])} </button></article>`).join('')+(kpPair.length?`<button class="mini" id="kpReview" onclick="kpReviewItems()">${L(['带着对照内容核对事项','Review pending decisions'])}</button>`:''));
}
dlgFuChk.addEventListener('close',()=>{if(!dlgFuChk.open)put($('fuCompare'),'');});
async function kpReviewItems(){
  const epoch=kpPairEpoch,gen=teamPageGeneration;
  const data=await req('/api/work/today').catch(()=>null);
  if(!dlgK.open||epoch!==kpPairEpoch||gen!==teamPageGeneration)return;
  if(!Array.isArray(data?.items))return toast(L(['事项读取失败，可重试','Could not load decisions. Try again.']));
  put($('fuCompare'),`<b>${L(['对照资料 · 仅供核对，不写入事项','Reference only · not attached to tasks'])}</b>`+kpPair.map(x=>`<p translate="no">${esc(x.title||noTitle())}<br><small>${esc(kpByline(x))}</small></p>`).join(''));
  fuCheck(data.items.filter(fuChk));
}
function kpReadPair(i){
  const x=kpPair[i],epoch=kpPairEpoch;
  if(!x)return;
  if(x.platform==='wechat-local'&&x.chat){dlgK.close();return wxGoto(x.chat,x.time,x.title,x.id);}
  openThread({platform:x.platform,kind:x.kind,id:x.id},null,()=>dlgK.open&&epoch===kpPairEpoch);
}
function kpQuery(q){return req('/api/find?q='+encodeURIComponent(q)+(kpChat?'&chat='+encodeURIComponent(kpChat):''));}
dlgThread.addEventListener('close',async()=>{
  if(!dlgK.open||!kpPair.length)return;
  const epoch=++kpPairEpoch;
  const old=kpPair;kpPair=[];kpPairRender();kpInput();
  const rows=await Promise.all(old.map(async x=>{
    const matches=await kpQuery(x.query).catch(()=>[]);
    const hit=matches?.find?.(m=>kpIdentity(m)===kpIdentity(x));
    return hit?{...hit,query:x.query}:null;
  }));
  if(epoch!==kpPairEpoch||!dlgK.open)return;
  kpPair=rows.filter(Boolean);kpPairRender();kpRender();
  if(kpPair.length!==old.length)toast(L(['无法复核的对照内容已移除','Unverified results removed']));
});
function kpScope(u) {
  if(kpChat!==u){kpPair=[];++kpPairEpoch;kpPairRender();}
  kpChat = u;
  $('kpScope').hidden = !u;
  put($('kpScope'), u ? `${L(['仅搜索', 'Only in'])} <b translate="no">${esc($('wxHdTitle').textContent)}</b><button class="ghost mini" onclick="kpScope('');kpInput();$('kpIn').focus()" aria-label="${L(['搜索全部', 'Search everything'])}">✕</button>` : '');
}
function kpOpen() {
  if (dlgK.open) return;
  kpClear();kpScope(wxShown() && !$('wxConvoView').hidden ? wxConvoU : '');
  $('kpIn').value = ''; kpSel = 0; kpRender([]);
  dlgK.showModal(); $('kpIn').focus();
}
// The search owns a single workspace snapshot. Changing identity or closing the
// dialog invalidates pending requests, pin data, quote previews and destinations.
let kpFound=[],ndsLookup=null;
const ndsFindKinds=()=>({all:W('全部','All'),item:W('原话','Sources'),piece:W('成品','Pieces'),work:W('事项','Tasks'),session:W('会话','Chats'),project:W('项目','Projects'),cmd:W('操作','Actions')});
function ndsOriginalText(x){
  return String(x.source_text??x.title??'').trim();
}
function ndsSameSource(a,b){
  return kpIdentity(a)===kpIdentity(b)&&a.project_id===b.project_id&&
    a.source_version===b.source_version&&ndsOriginalText(a)===ndsOriginalText(b)&&
    a.author===b.author&&a.time===b.time&&a.title===b.title;
}
function ndsCiteText(x,text){
  const source=[kpByline(x),'nuttle:'+x.platform+'/'+x.kind+'/'+x.id].filter(Boolean).join(' · ');
  return W('「','“')+text+W('」','”')+'\n— '+source;
}
function ndsOriginals(q,scope,chat){
  const args=new URLSearchParams({q,verbatim:'1'});
  if(scope)args.set('project_id',scope);
  if(chat)args.set('chat',chat);
  return req('/api/find?'+args.toString());
}
// 选中的文字：表情换回平台的代码，才和存着的原话对得上
function selText(){
  const s=getSelection(),d=document.createElement('div');if(!s.rangeCount)return '';
  d.append(s.getRangeAt(0).cloneContents());d.querySelectorAll('.wx-emo').forEach(e=>e.replaceWith(e.title));
  return d.textContent.trim();
}
function ndsSelection(el,x){
  const sel=getSelection(),selected=selText();
  if(!selected||!el||!el.contains(sel.anchorNode)||!el.contains(sel.focusNode))return '';
  return ndsOriginalText(x).includes(selected)?selected:'';
}
function ndsLookupNew(){
  const l=ndsLookup={kind:'all',scope:'',items:[],projects:[],pending:false,quote:null,gen:teamPageGeneration,sample:smp,chat:kpChat,more:false};
  const show=resumeAllowed()&&!!teamPageScope&&!kpChat&&!fcMQ.matches;
  const tags=ndsFindKinds();
  l.more=show;
  $('kpIn').placeholder=W('搜索原话、成品、事项、会话和项目','Find sources, pieces, tasks, chats and projects');
  $('kpIn').setAttribute('aria-label',$('kpIn').placeholder);
  $('ndsFindClose').setAttribute('aria-label',W('关闭搜索','Close search'));
  $('ndsFindKinds').innerHTML=Object.entries(tags).filter(([k])=>show||k==='all'||k==='item'||(k==='cmd'&&!kpChat)).map(([k,name])=>
    `<button type="button" data-kind="${k}" aria-pressed="${k==='all'}" onclick="ndsFindKind('${k}')">${name}</button>`).join('');
  $('ndsFindKinds').hidden=!!kpChat;
  $('ndsFindScope').hidden=true;
  dlgK.classList.remove('nds-find-detail');
  if(show)void ndsLookupLoad(l);
  return l;
}
function ndsFindLive(l){
  return l&&l===ndsLookup&&l.gen===teamPageGeneration&&l.sample===smp&&dlgK.open&&l.chat===kpChat;
}
async function ndsLookupLoad(l){
  if(!l.more)return;
  l.loading=true;l.partial=false;
  const fetchList=path=>req(path).catch(()=>null);
  const [projects,agent,work,pieces]=await Promise.all(['/api/projects','/api/agent','/api/work/today','/api/pieces'].map(fetchList));
  if(!ndsFindLive(l)||!resumeAllowed())return;
  l.loading=false;l.partial=!(projects&&agent&&work&&pieces);
  const list=a=>Array.isArray(a)?a:[];
  const rows=[];
  const ps=l.projects=list(projects?.projects).filter(p=>p?.id&&p.status!=='deleted');
  const pName=id=>ps.find(p=>p.id===id)?.name||'';
  const scope=$('ndsFindScope');
  scope.hidden=!ps.length;
  scope.innerHTML=`<option value="">${W('全部空间','All projects')}</option>`+ps.map(p=>`<option value="${+p.id}">${esc(p.name)}</option>`).join('');
  scope.setAttribute('aria-label',W('搜索范围','Search scope'));scope.value=l.scope;
  for(const p of list(pieces?.items)){
    rows.push({t:'piece',id:p.id,pid:p.project_id,title:p.title||'#'+p.id,caption:pName(p.project_id),body:p.excerpt||p.summary||'',time:p.updated});
  }
  for(const w of list(work?.items)){
    if(w.dismissed)continue;
    rows.push({t:'work',id:w.id,pid:w.project_id,title:w.title||'#'+w.id,caption:[pName(w.project_id),w.owner].filter(Boolean).join(' · '),body:w.note||w.detail||'',time:w.updated});
  }
  const byConn=new Map(list(agent?.projects).map(c=>[c.id,c.project_id]));
  for(const s of list(agent?.sessions)){
    const pid=byConn.get(s.project);if(!pName(pid))continue;
    rows.push({t:'session',id:s.id,pid,title:s.title||pName(pid),caption:[pName(pid),s.agent].filter(Boolean).join(' · '),time:s.updated});
  }
  for(const p of ps)rows.push({t:'project',id:p.id,pid:p.id,title:p.name,body:p.goal||'',time:p.updated});
  l.items=rows;
  if(!l.quote)kpRender();
}
function ndsFindKind(k){
  const l=ndsLookup;if(!ndsFindLive(l))return;
  l.kind=k;l.quote=null;kpSel=0;dlgK.classList.remove('nds-find-detail');
  $('kpList').scrollTop=0;kpRender();
}
function ndsChangeFindScope(){
  if(!ndsLookup)return;
  ndsLookup.scope=$('ndsFindScope').value;
  ndsLookup.kind='all';
  kpInput();
}
async function kpInput(){
  const seq=++kpSeq;kpSel=0;
  const q=$('kpIn').value.trim(),low=q.toLocaleLowerCase();
  const l=ndsLookup?.chat===kpChat?ndsLookup:ndsLookupNew();
  l.quote=null;l.pending=!!(q||l.scope);l.failed=false;
  dlgK.classList.remove('nds-find-detail');$('kpList').scrollTop=0;
  // 等新结果时，上次的结果里仍含这个词的先留着，列表不清空
  kpRender(kpFound.filter(x=>[x.title,x.source_text,x.author].some(v=>String(v||'').toLocaleLowerCase().includes(low))));
  // 一次只搜一个；回来时又打了字，接着搜最新的
  if(!l.pending||kpBusy)return;
  kpBusy=true;
  const r=await ndsOriginals(q,l.scope,l.chat).catch(()=>null);
  kpBusy=false;
  if(seq!==kpSeq){
    if(l===ndsLookup&&Array.isArray(r))kpFound=r;
    if(dlgK.open&&ndsLookup?.pending&&!ndsLookup.quote)kpInput();
    return;
  }
  if(!ndsFindLive(l))return;
  l.pending=false;l.failed=!Array.isArray(r);
  kpRender(l.failed?[]:r);
}
function ndsFindKey(x){return x?.t==='item'?kpIdentity(x):x?JSON.stringify([x.t,x.id||x.label]):'';}
function ndsFindSnip(value){
  const s=String(value||'');
  const t=$('kpIn').value.trim().toLocaleLowerCase();
  const pos=s.toLocaleLowerCase().indexOf(t);
  if(!t||pos<0)return esc(s);
  return esc(s.slice(0,pos))+'<mark>'+esc(s.slice(pos,pos+t.length))+'</mark>'+esc(s.slice(pos+t.length));
}
function ndsFindTitle(x){return x.label||x.title||String(x.id||'');}
function ndsFindInfo(x,t=x.time&&thTime(x.time)){return x.t==='item'?kpByline(x,t):[x.caption,t].filter(Boolean).join(' · ');}
function kpRender(found){
  const l=ndsLookup||ndsLookupNew();
  const prev=found===undefined?ndsFindKey(kpItems[kpSel]):'';
  if(found!==undefined)kpFound=found||[];
  const q=$('kpIn').value.trim().toLocaleLowerCase(),words=q.split(/\s+/).filter(Boolean);
  const match=x=>{
    const s=[ndsFindTitle(x),x.caption,x.body,x.kw].filter(Boolean).join(' ').toLocaleLowerCase();
    return words.every(w=>w.startsWith('#')?String(x.id||'').startsWith(w.slice(1)):s.includes(w));
  };
  const tags=ndsFindKinds(),items=[];
  const add=x=>{if(l.kind==='all'||l.kind===x.t)items.push(x);};
  const ps=l.projects.find(p=>String(p.id)===l.scope);
  if(q||l.scope)for(const f of kpFound){
    if(l.scope&&!(f.project_id===ps?.id&&ps||f.chat&&ps?.convos?.some(c=>c.chat_id===f.chat&&c.platform===f.platform)))continue;
    add({...f,t:'item'});
  }
  if(l.more){
    const initial=!q&&!l.scope&&l.kind==='all';
    const recent=l.items.filter(x=>x.t==='session').sort((a,b)=>(b.time||0)-(a.time||0)).slice(0,5);
    for(const x of initial?recent:l.items){
      if((l.scope&&String(x.pid)!==l.scope)||!match(x))continue;
      add(x);
    }
  }
  if(!l.scope&&!kpChat)for(const [label,kw,run] of [...KP_CMDS(),...(q?KP_MORE():[])]){
    const x={t:'cmd',label,kw,run};if(match(x))add(x);
  }
  // 名字以这个词开头或结尾的页面、设置排在最前（搜「字号」到「正文字号」），回车就过去；只是名字中间带到的（搜「视频」带出「图片与视频模型」）排在内容后面
  const rank=x=>{if(x.t!=='cmd')return 2;const n=x.label.split(' · ').pop().toLocaleLowerCase();return n.startsWith(q)||n.endsWith(q)?0:1;};
  if(items.some(x=>!rank(x))&&(q||!l.scope&&l.kind==='all'))items.sort((a,b)=>rank(a)-rank(b));
  kpItems=items;
  const pos=prev?items.findIndex(x=>ndsFindKey(x)===prev):-1;
  kpSel=pos>=0?pos:Math.min(kpSel,Math.max(0,items.length-1));
  $('ndsFindKinds').querySelectorAll('[data-kind]').forEach(b=>{
    b.setAttribute('aria-pressed',String(b.dataset.kind===l.kind));
    b.hidden=!!l.scope&&b.dataset.kind==='cmd';
  });
  const idle=!q&&!l.scope&&l.kind==='all'&&!l.quote;
  dlgK.classList.toggle('kp-idle',idle);
  const status=$('ndsFindCount');
  status.textContent=idle||!items.length&&(l.failed||l.partial)?'':(l.pending||l.loading)?W('搜索中…','Searching…'):L([`${items.length} 条结果`,`${items.length} results`]);
  const lines=items.map((x,i)=>{
    const first=items[i-1]?.t!==x.t,mark=x.t==='item'&&kpPair.some(r=>kpIdentity(r)===kpIdentity(x)),info=ndsFindInfo(x,''),at=x.time?thTime(x.time):'';   // 名字放不下时省略名字，时间留全
    return (first?`<div class="cap">${tags[x.t]}</div>`:'')+
     `<div class="kp-i${i===kpSel?' on':''}"><button type="button" class="nds-match" aria-pressed="${i===kpSel}" onclick="ndsMatch(${i})">
      <span class="tt" translate="no">${wxEmo(ndsFindSnip(ndsFindTitle(x)))}</span>${info||at?`<small translate="no"><span>${esc(info)}</span>${at?`<time>${info?' · ':''}${at}</time>`:''}</small>`:''}
      </button>${x.t==='item'?`<button type="button" class="mini kp-pin" aria-pressed="${mark}" onclick="kpCompare(${i})">${mark?W('移除','Remove'):W('对照','Compare')}</button>`:''}</div>`;
  }).join('');
  const bad=l.failed||l.partial?errBar('',items.some(x=>x.t!=='cmd')?W('部分结果没有读到','Some results are missing'):W('搜索失败','Search failed'),(l.partial?'ndsLookupLoad(ndsLookup);':'')+(l.failed?'kpInput()':'')):'';
  const empty=l.pending||l.loading||idle||l.failed||l.partial?'':dsNone('search',W('没有匹配的内容','No results'),l.scope?'':W('更换关键词或缩短搜索内容','Try a shorter search'),
    l.scope?`<button type="button" class="ghost-pill" onclick="$('ndsFindScope').value='';ndsChangeFindScope()">${W('在全部空间中查找','Search all projects')}</button>`:'');
  put($('kpList'),bad+(lines||empty));
  if(!l.quote)kpPreview();
}
function ndsMatch(i){
  if(!kpItems[i])return;
  ndsLookup.quote=null;kpSel=i;
  const focus=document.activeElement;
  $('kpList').querySelectorAll('.kp-i').forEach((el,j)=>{
    el.classList.toggle('on',j===i);el.firstElementChild.setAttribute('aria-pressed',String(j===i));
  });
  kpPreview();
  if(fcMQ.matches)return kpGo(i);
  dlgK.classList.add('nds-find-detail');
  if(!focus?.offsetWidth)$('ndsFindList')?.focus();
}
function kpPreview(){
  const x=kpItems[kpSel],l=ndsLookup;if(!l)return;
  $('kpPrev').scrollTop=0;
  const list=`<button type="button" id="ndsFindList" class="nds-link" onclick="dlgK.classList.remove('nds-find-detail');$('kpIn').focus()">‹ ${W('结果列表','Results')}</button>`;
  if(!x)return put($('kpPrev'),list+(kpItems.length?dsNone('book',W('选择左侧结果查看内容','Select a result to view its details')):''));
  const source=x.t==='item',kind=ndsFindKinds()[x.t];
  const action=source&&x.chat&&x.platform==='wechat-local'?W('定位到此条','Go to message'):x.t==='cmd'?W('执行操作','Run action'):W('打开','Open');
  const canQuote=source&&resumeAllowed()&&teamPageScope&&!fcMQ.matches&&!!ndsOriginalText(x);
  const pinned=kpPair.some(r=>kpIdentity(r)===kpIdentity(x));
  put($('kpPrev'),list+`<article><small>${kind}${x.id?' · #'+esc(source?String(x.id).replace(/@[a-z]+$/i,'').slice(-6):x.id):''}</small>
    <h3 translate="no">${wxEmo(ndsFindSnip(ndsFindTitle(x)))}</h3>
    <div class="sub" translate="no">${esc(ndsFindInfo(x))}</div>
    ${x.cover?`<img src="${esc(cimg(x.cover))}" referrerpolicy="no-referrer" alt="">`:''}
    ${source&&ndsOriginalText(x)?`<p class="nds-original" translate="no">${wxEmo(ndsFindSnip(ndsOriginalText(x)))}</p>
      ${x.source_truncated?`<small>${W('此处为节选，可打开原文查看全部','Excerpt shown. Open the source for the full text.')}</small>`:''}`:''}
    ${x.body?`<p translate="no">${ndsFindSnip(x.body)}</p>`:''}
    ${source?`<div class="nds-find-source"><button type="button" class="nds-link" onclick="kpRef(${kpSel})">${W('复制引用编号','Copy reference')}</button>
      <button type="button" class="nds-link" onclick="kpCompare(${kpSel})">${pinned?W('移除对照','Remove comparison'):W('加入对照','Compare')}</button></div>`:''}
    </article><div class="acts"><button type="button" class="${canQuote?'ghost-pill':'btn-ok'}" onclick="kpGo(${kpSel})">${action}</button>
    ${canQuote?`<button type="button" class="btn-ok" onpointerdown="if(event.button===0)event.preventDefault()" onclick="ndsQuoteStart()">${x.source_truncated?W('引用节选','Quote excerpt'):W('引用到会话','Quote in chat')}</button>`:''}</div>`);
}
function ndsFindGo(x){
  const l=ndsLookup;
  if(!ndsFindLive(l)||!resumeAllowed())return;
  dlgK.close();
  if(x.t==='piece'){
    if(view==='pc')return pcOpen(x.id);
    pc.mode='view';pc.sec=null;pc.want=x.id;tab('pc');
  }else if(x.t==='work')fuOpen(x.id,x.pid);
  else if(x.t==='session')asOpen(x.pid,x.id);
  else if(x.t==='project')wkGo(x.pid);
}
dlgK.addEventListener('cancel',e=>{
  if(ndsLookup?.quote){e.preventDefault();ndsQuoteCancel();}
});
// Adding a citation never dispatches an assistant request. Recheck both the
// source and the destination immediately before changing a local draft.
function ndsQuoteValid(c){
  return ndsFindLive(c?.lookup)&&c.lookup.quote===c&&!c.sourceChanged&&resumeAllowed()&&!!teamPageScope&&
    c.scope===teamPageScope.namespace&&kpItems[kpSel]===c.item&&(!c.current||c.current());
}
function ndsQuoteCancel(){
  if(!ndsLookup?.quote)return;
  if(ndsLookup.quote.direct){dlgK.close();return;}
  const refresh=ndsLookup.quote.sourceChanged;
  ndsLookup.quote=null;
  if(refresh)kpInput();else kpRender();
  $('kpIn').focus();
}
function ndsQuoteRecord(item,current,check,text){
  if(!current()||!resumeAllowed()||!teamPageScope||dlgK.open)return;
  kpClear();kpScope('');dlgK.showModal();
  const lookup=ndsLookup={gen:teamPageGeneration,sample:smp,chat:'',items:[],projects:[]};
  dlgK.classList.add('nds-direct-quote','nds-find-detail');
  kpItems=[item];kpSel=0;
  ndsQuoteStart({current,check,lookup,text});
}
async function ndsQuoteStart(direct=null){
  const l=ndsLookup,x=kpItems[kpSel];
  if(!ndsFindLive(l)||x?.t!=='item'||!ndsOriginalText(x)||!resumeAllowed()||!teamPageScope)return;
  const c=l.quote={direct:!!direct,current:direct?.current,lookup:l,scope:teamPageScope.namespace,item:x,query:$('kpIn').value.trim()};
  const text=!direct&&ndsSelection($('kpPrev').querySelector('.nds-original'),x)||ndsOriginalText(x);
  c.text=direct?.text||ndsCiteText(x,text);
  c.check=direct?.check|| (async()=>{
    const found=await ndsOriginals(c.query,l.scope,l.chat);
    return Array.isArray(found)&&found.some(r=>ndsSameSource(r,x));
  });
  dlgK.classList.add('nds-find-detail');
  put($('kpPrev'),`<div class="nds-quote">
    <h3>${W('引用到会话','Quote in chat')}</h3>
    <label>${W('会话','Chat')}<nt-select id="ndsQuoteTarget" disabled></nt-select></label>
    <div class="nds-existing" id="ndsQuoteOld" hidden></div>
    <p translate="no" id="ndsQuoteText">${esc(c.text)}</p>
    <small id="ndsQuoteNote" role="status">${W('读取会话…','Reading conversations…')}</small>
  </div><div class="acts"><button type="button" class="ghost-pill" onclick="ndsQuoteCancel()">${W('取消','Cancel')}</button>
    <button type="button" class="btn-ok" id="ndsQuoteConfirm" disabled>${W('加入输入框','Add to the input')}</button></div>`);
  try{
    const data=await resumeRead();
    if(!ndsQuoteValid(c))return;
    const pid=x.project_id||+l.scope||null;
    c.targets=data.rows.filter(row=>row.page==='bot'||!pid||row.pid===pid);
    const dest=$('ndsQuoteTarget');
    dest.innerHTML=c.targets.map((row,i)=>`<option value="${i}">${esc(row.title)}</option>`).join('');
    const pick=c.targets.findIndex(row=>view==='as'?row.sid&&row.sid===ses.sid:row.page==='bot');
    dest.selectedIndex=Math.max(0,pick);
    dest.disabled=false;dest.onchange=()=>ndsQuoteTarget(c);
    $('ndsQuoteConfirm').onclick=()=>ndsQuoteAppend(c);
    ndsQuoteTarget(c);dest.focus();
  }catch(err){if(ndsQuoteValid(c))errIn($('ndsQuoteNote'),err.message);}
}
function ndsQuoteRead(row){
  const k=row.page==='bot'?'bc':'as';
  const box=CHAT[k].dk()===row.key&&(k==='bc'||asRender.dk===row.key)?dsInput(k):null;
  const saved=localStorage.getItem(row.key)||'';
  if(chatPendingRows(row.key).length&&!saved)throw Error(W('需先查看这份草稿的待处理消息','Review the pending message in this draft first'));
  if(saved&&box?.value&&saved!==box.value)throw Error(W('草稿已有更新。打开会话后重试。','Draft changed. Open the conversation and retry.'));
  return {saved,text:box?.value||saved,box};
}
function ndsQuoteTarget(c){
  if(!ndsQuoteValid(c))return;
  const note=$('ndsQuoteNote'),btn=$('ndsQuoteConfirm'),old=$('ndsQuoteOld');
  c.row=c.targets[+$('ndsQuoteTarget').value];btn.disabled=true;old.hidden=true;old.textContent='';
  if(!c.row)return;
  try{
    const draft=c.draft=ndsQuoteRead(c.row);
    c.exists=draft.text.includes(c.text);
    old.hidden=!draft.text;old.textContent=draft.text;
    note.textContent=c.exists?W('已有这段引用，保留原草稿','This draft already contains the quote'):
      (draft.text?W('接在原草稿后面','Added after the existing draft'):'');
    btn.textContent=c.exists?W('打开会话','Open chat'):W('加入输入框','Add to the input');
    btn.disabled=false;
  }catch(err){errIn(note,err.message);}
}
function ndsQuoteUnavailable(c){
  if(!dlgK.open||ndsLookup?.quote!==c)return;
  c.sourceChanged=true;
  c.text='';
  $('ndsQuoteText').textContent='';
  $('ndsQuoteText').hidden=true;
  $('ndsQuoteOld').textContent='';
  $('ndsQuoteOld').hidden=true;
  $('ndsQuoteTarget').disabled=$('ndsQuoteConfirm').disabled=true;
  $('ndsQuoteTarget').parentNode.hidden=true;
  errIn($('ndsQuoteNote'),W('原文有变化或暂时无法核对，未写入草稿','The source changed or is unavailable. Your draft is unchanged.'));
  $('ndsQuoteConfirm').hidden=true;
  const back=$('ndsQuoteConfirm').previousElementSibling;
  back.textContent=c.direct?W('关闭','Close'):W('返回搜索','Back to search');
  back.className='btn-ok';
  back.focus({preventScroll:true});
  if(!c.direct){
    // 对照栏和列表也带有原话。丢弃旧结果，取消时按原有范围重查。
    ++kpSeq;++kpPairEpoch;
    kpFound=[];kpItems=[];kpPair=[];kpSel=0;
    kpPairRender();$('fuCompare').replaceChildren();
    $('ndsFindKinds').replaceChildren();
    put($('kpList'),`<div class="nds-empty">${ndsIcon('search')}<strong>${W('需要重新搜索','Search again')}</strong>
      <span>${W('已清除上次的结果和对照内容','Previous results and comparisons have been cleared')}</span></div>`);
    $('ndsFindCount').textContent='';
  }
}
async function ndsQuoteAppend(c){
  const btn=$('ndsQuoteConfirm'),dest=$('ndsQuoteTarget');
  if(!ndsQuoteValid(c)||!btn||btn.disabled)return;
  const {row,draft}=c;
  dest.disabled=btn.disabled=true;
  try{
    const [destinations,source]=await Promise.allSettled([resumeRead(),c.check()]);
    if(!ndsQuoteValid(c))return;
    if(source.status!=='fulfilled'||!source.value)return ndsQuoteUnavailable(c);
    if(destinations.status==='rejected')throw destinations.reason;
    const data=destinations.value;
    if(!data.rows.some(r=>r.key===row.key&&r.sid===row.sid&&r.pid===row.pid))throw Error(W('原文或目标会话有变化，需重新选择','Source or conversation changed. Select it again.'));
    const live=ndsQuoteRead(row);
    if(live.text!==draft.text||live.saved!==draft.saved)throw Error(W('草稿有变化，需重新选择','The draft changed. Select it again.'));
    const text=c.exists?draft.text:[draft.text,c.text].filter(Boolean).join('\n\n')+'\n';
    if(!c.exists){
      localStorage.setItem(row.key,text);
      if(live.box)live.box.value=text;
    }
    dlgK.close();
    const bc=row.page==='bot',k=bc?'bc':'as';
    if(bc){if(view!=='bot')tab('bot');btTabSet('chat');}
    else if(view!=='as'||ses.sid!==row.sid){
      ses.ag=agData=data.ag;pj=data.projects;asOpen(row.pid,row.sid);
    }
    const input=dsInput(k);
    if(input&&CHAT[k].dk()===row.key&&(!input.value||input.value===text||input.value===draft.text)){
      input.value=text;input.dispatchEvent(new Event('input',{bubbles:true}));input.focus();
      input.setSelectionRange(text.length,text.length);input.scrollTop=input.scrollHeight;
    }
    toast(c.exists?W('已打开原草稿','Draft opened'):W('已加入草稿，尚未发送','Added to draft. Nothing sent.'));
  }catch(err){
    if(!ndsQuoteValid(c))return;
    errIn($('ndsQuoteNote'),err.message);
    dest.disabled=btn.disabled=!!c.sourceChanged;
  }
}
function kpGo(i) {
  const x = kpItems[i];
  if (!x||!ndsFindLive(ndsLookup)||ndsLookup.quote)return;
  if(x.t!=='item'&&x.t!=='cmd')return ndsFindGo(x);
  if(kpPair.length&&x.t==='item'&&x.platform!=='wechat-local'){
    const epoch=kpPairEpoch;
    return openThread({platform:x.platform,kind:x.kind,id:x.id},null,()=>dlgK.open&&epoch===kpPairEpoch);
  }
  dlgK.close();
  if (x.t === 'cmd') return x.run();
  // 本机微信的消息：结果里已带会话和时间，直接回到对话框里那一句
  x.platform === 'wechat-local' && x.kind === 'message' && x.chat ? wxGoto(x.chat, x.time, x.title, x.id) : openThread({ platform: x.platform, kind: x.kind, id: x.id });
}
async function kpRef(i) {
  const x = kpItems[i];
  if (!x || x.t !== 'item') return;
  const title = String(x.title || '').replace(/\s+/g, ' ').slice(0, 60);
  await navigator.clipboard.writeText(`${title ? `「${title}」` : ''}nuttle:${x.platform}/${x.kind}/${x.id}`);
  toast(L(['已复制编号', 'ID copied']));
}
function kpKey(e) {
  if(ndsLookup?.quote)return;
  if(e.isComposing||e.keyCode===229)return;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    if(ndsLookup.pending)return;
    kpSel = (kpSel + (e.key === 'ArrowDown' ? 1 : -1) + kpItems.length) % Math.max(1, kpItems.length);
    kpRender();
    document.querySelector('#kpList .kp-i.on')?.scrollIntoView({ block: 'nearest' });
  } else if (e.key === 'Enter') {
    e.preventDefault();
    if(!ndsLookup?.pending)(e.ctrlKey || e.metaKey) ? kpRef(kpSel) : kpGo(kpSel);
  }
}
document.addEventListener('keydown', e => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); kpOpen(); }
  // 焦点在菜单里时收起后回到它的「⋯」，键盘用户不丢位置（键盘一致性复核）
  if (e.key === 'Escape') { document.querySelectorAll('details.more[open]').forEach(m => { const f = m.contains(document.activeElement); m.open = false; if (f) m.querySelector('summary')?.focus(); }); $('thPop')?.remove(); }
});
// 「⋯」菜单 details.more：点外面收起，同一时间只开一个；Esc 见上（前一直开着）
// 点的东西在处理中被重画掉了（不在页面上）就不算点在外面——否则菜单里点一下会重画的按钮，菜单直接收起（小组 @ 2026-12-21）
document.addEventListener('click', e => e.target.isConnected && document.querySelectorAll('details.more[open]').forEach(m => m.contains(e.target) || (m.open = false)));
// 菜单自己挡了 click 冒泡（wkMore / dropMenu 防止点进整行），上面那条收不到——打开一个时直接关掉别的（项目页连点几个 ⋯ 叠成一堆）
document.addEventListener('toggle', e => { const d = e.target; if (d.matches?.('details.more') && d.open) document.querySelectorAll('details.more[open]').forEach(m => m === d || m.contains(d) || (m.open = false)); }, true);

