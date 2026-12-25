// 身份与空间、企业服务、目录、诊断：设置里的二级页。预览不会切换账号
let svcPanel=null;
const svcValid=d=>!!d&&d===svcPanel&&d.gen===teamPageGeneration&&view==='sc'&&d.host.isConnected&&d.section.classList.contains('cur');
function svcClose(){
  const d=svcPanel;
  if(!d)return;
  svcPanel=null;clearTimeout(d.undoTimer);
  clearTimeout(d.progress);d.host.remove();delete d.section.dataset.service;
  if(d.secret)d.secret='';
}
function svcOpen(section,part){
  svcClose();
  const host=document.createElement('div');
  host.id='svcPanel';host.dataset.part=part;
  section.dataset.service=part;
  section.querySelector(':scope>header').after(host);
  const d=svcPanel={gen:teamPageGeneration,section,part,host,index:0,seq:0};
  host.innerHTML=`<p role="status">${W('正在读取…','Loading…')}</p>`;
  const fn=({profile:svcIdentInit,folders:svcFilesInit,diagnose:svcTraceInit,enterprise:svcOrgInit,update:svcMaintInit,feedback:svcMaintInit,advanced:svcMaintInit})[part];
  Promise.resolve().then(async()=>{
    if(!teamPageScope)await teamScopeReady();
    if(!svcValid(d))return;
    if(!teamPageScope)throw Error(W('需重新进入当前空间','Reopen this workspace'));
    d.ns=teamPageScope.namespace;d.epoch=teamPageScope.epoch;
    await fn(d);
  }).catch(e=>svcError(d,e));
}
function svcCall(d,action,b={}){
  if(!svcValid(d)||d.ns!==teamPageScope?.namespace||d.epoch!==teamPageScope?.epoch||!resumeAllowed())
    throw Error(W('需返回个人空间后重试','Return to your personal workspace'));
  return postJ('/api/bot/desk',{...b,action,namespace:d.ns,epoch:d.epoch});
}
function svcError(d,e){
  if(!svcValid(d))return;
  d.host.innerHTML=svcNote(esc(e.message||W('读取失败','Unavailable'))+svcBtn(W('重新读取','Retry'),'svcOpen(svcPanel.section,svcPanel.part)'),true);
}
const svcBtn=(label,action,main=false,disabled=false,id='')=>`<button type="button" class="${main==='danger'?'ghost-pill danger':main?'btn-ok':'ghost-pill'}" ${id?'id="'+id+'"':''}
    ${disabled?'disabled':''} ${action?'onclick="'+esc(action)+'"':''}>${esc(label)}</button>`;
const svcTag=(label,warn=false)=>`<span class="svc-pill${warn?' warn':''}">${esc(label)}</span>`;
const svcRow=(title,note='',opts='',icon='')=>`<div class="svc-row">
  ${icon?`<span class="svc-mark">${ndsIcon(icon)}</span>`:''}
  <div class="svc-copy"><b translate="no">${esc(title)}</b>${note?`<small translate="no">${esc(note)}</small>`:''}</div>
  ${opts?`<div class="svc-tools">${opts}</div>`:''}</div>`;
const svcNote=(html,warn=false)=>`<div class="svc-note${warn?' warn':''}" role="status">${html}</div>`;
const svcTabs=(items,selected,fn)=>`<div class="svc-tabs">${items.map((x,i)=>`<button type="button" aria-pressed="${i===selected}" onclick="${fn}(${i})">${esc(x)}</button>`).join('')}</div>`;
const svcSelect=(name,label,items,index,fn,disabled=false)=>`<label class="svc-field">${esc(label)}<nt-select id="${name}" onchange="${fn}(+this.value)" ${disabled?'disabled':''}>
  ${items.map((v,i)=>`<option value="${i}" ${i===index?'selected':''}>${esc(v)}</option>`).join('')}</nt-select></label>`;
const svcDate=ts=>new Date(ts*1000).toLocaleString(LANG==='en'?'en-GB':'zh-CN',{month:'short',day:'numeric',hour:'2-digit',minute:'2-digit',hour12:false});
function svcStatus(d,html,warning=false){
  if(!svcValid(d)||!$('svcStatus'))return;
  $('svcStatus').innerHTML=html?svcNote(html,warning):'';
}
function svcBusy(d,on){
  if(!svcValid(d))return;
  d.busy=on;d.host.inert=on;d.host.setAttribute('aria-busy',on?'true':'false');
}

const svcKey=(ns,type='home')=>'nds:space:'+JSON.stringify([smp?'sample':'local',ns,type]);
function svcAlias(ns,type){
  if(!ns)return '';
  try{return localStorage.getItem(svcKey(ns,type))?.trim()||'';}catch{return '';}
}
function svcRail(){
  if(!teamPageScope||!$('ndsSpace'))return;
  ndsSpaceStatus(entState?.connections?.find(c=>c.selected));
}
async function svcIdentInit(d){
  const [e,t]=await Promise.all([req('/api/enterprise'),req('/api/teams').catch(()=>null)]);
  if(!svcValid(d))return;
  const connections=e.connections||[],mine=connections.find(c=>c.selected);
  const personal=W('我的空间','My space');
  const spaces=[];
  const add=(ns,key,icon,name,note)=>spaces.push({ns,key,icon,name,note});
  if(!mine){
    add(d.ns,'home','person',personal,[W('个人账号','Personal account'),e.public?.email||W('本机使用','Local')].join(' · '));
  }
  if(t?.signed_in&&(!t.namespace||t.namespace===d.ns))for(const team of t.teams||[]){
    add(d.ns,'team:'+team.id,'users',team.name||W('团队','Team'),
        team.role==='owner'?W('团队负责人','Team owner'):W('协作成员','Team member'));
  }
  for(const c of connections.filter(x=>x.selected||x.auth_state==='active')){
    const title=c.name||c.company||c.endpoint||W('企业空间','Company space');
    add(c.namespace_id,'home','office',title,
       [c.role==='admin'?W('企业管理员','Company administrator'):W('企业成员','Company member'),c.email].filter(Boolean).join(' · '));
  }
  if(!spaces.length)throw Error(W('没有可用的身份','No available identities'));
  d.spaces=spaces;
  d.host.innerHTML=spaces.map((x,i)=>svcRow(x.name,x.note,`<label class="svc-name">${W('首页名称','Home name')}<input maxlength="26" placeholder="${esc(x.name)}" value="${esc(svcAlias(x.ns,x.key))}" onchange="svcSaveAlias(${i},this)"></label>`,x.icon)).join('')+'<div id="svcStatus"></div>';
}
function svcSaveAlias(i,input){
  const d=svcPanel;if(!svcValid(d))return;
  const x=d.spaces[i],name=input.value.trim();
  try{
    if(name&&name!==x.name)localStorage.setItem(svcKey(x.ns,x.key),name);
    else{localStorage.removeItem(svcKey(x.ns,x.key));input.value='';}
  }catch{return svcStatus(d,W('本机存储不可用，名称未保存','Storage unavailable. Name not saved.'),true);}
  svcRail();svcStatus(d,W('已保存','Saved'));
}

async function svcFilesInit(d){
  d.files=await svcCall(d,'control.folders');
  if(!svcValid(d))return;
  d.saved=new Map();d.remote=false;
  svcFolderPick();
}
function svcFolderPick(root){
  const d=svcPanel;if(!svcValid(d)||d.busy)return;
  const choices=d.files.items.filter(f=>f.remote===d.remote);
  const prior=root===undefined?choices[0]:choices.find(x=>x.root===root);
  d.folder=prior?{...prior}:{root:root||'',user:'',count:0,remote:d.remote,deep:true};
  d.secret='';d.ticket=null;d.lost=false;d.ask=null;
  svcFolder(d);
}
function svcFolderTab(i){
  const d=svcPanel;if(!svcValid(d)||d.busy||d.remote===!!i)return;
  d.saved.set(d.remote,d.folder.root);
  d.remote=!!i;svcFolderPick(d.saved.get(d.remote));
}
function svcFolderLabel(path){
  if(!path||path.length<=42)return path;
  const parts=path.split(/[\\/]+/).filter(Boolean);
  if(parts.length<=2)return path;
  const separator=path.includes('\\')?'\\':'/';
  return parts[0]+separator+'…'+separator+parts.slice(-2).join(separator);
}
function svcFolder(d){
  if(!svcValid(d))return;
  const f=d.folder,remote=f.remote,active=!!d.ticket,has=!!f.rev;
  const choices=d.files.items.filter(g=>g.remote===remote);
  const choose=choices.length?`<label class="svc-row svc-pick"><b>${W('已保存的来源','Saved sources')}</b>
     <nt-select id="svcFolderList"><option value="-1" ${!has?'selected':''}>${remote?W('新增连接','Add connection'):W('新增目录','Add folder')}</option>
       ${choices.map((g,i)=>`<option value="${i}" title="${esc(g.root)}" translate="no" ${g.root===f.root&&has?'selected':''}>${esc(svcFolderLabel(g.root))}</option>`).join('')}</nt-select></label>`:'';
  const status=active?W('已连接','Connected'):d.lost?W('目录失联','Unavailable'):f.paused?W('已暂停','Paused'):W('待检查','Check first');
  const path=f.root||(remote?W('新增 WebDAV 连接','New WebDAV connection'):W('尚未选择文件夹','No folder selected'));
  const role=remote?[f.user||'WebDAV',W('只读访问','Read only')].join(' · '):W('本机 · 只读访问','Local · Read only');
  const inputs=!has&&(remote||d.manual)?`<div class="svc-fields">
      <label class="svc-field">${remote?W('WebDAV 地址','WebDAV URL'):W('绝对路径','Absolute path')}
        <input type="${remote?'url':'text'}" id="svcFolderPath" autocomplete="off" value="${esc(f.root)}" placeholder="${remote?'https://…/dav':W('输入现有文件夹完整路径','Enter a full folder path')}"></label>
       ${remote?`<label class="svc-field">${W('账号','User')}<input id="svcFolderUser" type="text" autocomplete="off" value="${esc(f.user)}"></label>
         <label class="svc-field">${W('密码','Password')}<input type="password" id="svcFolderPass" autocomplete="new-password"></label>`:''}</div>`:
       has&&remote&&d.lost?`<label class="svc-field">${W('更新密码','New password')}<input id="svcFolderPass" type="password" autocomplete="new-password"></label>`:'';
  const s=f.last,ready=f.root||inputs;
  const checked=active?W('可开始扫描','Ready to scan'):d.lost?W('重新连接后可续扫','Reconnect to resume'):W('先检查目录权限','Check folder permissions');
  const summary=active?(d.files.on?W('开始后保存此来源，随已开启的自动扫描更新','Scanning saves this source for automatic updates'):W('只扫描此来源一次。自动扫描未开启。','Scan only this source. Automatic scanning is off.')):
     W('仅新增或更新索引，保留原文件。未变更的文件自动跳过。','Only the index changes. Originals are untouched and unchanged files skipped.');
  d.host.innerHTML=`${svcTabs([W('本地文件夹','Local folders'),'WebDAV'],remote?1:0,'svcFolderTab')}
    <div class="svc-group">
      ${svcRow(svcFolderLabel(path),role,(remote?'':svcBtn(f.root?W('切换目录','Change folder'):W('选择文件夹','Choose folder'),'svcChooseFolder()'))+(ready?svcTag(status,!active):''),remote?'cloud':'folder')}
      ${choose}${inputs}
      ${!remote&&!has&&!d.manual?`<button class="nds-link" type="button" onclick="svcPanel.manual=true;svcFolder(svcPanel);$('svcFolderPath').focus()">${W('手动填写路径','Enter path manually')}</button>`:''}
      ${!ready?'':svcRow(W('扫描范围','Scope'),W('跳过隐藏文件、临时文件和 .cache 目录','Skips hidden and temporary files and .cache folders'),
        `<label><input id="svcDeep" type="checkbox" ${f.deep?'checked':''}>${W('包含子目录','Include subfolders')}</label>`)
      +svcRow(checked,summary,svcBtn(active?W('开始扫描','Start scan'):d.lost?W('重新连接','Reconnect'):W('检查连接','Check connection'),
        active?'svcFolderSend("scan")':'svcFolderSend("check")',true,!f.root&&!inputs,'svcFolderRun'))}
    </div><div id="svcStatus"></div>
    ${!has?'':`<h3>${W('最近一次扫描','Last scan')}</h3>`}
    ${s?`<div class="svc-group">${svcRow(W('第 '+f.scans+' 次 · 新增或更新 '+s.new+' 份，跳过 '+s.skipped+' 份',
         'Scan '+f.scans+' · '+s.new+' indexed · '+s.skipped+' skipped'),
        [svcDate(s.at),s.denied?W(s.denied+' 处无法访问',s.denied+' unavailable'):s.failed?W('保存失败','Write failed'):W('全部可访问','All accessible'),
          s.limited?W('已达到单轮上限，可继续扫描','Batch limit reached. Scan again to continue.'):''].filter(Boolean).join(' · '))}
         ${s.error?svcNote(esc(oneLang(s.error)),true):''}</div>`:has?`<p>${W('暂无扫描记录','No scans yet')}</p>`:''}
    ${has?`<div class="svc-group">${svcRow(W('此目录已有 '+f.count+' 份索引',f.count+' indexed files'),W('移除后可重新扫描，原件不受影响','Rescan at any time. Your originals are untouched.'),
        svcBtn(W('移除索引','Remove index'),'svcFolderAsk("remove")',false,!f.count)+svcBtn(W('断开来源','Disconnect'),'svcFolderAsk("detach")'))}</div>
        <div id="svcRemoveAsk"></div>`:''}`;
  const heading=d.host.querySelector('.svc-row .svc-copy b');
  heading.title=path;heading.setAttribute('aria-label',path);
  if(choices.length){
    $('svcFolderList').title=f.root||'';
    $('svcFolderList').onchange=e=>svcFolderPick(choices[+e.target.value]?.root||'');
  }
  if($('svcFolderPass'))$('svcFolderPass').value=d.secret;
  const edit=()=>{
    if(!svcValid(d)||d.busy)return;
    if($('svcDeep'))f.deep=$('svcDeep').checked;
    if($('svcFolderPath'))f.root=$('svcFolderPath').value.trim();
    if($('svcFolderUser'))f.user=$('svcFolderUser').value.trim();
    if($('svcFolderPass'))d.secret=$('svcFolderPass').value;
    const run=$('svcFolderRun');
    if(d.ticket){
      // Rechecking must not replace the input while it is being edited.
      d.ticket=null;
      const pill=d.host.querySelector('.svc-pill'),row=run.closest('.svc-row');
      if(pill){pill.textContent=W('待检查','Check first');pill.classList.add('warn');}
      row.querySelector('b').textContent=W('连接信息已更改','Connection changed');
      row.querySelector('small').textContent=W('重新检查后再扫描','Check the connection again before scanning');
      run.textContent=W('检查连接','Check connection');run.onclick=()=>svcFolderSend('check');
    }
    if($('svcFolderPath')){
      heading.title=f.root;heading.textContent=svcFolderLabel(f.root)||W('尚未选择来源','No source selected');
      heading.setAttribute('aria-label',f.root||heading.textContent);
    }
    run.disabled=!f.root;
    svcStatus(d,'');
  };
  for(const id of ['svcFolderPath','svcFolderPass','svcFolderUser','svcDeep'])if($(id))$(id).oninput=edit;
}
async function svcChooseFolder(){
  const d=svcPanel;if(!svcValid(d)||d.busy)return;
  svcBusy(d,true);
  try{
    const r=await postJ('/api/files/pick',{});
    if(!svcValid(d))return;
    svcBusy(d,false);
    if(!r.path)return;
    d.manual=false;svcFolderPick(r.path);
  }catch(e){
    if(!svcValid(d))return;
    svcBusy(d,false);d.manual=true;svcFolderPick('');svcStatus(d,esc(e.message),true);
  }finally{svcBusy(d,false);}
}
function svcFolderAsk(op){
  const d=svcPanel;if(!svcValid(d)||d.busy)return;
  const f=d.folder;if(!f?.rev)return;
  d.ask=op;
  const msg=op==='remove'?
    W('移除「'+f.root+'」的 '+f.count+' 份索引和用于重建的本机索引内容？将暂停此目录的自动扫描。原文件保留。',
      'Remove '+f.count+' index entries and local indexing data from '+f.root+'? This pauses scans for this folder and keeps every original.'):
    W('断开「'+f.root+'」并停止扫描？现有索引保留。','Disconnect '+f.root+' and stop scanning? Existing indexes are kept.');
  $('svcRemoveAsk').innerHTML=svcNote(esc(msg)+`<div class="svc-tools">${svcBtn(W('取消','Cancel'),'svcFolder(svcPanel)')}
    ${svcBtn(op==='remove'?W('确认移除索引','Remove index'):W('确认断开','Disconnect'),'svcFolderSend("'+op+'")','danger',false,'svcRemoveConfirm')}</div>`,true);
  $('svcRemoveAsk').scrollIntoView({block:'nearest'});
}
async function svcFolderSend(op){
  const d=svcPanel;if(!svcValid(d)||d.busy)return;
  const f=d.folder,del=['remove','detach'].includes(op);
  if(del&&d.ask!==op||op==='scan'&&!d.ticket)return;
  const args={root:f.root,remote:f.remote,user:f.user,rev:f.rev,deep:f.deep,confirmed:op!=='check',count:f.count};
  if(!del){args.password=d.secret;args.ticket=d.ticket;}
  svcBusy(d,true);svcStatus(d,op==='scan'?W('正在扫描…','Scanning…'):W('正在核对…','Checking…'));
  try{
    const r=await svcCall(d,'control.'+op,args);
    if(!svcValid(d))return;
    if(op==='check'){
      d.ticket=r.ticket;f.root=r.root;d.lost=false;svcFolder(d);return;
    }
    d.files=r;d.manual=false;svcBusy(d,false);
    svcFolderPick(op==='detach'?undefined:f.root);
    if(r.scan?.error){d.lost=!!r.scan.denied;svcFolder(d);}
    svcStatus(d,esc(op==='detach'?W('已断开，现有索引保留','Disconnected. Index kept.'):op==='remove'?W('已移除 '+r.removed+' 份索引。','Removed '+r.removed+' entries.'):
      r.scan?.error||W('已完成本次扫描','Scan complete')),!!r.scan?.error);
    if(typeof loadPlatforms==='function')loadPlatforms().catch(()=>{});
  }catch(e){
    if(!svcValid(d))return;
    d.ticket=null;d.lost=!del;svcFolder(d);
    svcStatus(d,esc(e.message)+' '+svcBtn(W('刷新来源','Refresh sources'),'svcFilesInit(svcPanel).catch(e=>svcError(svcPanel,e))'),true);
  }finally{svcBusy(d,false);}
}

const svcInputDay=t=>{const x=new Date(t);x.setMinutes(x.getMinutes()-x.getTimezoneOffset());return x.toISOString().slice(0,10);};
const svcTraceSource=k=>({
  'wechat-local':W('微信本机','WeChat local'),'wechat-chat':W('微信导入','WeChat import'),weixin:W('微信','WeChat'),
  telegram:'Telegram',feishu:W('飞书','Feishu'),files:W('文件','Files'),mail:W('邮箱','Mail'),dom:W('网页内容','Page'),
  proxy:W('本机代理','Local proxy'),extension:W('浏览器扩展','Extension'),sync:W('同步','Sync'),
  xiaohongshu:W('小红书','RedNote'),douyin:W('抖音','Douyin'),youtube:'YouTube',bilibili:'Bilibili',taobao:W('淘宝','Taobao')
})[k]||W('其他来源','Other source');
async function svcTraceInit(d){
  d.day=svcInputDay(Date.now());d.catalog=[];
  await svcTraceLoad(d);
}
async function svcTraceLoad(d,more=false){
  if(!svcValid(d))return;
  const seq=++d.seq;
  const start=new Date(d.day+'T00:00:00'),end=new Date(+start);end.setDate(start.getDate()+1);
  d.host.setAttribute('aria-busy','true');
  try{
    const result=await svcCall(d,'capture.list',{start:+start/1000,end:+end/1000,offset:more?d.catalog.length:0});
    if(!svcValid(d)||d.seq!==seq)return;
    d.catalog=more?[...d.catalog,...result.items]:result.items;d.more=result.more;
    svcTrace(d);
  }catch(e){if(svcValid(d)&&d.seq===seq)svcError(d,e);}
  finally{if(svcValid(d)&&d.seq===seq)d.host.removeAttribute('aria-busy');}
}
function svcTrace(d){
  if(!svcValid(d))return;
  d.record=null;d.ask=null;d.expanded=false;
  const sources=d.sources=Array.from(new Set(d.catalog.map(r=>r.source)));
  if(!sources.includes(d.source))d.source=sources[0];
  const candidate=d.catalog.filter(r=>r.source===d.source);
  const start=new Date(d.day+'T00:00:00'),end=new Date(+start);end.setDate(end.getDate()+1);
  const hours=d.hours=Array.from({length:Math.round((end-start)/3600000)},(_,i)=>+start/1000+i*3600).reverse();
  if(!hours.includes(d.hour))d.hour=candidate[0]?.hour||hours.find(t=>t<=Date.now()/1000)||hours[0];
  const apis=d.apis=candidate.filter(r=>r.hour===d.hour);
  const next=apis.find(r=>r.tag===d.tag)||apis[0];d.tag=next?.tag;
  const entries=apis.map(r=>r.api+(r.api.includes('…')||apis.filter(a=>a.api===r.api).length>1?' · '+r.tag.slice(0,5):''));
  const time=t=>String(new Date(t*1000).getHours()).padStart(2,'0')+':00';
  d.host.innerHTML=`<div class="svc-fields filter">
      ${svcSelect('svcSourceType',W('来源','Source'),sources.length?sources.map(svcTraceSource):[W('暂无请求','No requests')],sources.indexOf(d.source),'svcChooseSource',!sources.length)}
      <label class="svc-field">${W('日期','Date')}<input id="svcDay" type="date" min="1970-01-01" max="${svcInputDay(Date.now())}" value="${esc(d.day)}"></label>
      ${svcSelect('svcHour',W('时段','Hour'),hours.map(t=>time(t)+'–'+time(t+3600)),hours.indexOf(d.hour),'svcChooseHour')}
      ${svcSelect('svcApi',W('接口','Endpoint'),entries.length?entries:[W('暂无请求','No requests')],apis.indexOf(next),'svcChooseApi',!entries.length)}
    </div>
    <div id="svcTraceBody" aria-live="polite"></div>
    <div id="svcUndo"></div><div id="svcStatus"></div>
    <div class="svc-tools">${svcBtn(W('刷新记录','Refresh'),'svcTraceLoad(svcPanel)')}
       ${d.more?svcBtn(W('加载更多接口','More endpoints'),'svcTraceLoad(svcPanel,true)'):''}</div>`;
  d.host.removeAttribute('aria-busy');
  $('svcDay').onchange=e=>{if(e.target.value&&e.target.validity.valid){d.day=e.target.value;d.hour=null;svcTraceLoad(d);}};
  svcUndoBlock(d);
  svcTraceRead(d,next);
}
function svcChooseSource(i){
  const d=svcPanel;d.source=d.sources[i];d.tag=d.hour=null;svcTrace(d);
}
function svcChooseHour(i){
  const d=svcPanel;d.hour=d.hours[i];d.tag=null;svcTrace(d);
}
function svcChooseApi(i){
  const d=svcPanel;d.tag=d.apis[i]?.tag;svcTrace(d);
}
async function svcTraceRead(d,next){
  const seq=++d.seq;
  if(!next){svcTraceDraw(d);return;}
  $('svcTraceBody').innerHTML=`<p>${W('核对中…','Checking…')}</p>`;
  try{
    const current=await svcCall(d,'capture.inspect',{id:next.id});
    if(!svcValid(d)||seq!==d.seq)return;
    d.record=current;svcTraceDraw(d);
  }catch(e){
    if(svcValid(d)&&seq===d.seq)$('svcTraceBody').innerHTML=svcNote(esc(e.message),true);
  }
}
function svcTraceDraw(d){
  if(!svcValid(d))return;
  const r=d.record;
  const count=r?.items||0,stored=r?.found||0;
  const steps=[W('采集','Capture'),W('解析','Parse'),W('存储','Storage')];
  const result=[r?W('已收到','Received'):W('无请求','No request'),!r?W('未解析','Not parsed'):r.state==='unmapped'?W('缺映射','No rule'):
    r.state==='unreadable'?W('格式不符','Not JSON'):!count?W('无条目','No items'):W('已解析','Parsed'),
    !stored?W('未入库','Not found'):stored<count?W('部分在库','Partial'):W('已入库','Found')];
  let title,text,buttons='';
  if(!r){
    title=W('未发现请求','No request found');text=W('检查采集开关，回到来源刷新一次','Check capture settings and refresh the source');
    buttons=svcBtn(W('查看来源','View sources'),'srcOpen()');
  }else if(!count){
    title=r.state==='unmapped'?W('缺少字段映射','No matching mapping'):W('尚未提取条目','No items extracted');
    text=W('检查来源和字段映射后，刷新本页重新核对','Review the source and mapping, then refresh here');
    buttons=svcBtn(W('查看映射','Check mappings'),"tab('ep')");
  }else{
    title=W('已匹配 '+stored+' / '+count+' 条记录',stored+' / '+count+' records matched');
    text=W('以当前映射核对唯一编号，不代表历史写入次数','Checks distinct IDs using current rules. Not a historical write count.');
    if(stored<count)buttons=svcBtn(W('重新解析此条','Reprocess this request'),'svcTraceAsk("retry")',true);
    else buttons=svcBtn(W('刚记下','Records'),"tab('pr')");
  }
  const clean=r&&{source:svcTraceSource(r.source),at:svcDate(r.ts),path:r.api,status:r.state,items:count,matched:stored};
  $('svcTraceBody').innerHTML=`<div class="svc-process">${steps.map((x,i)=>`<div><small>${x}</small><h3>${result[i]}</h3></div>`).join('')}</div>
    <div class="svc-group">${svcRow(title,text,buttons)}
     ${r?svcRow(W('请求详情','Request details'),W('仅显示接口、状态、时间和条数，不含凭据和消息正文','Endpoint, status, time and counts only. No credentials or messages.'),
       svcBtn(d.expanded?W('收起','Hide'):W('查看脱敏 JSON','View redacted JSON'),'svcPanel.expanded=!svcPanel.expanded;svcTraceDraw(svcPanel)'))+
        (d.expanded?`<pre translate="no">${esc(JSON.stringify(clean,null,2))}</pre>`:'')+
       svcRow(W('清理请求记录','Clear request'),svcDate(r.ts)+W(' · 只清理这一条，保留已入库的内容',' · Only this request. Stored items are kept.'),
       svcBtn(W('清理','Clear'),'svcTraceAsk("clear")')):''}</div><div id="svcTraceAsk"></div>`;
}
function svcTraceAsk(op){
  const d=svcPanel,r=d?.record;
  if(!svcValid(d)||!r||d.busy)return;
  d.ask=op;
  const msg=op==='clear'?W('只清理这 1 条原始请求。保留历史成品与消息。仅最近一次清理可在 60 秒内撤销。',
    'Clear just this raw request? Pieces and messages are kept. Only the last removal can be undone for 60 seconds.'):
    W('按当前映射重新写入，沿用采集时间','Reprocess this request with current rules and its original timestamp');
  $('svcTraceAsk').innerHTML=svcNote(esc([svcTraceSource(r.source),svcDate(r.ts),r.api,msg].join(' · '))+
    `<div class="svc-tools">${svcBtn(W('取消','Cancel'),'svcPanel.ask=null;svcTraceDraw(svcPanel)')}
     ${svcBtn(op==='clear'?W('确认清理','Confirm removal'):W('确认重试','Reprocess'),'svcTraceSend("'+op+'")',op==='clear'?'danger':true,false,'svcTraceConfirm')}</div>`,true);
  $('svcTraceAsk').scrollIntoView({block:'nearest'});
}
function svcUndoBlock(d){
  if(!svcValid(d))return;
  clearTimeout(d.undoTimer);
  $('svcUndo').innerHTML=d.undo&&d.until>Date.now()?svcNote(W('已清理 1 条请求','Cleared one request')+
      svcBtn(W('撤销清理','Undo removal'),'svcTraceSend("undo")',false,false,'svcTraceUndo')):'';
  if(d.undo&&d.until>Date.now())d.undoTimer=setTimeout(()=>svcUndoBlock(d),d.until-Date.now()+20);
}
async function svcTraceSend(op){
  const d=svcPanel;
  if(!svcValid(d)||d.busy||op!=='undo'&&op!==d.ask)return;
  svcBusy(d,true);
  try{
    const r=await svcCall(d,'capture.'+op,op==='undo'?{confirmed:true,undo:d.undo}:{id:d.record.id,key:d.record.key,confirmed:true});
    if(!svcValid(d))return;
    d.ask=null;
    if(op==='retry'){d.record=r;svcTraceDraw(d);svcStatus(d,W('已重新核对符合当前映射的内容','Checked the current mapping'));}
    else{d.undo=r.undo;d.until=Date.now()+(r.seconds||0)*1000;await svcTraceLoad(d);if(op==='undo')svcStatus(d,W('已恢复该请求','Request restored'));}
  }catch(e){svcStatus(d,esc(e.message),true);}
  finally{svcBusy(d,false);}
}

async function svcOrgInit(d){
  const e=await req('/api/enterprise');
  if(!svcValid(d))return;
  if(e.namespace!==d.ns||e.epoch!==d.epoch)throw Error(W('身份已变动，需重新进入','Identity changed. Reopen settings.'));
  d.connections=e.connections||[];
  d.index=Math.max(0,d.connections.findIndex(x=>x.selected));
  d.tab=0;d.inspected={};svcOrg(d);
}
function svcOrgPick(i){
  const d=svcPanel;if(!svcValid(d)||!d.connections[i])return;
  d.index=i;d.tab=0;svcOrg(d);
}
function svcOrgTab(i){
  const d=svcPanel;if(!svcValid(d))return;
  d.tab=i;svcOrg(d);
}
const svcOrgOwner=(d,c)=>!!c&&c.selected&&c.auth_state==='active'&&!c.needs_renewal&&c.namespace_id===d.ns&&c.role==='admin';
const svcRole=r=>({admin:W('企业管理员','Company administrator'),member:W('企业成员','Member'),guest:W('只读访客','Guest')})[r];
const svcOrgTitle=c=>{try{return new URL(c.endpoint).host;}catch{return c.endpoint||c.instance_id;}};
function svcOrg(d){
  const c=d.connections[d.index],id=++d.seq;
  const state=c?.auth_state==='active'&&!c.needs_renewal;
  const role=svcRole(c?.role)||W('尚未验证','Not verified');
  const control=svcBtn(W('连接企业','Connect'),'entOpen()',true);
  const admin=svcOrgOwner(d,c),current=state&&c.selected&&c.namespace_id===d.ns;
  const canAct=current&&!d.inspected[c?.namespace_id]?.changed;
  const services=[W('服务','Service'),W('成员','Members'),W('数据与备份','Data & backups')];
  const choices=d.connections.map(x=>svcOrgTitle(x)+' · '+x.email);
  const top=(choices.length>1?`<div class="svc-fields">${svcSelect('svcInstance',W('实例','Instance'),choices,d.index,'svcOrgPick')}</div>`:'')+svcTabs(services,d.tab,'svcOrgTab');
  if(!c){
    d.host.innerHTML=top+svcRow(W('未连接企业服务','No enterprise connection'),
      [W('输入服务地址，核对实例与公钥后登录','Verify instance and public key before signing in'),W('连接后按当前身份查看成员','Sign in to view members'),W('备份只处理已授权的企业数据','Backups require enterprise access')][d.tab],control,'office');
    return;
  }
  const item=d.inspected[c.namespace_id];
  const status=item?.changed?W('公钥待核对','Verify key'):!state?W('需重新验证','Renew access'):current?W('已连接','Connected'):W('已保存','Saved');
  const scope=svcRow(svcOrgTitle(c),W('实例 ','Instance ')+c.instance_id+' · '+role,svcTag(status,!canAct),'office');
  const connect=svcBtn(W('管理连接','Manage connections'),'entOpen()');
  const choose=svcBtn(W('切换身份','Switch identity'),'svcOrgSelect(this)',true);
  const manage=(title,panel)=>svcBtn(title,'svcOrgAdmin("'+panel+'")');
  const results=`<div id="svcOrgData"></div><div id="svcStatus"></div>`;
  let html='';
  if(d.tab===0){
    const short=item?.fingerprint||W('正在读取…','Reading…');
    html=scope+svcRow(W('公钥指纹','Key fingerprint'),short,svcBtn(W('核对公钥','Verify key'),'svcOrgProbe(this)'))+
      (item?.changed?svcNote(W('服务的实例或公钥已改变，管理操作已暂停。先向管理员独立核实，再重新连接。','The instance or key changed. Check with an administrator before reconnecting.'),true):'')+
      svcRow(W('模型与策略','Models & policies'),W('仅使用获授权的企业资料。个人记忆与私聊不共享。','Only authorized company material is used. Private memory and chats are excluded.'),
        admin&&canAct?manage(W('配置模型','Models'),'models'):'')+
      `<h3>${W('操作记录 · 仅此实例','Activity · this instance')}</h3>`;
  }else if(d.tab===1){
    html=scope+svcRow(W('成员权限','Member access'),W('只显示本实例中你有权查看的成员','Only members you may view are shown'),
      admin&&canAct?manage(W('管理成员','Manage members'),'users'):canAct?svcBtn(W('查看团队','View team'),"tab('tm')"):'');
  }else{
    html=scope+svcRow(W('数据与备份','Data & backups'),W('仅限此实例的企业数据，不包含本机个人资料。创建和恢复前需要另行确认。','Backups cover this instance only. Creation and restore require confirmation.'),
       admin&&canAct?manage(W('管理备份','Manage backups'),'storage'):'');
  }
  d.host.innerHTML=top+`<div class="svc-group">${html}</div>`+results+`<div class="svc-tools">${connect}${state&&!current&&!item?.changed?choose:''}${admin&&canAct?manage(W('操作记录','Activity log'),'audit'):''}</div>`;
  if(!item&&c.server_pub){
    crypto.subtle.digest('SHA-256',new TextEncoder().encode(c.server_pub)).then(bytes=>{
      if(!svcValid(d)||id!==d.seq)return;
      const fingerprint=Array.from(new Uint8Array(bytes),x=>x.toString(16).toUpperCase().padStart(2,'0')).join(':');
      d.inspected[c.namespace_id]={fingerprint:'SHA-256 · '+fingerprint};
      if(d.tab===0)$('svcPanel').querySelectorAll('.svc-group .svc-copy small')[1].textContent=d.inspected[c.namespace_id].fingerprint;
    });
  }
  if(admin&&canAct)return svcOrgData(d,id);
  $('svcOrgData').innerHTML=`<p>${!current?W('先切换到该实例，预览不会改变身份','Select this instance to continue. Preview does not change identity.'):
    W('仅当前实例的企业管理员可访问','Only administrators of this instance have access')}</p>`;
}
async function svcOrgData(d,seq){
  const c=d.connections[d.index],target=['audit','users','storage'][d.tab];
  if(!svcOrgOwner(d,c))return;
  try{
    const r=await postJ('/api/teams',{enterprise_admin:{action:target,page:1,size:10}});
    if(!svcValid(d)||d.seq!==seq)return;
    const list=Array.isArray(r.list)?r.list:[];
    const text=target==='storage'?svcRow(W('当前数据量','Storage'),W('数据库 ','Database ')+fmtBytes(r.storage?.database_bytes||0)+' · '+W('备份 ','Backups ')+fmtBytes(r.storage?.backups_bytes||0)):'';
    const rows=list.map(a=>target==='users'?svcRow(a.email||a.nick||'#'+a.id,svcRole(a.role)||a.role||'',svcTag(a.state==='active'?W('正常','Active'):W('已停用','Disabled'),a.state!=='active')):
      target==='audit'?svcRow(tmAuditName(a.action||''),svcDate(a.at)+' · #'+(a.actor??'—')):svcRow(a.created?svcDate(a.created):W('备份','Backup'),a.bytes?fmtBytes(a.bytes):'',svcTag(a.state==='ready'?W('已完成','Ready'):a.state==='creating'?W('正在备份','Creating'):W('未完成','Failed'),a.state!=='ready')));
    $('svcOrgData').innerHTML=text+(rows.join('')||`<p>${[W('暂无管理员变更','No administrator changes'),W('暂无成员','No members'),W('尚未创建备份','No backups yet')][d.tab]}</p>`);
  }catch(e){if(svcValid(d)&&d.seq===seq)svcStatus(d,esc(e.message)+' '+svcBtn(W('重试','Retry'),'svcOrg(svcPanel)'),true);}
}
async function svcOrgProbe(btn){
  const d=svcPanel;if(!svcValid(d))return;
  const c=d.connections[d.index],seq=d.seq;btn.disabled=true;
  try{
    const probe=await postJ('/api/enterprise',{action:'probe',address:c.endpoint});
    if(!svcValid(d)||seq!==d.seq)return;
    const changed=probe.instance_id!==c.instance_id||!probe.server_public_key||probe.server_public_key!==c.server_pub;
    if(changed){d.inspected[c.namespace_id]={...d.inspected[c.namespace_id],changed:true};svcOrg(d);}
    else svcStatus(d,W('与此连接保存的实例和公钥一致','The instance and public key match the saved connection'));
  }catch(e){if(svcValid(d)&&seq===d.seq)svcStatus(d,esc(e.message),true);}
  finally{btn.disabled=false;}
}
async function svcOrgSelect(btn){
  const d=svcPanel;if(!svcValid(d))return;
  const c=d.connections[d.index];
  if(!c||c.selected||c.auth_state!=='active'||c.needs_renewal||d.inspected[c.namespace_id]?.changed)return;
  await entChoose('select',c.namespace_id,btn);
  if(svcValid(d)&&$('entError').textContent)svcStatus(d,esc($('entError').textContent),true);
}
async function svcOrgAdmin(panel){
  const d=svcPanel;if(!svcValid(d))return;
  const c=d.connections[d.index],seq=d.seq;
  if(!svcOrgOwner(d,c)||d.inspected[c.namespace_id]?.changed)return;
  try{
    const next=await req('/api/teams');
    if(!svcValid(d)||d.seq!==seq)return;
    if(next.namespace!==d.ns||next.epoch!==d.epoch||next.realm!=='enterprise'||next.enterprise_role!=='admin')throw Error(W('需重新核对企业身份','Verify enterprise access again'));
    tm=next;await tmAdminOpen(panel);
  }catch(e){if(svcValid(d)&&d.seq===seq)svcStatus(d,esc(e.message),true);}
}

// Store a draft only in this window. Nothing is queued until the final confirmation.
const svcWorkspaces=new Map();
function svcMaintInit(d){
  const key=svcKey(d.ns,'maintenance');
  if(!svcWorkspaces.has(key))svcWorkspaces.set(key,{value:'',contact:'',kind:'problem'});
  d.form=svcWorkspaces.get(key);d.tab=d.part==='feedback'?1:0;
  d.update=updInfo||{};d.preview=false;
  svcMaint(d);
  if(!d.tab)svcUpdateCheck(d);
}
function svcMaint(d){
  if(!svcValid(d))return;
  d.tr=W;
  d.host.innerHTML='<div id="svcMaintPage"></div><div id="svcStatus"></div>';
  d.tab?svcFeedback(d):svcUpdate(d);
  if(d.notice)svcStatus(d,esc(d.notice),!!d.failed);
}
function svcUpdate(d){
  if(!svcValid(d)||d.tab!==0)return;
  const u=d.update||{},tr=d.tr;
  const version=u.current||state?.version||'';
  const label='Nuttle '+version+((u.available&&u.version)?' → '+u.version:'');
  const ready=!!u.ready,working=!!(d.working||u.downloading)&&!ready&&!d.paused;
  const dev=u.dev&&!d.error;
  const note=dev?tr('开发版 · 仅随本机重新编译更新','Developer build · updates when rebuilt locally'):d.checking?tr('正在检查版本…','Checking for updates…'):
    d.error?'':(ready?tr('下载完成。保存工作后可手动重启。','Downloaded. Restart when ready.'):
    working?tr('正在下载更新…','Downloading update…'):
    d.paused?tr('已暂停，下载进度已保留','Paused. Progress saved.'):
    u.available?tr('当前版本可以继续使用','You can keep using this version'):tr('当前已是最新版本','Up to date'));
  const button=!u.available?svcBtn(tr('检查更新','Check for updates'),'svcUpdateCheck(svcPanel)',true,d.checking):
    ready?svcBtn(tr('保存工作后重启…','Restart and install…'),'svcInstall()',true):
    working?svcBtn(tr('暂停下载','Pause download'),'svcDownload(true)',false,d.stopping):
    svcBtn(d.paused||d.error?tr('继续下载','Resume download'):tr('下载更新','Download update'),'svcDownload(false)',true,d.checking||d.stopping);
  $('svcMaintPage').innerHTML=svcRow(label,note,svcBtn(tr('版本说明','Release notes'),'verOpen()')+(dev?'':button))
    +(working?'<progress id="svcProgress" max="100"></progress>':'')+(d.error?svcNote(esc(d.error),true):'')
    +(u.dev?'':svcRow(tr('自动下载更新','Download updates automatically'),tr('下载已签名的更新包，下次启动时安装','Download a signed update for the next launch'),
      `<button type="button" role="switch" id="svcAuto" class="track" aria-checked="${u.auto!==false}" aria-label="${tr('自动下载更新','Download updates automatically')}" onclick="svcAutoChange(this)"><span class="knob"></span></button>`));
  clearTimeout(d.progress);
  if(working)svcProgressPoll(d);
}
async function svcAutoChange(btn){
  const d=svcPanel;if(!svcValid(d))return;
  const on=btn.getAttribute('aria-checked')!=='true';btn.disabled=true;btn.setAttribute('aria-checked',String(on));
  try{
    await postJ('/api/update/auto',{on});
    if(svcValid(d))d.update.auto=on;
  }catch(e){if(svcValid(d)){btn.setAttribute('aria-checked',String(!on));svcStatus(d,esc(e.message),true);}}
  finally{btn.disabled=false;}
}
async function svcUpdateCheck(d){
  if(!svcValid(d)||d.checking)return;
  d.error='';d.checking=true;svcUpdate(d);
  try{
    const u=await req('/api/update');
    if(!svcValid(d))return;
    updInfo=d.update=u;
    d.paused=u.available&&!u.ready&&!!(await req('/api/update/progress').catch(()=>null))?.paused;
  }catch(e){if(svcValid(d))d.error=e.message;}
  finally{d.checking=false;svcUpdate(d);}
}
async function svcProgressPoll(d){
  if(!svcValid(d)||d.tab!==0)return;
  const bar=$('svcProgress');if(!bar)return;
  const info=await req('/api/update/progress').catch(()=>null);
  if(!svcValid(d)||!bar.isConnected)return;
  if(info?.total)bar.value=Math.min(100,info.downloaded/info.total*100);
  if(info&&!info.downloading&&!d.working&&!d.checking)return svcUpdateCheck(d);
  d.progress=setTimeout(()=>svcProgressPoll(d),900);
}
async function svcDownload(pause){
  const d=svcPanel;
  if(!svcValid(d)||d.update?.dev||!d.update?.available||d.stopping||(!pause&&d.working))return;
  const version=d.update.version,seq=++d.seq;
  d.stopping=pause;d.working=!pause;d.error='';d.paused=false;svcUpdate(d);
  try{
    const r=await postJ('/api/update/download',{version,action:pause?'pause':'start'});
    if(!svcValid(d)||seq!==d.seq)return;
    d.paused=!!r.paused;d.update.downloading=false;
    if(r.ready)d.update.ready=true;
  }catch(e){if(svcValid(d)&&seq===d.seq){d.error=e.message;d.update.downloading=false;}}
  finally{if(svcValid(d)&&seq===d.seq){d.working=d.stopping=false;svcUpdate(d);}}
}
async function svcInstall(){
  const d=svcPanel;if(!svcValid(d)||d.tab!==0||!d.update.ready||d.update.dev)return;
  const expected=d.update.version;await svcUpdateCheck(d);
  if(!svcValid(d)||d.tab!==0||d.error||d.update.version!==expected||!d.update.ready)return;
  return updInstall();
}

function svcFeedback(d){
  if(!svcValid(d)||d.tab!==1)return;
  const f=d.form,tr=d.tr,block=!!f.sending;
  const t=tr('问题反馈','Feedback');
  const diag=f.diag?`<pre translate="no">${esc(JSON.stringify(f.diag,null,2))}</pre>`:'';
  const note=tr('发送描述、版本号和安装标识；诊断信息需手动附加','Sends the description, app version and installation ID. Diagnostics are optional.');
  $('svcMaintPage').innerHTML=`<div class="svc-fields">
      ${svcSelect('svcKind',tr('类型','Type'),[tr('遇到问题','Problem'),tr('功能建议','Feature request')],f.kind==='problem'?0:1,'svcFeedbackKind',block)}
      <label class="svc-field">${tr('联系方式（选填）','Contact (optional)')}<input id="svcContact" maxlength="120" value="${esc(f.contact)}" ${block?'disabled':''}></label>
    </div>
    <textarea id="svcFeedbackText" rows="4" maxlength="500" aria-label="${t}" placeholder="${tr('发生了什么？勿填写敏感信息。','What happened? Omit sensitive information.')}" ${block?'readonly':''}>${esc(f.value)}</textarea>
    <p>${note}</p><div class="svc-tools">
      ${svcBtn(d.preview?tr('收起诊断','Hide diagnostics'):tr('预览诊断','Preview diagnostics'),'svcDiagPreview(this)',false,block)}
      ${f.attached?svcBtn(tr('撤回诊断','Remove attachment'),'svcAttach(false)',false,block):''}
      ${svcBtn(tr('我的反馈','My feedback'),'fbMineOpen()',false,block)}
      ${LANG==='en'?'':svcBtn('用户群','grpOpen(this)',false,block)}
      <span class="grow"></span>${f.attached?svcTag(tr('已附加诊断','Diagnostics attached')):''}
      ${svcBtn(block?tr('提交中…','Submitting…'):tr('提交反馈','Submit feedback'),'svcFeedbackSend()',true,block||!f.value.trim(),'svcSend')}</div>
    ${d.preview?svcNote(diag+(f.attached?'':svcBtn(tr('附加诊断','Attach diagnostics'),'svcAttach(true)'))):''}`;
  $('svcFeedbackText').oninput=e=>{f.value=e.target.value;$('svcSend').disabled=!f.value.trim();svcStatus(d,'');};
  $('svcContact').oninput=e=>f.contact=e.target.value;
}
function svcFeedbackKind(i){svcPanel.form.kind=i?'request':'problem';}
function svcAttach(on){
  const d=svcPanel;if(!svcValid(d))return;
  d.form.attached=on&&!!d.form.diag;d.preview=false;svcFeedback(d);
}
async function svcDiagPreview(btn){
  const d=svcPanel;if(!svcValid(d))return;
  if(d.preview){d.preview=false;svcFeedback(d);return;}
  btn.disabled=true;
  try{
    const info=d.form.attached?d.form.diag:await postJ('/api/feedback/diag',{platform:'desktop',packs:[],plugins:[]});
    if(!svcValid(d)||!btn.isConnected||d.tab!==1)return;
    d.form.diag=Object.fromEntries(['app_version','os','arch','ui_lang','paused','platform'].map(k=>[k,info[k]]));
    d.preview=true;svcFeedback(d);
  }catch(e){svcStatus(d,esc(e.message),true);}
  finally{btn.disabled=false;}
}
async function svcFeedbackSend(){
  const d=svcPanel,f=d?.form;
  if(!svcValid(d)||f.sending||d.tab!==1||!f.value.trim())return;
  const b={platform:'desktop',kind:f.kind,text:f.value.trim(),contact:f.contact.trim(),diag:f.attached?f.diag:null};
  f.sending=true;d.preview=false;d.notice='';svcStatus(d,'');svcFeedback(d);
  try{
    const r=await postJ('/api/feedback',b);
    f.value=f.contact='';f.attached=false;f.diag=null;d.failed=false;
    d.notice=r.push?.sent?d.tr('反馈已发送','Feedback sent'):d.tr('已存本机，联网后自动发送','Queued locally. Will send when online.');
  }catch(e){d.failed=true;d.notice=d.tr('提交失败，已保留草稿。','Failed. Draft kept. ')+e.message;}
  finally{
    f.sending=false;
    if(svcValid(d)&&d.tab===1){svcFeedback(d);svcStatus(d,esc(d.notice),d.failed);}
    else if(svcValid(svcPanel)&&svcPanel.form===f&&svcPanel.tab===1)svcMaint(svcPanel);
  }
}
