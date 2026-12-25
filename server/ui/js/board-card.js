function fuCard(id) {
  if (id < 0) return tmBdOpen(id);
  const it = fuFind(id);
  if (!it) return;
  if (fuCur !== id) $('fuCardB').scrollTop = 0;
  fuCur = id;
  if ($('drFu').open) drClose('drFu');
  const ev = [...(it.events || [])].sort((a, b) => a.msg_ts - b.msg_ts || a.id - b.id), pend = fuChk(it) ? fuEv(it) : null;
  const at = s => ev.filter(e => e.applied === 1 && e.to_status === s).pop()?.msg_ts;
  const step = (t, v, d) => `<div class="${d ? 'd' : ''}"><b>${t}</b>${v}</div>`;
  const life = it.kind === 'need' ? `<div class="cd-life">${step(L(['提出', 'Raised']), fuMd(it.created), 1)}${step(L(['排期', 'Scheduled']), it.due ? it.due.slice(5) : L(['未定', 'Not set']), !!it.due)}`
    + `${step(L(['上线', 'Shipped']), at('delivered') ? fuMd(at('delivered')) : it.status === 'doing' ? L(['等你点', 'Your call']) : '', !!at('delivered') && ['delivered', 'accepted'].includes(it.status))}`
    + `${step(L(['验收', 'Signed off']), at('accepted') ? fuMd(at('accepted')) : it.status === 'delivered' ? L(['等客户说', 'Client to confirm']) : '', it.status === 'accepted')}</div>` : '';
  const line = e => e.kind === 'ai_wake' ? (e.quote ? L(['上游已交付，已通知会话', 'Upstream delivered; told session']) : L(['上游已交付，暂无会话接手', 'Upstream delivered; no session on it']))
    : e.kind === 'ai_start' ? L(['交给 AI 做', 'Handed to AI']) : e.kind === 'ai_done' ? L(['AI 标记完成', 'AI marked it done'])
    : e.kind === 'note' ? L(['你补充', 'You noted'])
    : !e.from_status ? (it.asker && !wkMe(it.asker) ? `${esc(it.asker)} ${L(['提出', 'raised it'])}` : L(['记下', 'Logged']))
    : e.by === 'human' ? L([`你已改为「${wkSt(e.to_status)}」`, `You set ${wkSt(e.to_status)}`])
    : (e.applied === 1 ? L([`AI 看出「${wkSt(e.to_status)}」`, `AI saw ${wkSt(e.to_status)}`]) : L([`AI 认为「${wkSt(e.to_status)}」`, `AI thinks ${wkSt(e.to_status)}`])) + (e === pend ? ` <span class="tg w">${L(['待核对', 'To check'])}</span>` : '');
  // 下一步：每个状态只有一件最该做的事，放在状态条下面最显眼处（毫无主次；已上线的我怎么操作）
  const NEXT = {
    raised: [['doing', L(['开始做', 'Start'])], it.asker && !wkMe(it.asker) ? L([`${esc(it.asker)} 提出，尚未开始`, `Raised by ${esc(it.asker)}, not started`]) : L(['尚未开始', 'Not started'])],
    doing: [['delivered', L(['已上线', 'Shipped'])], L(['上线后点击，上线日期记为今天', 'Mark it when it is live; dated today'])],
    delivered: [['accepted', L(['客户已验收', 'Client approved'])], L(['已上线，等待客户验收', 'Live; waiting for the client to approve']), ['doing', L(['退回在做', 'Back to doing'])]],
    accepted: [null, L(['客户已验收，该事项结束', 'Approved by the client; done']), ['doing', L(['重新打开', 'Reopen'])]],
    dropped: [['raised', L(['恢复', 'Restore'])], L(['已取消', 'Cancelled'])],
    open: [['done', L(['标记完成', 'Mark done'])], ''],
  }[it.status] || [null, ''];
  const nb = (x, pri) => x ? `<button class="mini${pri ? ' pri' : ''}" onclick="fuSet(${id},{status:'${x[0]}'})">${x[1]}</button>` : '';
  const give = ['raised', 'doing', 'open'].includes(it.status) && it.kind !== 'decision' ? `<button class="mini" onclick="aiGive(this,{pid:${it.project_id},item:${id},title:${jsq(it.title)}})">${L(['派给 AI…', 'Give to AI…'])}</button>` : '';
  const next = `<div class="cd-next"><span>${NEXT[1]}</span><span class="grow"></span>${give}${nb(NEXT[2])}${nb(NEXT[0], 1)}</div>`;
  // 右边一列属性：是什么、谁提的、排期、等哪些事项
  const kv = (t, v) => v ? `<dt>${t}</dt><dd>${v}</dd>` : '', act = ['raised', 'doing', 'open'].includes(it.status) && it.kind !== 'decision';
  const side = `<dl class="cd-kv">${kv(L(['类型', 'Type']), L(WK_KIND[it.kind] || [it.kind, it.kind]) + (it.kind === 'need' ? `<nt-select class="mini" aria-label="${L(['类别', 'Category'])}" onchange="fuSet(${id},{cat:this.value})">${['新增', '修复', '优化', '调整'].map(c => `<option value="${c}"${fuCat(it) === c ? ' selected' : ''}>${fuCatT(c)}</option>`).join('')}</nt-select>` : ''))}${
    kv(L(['提出人', 'Raised by']), it.asker && `<span translate="no">${esc(it.asker)}</span>`)}${kv(L(['来自', 'From']), it.via && it.via !== '其他' && `<span translate="no">${esc(it.via)}</span>`)}${
    kv(L(['排期', 'Date']), `<input type="date" required aria-required="false" placeholder="${L(['选日期', 'Pick a date'])}" aria-label="${L(['排期', 'Date'])}" value="${esc(it.due || '')}" onchange="fuSet(${id},{due:this.value})">`)}${
    it.project_id > 0 && it.kind !== 'decision' ? kv(L(['等待', 'Waits for']), (it.deps ? it.deps.split(',').map(x => `<span translate="no">#${x} ${esc(fuFind(+x)?.title || '')}${it.waits?.includes(+x) ? '' : ' ✓'}</span>`).join('') : '') + `<button type="button" class="lk-more" onclick="fuDeps(this,${id})">${it.deps ? L(['修改', 'Edit']) : L(['选择事项', 'Choose items'])}</button>`) : ''}</dl>`;
  $('fuCardT').textContent = it.title;
  const sb = fuSibs(id);
  const step1 = (d, t, on) => `<button type="button" class="nds-icon" onclick="fuStep(${d})"${on ? '' : ' disabled'} title="${t}" aria-label="${t}">${ndsIcon('next')}</button>`;
  put($('fuNav'), (sb.ids.length > 1 ? step1(-1, L(['上一张', 'Previous']), sb.i > 0) + `<span class="num">${sb.i + 1} / ${sb.ids.length}</span>` + step1(1, L(['下一张', 'Next']), sb.i < sb.ids.length - 1) : '')
    + agMore((act ? `<button class="ghost" onclick="fuSet(${id},{status:'dropped'})">${L(['不做了', 'Drop'])}</button>` : '') + `<button class="ghost" onclick="fuSet(${id},{dismissed:true});drClose('drFuCard')">${L(['标为无关', 'Dismiss'])}</button>`));
  const dup = fuDup(it);
  put($('fuCardB'), (dup ? `<div class="fu-dup"><div><strong translate="no">${esc(dup.title)}</strong><span>${L(['可能重复', 'Possible duplicate'])}${dup.due ? ' · ' + L([`截止 ${dup.due.slice(5)}`, `due ${dup.due.slice(5)}`]) : ''}</span></div><a class="olink" role="button" tabindex="0" onclick="fuDupNo(${it.id},${dup.id})" onkeydown="keyAct(event,this)">${L(['不是', 'No'])}</a><button class="mini pri" onclick="fuMerge(${it.id},${dup.id})">${L(['合并', 'Merge'])}</button></div>` : '') + `<div class="cd-g"><div>${life}
    ${pend ? `<div class="kr cd-chk"><div class="t">${L(['AI 从群里看出状态变了，先核对', 'The AI thinks the status changed — check it'])}</div><q><span>${fuMd(pend.msg_ts)}${W('：', ': ')}</span>${esc(pend.quote || '')}</q>${fuNoNewTip(it, pend)}<div class="a">${fuChkBtns(it, pend)}</div></div>` : next}
    ${fuAiBack(it)}
    ${it.kind==='need' && it.project_id>0 && !smp && !tm?.shares?.['project:'+it.project_id] ? `<h3 class="lk-h">${W('验收条件','Acceptance criteria')}<button type="button" class="lk-more" id="dvOpen" onclick="dvOpen(${id},${+it.project_id})">${L(['交付与验收','Deliveries & review'])} ›</button></h3><textarea id="fuCriteria" rows="2" maxlength="2000" aria-label="${W('验收条件','Acceptance criteria')}" onchange="fuSet(${id},{criteria:this.value})">${esc(it.criteria||'')}</textarea>` : ''}
    <div id="fuAi"></div>
    <h3 class="lk-h">${L(['经过', 'History'])}</h3>
    <div class="cd-tl">${[...ev].reverse().map(e => `<div class="e"><time title="${esc(new Date(e.msg_ts * 1000).toLocaleString())}">${fuMd(e.msg_ts)}</time><div translate="no">${line(e)}${e.quote ? `<q${e.quote.length > 90 ? ' class="long" role="button" tabindex="0" onclick="this.classList.toggle(\'all\')" onkeydown="keyAct(event,this)"' : ''}>${wxEmo(esc(e.kind === 'ai_done' ? tkPlain(e.quote) : e.quote))}</q>` : ''}${e.platform==='nuttle-piece' && /^piece:\d+$/.test(e.ref_id) ? `<button class="sec-link" onclick="casePiece(${+e.ref_id.slice(6)})">${L(['查看成品','Open piece'])} ›</button>` : e.ref_id ? (e.kind === 'ai_start' || e.kind === 'ai_done' ? ` <a class="f-go" onclick="drClose('drFuCard');asOpen(${it.project_id},${jsq(e.ref_id)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['会话 ›', 'Session ›'])}</a>` : ` <a class="f-go" onclick="wkJump(${id},${jsq(String(e.id))})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['原话 ›', 'Source ›'])}</a>`) : ''}</div></div>`).join('')}</div>
    </div><aside>${side}</aside></div>`);
  put($('fuCardF'), `<input id="fuNote" placeholder="${L(['补充说明：电话内容、改动内容…', 'Add a note: a call, a change…'])}" onkeydown="if(event.key==='Enter')fuNote(${id})"><button class="mini" onclick="fuNote(${id})">${L(['记下', 'Save'])}</button>`);
  if (!$('drFuCard').open) drOpen('drFuCard');
  if (it.ai) fuAiLoad(it);
}
// 详情里直接切上一张 / 下一张（不改状态也能往下看；一定要关闭再打开？）；键盘 ← → 同
function fuStep(d) { const { ids, i } = fuSibs(fuCur); const n = ids[i + d]; if (n) fuCard(n); }
document.addEventListener('keydown', e => { if (!$('drFuCard')?.open || e.target.closest?.('input,textarea,nt-select') || e.altKey || e.ctrlKey || e.metaKey) return; if (e.key === 'ArrowLeft') fuStep(-1); else if (e.key === 'ArrowRight') fuStep(1); });
// AI 交回：它最后说的话 + 两个按钮，不替你改状态（同「AI 判断的上线先进核对」）
// 项目小组：这项要等哪些事项交付后才开工（勾选同项目里的其他事项）
async function fuDeps(btn, id) {
  const it = fuFind(id);
  if (!it) return;
  const cur = new Set((it.deps || '').split(',').filter(Boolean).map(Number));
  const pool = [...new Map([...(bdPg[it.project_id]?.items || []), ...(fuData?.items || [])].filter(x => x.project_id === it.project_id).map(x => [x.id, x])).values()].filter(x => x.id !== id && x.kind !== 'decision' && (cur.has(x.id) || !['accepted', 'done', 'resolved', 'dropped'].includes(x.status)));
  if (!pool.length) return toast(L(['同项目中暂无其他事项', 'No other items in this project']));
  const v = await askPop(btn, { title: L(['等哪些事项交付', 'Wait for which items']), input: false, ok: L(['保存', 'Save']),
    html: paPick(pool.map(x => ({ id: x.id, on: cur.has(x.id), text: `#${x.id} ${x.title}` })), 'data-dep') });
  if (v === null) return;
  const after = [...document.querySelectorAll('#paMsg [data-dep]:checked')].map(x => +x.dataset.dep);
  const r = await post('/api/work/deps', { id, after });
  if (r.error) return toast('✗ ' + r.error);
  fuRefresh();
}
function fuAiBack(it) {
  const ev = [...(it.events || [])].sort((a, b) => b.id - a.id), done = ev.find(e => e.kind === 'ai_done');
  if (!done || !['raised', 'doing'].includes(it.status) || ev.some(e => e.by === 'human' && e.id > done.id)) return '';
  return `<div class="kr" style="border:0;padding-top:0"><q><span>${L(['AI 交回：', 'AI reports: '])}</span>${esc(tkPlain(done.quote).slice(0, 400))}</q>`
    + `<div class="a"><button class="mini" onclick="fuSet(${it.id},{note:${jsq(L(['AI 标为完成，核对后未完成', 'AI said done; not yet']))}})">${L(['未完成', 'Not yet'])}</button><button class="mini pri" onclick="fuSet(${it.id},{status:'delivered'})">${L(['记成已上线', 'Mark shipped'])}</button></div></div>`;
}
// 上线之后：发给客户（起草一句，只复制不代发）、成本（用时 + 会话 + 用量）、发版（会话期间的提交 + 部署）
async function fuAiLoad(it) {
  const r = await req('/api/work/item/ai?id=' + it.id).catch(() => null);
  if (!r || fuCur !== it.id) return;
  const live = ['delivered', 'accepted'].includes(it.status), hm = s => s >= 3600 ? L([`${Math.floor(s / 3600)} 小时 ${Math.round(s % 3600 / 60)} 分`, `${Math.floor(s / 3600)}h ${Math.round(s % 3600 / 60)}m`]) : L([`${Math.max(1, Math.round(s / 60))} 分钟`, `${Math.max(1, Math.round(s / 60))} min`]);
  const tok = n => n >= 10000 ? L([`${Math.round(n / 10000)} 万 token`, `${Math.round(n / 1000)}k tokens`]) : `${n} token`;
  const ses = r.sessions.map(s => `<div class="as-row" role="button" tabindex="0" onclick="drClose('drFuCard');asOpen(${it.project_id},${jsq(s.id)})" onkeydown="keyAct(event,this)"><b translate="no">${agMark((agData?.sessions || []).find(x => x.id === s.id)?.agent || s.agent)}${esc(s.title)}</b><span class="f-st ${s.asks ? 'warn' : s.st === 'running' ? 'ok' : ''}">${s.asks ? L(['等你', 'Needs you']) : s.st === 'running' ? s.bg?.length ? L(['等后台任务', 'Background task']) : L(['在跑', 'Running']) : L(['做完', 'Done'])}</span><small>${fmtAgo(s.updated)}</small></div>`).join('');
  put($('fuAi'), `<div class="kb-h">${L(['AI 会话', 'AI sessions'])}</div><div class="fu-ses">${ses}</div>`
    + (live ? `<div class="kb-h">${L(['发给客户', 'Tell the client'])}</div><div class="fu-draft" id="fuDraft"><button class="mini" onclick="fuDraft(${it.id},this)">${L(['起草消息', 'Draft a message'])}</button></div>`
      + `<div class="kb-h">${L(['成本', 'Cost'])}</div><dl class="cd-kv"><dt>${L(['用时', 'Time'])}</dt><dd>${hm(r.secs)}</dd><dt>${L(['AI 会话', 'Sessions'])}</dt><dd>${r.sessions.length}</dd>${r.tokens ? `<dt>${L(['AI 用量', 'AI usage'])}</dt><dd>${tok(r.tokens)}</dd>` : ''}</dl>`
      + `<div class="kb-h">${L(['发版', 'Release'])}</div><div class="cd-tl">${r.commits.map(c => `<div class="e"><time>${fuMd(c.at)}</time><div translate="no"><span class="mono">${esc(c.sha)}</span> ${esc(c.msg)}</div></div>`).join('') || `<p class="sub">${L(['会话期间没有新提交', 'No commits during the sessions'])}</p>`}`
      + (r.deploy ? `<div class="e"><time>${fuMd(r.deploy)}</time><div>${L(['部署 · 你点的「已上线」', 'Deployed · you marked it shipped'])}</div></div>` : '') + '</div>' : ''));
}
async function fuDraft(id, btn) {
  btn.disabled = true;
  const r = await post('/api/work/item/draft', { id }).catch(e => ({ error: e.message }));
  btn.disabled = false;
  if (r.error) return toast('✗ ' + r.error);
  put($('fuDraft'), `<q translate="no">${esc(r.text)}</q><div style="display:flex;gap:8px;margin-top:8px"><button class="mini" onclick="fuDraft(${id},this)">${L(['换一句', 'Another'])}</button><button class="mini pri" onclick="navigator.clipboard.writeText(${jsq(r.text)}).then(()=>toast(L(['已复制，去群里发', 'Copied'])))">${L(['复制', 'Copy'])}</button></div>`);
}
async function fuNote(id) {
  const v = $('fuNote').value.trim();
  if (!v) return;
  const r = await post('/api/work/item', { id, note: v });
  if (r.error) return toast('✗ ' + r.error);
  $('fuNote').value = ''; drDirtySet.delete('drFuCard');
  fuRefresh();
}
// 核对（第 6 页）：AI 判的上线 / 验收等不直接改状态。原话在上、两个按钮在下；原话像「还是这样」「没部署」的，「还没」是主按钮
const FU_NEG = /还是|没有|没看到|没好|没上|没部署|不行|不对|问题|报错|未|不能|失败|改一下|修改|一下吧|需要|能不能|麻烦|吗[？?]?$/;
// 没有新依据：AI 判断引用的消息，就是提出这条事项时的那句原话（典型：拿提需求的话判「已上线」）
const fuNoNew = (it, e) => !!e?.ref_id && (it.events || []).some(x => x.id < e.id && !x.from_status && x.ref_id === e.ref_id);
const fuNoNewTip = (it, e) => fuNoNew(it, e) ? `<div class="cd-nonew">${L([`未找到${e.to_status === 'accepted' ? '验收' : '上线'}依据：引用的是 ${fuMd(e.msg_ts)} 提出该事项时的原话`, `No evidence: this quote is from when the item was raised (${fuMd(e.msg_ts)})`])}</div>` : '';
function fuChkBtns(it, e) {
  const to = e.to_status, nn = fuNoNew(it, e), neg = nn || FU_NEG.test(e.quote || ''), old = e.applied === 1;
  const no = nn ? (old ? L(['退回在做', 'Back to doing']) : L([`保持「${wkSt(it.status)}」`, `Keep ${wkSt(it.status)}`])) : to === 'delivered' ? L(['尚未上线', 'Not live yet']) : to === 'accepted' ? L(['客户尚未确认', 'Not approved yet']) : L(['不对', 'Wrong']);
  const yes = to === 'delivered' ? L(['确实已上线', 'It is live']) : to === 'accepted' ? L(['客户已确认', 'Client approved']) : L([`确实「${wkSt(to)}」`, `Yes, ${wkSt(to)}`]);
  const b = (t, pri, body) => `<button class="mini${pri ? ' pri' : ''}" ${body === y && to === 'delivered' ? 'data-confirm-state="delivered" ' : ''}onclick="fuChkDo(this,${it.id},${body})">${t}</button>`;
  const y = old ? '{}' : `{confirm:${e.id}}`, n = old ? `{status:'doing'}` : '{}';
  return neg ? b(no, 1, n) + b(yes, 0, y) : b(yes, 1, y) + b(no, 0, n);
}
async function fuChkDo(btn, id, b) {
  const group=btn.closest('.a')||btn.parentElement,generation=teamPageGeneration;
  if(group.getAttribute('aria-busy')==='true')return;
  group.setAttribute('aria-busy','true');
  const r=await post('/api/work/item',{id,...b}).catch(()=>null);
  group.removeAttribute('aria-busy');
  if(generation!==teamPageGeneration)return;
  if(!r||r.error){
    toast(r?.error||L(['未收到确认，需重新核对','No confirmation. Check again.']));
    if(r?.error&&dlgFuChk.open&&group.isConnected){
      const data=await fuLoad(true);
      if(data&&generation===teamPageGeneration&&dlgFuChk.open&&group.isConnected)fuCheck(data.items.filter(fuChk));
    }
    return;
  }
  btn.closest('.kr')?.classList.add('done');
  btn.closest('.a')?.querySelectorAll('button').forEach(x => x.disabled = true);
  fuRefresh();
}
async function fuCheck(list) {
  if (!list) list = (await fuLoad(true))?.items.filter(fuChk) || [];
  put($('fuChkB'), list.length ? list.map(it => { const e = fuEv(it); return `<div class="kr"><div class="t" translate="no">${esc(it.title)}</div><div class="sub">${wkSt(it.status)} → ${wkSt(e.to_status)}</div><q translate="no"><span>${fuMd(e.msg_ts)}${W('：', ': ')}</span>${esc(e.quote || '')}</q>${fuNoNewTip(it, e)}<div class="a">${fuChkBtns(it, e)}</div></div>`; }).join('')
    : `<p class="sub">${L(['都核对过了', 'All checked'])}</p>`);
  $('fuChkT').textContent = L([`核对 ${list.length} 条`, `Check ${list.length}`]);
  if (!dlgFuChk.open) dlgFuChk.showModal();
}
// 登记（第 5 页）：一句话 + 来源，谁提的默认这个项目的客户；回车就记下
let fuRegPid = 0, fuRegSt = 'raised';
function fuReg(btn, pid, st) {
  fuRegPid = pid; fuRegSt = st || 'raised';
  const items = bdPg[pid]?.items || [];
  $('fuRegT').value = ''; $('fuRegWho').value = fuClient(items.filter(i => i.kind === 'need')); $('fuRegDue').value = '';
  const pn = bdPg[pid]?.project?.name || (fuData?.projects || []).find(p => p.id === pid)?.name;
  $('fuRegH').textContent = pn ? L([`添加需求到「${pn}」`, `Add a request to “${pn}”`]) : L(['添加需求', 'Add a request']);
  document.querySelectorAll('#fuRegVia button').forEach((b, j) => b.classList.toggle('on', !j));
  dlgFuReg.showModal();
  $('fuRegT').focus();
}
let fuRegBusy = false;   // 按钮与回车共用，发出去没回来前不重发
async function fuRegSave() {
  const title = $('fuRegT').value.trim();
  if (!title) return $('fuRegT').focus();
  if (fuRegBusy) return;
  fuRegBusy = true;
  const r = await post('/api/work/register', { project_id: fuRegPid, title, via: document.querySelector('#fuRegVia button.on')?.dataset.v || '电话', asker: $('fuRegWho').value.trim(), due: $('fuRegDue').value }).catch(e => ({ error: e.message }));
  fuRegBusy = false;
  if (r.error) return toast('✗ ' + r.error);
  dlgFuReg.close();
  if (fuRegSt !== 'raised' && r.id) return fuSet(r.id, { status: fuRegSt }, true);   // 从「在做 / 待验收」栏登记的，直接落在那一栏
  toast(L(['已加入「要做」', 'Added to To do']));
  fuRefresh();
}
// 汇报（第 7 页）：一整页写好的文字，程序从看板算、不经模型；同一件事只写一次
const RP_K = { week: ['本周', 'This week'], month: ['本月', 'This month'], last: ['上月', 'Last month'] };
const rpPer = {};
function rpRange(k) {
  const a = fuDay0(); let b = new Date();
  if (k === 'week') a.setDate(a.getDate() - (a.getDay() + 6) % 7);
  else { a.setDate(1); if (k === 'last') { b = new Date(a); a.setMonth(a.getMonth() - 1); } }
  return [a / 1000, b / 1000];
}
function rpData(pid) {
  const pg = bdPg[pid], k = rpPer[pid] ||= 'month', [a, b] = rpRange(k), c = bdCols(pg.items || []), inR = t => t >= a && t < b;
  const live = c.live.filter(i => inR(fuOn(i))), doing = c.doing.filter(i => i.status === 'doing' && i.due), neu = c.todo.filter(i => inR(i.created));
  const who = [...new Set([...live, ...doing, ...neu].map(i => i.asker).filter(x => x && !wkMe(x)))];
  const L1 = i => [`${fuCatT(fuCat(i))}${W('：', ': ')}${i.title}`, W(`${fuMd(fuOn(i))} 上线，${i.status === 'accepted' ? '客户已验收' : '等客户验收'}`, `live ${fuMd(fuOn(i))}, ${i.status === 'accepted' ? 'approved by the client' : 'awaiting client approval'}`)];
  const L2 = i => [i.title, W(`${inR(i.created) ? fuMd(i.created) + ' 接到，' : ''}计划 ${i.due.slice(5)} 上线`, `${inR(i.created) ? `received ${fuMd(i.created)}, ` : ''}planned for ${i.due.slice(5)}`)];
  const L3 = i => [i.title, i.asker && !wkMe(i.asker) ? W(`${fuMd(i.created)} ${i.asker} 提`, `${fuMd(i.created)}, from ${i.asker}`) : W(`${fuMd(i.created)} 接到`, `received ${fuMd(i.created)}`)];
  const left = [c.chk.length && W(`AI 已标记上线、尚未核对的 ${c.chk.length} 条`, `${c.chk.length} marked live by AI, not checked yet`), c.stale.length && W(`超过三周无进展的 ${c.stale.length} 条`, `${c.stale.length} with no progress for over three weeks`)].filter(Boolean);
  return { k, title: `${pg.project.name} · ${W(`${L(RP_K[k])}工作`, L(RP_K[k]))}`, sub: `${fuMd(a)}${W(' 至 ', ' – ')}${fuMd(b - 1)}${who.length ? ` · ${W('客户', 'Client')} ${who.join(W('、', ', '))}` : ''}`,
    nums: [[live.length, W('项上线', 'went live')], [doing.length, W('项在做，已排期', 'in progress, scheduled')], [neu.length, W('项新接需求', 'new requests')]],
    secs: [[W('已上线', 'Live'), live.map(L1)], [W('在做', 'In progress'), doing.map(L2)], [W('新接、尚未开始', 'New, not started'), neu.map(L3)]].filter(s => s[1].length), left };
}
function rpRender(el, pid) {
  const d = rpData(pid);
  const ctl = `<div class="seg-pill">${Object.keys(RP_K).map(k => `<button type="button" aria-pressed="${k === d.k}" onclick="rpPer[${pid}]='${k}';rpRender(bdEl(),${pid})">${L(RP_K[k])}</button>`).join('')}</div><button class="btn-ok" onclick="rpCopy(${pid})">${L(['复制', 'Copy'])}</button>`;
  el.dataset.sig = '';   // 回看板时整块重画
  put($('wkBdR'), ctl);
  put(el, `<div class="doc-shell rp-doc"><section class="kpi-4" style="grid-template-columns:repeat(${d.nums.length || 3},1fr)">${d.nums.map(([n, t], i) => `<div class="kpi-box"><div class="k-l">${String(t).replace(/^项\s*/, '')}</div><div class="k-v num" style="${i === 0 ? 'color:var(--brand)' : i === 1 ? 'color:var(--acorn)' : ''}">${n}</div></div>`).join('')}</section>`
    + `<div class="paper-box"><div class="paper-scroll"><div class="paper-in"><h2 translate="no">${esc(d.title)}</h2><div class="sub" style="margin-bottom:14px" translate="no">${esc(d.sub)}</div>`
    + (d.secs.length ? d.secs.map(([h, l]) => `<h3 style="margin:22px 0 8px;font-size:16.5px">${h}</h3>${l.map(([t, sx]) => `<p style="margin:0 0 8px" translate="no">• ${esc(t)} <span style="color:var(--ink-3);font-size:13px">${esc(sx)}</span></p>`).join('')}`).join('') : `<p class="sub">${L(['这段时间没有上线、在做或新接的需求', 'Nothing shipped, scheduled or new in this period'])}</p>`)
    + (d.left.length ? `<p class="sub" style="margin-top:18px">${W('未计入：', 'Not included: ')}${esc(d.left.join(W('；', '; ')))}${W('。', '.')}</p>` : '') + '</div></div></div></div>');
}
async function rpCopy(pid) {
  const d = rpData(pid);
  const t = [d.title, d.sub, d.nums.map(([n, s]) => n + ' ' + s).join(' · '), '', ...d.secs.flatMap(([h, l]) => [h, ...l.map(([a, b]) => W(`- ${a}（${b}）`, `- ${a} (${b})`)), '']), ...(d.left.length ? [`${W('未计入：', 'Not included: ')}${d.left.join(W('；', '; '))}${W('。', '.')}`] : [])].join('\n').trim();
  await navigator.clipboard.writeText(t);
  toast(L(['已复制', 'Copied']));
}
// 群右栏「跟进该群」（第 9 页）：开整理（近 30 天）→ 自动建项目（用群名）并挂上 → 读完先过一遍 AI 拿不准的
let fuLlmU = null;
async function fuFollow() {
  const u = wkU;
  if (!wk?.model_ready) { fuLlmU = u; return llmOpen(); }   // 没配模型：先带去配，配完接着走（piSave 里接）
  const c = (wxChatData || []).find(x => x.username === u), name = (c?.name || $('wxHdTitle').textContent || '').trim();
  let r = await post('/api/work/convo', { platform: WK_P, chat_id: u, relation: 'participate', days: 30, name });
  if (r.error) return toast('✗ ' + r.error);
  if (!(wk?.projects || []).length) {
    r = await post('/api/work/projects', { name: [...name].slice(0, 40).join('') || L(['新项目', 'New project']) });
    if (r.error) return toast('✗ ' + r.error);
    const a = await post('/api/work/projects', { id: r.id, add_convo: { platform: WK_P, chat_id: u } });
    if (a.error) return toast('✗ ' + a.error);
  }
  await postT('/api/work/convo/update', { platform: WK_P, chat_id: u });
  wkPjs = null; fuLoad(true); wkLoad(u); poll();
}
