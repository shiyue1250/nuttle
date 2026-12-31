// ── AI 会话页：标题切换项目和会话；保留消息、图片、批准、终端与停止 ──
const ses = { pid: null, sid: null, crew: null, pane: null, ag: null, hist: null, imgs: [], t: 0, conn: '', agent: '', item: null, mode: 'chat', xt: null, model: null, effort: null };
function asOpen(pid, sid) {
  const same = !!sid && ses.sid === sid && !ses.crew;   // 从别的页回到同一个会话：画面原样留着，不清空重取
  if (!same) {
    if (view === 'as' && !resumeRestoring) { resumeSave(true); resumePending = null; ++resumeSeq; }
    ses.xt?.close(); ses.mode = 'chat'; ses.lim = 400; ses.pane = null;
    asStash();
  }
  const old = sid && asSeen.get(asSeenKey(sid));   // 看过的先画出来，停在走之前看的那一段；asLoad 再取新的
  ses.crew = null; ses.pid = pid; ses.sid = sid; if (!same) ses.hist = old?.hist || null; if (old?.crew) crew = old.crew; asNow(); tab('as');
  if (old) crewLoad();
  if (!resumePending && !same) feedTo($('asFeed'), old?.y);
}
// 换会话 / 换项目：手头有会话清单就立刻按新的画（对话区先空着，记录到了再填），不让上一个会话的画面留着
function asNow() { if ((ses.ag ||= agData) && pj && (!ses.sid || ses.ag.sessions.some(s => s.id === ses.sid))) asRender(); else put($('asMain'), tmLoadingState()); }
function asBack() { ses.pid > 0 ? wkGo(ses.pid) : tab('pj'); }
function piIdentityChanged(){ses.previous=null;sdkReset();const current=ses.ag?.sessions?.find(s=>s.id===ses.sid);if(current?.agent==='pi'||(!ses.sid&&ses.agent==='pi')){clearTimeout(ses.t);ses.sid=null;ses.hist=null;ses.ag=null;ses.imgs=[];if($('asMain'))put($('asMain'),'');}pjAi=null;}
async function asLoad() {
  const sample = smp, generation=teamPageGeneration, sid = ses.sid, at = crewHere();
  clearTimeout(ses.t);
  if (view !== 'as') { ses.xt?.close(); return; }
  if (!$('asMain').firstElementChild) asNow();   // 直接落在这一页（重新载入）：先写「读取中」，没读到时换成原因
  if (ses.crew) crewLoad();   // 和会话清单同时取，不排队
  let why = '';
  const bad = e => { why = e.message; }, [ag, h] = await Promise.all([req('/api/agent' + (ses.sid ? '?sid=' + ses.sid : '')).catch(bad), ses.sid ? req('/api/agent/session?id=' + ses.sid + '&limit=' + (ses.lim || 400)).catch(bad) : null]);
  await asSettled();
  if (!ag && view === 'as' && at === crewHere()) ses.t = setTimeout(asLoad, 10000);   // 这一次没读到：画面留着，过会儿再取
  if (!ag || view !== 'as'||generation!==teamPageGeneration || sample !== smp || at !== crewHere()) return;   // 取的路上换了会话：这份是上一个会话的，不用
  ses.ag = agSet(ag);
  const first = !ses.hist;
  ses.hist = h || (sid && ses.hist) || null; ses.bad = why;
  if (!pj) await req('/api/projects').then(r => { if (sample === smp && generation === teamPageGeneration) pj = r; }).catch(() => {});
  if (view !== 'as' || generation !== teamPageGeneration || sample !== smp || at !== crewHere()) return;
  asRender();
  if (!ses.crew && (first || crew.sid !== sid)) crewLoad();
  if (first && h && !calm.matches) $('asFeed')?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: motion('--t-fast'), easing: motion('--ease') });   // 换了会话：记录到了淡入一次
  const live = ag.sessions.some(s => (s.st === 'running' || s.st === 'waiting') && asConns().some(c => c.id === s.project));
  ses.t = setTimeout(asLoad, live ? 2500 : 10000);
}
// 这个项目接的目录（开发连接器）
const asConns = () => (ses.ag?.projects || []).filter(c => ses.pid == null || c.project_id === ses.pid);
const AS_LV = { all: ['完全访问', 'Full access'], edits: ['自动编辑', 'Auto edit'], ask: ['逐项批准', 'Approve each'] };
function asRender() {
  const conns = asConns(), cid = new Set(conns.map(c => c.id)), p = (pj?.projects || []).find(x => x.id === ses.pid);
  const ss = ses.ag.sessions.filter(s => cid.has(s.project)), s = ss.find(x => x.id === ses.sid);
  const c = conns.find(x => x.id === (s?.project || ses.conn)) || conns[0];
  // 标题栏：项目（点了回项目页）/ 标题；右边是小组（再点一下回来）和低频动作
  put($('asBack'), `<span translate="no">${esc(p?.name || L(['项目', 'Projects']))}</span>`); $('asBack').title = c?.dir || '';
  if (ses.sid && !s) {
    ses.xt?.close(); ses.hist = ses.pane = null; resumePending = null;
    $('asTitle').textContent = L(['当前无法访问该会话','Conversation unavailable']);
    put($('asMks'), ''); put($('asR'), ''); asPane();
    return put($('asMain'), dsNone('lock', $('asTitle').textContent));
  }
  if (ses.mode === 'term' && !s?.term) ses.mode = 'chat';   // 终端退出了：回到聊天
  $('asTitle').textContent = $('asTitle').title = ses.crew ? L(['小组', 'Group']) : s ? s.title : L(['新会话', 'New chat']);
  const gid = ses.crew || (crew.sid === ses.sid && crew.groups[crew.g]?.project) || ses.pid, grp = (ses.ag.crews || []).find(x => x.project === gid);
  put($('asMks'), ses.crew || s && grp?.n > 1 ? `<button type="button" id="asCrew" aria-pressed="${!!ses.crew}" onclick="${ses.crew ? 'crewBack()' : `crewOpen(${gid})`}" title="${ses.crew ? L(['回到会话', 'Back to chat']) : L(['小组', 'Group'])}" aria-label="${ses.crew ? L(['回到会话', 'Back to chat']) : L(['小组', 'Group'])}">${[...new Set(crew.groups[crew.g]?.project === gid ? crew.groups[crew.g].members.map(x => x.agent) : grp?.agents || [])].slice(0, 3).map(a => `<i>${agMark(a, 14)}</i>`).join('')}<span>${L(['小组', 'Group'])}</span>${!ses.crew && grp && crewFresh(grp) ? crewDot() : ''}</button>` : '');
  const it = (run, t, cls = '') => `<button type="button" class="ghost${cls}" onclick="${run}">${t}</button>`, rule = ses.pid != null ? it(`pjRuleOpen(${ses.pid})`, W('项目规则', 'Project rules')) : '', D = `this.closest('details')`;
  put($('asR'), (s && !ses.crew && ses.mode !== 'chat' ? `<button type="button" onclick="ses.mode='chat';asRender()">${L(['回到聊天', 'Back to chat'])}</button>` : '')
    + (ses.crew ? (ses.pane ? '' : `<button type="button" onclick="asPaneGo({k:'mem'})">${ndsIcon('users')}${L(['成员', 'Members'])}<span class="num">${crew.groups[0]?.members.length || ''}</span></button>`) + agMore(rule) : s ? (ses.mode === 'chat' ? `<button type="button" id="asCf" onclick="asPaneGo({k:'cf',id:ses.sid})" title="${L(['图片与文件', 'Media and files'])}" aria-label="${L(['图片与文件', 'Media and files'])}">${ndsIcon('image')}</button>` : '') + agMore(it(`agRenameSession(${jsq(s.id)}, ${jsq(s.title)}, ${D})`, W('改名', 'Rename')) + rule
      + (dsContext('as') ? it(`dsOpen('as','search')`, W('查找会话内容', 'Find in conversation')) + it(`dsOpen('as','history')`, W('协作记录', 'Activity')) : '')
      + (ses.mode === 'chat' ? it(`ses.mode='${s.term ? 'term' : 'log'}';asRender()`, L(['终端', 'Terminal'])) : '')
      + (s.agent === 'pi' ? it(`sdkOpen(${jsq(s.id)})`, W('Pi 会话设置', 'Pi chat settings')) : s.resumable ? it(`agHandoff(${jsq(s.id)})`, W('在外部终端打开', 'Open in an external terminal')) : '')
      + it(`agDelSession(${jsq(s.id)}, ${D})`, W('删除', 'Delete'), ' danger-t')) : ''));
  asPane();
  if (ses.mode === 'term' && s) return asTermView(s);
  // 终端页默认是只读执行记录（NDS 30 threads）：这段会话里跑过的命令和在终端里的时段；实时终端算高级，单独打开
  if (ses.mode === 'log' && s) {
    const canTerm = s.resumable && (s.agent === 'claude' || s.agent === 'codex');
    const rows = (ses.hist?.events || []).filter(e => e.kind === 'term' || (e.kind === 'tool' && /^(Bash|exec|shell|command|PowerShell)/i.test(e.tool?.name || '')));
    const hm = thTime;
    return put($('asMain'), `<div class="bc-feed"><pre class="as-log" translate="no">${rows.length ? rows.map(e => e.kind === 'term' ? `${hm(e.tool?.start || e.at)}　${L(['在终端里工作', 'Worked in the terminal'])}${(e.tool?.files || []).length ? ' · ' + e.tool.files.map(f => f.split(/[\\/]/).pop()).join(W('、', ', ')) : ''}` : `${hm(e.at)}　${e.tool?.ok === false ? '✗ ' : ''}${e.tool?.sum || e.tool?.name || ''}`).map(esc).join('\n') : esc(L(['本会话暂无命令记录', 'No commands in this chat yet']))}</pre></div>
      <div class="as-foot"><div class="as-line"><span>${L(['只读执行记录', 'Read-only run record'])}</span><button type="button" class="bt" onclick="asTerm()"${canTerm ? '' : ' disabled'} title="${canTerm ? '' : L(['发送首条消息后才能打开', 'Say something in chat first'])}">${L(['打开实时终端（高级）', 'Open live terminal (advanced)'])}</button></div></div>`);
  }
  if ($('asMain').querySelector('details.more[open]')) return;   // 菜单开着时轮询不重画（时间字样一变就整块重写，菜单会被关掉）
  if (!conns.length) return put($('asMain'), dsNone('folder', L(['暂无工作目录', 'No folder yet']), L(['接入目录后，AI 在其中工作', 'The AI works inside the folder you attach']), `<button class="btn-ok" onclick="pjAttach(${ses.pid})">${L(['接入目录', 'Attach a folder'])}</button>`));
  const keep = $('asTx')?.value || '', focus = document.activeElement?.id === 'asTx';
  ses.conn = c.id;
  const destination = CHAT.as.dk();
  if (asRender.imageKey !== destination) {
    if (asRender.imageKey && ses.imgs.length) resumeImages.set(asRender.imageKey, ses.imgs);
    ses.imgs = resumeImages.get(destination) || [];
    resumeImages.delete(destination);
    asRender.imageKey = destination;
    mediaLoad('as');
  }
  if (!s&&!ses.crew&&!c.agents.length)return put($('asMain'),dsNone('bot',L(['没有可用的 AI','No AI is ready']),L(['安装 Claude Code 或 Codex，或准备 Pi 执行组件','Install Claude Code or Codex, or prepare Pi']),`<button class="btn-ok" onclick="pjAiOpen(true)">${L(['检查本机 AI','Check agents'])}</button>`));
  if (!c.agents.includes(ses.agent)) ses.agent = [localStorage.asAgent, 'pi', c.agents[0]].find(x => c.agents.includes(x));   // 上次选的那家
  const a = s?.agent || ses.agent, asks = s ? ses.ag.asks.filter(x => x.session === s.id) : [], ask = asks[0], evs = ses.hist?.events || [];
  const feed = ses.crew ? crewFeed() : s ? (evs.length >= (ses.lim || 400) ? `<button type="button" class="mini bc-earlier" onclick="ses.lim=(ses.lim||400)+400;asLoad()">${L(['更早的对话', 'Earlier messages'])}</button>` : '') + (f => !ses.hist && ses.bad ? dsErr(ses.bad, 'asLoad()') : f || (ses.hist ? '' : tmLoadingState()))(asFeed(evs, s.st === 'running' || !!ses.sending, s.bg, a)) : asNewHtml(p, conns, c);
  const body = f => `<div class="bc-feed" id="asFeed" onscroll="feedFit(this)">${feed}</div><div class="as-foot${ask ? ' ask' : ''}">${f}</div>`;
  if (s?.term) return put($('asMain'), body(`<div class="as-line"><span>${L(['终端仍在运行，退出后可在此继续对话', 'The terminal is still open; come back here when it exits'])}</span><button type="button" class="bt pri" onclick="asTerm()">${L(['回到终端', 'Back to terminal'])}</button></div>`));
  const busy = !!s && (s.st === 'running' || s.st === 'waiting');
  const ph = ses.crew ? crewPh() : ask ? { question: L(['或者自己写', 'Or write your own']), plan: L(['继续规划，写下意见', 'Keep planning: add your notes']) }[ask.kind] || L(['拒绝，并告诉它怎么做', 'Deny and say what to do instead'])
    : busy ? L(['追加一句', 'Add a note']) : s && p?.name ? L([`继续聊聊「${p.name}」…`, `Continue “${p.name}”…`]) : a === 'pi' ? L(['问囤囤鼠', 'Ask Nuttle']) : L(['问 ', 'Ask ']) + agName(a);
  // 要你拿主意的、正在做的待办，和输入框放在同一处：问题卡下面直接写自己的答复
  feedPut($('asMain'), body((ses.crew ? '' : ask ? asAskHtml(ask, asks.length) : planBar(asFeed.plan, true))
    + chatIn({ k: 'as', tx: 'asTx', file: 'asFile', ph: esc(ph), att: asAttHtml(), slim: !!ask, fresh: !s && !ses.crew, tools: ses.crew ? '' : asScopeChip() + asMdl(s) + asUse(a, s),
      busy: !ses.crew && busy, send: 'asSend()', stop: `agStop(${jsq(s?.id)})`, note: ses.crew && !crew.to.size ? L(['记下', 'Note']) : '' })), 'asTx', crewHere() || '');
  const dk = CHAT.as.dk();   // 换了会话：输入框换成那个会话没发出去的字
  if (asRender.dk !== dk) { asRender.dk = dk; $('asTx').value = ses.sending === dk ? localStorage[dk] || '' : chatDraft(dk); } else if ($('asTx').value !== keep) $('asTx').value = keep;
  if (focus && view === 'as') $('asTx').focus();
  if (ses.crew && focus && crewAtQ !== null) crewAtOpen(crewAtQ);   // 轮询重画了输入区：@ 清单接着开
  dsRefresh('as');
  resumeRestore();
}
// 新会话：正中选项目（点开能换）和用哪家 AI；模型、思考强度、权限在输入框的模型菜单里
function asNewHtml(p, conns, c) {
  const has = new Set(ses.ag.projects.map(x => x.project_id)), ps = (pj?.projects || []).filter(x => has.has(x.id));
  return `<div class="as-empty"><details class="more nw-pj"><summary>${ndsIcon('folder')}<b translate="no">${esc(p?.name || L(['选择项目', 'Choose a project']))}</b>${ndsIcon('down')}</summary><div class="more-pop">${ps.map(x => `<button type="button" class="ghost${x.id === ses.pid ? ' act' : ''}" onclick="this.closest('details').open=false;asOpen(${x.id},null);$('asTx')?.focus()" translate="no"><span>${esc(x.name)}</span>${x.id === ses.pid ? ndsIcon('check') : ''}</button>`).join('')}</div></details>`
    + (conns.length > 1 ? `<nt-select class="mini" onchange="ses.conn=this.value;asRender()">${conns.map(x => `<option value="${x.id}"${x.id === c.id ? ' selected' : ''}>${esc(pjShort(x.dir))}</option>`).join('')}</nt-select>` : '')
    + (c.agents.length > 1 ? `<div class="nw-ai" role="radiogroup" aria-label="AI">${c.agents.map(x => `<button type="button" role="radio" aria-checked="${x === ses.agent}" onclick="asAgent(${jsq(x)})" title="${esc(agName(x))}" translate="no">${agMark(x, 18)}<span>${esc(agShort(x))}</span></button>`).join('')}</div>` : '') + '</div>';
}
// 对话旁边那一栏：一轮的步骤、一份成品、小组成员。窗口够宽时占右边，窄时盖在对话上；再点一次、点 ×、按 Esc 都是收起
function asPaneGo(p) {
  const o = ses.pane, f = $('asFeed'), el = document.activeElement?.closest('#asFeed [data-pane]'), y = el?.getBoundingClientRect().top, end = !!f && f.scrollHeight - f.scrollTop - f.clientHeight < 60;
  ses.pane = p && o && o.k === p.k && o.id === p.id ? null : p;
  if (ses.crew) { localStorage.crewPane = ses.pane ? 1 : 0; asRender(); } else asPane();   // 小组的成员栏：收起过就一直收着
  // 对话变窄会多折几行：原来在最底下的仍停在最底下，不然点的那一行留在原处
  if (f) f.scrollTop = end ? f.scrollHeight : f.scrollTop + (el ? el.getBoundingClientRect().top - y : 0);
}
function asPane() {
  const el = $('asPane'), p = ses.mode === 'chat' ? ses.pane : null, g = crew.groups[crew.g];
  const v = !p ? null : p.k === 'steps' ? asSteps(p.id) : p.k === 'pc' ? asPiece(p.id) : p.k === 'cf' ? cfPane('as')
    : (g || ses.crew) && { t: L(['成员', 'Members']), n: g?.members.length, act: g && `<button type="button" class="bt" onclick="crewAdd(this)">＋ ${L(['拉进', 'Add'])}</button>`, h: g ? crewMemHtml(g) : '' };
  const b = el.querySelector('.as-pb'), key = v ? p.k + p.id : '', same = !!b && el._key === key, y = same ? b.scrollTop : 0, end = same && b.scrollHeight - b.scrollTop - b.clientHeight < 40;
  $('asLay').classList.toggle('with-pane', !!v); $('asLay').dataset.pane = v ? p.k : ''; el.hidden = !v; el._key = key;
  put(el, v ? paneHd(v.t, v.n, v.act, 'asPaneGo()') + `<div class="as-pb">${v.h}</div>` : '');
  if (v) { const n = el.querySelector('.as-pb'); n.scrollTop = v.live && (!same || end) ? n.scrollHeight : y; }
  if (p?.k === 'cf') cfAfter(el, 'as');
  $('asCf')?.setAttribute('aria-expanded', String(p?.k === 'cf'));
  document.querySelectorAll('#asFeed [data-pane]').forEach(x => x.setAttribute('aria-expanded', String(x.dataset.pane === key)));
}
// 一步 → [工具名, 一句话]：去掉接口前缀、说明里重复的工具名和开头的 cd
function stepOf(x) {
  const raw = String(x.name || ''), name = raw.replace(/^mcp__/, '').replace(/__/g, ' · ');
  let sum = String(x.sum || '').trim();
  if (raw && sum.startsWith(raw)) sum = sum.slice(raw.length).trim();
  return [name, sum.replace(/^((?:运行|执行|Run)\s+)?cd\s+(?:"[^"]*"|'[^']*'|[^\s;&]+)\s*(?:&&|;)\s*/i, '$1')];
}
// 这一步用的是囤囤鼠的哪个工具：Claude 写在 name 里带前缀，Codex 和 Gemini 写在 sum 里，Pi 就是名字本身
const nutTool = x => (String(x.name || '').match(/^(?:mcp__nuttle|nuttle)__(\w+)/) || String(x.sum || '').match(/^(?:nuttle|MCP Tool) (\w+)/) || [, x.name || ''])[1];
console.assert([{ name: 'mcp__nuttle__set_work_item' }, { name: 'mcp', sum: 'nuttle set_work_item' }, { name: 'execute', sum: 'MCP Tool set_work_item' }, { name: 'set_work_item' }].every(x => nutTool(x) === 'set_work_item') && nutTool({ name: 'Bash', sum: 'grep set_work_item' }) === 'Bash', 'nutTool');
// 长的、分段的、问你的，是要人读的话；其余短句是干活时的自言自语，和步骤放在一起
const asLong = t => t.length > 160 || /\n\s*\n|^\s*([-*#|>]|\d+[.、)])/m.test(t) || /[?？]\s*$/.test(t);
console.assert(stepOf({ name: 'Bash', sum: '运行 cd "D:/a b" && ls' })[1] === '运行 ls' && stepOf({ name: 'mcp__x__find', sum: 'mcp__x__find {}' }).join() === 'x · find,{}' && asLong('要继续吗？') && !asLong('先看一下文件。'), 'stepOf / asLong');
// 连着几步一模一样（同一个工具、同一句话、同样的结果）并成一行，名字后写 ×N
const stepRuns = list => list.reduce((a, h) => { a.at(-1)?.[0] === h ? a.at(-1)[1]++ : a.push([h, 1]); return a; }, []).map(([h, n]) => n > 1 ? h.replace('</b>', ` ×${n}</b>`) : h).join('');
console.assert(stepRuns(['<b>a</b>', '<b>a</b>', '<b>b</b>', '<b>a</b>']) === '<b>a ×2</b><b>b</b><b>a</b>', 'stepRuns');
const AS_END = ['me', 'done', 'stopped', 'error'];
function asSteps(id) {
  const evs = ses.hist?.events || [], i = evs.findIndex(e => e.id == id), rows = [];
  if (i < 0) return null;
  let last = null, n = 0, live = true;
  for (const e of evs.slice(i)) {
    if (e !== evs[i] && AS_END.includes(e.kind)) { live = false; break; }
    if (e.kind === 'text') { if (asLong(e.text || '')) last = null; else rows.push(last = { t: e.text }); }
    if (e.kind === 'tool') { n++; rows.push(e.tool || {}); }
  }
  return { t: L(['步骤', 'Steps']), n, live, h: stepRuns(rows.filter(x => x !== last).map(x => {   // 这一轮最后那句话对话里已经有了
    if (x.t != null) return `<p translate="no">${esc(x.t)}</p>`;
    const [name, sum] = stepOf(x);
    return `<div class="${x.ok === false ? 'bad' : ''}"><i aria-hidden="true">${x.ok === false ? '✗' : '✓'}</i><b translate="no">${esc(name)}</b><span translate="no">${esc(sum)}</span></div>`;
  })) };
}
// 旁边看一份成品：正文用成品页「预览」同一套转换；要改就整页打开。会话有了新内容就再取一遍（AI 可能刚改过它），取到之前照旧摆着
function asPiece(id) {
  const at = ses.hist?.events?.at(-1)?.id;
  let d = asPiece.d;
  if (d?.id !== id || d.at !== at && !d.busy) {
    d = asPiece.d = { ...(d?.id === id && d), id, at, busy: true, err: '' };
    Promise.all([req('/api/pieces/one?id=' + id), req(`/api/pieces/export?id=${id}&fmt=wechat&pv=1`)]).then(([c, x]) => Object.assign(d, { c, x }), e => { d.err = e.message; }).finally(() => { d.busy = false; if (ses.pane?.id === id && view === 'as') asPane(); });
  }
  return { t: d.c?.title || L(['成品', 'Output']), act: `<button type="button" class="bt" onclick="pcGo(${id})">${L(['整页打开', 'Open full page'])}</button>`,
    h: d.c ? pcKitView(d.c) + `<div class="pc-pv" translate="no">${d.x.text}</div>` : d.err ? dsErr(d.err, 'asPiece.d=null;asPane()') : tmLoadingState() };
}
// 输入框里只有一个模型按钮：模型、思考强度、权限都在这一处；用量在它右边。没选过显示电脑上的默认；已有会话改了下一句生效，新会话随第一句带上
function asMdl(s) {
  const a = s?.agent || ses.agent, o = ses.ag.agents?.find(x => x.id === a) || {}, conns = asConns(), c = conns.find(x => x.id === (s?.project || ses.conn)) || conns[0];
  const all = o.models || [], cm = (s ? s.model : ses.model) ?? o.defModel, m = all.find(x => x.id === cm), ce = (s ? s.effort : ses.effort) ?? (a === 'pi' ? m?.defaultEffort : null) ?? o.defEffort;
  // Antigravity 把强度写在模型名里（「… (High)」）：拆成模型和强度两处选，选的仍是那个模型编号
  const cut = x => { const r = String(x?.name || '').match(/^(.*) \((Low|Medium|High|XHigh|Max)\)$/); return r ? [r[1], r[2]] : [String(x?.name || ''), '']; }, [mn, ml] = cut(m);
  const lv = a === 'pi' ? bcEffortName(ce) : ce;
  const efs = ml ? all.filter(x => cut(x)[0] === mn).map(x => [`asSet('model',${jsq(x.id)})`, cut(x)[1], x.id === cm, x.available === false]) : ((a === 'pi' ? m?.efforts : o.efforts) || []).map(e => [`asSet('effort',${jsq(e)})`, a === 'pi' ? bcEffortName(e) : e, e === ce]);
  const row = ([run, t, on, off]) => `<button type="button" class="ghost${on ? ' act' : ''}" aria-pressed="${!!on}" onclick="${run}"${off ? ' disabled' : ''} translate="no"><span>${esc(t)}</span>${on ? ndsIcon('check') : ''}</button>`;
  const seg = (t, list) => list.length ? `<div class="gh">${t}</div><div class="efs">${list.map(([run, t, on, off]) => `<button type="button" aria-pressed="${!!on}" onclick="${run}"${off ? ' disabled' : ''} translate="no">${esc(t)}</button>`).join('')}</div>` : '';
  return `<details class="more bc-mdl" id="asMdl" ontoggle="this.open||view!=='as'||asRender()"><summary translate="no"><span>${esc([mn || cm || agName(a), ml || lv].filter(Boolean).join(' · '))}</span>${ndsIcon('down')}</summary><div class="more-pop">`
    + (all.length ? `<div class="gh">${L(['模型', 'Model'])}</div><div class="mds">${[...new Set(all.map(x => cut(x)[0]))].map(n => { const l = all.filter(x => cut(x)[0] === n), x = l.find(x => cut(x)[1] === ml) || l[0]; return row([`asSet('model',${jsq(x.id)})`, n, n === mn, x.available === false]); }).join('')}</div>` : '')
    + seg(L(['思考强度', 'Effort']), efs) + seg(L(['权限', 'Access']), Object.entries(AS_LV).map(([k, t]) => [`asMode(${jsq(c.id)},'${k}')`, L(t), k === (c.mode || 'ask')])) + '</div></details>';
}
function asAgent(a) {
  ses.agent = localStorage.asAgent = a; ses.model = ses.effort = null;
  asRender(); $('asTx')?.focus();
}
async function asSet(k, v) {
  document.querySelectorAll('#asMain details.more[open]').forEach(d => d.open = false);
  if (!ses.sid) { ses[k] = v; if(k==='model'&&ses.agent==='pi')ses.effort='auto'; return asRender(); }
  const r = await postJ('/api/agent/set', { session: ses.sid, [k]: v }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  asLoad();
}
// 立即发送：打断正在做的这一轮，排着的话马上交进去
async function asSendNow(b) {
  b.disabled = true;
  await postJ('/api/agent/now', { session: ses.sid }).catch(e => { toast(e.message); b.disabled = false; });
}
// 对话：你说的在右；一轮里要读的话一段段列出，读文件、跑命令和干活时的短句收进旁边的「步骤」；待办、成品挂在最后那段回答下面
function asFeed(evs, live, bg, agent) {
  const out = [], hm = x => new Date(x * 1000).toTimeString().slice(0, 5);
  let T = null, stream = '', plan = null, day = null;
  // 还排着的那一句（最后一条排队提示，之后没有新的一轮开始）：旁边给「立即发送」
  const qAt = evs.findLastIndex(e => e.kind === 'queued'), qOn = qAt >= 0 && !evs.slice(qAt).some(e => ['done', 'stopped', 'error', 'unqueued'].includes(e.kind));
  const turn = e => T ||= { id: e?.id, at: 0, says: [], n: 0, now: '', pcs: new Map(), rules: new Set(), mem: 0, items: 0, sch: 0 };
  const date = at => { const k = fuDay0(new Date(at * 1000)) / 1000; if (k !== day) { day = k; out.push(`<div class="bt-day">${fuRel(k)}</div>`); } };
  // 画完一轮。e = 收尾的那条记录；on = 还在做：最后一段下面写正在做什么
  const draw = (e, on) => {
    if (stream) { turn(e).says.push({ text: stream }); stream = ''; }
    const t = T, pl = !on && e?.kind !== 'me' ? plan : null;   // 中途插一句话：待办接着算，不收
    T = null; if (pl) plan = null;
    if (!t && !on && !pl?.length) return;
    const { says = [], pcs = new Map(), rules = new Set(), n = 0, mem = 0, items = 0, sch = 0, at = 0, now = '', id } = t || {};
    const show = says.filter((b, i) => i === says.length - 1 || asLong(b.text));
    if (!show.length) { if (!on && !n && !pl?.length && !pcs.size) return; show.push({ text: '' }); }
    if (day == null && show[0].at) date(show[0].at);
    const go = (x, run) => ses.pid == null ? `<span>${x}</span>` : `<a role="button" tabindex="0" onclick="${run}(${ses.pid})" onkeydown="keyAct(event,this)">${x} ›</a>`;
    const note = [rules.size && go(L([`更新了规则文件 ${esc([...rules].join('、'))}`, `Updated rule file(s) ${esc([...rules].join(', '))}`]), 'pjRuleOpen'), mem && go(L([`提交了 ${mem} 条记忆，待你确认`, `Proposed ${mem} memor${mem > 1 ? 'ies' : 'y'} for you to confirm`]), 'pjRuleOpen'), items && go(L([`登记 / 推进了 ${items} 条事项`, `Added / moved ${items} items`]), 'wkGo'), sch && go(L(['申请了定时任务，待你批准', 'Asked for a schedule; awaiting your approval']), 'apSched')].filter(Boolean).join('');
    const step = n && id != null ? `<button type="button" data-pane="steps${id}" aria-expanded="${ses.pane?.k === 'steps' && ses.pane.id == id}" onclick="asPaneGo({k:'steps',id:${jsq(id)}})">${L([`${n} 步`, n > 1 ? `${n} steps` : '1 step'])}${at && e?.at && !on ? ' · ' + asSpan(e.at - at) : ''}</button>` : '';
    show.forEach((b, i) => {
      const last = i === show.length - 1;
      const tail = last ? planBar(pl) + asPcs([...pcs.values()], x => `asPaneGo({k:'pc',id:${x.id}})`, x => ` data-pane="pc${x.id}" aria-expanded="${ses.pane?.k === 'pc' && ses.pane.id === x.id}"`) + (note && `<div class="as-rule">${note}</div>`) : '';
      const foot = !last ? '' : on ? `<span class="as-on"><i class="sq run"></i><span class="cut" translate="no">${esc(bg?.length ? L(['后台任务运行中', 'Background task running']) + ' · ' + bg[0] + (bg.length > 1 ? ` +${bg.length - 1}` : '') : now || L(['正在囤…', 'Gathering…']))}</span></span>${step}` : (b.at ? `<time>${hm(b.at)}</time>` : '') + step;
      out.push(ndsAssistant('as', (b.text ? `<div class="bc-a" translate="no">${bcMd(b.text)}</div>` : '') + tail, b.id, { agent, same: i > 0, foot }));
    });
  };
  for (const e of evs) {
    if (e.kind === 'delta') { stream += e.text || ''; continue; }
    if (e.kind === 'text') { stream = ''; turn(e).says.push({ text: e.text || '', id: e.id, at: e.at }); continue; }
    if (e.kind === 'plan') { plan = e.tool?.items || []; continue; }
    if (e.kind === 'piece') { const m = turn(e).pcs, id = e.tool?.id; m.set(id, { ...e.tool, new: m.get(id)?.new || e.tool?.new }); continue; }
    if (e.kind === 'tool') {
      const t = turn(e), x = e.tool || {}, name = x.name || '';
      t.n++; t.now = stepOf(x).findLast(Boolean) || '';
      if (/^(Write|Edit|MultiEdit|edit|write|apply_patch|patch)/i.test(name)) { const f = (x.sum || '').match(/(CLAUDE\.md|AGENTS\.md|MEMORY\.md|memory[\\/][^\s"']+\.md)/i); if (f) t.rules.add(f[1]); }
      const own = nutTool(x);
      if (/^(suggest_memory|remember)$/.test(own)) t.mem++;
      if (own === 'set_work_item') t.items++;
      if (own === 'request_schedule') t.sch++;
      continue;
    }
    if (AS_END.includes(e.kind)) draw(e);
    if (e.kind === 'me') {
      if (e.at) date(e.at);
      // 小组消息、别的会话派的活、囤囤鼠的通知（待办收尾 / 接力）、定时任务也是以「人说的」送进会话的，不冒充人：通知是居中的一行；小组消息和回答一样排，头像、名字是发话的那个会话
      const crew = asCrewMsg(e), [t, pics] = asImgs(crew ? crew.text || '' : e.text);
      out.push(crew?.h ? (crew.list.length ? `<details class="bt-sys" data-ev="${e.id}"><summary>${crew.h} <span class="f-go">${L(['查看 ›', 'View ›'])}</span></summary><div translate="no">${crew.list.map(x => `<p>${esc(x)}</p>`).join('')}</div></details>` : `<div class="bt-sys" data-ev="${e.id}">${crew.h}</div>`)
        : crew ? `<div class="as-crew" data-ev="${e.id}" translate="no" role="button" tabindex="0" onclick="this.classList.toggle('open')" onkeydown="keyAct(event,this)"><i>${crew.agent ? agMark(crew.agent, 21) : ndsIcon('users')}</i><b><u>${esc(crew.from)}</u><small>${crew.job ? L(['派活', 'Assigned']) : L(['小组', 'Group'])}</small></b><span>${esc(t)}</span>${pics}</div>`
        : `<div class="bc-u" data-ev="${e.id}" translate="no">${esc(t)}${pics}</div>${e.cid ? `<div class="bc-from"><svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><rect x="7" y="2.5" width="10" height="19" rx="2.5"/><path d="M11 18h2"/></svg>${L(['手机', 'Phone'])}</div>` : ''}`);
      turn(e).at = e.at || 0;
    }
    else if (e.kind === 'error') out.push(`<div class="as-sys err">${esc(e.text || L(['出错了', 'Error']))}</div>`);
    else if (e.kind === 'stopped') out.push(`<div class="as-sys">${L(['已停', 'Stopped'])}</div>`);
    else if (e.kind === 'term') {
      const t = e.tool || {}, mins = Math.max(1, Math.round(((t.end || e.at) - (t.start || e.at)) / 60)), fs = (t.files || []).map(f => f.split(/[\\/]/).pop());
      out.push(`<details class="as-term"><summary><b>${L(['终端', 'Terminal'])}</b>${hm(t.start || e.at)}–${hm(t.end || e.at)} ${L([`在终端里做了 ${mins} 分钟`, `${mins} min in the terminal`])}${fs.length ? L([`：改了 ${fs.join('、')}`, `: changed ${fs.join(', ')}`]) : ''} <span class="f-go">${L(['展开 ›', 'Expand ›'])}</span></summary><pre translate="no">${esc(e.text || '')}</pre></details>`);
    }
    else if (e.kind === 'queued') out.push(`<div class="as-sys">${e.text ? esc(e.text) : L(['已排队，上一条完成后执行', 'Queued'])}${qOn && e === evs[qAt] ? `<button class="sec-link" onclick="asSendNow(this)">${L(['立即发送', 'Send now'])}</button>` : ''}</div>`);
  }
  draw(null, live);
  asFeed.plan = live ? plan : null;   // 还在做的待办画在输入框上沿
  return out.join('');
}
// 这一轮新建或改过的成品：一框几行，右边写是哪一种；只读过的不列
const asPcs = (ps, go, at = () => '') => ps.length ? `<div class="as-pcs">${ps.map(x => `<button type="button" class="as-pc"${at(x)} onclick="${go(x)}"><i>${x.cover ? `<img loading="lazy" alt="" src="/api/pieces/media?id=${x.id}&amp;file=${esc(encodeURIComponent(x.cover))}">` : ndsIcon(x.kind === 'video' ? 'circlePlay' : 'doc')}</i><b translate="no">${esc(x.title || L(['未命名', 'Untitled']))}</b>${x.new == null ? '' : `<small>${x.new ? L(['新建', 'New']) : L(['已更新', 'Updated'])}</small>`}${ndsIcon('next')}</button>`).join('')}</div>` : '';
const asSpan = s => (s = Math.round(s)) < 60 ? L([`${s} 秒`, `${s}s`]) : s < 3600 ? L([`${Math.round(s / 60)} 分钟`, `${Math.round(s / 60)} min`]) : L([`${Math.floor(s / 3600)} 小时 ${Math.round(s % 3600 / 60)} 分`, `${Math.floor(s / 3600)} h ${Math.round(s % 3600 / 60)} min`]);
// 待办一行：每项一格，后面是正在做的那项；点开看全部
function planBar(pl, live) {
  if (!pl?.length) return '';
  const cls = { done: 'ok', doing: live ? 'now' : '', cancelled: 'skip', failed: 'bad' }, n = k => pl.filter(p => p.status === k).length, now = live && pl.find(p => p.status === 'doing');
  return `<details class="plan"${live ? `${planBar.open ? ' open' : ''} ontoggle="planBar.open=this.open"` : ''}><summary><span class="cells">${pl.map(p => `<i class="${cls[p.status] || ''}"></i>`).join('')}</span><span class="cut"${now ? ' translate="no"' : ''}>${now ? esc(now.text) : L(['待办', 'To-dos'])}</span>${n('failed') ? `<span class="bad">${L(['失败', 'Failed'])} ${n('failed')}</span>` : ''}<span class="num">${n('done')}/${pl.length}</span>${ndsIcon('down')}</summary>${bcPlanHtml(pl, live)}</details>`;
}
// 要你拿主意的一张卡：问题、批准、计划同一个样子。n = 会话页里和输入框合成一张（自己写的从下面那个输入框发）；小组里一人一张，不带 n
function asAskHtml(a, n) {
  const b = a.body || {}, rid = jsq(a.rid), q = a.kind === 'question', plan = a.kind === 'plan';
  const btn = (run, t, cls = '') => `<button type="button" class="bt${cls}" onclick="${run}">${t}</button>`, on = (c, t, cls) => btn(`agDecide(${rid},'${c}',this)`, t, cls);
  const h = `<header><i class="sq wait"></i><b>${q ? L(['等你回答', 'Needs your answer']) : L(['等你批准', 'Needs your approval'])}</b>${n > 1 ? `<span class="num">1/${n}</span>` : ''}</header>` + (q ? asQHtml(a, n)
    : (plan ? `<div class="as-plan bc-a" translate="no">${bcMd(b.plan || b.sum || '')}</div>` : `<pre translate="no">${esc(b.sum || '')}</pre>`)
      + `<footer>${on(plan ? 'approve' : 'allow', L(['批准', 'Approve']), ' pri')}${!plan && b.always ? on('always', esc(b.always)) : ''}<span class="grow"></span>${!plan ? on('deny', L(['拒绝', 'Deny'])) : btn(n ? `asReply(agData.asks.find(x=>x.rid===${rid}),$('asTx').value.trim())` : `agKeep(${rid},this)`, L(['继续规划', 'Keep planning']))}</footer>`);
  return n ? h : `<section class="as-ask">${h}</section>`;
}
// 有事在等你时，输入框里写的就是答复：问题 = 自己写的答案；批准 = 拒绝并说明；计划 = 继续规划的意见
async function asReply(a, text) {
  const claude = ses.ag.sessions.find(s => s.id === ses.sid)?.agent === 'claude';
  if (!(a.kind === 'question' ? await asQPut(a.rid, asQ[a.rid]?.pick || [], text) : await agDecide(a.rid, a.kind === 'plan' ? 'keep' : 'deny', null, text))) return;   // 没送到：字留在输入框里
  if (text && a.kind !== 'question' && !claude) return asSend(true);   // 别家的批准只收「行 / 不行」，这句话再当普通消息发过去
  const tx = $('asTx'); if (tx) { tx.value = ''; chatInput('as', tx); }
}
const asAttHtml = () => ses.imgs.map((u, i) => `<span title="${esc(asFileName(u))}"${u.startsWith('data:image/') ? '' : ' class="f"'}>${u.startsWith('data:image/') ? `<img src="${esc(u)}" alt="" onclick="bcPic(this)">` : `📎 ${esc(asFileName(u))}`}<button class="ghost" onclick="ses.imgs.splice(${i},1);mediaSave(CHAT.as.dk(),ses.imgs);asThumbs()" title="${L(['移除', 'Remove'])}" aria-label="${L(['移除', 'Remove'])}">${ndsIcon('close')}</button></span>`).join('');
function asThumbs() { put($('asAtt'), asAttHtml()); }
const asRead = f => new Promise(r => { const fr = new FileReader(); fr.onload = () => r(f.type.startsWith('image/') ? fr.result : fr.result.replace(/^data:([^;,]*)/, (m, t) => `data:${t || 'application/octet-stream'};name=${encodeURIComponent(f.name)}`)); fr.readAsDataURL(f); });
const asFileName = u => decodeURIComponent((u.slice(0, 300).match(/;name=([^;,]+)/) || [])[1] || '');
async function asAddFiles(fs) {
  if (smp || mediaBusy('as')) return;
  const key = CHAT.as.dk(), generation = teamPageGeneration;
  for (const f of fs) {
    // 与 Bot 输入框收一样的文件；非图片存成本机文件，AI 拿到路径自己读（ponytail: 走 data URL，单个 50 MB 封顶，更大的视频要换上传接口）
    if (!f.type.startsWith('image/') && !f.type.startsWith('video/') && !/\.(csv|tsv|json|xlsx|txt|md|pdf|docx|pptx)$/i.test(f.name)) continue;
    if (f.size > (f.type.startsWith('image/') ? 10 : 50) * 1024 * 1024) { toast(L([`「${f.name}」超出大小上限（图片 10 MB，文件 50 MB）`, `“${f.name}” is too large (images 10 MB, files 50 MB)`])); continue; }
    const url = await asRead(f);
    if (generation !== teamPageGeneration) return;
    const current = CHAT.as.dk() === key, images = current ? ses.imgs : resumeImages.get(key) || [];
    if (images.length < 6) images.push(url);
    mediaSave(key,images);
    if (!current) resumeImages.set(key, images);
    else if ($('asAtt')) asThumbs();
  }
}
// 这家 AI 的额度（「5 小时 5% · 7 天 70%」），数据与设置 → 组件同一份；5 分钟取一次
function asQuotaWs(agent, s) {
  if (!(Date.now() - (asQuotaWs.at || 0) < 3e5)) { asQuotaWs.at = Date.now(); useGet(() => { if ($('asTx')) asRender(); }).catch(() => {}); }
  const o = ses.ag?.agents?.find(a => a.id === agent), cm = (s ? s.model : ses.model) ?? o?.defModel, mn = (o?.models || []).find(x => x.id === cm)?.name || cm || '';
  return aiQuota(agent, agent === 'antigravity' && /claude|gpt/i.test(mn));   // Antigravity 里选了 Claude / GPT 模型就看那一组
}
// 用量在输入框里、模型右边：圆环里是百分比，旁边两行是哪个窗口、什么时候重置（用户 2026-12-11 定，12-26 重申）；和设置 → 组件同一种画法
const inRing = (pct, a, b, run, tip) => `<${run ? `button type="button" onclick="${run}"` : 'span'} class="in-q" title="${esc(tip || [a, b].filter(Boolean).join(' · '))}" translate="no">${aiRing(Math.min(100, pct), 30, 1)}<span><b>${esc(a)}</b>${b ? `<small>${esc(b)}</small>` : ''}</span></${run ? 'button' : 'span'}>`;
// 走自己配的模型的（Pi、Bot）没有额度：环是上下文用了多少
const inCtx = (ctx, max, today, run) => inRing(max ? ctx / max * 100 : 0, L(['上下文', 'Context']), bcWan(ctx) + (max ? ' / ' + bcWan(max) : ''), run, `${L(['上下文', 'Context'])} ${bcWan(ctx)}${max ? ' / ' + bcWan(max) : ''} · ${L(['今日', 'Today'])} ${bcWan(today)}${run ? ' · ' + L(['修改自动压缩的上限', 'Change when to compact']) : ''}`);
function asUse(agent, s) {
  return asQuotaWs(agent, s).map(w => inRing(w.pct, ndsWindowLabel(w.label), w.resets ? `${aiReset(w.resets)} ${L(['重置', 'reset'])}` : '')).join('')
    + (s && ses.hist?.ctx ? inCtx(ses.hist.ctx, ses.hist.compact_at, ses.hist.today) : '');
}
// 资料范围（NDS 30 talk）：每个会话记一份要带上的资料（nuttle: 引用或网址），勾选的随下一条消息一起发；按会话保存，下次接着用
const asScopeKey = () => CHAT.as.dk() + ':scope';
function asScopeList() { try { return JSON.parse(localStorage[asScopeKey()] || '[]'); } catch { return []; } }
const asScopeChip = () => { const n = asScopeList().filter(x => x.on).length; return n ? `<button type="button" class="bc-tl" onclick="asScopeEdit(this)" title="${W('本会话引用的资料','Sources for this chat')}">${ndsIcon('book')}<span>${W('引用','Sources')} ${n}</span></button>` : ''; };
async function asScopeEdit(btn) {
  const list = asScopeList();
  const rows = list.map((x, i) => `<label class="ds-check"><input type="checkbox" data-as-scope="${i}"${x.on ? ' checked' : ''}> <span translate="no">${esc(x.ref)}</span></label>`).join('');
  const v = await askPop(btn, { title: W('资料范围','Source scope'), html: (rows || `<p class="sub">${W('暂无资料','No sources yet')}</p>`) + `<p class="sub">${W('勾选的资料随本会话后续消息一起发；调整只影响本会话','Checked sources go with this chat’s next messages')}</p>`, placeholder: W('添加 nuttle: 引用或网址','Add a nuttle: reference or URL'), ok: W('保存','Save') });
  if (v === null) return;
  const next = list.map((x, i) => ({ ...x, on: !!document.querySelector(`[data-as-scope="${i}"]`)?.checked }));
  const add = String(v || '').trim();
  if (add) {
    if (!/^(nuttle(@[^:]+)?:|https?:\/\/)\S+$/.test(add)) return toast(W('只收 nuttle: 引用或网址','Only nuttle: references or URLs'));
    if (!next.some(x => x.ref === add)) next.push({ ref: add, on: true });
  }
  try { next.length ? localStorage[asScopeKey()] = JSON.stringify(next.slice(-20)) : localStorage.removeItem(asScopeKey()); } catch {}
  asRender();
}
async function asSend(plain) {
  const sample = smp;
  if (mediaBusy('as')) return;
  if (ses.crew) return crewSay();
  const ask = !plain && !ses.imgs.length && ses.ag?.asks.find(a => a.session === ses.sid), said = $('asTx')?.value.trim();
  if (ask && said) return asReply(ask, said);
  if($('asTx')?.value.trimStart().startsWith('@')&&await dsIntercept('as',$('asTx').value))return;
  const tx = $('asTx');
  if (!tx) return;
  const text = tx.value.trim();
  if ((!text && !ses.imgs.length) || ses.sending) return;
  let use;
  const slash = !localStorage[CHAT.as.dk()+':skill'] && text.match(/^\/(\S+)\s*/);
  if (slash && await skUseFor('as', slash[1])) { tx.value = text.slice(slash[0].length); chatInput('as', tx); return asSend(plain); }
  if(localStorage[CHAT.as.dk()+':skill']) {
    use=await abilityPrepare('as',text);
    if(!use)return;
  }
  const scope = asScopeList().filter(x => x.on).map(x => '- ' + x.ref);
  const body = { text: (use?.content || text || L(['见图', 'See image'])) + (scope.length ? '\n\n' + W('本次参考资料：','Sources for this message:') + '\n' + scope.join('\n') : ''), images: ses.imgs }, dk = CHAT.as.dk(), sid = ses.sid, me = { kind: 'me', text: body.text, at: Math.floor(Date.now() / 1000) };
  // 先把这句画出来、清空输入框、回到底部，再等后端（原来要等一个来回才看到自己发的话；Bot 页一直是先画）
  const generation = teamPageGeneration, done = chatBegin(dk, tx, false, body.images, use, sid?{kind:'say',session:sid}:{kind:'open',project:ses.conn});
  if (!done) return;
  ses.sending = dk; ses.imgs = [];
  if (sid && ses.hist) ses.hist.events.push(me);
  $('asMain')._end = 1; if (ses.ag) asRender();
  const r = sid ? await chatPost('/api/agent/say', { session: sid, ...body },done).catch(chatError)
    : await chatPost('/api/agent/open', { project: ses.conn, agent: ses.agent, item: ses.item || undefined, team_item: ses.titem || undefined, model: ses.model ?? undefined, effort: ses.effort ?? undefined, ...body },done).catch(chatError);
  if (sample && sample !== smp) return;
  ses.sending = 0;
  const current = generation === teamPageGeneration && dk === CHAT.as.dk();
  done(r.error ? r : null, current && $('asTx'));
  if (!current) {
    if (r.error && body.images.length && generation === teamPageGeneration)
      resumeImages.set(dk, [...body.images, ...(resumeImages.get(dk) || [])]);
    return;
  }
  if (r.error) {   // 没发出去：字和图放回输入框
    ses.imgs = [...body.images, ...ses.imgs]; const i = ses.hist?.events.indexOf(me) ?? -1; if (i >= 0) ses.hist.events.splice(i, 1);
    if (ses.ag) asRender();
    return;
  }
  if (r.session) {
    ses.sid = r.session; ses.item = null; ses.titem = null;
    const next = CHAT.as.dk();
    if (dk !== next && localStorage[dk] && !localStorage[next]) {
      localStorage[next] = localStorage[dk]; localStorage.removeItem(dk);
    }
    if (dk !== next && localStorage[dk + ':scope'] && !localStorage[next + ':scope']) {
      localStorage[next + ':scope'] = localStorage[dk + ':scope']; localStorage.removeItem(dk + ':scope');
    }
  }
  $('asMain')._end = 1;
  await asLoad();
}
// 终端模式（第 3b 步）：囤囤鼠里起真终端跑那家 AI 自己的界面；切过去时分出新会话，退出后聊天用新会话接着
let xtLoaded = null;
function xtLoad() {
  return xtLoaded ||= new Promise((ok, bad) => {
    const css = document.createElement('link'); css.rel = 'stylesheet'; css.href = '/vendor/xterm.css'; document.head.append(css);
    const a = document.createElement('script'); a.src = '/vendor/xterm.js';
    a.onload = () => { const b = document.createElement('script'); b.src = '/vendor/xterm-fit.js'; b.onload = ok; b.onerror = bad; document.head.append(b); };
    a.onerror = bad; document.head.append(a);
  });
}
async function asTerm() {
  const s = ses.ag?.sessions.find(x => x.id === ses.sid);
  if (!s) return;
  if (!s.term) {
    const r = await postJ('/api/agent/term', { session: s.id, cols: 110, rows: 32 }).catch(e => ({ error: e.message }));
    if (r.error) return toast('✗ ' + r.error);
    s.term = true;
  }
  ses.mode = 'term';
  asRender();
}
async function asTermView(s) {
  if (ses.xt?.sid === s.id && $('asXt')?.firstChild) return;   // 已经连着，轮询不重画
  ses.xt?.close();
  put($('asMain'), `<div class="as-hd"><b>${esc(agName(s.agent))} · ${L(['终端', 'Terminal'])}</b><span class="grow"></span><button class="mini" onclick="asTermClose()">${L(['关掉终端', 'Close terminal'])}</button></div><div class="as-xt" id="asXt"></div>`);
  await xtLoad();
  // 前景用终端常见的浅灰，纯白在深底上像整屏加粗（实测）
  const term = new Terminal({ fontFamily: '"Cascadia Mono", Consolas, "Microsoft YaHei UI", monospace', fontSize: 14, lineHeight: 1.15, cursorBlink: true, theme: { background: '#16191e', foreground: '#cccccc' } });
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  term.open($('asXt'));
  fit.fit();
  const ws = new WebSocket(`ws://${location.host}/api/agent/term/ws?session=${encodeURIComponent(s.id)}`);
  ws.binaryType = 'arraybuffer';
  const size = () => { try { fit.fit(); ws.readyState === 1 && ws.send(JSON.stringify({ t: 'size', c: term.cols, r: term.rows })); } catch { } };
  ws.onopen = size;
  ws.onmessage = m => {
    if (typeof m.data === 'string') { term.write(m.data); if (m.data.includes('已退出')) setTimeout(() => { ses.mode = 'chat'; asLoad(); }, 800); }
    else term.write(new Uint8Array(m.data));
  };
  term.onData(d => ws.readyState === 1 && ws.send(JSON.stringify({ t: 'in', d })));
  // Ctrl+V 交给浏览器粘贴（同 Windows Terminal）：xterm 默认把它当 ^V 发出去、还拦掉粘贴，图片就进不来（实测）
  term.attachCustomKeyEventHandler(e => !(e.ctrlKey && !e.altKey && !e.metaKey && e.code === 'KeyV'));
  // 粘贴 / 拖入图片：存成文件，把路径贴进去，Claude Code / Codex 都会认成图片
  const imgIn = async fs => { for (const f of fs.filter(f => f?.type.startsWith('image/'))) ws.readyState === 1 && ws.send(JSON.stringify({ t: 'img', d: await asRead(f) })); };
  $('asXt').addEventListener('paste', e => { const fs = [...(e.clipboardData?.items || [])].filter(i => i.kind === 'file').map(i => i.getAsFile()); if (fs.length) { e.preventDefault(); e.stopPropagation(); imgIn(fs); } }, true);
  $('asXt').addEventListener('dragover', e => e.preventDefault());
  $('asXt').addEventListener('drop', e => { e.preventDefault(); imgIn([...(e.dataTransfer?.files || [])]); });
  const ro = new ResizeObserver(size); ro.observe($('asXt'));
  ses.xt = { sid: s.id, close: () => { ro.disconnect(); ws.close(); term.dispose(); ses.xt = null; } };
  term.focus();
}
async function asTermClose() {
  await postJ('/api/agent/term/close', { session: ses.sid }).catch(() => {});
}
// 项目页右栏：这个项目的 AI 会话 + 一句话开新会话；没接目录写「接上 ›」
function pjAsHtml(pid) {
  const p = (pj?.projects || []).find(x => x.id === pid);
  if (!p) return '';
  const has = (p.dirs || []).length, ss = p.recent || [];
  // 标题 + 一个明确的「＋ 新会话」；下面每行点开就是那个会话。没目录时新会话不可用，写清先接目录（含义不明）
  return `<aside class="pj-as"><div class="me-ch"><h3>${L(['AI 会话', 'AI chats'])}</h3><span class="sub">${p.sessions?.n || 0}</span><span class="grow"></span><button class="mini" onclick="pjAsGo(${pid})"${has ? '' : ` disabled title="${L(['先接一个工作目录', 'Attach a working folder first'])}"`}>${L(['＋ 新会话', '+ New chat'])}</button></div>`
    + (has ? ss.map(s => asRowHtml(s, pid)).join('') || `<p class="sub" style="padding:4px 16px 14px;margin:0">${L(['暂无会话', 'No chats yet'])}</p>`
      : `<p class="sub" style="padding:4px 16px 8px;margin:0">${L(['先接一个工作目录', 'Attach a working folder first'])}</p><p style="margin:0 16px 14px"><button class="pj-add" onclick="pjAttach(${pid})">${L(['＋ 选择目录', '+ Pick a folder'])}</button></p>`) + `</aside>`;
}
// 项目页头常驻的三项（建完项目后这三项就看不到了，藏得太深）：工作目录 / 绑定群聊 / 关联知识，只带数量、不列名字；点开就是各自的管理
function pjTri(pid) {
  const p = (pj?.projects || []).find(x => x.id === pid), pg = bdPg[pid] || {}, n = k => k ? `<span class="cnt">${k}</span>` : '';
  const b = (act, t, k) => `<button class="mini pj-tk" onclick="${act}(${pid})">${t}${n(k)}</button>`;
  return `<span class="pj-tris">${b('pjDirOpen', L(['工作目录', 'Folder']), (p?.dirs || []).length)}${b('pjCvOpen', L(['绑定群聊', 'Chats']), (pg.convos || p?.convos || []).length)}${b('pjKbOpen', L(['关联知识', 'Knowledge']), (pg.topics || []).length)}${b('pjLvOpen', L(['直播间', 'Live rooms']), (pg.lives || p?.lives || []).length)}</span>`;
}
// 三项共用一种弹窗（同绑定群聊）：标题、说明、一行一个（图标 + 名字 + 动作）、底下一个「＋ 再…」
const pjTriRow = (name, small, btns, link) => `<div class="ai-row"><div class="lb"><b>${link ? `<a class="pj-gn" onclick="${link}" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(name)}</a>` : `<span translate="no">${esc(name)}</span>`}</b><small translate="no">${esc(small)}</small></div>${btns}</div>`;
// 项目的交付物列表（原在写稿型项目页正文里；项目页统一成看板后收进这个面板）
// 交付物 = 关联到这个项目的成品（在前）+ 周报与报告
// 一行一份；成品带类型和编号，周报 / 交付报告带起止日
const pjOutRow = (t, sub, stt, go, oid) => `<button type="button" class="lk-ln wk-or"${oid ? ` data-oid="${oid}"` : ''} onclick="${go}"><span class="lk-x"><b translate="no">${esc(t)}</b><small>${sub.filter(Boolean).join(' · ')}</small></span>${stt}</button>`;
const pjPcRow = p => pjOutRow(p.title || L(['未命名', 'Untitled']), [L(PC_KIND[p.kind] || PC_KIND.other), '#' + p.id, fmtAgo(p.updated)], PC_DOC.has(p.kind) ? '' : `<span class="stt ${{ ready: 'warn', published: 'on' }[p.status] || ''}">${L(PC_ST[p.status] || PC_ST.draft)}</span>`, `pcGo(${p.id})`);
const pjRpRow = o => { const n = L(WK_OUT[o.kind] || [o.kind, o.kind]), t = (o.kind !== 'client_report' && o.title) || n; return pjOutRow(t, [t === n ? '' : n, o.since ? fmtSpan(o.since, o.until - 1) : '', fmtAgo(o.created)], `<span class="stt ${o.status === 'delivered' ? 'on' : ''}">${o.status === 'delivered' ? L(['已交付', 'Delivered']) : L(['草稿', 'Draft'])}</span>`, `wkOutOpen(${o.id})`, o.id); };
function pjOutList(pid) { const pg = bdPg[pid], o = pg?.outputs || [], ps = [...(pg?.pieces || [])].sort((a, b) => b.id - a.id), n = o.length + ps.length; pjTriDlg(pjDlgT(L(['成品', 'Deliverables']), pg.project.name), L([`${n} 份`, `${n} items`]), `<div class="pj-outs" onclick="if(event.target.closest('.wk-or'))dlgPjCv.close()">${ps.map(pjPcRow).join('')}${o.map(pjRpRow).join('')}</div>`); }
// 项目的弹窗标题一律「做什么 · 项目名」
const pjDlgT = (t, name) => [t, name].filter(Boolean).join(' · ');
function pjTriDlg(title, hint, body) { $('pjCvT').textContent = title; $('pjCvH').textContent = hint; put($('pjCvB'), body); if (!dlgPjCv.open) { dlgPjCv.showModal(); document.activeElement?.blur(); } }
function pjDirOpen(pid, keep) {
  const p = (pj?.projects || []).find(x => x.id === pid), dirs = p?.dirs || [];
  if (!p || !dirs.length) { dlgPjCv.close(); return keep ? null : pjAttach(pid); }   // 没接目录：直接去选
  const again = `.then(()=>loadPj()).then(()=>dlgPjCv.open&&pjDirOpen(${pid},1))`;
  pjTriDlg(pjDlgT(L(['工作目录', 'Folders']), p.name), '',
    `<div class="ai-list">${dirs.map(d => pjTriRow(d.dir.split(/[\\/]/).filter(Boolean).pop() || d.dir, d.dir, `<button class="mini" onclick="pjDirSwap(${pid},${jsq(d.id)},this)${again}">${L(['换目录', 'Change'])}</button><button class="mini" onclick="pjDirDel(${jsq(d.id)},${jsq(pjShort(d.dir))},this)${again}">${L(['移除', 'Remove'])}</button>`)).join('')}</div>`
    + `<div class="ai-ft"><a class="f-go" style="min-width:0" onclick="dlgPjCv.close();pjAttach(${pid})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['＋ 再接一个目录', '+ Attach another folder'])}</a></div>`);
}
async function pjKbSet(pid, b) { const r = await post('/api/work/projects', { id: pid, ...b }); if (r.error) return toast('✗ ' + r.error); wkPjs = null; if (view === 'wk') await loadWk(); if (dlgPjCv.open) pjKbOpen(pid); }
async function pjKbOpen(pid) {
  let why = '';
  wkKbT ||= (await req('/api/kb').catch(e => { why = e.message; }))?.topics;
  const p = (pj?.projects || []).find(x => x.id === pid), tp = bdPg[pid]?.topics || [], free = (wkKbT || []).filter(t => !tp.some(x => x.id === t.id));
  if (!p) return dlgPjCv.close();
  pjTriDlg(pjDlgT(L(['关联知识', 'Knowledge']), p.name), '',
    (tp.length ? `<div class="ai-list">${tp.map(t => pjTriRow(t.name, L([`当前方案 ${t.current}`, `${t.current} current`]), `<button class="mini" onclick="pjKbSet(${pid},{remove_topic:${t.id}})">${L(['取消关联', 'Remove'])}</button>`, `dlgPjCv.close();wkKbGo(${t.id})`)).join('')}</div>` : '')
    + (free.length ? `<p class="sub" style="margin:${tp.length ? 14 : 0}px 0 8px">${L(['可以关联的主题', 'Topics you can link'])}</p><div class="ai-list">${free.map(t => pjTriRow(t.name, t.short_rule || '', `<button class="mini" onclick="pjKbSet(${pid},{add_topic:${t.id}})">${L(['关联', 'Link'])}</button>`)).join('')}</div>`
      : why ? errBar(L(['无法读取主题', 'Couldn’t load topics']), why, `pjKbOpen(${pid})`) : tp.length ? '' : dsNone('book', L(['暂无主题', 'No topics yet']))));
}
// 关联直播间：按平台 + 主播关联，这个主播录过的、以后录的直播都列在项目里；点一场打开它的详情（总结页签）
const LV_PLAT = { weixin: ['视频号', 'Channels'], 'wechat-miniapp': ['企业微信', 'WeCom'], douyin: ['抖音', 'Douyin'] };
const lvPlat = x => L(LV_PLAT[x] || [x, x]);
async function pjLvSet(pid, b) { const r = await post('/api/work/projects', { id: pid, ...b }); if (r.error) return toast('✗ ' + r.error); wkPjs = null; if (view === 'wk') await loadWk(); if (dlgPjCv.open) pjLvOpen(pid); }
function pjLvOpen(pid) {
  const p = (pj?.projects || []).find(x => x.id === pid), pg = bdPg[pid] || {}, on = pg.lives || [], key = x => x.platform + '|' + x.author;
  if (!p) return dlgPjCv.close();
  const free = (pg.live_anchors || []).filter(a => !on.some(x => key(x) === key(a)));
  const arg = x => esc(JSON.stringify({ platform: x.platform, author: x.author }));
  pjTriDlg(pjDlgT(L(['直播间', 'Live rooms']), p.name), '',
    (on.length ? `<div class="ai-list">${on.map(x => pjTriRow(x.author, `${lvPlat(x.platform)} · ${L([`${x.lives.length} 场`, `${x.lives.length} lives`])}`, `<button class="mini" onclick="pjLvSet(${pid},{remove_live:${arg(x)}})">${L(['取消关联', 'Remove'])}</button>`)).join('')}</div>` : '')
    + (free.length ? `<p class="sub" style="margin:${on.length ? 14 : 0}px 0 8px">${L(['录过直播的主播', 'Streamers you recorded'])}</p><div class="ai-list">${free.map(a => pjTriRow(a.author, `${lvPlat(a.platform)} · ${L([`${a.n} 场`, `${a.n} lives`])} · ${fmtAgo(a.last)}`, `<button class="mini" onclick="pjLvSet(${pid},{add_live:${arg(a)}})">${L(['关联', 'Link'])}</button>`)).join('')}</div>`
      : on.length ? '' : dsNone('circlePlay', L(['暂无录过的直播', 'No recorded lives yet']), L(['在直播间点「开始记录」后出现', 'Choose “Start recording” in a live room first']))));
}
// 项目页的「直播间」：每个主播一组，一行一场（标题、日期、时长），点开是这场的总结
function wkLivesHtml(pid, lives) {
  if (!lives.length) return '';
  const dur = s => s >= 3600 ? L([`${Math.floor(s / 3600)} 小时 ${Math.round(s % 3600 / 60)} 分`, `${Math.floor(s / 3600)}h ${Math.round(s % 3600 / 60)}m`]) : L([`${Math.round(s / 60)} 分钟`, `${Math.round(s / 60)} min`]);
  return `<div class="kb-h">${L(['直播间', 'Live rooms'])}<button class="mini" onclick="pjLvOpen(${pid})">${L(['管理', 'Manage'])}</button></div>` + lives.map(g => `<div class="kb-items"><div class="kb-it" style="cursor:default"><span class="tt" translate="no"><b>${esc(g.author)}</b> <span class="sub">${lvPlat(g.platform)}</span></span><span class="k">${L([`${g.lives.length} 场`, `${g.lives.length} lives`])}</span></div>`
    + (g.lives.length ? g.lives.map(x => `<div class="kb-it" onclick="pjLvGo(${jsq(x.platform)},${jsq(x.id)})" role="button" tabindex="0" onkeydown="keyAct(event,this)"><span class="tt" translate="no">${esc(x.title || L(['直播', 'Live']))}</span><span class="k">${esc(fmtDate(new Date(x.start * 1000)).slice(0, 16))}${x.secs ? ' · ' + dur(x.secs) : ''}</span></div>`).join('') : `<p class="sub" style="padding:10px 16px;margin:0">${L(['该主播暂无已录的直播', 'No recorded lives yet'])}</p>`) + '</div>').join('');
}
function pjLvGo(key,id){return mdvReport({key,id});}
// 空项目的「从哪开始」：一行一个入口（做什么 + 接上之后会发生什么），接上任一处就回到正常的项目页
function wkStartHtml(pid, kbFree) {
  const row = (act, t, d) => `<button class="wk-go" onclick="${act}"><b>${t}</b><span>${d}</span><i aria-hidden="true">›</i></button>`;
  return `<div class="wk-start"><p class="sub">${L(['从一处开始', 'Start with one'])}</p>`
    + row(`pjAttach(${pid})`, L(['工作目录', 'Working folder']), L(['AI 在该文件夹中工作，会话记在该项目下', 'The AI works inside it; chats are kept under this project']))
    + row(`pjGrpOpen(${pid})`, L(['绑定群聊', 'Link chats']), L(['群聊需求自动整理为事项，每周生成一份周报', 'Requests in the chat become items, with a weekly report']))
    + row(`pjLvOpen(${pid})`, L(['关联直播间', 'Link live rooms']), L(['该主播已录和以后录的直播、总结均归到此处', 'Recorded lives and summaries of this streamer gather here']))
    + (kbFree.length ? `<details class="more wk-go-m"><summary class="wk-go"><b>${L(['关联知识', 'Link knowledge'])}</b><span>${L(['把主题里的方案写成图文、口播或分镜', 'Turn a topic into posts, scripts or storyboards'])}</span><i aria-hidden="true">›</i></summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${kbFree.map(t => `<button class="ghost" onclick="wkPjSave({add_topic:${t.id}})" translate="no">${esc(t.name)}</button>`).join('')}</div></details>` : '')
    + `</div>`;
}
// 工作目录区块（项目详情页）：和客户群同一种写法——一行一个，右边「换目录」「移除」。没接目录时整节不出：上面「AI 会话」卡片已经带「＋ 选择目录」（原来同一句话、同一个按钮上下各出一次）
function pjDirsHtml(pid) {
  const p = (pj?.projects || []).find(x => x.id === pid);
  if (!p || !(p.dirs || []).length) return '';
  return `<div class="kb-h">${L(['工作目录', 'Working folder'])}</div><div class="kb-items">`
    + ((p.dirs || []).map(d => `<div class="kb-it" style="cursor:default"><span class="tt mono" title="${esc(d.dir)}" translate="no">${esc(pjShort(d.dir))}</span><button class="ghost mini" onclick="pjAiOpen(true)">${esc(pjAi?((pjAi.installed||[]).filter(a=>a.ready!==false).map(a=>a.name).join(' · ')||L(['暂无可用的 AI','No AI ready'])):L(['读取AI状态失败','AI status unavailable']))}</button><button class="ghost mini" onclick="pjDirSwap(${pid},${jsq(d.id)},this)">${L(['换目录', 'Change'])}</button><button class="ghost mini" onclick="pjDirDel(${jsq(d.id)},${jsq(pjShort(d.dir))},this)">${L(['移除', 'Remove'])}</button></div>`).join('')) + `</div>`;
}
function pjAsGo(pid, text, item, titem) {
  ses.crew = null; ses.pid = pid; ses.sid = null; ses.hist = null; ses.item = item || null; ses.titem = titem || null;
  asNow(); tab('as');
  if (text) {
    const target = ses.conn, generation = teamPageGeneration;
    setTimeout(() => {
      if (generation !== teamPageGeneration || view !== 'as' || pid !== ses.pid || ses.sid || (target && target !== ses.conn)) return;
      const el = $('asTx');
      if (el && !el.value) { el.value = text; chatInput('as', el); }
    }, 400);
  }
}

