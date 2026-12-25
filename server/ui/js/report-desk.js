// Confirm report scope and actual recipients on the same screen.
let reportDesk=null;
function reportLive(d){
  return !!d&&d===reportDesk&&view==='sc'&&d.gen===teamPageGeneration&&resumeAllowed()&&
    teamPageScope?.namespace===d.identity.namespace&&teamPageScope.epoch===d.identity.epoch;
}
function reportClose(){
  if(!reportDesk)return;
  reportDesk=null;
  $('sendDesk').hidden=true;$('sendDesk').replaceChildren();
  if(scIn==='delivery')scPlace('scPhone');
  if($('ndsActions').dataset.kind==='report'&&$('ndsActions').open)ndsActionReset();
}
function reportCall(d,action,b={}){
  if(!reportLive(d))throw Error(W('身份已变化','Identity changed'));
  return postJ('/api/bot/desk',{action:'outbox.'+action,...d.identity,revision:d.state?.rev,...b});
}
const reportTiming=()=>[W('仅手动','Manual only'),W('每次简报完成后','After every new brief'),W('每天 09:00 · 北京时间','Daily at 09:00 Beijing')];
const reportScope=src=>[W('只含结论和公开标题','Summary and public titles'),W('附公开正文，隐藏内部依据','Include public details, hide sources'),
  src==='brief'?W('内部附件含成员原话，仅限本机','Private messages, local only'):W('内部附件含事项和负责人，仅限本机','Internal tasks and owners, local only')];
const reportPath=()=>[W('本机 / 导出','Local / Exports'),W('本机 / 导出 / 归档','Local / Exports / Archive')];
function reportSaved(d){
  const a=d.state.plans[d.config.source];
  return a?.enabled&&Object.keys(d.config).every(k=>JSON.stringify(a.spec[k])===JSON.stringify(d.config[k]));
}
async function reportEnter(run=0){
  if(view!=='sc')tab('sc');
  if(view!=='sc')return;
  if(!resumeAllowed()||!teamPageScope)return scGo('scOut',false,'channels');
  reportClose();svcClose();
  const el=$('sendDesk');
  const {namespace,epoch}=teamPageScope;
  const d=reportDesk={gen:teamPageGeneration,identity:{namespace,epoch},run:+run,seq:0};
  scPlace('scPhone','delivery');
  el.hidden=false;
  el.innerHTML=`<div class="nds-empty">${W('正在读取目标…','Loading destinations…')}</div>`;
  try{
    const state=await reportCall(d,'open');
    if(!reportLive(d))return;
    const source=run?'brief':'daily',saved=state.plans[source];
    d.state=state;
    d.config={ids:[],scope:0,when:0,path:0,format:'PDF',...saved?.spec,source,run:+run};
    el.lastElementChild.remove();
    el.insertAdjacentHTML('beforeend',`<div class="pub-frame"><div class="pub-work"><div id="outForm"></div><footer class="out-line">
      <small id="outStatus" role="status"></small>
      <button class="ghost-pill" type="button" id="outSave" onclick="reportAsk('save')" disabled>${W('保存设置','Save settings')}</button>
    </footer></div><aside id="outSide"></aside></div>`);
    reportForm(d);reportPreview(d);
  }catch(e){
    if(reportLive(d))el.lastElementChild.innerHTML=`<div role="alert">${esc(e.message)}</div>${pubButton(W('重试','Retry'),'reportEnter('+d.run+')')}`;
  }
}
function reportBack(){
  const run=reportDesk?.run||0;
  tab('in');
  if(view==='in'&&run&&briefDesk)briefDesk.returnRun=run;
}
function reportTargets(d){
  const targets=d.state.targets.slice();
  for(const id of d.config.ids)if(id&&!targets.some(x=>x.id===id))targets.push({id,name:W('已移除的目标','Removed destination')+' #'+id,removed:true});
  targets.push({id:0,name:W('导出到本机','Export locally')});
  return targets;
}
function reportOptions(options,current){
  return options.map((t,i)=>`<option value="${i}" ${i===current?'selected':''}>${esc(t)}</option>`).join('');
}
function reportForm(d){
  if(!reportLive(d))return;
  const el=$('outForm'),top=el.scrollTop;
  const v=d.config,plan=d.state.plans[v.source],when=reportTiming();
  el.innerHTML=`<section><div class="out-line"><h3>${W('选择目标','Choose destinations')}</h3>
    ${pubButton(W('管理渠道','Manage'),"scGo('scOut',false,'channels')",'nds-link','sliders')}
    <small id="outCount">${W('已选 '+v.ids.length+' 个',v.ids.length+' selected')}</small></div>
    ${reportTargets(d).map(t=>`<div class="out-target out-line">
      <label><input type="checkbox" data-dest="${t.id}" ${v.ids.includes(t.id)?'checked':''} onchange="reportPick(${t.id},this.checked)">
      ${ndsIcon(t.id===0?'download':t.format==='feishu'?'panel':'send')}<span translate="no">${esc(t.name)}</span></label>
      ${!t.id||t.removed?'':!t.enabled?`<small>${W('渠道已停用','Disabled')}</small>`:
        pubButton(t.blocked?W('恢复授权','Allow'):W('取消授权','Revoke'),`reportAsk('permit',${t.id})`,'nds-link')}
    </div>`).join('')}
    ${v.ids.includes(0)?`<div class="out-line out-path"><nt-select id="outFormat" aria-label="${W('导出格式','Export format')}" onchange="reportEdit('format',this.value)">
      ${['PDF','Markdown','TXT'].map(t=>`<option ${v.format===t?'selected':''}>${t}</option>`).join('')}</nt-select>
      <nt-select id="outPath" aria-label="${W('导出目录','Export folder')}" onchange="reportEdit('path',+this.value)">${reportOptions(reportPath(),v.path)}</nt-select></div>`:''}
    </section><section><h3>${W('内容与范围','Content & scope')}</h3>
    <div class="out-line out-caption">${ndsIcon('book')}<span>${v.source==='brief'?W('每日工作简报','Daily brief'):W('今日工作简报',"Today's work brief")}</span></div>
    ${reportScope(v.source).map((text,i)=>`<label class="out-radio"><input type="radio" name="out-scope" value="${i}" ${v.scope===i?'checked':''} onchange="reportEdit('scope',${i})">${esc(text)}</label>`).join('')}
    </section><section><h3>${W('触发条件','Trigger')}</h3>
      <nt-select id="outTrigger" aria-label="${W('触发条件','Trigger')}" onchange="reportEdit('when',+this.value)">${reportOptions(when,v.when)}</nt-select>
      ${v.when!==0?`<p>${v.source==='brief'?W('仅发送保存后新生成的非空简报','Only new, nonempty briefs will be sent'):W('按触发时的在做事项重新统计','Recount active tasks when triggered')}</p>`:''}
      ${plan?.enabled&&plan.spec.when?`<div class="out-line"><small>${esc(when[plan.spec.when])} · ${W('已启用','Active')}</small>
        ${pubButton(W('暂停计划','Pause schedule'),"reportAsk('pause')",'nds-link')}</div>`:plan&&!plan.enabled?`<p>${esc(oneLang(plan.issue)||W('计划已暂停','Schedule paused'))}</p>`:''}
    </section>`;
  el.scrollTop=top;
}
function reportPick(id,on){
  const d=reportDesk;if(!reportLive(d)||d.busy)return;
  const ids=d.config.ids.filter(n=>n!==id);if(on)ids.push(id);
  ids.sort((a,b)=>(a||Number.MAX_SAFE_INTEGER)-(b||Number.MAX_SAFE_INTEGER));
  reportEdit('ids',ids);
}
function reportEdit(k,val){
  const d=reportDesk;if(!reportLive(d)||d.busy)return;
  d.config[k]=val;
  if(!d.config.ids.includes(0)){d.config.format='PDF';d.config.path=0;}
  if(k==='ids'||k==='when')reportForm(d);
  reportPreview(d);
}
async function reportRefresh(){
  const d=reportDesk;if(!reportLive(d)||d.busy)return;
  const seq=++d.seq;
  try{
    const state=await reportCall(d,'open');
    if(!reportLive(d)||seq!==d.seq)return;
    d.state=state;reportForm(d);reportPreview(d);
  }catch(e){if(reportLive(d)&&seq===d.seq)toast(e.message);}
}
function reportDestinations(d,ids=d.config.ids){
  return reportTargets(d).filter(t=>ids.includes(t.id)).map(t=>`<div class="out-line out-dest">${ndsIcon(t.blocked?'alert':'arrow')}
    <span translate="no">${esc(t.id?t.name:d.config.format+' · '+reportPath()[d.config.path])}</span></div>`).join('');
}
function reportReceipt(d,r,showRetry){
  const failed=r.lines.filter(t=>t.status==='failed');
  return `<section class="out-card out-receipt" role="status"><h3>${showRetry?W('本次回执','Results'):esc(r.title)}</h3>
    <small>${esc(briefTime(r.at))} · ${r.automatic?W('自动','Automatic'):W('手动','Manual')}</small>
    ${r.lines.map(t=>`<div class="out-line out-dest"><span>${esc(t.id?t.name:W('导出到本机','Local export'))} · ${W(t.tries+' 次',t.tries+' attempts')}</span>
      <strong class="${t.status==='failed'?'out-risk':''}">${esc(t.status==='ok'?W('成功','Done'):t.status==='pending'?W('待核实','Pending'):oneLang(t.reason))}</strong>
    </div>${t.path?`<p class="out-file" translate="no">${esc(t.path)}</p>`:''}`).join('')}
    ${showRetry&&failed.length?pubButton(W('仅重试失败的 '+failed.length+' 项','Retry '+failed.length+' failed'),"reportAsk('retry')",'nds-link','reset'):''}
    ${showRetry&&failed.some(t=>!t.id)?pubButton(W('仅导出到本机，改用其他目录','Export locally to the other folder'),"reportAlternate()",'nds-link'):''}
    </section>`;
}
function reportAlternate(){
  const d=reportDesk;if(!reportLive(d)||d.busy)return;
  d.config.path=1-d.config.path;
  reportEdit('ids',[0]);
}
function reportSide(d,p){
  const side=$('outSide');
  const {source,ids,scope,when}=d.config;
  const latest=d.state.history.find(r=>r.key===p?.key);
  const previous=d.state.history.filter(r=>r!==latest);
  const enabled=!!p?.key&&!p.issue;
  $('outSave').disabled=!enabled||reportSaved(d);
  $('outStatus').textContent=reportSaved(d)?W('已保存，未触发发送','Saved. No delivery triggered.'):W('保存后不会立即发送','Saving will not send now.');
  side.innerHTML=`<header class="out-line"><h2>${W('发送前预览','Delivery preview')}</h2>${ndsIcon('shield')}</header>
    ${p?.key?`<section class="out-card">
      <small>${esc(reportTiming()[when])}</small>
      <h3>${esc(p.title)}</h3><p class="out-body" translate="no">${esc(p.body)}</p>
      <small>${esc(reportScope(source)[scope])}</small>${reportDestinations(d)}</section>`:!p?`<p role="status">${W('正在生成预览…','Preparing preview…')}</p>`:''}
    ${p?.issue?`<p ${ids.length?'role="alert" class="out-risk"':'class="sub"'}>${esc(oneLang(p.issue))}${p.key?'':pubButton(W('刷新','Refresh'),'reportRefresh()','nds-link','reset')}</p>`:''}
    <button class="btn-ok" id="outTest" data-action="delivery" type="button" onclick="reportAsk('test')" ${enabled?'':'disabled'}>
    ${ids.some(Boolean)?W('测试一次','Send once'):W('试导出一次','Export once')}${ndsIcon('up')}</button>
    ${latest?reportReceipt(d,latest,true):''}
    ${previous.length?`<details><summary>${W('历史回执','Earlier receipts')} · ${previous.length}</summary>
      ${previous.map(r=>reportReceipt(d,r,false)).join('')}</details>`:''}`;
}
async function reportPreview(d,receipt=false){
  if(!reportLive(d))return;
  const seq=++d.seq;d.preview=null;reportSide(d,null);
  try{
    const p=await reportCall(d,'preview',d.config);
    if(!reportLive(d)||seq!==d.seq)return;
    d.preview=p;reportSide(d,p);
    if(receipt)$('outSide').querySelector('.out-receipt')?.scrollIntoView({block:'nearest'});
  }catch(e){if(reportLive(d)&&seq===d.seq)reportSide(d,{issue:e.message});}
}
function reportAsk(action,id){
  const d=reportDesk;
  if(!reportLive(d)||d.busy)return;
  const v=structuredClone(d.config),p=d.preview,key=p?.key;
  const save=action==='save',pause=action==='pause',permit=action==='permit',retry=action==='retry';
  const target=d.state.targets.find(t=>t.id===id);
  const receipt=d.state.history.find(r=>r.key===key);
  const ids=retry?receipt?.lines.filter(t=>t.status==='failed').map(t=>t.id)||[]:v.ids;
  if(permit&&!target||!pause&&!permit&&(!key||p.issue||!ids.length))return;
  const remote=ids.some(Boolean);
  const confirm=save?W('保存设置','Save settings'):permit?(target.blocked?W('恢复授权','Restore access'):W('取消授权','Revoke access')):
    pause?W('暂停计划','Pause schedule'):retry?W('只重试失败项','Retry failed only'):remote?W('确认发送','Send now'):W('确认导出','Export now');
  const m=ndsActionStart('report',save||permit||pause?confirm:W('最后核对','Final check'));
  const live=()=>reportLive(d)&&ndsActionLive(m)&&d.preview===p;
  const body=$('ndsActionBody'),tools=$('ndsActionTools');
  let message=save?W('保存后不会立即发送','Saving does not send now'):remote?
    W('确认后会向以下目标真实发送一次','This sends to the following destinations'):W('将在所选目录新建文件，已有文件不会被替换','A new file will be created');
  if(save&&v.when)message+=v.source==='brief'?W('之后只投递新生成的非空简报','Only new nonempty briefs will be delivered'):W('之后将自动发送当时的在做统计','Future triggers will deliver current task totals');
  if(permit)message=target.blocked?W('允许此目标接收简报。已暂停的计划需重新保存。','Allow this destination. Paused schedules stay paused.'):
    W('相关简报计划将暂停。其他推送订阅保持不变。','Pauses affected brief schedules. Other subscriptions stay active.');
  if(pause)message=W('将停止该计划的后续投递','Future deliveries for this schedule will stop');
  body.innerHTML=`<p>${esc(message)}</p>${permit?`<h3>${esc(target.name)}</h3>`:pause?'':`
    <h3>${esc(p.title)}</h3><small>${esc(reportScope(v.source)[v.scope])}${save?' · '+esc(reportTiming()[v.when]):''}</small>
    <p class="out-body" translate="no">${esc(p.body)}</p>${reportDestinations(d,ids)}`}<p class="out-risk" role="alert" id="outError"></p>`;
  tools.hidden=false;
  ndsOption(tools,W('取消','Cancel'),ndsActionReset).className='ghost-pill';
  const ok=ndsOption(tools,esc(confirm),async()=>{
    if(!live()||d.busy)return;
    d.busy=true;$('outForm').inert=true;$('outSide').inert=true;
    ok.disabled=true;ok.textContent=W('处理中…','Working…');
    try{
      const state=await reportCall(d,action,{...v,approved:true,key,batch:retry?receipt.batch:undefined,
        id,allow:permit?target.blocked:undefined});
      if(!reportLive(d))return;
      if(live())ndsActionReset();
      d.state=state;
      reportForm(d);await reportPreview(d,!save&&!pause&&!permit);
    }catch(e){
      if(!reportLive(d))return;
      if(live()){
        $('outError').textContent=e.message;
        ok.disabled=false;ok.textContent=confirm;
      }else toast(e.message);
    }finally{
      d.busy=false;
      if(reportLive(d)){$('outForm').inert=false;$('outSide').inert=false;}
    }
  });
  ok.id='outConfirm';ok.className='btn-ok';
}
