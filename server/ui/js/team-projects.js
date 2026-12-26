// 算上还没并进的改动（同 team.rs effective）：提出人那台确认前先这样显示
const TM_DONE = { need: 'delivered', todo: 'done', block: 'resolved' }, TM_ACC = { need: 'accepted', todo: 'done', block: 'resolved' };
const TM_FIN = ['delivered', 'accepted', 'done', 'dropped', 'resolved', 'noted'];
function tmEff(it) {
  let status = it.status, assignee = it.assignee ?? null;
  const acks = [...(it.acks || [])];
  for (const p of it.pending || []) {
    if (p.k === 'status' && p.to) status = p.to;
    else if (p.k === 'hand_back') status = TM_DONE[it.kind] || status;
    else if (p.k === 'accept') status = TM_ACC[it.kind] || status;
    else if (p.k === 'assign') assignee = p.user ?? null;
    else if (p.k === 'ack' && !acks.includes(p.by)) acks.push(p.by);
  }
  return { status, assignee, acks };
}
// 谁能做哪种改动（同 team.rs may：交付 = 做的人，验收 = 提出人或负责人）；提出人那台还会再核一次
function tmMay(k, to, it, c) {
  if(c.readonly)return false;
  const a = tmEff(it).assignee, boss = c.me === it.origin || c.me === it.part_owner || c.me === c.lead, doer = boss || a == null || a === c.me;
  if (k === 'status') {
    if (to === 'accepted' || to === 'dropped') return boss;
    if (to === 'delivered' || to === 'done' || to === 'resolved') return doer;
    return true;
  }
  if (k === 'hand_back') return doer;
  if (k === 'accept') return boss;
  if (k === 'assign') return boss || a === c.me;
  return true;
}
const TM_OK = { status: ['已改', 'Changed'], assign: ['已派单', 'Assigned'], hand_back: ['已交回', 'Handed back'], accept: ['已验收', 'Accepted'], ack: ['已知悉', 'Marked as seen'], reveal_ask: ['已申请，等提出人同意', 'Asked; waiting for them to agree'], add: ['已添加，等负责人的电脑确认', 'Added; waiting for the lead’s computer'] };
function tmObjectMeta(team,obj) {
  const t=(tm?.teams||[]).find(t=>t.id===team);
  return (t?.projects||[]).flatMap(p=>[p,...(p.parts||[])]).find(p=>p.obj===obj);
}
async function tmOp(team, obj, item, k, extra = {}) {
  const target=tmObjectMeta(team,obj),current=tmObj;
  if(target?.authority==='enterprise'||current?.team===team&&current?.data?.authority==='enterprise'&&current.data.items?.some(i=>i.obj===obj&&i.id===item)){
    if(target?.authority!=='enterprise'||current?.team!==team||!current.data?.items?.some(i=>i.obj===obj&&i.id===item))return;
    return tmCorpSend(tmCorpContext(team,current.meta.obj),{action:k,id:obj,base:target.ver,item,...extra});
  }
  await tmAct({ op: { team, obj, item, k, ...extra } }, L(TM_OK[k] || ['已完成', 'Done']));
}
// 派给谁：项目的参与人里挑（也可以不派给谁）
async function tmAssign(team, obj, item, anchor) {
  const c = tmObj?.ctx;
  if (!c) return;
  const scope=tmCorpContext(team,tmObj.meta.obj);
  const v = await askPop(anchor, { title: L(['派给谁', 'Assign to']), options: [['', L(['不派给谁', 'Nobody'])], ...(c.assignable||c.parts).map(u => [u, c.nick[u] || '#' + u, { icon: ndsIcon('person') }])], pick: true });
  if (v !== null && (!scope||tmCorpLive(scope))) tmOp(team, obj, item, 'assign', { user: v === '' ? null : +v });
}
async function tmHandBack(team, obj, item, anchor) {
  const scope=tmCorpContext(team,tmObj?.meta?.obj);
  // 成品正文框接在「做了什么」下面（askPop 只有一格输入）；关掉就拿走。企业项目走企业服务，不带
  const ask = askPop(anchor, { title: L(['交回结果', 'Hand back the result']), msg: L(['写明做了什么，可贴链接', 'What you did; links welcome']), placeholder: L(['做了什么', 'What you did']), area: true, ok: L(['交回', 'Hand back']) });
  if (tmObj?.meta?.authority !== 'enterprise') $('paInput').insertAdjacentHTML('afterend', `<textarea id="tmHbDoc" class="tm-hb-doc" rows="6" maxlength="3000" placeholder="${esc(L(['成品正文（可选）：文档、报告贴这里，代码给提交链接', 'Deliverable text (optional): paste a document or report; for code give the commit link']))}"></textarea>`);
  const v = await ask;
  const doc = ($('tmHbDoc')?.value || '').trim();
  $('tmHbDoc')?.remove();
  if (v !== null && v.trim() && (!scope||tmCorpLive(scope))) tmOp(team, obj, item, 'hand_back', { summary: v.trim(), links: (v.match(/https?:\/\/\S+/g) || []).slice(0, 10), ...(doc ? { doc } : {}) });
}
// 一条事项：派给谁、从谁那里来、等确认、知悉几人、交回的结果、出示过的原话、我上一条没生效的原因；⋯ 里只放我能做的
function tmItemRow(it, c, detail = false) {
  // 自己写「我」（同在做页）
  const e = tmEff(it), who = u => u === c.me ? L(['我', 'me']) : esc(c.nick[u] || '');
  const sts = (WK_STS[it.kind] || []).filter(s => s !== e.status && tmMay('status', s, it, c));
  const meta = [e.assignee != null ? L([`派给 ${who(e.assignee)}`, `assigned to ${who(e.assignee)}`]) : esc(it.owner || ''), it.due && L([`${fmtYmd(it.due)} 前`, `due ${fmtYmd(it.due)}`]), detail && sts.length ? '' : wkSt(e.status)].filter(Boolean).join(' · ');
  const from = it.origin !== c.lead ? `<i>${L([`来自 ${who(it.origin)}`, `from ${who(it.origin)}`])}</i>` : '';
  const wait = (it.pending || []).length ? `<i class="tm-pend">${L([`等 ${who(it.origin)} 的电脑确认`, `waiting for ${who(it.origin)}’s computer`])}</i>` : '';
  const ai = it.ai && it.ai.st !== 'done' ? `<i><i class="run-dot${it.ai.st === 'wait' ? ' warn' : ''}"></i>${L([`${esc(it.ai.by)}的 ${esc(aiNm(it.ai.agent))}${it.ai.st === 'wait' ? '在等批准' : '在跑'}`, `${esc(it.ai.by)}’s ${esc(aiNm(it.ai.agent))} ${it.ai.st === 'wait' ? 'needs approval' : 'is running'}`])}</i>` : '';
  const ack = it.kind === 'decision' ? `<i>${L([`知悉 ${e.acks.length}/${c.parts.length}`, `seen by ${e.acks.length}/${c.parts.length}`])}</i>` : '';
  const no = [...(it.log || [])].reverse().find(x => x.by === c.me && x.k !== 'ai_run');
  const deny = no && !no.ok ? `<i class="tm-no">${L(['未生效：', 'Not applied: '])}${esc(no.note || '')}</i>` : '';
  const hb = it.hand_back ? `<span class="tm-hb">${L([`${who(it.hand_back.by)} 交回：`, `${who(it.hand_back.by)} handed back: `])}${esc(it.hand_back.summary || '')}${(it.hand_back.links || []).map(l => ' ' + extLink(l, L(['链接', 'link']))).join('')}${it.hand_back.doc ? ` <a class="f-go" role="button" tabindex="0" onclick="event.stopPropagation();tmDocOpen(${jsq(it.obj)},${it.id})" onkeydown="keyAct(event,this)">${L(['打开成品', 'Open deliverable'])}</a>` : ''}</span>` : '';
  const rv = (it.reveals || []).flatMap(r => r.quotes || []).map(q => `<span class="wk-q">${W('「', '“')}${wxEmo(esc(q.text))}${W('」', '”')}</span>`).join('');
  const go = (k, extra) => `tmOp(${jsq(c.team)},${jsq(it.obj)},${it.id},'${k}'${extra ? ',' + extra : ''})`;
  const fin = TM_FIN.includes(e.status);
  const menu = (sts.length ? `<div class="wk-mst"><span>${L(['状态', 'Status'])}</span><div>${sts.map(s => `<button onclick="${go('status', `{to:'${s}'}`)}">${wkSt(s)}</button>`).join('')}</div></div>` : '')
    + (tmMay('assign', '', it, c) ? `<button class="ghost" onclick="tmAssign(${jsq(c.team)},${jsq(it.obj)},${it.id},this.closest('details'))">${L(['派给…', 'Assign to…'])}</button>` : '')
    + (it.kind !== 'decision' && !fin && tmMay('hand_back', '', it, c) ? `<button class="ghost" onclick="tmHandBack(${jsq(c.team)},${jsq(it.obj)},${it.id},this.closest('details'))">${L(['交回结果…', 'Hand back…'])}</button>` : '')
    + (e.status === 'delivered' && tmMay('accept', '', it, c) ? `<button class="ghost" onclick="${go('accept')}">${L(['验收', 'Accept'])}</button>` : '')
    + (!c.readonly && it.kind === 'decision' && it.origin !== c.me && !e.acks.includes(c.me) ? `<button class="ghost" onclick="${go('ack')}">${L(['已知悉', 'Got it'])}</button>` : '')
    + (!c.readonly && it.quotes > 0 && it.origin !== c.me && !(it.reveals || []).length ? `<button class="ghost" onclick="${go('reveal_ask')}">${L(['申请看原话', 'Ask to see the original words'])}</button>` : '');
  return `<div class="wk-it${detail?'':' tm-item-row'}"${detail?'':` onclick="if(!event.target.closest('button,a,details,summary,input,nt-select,textarea'))tmItemOpen(${jsq(it.obj)},${it.id})"`}><span class="wk-k ${esc(it.kind)}">${WK_KIND[it.kind] ? L(WK_KIND[it.kind]) : esc(it.kind)}</span>`
    + `<span class="t" translate="no">${detail?'':`<button class="tm-item-title" onclick="tmItemOpen(${jsq(it.obj)},${it.id})">${esc(it.title)}</button>`}<i>${meta}</i>${from}${wait}${ai}${ack}${deny}${hb}${rv}${it.ai_result?.text?`<details><summary>${L(['查看已确认的完整结果及引用','View the confirmed result and citations'])}</summary><div class="wk-q">${esc(it.ai_result.text).replace(/\n/g,'<br>')}</div>${(it.ai_result.citations||[]).map(ref=>`<small class="sub">${esc(ref.title)} · ${L(['版本','Version'])} ${ref.ver}</small>`).join('')}${it.ai_result.id?`<div class="acts"><button class="mini" onclick="tmPublishedOpen(${jsq(c.team)},${jsq(it.obj)},${jsq(it.ai_result.id)})">${L(['查看引用来源','View cited sources'])}</button></div>`:''}</details>`:''}</span>${menu ? wkMore(menu) : ''}</div>`;
}
let tmItemState=null;
function tmEnsureDrawer(id,title){
  if($(id))return $(id);
  const d=document.createElement('dialog');d.id=id;d.className='drawer';
  if(id==='drTmMaterialRead'||id==='drTmLibraryRead'){
    d.addEventListener('close',()=>{
      // close 是异步事件。重新打开后不能清掉新资料或中断新请求。
      if(d.open)return;
      if(id==='drTmMaterialRead')tmMaterialViewState=null;
      else tmLibraryViewState=null;
      put(d.querySelector('.dbd'),'');
      put(d.querySelector('.dft'),'');
    });
  }
  put(d,`<div class="dhd"><b></b><span class="grow"></span><button class="ghost-pill dr-x" aria-label="${L(['关闭','Close'])}" onclick="drClose('${id}')">✕</button></div><div class="dbd dr-b"></div><div class="dft"></div>`);document.body.append(d);d.querySelector('.dhd b').textContent=title;return d;
}
function tmItemOpen(obj,id){
  const o=tmObj,it=o?.data?.items?.find(x=>x.obj===obj&&x.id===id);if(!it||!tmCorpLive(tmCorpContext(o.team,o.meta.obj)))return;
  tmItemState={...tmCorpContext(o.team,o.meta.obj),itemObj:obj,item:id};
  const d=tmEnsureDrawer('drTmItem',L(['事项详情','Item details'])),e=tmEff(it),c=o.ctx;
  const statuses=(WK_STS[it.kind]||[]).filter(to=>to===e.status||tmMay('status',to,it,c)),body=d.querySelector('.dbd');body.classList.add('tm-rows');
  put(body,`<h3 translate="no">${esc(it.title)}</h3><p class="sub" translate="no">${esc(o.meta.title)}</p>${statuses.length>1?`<div class="seg-pill" role="group" aria-label="${L(['状态','Status'])}">${statuses.map(to=>`<button type="button" class="${to===e.status?'act':''}" aria-pressed="${to===e.status}" ${to===e.status?'':`onclick="tmItemStatus('${to}')"`}>${wkSt(to)}</button>`).join('')}</div>`:''}${tmItemRow(it,c,true)}<h3>${L(['操作记录','History'])}</h3>${(it.history||[]).length?`<div class="mini-list">${it.history.map(h=>`<div class="set-row"><span>${h.to?wkSt(h.to):esc(h.summary||L(['内容更新','Updated']))}${h.by?` · <span translate="no">${esc(typeof h.by==='number'?c.nick[h.by]||'':aiBy(h.by))}</span>`:''}</span><span class="sub">${esc(tsTime(h.at))}</span></div>`).join('')}</div>`:`<p class="sub">${L(['暂无操作记录','No changes yet'])}</p>`}${tmRunsHtml(it,c)}`);
  put(d.querySelector('.dft'),`${!TM_FIN.includes(e.status)&&tmMay('assign','',it,c)?`<button class="mini" onclick="tmItemAssign(this)">${L(['派单','Assign'])}</button>`:''}${!TM_FIN.includes(e.status)&&it.kind!=='decision'&&!c.readonly&&o.meta.authority!=='enterprise'&&tmMay('hand_back','',it,c)?`<button class="mini" onclick="tmItemAi(this)">${L(['派给 AI…','Give to AI…'])}</button>`:''}${!TM_FIN.includes(e.status)&&tmMay('hand_back','',it,c)?`<button class="mini pri" onclick="tmItemHandBack(this)">${L(['交回结果','Hand back'])}</button>`:''}`);drOpen('drTmItem');
}
// AI 运行记录（任务 133 第 5 步）：每轮跑完一条，谁的哪个 AI、累计用量、失败原因
function tmRunsHtml(it, c) {
  const rs = (it.log || []).filter(x => x.k === 'ai_run').reverse();
  if (!rs.length) return '';
  const tok = n => n >= 10000 ? L([`${Math.round(n / 10000)} 万 token`, `${Math.round(n / 1000)}k tokens`]) : n ? `${n} token` : '';
  return `<h3>${L(['AI 运行', 'AI runs'])}</h3><div class="mini-list">` + rs.map(x => `<div class="set-row"><span translate="no">${esc(c.nick[x.by] || '')}${L(['的 ', '’s '])}${esc(aiNm(x.agent))}${x.tokens ? ' · ' + tok(x.tokens) : ''}${x.ok ? '' : ` · <span class="danger-t">${L(['失败：', 'Failed: '])}${esc(x.note || '')}</span>`}</span><span class="sub">${esc(tsTime(x.at))}</span></div>`).join('') + '</div>';
}
// 交回带的成品正文：抽屉里直接读
function tmDocOpen(obj, id) {
  const it = tmObj?.data?.items?.find(x => x.obj === obj && x.id === id), h = it?.hand_back;
  if (!h?.doc) return;
  const d = tmEnsureDrawer('drTmDoc', L(['成品', 'Deliverable']));
  d.querySelector('.dbd').classList.add('tm-rows');
  put(d.querySelector('.dbd'), `<h3 translate="no">${esc(it.title)}</h3><p class="sub">${esc(L([`${tmObj.ctx.nick[h.by] || ''} 交回 · ${tsTime(h.at)}`, `Handed back by ${tmObj.ctx.nick[h.by] || ''} · ${tsTime(h.at)}`]))}</p><div class="sk-md" translate="no">${bcMd(h.doc)}</div>`);
  put(d.querySelector('.dft'), `<button class="mini" onclick="navigator.clipboard.writeText(tmObj.data.items.find(x=>x.obj===${jsq(obj)}&&x.id===${id}).hand_back.doc).then(()=>toast(L(['已复制','Copied'])))">${L(['复制', 'Copy'])}</button>`);
  drOpen('drTmDoc');
}
function tmCurrentItem(){const s=tmItemState;if(!s||!tmCorpLive(s))return null;const it=tmObj?.data?.items?.find(i=>i.obj===s.itemObj&&i.id===s.item);return it?{s,it,c:tmObj.ctx}:null;}
async function tmItemStatus(to){const v=tmCurrentItem();if(!v||!tmMay('status',to,v.it,v.c)||!(WK_STS[v.it.kind]||[]).includes(to))return;await tmOp(v.s.team,v.s.itemObj,v.s.item,'status',{to});}
function tmItemAssign(button){const v=tmCurrentItem();if(v&&tmMay('assign','',v.it,v.c))return tmAssign(v.s.team,v.s.itemObj,v.s.item,button);}
function tmItemAi(button){const v=tmCurrentItem();if(!v)return;const it=v.it,own=tsPartId(it.obj);return aiGive(button,own?{pid:own,item:it.id,title:it.title}:{team:v.s.team,obj:it.obj,item:it.id,ref:it.team_project,title:it.title});}
function tmItemHandBack(button){const v=tmCurrentItem();if(v&&tmMay('hand_back','',v.it,v.c))return tmHandBack(v.s.team,v.s.itemObj,v.s.item,button);}
let tmMaterialDraft=null;
function tmMaterialCreate(){
  const o=tmObj,c=tmCorpContext(o?.team,o?.meta?.obj);if(!o||!tmCorpLive(c)||!tmMaterialWritable()||o.ctx?.readonly||['archived','unassigned'].includes(o.meta.enterprise?.state))return;
  const s=tmMaterialDraft&&tmCorpLive(tmMaterialDraft)?tmMaterialDraft:(tmMaterialDraft={...c,name:'',text:'',id:null,busy:false});
  const d=tmEnsureDrawer('drTmMaterialNew',L(['新建项目资料','New project material']));
  put(d.querySelector('.dbd'),`<p class="sub">${L(['保存后项目成员可见', 'Visible to project members once saved'])}</p><form id="tmMaterialNewForm" class="tm-material-form" onsubmit="event.preventDefault();tmMaterialCreateSave()"><label>${L(['标题','Title'])}<input id="tmMaterialNewName" maxlength="20" required value="${esc(s.name)}" ${s.id?'readonly':''} oninput="tmMaterialDraft.name=this.value;drDirty('drTmMaterialNew')"></label><label>${L(['正文','Content'])}<textarea id="tmMaterialNewText" maxlength="2000" rows="12" required ${s.id?'readonly':''} oninput="tmMaterialDraft.text=this.value;drDirty('drTmMaterialNew')">${esc(s.text)}</textarea></label><p class="sub" id="tmMaterialNewError" role="alert"></p></form>`);
  put(d.querySelector('.dft'),`<button class="mini" onclick="drClose('drTmMaterialNew')">${L(['取消','Cancel'])}</button><button id="tmMaterialNewSave" class="pri" form="tmMaterialNewForm" type="submit">${L(s.id?['重试共享','Retry sharing']:['创建并共享','Create and share'])}</button>`);drOpen('drTmMaterialNew');
}
async function tmMaterialCreateSave(){
  const s=tmMaterialDraft;if(!s||s.busy||!tmCorpLive(s)||!tmMaterialWritable()||tmObj?.ctx?.readonly||!$('tmMaterialNewForm').reportValidity())return;
  s.name=$('tmMaterialNewName').value.trim();s.text=$('tmMaterialNewText').value;s.busy=true;$('tmMaterialNewSave').disabled=true;
  try{
    if(!s.id){const r=await postJ('/api/kb/topics',{name:s.name,need:'',keywords:[],summary:s.text});s.id=r.id;if(!s.id)throw Error(L(['创建资料失败','Could not create material']));}
    if(!tmCorpLive(s)||tmMaterialDraft!==s||!$('drTmMaterialNew').open)return;
    const r=await post('/api/teams',{share:{team:s.team,kind:'topic',id:s.id,scope_project:s.obj}});if(r.error)throw Error(r.error);
    if(!tmCorpLive(s)||tmMaterialDraft!==s||!$('drTmMaterialNew').open)return;tm=r;drDirtySet.delete('drTmMaterialNew');$('drTmMaterialNew').close();tmMaterialDraft=null;await tmMaterialRefresh(s);tsProjectTab('materials');toast(L(['资料已创建并共享给项目成员','Material created and shared with project members']));
  }catch(e){if(tmMaterialDraft===s&&$('drTmMaterialNew').open){$('tmMaterialNewError').textContent=(s.id?L(['原件已保存，项目共享尚未完成：','Original saved; project sharing is incomplete: ']):'')+e.message;$('tmMaterialNewName').readOnly=!!s.id;$('tmMaterialNewText').readOnly=!!s.id;}}
  finally{s.busy=false;if($('tmMaterialNewSave'))$('tmMaterialNewSave').disabled=false;}
}
// 逾期：没完成且截止日期已过，日期列写「逾期 N 天」（色同首页提醒）；没完成的在前，逾期最久的最先，再按截止日期，没日期的最后；整行点开处理，不单列「处理」
const tmItems = (items,c) => {const today=new Date().toLocaleDateString('sv'),fin=it=>TM_FIN.includes(tmEff(it).status),rank=it=>fin(it)?3:!it.due?2:it.due<today?0:1;
  const list=items.slice().sort((a,b)=>rank(a)-rank(b)||(rank(a)<2?a.due.localeCompare(b.due):0));
  if(!list.length)return dsNone('check',L(['暂无事项','No items yet']));
  return `<div class="tm-items">${list.map(it=>{const e=tmEff(it),late=rank(it)===0?Math.round((Date.parse(today)-Date.parse(it.due))/864e5):0;
    return `<div class="tm-item-row" role="button" tabindex="0" title="${esc(it.title)}" onclick="tmItemOpen(${jsq(it.obj)},${it.id})" onkeydown="keyAct(event,this)"><b translate="no">${esc(it.title)}</b><span translate="no">${esc(e.assignee!=null?c.nick[e.assignee]||'—':it.owner||'—')}</span><span class="${late?'tm-late':''}">${late?L([`逾期 ${late} 天`,`${late}d late`]):fmtYmd(it.due)}</span><span>${it.pending?.length?L(['待确认','Pending']):wkSt(e.status)}</span></div>`;}).join('')}</div>`;};
// 团队项目：团队页与在做页同一个画法；并进来的部分合在一起，每条写从谁那里来；没有原话（出示过的除外）
// board：在项目页里打开时事项换成看板（同个人项目的 bdRender，见 wkTmPage）；团队页企业空间照旧是列表
function tmProjectHtml(o, board) {
  const m = o.meta, d = o.data;
  if(m.readable===false){tmObj=null;return `<h2 translate="no">${esc(m.title||'')}</h2>${dsNone('lock',L(['没有该项目的访问权限','You do not have access to this project']),L(['可以向项目负责人申请；群消息及附件仍按来源授权开放','Ask the project lead for access. Chat messages and attachments retain their source permissions']),`<button class="btn-ok" onclick="tmAccessOpen(${jsq(o.team)},${jsq(m.obj)})">${L(['申请访问','Request access'])}</button>`)}`;}

  const nick = Object.fromEntries((o.members || []).map(x => [x.user, x.nick]));
  const c = { team: o.team, me: o.me, lead: m.root_owner??m.owner, nick, parts: (m.members || []).map(x => x.user), assignable:(m.members||[]).filter(x=>x.writable!==0).map(x=>x.user), readonly:tm?.realm==='enterprise'&&(!tm.enterprise_writable||(m.authority==='enterprise'&&(!tm.corporate_writable||m.enterprise?.state==='archived'||(m.members||[]).find(x=>x.user===o.me)?.writable===0))) };
  tmObj = { ...o, ctx: c };
  const lead = m.sharer && m.sharer !== m.owner ? L([` · 负责人 ${tmWho(m.owner_nick, m.owner_left)}`, ` · lead ${tmWho(m.owner_nick, m.owner_left)}`]) : '';
  const corporate=m.authority==='enterprise';
  const state=corporate?({active:['企业项目 · 服务端协作','Corporate project · server collaboration'],handoff:['等待接收移交','Handoff pending'],unassigned:['等待负责人接管','Needs a lead'],archived:['已归档 · 只读','Archived · read-only']}[m.enterprise?.state]||['企业项目','Corporate project']):null;
  const description=L([`来自 ${tmFrom(m)}${lead} · ${m.members.length} 人参与`, `from ${tmFrom(m)}${lead} · ${m.members.length} participants`]);
  const title=`<div class="tm-corp-title">${tmProjectHeading(m.title,o.team,m.obj)}${tmMineChip(m.obj)}<span class="sub" translate="no">${corporate?L(state)+' · ':''}${description}</span></div>`;
  const tools=(tm?.realm==='enterprise'?[['knowledge',['问团队知识','Ask team knowledge']],['tasks',['自动任务','Tasks']],['hosted',['AI 来源','AI sources']],['speech',['语音转写','Transcription']]].map(([panel,label])=>`<button class="ghost" onclick="tmAdminOpen('${panel}',{team:${jsq(o.team)},project:${jsq(m.obj)}})">${L(label)}</button>`).join(''):'')+(tmCorpRecords().some(x=>x.team_id===o.team&&x.object_id===m.obj)?`<button class="ghost" onclick="tmCorpPending(this,${jsq(o.team)})">${L(['操作记录','Operations'])}</button>`:'');
  const hd = `<div class="kb-hd tm-project-hd">${title}${tmMineMenu(o, 'project',tools)}</div>`;
  const ai=tm?.realm==='enterprise'?'<section id="tmPublishedAI"></section>':'';
  if (!d) {const missing=`<p class="sub">${L(corporate?['企业项目内容尚未读取，可刷新重试','Corporate project content has not loaded; refresh to retry']:['等其他参与人的电脑上线后才看得到', 'Shows once another participant’s computer is online'])}</p>`;return tsProjectTabs(o,hd)+`<div id="tmProjectWork">${ai}${missing}</div><div id="tmProjectActivity" hidden>${missing}</div>`;}
  const items = d.items || [], open = items.filter(i => !TM_FIN.includes(tmEff(i).status)).length;
  const ev = items.flatMap(it => (it.history || []).map(h => ({ ...h, title: it.title, item:it.id, obj:it.obj }))).sort((a, b) => b.at - a.at).slice(0, 40);
  const parts = (d.parts || []).length ? `<p class="sub tm-parts" translate="no">${L(['并进来的：', 'Added by others: '])}${d.parts.map(p => `${esc(p.title)}${W('（', ' (')}${esc(p.owner_nick)}${W('）', ')')}`).join(W('、', ', '))}</p>` : '';
  const top = board ? `<div class="sub-hd ts-project-tabs" data-bar><div class="sub-hd-l"><h2 class="sub-title" translate="no" title="${corporate?L(state)+' · ':''}${esc(description)}">${esc(m.title)}</h2>${corporate&&m.enterprise?.state!=='active' ? `<span class="num">${L(state)}</span>` : ''}${tmMineChip(m.obj)}${tsTabSeg()}</div><div class="sub-hd-r"><span id="wkBdR"></span>${tmMineMenu(o, 'project',tsScopeBtn(o,'ghost')+tools)}</div></div><div id="tsReadHost" hidden></div><div id="tmProjectMaterials" hidden></div>` : tsProjectTabs(o,hd);
  return top + '<div id="tmProjectWork">' + ai + (board ? parts + '<div id="wkBd"></div>' : (d.goal ? `<p class="kb-need" translate="no">${esc(d.goal)}</p>` : '') + parts
    + (items.length ?`<div class="tm-project-summary"><span class="sub">${L([`${open} 条待处理 · 共 ${items.length} 条事项`,`${open} pending · ${items.length} items`])}</span><div class="wk-bar"><i style="width:${Math.round((items.length-open)*100/items.length)}%"></i></div></div>` : '')
    + tmItems(items, c)) + `</div><div id="tmProjectActivity" hidden>`
    + tmTable([[['时间','Time'],'tm-col-time'],[['操作人','By'],'tm-col-person'],[['事项','Item'],''],[['变更','Change'],'tm-col-status']],ev.map(e=>`<tr><td>${esc(tsTime(e.at))}</td><td translate="no">${e.by==='ai'?L(['AI 整理','AI']):esc(nick[e.by]||(typeof e.by==='string'?e.by:'')||'—')}</td><td><button class="tm-activity-row" title="${esc(e.title)}" onclick="tmItemOpen(${jsq(e.obj)},${e.item})">${esc(e.title)}</button></td><td>${e.to?wkSt(e.to):L(['内容更新','Updated'])}</td></tr>`).join(''),L(['暂无变化','No changes yet']),'tm-activity-table') + '</div>';
}
// 团队资料里的知识主题（只读）：现状与当前方案，私人来源的出处不带原话
function tmTopicHtml(o) {
  const m = o.meta, d = o.data;
  const hd = `<div class="kb-hd"><h2 translate="no">${esc(m.title)}</h2><span class="sub" translate="no">${L([`来自 ${tmFrom(m)} · 更新于 ${fmtAgo(m.updated)}`, `from ${tmFrom(m)} · updated ${fmtAgo(m.updated)}`])}</span><span style="flex:1"></span>${tmMineMenu(o, 'topic')}</div>`;
  if (!d) return hd + `<p class="sub">${L(['等其他成员的电脑上线后才看得到', 'Shows once another member’s computer is online'])}</p>`;
  const cs = d.claims || [];
  return hd + (d.need ? `<p class="kb-need" translate="no">${esc(d.need)}</p>` : '')
    + (d.summary ? `<div class="kb-h">${L(m.scope_project?['正文','Content']:['现状','Where it stands'])}</div><p class="tm-sum" translate="no">${esc(d.summary)}</p>` : '')
    + (cs.length||!d.summary?`<div class="kb-h">${L(['当前方案', 'Current solutions'])} <span class="sub">${cs.length}</span></div>`:'')
    + (cs.length ? `<div class="kb-items">${cs.map(c => `<div class="kb-it tm-claim"><span class="tt" translate="no"><b>${esc(c.title)}</b>${c.detail ? `<i>${esc(c.detail)}</i>` : ''}</span><span class="k">${c.basis === 'inferred' ? L(['AI 推断', 'Inferred']) : L(['原文直接说的', 'Stated']) }${c.evidence?.length ? L([` · 出处 ${c.evidence.length}`, ` · ${c.evidence.length} sources`]) : ''}</span></div>`).join('')}</div>` : d.summary?'':`<p class="sub">${L(['暂无方案', 'No solutions yet'])}</p>`);
}
// 平台写目录里的名字（小红书、B 站），目录里没有的照原样
const tmPlat = p => (catOf(p) ? L(catOf(p).name) : p) || '';
// 团队资料里某人的收藏（对标与素材，第二期）：公开网页上的标题、链接、作者、他的备注
function tmFavsHtml(o) {
  const m = o.meta, d = o.data;
  const hd = `<div class="kb-hd"><h2 translate="no">${L([`${tmFrom(m)} 的收藏`, `${tmFrom(m)}’s saved items`])}</h2><span class="sub">${L([`对标与素材 · 更新于 ${fmtAgo(m.updated)}`, `benchmarks · updated ${fmtAgo(m.updated)}`])}</span><span style="flex:1"></span>${tmMineMenu(o, 'favs')}</div>`;
  if (!d) return hd + `<p class="sub">${L(['等其他成员的电脑上线后才看得到', 'Shows once another member’s computer is online'])}</p>`;
  const it = d.items || [];
  return hd + (it.length ? `<div class="kb-items">${it.map(x => `<div class="kb-it tm-claim"><span class="tt" translate="no"><b>${x.url ? extLink(x.url, esc(x.title || x.url)) : esc(x.title || '—')}</b>${x.note ? `<i>${esc(x.note)}</i>` : ''}</span><span class="k" translate="no">${esc([x.author, tmPlat(x.platform)].filter(Boolean).join(' · '))}</span></div>`).join('')}</div>`
    : `<p class="sub">${L(['暂无公开网页的收藏', 'No saved items from public sites'])}</p>`);
}
// 团队资料里某人的关注清单（第二期）：作者与关键词，「我也关注」加进本机
function tmFollowsHtml(o) {
  const m = o.meta, d = o.data;
  const hd = `<div class="kb-hd"><h2 translate="no">${L([`${tmFrom(m)} 的关注清单`, `${tmFrom(m)}’s follow list`])}</h2><span class="sub">${L([`更新于 ${fmtAgo(m.updated)}`, `updated ${fmtAgo(m.updated)}`])}</span><span style="flex:1"></span>${tmMineMenu(o, 'follows')}</div>`;
  if (!d) return hd + `<p class="sub">${L(['等其他成员的电脑上线后才看得到', 'Shows once another member’s computer is online'])}</p>`;
  const au = d.authors || [], kw = d.keywords || [];
  const me = o.meta.mine, btn = arg => me ? '' : `<button class="ghost mini" onclick="tmFollow(${jsq(JSON.stringify(arg))})">${L(['我也关注', 'Follow too'])}</button>`;
  return hd + `<div class="kb-h">${L(['作者', 'Authors'])} <span class="sub">${au.length}</span></div>`
    + (au.length ? `<div class="kb-items">${au.map(a => `<div class="kb-it" style="cursor:default"><span class="tt" translate="no">${esc(a.author || a.author_id)}</span><span class="k">${esc(tmPlat(a.platform))}</span>${btn({ author: a })}</div>`).join('')}</div>` : `<p class="sub">${L(['没有', 'None'])}</p>`)
    + `<div class="kb-h">${L(['关键词', 'Keywords'])} <span class="sub">${kw.length}</span></div>`
    + (kw.length ? `<div class="kb-items">${kw.map(k => `<div class="kb-it" style="cursor:default"><span class="tt" translate="no">${esc(k)}</span>${btn({ keyword: k })}</div>`).join('')}</div>` : `<p class="sub">${L(['没有', 'None'])}</p>`);
}
async function tmFollow(arg) {
  await tmAct({ follow: JSON.parse(arg) }, L(['已关注：「此刻」的「群聊」里能看到', 'Followed — see it under Chats on Now']));
}
async function tmShareMine(kind, anchor) {
  const t = tmTeam();
  const what = kind === 'favs' ? L(['只含公开网页的收藏，微信、邮件里的不放', 'only items from public sites; WeChat and email stay private']) : L(['关注的作者和关键词，微信群不放', 'authors and keywords you follow; WeChat groups stay private']);
  if (await askPop(anchor, { title: L([`共享到「${t.name}」的团队资料？`, `Share to the “${t.name}” library?`]), msg: L([`全队只读可见，自动更新；${what}`, `Read-only for the whole team, kept up to date; ${what}`]),
    actions: [['no', L(['取消', 'Cancel'])], ['yes', L(['共享', 'Share']), 'pri']] }) !== 'yes') return;
  tmAct({ share: { team: t.id, kind } }, L(['已共享到团队资料', 'Shared to the team library']));
}
// 在团队里新建项目（第二期）：本机建一件在做并直接共享进来，勾选参与人
async function tmNewProject(anchor) {
  const t = tmTeam();
  if(tm?.realm==='enterprise'&&tm.corporate_writable)return tmCorpNew(anchor,t);
  if(tm?.realm==='enterprise'&&!tm.enterprise_writable)return toast(L(['当前身份或许可只允许阅读','Your identity or license is read-only']));
  const name = await askPop(anchor, { title: L(['新建团队项目', 'New team project']), placeholder: L(['项目名', 'Project name']), ok: L(['下一步', 'Next']) });
  if (name === null || !name.trim()) return;
  const members = await tmPick(anchor, t, L([`「${name.trim()}」谁能看到`, `Who can see “${name.trim()}”`]), []);
  if (members) tmAct({ new_project: { team: t.id, name: name.trim(), members } }, L(['已新建，项目里也有', 'Created — also in your Projects']));
}
// 把我的在做并进别人的团队项目（第二期）：成为这个项目的一部分，参与人跟着这个项目
async function tmJoinPart(team, obj, anchor) {
  const r = await wkPjsLoad();
  const free = (r?.projects || []).filter(p => p.status === 'active' && !tm.shares?.['project:' + p.id]);
  if (!free.length) return toast(L(['没有可并进的项目', 'No projects to add']));
  const id = await askPop(anchor, { title: L(['并进哪个项目', 'Add which project']), msg: L(['它的事项并进该团队项目，你本机的照旧', 'Its items join this team project; your own copy stays']), options: free.map(p => [p.id, p.name, { icon: ndsIcon('folder') }]), ok: L(['并进来', 'Add']) });
  if (id !== null) tmAct({ share: { team, kind: 'project', id: +id, parent: obj } }, L(['已并进来', 'Added']));
}
// 团队页直接共享自己的在做 / 知识主题（原来要去在做、知识页的 ⋯ 里找）
async function tmShareProject(anchor) {
  const r = await wkPjsLoad();
  const free = (r?.projects || []).filter(p => p.status === 'active' && !tm.shares?.['project:' + p.id]);
  if (!free.length) return toast(L(['没有可共享的项目', 'No projects to share']));
  const id = await askPop(anchor, { title: L(['共享哪个项目', 'Share which project']), options: free.map(p => [p.id, p.name, { icon: ndsIcon('folder') }]), pick: true });
  if (id !== null) tmShare('project', +id, anchor, tmCur);
}
async function tmShareTopic(anchor) {
  let k;
  try { k = await req('/api/kb'); } catch (e) { return toast(e.message); }
  const free = (k.topics || []).filter(x => !tm.shares?.['topic:' + x.id]);
  if (!free.length) return toast(L(['没有可共享的知识主题', 'No topics to share']));
  const id = await askPop(anchor, { title: L(['共享哪个主题', 'Share which topic']), options: free.map(x => [x.id, x.name]), pick: true });
  if (id !== null) tmShare('topic', +id, anchor, tmCur);
}
async function tmNew(anchor) {
  const v = await askPop(anchor, { title: L(['新建团队', 'New team']), placeholder: L(['团队名（1～40 个字）', 'Team name (1–40 characters)']), ok: L(['新建', 'Create']) });
  if (v === null || !v.trim()) return;
  const r = await tmAct({ create: { name: v.trim() } }, L(['已新建团队，点「邀请」加同事', 'Team created — use Invite to add colleagues']));
  if (r) { tmCur = r.teams.find(t => t.name === v.trim() && t.role === 'owner')?.id || tmCur; tmTab = 'mem'; tab('tm'); }
}
async function tmInvite(anchor) {
  const t = tmTeam();
  const v = await askPop(anchor, { title: L([`邀请加入「${t.name}」`, `Invite to “${t.name}”`]), msg: L(['对方点「加入」后才占名额', 'A seat is used once they join']), placeholder: L(['对方登录囤囤鼠用的邮箱', 'The email they sign in with']), ok: L(['邀请', 'Invite']) });
  if (v === null || !v.trim()) return;
  tmAct({ invite: { team: t.id, email: v.trim() } }, L(['已邀请，对方在「此刻」的「等你拍板」里点「加入」', 'Invited — they choose Join in Now › Needs you']));
}
async function tmRespond(id, accept) {
  const r = await tmAct({ respond: { invite: id, accept } }, accept ? L(['已加入团队', 'Joined the team']) : L(['已拒绝邀请', 'Invite declined']));
  if (r && accept) { tmCur = r.teams[r.teams.length - 1]?.id || tmCur; tmTab = 'pj'; tab('tm'); }
}
// 首页「待处理」里的邀请：两个按钮拍板（DESIGN §4）
async function tmInviteAsk(id, anchor) {
  const i = (home?.team_invites || []).find(x => x.id === id);
  if (!i) return;
  const v = await askPop(anchor, { title: L([`加入「${i.team_name}」？`, `Join “${i.team_name}”?`]), msg: L([`${i.inviter_nick} 邀请你；你的数据不会自动共享`, `${i.inviter_nick} invited you; nothing of yours is shared automatically`]),
    actions: [['no', L(['不加入', 'Decline'])], ['yes', L(['加入', 'Join']), 'pri']] });
  if (v !== null) tmRespond(id, v === 'yes');
}
async function tmNick(anchor) {
  const t = tmTeam(), me = t.members.find(m => m.user === tm.me);
  const v = await askPop(anchor, { title: L(['我在团队里的昵称', 'My nickname in the team']), value: me?.nick || '', ok: L(['保存', 'Save']) });
  if (v !== null && v.trim()) tmAct({ nick: { team: t.id, nick: v.trim() } }, L(['已改昵称', 'Nickname saved']));
}
async function tmLeave(anchor) {
  const t = tmTeam(), solo = t.members.filter(m => m.left == null).length === 1;
  const c=tmCorpContext(t.id),me=tm.me;
  if(tm.realm==='enterprise'&&tmMemberNeedsHandoff(t,me))return tmMemberOpen(me,'handoff');
  if (t.role === 'owner' && !solo) return toast(L(['转让所有者后才能离开团队', 'Transfer ownership before leaving the team']));
  const v = await askPop(anchor, { title: L([`离开「${t.name}」？`, `Leave “${t.name}”?`]), msg: solo
    ? L(['你是唯一的成员，离开即删除团队；本机的项目与知识不受影响', 'You are the only member, so leaving deletes the team; your own projects and topics stay'])
    : tm.realm==='enterprise'?L(['企业项目须先完成负责人移交。离开后失去团队访问权限；个人原件和原署名保留。','Corporate project handoffs must be complete first. Leaving removes team access; personal originals and authorship remain.']):L(['你负责的共享转给所有者；本机的团队内容删除，项目与知识不受影响', 'What you lead passes to the owner; team content leaves this computer, your projects and topics stay']),
    actions: [['no', L(['不离开', 'Stay'])], ['yes', solo ? L(['删除团队', 'Delete team']) : L(['离开', 'Leave']), 'danger']] });
  if (v === 'yes' && tmCorpLive(c) && tm.me===me && await tmAct({ leave: { team: t.id } }, solo ? L(['团队已删除', 'Team deleted']) : L(['已离开团队', 'You left the team']))) { tmCur = null; tmSel = null; }
}
async function tmRemove(user, anchor) {
  const t = tmTeam(), m = t.members.find(x => x.user === user);
  if(!m||m.left!=null||t.role!=='owner'||user===tm.me)return;
  const c=tmCorpContext(t.id);
  if(tm.realm==='enterprise'&&tmMemberNeedsHandoff(t,user))return tmMemberOpen(user,'handoff');
  const v = await askPop(anchor, { title: L([`把 ${m.nick} 移出团队？`, `Remove ${m.nick}?`]), msg: tm.realm==='enterprise'?L(['企业项目须先完成负责人移交，接收人确认后才能移除。移除后撤销团队访问权限，历史和原署名保留。','Corporate project handoffs must be accepted before removal. Removal revokes team access while preserving history and authorship.']):L(['他负责的共享转给你；他的电脑下次同步时删掉团队内容', 'What they lead passes to you; their computer drops the team content on its next sync']),
    actions: [['no', L(['不移出', 'Keep'])], ['yes', L(['移出', 'Remove']), 'danger']] });
  if (v === 'yes' && tmCorpLive(c) && tmTeam()?.role==='owner' && tmTeam()?.members.some(m=>m.user===user&&m.left==null))return tmAct({ remove: { team: t.id, user } }, L(['已移出', 'Removed']));
}
async function tmTransfer(user, anchor) {
  const t = tmTeam(), m = t.members.find(x => x.user === user);
  const v = await askPop(anchor, { title: L([`把所有者转让给 ${m.nick}？`, `Make ${m.nick} the owner?`]), msg: L(['转让后你变成普通成员', 'You become a regular member']),
    actions: [['no', L(['取消', 'Cancel'])], ['yes', L(['转让', 'Transfer']), 'pri']] });
  if (v === 'yes') tmAct({ transfer: { team: t.id, user } }, L(['已转让', 'Ownership transferred']));
}
// 在做 / 知识主题的 ⋯ 里：共享到团队（只加入一个团队就直接是它）；共享过的改参与人或取消
// 个人项目 ↔ 团队项目互相指路（d）：页头一个标记，点了到另一页。原来两边的入口都藏在 ⋯ 里
const wkTeamChip = pid => { const sh = tm?.shares?.[`project:${pid}`], t = sh && (tm.teams || []).find(x => x.id === sh.team); return t ? `<a class="hd-link" role="button" tabindex="0" translate="no" onclick="tmCur=${jsq(t.id)};tmSel=null;tmTab='mem';tab('tm')" onkeydown="keyAct(event,this)">${esc(t.name)} ›</a>` : ''; };
const tmMineChip = obj => { const k = Object.keys(tm?.shares || {}).find(k => k.startsWith('project:') && tm.shares[k].obj === obj); return k ? `<a class="hd-link" role="button" tabindex="0" onclick="wkGo(${+k.split(':')[1].split('@')[0]})" onkeydown="keyAct(event,this)">${L(['我的项目', 'My project'])} ›</a>` : ''; };
const tmShareBtn = (kind, id) => {
  if (!tm?.teams?.length) return '';
  const s = tm.shares?.[`${kind}:${id}`], t = s && tm.teams.find(x => x.id === s.team);
  if (!t) return `<button class="ghost" onclick="tmShare('${kind}',${id},this.closest('details'))">${kind === 'project' ? L(['共享给团队…', 'Share with team…']) : L(['共享给团队…', 'Share to team library…'])}</button>`;
  // 并进了别人的团队项目（第二期）：参与人跟着那个项目，这里只能移出
  if (s.parent) return `<button class="ghost" onclick="tmUnshare(${jsq(t.id)},${jsq(s.obj || '')},this.closest('details'))">${L([`从「${esc(t.name)}」的团队项目里移出…`, `Take out of the “${esc(t.name)}” team project…`])}</button>`;
  return (kind === 'project' ? `<button class="ghost" onclick="tmShare('project',${id},this.closest('details'))">${L([`团队「${esc(t.name)}」：改参与人…`, `Team “${esc(t.name)}”: change people…`])}</button>` : '')
    + `<button class="ghost" onclick="tmUnshare(${jsq(t.id)},${jsq(s.obj || '')},this.closest('details'))">${L([`取消共享到「${esc(t.name)}」…`, `Stop sharing to “${esc(t.name)}”…`])}</button>`;
};
async function tmShare(kind, id, anchor, team0) {
  const ts = (await tmFetch())?.teams || [];
  if (!ts.length) return toast(L(['先在「团队」页新建或加入一个团队', 'Create or join a team on the Teams page first']));
  const s = tm.shares?.[`${kind}:${id}`];
  let team = s?.team || team0 || ts[0].id;
  if (!s && !team0 && ts.length > 1) {
    const v = await askPop(anchor, { title: L(['共享到哪个团队', 'Share to which team']), options: ts.map(t => [t.id, t.name, { icon: ndsIcon('users') }]), pick: true });
    if (v === null) return;
    team = v;
  }
  const t = ts.find(x => x.id === team);
  if (kind === 'topic') {
    if (await askPop(anchor, { title: L([`共享到「${t.name}」的团队资料？`, `Share to the “${t.name}” library?`]), msg: L(['全队只读可见，自动更新；微信、邮件的原话不带', 'Read-only for the whole team, kept up to date; WeChat and email quotes stay private']),
      actions: [['no', L(['取消', 'Cancel'])], ['yes', L(['共享', 'Share']), 'pri']] }) !== 'yes') return;
    return tmAct({ share: { team, kind, id } }, L(['已共享到团队资料', 'Shared to the team library']));
  }
  // 项目：勾选参与人（默认只有自己），仅参与者可见
  const members = await tmPick(anchor, t, L([`「${t.name}」里谁能看到`, `Who in “${t.name}” can see it`]), s?.members || [], !!s);
  if (members && await tmAct({ share: { team, kind, id, members } }, s ? L(['已更新参与人', 'People updated']) : L(['已共享到团队', 'Shared to the team'])) && view === 'wk') wkRefresh();
}
// 勾选参与人的弹层：返回选中的账号编号，取消返回 null
async function tmPick(anchor, t, title, cur, edit) {
  const others = t.members.filter(m => m.left == null && m.user !== tm.me);
  const html = (others.length ? others.map(m => `<label class="tm-pick"><input type="checkbox" value="${m.user}"${cur.includes(m.user) ? ' checked' : ''}><span translate="no">${esc(m.nick)}</span></label>`).join('') : `<span class="tm-pick">${L(['团队里暂无其他成员，先邀请', 'No one else in the team — invite someone first'])}</span>`)
    + `<span class="tm-note">${L(tm?.realm==='enterprise'?['项目内容只向所选参与人开放；群聊需要单独共享。','Project content is available only to selected participants; chats need separate sharing.']:['不带聊天原话；所有者只看得到项目名和人数', 'No chat quotes; the owner only sees the name and head count'])}</span>`;
  const v = await askPop(anchor, { title, html, actions: [['no', L(['取消', 'Cancel'])], ['yes', edit ? L(['保存', 'Save']) : L(['共享', 'Share']), 'pri']] });
  return v === 'yes' ? [...$('paMsg').querySelectorAll('input:checked')].map(x => +x.value) : null;
}
async function tmUnshare(team, obj, anchor) {
  if (await askPop(anchor, { title: L(['取消共享？', 'Stop sharing?']), msg: L(['团队里的人将看不到它，你本机的不受影响', 'The team will no longer see it; yours stays']),
    actions: [['no', L(['不取消', 'Keep sharing'])], ['yes', L(['取消共享', 'Stop sharing']), 'danger']] }) !== 'yes') return;
  if (!await tmAct({ unshare: { team, obj } }, L(['已取消共享', 'Stopped sharing']))) return;
  if (view === 'wk') wkRefresh(); else if (view === 'kb') loadKb();
}
// 首页「待处理」：团队的事按团队名分组（A 团队有 A 团队的待处理，标清楚哪个团队）。
// 第一期是邀请；第二期加派给我的、交回来等我验收的、要我知悉的决定、有人想看原话的、我的 AI 交回的
const TM_AP = ['team_reveal', 'team_hand_back'];
let tmTodoList = [];
function tmTodoGroups() {
  const g = {}, add = (id, name, row) => (g[id] ||= [esc(name || ''), [], true])[1].push(row);
  for (const i of home?.team_invites || []) add(i.team, i.team_name, tdRow({ ic: 'team', t: L([`${esc(i.inviter_nick)} 邀请你加入`, `${esc(i.inviter_nick)} invited you`]),
    go: `tmInviteAsk(${jsq(i.id)},this)` }));
  for (const a of (home?.approvals || []).filter(a => TM_AP.includes(a.action))) {
    const v = a.payload || {};
    add(v.team, v.team_name, a.action === 'team_reveal'
      ? tdRow({ ic: 'team', t: L([`${esc(v.asker_nick)} 想看「${esc(v.title)}」的原话`, `${esc(v.asker_nick)} asks to see the original words of “${esc(v.title)}”`]), s: L(['出示后项目成员可见', 'Visible to the project once shown']), go: `apAsk(${a.id},this)` })
      : tdRow({ ic: 'team', t: L(['你的 AI 交回：', 'Your AI handed back: ']) + esc(v.title), s: esc(v.summary || ''), go: `apAsk(${a.id},this)` }));
  }
  tmTodoList = (home?.team_todo || []).flatMap(t => t.rows.map(r => ({ ...r, team_name: t.team_name })));
  tmTodoList.forEach((r, i) => add(r.team, r.team_name, tdRow({ ic: 'team',
    t: L({ assigned: [`派给你：${esc(r.title)}`, `Assigned to you: ${esc(r.title)}`], accept: [`交回结果：${esc(r.title)}`, `Result: ${esc(r.title)}`], ack: [`待知悉：${esc(r.title)}`, `To acknowledge: ${esc(r.title)}`],transfer:['项目归属需要你确认','Project ownership needs your confirmation'],recovery:['企业资产接管需要你确认','Corporate asset recovery needs your confirmation'],ai_result:['AI 交回结果待你确认','An AI result awaits your confirmation'] }[r.k]||['团队待处理','Team action needed']),
    s: r.k === 'accept' ? esc(r.hand_back?.summary || '') : esc(r.project_title || ''), go: `tmTodoAsk(${i},this)` })));
  return Object.values(g);
}
async function tmTodoAsk(i, anchor) {
  const r = tmTodoList[i];
  if (!r) return;
  const open = () => { tmCur = r.team; tmTab = 'pj'; tmSel = r.project; tab('tm'); };
  if(r.k==='transfer'){open();return tmTransferOpen(r.team,r.project,r.transfer);}
  if(r.k==='recovery'){open();return tmAdminOpen('inbox');}
  if(r.k==='ai_result'){open();return tmAdminOpen('knowledge',{team:r.team,project:r.project});}
  if (r.k === 'assigned') {
    const v = await askPop(anchor, { title: L([`派给你：${r.title}`, `Assigned to you: ${r.title}`]), msg: L([`所在项目「${r.project_title}」`, `In “${r.project_title}”`]),
      actions: [['open', L(['打开项目', 'Open project'])], ['hb', L(['交回结果…', 'Hand back…']), 'pri']] });
    if (v === 'open') open();
    if (v === 'hb') tmHandBack(r.team, r.obj, r.item, anchor);
  } else if (r.k === 'accept') {
    const h = r.hand_back || {};
    const v = await askPop(anchor, { title: L([`验收：${r.title}`, `Accept: ${r.title}`]), html: `<span style="white-space:pre-wrap">${esc(h.summary || '')}</span>${(h.links || []).map(l => '<br>' + extLink(l, esc(l))).join('')}`,
      actions: [['back', L(['退回', 'Send back'])], ['ok', L(['验收', 'Accept']), 'pri']] });
    if (v === 'ok') tmOp(r.team, r.obj, r.item, 'accept');
    if (v === 'back') tmOp(r.team, r.obj, r.item, 'status', { to: r.kind === 'need' ? 'doing' : 'open' });
  } else {
    const v = await askPop(anchor, { title: L([`要你知悉：${r.title}`, `For you to see: ${r.title}`]), msg: L([`「${r.project_title}」中的决定`, `A decision in “${r.project_title}”`]),
      actions: [['open', L(['打开项目', 'Open project'])], ['ack', L(['已知悉', 'Got it']), 'pri']] });
    if (v === 'open') open();
    if (v === 'ack') tmOp(r.team, r.obj, r.item, 'ack');
  }
}
// 在做左列：我参与的团队项目按团队名分段（不含我自己共享出去的），点开同一套项目页、只读
let wkTm = null;
const tmPjTitle = (team, obj) => (tm?.teams || []).find(t => t.id === team)?.projects?.find(p => p.obj === obj)?.title;
const wkTmGo = (team, obj) => { bdWho = ''; if (wkTm !== team + '/' + obj) wkHold(tmPjTitle(team, obj)); wkTm = team + '/' + obj; wkCur = -2; delete bdMode[TM_BD]; tab('wk'); };
// 打开一个团队项目：我共享出去的回我本机那份，别人的进同一个看板
function tmOpenProject(team, obj) {
  const src = Object.keys(tm?.shares || {}).find(k => k.startsWith('project:') && tm.shares[k].team === team && tm.shares[k].obj === obj && tm.shares[k].mode !== 'enterprise');
  return src ? wkGo(+src.split(':')[1].split('@')[0]) : wkTmGo(team, obj);
}
async function wkTmPage() {
  const reference=wkTm,generation=teamPageGeneration,namespace=tm?.namespace;
  const [t, o] = (reference || '/').split('/');
  let why = '';
  const ob = await req(`/api/teams/object?team=${encodeURIComponent(t)}&obj=${encodeURIComponent(o)}`).catch(e => { if (e.status !== 404) why = e.message; });
  if (view !== 'wk'||reference!==wkTm||generation!==teamPageGeneration||namespace!==tm?.namespace||teamNeedsReopen) return;
  if (why && wkPage?.tm === reference) return toast(why);   // 一次没读到：看板留着
  if (why) return wkHold(tmPjTitle(t, o), dsErr(why, 'loadWk()'));
  wkPage = { items: [], tm: reference };
  tmObj=null;
  const board = ob?.meta?.kind === 'project' && !!ob.data;
  put($('wkMain'), ob ? tmProjectHtml(ob, board) : `<p class="sub">${L(['该团队项目已不在', 'This team project is gone'])}</p>`);
  const filter=tmPersonFilter;tmPersonFilter=null;
  if (board) {
    bdPg[TM_BD] = tmBdPg(ob);
    if(filter?.gen===generation&&filter.ref===reference){
      const name=filter.user===tmObj.ctx.me?'我':tmObj.ctx.nick?.[filter.user];
      if(name&&bdPg[TM_BD].items.some(x=>x.owner===name))bdWho=name;
    }
    bdRender($('wkBd'), TM_BD);
  }
  if(ob)tmPublishedLoad(ob);
}
// 团队项目进同一个看板：事项换成看板认识的样子。编号用负数（本机事项都是正数），点开、改状态走团队改动通道（fuCard / fuSet 开头转过来）
const TM_BD = -2;
function tmBdPg(o) {
  const c = tmObj.ctx, d = o.data, mine = c.nick[c.me];
  const items = (d.items || []).map((it, n) => {
    const e = tmEff(it), h = it.history || [], own = e.assignee != null ? c.nick[e.assignee] || '' : it.owner || '';
    return { id: -(n + 1), kind: it.kind, title: it.title, status: e.status, owner: own && own === mine ? '我' : own, asker: it.asker === mine ? '我' : it.asker, due: it.due,
      created: h[0]?.at || 0, updated: Math.max(h.at(-1)?.at || 0, ...(it.pending || []).map(x => x.at || 0)), wait: !!(it.pending || []).length, waitWho: c.nick[it.origin] || '', tm: it,
      ai: it.ai && { n: 1, live: it.ai.st !== 'done', wait: it.ai.st === 'wait', who: L([`${it.ai.by}的 ${aiNm(it.ai.agent)}`, `${it.ai.by}’s ${aiNm(it.ai.agent)}`]) } };
  });
  return { project: { id: TM_BD, name: o.meta.title, goal: d.goal, status: d.status, progress: d.progress || {} }, items };
}
const tmBdItem = id => bdPg[TM_BD]?.items.find(x => x.id === id)?.tm;
// 成员新建、负责人那台还没并进的（adding）：还不是一条真事项，打不开也改不了
const tmBdAdding = it => it?.adding && (toast(L(['等负责人的电脑确认后才能打开', 'Available once the lead’s computer confirms it'])), true);
function tmBdOpen(id) { const it = tmBdItem(id); if (it && !tmBdAdding(it)) tmItemOpen(it.obj, it.id); }
// 团队看板「要做」栏的 ＋（任务 133 第 3 步）：发一条新建改动，负责人那台应用时落进它的在做；之前先挂「等确认」
async function tmBdAdd(btn) {
  const o = tmObj, c = o?.ctx;
  if (!c) return;
  if (c.readonly) return toast(L(['当前身份或许可只允许阅读', 'Your identity or license is read-only']));
  const t = await askPop(btn, { title: L(['添加到「要做」', 'Add to To do']), placeholder: L(['一句话写要做什么', 'What needs doing, in a line']), ok: L(['添加', 'Add']) });
  if (t?.trim()) tmOp(c.team, o.meta.obj, 0, 'add', { title: t.trim(), kind: 'need' });
}
// 团队项目上的 AI 会话（任务 133 第 2 步）：开在本机自己并进这个项目的那份里——目录、会话只在本机，投影里只有事项。
// 还没有就选目录、建一份同名的并进来，再开会话
const tsPartId = obj => +(Object.keys(tm?.shares || {}).find(k => k.startsWith('project:') && tm.shares[k].obj === obj)?.split(':')[1] || 0);
const tmBdPart = () => { const id = tmObj ? +tsMineProject(tmObj) || 0 : 0; return id ? (pj?.projects || []).find(x => x.id === id) || { id } : null; };
async function tmBdAi() {
  const p = tmBdPart();
  if (p?.dirs?.length) return asOpen(p.id, p.recent?.[0]?.id || null);
  const id = await tmBdPartReady();
  if (id) asOpen(id, null);
}
// 本机并进这个团队项目、接了目录的那份：没有就选目录、建一份并进来；返回它的编号，没成 0
async function tmBdPartReady() {
  const o = tmObj; if (!o) return 0;
  const p = tmBdPart();
  if (p?.dirs?.length) return p.id;
  if (o.ctx?.readonly) return toast(L(['当前身份或许可只允许阅读', 'Your identity or license is read-only'])), 0;
  toast(L(['先选工作目录，AI 在该目录中工作', 'Choose a working folder first']));
  let dir = null;
  try { dir = (await postJ('/api/files/pick', {})).path; } catch (e) { return toast(e.message), 0; }
  if (!dir) return 0;
  let id = p?.id;
  if (!id) {
    const r = await post('/api/work/projects', { name: o.meta.title });
    if (r.error) return toast('✗ ' + r.error), 0;
    if (!await tmAct({ share: { team: o.team, kind: 'project', id: r.id, parent: o.meta.obj } })) return 0;
    id = r.id;
  }
  return await pjAddDir(dir, id) ? id : 0;
}
const aiNm = a => ({ claude: 'Claude', codex: 'Codex', pi: 'Bot', antigravity: 'Antigravity' })[a] || a || 'AI';
// 事项派给 AI（任务 133 第 4 步）：选哪个 AI 就开一个带这条事项的会话；「先不开始」只把话填进会话页。
// t = {pid, item, title} 本机事项（AI 做完就是完成，不对再退回）；{team, obj, item, ref, title} 别人的团队事项（会话开在本机并进来的那份里，做完 hand_back 等人确认）
async function aiGive(btn, t) {
  const pid = t.team ? await tmBdPartReady() : t.pid;
  if (!pid) return;
  const p = (pj?.projects || []).find(x => x.id === pid);
  if (!p?.dirs?.length) { toast(L(['先选工作目录，AI 在该目录中工作', 'Choose a working folder first'])); return pjAttach(pid); }
  const ai = (await pjAgents()).sort((a, b) => (({ claude: 0, codex: 1 })[a.id] ?? 2) - (({ claude: 0, codex: 1 })[b.id] ?? 2));   // Claude、Codex 在前，Claude 是主按钮
  if (!ai.length) return;
  // 开工资料（NDS 28）：原话出处与答过的决定必带；项目原则可以不带。带了什么写进开工说明，事后能查本轮实际用了哪些
  let prep = null;
  if (!t.team) try { prep = await req('/api/work/prep?item=' + t.item); } catch (e) { return toast(L([`无法读取开工资料：${e.message}`, `Couldn’t load the starting material: ${e.message}`])); }
  const cut = (x, n) => { x = String(x || ''); return x.length > n ? x.slice(0, n) + '…' : x; };
  const lines = prep ? [...prep.sources.map(x => [L(['原话', 'Source']), x.quote || x.ref_id]), ...prep.decisions.map(x => [L(['决定', 'Decision']) + ' #' + x.id, x.question + ' → ' + x.answer])] : [];
  const prepHtml = lines.length || prep?.rules.length ? `<div class="gv-prep"><b>${L(['开工资料', 'Starting material'])}</b>${lines.map(([k, x]) => `<p><small>${k}</small><span translate="no">${esc(cut(x, 120))}</span></p>`).join('')}
    ${prep.rules.length ? `<details class="dr-fold"><summary>${L(['项目原则', 'Project rules'])} · <span id="gvN">${prep.rules.length}</span> / ${prep.rules.length}</summary><div onchange="$('gvN').textContent=this.querySelectorAll('[data-gv-rule]:checked').length">${paPick(prep.rules.map(x => ({ id: x.id, on: true, text: x.content })), 'data-gv-rule')}</div></details>` : ''}</div>` : '';
  // 项目小组：项目里开着的会话也能直接接手（替它认领、在会话里说一声）
  const crew = t.team ? [] : ((await agLoad().catch(() => null))?.sessions || []).filter(s => p.dirs.includes(s.project) && s.agent !== 'pi' && s.st !== 'stopped').slice(0, 6);
  const v = await askPop(btn, { title: L(['派给哪个 AI', 'Give to which AI']),
    html: `<p class="gv-t" translate="no" title="${esc(t.title)}">${esc(t.title)}</p>${prepHtml}`,
    actions: [['', L(['先不开始', 'Not yet'])], ...crew.map(s => ['s:' + s.id, s.title]), ...ai.map((a, n) => [a.id, L(['新开 ', 'New ']) + a.name, n ? '' : 'pri'])] });
  if (v === null) return;
  if (v.startsWith('s:')) {
    const r = await post('/api/agent/assign', { session: v.slice(2), item: t.item });
    if (r.error) return toast('✗ ' + r.error);
    toast(L(['已交给「', 'Given to “']) + crew.find(s => s.id === v.slice(2))?.title + L(['」', '”']));
    return fuRefresh();
  }
  const useRules = new Set([...document.querySelectorAll('#paMsg [data-gv-rule]:checked')].map(x => +x.dataset.gvRule));
  const material = prep ? [
    ...prep.decisions.map(x => L([`- 决定 #${x.id}：${x.question} → ${x.answer}${x.note ? `（${x.note}）` : ''}`, `- Decision #${x.id}: ${x.question} → ${x.answer}${x.note ? ` (${x.note})` : ''}`])),
    ...prep.rules.filter(x => useRules.has(x.id)).map(x => L([`- 项目原则 #${x.id}：${x.content}`, `- Project rule #${x.id}: ${x.content}`])),
    ...(prep.rules.some(x => !useRules.has(x.id)) ? [L([`- 本次不采用项目原则 ${prep.rules.filter(x => !useRules.has(x.id)).map(x => '#' + x.id).join('、')}`, `- Not using project rules ${prep.rules.filter(x => !useRules.has(x.id)).map(x => '#' + x.id).join(', ')} this time`])] : []),
  ] : [];
  const text = (t.team
    ? L([`处理团队项目里的事项「${t.title}」：get_work_project(team_project=${t.ref}) 里 id=${t.item} 的那条。做完用 hand_back(item=${t.item}, team_project=${t.ref}) 交回，我确认后它就是待验收，验收由负责人来。`,
      `Work on the team item “${t.title}”: id=${t.item} in get_work_project(team_project=${t.ref}). When done, hand_back(item=${t.item}, team_project=${t.ref}); once I confirm it is awaiting sign-off, and the lead signs off.`])
    : L([`处理事项「${t.title}」：get_work_project(id=${pid}) 里 id=${t.item} 的那条。做完用 set_work_item 标为 delivered（完成）。`,
      `Work on the item “${t.title}”: id=${t.item} in get_work_project(id=${pid}). When done, mark it delivered (done) with set_work_item.`]))
    + (material.length ? '\n\n' + L(['开工资料（本次按这些做）：', 'Starting material (use these this time):']) + '\n' + material.join('\n') : '');
  const titem = t.team ? { team: t.team, obj: t.obj, item: t.item } : undefined;
  if (!v) return pjAsGo(pid, text, t.team ? null : t.item, titem);
  const r = await postJ('/api/agent/open', { project: p.dirs[0].id, agent: v, text, item: t.team ? undefined : t.item, team_item: titem }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  if ($('drFuCard').open) drClose('drFuCard');
  if ($('drTmItem')?.open) drClose('drTmItem');
  asOpen(pid, r.session);
}
// 拖动 / ← → 改状态：先按 tmMay 核一遍（提出人那台还会再核），不许的说明原因，不发
function tmBdSet(id, b) {
  const it = tmBdItem(id), c = tmObj?.ctx;
  if (!it || !c || !b.status || tmBdAdding(it)) return;
  if (c.readonly) return toast(L(['当前身份或许可只允许阅读', 'Your identity or license is read-only']));
  if (!tmMay('status', b.status, it, c)) return toast(L(b.status === 'accepted' || b.status === 'dropped' ? ['只有提出人或负责人能验收或取消', 'Only the requester or lead can accept or drop this'] : ['已经派给别人了，由做的人改', 'Assigned to someone else; they move it']));
  tmOp(c.team, it.obj, it.id, 'status', { to: b.status });
}
tmFetch();
