// ── 首页「此刻」：接着做、等你拍板、群聊、刚整理好（DESIGN「新版外观」）──
const nw = { sub: '', back: '', all: false, pieces: null, piecesAt: 0, pieceError: '' };
// 二级页：today = 等你拍板，me = 关于我
function nwSubGo(k, tabK) { nw.back = view === 'ov' ? '' : view; nw.sub = k; if (tabK) tdTab = tabK; $('scWrap').scrollTop = 0; if (view !== 'ov') return tab('ov'); nwTop(); nwRender(); fcWide(); }
const resumeStack = [], resumeImages = new Map();
let resumeSeq = 0, resumeRestoring = false, resumeData = null, resumePending = null;
function resumeAllowed() {
  return !smp && !document.documentElement.classList.contains('ent-space') && !teamNeedsReopen;
}
// 下一期简报的时间：每天 = 今天或明天的设定时刻；每周 = 下一个周一；每月 = 下一个 1 日；取最近的一个
function digestNext(dg){
  if(!dg?.enabled||!dg.freqs?.length)return null;
  const [h,m]=String(dg.time||'08:00').split(':').map(Number),now=new Date(),c=[];
  for(const f of dg.freqs){
    const d=new Date();d.setHours(h,m,0,0);
    if(f==='day'){if(d<=now)d.setDate(d.getDate()+1);}
    else if(f==='week'){d.setDate(d.getDate()+((8-d.getDay())%7));if(d<=now)d.setDate(d.getDate()+7);}
    else if(f==='month'){d.setDate(1);if(d<=now)d.setMonth(d.getMonth()+1);}
    else continue;
    c.push(d);
  }
  return c.length?new Date(Math.min(...c)):null;
}
let digestAt=0,digestP=null;
const digestRead=()=>digestP&&Date.now()-digestAt<30000?digestP:(digestAt=Date.now(),digestP=req('/api/digest').catch(()=>digestP=null));
// 委托列表 30 秒内复用同一次读取（此刻的「等你拍板」、Bot 的「最近委托」）
let resumeJobMemo={at:0,key:'',p:null};
function resumeJobRecent(ctx){
  const key=ctx.room+':'+teamPageGeneration;
  if(resumeJobMemo.key!==key||Date.now()-resumeJobMemo.at>30000)resumeJobMemo={at:Date.now(),key,p:dsApi(ctx,'recent')};
  return resumeJobMemo.p;
}
const resumeOn = () => resumeAllowed() && !!teamPageScope;
function resumeSave(push = false) {
  if (!resumeAllowed() || !teamPageScope || !['as','bot','ov'].includes(view)) return;
  const session = view === 'as', el = $(session ? 'asTx' : 'bcIn');
  if (session && (!ses.sid || !el)) return;
  const x = { page:view, scope:teamPageScope.namespace, generation:teamPageGeneration,
    sid:session ? ses.sid : null, pid:session ? ses.pid : null, section:btTab, sub:nw.sub,
    start:el?.selectionStart, end:el?.selectionEnd, direction:el?.selectionDirection,
    y:feedAt($(session ? 'asMain' : 'botPane')?.querySelector('.bc-feed')), at:Date.now() };
  if (session || (view === 'bot' && btTab === 'chat')) {
    const key = session ? CHAT.as.dk() : CHAT.bc.dk();
    if (!el) return;
    try { localStorage[key + ':position'] = JSON.stringify(x); } catch {}
  }
  if (push && !resumeRestoring) { resumeStack.push(x); if (resumeStack.length > 24) resumeStack.shift(); }
}
function resumeRestore() {
  const x = resumePending;
  if (!x || x.page !== view || x.scope !== teamPageScope?.namespace || x.generation !== teamPageGeneration) return;
  const session = view === 'as';
  if (session && (ses.sid !== x.sid || !ses.hist)) return;
  const el = $(session ? 'asTx' : 'bcIn');
  if (!el || (!session && btTab !== 'chat')) return;
  if(x.fromMeeting&&fcMQ.matches)return;
  resumePending = null;
  if(x.fromMeeting){
    if((session&&ses.pid!==x.pid)||CHAT[session?'as':'bc'].dk()!==x.key||el.value!==x.text)return;
    el.dispatchEvent(new Event('input',{bubbles:true}));
  }
  if (x.start != null) el.setSelectionRange(x.start, x.end, x.direction);
  el.focus({preventScroll:true});
  const feed = $(session ? 'asMain' : 'botPane').querySelector('.bc-feed');
  feedTo(feed, x.y);
}
async function resumeRead(sid) {
  const generation = teamPageGeneration;
  const identity = await (await teamBootstrap()).json();
  if (identity.realm === 'enterprise') throw new Error(L(['需先返回个人空间','Return to your personal space first']));
  const scope = teamPageScope.namespace;
  const [ag, projects] = await Promise.all([req('/api/agent' + (sid ? '?sid=' + sid : '')), req('/api/projects')]);
  if (generation !== teamPageGeneration || scope !== teamPageScope?.namespace || !resumeAllowed()) throw new Error(L(['身份已改变','Identity changed']));
  const rows = [{page:'bot', section:'chat', title:L(['个人 Bot','Personal Bot']), key:CHAT.bc.dk()}];
  for (const s of ag.sessions) {
    const c = ag.projects.find(c => c.id === s.project), p = projects.projects.find(p => p.id === c?.project_id);
    if (c && p) rows.push({page:'as', sid:s.id, pid:p.id, updated:+s.updated||0, agent:s.agent, name:s.title || L(['新会话','New chat']), pn:p.name, title:p.name + ' · ' + s.title, key:resumeKey('asDraft:' + s.id)});
  }
  for (const row of rows) {
    row.scope = scope; row.generation = generation;
    try { row.position = JSON.parse(localStorage[row.key + ':position'] || 'null'); } catch {}
    row.draft = !!chatDraft(row.key) || !!localStorage[row.key+':media'];
  }
  return {ag, projects, rows:rows.sort((a,b) => b.draft-a.draft || (b.position?.at||0)-(a.position?.at||0) || (b.updated||0)-(a.updated||0))};
}
function dsSameRoom(r,j) {
  if (r.page==='bot') return j.room==='personal';
  return r.page==='as' && 'project:'+encodeURIComponent(r.pid)+':'+encodeURIComponent(r.sid)===j.room;
}
function resumeList() {
  if (!resumeData || !resumeAllowed()) return;
  const q = $('resumeQ').value.trim().toLowerCase();
  const rows = resumeData.rows.filter(r => r.title.toLowerCase().includes(q));
  $('resumeRows').replaceChildren(...rows.map(r => {
    const b = document.createElement('button');
    const status = chatPendingRows(r.key).length ? L(['待核对','Check delivery']) : r.draft ? L(['继续写','Draft']) : '';
    const at=r.position?.at||r.updated;
    b.innerHTML=`${r.page==='bot'?nutMark(20):agMark(r.agent,20)}<span><strong translate="no">${esc(r.name||r.title)}</strong><em translate="no">${esc([r.pn,at&&fmtAgo(at<1e11?at:at/1000)].filter(Boolean).join(' · '))}</em></span><small>${status} ${ndsIcon('next')}</small>`;
    b.onclick = () => resumeGo({...r.position,...r});
    if(!r.key)return b;
    const row=document.createElement('div');
    row.className='nds-resume-row';row.append(b);
    const note=chatDraft(r.key);
    if(r.draft&&typeof note==='string'&&note.trim()){
      const label=document.createElement('em');label.translate=false;label.textContent=note.trim().slice(0,90);b.querySelector('strong').parentElement.append(label);
    }
    return row;
  }));
  if (!rows.length) $('resumeRows').innerHTML = dsNone('search',W('没有匹配的会话','No matching conversations'),'',`<button type="button" class="ghost-pill" onclick="$('resumeDialog').close();kpOpen()">${W('搜索全部','Search all')}</button>`);
}
async function resumeShow() {
  const seq = ++resumeSeq;
  resumeData = null;
  $('resumeTitle').textContent = L(['接着做','Resume']);
  $('resumeClose').ariaLabel = L(['关闭','Close']);
  $('resumeQ').placeholder = L(['搜索项目和会话','Search projects and chats']);
  $('resumeQ').value = resumeShow.query || '';
  $('resumeQ').oninput = () => { resumeShow.query = $('resumeQ').value; resumeList(); };
  $('resumeRows').innerHTML = tmLoadingState();
  if (!$('resumeDialog').open) $('resumeDialog').showModal();
  $('resumeQ').focus(); $('resumeQ').select();
  try {
    const data = await resumeRead();
    if (seq !== resumeSeq || !$('resumeDialog').open) return;
    resumeData = data; resumeList();
  } catch (e) { if (seq === resumeSeq && $('resumeDialog').open) $('resumeRows').innerHTML = errBar('', e.message, 'resumeShow()'); }
}
$('resumeDialog').addEventListener('close',()=>{
  if($('resumeDialog').open)return;
  resumeData=null;
  $('resumeQ').oninput=null;$('resumeQ').value='';$('resumeRows').replaceChildren();
});
function resumeReturn() { return resumeGo(resumeStack.at(-1), true); }
async function resumeGo(x, back = false, home = false) {
  const seq = ++resumeSeq;
  try {
    if (!x) return;
    const data = await resumeRead(x.sid);
    if (seq !== resumeSeq || (home ? view !== 'ov' : !back && !$('resumeDialog').open)) return;
    if (x.scope !== teamPageScope.namespace || x.generation !== teamPageGeneration ||
        (x.page === 'as' && !data.rows.some(r => r.sid === x.sid && r.pid === x.pid))) {
      if (back) resumeStack.pop();
      throw new Error(L(['当前无法访问该会话','Conversation unavailable']));
    }
    $('resumeDialog').close();
    if (back) resumeStack.pop();
    else resumeSave(true);
    resumeRestoring = true;
    if (x.page === 'as') {
      ses.ag = agData = data.ag; pj = data.projects;
      asOpen(x.pid, x.sid);
    } else if (x.page === 'bot') { tab('bot'); btTabSet(x.section); }
    else if (x.sub === 'mail' && !mbB) tkMail();   // 重开应用后简报还没读，直接进会写成「暂无邮件简报」
    else { nw.sub = x.sub; tab('ov'); }
    resumePending = x.page === 'ov' ? null : x;
    resumeRestore();
  } catch (e) { toast(e.message); }
  finally { resumeRestoring = false; }
}
const resumeTemporary = 'local-' + Date.now();
function resumeKey(key) {
  if (smp) return 'sample:' + key;
  return 'chat:' + (teamPageScope?.namespace || resumeTemporary) + ':' + key;
}
window.addEventListener('pagehide', () => resumeSave());
// 全局的 home 数据在 nwTop 里被同名的局部变量（是否在首页）挡住，单独取
function nwTop() { ndsPage(view === 'ov' && !nw.sub && $('demoHome').hidden); }
// 等你拍板：一行 = 项目色块 + 标题；点标题打开它，能一下办掉的右边有一个勾（ok = 打开，no = 办掉，p = 项目名）
function nwNods() {
  if (!fuData) return [];
  const out = [], push = (t, s, ok, no, p = '') => out.push({ t, s, ok, no, p });
  const g = fuGroups(fuData.items || []), h = fuHero(), hid = h?.x.id, not = i => i.id !== hid;
  const pn = i => pcPjName(i?.project_id);
  // AI 提的决定排最前：一次回答，挡住的几件事一起往下走
  for (const d of home?.decisions || []) push(d.question, [d.blocked?.length ? L([`挡住 ${d.blocked.length} 件`, `blocks ${d.blocked.length}`]) : '', d.status === 'deferred' ? L(['到点提醒', 'reminder due']) : ''].filter(Boolean).join(' · '), [L(['决定', 'Decide']), `dcOpen(${d.id})`], null, d.project);
  for (const a of home?.agent_asks || []) push(a.sum, a.who, [L(['打开会话', 'Open']), `asOpen(${a.project_id ?? 'null'},${jsq(a.session)})`], null, pcPjName(a.project_id));
  for (const j of nwJobs().list) push(j.title, dsWord(j.state), [L(['处理', 'Review']), `dsJobGo({id:${jsq(j.id)},room:${jsq(j.room)}})`]);
  if (nwJobs().pending) push(L([`${nw.jobs.pending} 个接单请求`, `${nw.jobs.pending} job requests`]), '', [L(['查看', 'View']), 'dsJobGo()']);
  for (const a of (home?.approvals || []).filter(a => !fromDevice(a))) {
    let host = a.payload?.url || ''; try { host = new URL(host).host; } catch { }
    const t = a.action === 'pi_native' ? L(['批准工具：', 'Approve tool: ']) + (a.payload?.toolName || '') : a.action === 'pi_script' ? L(['批准脚本：', 'Approve script: ']) + (a.payload?.script || '')
      : a.action === 'visit' ? L(['AI 请求查看 ', 'AI asks you to look at ']) + host : (apAccess(a) || L(['AI 的申请', 'AI request'])).replace(/<[^>]+>/g, '');
    push(t, a.payload?.reason || a.reason || '', [L(['处理', 'Review']), `apAsk(${a.id},this)`], null, a.action === 'schedule' ? agPj(a.payload?.project_id) : '');
  }
  // AI 交回的结果：点标题看经过、可以退回；勾 = 认可
  for (const a of (home?.approvals || []).filter(a => a.action === 'hand_back')) { const v = a.payload || {};
    push(v.title || '', [byName(v.by), v.summary].filter(Boolean).join(' · '), [L(['查看', 'View']), `apAsk(${a.id},this)`], [L(['已处理', 'Done']), `apDecide(${a.id},true,this)`], pn(fuFind(v.item))); }
  for (const it of g.chk) { const e = fuEv(it) || {};
    push(it.title, e.applied === 1 ? L([`${wkSt(e.to_status)} · 待核实`, `${wkSt(e.to_status)} · to verify`]) : `${wkSt(e.from_status || it.status)} → ${wkSt(e.to_status)}`, [L(['核对', 'Check']), `fuCheck(fuData.items.filter(x=>x.id===${it.id}))`], null, pn(it)); }
  for (const c of home?.kb_conflicts || []) push(c.title, (c.relation === 'contradict' ? L(['另一说：', 'Other view: ']) : L(['拟取代：', 'Would replace: '])) + (c.target_title || ''), [L(['查看', 'View']), `kbGoClaim(${c.topic_id},${c.id})`]);
  for (const t of (home?.things_pending || []).filter(t => !t.new)) { const al = (t.aliases || []).filter(a => a !== t.name);
    push(L(['合并事物：', 'Merge: ']) + t.name, al.length ? L(['也写作 ', 'aka ']) + al.join(W('、', ', ')) : '', [L(['确认', 'Confirm']), `tgGo(${t.id})`]); }
  for (const d of home?.work?.drafts || []) push(L([`周报草稿：${d.name}`, `Report draft: ${d.name}`]), '', [L(['打开', 'Open']), `wkOutOpen(${d.id})`], null, d.name);
  // 伙伴需求、其他设备、团队待办：行是各自模块画的，这里合成一行带数，点开在「等你拍板」里逐条办
  const other = home ? ptRows().length + (home.approvals || []).filter(a => fromDevice(a) && a.action !== 'partner_ask' && a.action !== 'hand_back' && !TM_AP.includes(a.action)).length + tmTodoGroups().reduce((n, x) => n + x[1].length, 0) : 0;
  if (other) { push(L([`其他待处理 ${other} 件`, `${other} other items`]), L(['伙伴、其他设备与团队', 'Partners, devices and team']), [L(['查看', 'View']), `nwSubGo('today','judge')`]); out.at(-1).n = other; }
  for (const m of mb?.awaiting || []) push(m.subject || L(['（无主题）', '(no subject)']), [m.from_name, mbAge(m.at)].filter(Boolean).join(' · '), [L(['打开邮件', 'Open mail']), `mbOpenMail(${jsq(m.id)})`], [L(['不用回', 'No reply']), `mbDismiss(${jsq(m.id)})`]);
  const open = i => [L(['打开', 'Open']), `fuCard(${i.id})`], done = i => [L(['完成', 'Done']), `fuSet(${i.id},{status:'${i.kind === 'need' ? 'delivered' : 'done'}'})`];
  if (h) push(h.x.title, h.why || '', open(h.x), null, h.pn);
  for (const i of g.off.filter(not)) { const e = fuPend(i); push(i.title, L([`${fuMd(e.msg_ts)} 群里说`, `in chat ${fuMd(e.msg_ts)}`]) + (e?.quote ? W('：「', ': “') + e.quote + W('」', '”') : ''), open(i), null, pn(i)); }
  for (const i of g.due.filter(i => not(i) && !tdLate(i))) push(i.title, fuDue(i.due)[0], open(i), done(i), pn(i));
  for (const c of fuData.at || []) for (const m of c.list.filter(m => !m.re)) push(m.text || '', [m.who, c.name].filter(Boolean).join(' · '), [L(['去群里', 'Open chat']), `wxGoto(${jsq(c.chat_id)},${m.ts},${jsq((m.text || '').slice(0, 20))})`]);
  for (const i of g.mine.filter(not)) { const d = Math.floor((Date.now() / 1000 - i.created) / 86400); push(i.title, d ? L([`承诺后 ${d} 天`, `promised ${d}d ago`]) : L(['今天承诺', 'promised today']), open(i), done(i), pn(i)); }
  return out;
}
