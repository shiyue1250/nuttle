// Projects and recent chats are two views of the same list of accessible connections.
// 项目周报按验收周归集。范围只作用于下一份报告，回看沿用已保存的正文。
let pjReport=null;
const pjWeekProjects=()=>pjViewProjects().filter(p=>!p.__remote&&!p.__team&&p.id>0&&!tm?.shares?.['project:'+p.id]);
function pjWeekClose(focus=true){
  const from=pjReport?.from;pjReport=null;$('pjWeek').hidden=true;put($('pjWeek'),'');
  ndsTrailSync();
  if(focus&&from)return wkGo(from);
  if(focus)$('pjHd').querySelector('summary')?.focus();
}
function pjWeekCurrent(a){
  return pjReport===a && view==='pj' && a.generation===teamPageGeneration && a.sample===smp && !teamNeedsReopen;
}
function pjWeekFrame(text){
  const headline=W('项目周报','Project report');
  put($('pjWeek'),`<div class="sub-hd" data-bar><div class="sub-hd-l"><h2 class="sub-title">${headline}</h2></div></div>${text}`);
  $('pjWeek').hidden=false;
  ndsTrailSync();
}
async function pjWeekOpen(id=0,since=mwMon(),from=pjReport?.from){
  if(view!=='pj'||pjReport?.saving)return;
  if(meetingBoard)meetClose();
  const list=pjWeekProjects();
  const pid=id||list.find(p=>p.status!=='done')?.id||list[0]?.id;
  const a=pjReport={pid,from,since,until:mwEnd(since),generation:teamPageGeneration,sample:smp};
  if(!list.some(p=>p.id===pid)||smp){
    pjWeekFrame(`<div class="pane-box nds-start">${dsNone('calendar',W('需要可访问的个人项目','A personal project is required'),W('个人项目周报只读取该项目的事项与验收记录','This report reads only items and approvals from one personal project'),`<button class="btn-ok" onclick="pjWeekClose()">${W('返回项目','Back to projects')}</button><button class="ghost-pill" onclick="wkGo(-1)">${W('我的周报','My weekly report')}</button>`)}</div>`);
    return;
  }
  pjWeekFrame(`<div role="status" class="tm-loading">${W('正在读取项目…','Loading project…')}</div>`);
  try{
    const r=await req(`/api/work/project?id=${pid}&since=${since}&until=${a.until}`);
    if(!pjWeekCurrent(a))return;
    if(!pjWeekProjects().some(p=>p.id===pid)||r.project?.id!==pid||!Array.isArray(r.weekly))
      throw Error(r.error||W('无法读取这周的验收范围','Could not read accepted versions for this week'));
    const items=new Map(r.items.map(i=>[i.id,i]));
    a.page=r;
    a.rows=r.weekly.map(v=>({...v,item:items.get(v.item_id)})).filter(v=>v.item?.project_id===pid);
    a.picks=new Set(a.rows.map(v=>v.item_id));
    a.pending=r.items.filter(i=>!wkFin(i.status)&&i.kind!=='decision');
    a.history=r.outputs.filter(o=>o.kind==='weekly'&&o.since===since&&o.until===a.until).sort((a,b)=>b.created-a.created||b.id-a.id);
    pjWeekRender(a,list);
  }catch(e){
    if(pjWeekCurrent(a))pjWeekFrame(`<div class="pane-box nds-start" role="alert">${dsNone('alert',e.message,'',`<button class="btn-ok" onclick="pjWeekOpen(${pid},${since})">${W('重试','Retry')}</button>`)}</div>`);
  }
}
function pjWeekTime(t){return t?new Date(t*1000).toLocaleString(LANG==='en'?'en-US':'zh-CN',{month:'short',day:'numeric',hour:'2-digit',minute:'2-digit'}):'—';}
function pjWeekRender(a,list){
  const row=(t,js,options)=>`<label class="pw-choice"><span>${t}</span><nt-select aria-label="${t}" onchange="${js}">${options.map(([v,name,sel])=>`<option value="${v}"${sel?' selected':''}>${esc(name)}</option>`).join('')}</nt-select></label>`;
  const project=row(W('项目','Project'),'pjWeekOpen(+this.value,pjReport.since)',list.map(p=>[p.id,p.name,p.id===a.pid]));
  const weeks=[];let w=mwMon();
  for(let n=0;n<12;n++,w=mwMon(w-86400))weeks.push([w,(n===0?W('本周 · ','This week · '):n===1?W('上周 · ','Last week · '):'')+mwSpan(w),w===a.since]);
  const week=row(W('周次','Week'),'pjWeekOpen(pjReport.pid,+this.value)',weeks);
  const picks=a.rows.map(v=>`<label class="pw-check"><input type="checkbox" checked value="${v.item_id}" onchange="pjWeekPick(this)"><span translate="no">${esc(v.item.title)}</span></label>`).join('');
  pjWeekFrame(`<div class="pane-box pw-layout"><article id="pjWeekPreview" tabindex="0"></article>
    <aside><div class="pw-options">
    <h3>${W('周报范围','Report scope')}</h3>${project}${week}
    <h3>${W('列入交付','Include deliveries')}<span class="lvl-badge num" id="pwCount"></span></h3>
    ${picks||`<p>${W('本周暂无验收记录','No accepted versions this week')}</p>`}
    <div class="pw-stamp"><span>${W('项目更新','Project updated')} · ${pjWeekTime(a.page.project.updated)}</span>
    ${a.history.map((o,i)=>`<button class="nds-link" data-oid="${o.id}" onclick="wkOutOpen(${o.id})">${W('周报','Report')} ${a.history.length-i} · ${pjWeekTime(o.created)} ${ndsIcon('next')}</button>`).join('')}</div></div>
    <footer><div id="pwError" role="alert" hidden></div><button class="btn-ok" id="pwGenerate" onclick="pjWeekMake()">${W('生成周报','Generate report')}</button></footer></aside></div>`);
  pjWeekPreview(a);
}
function pjWeekPick(input){
  const a=pjReport;if(!a||a.saving)return;
  if(input.checked)a.picks.add(+input.value);else a.picks.delete(+input.value);
  pjWeekPreview(a);
}
function pjWeekPreview(a){
  const rows=a.rows.filter(v=>a.picks.has(v.item_id)),notes=a.pending;
  const times=rows.map(v=>v.item.spent).filter(d=>d>0);
  const effort=times.length?Number(times.reduce((s,n)=>s+n,0).toFixed(2))+W(' 人天',' person-days'):'—';
  const meta=(name,value)=>`<div><small>${name}</small><strong>${value}</strong></div>`;
  const start=new Date(a.since*1000),end=new Date((a.until-1)*1000);
  const date=LANG==='en'?mwSpan(a.since):`${start.getMonth()+1} 月 ${start.getDate()} 日 — ${start.getMonth()!==end.getMonth()?end.getMonth()+1+' 月 ':''}${end.getDate()} 日`;
  $('pwCount').textContent=W(`${rows.length} 份`,String(rows.length));
  const render=v=>`<button class="pw-delivery" onclick="dvOpen(${v.item_id},${a.pid},${v.version})"><b translate="no">${esc(v.item.title)}</b>
    <small>#${v.item_id} · ${W(`第 ${v.version} 版`,`V${v.version}`)} · ${v.item.spent>0?v.item.spent+W(' 人天',' person-days'):W('未登记工时','Time not logged')}</small>${ndsIcon('next')}</button>`;
  put($('pjWeekPreview'),`<div class="pw-label"><span class="lvl-badge">${W('草稿预览','Draft preview')}</span><span translate="no">${esc(a.page.project.name)} · ${start.getFullYear()}</span></div><h2>${date}</h2>
    <div class="pw-stats">${meta(W('投入工时','Time logged'),effort)}${meta(W('交付物','Deliveries'),rows.length+zu(' 份'))}${meta(W('未完成','Open'),notes.length+zu(' 项'))}</div>
    <h3>${W('本周交付','Deliveries')}</h3>
    ${rows.map(render).join('')||`<p>${W('尚未列入已验收的交付','No accepted deliveries selected')}</p>`}
    ${rows.length>times.length?`<p>${W('工时合计只计入已登记的交付','Time totals include logged effort only')}</p>`:''}
    <h3>${W('待跟进','Follow up')}</h3>
    ${notes.map(i=>`<p class="pw-note" translate="no">${esc(i.title)}${i.due?' · '+esc(i.due):''}</p>`).join('')||`<p>${W('当前没有待跟进事项','No open items')}</p>`}`);
}
async function pjWeekMake(){
  const a=pjReport;if(!a||a.saving||!a.page||!pjWeekCurrent(a))return;
  if(!pjWeekProjects().some(p=>p.id===a.pid))return pjWeekClose();
  const btn=$('pwGenerate'),err=$('pwError');
  const busy=on=>{
    a.saving=on;
    btn.textContent=on?W('正在生成…','Generating…'):W('生成周报','Generate report');
    $('pjWeek').querySelectorAll('aside :is(input,button,nt-select)').forEach(e=>e.disabled=on);
  };
  err.hidden=true;busy(true);
  const weekly_selection=a.rows.filter(v=>a.picks.has(v.item_id)).map(v=>[v.item_id,v.version]);
  try{
    const o=await postJ('/api/work/output',{project_id:a.pid,kind:'weekly',since:a.since,until:a.until,weekly_selection});
    if(!pjWeekCurrent(a))return;
    if(!o.id||o.kind!=='weekly'||o.since!==a.since||!Array.isArray(o.meta?.weekly_selection))
      throw Error(W('未能核实生成结果，需查看周报记录','Could not verify this report. Check history.'));
    a.history.unshift({...o,created:o.created||Math.floor(Date.now()/1000)});
    a.saving=false;pjWeekRender(a,pjWeekProjects());
    await wkOutShow({...o,project_id:a.pid},++rdSeq);
  }catch(e){
    if(!pjWeekCurrent(a))return;
    busy(false);err.hidden=false;err.textContent=e.message+' ';
    const reload=document.createElement('button');reload.className='nds-link';reload.textContent=W('刷新范围','Refresh scope');reload.onclick=()=>pjWeekOpen(a.pid,a.since);err.append(reload);
  }
}
