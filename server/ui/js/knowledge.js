// ── 知识页重做：一页、没有页签 ──
// 顶上一个输入框：贴问题出做法、贴需求出评估（同一次模型调用里判断）；左「我会的」能力 + 实际情况，右「我在跟的」主题。
// 主题页、事物、群分享、问答原来的视图留着，从这里点进去（左上「‹ 知识」回来）
const kn = { v: 'home', d: null, t: 0, ans: null, q: '', sub: null };
async function knLoad() {
  const sample = smp, generation = teamPageGeneration;
  clearTimeout(kn.t);
  const d = await req('/api/know').catch(() => null);
  if (!d || view !== 'kb' || smp !== sample || generation !== teamPageGeneration) return;
  const was = kn.d?.assessing;
  kn.d = d;
  if (kn.v === 'home') knHome();
  // 评估做好了（Bot 那边跑完）：打开最新那份评估
  if (was && !d.assessing) {
    const r = await req('/api/know/records').catch(() => []);
    if (view !== 'kb' || smp !== sample || generation !== teamPageGeneration) return;
    const a = r.find(x => x.kind === 'assess' || x.assess_id);
    if (a) { toast(L(['评估已完成', 'Assessment ready'])); knAssess(a.assess_id || a.id); }
  }
  if (d.assessing && !d.assessing.error) kn.t = setTimeout(knLoad, 5000);
}
function knView(v) {
  kn.v=v;kbView=v;
  if(view==='kb')ndsTrailSync();
  $('page-kb').dataset.section=v;
  $('page-kb').toggleAttribute('data-assess',v==='assess'||v==='home'&&kn.tab==='as');
  ['knView', 'kbTopicsView', 'kbThingsView', 'kbSharesView', 'kbQaView'].forEach(id => $(id).hidden = true);
  const map = { topics: 'kbTopicsView', things: 'kbThingsView', shares: 'kbSharesView', qa: 'kbQaView' };
  $(map[v] || 'knView').hidden = false;
  put($('kbBack'), v === 'home' || !smp ? '' : `<button class="pf-back back-btn" onclick="knView('home');knLoad()">‹ ${L(['返回', 'Back'])}</button>`);
  const assess = v === 'assess' || v === 'home' && kn.tab === 'as';
  $('kbH').textContent = L(assess ? ['需求评估', 'Request assessment'] : ({ topics: ['经验核对', 'Review experience'], things: ['事物', 'Things'], shares: ['群分享', 'Group shares'], qa: ['群问答', 'Group Q&A'], records: ['评估和案例', 'Assessments & cases'], case: ['案例', 'Case'], answer: ['查到的做法', 'What works'] })[v] || ['项目经验', 'Project experience']);
  $('kbH').hidden = !smp && v === 'topics';
  put($('kbSeg'), !smp ? v === 'topics' ? pcTabs('kb') : '' : '<div class="seg-pill">' + [['topics', L(['主题', 'Topics'])], ['things', L(['事物', 'Things'])], ['home', L(['项目经验', 'Project experience'])], ['assess', L(['需求评估', 'Assess'])]].map(([k, t]) => `<button class="${(v === 'home' ? k === (kn.tab === 'as' ? 'assess' : 'home') : k === v) ? 'act' : ''}" onclick="${k === 'assess' ? "kn.tab='as';kn.recs=null;knView('home');knLoad()" : k === 'home' ? "kn.tab='ab';knView('home');knLoad()" : `kbViewSet('${k}')`}">${t}</button>`).join('') + '</div>');
  if (v === 'home' && kn.d) knHome();
  if(!smp&&v==='topics'&&kbPg?.topic?.id===kbSel)renderKbTopic();
}
// 旧库里记的是「应用关闭，编译中断」（§16 词表不用「编译」）
const knErr = e => e === '应用关闭，编译中断' ? L(['应用已关闭', 'the app was closed']) : e;
const knSit = a => `<span class="f-st ${a.tone === 'warn' ? 'warn' : a.tone === 'ok' ? 'ok' : ''}" style="font-weight:500">${esc(a.situation)}</span>`;
function knHome() {
  const d = kn.d, as = d.assessing, u = d.update || {};
  const abs = d.abilities || [], ts = d.topics || [];
  const upd = u.running ? L(['正在更新：新内容正在归入', 'Updating: new content is being filed']) : u.stale ? `<span class="warn-t">${L(['上次更新未完成', 'The last update didn’t finish'])}${u.error ? W('（', ' (') + esc(knErr(u.error)) + W('）', ')') : ''}${L(['，现有内容可正常查看', '; existing content is still available'])}</span> <a class="f-go" onclick="knUpdate()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重新更新 ›', 'Update again ›'])}</a>`
    : !ts.length && !u.last_ok ? '' : (u.last_ok ? L([`更新于 ${fmtAgo(u.last_ok)}`, `Updated ${fmtAgo(u.last_ok)}`]) : L(['尚未更新', 'Not updated yet'])) + ` <a class="f-go" onclick="knUpdate()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['更新 ›', 'Update ›'])}</a>`;
  const box = as ? `<div class="kn-busy${as.error ? ' err' : ''}"><span class="kn-sp"></span><div><b>${as.error ? L(['评估失败', 'The assessment failed']) : L(['疑似新的客户需求，正在与已完成案例对比', 'Possible new client request — comparing with your finished cases'])}</b>`
      + `<small>${as.error ? esc(as.error) : L(['约 1–2 分钟，完成后通知，结果同时显示在 Bot 对话中', 'About 1–2 min; you’ll be notified, and the result also appears in the Bot chat'])}</small></div><a class="f-go" onclick="knAsk(${jsq(as.text || '')},'question')" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['按提问处理，直接回答 ›', 'Treat as a question and answer ›'])}</a></div>`
    : `<form class="kn-ask" onsubmit="event.preventDefault();knAsk(this.q.value)"><textarea name="q" rows="8" placeholder="${L(['提问或粘贴客户需求，在知识中查找答案', 'Ask a question or paste a client request'])}" onkeydown="if(event.key==='Enter'&&!event.shiftKey){event.preventDefault();this.form.requestSubmit()}">${esc(kn.q)}</textarea><div style="display:flex;justify-content:space-between;align-items:center;gap:10px"><span></span><button class="btn-ok pri">${L(['提问', 'Ask'])}</button></div></form>`;
  const foot = `<span>${upd}</span><span>${L([`评估 ${d.assess_open} 份未转项目 · 案例 ${d.cases} 篇`, `${d.assess_open} open assessments · ${d.cases} cases`])} <a class="f-go" onclick="knRecords()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['看评估和案例 ›', 'Assessments & cases ›'])}</a></span>`;
  if (kn.tab !== 'as') {
    // 项目经验：一项能力一张卡（名称 · 验证状态 · 成熟度 · 几条事项）
    put($('knView'), `<div class="pane-box full"><div class="l2-panel-hd"><b>${L([`${abs.length} 项`, `${abs.length} items`])}</b><div style="display:flex;gap:8px;align-items:center">${d.dups?.length ? `<button class="ghost-pill warn" onclick="knDups()">${L([`合并重复能力 (${d.dups.length})`, `Merge duplicates (${d.dups.length})`])}</button>` : ''}<button class="bt" onclick="botFill(L(['我做过：', 'I have done: ']))">${L(['＋ 补充经验', '+ Add experience'])}</button></div></div>`
      + `<div class="pane-scroll nds-knowledge">${abs.length ? abs.map(a => `<div class="kn-ab" role="button" tabindex="0" onclick="knAbility(${a.id})" onkeydown="keyAct(event,this)"><b translate="no">${esc(a.name)}</b>${knSit(a)}<small>${a.maturity ? L(TG_MAT[a.maturity]) : L(['提及', 'Mentioned'])}</small><small class="num">${a.items ? L([`${a.items} 条事项`, `${a.items} items`]) : ''}</small></div>`).join('')
        : `<div class="kn-empty" style="margin:auto;text-align:center"><p>${L(['跟进客户群并完成事项后，将自动记录于此', 'Items you finish in followed client chats are added here'])}</p>${smp ? '' : `<button class="ghost-pill" onclick="gpStart('p3')">${L(['评估转项目示例', 'Try the assessment demo'])}</button>`}</div>`}</div>`
      + `<div class="pane-foot">${foot}</div></div>`);
    return;
  }
  // 需求评估：左边贴需求 / 提问，右边是评估和案例的记录
  if (!kn.recs && !kn.recsBusy) {
    const request = kn.recsBusy = {}, generation = teamPageGeneration;
    kn.recordError='';
    req('/api/know/records').catch(e=>{if(kn.recsBusy===request)kn.recordError=e.message;return [];}).then(rows => {
      if (kn.recsBusy !== request) return;
      kn.recsBusy = null;
      if (generation !== teamPageGeneration) return;
      kn.recs = rows;
      if (view === 'kb' && kn.v === 'home' && kn.tab === 'as') {
        const show=kn.preferLast;kn.preferLast=false;
        const recent=rows.find(x=>x.kind==='assess'||x.assess_id);
        if(show&&!smp&&recent&&!kn.q&&!kn.d?.assessing)return knAssess(recent.assess_id||recent.id);
        knHome();
      }
    });
  }
  if(!smp)return knReviewStart(as,box,upd);
  const recs = kn.recs || [];
  put($('knView'), `<section class="pane-split kn-as${as ? ' dim' : ''}"><div class="pane-box"><div class="l2-panel-hd"><b>${L(['粘贴客户需求', 'Paste a client request'])}</b><span style="font-size:12px;color:var(--ink-3)">${L(['提问也可以', 'Questions work too'])}</span></div><div class="pane-scroll" style="gap:12px">${box}</div><div class="pane-foot"><span>${upd}</span></div></div>`
    + `<div class="pane-box"><div class="l2-panel-hd"><b>${L([`评估和案例 (${recs.length})`, `Assessments & cases (${recs.length})`])}</b><a class="f-go" onclick="knRecords()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['看评估和案例 ›', 'Open the table ›'])}</a></div><div class="pane-scroll" style="gap:10px">${recs.length ? recs.map(x => `<div class="wk-item-row" role="button" tabindex="0" onclick="${x.kind === 'case' ? `knCase(${x.id})` : `knAssess(${x.id})`}" onkeydown="keyAct(event,this)"><div style="min-width:0;flex:1"><div style="display:flex;align-items:center;gap:8px"><span class="lvl-badge">${x.kind === 'case' ? L(['案例', 'Case']) : L(['评估', 'Assessment'])}</span><b style="font-size:14px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" translate="no">${esc(x.kind === 'case' ? x.title : knAsTitle(x.title))}</b></div><div style="font-size:12px;color:var(--ink-3);margin-top:4px">${x.est ? L([`估 ${knDays(x.est[0], x.est[1])}`, `est. ${knDays(x.est[0], x.est[1])}`]) + ' · ' : ''}${kbDate(x.created)}</div></div><span class="mono" style="font-size:12px;font-weight:700;color:var(--brand);flex-shrink:0">›</span></div>`).join('')
      : `<div style="margin:auto;color:var(--ink-3)">${kn.recs ? L(['暂无评估和案例', 'No assessments or cases yet']) : L(['读取中…', 'Loading…'])}</div>`}</div><div class="pane-foot"><span>${L([`评估 ${d.assess_open} 份未转项目`, `${d.assess_open} open`])}</span><span>${L([`案例 ${d.cases} 篇`, `${d.cases} cases`])}</span></div></div></section>`);
  if (!as && $('knView').querySelector('textarea')) $('knView').querySelector('textarea').value = kn.q;
}
async function knAsk(text, force) {
  text = (text || '').trim();
  if (!text) return;
  kn.q = text;
  const r = await post('/api/know/ask', { text, force }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  if (r.type === 'need') { kn.q = ''; return knLoad(); }
  kn.ans = { q: text, ...r };
  knAnswer();
}
// 贴进问题 → 做法：先定位主题，只用在用的方案，按该做的顺序；每步标出处；有分歧摆出来；你自己的能力从「我会的」取
function knAnswer() {
  const a = kn.ans;
  knView('answer');
  const ref = c => `<a class="kn-ref" onclick="rdClaim(${c.id})" role="button" tabindex="0" onkeydown="keyAct(event,this)">#${c.id} · ${L([`${c.quotes} 句原话`, `${c.quotes} quotes`])}</a>`;
  put($('knView'), `<form class="kn-ask" onsubmit="event.preventDefault();knAsk(this.q.value)"><span class="kn-ic" aria-hidden="true">✎</span><textarea name="q" rows="1" aria-label="${L(['提问', 'Ask'])}">${esc(a.q)}</textarea><button class="mini pri">${L(['提问', 'Ask'])}</button></form>`
    + `<div class="kn-ans card">` + (a.steps?.length ? `<p class="sub">${L([`在「${esc(a.topic?.name || '')}」里找到 ${a.steps.length} 条在用的方案，按你该做的顺序排：`, `Found ${a.steps.length} solutions in “${esc(a.topic?.name || '')}”, in the order to do them:`])}</p>`
      + `<ol class="kn-steps">${a.steps.map(s => `<li><span translate="no">${esc(s.text)}</span>${s.claims.map(ref).join('')}</li>`).join('')}</ol>`
      : `<p>${esc(a.note || L(['已收录的经验中未提及', 'Nothing in what you collected covers this']))}</p>`)
    + (a.disagree?.length ? `<div class="kn-dis"><b>${L(['有分歧，你确认过的放前面', 'Disagreements — what you confirmed comes first'])}</b>${a.disagree.map(x => `<div translate="no">${esc(x.text)} ${x.claims.map(c => `${c.adopt ? `<span class="f-st ok">${L(['你确认过', 'Confirmed'])}</span>` : ''}${ref(c)}`).join(' ')}</div>`).join('')}</div>` : '')
    + `<div class="kn-dis"><b>${L(['相关项目经验', 'Related project experience'])}</b><div>${a.abilities?.length ? a.abilities.map(x => `<a class="f-go" onclick="knAbility(${x.id})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(x.name)}</a>`).join(W('、', ', ')) : L(['没有相关的项目经验', 'No related project experience'])}</div></div>`
    + `<div class="kn-acts"><button class="mini" onclick="knWrite()">${L(['据此撰写成品', 'Write a piece from it'])}</button><button class="mini" onclick="$('knView').querySelector('textarea').focus()">${L(['继续提问', 'Ask more'])}</button><span class="grow"></span><span class="sub">${L(['有用吗？', 'Useful?'])}</span><a class="f-go" onclick="knRate(1,this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['有用', 'Yes'])}</a><a class="f-go" onclick="knRate(0,this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['没用', 'No'])}</a></div></div>`);
}
function knRate(ok, el) { fetch('/api/usage', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ page: ok ? 'know-useful' : 'know-useless' }) }).catch(() => {}); const box = el.parentNode; box.querySelectorAll('a,.sub').forEach(x => x.remove()); box.insertAdjacentHTML('beforeend', `<span class="sub">${L(['已记录', 'Noted'])}</span>`); }
// 拿它写一篇：做法存成一篇成品草稿
async function knWrite() {
  const a = kn.ans, body = `${a.q}\n\n${(a.steps || []).map((s, i) => `${i + 1}. ${s.text}`).join('\n')}`;
  const r = await post('/api/pieces', { kind: 'article', title: a.q.slice(0, 40), body }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  pcGo(r.id);
}
// ── 评估 ──
const KN_V = { ready: ['现成', 'Ready'], adapt: ['改造', 'Adapt'], new: ['新做', 'New'], blocked: ['有前提', 'Blocked'] };
const knDays = (a, b) => a == null ? L(['待估', 'TBD']) : a === b ? `${a}` : `${a}～${b}`;
const knDrafts=new Map();
let knReviewSeq=0;
function knStartReview(last=false){
  knReviewSeq++;
  kn.preferLast=last;kn.tab='as';kn.recs=null;kn.recsBusy=null;kn.recordError='';
  knView('home');knLoad();
}
function knReviewStart(as,box,upd){
  const prev=$('knRequest');
  const selection=prev&&prev===document.activeElement?[prev.selectionStart,prev.selectionEnd]:null;
  const rows=kn.recs||[];
  const history=rows.map(x=>`<button type="button" class="review-link" onclick="${x.kind==='case'?'knCase':'knAssess'}(${x.id})"><b translate="no">${esc(knAsTitle(x.title))}</b>
    <small>${x.kind==='case'?W('案例','Case'):W('需求评估','Assessment')} · ${esc(fmtAgo(x.created))}</small></button>`).join('');
  const entry=as?box:`<form id="knEntry" onsubmit="event.preventDefault();knReviewAsk('need')">
    <label class="review-field">${W('客户需求','Client request')}
      <textarea id="knRequest" rows="7" placeholder="${W('粘贴需求，写清交付范围和限制…','Describe deliverables, scope and constraints…')}" oninput="kn.q=this.value;kn.preferLast=false">${esc(kn.q||'')}</textarea></label>
        <div class="brief-line"><button type="button" class="ghost-pill" onclick="knReviewAsk('question')">${W('只提问','Ask a question')}</button>
    <button type="submit" class="btn-ok">${W('开始评估','Assess')} ${ndsIcon('arrow')}</button></div></form>`;
  put($('knView'),`<section class="brief-pair review-work" id="knReview">
    <div class="brief-paper"><div class="brief-line"><h2>${W('新建评估','New assessment')}</h2><button type="button" class="nds-link" onclick="ndsInsightGo('home')">${W('项目经验','Project experience')}</button></div>
    ${entry}${upd?`<div class="brief-block"><small>${upd}</small></div>`:''}</div>
    <aside><div class="brief-side"><div class="brief-line"><h3>${W('评估和案例','Assessments & cases')}</h3>
      <span class="review-tag">${rows.length}</span></div>
      ${kn.recordError?`<p class="brief-problem">${esc(kn.recordError)}</p><button class="nds-link" onclick="knStartReview()">${W('重试','Retry')}</button>`:history||`<p>${kn.recsBusy?W('正在读取…','Loading…'):W('完成评估后可在此继续核对','Completed assessments will appear here for review')}</p>`}</div>
      ${rows.length?`<footer><button type="button" class="ghost-pill" onclick="knRecords()">${W('查看全部记录','View all records')}</button></footer>`:''}
    </aside></section>`);
  if(selection&&$('knRequest')){$('knRequest').focus({preventScroll:true});$('knRequest').setSelectionRange(...selection);}
}
async function knReviewAsk(mode){
  const input=$('knRequest'),form=$('knEntry');
  if(!input||input.disabled)return;
  if(!input.value.trim())return input.focus();
  input.disabled=true;form.querySelectorAll('button').forEach(b=>b.disabled=true);
  try{await knAsk(input.value,mode);}
  finally{if(form.isConnected){input.disabled=false;form.querySelectorAll('button').forEach(b=>b.disabled=false);}}
}
function knReviewCurrent(r){
  return !!r&&kn.sub===r&&r.gen===teamPageGeneration&&view==='kb'&&kn.v==='assess'&&!smp;
}
function knPublicText(r){
  return [W('交付范围','Scope'),r.draft.scope.trim(),'',W('待确认事项','Open questions'),r.draft.text.trim()].join('\n').trim();
}
function knSyncReview(){
  const r=kn.sub;if(!knReviewCurrent(r)||!$('knPending'))return;
  const d=r.draft;
  d.text=$('knPending').value;d.scope=$('knScope').value;
  if($('knExternal'))$('knExternal').disabled=!d.scope.trim();
}
function knProjectReview(){
  const r=kn.sub;
  if(!knReviewCurrent(r))return;
  r.a.questions=r.draft.text.split(/\r?\n/).map(q=>q.trim()).filter(Boolean);
  knConvert();
}
async function knPublicCopy(){
  const r=kn.sub;
  if(!knReviewCurrent(r)||!r.public)return;
  try{await navigator.clipboard.writeText(knPublicText(r));toast(W('已复制预览内容','Preview copied'));}
  catch{toast(W('复制失败，可选中文字手动复制','Select the text and copy it manually'));}
}
function knReviewFrame(main,side,footer){
  put($('knView'),`<section class="review-work brief-pair" id="knReview"><div class="brief-paper">${main}</div><aside><div class="brief-side">${side}</div><footer>${footer}</footer></aside></section>`);
}
function knRenderReview(external=false){
  const r=kn.sub;
  if(!knReviewCurrent(r))return;
  const {a,piece:p,draft:d}=r;
  const heading=knAsTitle(p.title);
  r.public=external;
  const tag=label=>`<span class="review-tag">${label}</span>`;
  if(external){
    const body=`<div class="brief-line">${tag(W('对外预览','External preview'))}<button type="button" class="ghost-pill" onclick="knRenderReview()">${ndsIcon('back')} ${W('回到内部稿','Internal draft')}</button></div>
      <div id="knPublic"><h2>${W('交付范围','Scope')}</h2><p translate="no">${esc(d.scope.trim())}</p>
      <article class="review-card"><h3>${W('尚待确认','Still to confirm')}</h3><p translate="no">${esc(d.text.trim()||'—')}</p></article></div>`;
    const side=`<h3>${W('可见内容','Visible content')}</h3>
      <span class="nds-state archive">${W('尚未发送','Not sent')}</span>
      <button type="button" class="nds-link" onclick="knPublicCopy()">${ndsIcon('copy')}${W('复制预览内容','Copy preview')}</button>`;
    knReviewFrame(body,side,`<button type="button" class="ghost-pill" onclick="knRenderReview()">${W('结束预览','End preview')}</button>`);
    return;
  }
  const points=a.points||[], refs=new Map();
  for(const ref of (p.refs||[]).filter(ref=>ref.ref)){const k=ref.label||ref.ref;refs.set(k,[...(refs.get(k)||[]),ref]);}
  const item=(name,x,from)=>`<article class="review-original"><div class="brief-line"><b translate="no">${esc(name)}</b>${x?`<span class="review-est">${tag(L(KN_V[x.verdict]||KN_V.new))}<b class="num">${esc(knDays(x.lo,x.hi))}${x.lo==null?'':W(' 人天',' days')}</b></span>`:''}</div>
    ${x?.basis?`<p translate="no">${esc(x.basis)}</p>`:''}${from.map(ref=>ref.quote?`<blockquote translate="no">${wxEmo(esc(ref.quote))}</blockquote>`:'').join('')}
    ${from.length?`<div class="review-refs">${from.map((ref,i)=>`<button type="button" class="nds-link" onclick="pcRef(${jsq(ref.ref)})">${W('原话','Original')}${from.length>1?' '+(i+1):''} ↗</button>`).join('')}</div>`:''}</article>`;
  const list=points.map(x=>{const from=refs.get(x.point)||[];refs.delete(x.point);return item(x.point,x,from);}).join('')+[...refs].map(([k,from])=>item(k,null,from)).join('');
  const tips=(r.tips||[]).map(t=>`<button type="button" class="review-link" onclick="rdClaim(${t.id})"><b translate="no">${esc(t.title)} ↗</b>
    <small>${esc(t.topic)}</small></button>`).join('');
  const main=`<div class="brief-line"><div>${tag(W('内部草稿','Internal draft'))} <button type="button" class="nds-link" onclick="knStartReview()">${W('评估和案例','Assessments & cases')}</button></div>
      <button type="button" id="knExternal" class="ghost-pill" onclick="knRenderReview(true)">${ndsIcon('book')}${W('对外预览','External preview')}</button></div>
    <h2 translate="no">${esc(heading)}</h2><p translate="no">${esc(a.conclusion)}</p>
    <section class="brief-block"><h3>${W('功能点与依据','Features & evidence')}</h3>
    ${list||`<p>${W('没有可拆分的功能点','No individual features extracted')}</p>`}${tips}
      <div class="brief-line"><button type="button" class="nds-link" onclick="pcGo(${p.id})">${W('查看原稿','Open original')} ↗</button><button type="button" class="nds-link" onclick="ndsInsightGo('topics')">${W('经验核对','Review experience')} ↗</button><button type="button" class="nds-link" onclick="ndsInsightGo('things')">${W('事物与别名','Things & aliases')} ↗</button></div></section>
    <div class="brief-line brief-block"><button type="button" class="ghost-pill" onclick="knCopyAssess()">${W('复制内部评估','Copy internal assessment')}</button>
    <button type="button" class="nds-link" onclick="pcEdit(${p.id})">${W('编辑成品','Edit piece')} ↗</button></div>`;
  const side=`<h3>${W('内部评估','Internal assessment')}</h3>
    <div class="brief-next"><small>${W('预估工作量','Estimated effort')}</small><h2>${esc(knDays(a.lo,a.hi))} ${a.lo==null?'':W('人天','person-days')}</h2></div>
    <b>${W('风险','Risks')}</b>${a.risks?.length?`<ul class="review-risks" translate="no">${a.risks.map(x=>`<li>${esc(x)}</li>`).join('')}</ul>`:`<p>${W('未记录风险','No risks recorded')}</p>`}
    <label class="review-field">${W('待问问题','Questions to confirm')}<textarea id="knPending" oninput="knSyncReview()" maxlength="10000" placeholder="${W('每行一个问题','One question per line')}">${esc(d.text)}</textarea></label>
    <p id="knScopeTip">${W('草稿仅在当前窗口保留','Draft kept in this window')}</p>
    <details><summary>${W('编辑预览里的交付范围','Edit scope for preview')}</summary>
    <label class="review-field">${W('交付范围','Scope')}<textarea id="knScope" oninput="knSyncReview()">${esc(d.scope)}</textarea></label></details>`;
  const footer=p.project_id?`<button type="button" class="btn-ok" onclick="wkGo(${p.project_id})">${W('打开项目','Open project')} ${ndsIcon('arrow')}</button>`:
    `<button type="button" id="knTurn" class="btn-ok" onclick="knProjectReview()">${W('转为项目','Create project')} ${ndsIcon('arrow')}</button>`;
  knReviewFrame(main,side,footer);knSyncReview();
}
async function knAssess(id) {
  const seq=++knReviewSeq,gen=teamPageGeneration,entry=kn.v,sample=smp;
  const r = await req('/api/know/assess?id=' + id).catch(e => ({ error: e.message }));
  if(seq!==knReviewSeq||gen!==teamPageGeneration||sample!==smp||view!=='kb'||kn.v!==entry)return;
  if (r.error) return toast('✗ ' + r.error);
  kn.sub = r;
  knView('assess');
  if(!smp){
    r.gen=gen;
    const p=r.piece,key=JSON.stringify([gen,p.id,p.revision]);
    const draft=knDrafts.get(key)||{text:(r.a.questions||[]).join('\n'),scope:(r.a.points||[]).filter(x=>x.verdict!=='blocked').map(x=>x.point).join('\n')||knAsTitle(p.title)};
    knDrafts.set(key,draft);r.draft=draft;
    return knRenderReview();
  }
  const a = r.a, p = r.piece, more = (l, n, k) => l.length > n ? `<a class="f-go" onclick="this.parentNode.querySelectorAll('li[hidden]').forEach(x=>x.hidden=false);this.remove()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L([`还有 ${l.length - n} ${k} ›`, `${l.length - n} more ›`])}</a>` : '';
  const card = (t, l, n, k) => `<section class="kn-c"><div class="me-ch"><h3>${t}</h3><span class="mono sub">${l.length}</span></div><ul class="kn-ul">${l.map((x, i) => `<li${i >= n ? ' hidden' : ''} translate="no">${esc(x)}</li>`).join('')}</ul>${more(l, n, k)}</section>`;
  put($('knView'), `<div class="kb-hd kn-as-hd"><h2 translate="no">${esc(knAsTitle(p.title))}</h2><button class="mini" onclick="knCopyAssess()">${L(['复制', 'Copy'])}</button>`
    + (p.project_id ? `<button class="mini" onclick="wkGo(${p.project_id})">${L(['打开项目 ›', 'Open project ›'])}</button>` : `<button class="mini pri" onclick="knConvert()">${L(['转成项目', 'Turn into a project'])}</button>`)
    + wkMore(`<button class="ghost" onclick="pcEdit(${p.id})">${L(['在成品里编辑 / 发给伙伴', 'Edit in Pieces / send to partner'])}</button>${kn.menu || ''}`) + `</div><p class="sub kn-as-src">${L(['按「需求」评估的', 'Assessed as a request'])} · ${fmtAgo(p.created)}</p>`
    + `<div class="kn-big"><b>${knDays(a.lo, a.hi)}</b><span>${L(['人天', 'person-days'])}</span><small>${(t => t.length ? L([`已估 ${a.points.length - t.length} 项；另 ${t.length} 项待估：${esc(t.map(x => x.point.replace(/[（(].*$/, '')).join('、'))}`, `${a.points.length - t.length} estimated; ${t.length} not estimated`]) : L([`${a.points.length} 项均已估`, `All ${a.points.length} estimated`]))(a.points.filter(x => x.lo == null))}</small></div><p translate="no">${esc(a.conclusion)}</p>`
    + `<table class="pj-tb kn-tb"><colgroup><col style="width:34%"><col style="width:12%"><col><col style="width:12%"></colgroup><thead><tr><th>${L(['功能点', 'Item'])}</th><th>${L(['结论', 'Verdict'])}</th><th>${L(['依据', 'Basis'])}</th><th>${L(['人天', 'Days'])}</th></tr></thead><tbody>`
    + a.points.map(x => `<tr class="${x.verdict === 'blocked' ? 'kn-pre' : ''}"><td translate="no">${esc(x.point)}</td><td>${L(KN_V[x.verdict] || KN_V.new)}</td><td><small style="white-space:normal" translate="no">${esc(x.basis)}</small></td><td class="mono">${knDays(x.lo, x.hi)}</td></tr>`).join('') + `</tbody></table>`
    + `<div class="kn-3">${card(L(['要问客户的', 'Ask the client']), a.questions, 3, zu('个'))}${card(L(['风险', 'Risks']), a.risks, 3, zu('条'))}`
    + (r.tips.length ? `<section class="kn-c"><div class="me-ch"><h3>${L(['接单时参考', 'When taking the job'])}</h3><span>${L(['你收的经验', 'From what you collected'])} · ${esc(r.tips[0].topic)}</span></div><ul class="kn-ul">${r.tips.map(t => `<li><a onclick="rdClaim(${t.id})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(t.title)}</a></li>`).join('')}</ul></section>` : '') + `</div>`);
}
function knCopyAssess() {
  const a = kn.sub.draft?{...kn.sub.a,questions:kn.sub.draft.text.split(/\r?\n/).filter(Boolean)}:kn.sub.a, t = [kn.sub.piece.title, a.total, a.conclusion, '', ...a.points.map(x => `${x.point}｜${L(KN_V[x.verdict] || KN_V.new)}｜${knDays(x.lo, x.hi)}`), '', L(['要问客户的：', 'Questions:']), ...a.questions.map(q => '- ' + q)].join('\n');
  navigator.clipboard.writeText(t).then(() => toast(L(['已复制', 'Copied'])));
}
// 转成项目：勾功能点（有前提的默认不勾），实时合计人天。一行一项：勾选 + 完整标题，下一行类型与人天；
// 有前提的点「有前提 ›」那一行展开依据（不再单写「查看前提」）；要问客户的问题合成一条待办，清单折叠在最后
let knCheckSeq=0,knCvBusy=false;
const knNameKey=s=>String(s||'').normalize('NFKC').trim().toLowerCase();
async function knCheckProjects(){
  const seq=++knCheckSeq,gen=teamPageGeneration;
  const root=$('knExisting');
  if(!root||smp)return;
  root.dataset.state='pending';
  root.textContent=L(['正在核对已有项目…','Checking projects…']);
  const data=await req('/api/projects').catch(()=>null);
  if(gen!==teamPageGeneration||seq!==knCheckSeq||!dlgKnCv.open||root!==$('knExisting'))return;
  if(!Array.isArray(data?.projects)){
    root.dataset.state='failed';root.innerHTML=`<button class="mini" onclick="knCheckProjects()">${L(['未读到已有项目，重试','Could not load projects. Retry'])}</button>`;
    return;
  }
  root.dataset.state='ready';
  const projects=data.projects.filter(x=>x.id>0);
  root.innerHTML=projects.length?`<details id="knReuse"><summary>${L(['已有项目？把评估归入项目','Use this assessment in an existing project'])}</summary>
   <p class="sub">${L(['只关联这份评估，不新建项目、事项或案例。归入后不能再次转换该评估。','Links just this assessment, without creating a project, tasks or a case. Conversion will no longer be available.'])}</p>
   <nt-select id="knTarget" aria-label="${L(['已有项目','Existing project'])}"><option value="">${L(['选择','Choose a project'])}</option>${projects.map(x=>`<option value="${+x.id}">${esc(x.name)} · #${+x.id}</option>`).join('')}</nt-select>
   <button id="knLink" class="mini" onclick="knAttach(this)">${L(['确认归入','Confirm link'])}</button></details><div id="knDupHint" role="status"></div>`:'';
  if(!projects.length)return;
  const match=()=>{
    const same=projects.filter(x=>knNameKey(x.name)===knNameKey($('knCvName').value));
    $('knDupHint').textContent=same.length?L(['发现同名项目，需核对后选择归入或另建','A matching name exists. Review before linking or creating.']):'';
    $('knTarget').value=same.length===1?String(same[0].id):'';
    if(same.length)$('knReuse').open=true;
  };
  $('knCvName').oninput=match;match();
}
async function knAttach(btn){
  const target=+$('knTarget').value,id=kn.sub.piece.id,gen=teamPageGeneration;
  if(!target||knCvBusy||smp||kn.sub.piece.project_id)return;
  const targetPicker=$('knTarget'),nameInput=$('knCvName'),seq=knCheckSeq;
  knCvBusy=true;btn.disabled=targetPicker.disabled=nameInput.disabled=true;
  const live=()=>seq===knCheckSeq&&gen===teamPageGeneration&&btn.isConnected&&dlgKnCv.open&&kn.sub?.piece?.id===id;
  try{
    const fresh=await req('/api/know/assess?id='+id);
    if(!live())return;
    if(!fresh?.piece||fresh.piece.project_id||fresh.piece.revision!==kn.sub.piece.revision)return toast(L(['评估已更改，需重新打开','Assessment changed. Reopen it.']));
    const r=await postJ('/api/pieces',{id,project_id:target});
    if(!live())return;
    if(r?.error||+r?.project_id!==target)return toast(r?.error||L(['归属未确认，需重新核对','Link not confirmed. Check again.']));
    dlgKnCv.close();wkGo(target);
  }catch{if(live())toast(L(['归入未确认，保留当前选择','Link not confirmed. Selection kept.']));}
  finally{knCvBusy=false;btn.disabled=targetPicker.disabled=nameInput.disabled=false;}
}
function knConvert() {
  const a = kn.sub.a, name = kn.sub.piece.title.replace(/^需求评估：/, ''), nq = a.questions.length;
  put($('knCvB'), `<label class="kn-f"><span>${L(['项目名', 'Project name'])}</span><input id="knCvName" value="${esc(name)}" maxlength="40"></label><div id="knExisting"></div>`
    + `<div class="cv-h">${L(['交付范围', 'Scope'])}<small>${L([`${a.points.length} 个功能点`, `${a.points.length} items`])}</small></div>`
    + a.points.map((x, i) => { const bl = x.verdict === 'blocked', m = `<span${bl ? ' class="warn"' : ''}>${L(KN_V[x.verdict] || KN_V.new)}${bl ? ' ›' : ''}</span><span class="num">${knDays(x.lo, x.hi)}${x.lo == null ? '' : L([' 人天', 'd'])}</span>`;
      return `<div class="cv-pt"><input type="checkbox" class="knPt" id="knPt${i}" value="${i}" data-lo="${x.lo ?? ''}" data-hi="${x.hi ?? ''}" data-bl="${bl ? 1 : ''}"${bl ? '' : ' checked'} onchange="knCvSum()"><div><label for="knPt${i}" translate="no">${esc(x.point)}</label>`
        + (bl && x.basis ? `<details><summary class="cv-m">${m}</summary><p translate="no">${esc(x.basis)}</p></details>` : `<div class="cv-m">${m}</div>`) + '</div></div>'; }).join('')
    + (nq ? `<details class="cv-q"><summary>${L([`另建一条待办：向客户确认 ${nq} 个问题`, `Also a to-do for you: confirm ${nq} questions with the client`])}</summary><ol>${a.questions.map(q => `<li translate="no">${esc(q)}</li>`).join('')}</ol></details>` : ''));
  knCvSum();
  dlgKnCv.showModal();knCheckProjects();
  $('knCvName').focus();   // 「取消」挪到标题行后排在最前，不改焦点会落在它上面，回车就关了
}
// 底栏一行：已选几项 · 已估人天 · 待估几项 · 有前提几项 · 另建 1 条待办（待估的不按 0 算）
function knCvSum() {
  const ck = [...document.querySelectorAll('.knPt:checked')], est = ck.filter(x => x.dataset.lo !== ''), tbd = ck.length - est.length, bl = ck.filter(x => x.dataset.bl).length;
  const lo = est.reduce((s, x) => s + +x.dataset.lo, 0), hi = est.reduce((s, x) => s + +x.dataset.hi, 0), nq = kn.sub.a.questions.length;
  $('knCvSum').innerHTML = !ck.length ? L(['未选功能点', 'Nothing selected']) : [L([`${ck.length} 项`, `${ck.length} selected`]),
    est.length && L([`${lo === hi ? lo : lo + '～' + hi} 人天`, `${lo === hi ? lo : lo + '～' + hi} days`]), tbd && L([`${tbd} 项待估`, `${tbd} not estimated`]),
    bl && `<span class="warn">${L([`${bl} 项有前提`, `${bl} with prerequisites`])}</span>`, nq && L(['另建 1 条待办', '+1 to-do'])].filter(Boolean).join(' · ');
  $('knCvGoB').disabled = !ck.length;
  $('knCvGoB').textContent = L(['创建项目', 'Create project']);
}
async function knCvGo(btn) {
  if(knCvBusy)return;
  const id=kn.sub.piece.id,gen=teamPageGeneration;
  const seq=knCheckSeq,live=()=>seq===knCheckSeq&&gen===teamPageGeneration&&dlgKnCv.open&&kn.sub?.piece?.id===id;
  knCvBusy=true;
  const state=$('knExisting').dataset.state;
  if(state==='pending'){knCvBusy=false;return toast(L(['等待项目核对完成','Checking projects. Please wait.']));}
  if(state==='failed'||$('knDupHint')?.textContent){
    const yes=await askPop(btn,{title:state==='failed'?L(['未能核对已有项目，继续新建？','Could not check existing projects. Create anyway?']):L(['仍要创建同名项目？','Create another project with this name?']),msg:$('knCvName').value,input:false,ok:L(['另建项目','Create another'])});
    if(yes===null||!live()){knCvBusy=false;return;}
  }
  btn.disabled = true;
  const r = await post('/api/know/assess/convert', { id: kn.sub.piece.id, ...(!smp&&kn.sub.draft?{revision:kn.sub.piece.revision,questions:kn.sub.a.questions}:{}), name: $('knCvName').value, points: [...document.querySelectorAll('.knPt:checked')].map(x => +x.value) }).catch(e => ({ error: e.message }));
  btn.disabled = false;knCvBusy=false;if(!live())return;
  if (r.error) { btn.focus(); return toast('✗ ' + r.error); }   // 禁用时焦点掉到 body，失败后放回按钮
  dlgKnCv.close();
  toast(L(['项目与案例已创建', 'Project and case created']));
  wkGo(r.project_id);
}
// ── 能力 ──
function knDups() {
  put($('knDupB'), `<ul class="rl-list">${(kn.d.dups || []).map(([a, b]) => `<li><div class="rl-b" translate="no"><div class="rl-t">${esc(a.name)}</div><div class="rl-t">${esc(b.name)}</div></div><div class="rl-a"><button class="mini" onclick="knMerge(${b.id},${a.id},false,this)">${L(['保留两个', 'Keep both'])}</button><button class="mini" onclick="knMerge(${b.id},${a.id},true,this)">${L(['合并', 'Merge'])}</button></div></li>`).join('')}</ul>`);
  dlgKnDup.showModal();
}
async function knMerge(from, into, same, btn) {
  if (btn) btn.closest('li').style.opacity = .4;
  const r = await post('/api/know/ability/merge', { from, into, same }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  kn.d.dups = kn.d.dups.filter(([a, b]) => !(a.id === into && b.id === from));
  if (!kn.d.dups.length) { dlgKnDup.close(); knLoad(); }
}
async function knMergeAll() { for (const [a, b] of [...kn.d.dups]) await knMerge(b.id, a.id, true); dlgKnDup.close(); knLoad(); }
const KN_ST = { raised: ['未开始', 'Not started'], doing: ['在做', 'Doing'], delivered: ['等待验收', 'Awaiting sign-off'], accepted: ['客户已确认', 'Approved'] };
async function knAbility(id) {
  const r = await req('/api/know/ability?id=' + id).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  knView('ability');
  const byP = {};
  r.items.forEach(i => (byP[i.project_id] ||= { name: i.project, l: [] }).l.push(i));
  const card = (t, body) => `<section class="kn-c"><div class="me-ch"><h3>${t}</h3></div><div class="kn-cb">${body}</div></section>`;
  put($('knView'), `<div class="kb-hd"><h2 translate="no">${esc(r.name)}</h2>${knSit(r)}</div>`
    + `<div class="kn-two"><section class="kn-c"><div class="me-ch"><h3>${L(['关联项目', 'Projects using it'])}</h3></div>`
    + (Object.entries(byP).map(([pid, p]) => `<div class="kn-ph"><b translate="no">${esc(p.name || L(['未归属', 'No project']))}</b><span class="mono sub">${p.l.length}</span>${pid !== 'null' ? `<a class="f-go" onclick="wkGo(${pid})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['打开看板 ›', 'Open board ›'])}</a>` : ''}</div>`
      + p.l.map(i => `<div class="kn-r"><span translate="no">${esc(i.title)}</span><span class="f-st ${i.off ? 'warn' : i.status === 'accepted' ? 'ok' : ''}">${i.off ? L(['说法不一致', 'Mismatch']) : i.due && i.status !== 'accepted' && i.status !== 'delivered' ? fuDue(i.due)[0] : L(KN_ST[i.status] || [i.status, i.status])}</span></div>`).join('')).join('')
      || `<p class="sub" style="padding:12px 22px">${L(['暂无匹配的项目事项（按标题匹配）', 'No project item matches it right now (matched by title)'])}</p>`)
    + `<div class="kn-ft">${L(['客户每验收一条，验证状态随之更新', 'Updates as the client signs off'])}</div></section>`
    + `<div class="kn-side">${card(L(['来源', 'Where it came from']), r.cases.map(c => `<div><a class="f-go" onclick="knCase(${c.id})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(c.title)}</a><small class="sub">${kbDate(c.created)}</small></div>`).join('') || `<span class="sub">${L(['暂无案例', 'No case yet'])}</span>`)}`
    + card(L(['相关评估', 'Assessments using it']), r.assess.map(a => `<div><a class="f-go" onclick="knAssess(${a.id})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(knAsTitle(a.title))}</a></div>`).join('') || `<span class="sub">${L(['暂无', 'None yet'])}</span>`)
    // 其他做法：没有就不出空卡
    + (r.outside.length ? card(L(['其他做法', 'What others do']), r.outside.map(c => `<div><a onclick="rdClaim(${c.id})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(c.title)}</a><small class="sub"> · ${esc(c.topic)}</small></div>`).join('')) : '') + `</div></div>`);
}
// ── 评估和案例：一张表，转成项目后评估和它的案例合成一行（估 / 实际并排）──
// 评估标题：类型已在别处写明，列表与详情都去掉「需求评估：」前缀、同一写法（UX-G06）；存储标题不改
const knAsTitle = t => (t || '').replace(/^需求评估：/, '');
async function knRecords() {
  const l = await req('/api/know/records').catch(() => []);
  knView('records');
  const est = x => x.est ? L([`估 ${knDays(x.est[0], x.est[1])}`, `est. ${knDays(x.est[0], x.est[1])}`]) : '';
  const act = x => x.spent ? (x.spent.n ? L([`实际 ${x.spent.days}`, `actual ${x.spent.days}`]) : L(['实际 未记录', 'actual —'])) : '';
  const now = x => x.progress ? (x.kind === 'case' ? knStage(x.progress)[0] + ' · ' : '') + L([`验收 ${x.progress.accepted}/${x.progress.need}`, `${x.progress.accepted}/${x.progress.need} approved`]) : x.kind === 'case' ? L(['项目记录 · 未关联项目', 'Project record · no project']) : L(['未转为项目', 'Not a project yet']);
  put($('knView'), `<div><table class="pj-tb"><colgroup><col style="width:${LANG==='en'?120:80}px"><col><col style="width:20%"><col style="width:26%"><col style="width:80px"></colgroup><thead><tr><th>${L(['类型', 'Type'])}</th><th>${L(['名字', 'Name'])}</th><th>${L(['人天', 'Days'])}</th><th>${L(['现在', 'Now'])}</th><th>${L(['日期', 'Date'])}</th></tr></thead><tbody>`
    + l.map(x => `<tr onclick="${x.kind === 'case' ? `knCase(${x.id})` : `knAssess(${x.id})`}"><td>${x.kind === 'case' ? L(['案例', 'Case']) : L(['评估', 'Assessment'])}</td><td><b class="kn-rec-t" translate="no">${esc(x.kind === 'case' ? x.title : knAsTitle(x.title))}</b></td><td class="mono"><small>${[est(x), act(x)].filter(Boolean).join(' · ')}</small></td><td><small>${now(x)}</small></td><td class="mono"><small>${kbDate(x.created)}</small></td></tr>`).join('')
    + `</tbody></table>${l.length ? '' : dsNone('book', L(['暂无评估和案例', 'No assessments or cases yet']))}</div>`);
}
// 案例：跟着项目走——进展四个数从看板算；缺效果时顶上黄条；复制给客户看的版本去掉内部依据
async function knCase(id) {
  if (!pj) pj = await req('/api/projects').catch(() => null);
  const p = await req('/api/pieces/one?id=' + id).catch(e => ({ error: e.message }));
  if (p.error) return toast('✗ ' + p.error);
  const pg = p.project_id ? await req('/api/work/project?id=' + p.project_id).catch(() => null) : null, g = pg?.project?.progress;
  knView('case');
  const noEffect = !/效果[:：]\s*\S/.test(p.body || '') || /效果[:：]\s*未记录/.test(p.body || '');
  // 项目记录（「项目记录」）：完整标题 → 一行状态 → 章节按钮（贴顶）→ 680 宽正文。
  // 原来的两条大提示条压进状态行；「关联项目 / 补充效果 / 在成品里编辑」进 ⋯（原「填好了 ›」实际是去编辑，时态不对）；四个大数字改成状态行里一句
  const st = [knStage(g)[0], !p.project_id && L(['未关联项目', 'Not linked to a project']), noEffect && L(['效果未记录', 'No result recorded']),
    g && L([`已验收 ${g.accepted} · 已上线 ${g.delivered} · 在做 ${g.doing} · 尚未开始 ${g.raised}`, `${g.accepted} approved · ${g.delivered} shipped · ${g.doing} doing · ${g.raised} not started`])].filter(Boolean);
  put($('knView'), `<div class="kn-rd"><div class="kb-hd"><h2 translate="no">${esc(p.title)}</h2><span class="grow"></span><button class="mini"${g?.accepted ? '' : ' hidden'} onclick="knCopyCase(${p.id})">${L(['复制给客户看的版本', 'Copy the client version'])}</button>`
    + wkMore((noEffect ? `<button class="ghost" onclick="pcEdit(${p.id})">${L(['补充效果…', 'Add the result…'])}</button>` : '')
      + (!p.project_id ? `<button class="ghost" onclick="knCaseLink(${p.id},this.closest('details'))">${L(['关联项目…', 'Link to a project…'])}</button>` : `<button class="ghost" onclick="wkGo(${p.project_id})">${L(['打开项目', 'Open project'])}</button>`)
      + `<button class="ghost" onclick="pcEdit(${p.id})">${L(['在成品里编辑', 'Edit in Pieces'])}</button>`) + `</div>`
    + `<div class="kn-st">${st.map((x, k) => `<span class="${k === 0 ? knStage(g)[1] : ''}">${esc(x)}</span>`).join('')}</div>`
    + `<nav class="kn-sec" id="knSec"></nav>`
    + `<article class="kn-body" translate="no">${p.body ? mdLite(p.body.split(/\n## 内部依据/)[0]) : `<p class="sub">${L(['正文还空着', 'Body is empty'])}</p>`}</article>`
    // 引用原话（R73-03）：只列已有的结构化引用，点开回原文；是某条事项的原话，不代表整个项目已验收；没有就如实说，不从正文推断
    + `<section class="kn-refs" translate="no"><h3>${L(['引用原话', 'Quoted sources'])}</h3>${(p.refs || []).map(r => `<blockquote>${r.quote ? `<p>${W('「', '“')}${wxEmo(esc(r.quote))}${W('」', '”')}</p>` : ''}<a class="olink" onclick="pcRef(${jsq(r.ref)})" onkeydown="keyAct(event,this)" role="link" tabindex="0">${esc(r.label || r.ref)} ›</a></blockquote>`).join('')
      || `<p class="sub">${L(['未附引用记录', 'No quoted sources attached'])}</p>`}</section></div>`);
  // 章节按钮：从正文的小标题取，点了跳到那一节（焦点也过去）；没有小标题就不出这一排
  const hs = [...$('knView').querySelectorAll('.kn-body h3, .kn-refs h3')];
  hs.forEach((h, k) => { h.id = 'knS' + k; h.tabIndex = -1; });
  put($('knSec'), hs.length > 1 ? hs.map((h, k) => `<button class="mini" onclick="knJump(${k})">${esc(h.textContent)}</button>`).join('') : '');
  $('knSec').hidden = hs.length < 2;
}
// 窄屏贴顶条：贴住了才把上方 48px 盖上底色，没贴住时不遮标题
addEventListener('scroll', () => { if (innerWidth > 900) return; for (const b of document.querySelectorAll('#page-kb.act .kb-fb, #page-kb.act .kn-sec')) b.classList.toggle('stuck', b.getBoundingClientRect().top <= 48.5); }, { passive: true });
function knJump(k) { const h = $('knS' + k); h?.scrollIntoView({ block: 'start' }); h?.focus({ preventScroll: true }); }
// 关联项目：原来是大提示条里的下拉框，收进 ⋯ 后弹一个选择（同 askPop 的动作列表）
async function knCaseLink(id, at) {
  if (!pj) pj = await req('/api/projects').catch(() => null);
  const ps = pj?.projects || [];
  if (!ps.length) return toast(L(['暂无项目', 'No projects yet']));
  const v = await askPop(at, { title: L(['关联到哪个项目？', 'Link to which project?']), msg: L(['关联后进展与看板同步', 'Progress then follows the board']), options: ps.map(x => [x.id, x.name, { icon: ndsIcon('folder') }]), pick: true });
  if (!v) return;
  const r = await post('/api/know/case/link', { id, project_id: +v });
  if (r.error) return toast('✗ ' + r.error);
  knCase(id);
}
// 案例阶段：按关联项目的验收现算——没验收或没关联＝项目记录；部分验收＝阶段案例；全部验收＝已验证案例
const knStage = g => !g || !g.accepted ? [L(['项目记录', 'Project record']), ''] : g.accepted < g.need ? [L(['阶段案例', 'Partial case']), 'warn'] : [L(['已验证案例', 'Verified case']), 'ok'];
async function knCopyCase(id) {
  const p = await req('/api/pieces/one?id=' + id).catch(() => null);
  if (!p) return;
  navigator.clipboard.writeText(`${p.title}\n\n${(p.body || '').split(/\n## 内部依据/)[0].trim()}`).then(() => toast(L(['已复制（不含内部依据）', 'Copied (internal notes removed)'])));
}
