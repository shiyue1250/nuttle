// ── 主题：原来的主题页，顶上加「只在这个主题里找」的问框和「看这次变了什么」；两周没人再提的方案变淡 ──
function knTopic(id) { kbSel = id; kbPg = null; knView('topics'); if (kb) renderKb(); loadKbTopic(); }   // 从知识首页点进来也重画左列表，选中项跟着走（普查：原来左边还亮着上一个主题）
async function knChanges(topic) {
  const r = await req('/api/know/changes' + (topic ? '?topic=' + topic : '')).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  const byNew = {};
  r.gone.forEach(g => (byNew[g.by_id || 0] ||= { t: g.by_title, rel: g.by_rel, l: [] }).l.push(g));
  $('knChT').textContent = L([`${kbDate(r.at)} 更新内容`, `What changed on ${kbDate(r.at)}`]);
  // 换掉的在前（可能改变你的判断），新加的在后；两组小标题，不再逐行贴标签
  put($('knChB'), (r.gone.length ? `<div class="tk-sec">${L([`换掉 ${r.gone.length} 条旧说法`, `${r.gone.length} replaced`])}</div>` : '')
    + Object.values(byNew).map(g => `<div class="kn-chg"><div>${g.l.map(x => `<s translate="no">${esc(x.title)}</s>`).join('')}${g.t ? `<small translate="no">${g.rel === 'merge' ? L(['并成：', 'Merged into: ']) : L(['被取代：', 'Replaced by: '])}${esc(g.t)}</small>` : ''}</div></div>`).join('')
    + (r.added.length ? `<div class="tk-sec">${L([`新加 ${r.added.length} 条`, `${r.added.length} added`])}</div>` + r.added.map(a => `<div class="kn-chg"><span translate="no">${esc(a.title)}</span></div>`).join('') : ''));
  dlgKnCh.showModal();
}
// 更新：攒多了先选怎么跑（每项写估的 token；单价读不到不编）
async function knUpdate() {
  const p = await req('/api/kb/plan').catch(() => null);
  if (!p || !p.big) return kbCompile();
  const tok = n => n >= 10000 ? L([`约 ${Math.round(n / 10000)} 万 token`, `~${Math.round(n / 1000)}k tokens`]) : L([`约 ${n} token`, `~${n} tokens`]);
  const [cap, week, all] = p.options;
  const opt = (id, t, s, c) => `<label class="me-row" style="cursor:pointer;align-items:center"><input type="radio" name="knMode" value="${id}"${id === 'cap' ? ' checked' : ''}><div class="lb"><b>${t}</b><small>${s}</small></div><span class="mono sub">${c}</span></label>`;
  const big = p.n >= 1000, n = (big ? Math.round(p.n / 100) * 100 : p.n).toLocaleString();
  $('knUpT').textContent = L([`待更新${big ? '约' : ''} ${n} 条`, `${big ? 'About ' : ''}${n} items waiting`]);
  put($('knUpB'), `<p class="sub" style="margin:0 0 8px" translate="no">${esc(p.model)}</p>`
    + opt('cap', L([`分几天更新，每天最多 3,000 条`, 'Spread over days, up to 3,000 a day']), L([`约 ${cap.days} 天完成`, `about ${cap.days} days`]), L(['每天', 'per day ']) + tok(cap.tokens_per_day))
    + opt('week', L(['只更新最近 7 天', 'Only the last 7 days']), L([`跳过更早的 ${week.skip_days} 天`, `skip the earlier ${week.skip_days} days`]), tok(week.tokens))
    + opt('all', L(['立即全部更新', 'Run it all now']), L(['约几十分钟', 'tens of minutes']), tok(all.tokens))
    + `<div style="display:flex;gap:8px;justify-content:flex-end;margin-top:14px"><button class="mini" onclick="dlgKnUp.close()">${L(['取消', 'Cancel'])}</button><button class="mini pri" onclick="knUpGo(this)">${L(['开始', 'Start'])}</button></div>`);
  dlgKnUp.showModal();
}
async function knUpGo(btn) {
  const mode = document.querySelector('input[name=knMode]:checked')?.value || 'cap';
  const m = await kbModel(L(['已积累内容', 'The backlog']), true);
  if (!m) return;
  btn.disabled = true;
  try { await postJ('/api/kb/compile', { ...m, mode }); } catch (e) { btn.disabled = false; return toast(e.message); }
  dlgKnUp.close();
  loadKb(); knLoad();
}

// 看板点「已上线」后：这条大概花了多久？点一下就行（攒起来是项目的实际人天，下次评估拿它校准）；不点下次也不再问
async function fuSpent(id, d) {
  const r = await post('/api/work/item', { id, spent: d });
  if (r.error) return toast('✗ ' + r.error);
  if (d) toast(L(['已记录', 'Noted']));
  fuRefresh();
}
async function knAskIn(topic, text) {
  text = (text || '').trim();
  if (!text) return;
  const r = await post('/api/know/ask', { text, topic_id: topic, force: 'question' }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  kn.ans = { q: text, ...r };
  knAnswer();
}

async function loadKb() {
  clearTimeout(kbT);
  if (!tm) await tmFetch();
  kb = await req('/api/kb').catch(() => null);
  if (!kb) return;
  if (!kb.topics.some(t => t.id === kbSel)) { kbSel = kb.topics[0]?.id ?? null; kbPg = null; }
  renderKb();
  if (kbView === 'shares') shLoad(1);
  if (kbView === 'qa') qaLoad(1);
  if (kbSel) await loadKbTopic();
  // 编译在跑：每 3 秒看一次进度（只在知识页上）
  if (kb.running && view === 'kb') kbT = setTimeout(loadKb, 3000);
}
function renderKb() {
  const r = kb.run, run = kb.running && r;
  $('kbTopicsView').classList.toggle('kb-none', !kb.topics.length);
  const stage = r && (r.stage === 'merge' ? L(['合并重复的方案', 'merging duplicates']) : r.stage === 'compile' ? L([`编入主题 ${r.done}/${r.total}`, `compiling ${r.done}/${r.total}`])
    : r.stage === 'agent' ? L([`你的 AI 正在更新 · 已读取 ${r.done}/${r.total}`, `your AI is updating · read ${r.done}/${r.total}`]) : L([`归类 ${r.done}/${r.total}`, `classifying ${r.done}/${r.total}`]));
  const last = !r ? L(['尚未更新', 'Not updated yet'])
    : run ? `<b>${L(['更新中', 'Updating'])}</b> · ${stage}`
    // 失败只说一句、不标红：现有方案照常可看
    : r.status === 'failed' ? `<span class="sub">${L(['上次更新未完成', 'The last update didn’t finish'])}${r.error ? W('（', ' (') + esc(knErr(r.error)) + W('）', ')') : ''}${L(['，现有内容可正常查看', '; existing content is still available'])}</span>`
    // 只合并一个主题的那次：写把几条并成几条
    : r.stage === 'merge' ? `<span>${L([`${fmtAgo(r.finished || r.created)}合并：${r.claims_changed} 条合并为 ${r.merged} 条`, `Merged ${fmtAgo(r.finished || r.created)}: ${r.claims_changed} into ${r.merged}`])}</span>`
    // 只留「多久前编译」；归进几条、新增几条这些明细放进悬停
    : `<span title="${esc(L([`归入 ${r.linked} 条，新方案 ${r.claims_new}，更新 ${r.claims_changed}${r.dropped ? `，另有 ${r.dropped} 条方案的原话与原文不符，已丢弃` : ''}`,
      `${r.linked} filed, ${r.claims_new} new, ${r.claims_changed} updated${r.dropped ? `, ${r.dropped} dropped (quotes didn't match the source)` : ''}`]))}">${L([`更新于 ${fmtAgo(r.finished || r.created)}`, `Updated ${fmtAgo(r.finished || r.created)}`])}${r.status === 'stopped' ? L([' · 中途停止', ' · stopped']) : ''}</span>`;
  // 页头一行：什么时候更新的 + 一个主按钮 + ⋯（新建主题、让 AI 建议、导出、定时更新都在里面）
  kn.menu = `<div class="sub" style="padding:4px 10px">${last}</div>` + (run ? `<button class="ghost" onclick="postT('/api/kb/stop',{}).then(loadKb)">${L(['停止更新', 'Stop update'])}</button>` : `<button class="ghost" onclick="knUpdate()"${kb.topics.length ? '' : ' disabled'}>${L(['现在更新', 'Update now'])}</button>`)
    + `<button class="ghost" onclick="kbEdit()">${L(['新建主题', 'New topic'])}</button>`;
  if(kn.v==='topics'&&kbPg?.topic?.id===kbSel&&kbSel)renderKbTopic();
  if(!kb.topics.length)$('kbReview').hidden=true;
  const more = `${!smp?`<button class="ghost" onclick="ndsInsightGo('home')">${W('项目经验','Project experience')}</button>`:''}${run ? '' : `<button class="ghost" onclick="knUpdate()"${kb.topics.length ? '' : ' disabled'}>${L(['现在更新', 'Update now'])}</button>`}<button class="ghost" onclick="kbEdit()">${L(['新建主题', 'New topic'])}</button><button class="ghost" onclick="kbSuggest()">${L(['AI 建议主题', 'Suggest topics'])}</button>`
    + (kb.topics.length ? `<button class="ghost" onclick="kbExport(this)">${L(['导出 Markdown', 'Export Markdown'])}</button>` : '');
  put($('kbBar'), (run ? `<button class="mini" onclick="postT('/api/kb/stop',{}).then(loadKb)">${L(['停止更新', 'Stop update'])}</button>` : '')
    + (smp ? wkMore(more) : pcMore(`<p class="sub">${last}</p>${more}<hr class="wk-hr">`)));
  // 原型 renderL2Topic 的主题分支：左栏标题行（全部主题 N · 更新记录）+ 紧凑列表 + 底栏
  put($('kbList'), `<div class="l2-panel-hd"><b>${L([`全部主题 (${kb.topics.length})`, `Topics (${kb.topics.length})`])}</b><button class="sec-link" style="font-size:12px" onclick="knChanges()">${L(['更新记录', 'Changes'])}</button></div><div class="pane-scroll" style="padding:10px;gap:4px">` + kb.topics.map(t => `<button class="list-nav-btn compact${t.id === kbSel ? ' act' : ''}" onclick="kbSel=${t.id};kbF='current';kbQ='';renderKb();loadKbTopic()">
      <span style="font-weight:${t.id === kbSel ? 700 : 550};font-size:13.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" translate="no">${esc(t.name)}</span><span class="num" style="font-size:12px;flex-shrink:0" title="${esc(t.fresh ? L([`上次更新新归入 ${t.fresh} 条`, `${t.fresh} filed in the last update`]) : '')}">${t.fresh ? `+${t.fresh} · ` : ''}${t.current}</span></button>`).join('')
    + `</div><div class="pane-foot"><span>${L([`${kb.topics.length} 个主题`, `${kb.topics.length} topics`])}</span><span>${L([`${kb.topics.reduce((n, t) => n + (t.current || 0), 0)} 条方案`, `${kb.topics.reduce((n, t) => n + (t.current || 0), 0)} solutions`])}</span></div>`);
  ndsFilterTopics();
  if (!kb.topics.length) put($('kbMain'), dsNone('layers', L(['暂无主题', 'No topics yet']), L(['长期关注的需求，新内容自动归入并提炼成方案', 'A need you follow; new content is filed and distilled']),
    `<button class="btn-ok" onclick="kbEdit()">${L(['新建主题', 'New topic'])}</button><button class="ghost-pill" onclick="kbSuggest()">${L(['AI 建议主题', 'Suggest topics'])}</button>`));
}
async function loadKbTopic() {
  const id=kbSel,g=teamPageGeneration,seq=++kbCheck.seq;
  if(!id)return;
  if(kbPg?.topic?.id!==id&&!smp&&!kbCheck.list){
    $('kbReview').hidden=false;
    $('kbReview').innerHTML=`<div class="nds-empty" role="status">${W('正在读取主题…','Loading topic…')}</div>`;
  }
  // 换分类时主区先标进行中（原来一直显示上一个分类，直到数据回来）
  if (kbPg?.topic?.id !== id) $('kbMain').setAttribute('aria-busy', 'true');
  const pg = await req('/api/kb/topic?id=' + id).catch(() => null);
  if(id===kbSel&&seq===kbCheck.seq)$('kbMain').removeAttribute('aria-busy');
  if(id!==kbSel||g!==teamPageGeneration||seq!==kbCheck.seq)return;
  if(!pg){
    if(view==='kb'&&kn.v==='topics'){
      const el=$('kbReview');el.hidden=false;
      el.innerHTML=`<div class="nds-empty"><p>${W('无法读取该主题','Unable to load this topic')}</p><button class="ghost-pill" onclick="loadKbTopic()">${W('重试','Retry')}</button></div>`;
    }
    return;
  }
  kbPg = pg;
  renderKbTopic();
}
// 主题页：标题区随列表滚走，筛选 + 搜索贴顶；
// 当前方案 / 其中分歧 / 历史 / 原始内容一次只看一类；行里先完整标题，下一行只写能区分的（几条原话、AI 推断、有分歧、你的判断、可能过时）；
// 编号与演进关系进详情；确认 / 标记有误仍在行尾 ⋯（往左开，不盖住下一行）
let kbF = 'current', kbQ = '', kbSumOpen = false, kbY = 0, kbKeep = '';
function kbClaim(c) {
  const ask = (home?.kb_conflicts || []).some(x => x.id === c.id), ev = c.evidence || [];
  const stale = c.status === 'current' && Date.now() / 1000 - (c.last_support_at || c.valid_from) > 14 * 86400;   // 可能过时：两周没人再提
  const tag = c.verdict === 'adopt' ? `<b class="ok">${L(['已确认', 'Confirmed'])}</b>` : c.verdict === 'reject' ? `<b>${L(['已标记有误', 'Marked wrong'])}</b>` : ask ? `<span class="warn">${L(['有分歧', 'Conflicting'])}</span>` : '';
  const menu = (c.verdict !== 'adopt' ? `<button class="ghost" onclick="kbVerdict(${c.id},'adopt')">${L(['确认', 'Confirm'])}</button>` : '')
    + (c.verdict !== 'reject' ? `<button class="ghost" onclick="kbVerdict(${c.id},'reject')">${L(['标记有误', 'This is wrong'])}</button>` : '')
    + (c.verdict ? `<button class="ghost" onclick="kbVerdict(${c.id},null)">${L(['撤销', 'Undo'])}</button>` : '');
  return `<div class="kb-r${c.verdict === 'reject' ? ' rejected' : ''}" id="kbc-${c.id}" data-oid="kbc-${c.id}" role="button" tabindex="0" onclick="kbOpen(${c.id})" onkeydown="keyAct(event,this)"><div class="kb-rt" translate="no">${esc(c.title)}</div>`
    + `<div class="kb-rm"><span>${L([`${ev.length} 条原话`, `${ev.length} quote${ev.length === 1 ? '' : 's'}`])}</span>${c.basis === 'inferred' ? `<span>${L(['AI 推断', 'Inferred'])}</span>` : ''}${tag}${stale ? `<span>${L(['可能过时', 'May be outdated'])}</span>` : ''}</div>`
    + `<span class="kb-rx" data-side onclick="event.stopPropagation()">${wkMore(menu)}</span></div>`;
}
// 点开方案：记下列表滚到哪（宽屏是 #kbMain 在滚，阅读页返回原本只还原整页滚动）
function kbOpen(id) {
  kbY=$('kbMain').scrollTop;
  if(smp||!kbPg?.claims?.some(c=>c.id===id&&c.status==='current'))return rdClaim(id);
  kbCheck.list=false;kbCheck.claim=id;
  renderKbTopic();$('kbCheckPaper')?.focus({preventScroll:true});
}
// 现状一整段读着累：按句号 / 分号拆成要点，一句一行；只有一句时照原样
function kbPoints(s) {
  const ps = String(s || '').split(/(?<=[。；;！？])/).map(x => x.replace(/[；;]$/, '').trim()).filter(Boolean);
  return ps.length > 1 ? `<ul class="kb-pts">${ps.map(x => `<li>${esc(x)}</li>`).join('')}</ul>` : esc(s || '');
}
// 现状里没拍板的不同说法
const kbDis = cur => cur.filter(c => c.relation === 'contradict' && !c.verdict && (home?.kb_conflicts || []).some(x => x.id === c.id));
// 宽屏时 #kbMain 自己滚，窄屏整页滚
const kbSc = () => getComputedStyle($('kbMain')).overflowY === 'auto' ? $('kbMain') : $('mainSc');
// 换筛选：已经滚过标题区就停在筛选条贴顶处，不跳回页首；短列表补足高度，筛选条不往下掉（Codex 复核补的边界）
function kbSetF(f) {
  const sc = kbSc(), hd = $('kbMain').querySelector('.kb-top'), h = hd?.offsetHeight || 0;
  const top = Math.min(sc.scrollTop, sc === $('kbMain') ? h : $('kbMain').getBoundingClientRect().top + sc.scrollTop + h);   // 筛选条贴顶时的滚动位置
  kbF = f; kbQ = ''; renderKbTopic(); sc.scrollTop = top; $('kbF-' + f)?.focus({ preventScroll: true });
}
function kbRows() {
  const p = kbPg, cur = p.claims.filter(c => c.status === 'current'), q = kbQ.trim().toLowerCase(), hit = s => !q || String(s || '').toLowerCase().includes(q);
  const list = kbF === 'items' ? p.items.filter(i => hit(i.title)) : (kbF === 'pending' ? kbDis(cur) : kbF === 'history' ? p.claims.filter(c => c.status !== 'current') : cur).filter(c => hit(c.title + ' ' + (c.detail || '')));
  // 条数只在搜索、或原始内容没全部取回时说（改稿：「共 N 条」与筛选按钮重复）
  $('kbCnt').textContent = kbF === 'items' && p.items.length < p.items_total ? L([`已取回 ${p.items.length} / 共 ${p.items_total} 条${q ? ` · 匹配 ${list.length} 条（只搜已取回的）` : ''}`, `${p.items.length} of ${p.items_total} loaded${q ? ` · ${list.length} match (loaded only)` : ''}`])
    : q ? L([`匹配 ${list.length} 条`, `${list.length} match`]) : '';
  put($('kbRows'), (kbF === 'items' ? list.map((i, k) => `<div class="kb-it" onclick="openThread({platform:${jsq(i.platform)},kind:${jsq(i.kind)},id:${jsq(i.id)}})">
      <button class="tt" id="kbi-${k}" translate="no">${esc(i.title || i.id)}</button><span class="k">${esc(platName(i.platform))}${i.by === 'human' ? ' · ' + L(['手动归入', 'by you']) : ''} · ${esc(fmtAgo(i.time))}</span>
      <button class="fl-x" title="${esc(L(['移出主题（AI 不再归入）', 'Remove (AI won’t refile it)']))}" onclick="event.stopPropagation();kbUnlink(${p.topic.id},${jsq(i.platform)},${jsq(i.kind)},${jsq(i.id)})">×</button></div>`).join('')
    : list.map(kbClaim).join('')) || `<div class="kb-none-r sub">${q ? L(['没有匹配的内容，可更换关键词', 'No match — try another word']) : L(['暂无', 'None yet'])}</div>`);
  // 短列表补足高度：标题区能滚走、筛选条贴顶（宽屏 #kbMain 自己滚，窄屏整页滚）
  const sc = kbSc(), vh = sc === $('kbMain') ? sc.clientHeight : innerHeight;
  $('kbRows').style.minHeight = Math.max(0, vh - $('kbFb').offsetHeight - $('kbCnt').offsetHeight) + 'px';
}
// 由同一个主题中的 prev_id 与 verdict 决定是否能替换。预览不触发模型和写入。
const kbCheck={list:false,claim:0,seq:0,writing:false};
function kbCheckTarget(pg){
  const claims=pg.claims,all=new Map(claims.map(c=>[c.id,c]));
  const pending=c=>c.status==='current'&&!c.verdict&&['contradict','improve','supersede'].includes(c.relation)
    &&all.get(c.prev_id)?.status==='current'&&all.get(c.prev_id)?.verdict!=='reject';
  let c=all.get(kbCheck.claim)||claims.find(pending)||claims.find(x=>x.status==='current'&&x.verdict!=='reject')||claims[0];
  if(!c)return {};
  const newer=claims.find(x=>pending(x)&&x.prev_id===c.id);
  if(newer)c=newer;
  const prev=all.get(c.prev_id),replace=pending(c);
  const selected=replace?prev:c;
  let depth=1,ptr=selected;
  const visited=new Set([ptr.id]);
  while(all.has(ptr.prev_id)&&!visited.has(ptr.prev_id)){
    ptr=all.get(ptr.prev_id);visited.add(ptr.id);depth++;
  }
  const ev=[],keys=new Set();
  for(const e of [...(c.evidence||[]),...(prev?.evidence||[])]){
    const k=JSON.stringify([e.platform,e.kind,e.id,e.quote]);
    if(!keys.has(k)){keys.add(k);ev.push(e);}
  }
  const signature=JSON.stringify([pg.topic.id,c,prev]);
  return {c,prev,replace,selected,ev,depth,signature};
}
function kbCheckSelect(id){
  if(kbCheck.writing)return;
  kbCheck.claim=0;kbSel=id;kbF='current';kbQ='';
  renderKb();loadKbTopic();
}
function kbCheckArchive(){
  if(kbCheck.writing)return;
  kbCheck.list=true;kbF='current';kbQ='';renderKbTopic();
}
async function kbCheckSave(id,verdict){
  if(kbCheck.writing||view!=='kb'||!kbPg?.topic||kbPg.topic.id!==kbSel)return;
  const old=kbCheckTarget(kbPg),g=teamPageGeneration,topic=kbSel;
  if(old.c?.id!==id||!['adopt','reject',null].includes(verdict))return;
  const live=()=>g===teamPageGeneration&&view==='kb'&&kn.v==='topics'&&kbSel===topic&&!kbCheck.list;
  kbCheck.writing=true;kbCheckDraw(kbPg);
  try{
    const fresh=await req('/api/kb/topic?id='+topic);
    if(!live())return;
    if(kbCheckTarget(fresh).signature!==old.signature){
      kbPg=fresh;
      return toast(W('结论或证据已变更，需重新核对','The conclusion or evidence changed. Review it again.'));
    }
    await postJ('/api/kb/verdict',{claim_id:id,verdict,expected:[old.c,old.prev].filter(Boolean)});
    if(!live())return;
    kbCheck.claim=old.replace&&verdict==='reject'?old.prev.id:id;
    await Promise.all([loadKbTopic(),loadHome()]);
    if(live())toast(verdict===null?W('已撤销确认','Decision undone'):old.replace?verdict==='reject'?W('已保留旧版','Kept the previous one'):W(`已替换，#${old.prev.id} 转为历史`,`Replaced. #${old.prev.id} moved to history`):verdict==='reject'?W('已标记有误','Marked incorrect'):W('已确认','Confirmed'),
      old.replace&&verdict?{label:L(['撤销','Undo']),run:()=>{kbCheck.claim=id;kbVerdict(id,null);}}:undefined);
  }catch(e){
    if(live()){
      if(e.status===409)await loadKbTopic();
      toast(e.message);
    }
  }
  finally{
    kbCheck.writing=false;
    if(live()&&kbPg?.topic?.id===topic)kbCheckDraw(kbPg);
  }
}
function kbCheckDraw(pg){
  const {c,prev,replace,selected,ev=[],depth}=kbCheckTarget(pg);
  const t=pg.topic;
  const el=$('kbReview'),scroll=$('kbCheckPaper')?.scrollTop||0,last=el.dataset.topic;
  const side=$('kbCheckTopics')?.scrollTop||0;
  const disabled=kbCheck.writing?'disabled':'';
  const version=n=>W(`第 ${n} 版`,`Version ${n}`);
  const btn=(label,call,primary=false)=>`<button type="button" ${disabled} class="${primary?'btn-ok':'ghost-pill'}" onclick="${call}">${label}</button>`;
  const headline=`<div class="kb-proof-title"><span class="nds-state">${c?W('经验','Experience')+' · '+version(depth):W('主题','Topic')}</span>
    <small>${selected?'#'+selected.id+' · '+(selected.status==='superseded'?W('历史','History'):selected.verdict==='adopt'?W('已确认','Confirmed'):selected.verdict==='reject'?W('已标记有误','Marked incorrect'):W('待核对','To review')):''}</small>
    <button type="button" class="nds-link" onclick="kbCheckArchive()">${W('全部方案与历史','All solutions & history')} ${ndsIcon('next')}</button></div>
    <h2 translate="no">${esc(t.name)}</h2>`;
  const current=selected?`<section class="brief-result"><small>${selected.status==='superseded'?W('历史结论','Previous conclusion'):W('当前结论','Current conclusion')}</small>
      <p translate="no">${esc(selected.title)}</p></section>
    ${selected.detail?`<p translate="no">${esc(selected.detail)}</p>`:''}`:
    `<p translate="no">${esc(t.summary||t.need||W('暂无结论。可先查看原始内容，再更新该主题。','No conclusion yet. Review the sources first.'))}</p>`;
  const warning=replace?`<p class="kb-proof-warn">${ndsIcon('alert')} ${c.relation==='contradict'?W('新结论与当前结论有分歧','The new conclusion conflicts with the current one'):W('有新的结论可以替换当前结论','A newer conclusion can replace this one')}</p>`:'';
  const changes=replace?`<section class="brief-result kb-new"><small>${W('新结论','New conclusion')} #${c.id}</small><p translate="no">${esc(c.title)}</p></section>
    ${c.detail?`<p translate="no">${esc(c.detail)}</p>`:''}`:'';
  const evidence=`<section class="brief-block"><h3>${W('逐条核对','Review evidence')}</h3>
    ${prev&&!replace?`<div class="brief-result"><div class="brief-line"><b>${W('原结论','Previous conclusion')} #${prev.id}</b>
       <button class="nds-link" onclick="rdClaim(${prev.id},this)">${W('查看原版','View original')} ${ndsIcon('arrow')}</button></div><p translate="no">${esc(prev.title)}</p></div>`:''}
    ${ev.length?ev.map(rdQuote).join(''):`<p>${W('该结论暂无直接引用','No direct evidence is attached')}</p>`}
    ${pg.items_total?`<button class="nds-link" onclick="kbCheckArchive();kbSetF('items')">${W('查看主题原始内容','Topic sources')} (${pg.items_total})</button>`:''}</section>`;
  const topics=kb.topics.map(x=>`<button type="button" ${disabled} aria-pressed="${x.id===t.id}" onclick="kbCheckSelect(${x.id})" translate="no">${esc(x.name)}</button>`).join('');
  const mayUpdate=c?.status==='current'&&!c.verdict;
  const footer=mayUpdate?
     btn(replace?W('保留旧版','Keep previous'):W('标记有误','Mark incorrect'),`kbCheckSave(${c.id},'reject')`)+
     btn(replace?W('确认替换','Replace'):W('确认结论','Confirm'),`kbCheckSave(${c.id},'adopt')`,true):
     c?.verdict&&c.status==='current'?btn(W('撤销判断','Undo decision'),`kbCheckSave(${c.id},null)`):'';
  el.hidden=false;el.dataset.topic=String(t.id);
  put(el,`<main id="kbCheckPaper" class="brief-paper" tabindex="-1">${headline}${current}${warning}${changes}${evidence}</main>${footer?`<footer>${footer}</footer>`:''}
    <aside><div class="brief-side"><h3>${W('主题','Topics')}</h3>
    ${kb.topics.length>5?`<input type="search" class="pj-search" aria-label="${W('搜索主题','Search topics')}" placeholder="${W('搜索主题','Search topics')}" oninput="kbCheckFilter(this.value)">`:''}
    <p class="sub" id="kbCheckNone" hidden>${W('没有匹配的主题','No matching topics')}</p>
    <div id="kbCheckTopics">${topics}</div>${replace?`<p class="brief-block">${W('替换后原结论转入历史，原始资料不变','The old conclusion moves to history. Sources stay intact.')}</p>`:''}
    <button type="button" class="nds-link" onclick="knChanges(${t.id})">${W('更新记录','Update history')} ${ndsIcon('next')}</button>
    </div></aside>`);
  $('kbCheckPaper').scrollTop=String(t.id)===last?scroll:0;
  $('kbCheckTopics').scrollTop=side;
}
function kbCheckFilter(text){
  const term=text.trim().toLowerCase();
  let n=0;
  for(const row of $('kbCheckTopics').querySelectorAll('button'))n+=!(row.hidden=!row.textContent.toLowerCase().includes(term));
  $('kbCheckNone').hidden=n>0;
}
function renderKbTopic() {
  if(!kbPg?.topic||kbPg.topic.id!==kbSel)return;
  if(!smp&&!kbCheck.list){
    if(kbFocus){kbCheck.claim=kbFocus;kbFocus=0;}
    return kbCheckDraw(kbPg);
  }
  $('kbReview').hidden=true;
  const p = kbPg, t = p.topic, cur = p.claims.filter(c => c.status === 'current'), old = p.claims.filter(c => c.status !== 'current'), dis = kbDis(cur);
  if (kbF === 'pending' && !dis.length || kbF === 'history' && !old.length || kbF === 'items' && !p.items_total) kbF = 'current';
  const fid = $('kbMain').contains(document.activeElement) && document.activeElement.id;   // 重画后焦点回原控件（返回后 loadKb 晚到的重画会把它冲掉）
  const fb =(k, t2, n, cls = '') => `<button id="kbF-${k}" class="${cls}${kbF === k ? ' act' : ''}" aria-pressed="${kbF === k}" onclick="kbSetF('${k}')">${t2} <b>${n}</b></button>`;
  put($('kbMain'), `<div class="kb-top">${!smp?`<button type="button" class="nds-link" onclick="kbCheck.list=false;renderKbTopic()">${ndsIcon('back')} ${W('经验核对','Review experience')}</button>`:''}<div class="kb-hd"><h2 translate="no">${esc(t.name)}</h2><span class="grow"></span>${t.summary ? `<button class="ghost kb-sumb${kbSumOpen ? ' open' : ''}" id="kbSumB" aria-expanded="${kbSumOpen}" onclick="kbSumOpen=!kbSumOpen;renderKbTopic()">${L(['AI 摘要', 'AI summary'])}</button>` : ''}<button class="mini pri" onclick="kbAsk(${t.id},this)">${L(['提问', 'Ask'])}</button>
      ${wkMore(`<button class="ghost" onclick="kbEdit(${t.id})">${L(['编辑主题', 'Edit topic'])}</button><button class="ghost" onclick="obShare('topic:${t.id}', this.closest('details'))">${L(['分享链接…', 'Share link…'])}</button>${tmShareBtn('topic', t.id)}` + (cur.length > 1 || p.items_total ? '<hr class="wk-hr">' : '') + (cur.length > 1 ? `<button class="ghost" onclick="kbConsolidate(${t.id})" title="${esc(L(['合并本页中重复的方案', 'Fold duplicate solutions on this page']))}">${L(['合并重复的方案', 'Merge duplicates'])}</button>` : '')
        + (cur.length > 1 && p.items_total ? '<hr class="wk-hr">' : '')
        + (p.items_total ? `<div class="sub" style="padding:4px 10px">${L(['分析…', 'Analyze…'])}</div>` + [['demand', ['需求发现', 'Demand discovery']], ['pain', ['痛点归类', 'Pain points']], ['summary', ['评论总结', 'Comment summary']]]
          .map(([s, n]) => `<button class="ghost" onclick="kbAnalyze(${t.id},'${s}')">${L(n)}</button>`).join('') : '')
        + `<hr class="wk-hr"><div class="kb-relm">${obRel('topic:' + t.id)}</div><button class="ghost" onclick="knChanges(${t.id})">${L(['最近一次更新的变化', 'What changed last time'])}</button>${kn.menu || ''}`
        + `<hr class="wk-hr"><button class="ghost danger-t" onclick="kbDel(${t.id})">${L(['删除主题', 'Delete topic'])}</button>`)}</div>
    <p class="kb-need" translate="no">${esc(t.need || '')}</p>
    ${t.summary && kbSumOpen ? `<div class="kb-sumx"><small>${t.summary_at ? L([`AI 摘要 · 更新于 ${fmtAgo(t.summary_at)}`, `AI summary · updated ${fmtAgo(t.summary_at)}`]) : L(['AI 摘要', 'AI summary'])}</small><div translate="no">${kbPoints(t.summary)}</div></div>` : ''}</div>
    <div class="kb-fb" id="kbFb">${fb('current', L(['当前方案', 'Current']), cur.length)}${dis.length ? fb('pending', L(['其中分歧', 'Conflicting']), dis.length, 'warn') : ''}${old.length ? fb('history', L(['历史', 'History']), old.length) : ''}${p.items_total ? fb('items', L(['原始内容', 'Sources']), p.items_total) : ''}
      <input id="kbQ" type="search" aria-label="${esc(L(['在当前列表中搜索', 'Search this list']))}" placeholder="${esc(L(['在当前列表中搜索', 'Search this list']))}" value="${esc(kbQ)}" oninput="kbQ=this.value;kbRows()"></div>
    <div class="kb-cnt sub" id="kbCnt" aria-live="polite"></div><div class="kb-ls" id="kbRows"></div>`);
  kbRows();
  obFill();
  if (fid && !kbFocus && document.activeElement?.id !== fid) $(fid)?.focus({ preventScroll: true });
  // 从「要你处理」或阅读页「在知识页打开」进来的：切到含它的那一类，滚到那一条
  if (kbFocus) {
    const c = p.claims.find(x => x.id === kbFocus);
    // 被当前类别或旧搜索挡住就切到它那一类、清掉搜索再画一次（R73-01：同为当前方案时旧搜索也会挡住）；普通返回不走这里，筛选与搜索保留
    const cat = c && (c.status !== 'current' ? 'history' : 'current');
    if (c && !$('kbc-' + kbFocus) && (kbF !== cat || kbQ)) { kbF = cat; kbQ = ''; return renderKbTopic(); }
    const f = $('kbc-' + kbFocus);
    if (!f) toast(L([`方案 #${kbFocus} 已不在该主题里（可能已删除或移走）`, `Solution #${kbFocus} is no longer in this topic`]));
    kbFocus = 0;
    if (f) { f.scrollIntoView({ block: 'center' }); fadeIn(f); f.focus?.({ preventScroll: true }); }
  }
}
// 在本主题提问：一个按钮，点开输入框，走原来的主题问答（knAskIn）
async function kbAsk(id, el) {
  const v = await askPop(el, { title: L(['在本主题中提问', 'Ask within this topic']), placeholder: L(['你想解决什么问题？', 'What do you want to solve?']), area: true, ok: L(['提问', 'Ask']) });
  if (v && v.trim()) knAskIn(id, v.trim());
}
// 判断有后果：确认一条提升 / 取代 / 矛盾的方案，被它针对的旧方案变历史——提示条带撤销
async function kbVerdict(id, v) {
  const c = kbPg?.claims.find(x => x.id === id), r = await post('/api/kb/verdict', { claim_id: id, verdict: v });
  if (r.error) return toast('✗ ' + r.error);
  if (v === 'adopt' && c?.prev_id && ['improve', 'supersede', 'contradict'].includes(c.relation))
    toast(L([`已确认，#${c.prev_id} 转为历史`, `Confirmed — #${c.prev_id} moved to history`]), { label: L(['撤销', 'Undo']), run: () => kbVerdict(id, null) });
  loadKbTopic(); loadHome();
}
// 只合并这个主题：不读新内容，用你的模型把页上说同一件事的方案并成一条；进度在更新条上
async function kbConsolidate(topic) {
  const m = await kbModel(L(['本主题页的方案', 'The solutions on this topic page']));
  if (!m) return;
  try { await postJ('/api/kb/consolidate', { topic_id: topic, ...m }); } catch (e) { return toast(e.message); }
  loadKb();
}
// 从主题发起分析（取代「新建分析」）：范围是归进这个主题的内容；模型配好且同意过就直接处理，否则在简报页里选交给你的 AI 或用我的模型
async function kbAnalyze(topic, scenario) {
  let r;
  try { r = await postJ('/api/kb/analyze', { topic_id: topic, scenario }); } catch (e) { return toast(e.message); }
  const llm = await req('/api/llm').catch(() => null);
  if (inCanRun(llm) && llm?.consented) await postJ('/api/insights/run', { id: r.id }).catch(() => {});
  inSel = r.id;
  briefShowArchive();
}
async function kbUnlink(tid, p, k, i) {
  await postT('/api/kb/link', { topic_id: tid, platform: p, kind: k, id: i, on: false });
  loadKbTopic(); loadKb();
}
async function kbDel(id) {
  const t = kb.topics.find(x => x.id === id);
  if (await askPop(document.activeElement, { danger: true, title: L(['删除主题', 'Delete topic']), msg: L([`${t.current} 条方案一并删除，归入的内容保留`, `Its ${t.current} solutions go too; filed items stay`]), input: false, ok: L(['删除', 'Delete']) }) === null) return;
  const r = await fetch('/api/kb/topics?id=' + id, { method: 'DELETE' }).then(x => x.json()).catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  loadKb();
}
function kbEdit(id) {
  const t = kb.topics.find(x => x.id === id) || { name: '', need: '', keywords: [] };
  $('kbDlgT').textContent = id ? L(['编辑主题', 'Edit topic']) : L(['新建主题', 'New topic']);
  put($('kbDlgB'), `<div class="kb-form">
    <span class="sub">${L(['名称', 'Name'])}</span><input id="kbFName" maxlength="20" value="${esc(t.name)}" placeholder="${esc(L(['例如：本地大模型部署', 'e.g. Local LLM deployment']))}">
    <span class="sub">${L(['需求', 'Need'])}</span><input id="kbFNeed" maxlength="200" value="${esc(t.need)}" placeholder="${esc(L(['一句话描述要解决的问题', 'One sentence on what to solve']))}">
    <span class="sub">${L(['线索', 'Clues'])}</span><input id="kbFKw" value="${esc((t.keywords || []).join(', '))}" placeholder="${esc(L(['选填，如 Qwen, vLLM, 显存', 'Optional, e.g. Qwen, vLLM']))}"></div>`);
  put($('kbDlgF'), `<button onclick="dlgKb.close()">${L(['取消', 'Cancel'])}</button><button class="pri" onclick="kbSave(${id || 'null'})">${L(['保存', 'Save'])}</button>`);
  dlgKb.showModal(); $('kbFName').focus();
}
async function kbSave(id) {
  const b = { name: $('kbFName').value, need: $('kbFNeed').value, keywords: $('kbFKw').value.split(/[,，、]/).map(x => x.trim()).filter(Boolean) };
  if (id) b.id = id;
  const r = await post('/api/kb/topics', b);
  if (r.error) return toast(r.error);
  dlgKb.close();
  kbSel = r.id; kbPg = null;
  loadKb();
}
// 用模型前：没配就去设置；第一次发往这个地址先确认（同洞察）
async function kbModel(what, agent) {
  let c;
  try { c = await req('/api/llm'); } catch (e) { toast(e.message); return null; }
  // 编译也能交给接入了囤囤鼠的 AI
  if (agent && (!c.base_url || !c.model)) {
    if (await ask({ title: L(['未配置模型', 'No model yet']), input: false, ok: L(['设置模型', 'Set up model']),
      msg: L(['配置模型，或让已接入的 AI 更新', 'Set up a model, or let a connected AI update it']) }) !== null) llmOpen();
    return null;
  }
  if (!c.base_url || !c.model) { toast(L(['先配置模型', 'Set up a model first'])); llmOpen(); return null; }
  if (!c.consented && await ask({ title: L(['用我的模型', 'Use my model']), msg: L([`${what}将分批发到 ${c.to || c.base_url}（${c.model}），按你的 Key 计费`, `${what} goes in batches to ${c.to || c.base_url} (${c.model}), billed to your key`]), input: false, ok: L(['继续', 'Continue']) }) === null) return null;
  return { consent: !c.consented };
}
async function kbExport(btn) {
  btn.disabled = true;
  const r = await post('/api/kb/export', {});
  btn.disabled = false;
  if (r.error) return toast(r.error);
  toast(L([`已导出 → ${r.file}`, `Exported → ${r.file}`]));
  openExports();
}
async function kbCompile() {
  const back = kb.config.last_until ? fmtAgo(kb.config.last_until) : L(['14 天前', '14 days ago']);
  const m = await kbModel(L([`${back}以来浏览的内容与群聊`, `What you saw and chatted about since ${back}`]), true);
  if (!m) return;
  try { await postJ('/api/kb/compile', m); } catch (e) { return toast(e.message); }
  loadKb();
}
async function kbSuggest() {
  const m = await kbModel(L(['近 30 天内容的标题与部分群聊', 'Titles of the last 30 days and some chat lines']));
  if (!m) return;
  $('kbDlgT').textContent = L(['AI 建议的主题', 'Suggested topics']);
  put($('kbDlgB'), `<div class="sub">${L(['正在分析近期内容，约 30 秒…', 'Reading recent content, about half a minute…'])}</div>`);
  put($('kbDlgF'), `<button onclick="dlgKb.close()">${L(['取消', 'Cancel'])}</button>`);
  dlgKb.showModal();
  let list;
  try { list = await postJ('/api/kb/suggest', m); } catch (e) { return put($('kbDlgB'), `<div class="sub" style="color:var(--danger)">✗ ${esc(e.message)}</div>`); }
  if (!dlgKb.open) return;
  put($('kbDlgB'), list.length ? `<div class="kb-sg">${list.map((t, i) => `<label><input type="checkbox" data-i="${i}" checked><b translate="no">${esc(t.name)}</b><span translate="no">${esc(t.need)}${t.keywords.length ? ' · ' + esc(t.keywords.join(W('、', ', '))) : ''}</span></label>`).join('')}</div>`
    : `<div class="sub">${L(['未找到主题', 'No topics found'])}</div>`);
  kbSug = list;
  put($('kbDlgF'), `<button onclick="dlgKb.close()">${L(['取消', 'Cancel'])}</button>${list.length ? `<button class="pri" onclick="kbSugAdd()">${L(['新建所选主题', 'Create selected'])}</button>` : ''}`);
}
let kbSug = [];
async function kbSugAdd() {
  for (const x of $('kbDlgB').querySelectorAll('input:checked')) {
    const r = await post('/api/kb/topics', kbSug[+x.dataset.i]);
    if (r.error) toast(r.error);
  }
  dlgKb.close(); kbSel = null;
  loadKb();
}
// 详情里：这条归在哪些分类，可摘掉、可手动归进某个分类
// 详情开着时每 3 秒重画一次：归类只在换了一条时才取（原来每次重画都取一遍）；归 / 摘之后 thKbOn 清空重取
let thKbOn = null;
