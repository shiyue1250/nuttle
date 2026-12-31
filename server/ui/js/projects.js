// ── 项目：跟进项目与目录项目合成一张——项目 = 一件在推进的事，客户群、目录 + AI 都可选 ──
let pj = null, pjAi = null, pjFound = null;
async function loadPj() {
  const generation=teamPageGeneration;
  let why = '';
  if (pj && tm && $('pjBody').querySelector(':scope>.tm-loading')) pjRender();
  // 本机 AI 检测要等每家 --version（装了 hermes 的 Mac 一次约 10 秒，实测），不让项目列表等它：列表先出，检测完再补右侧那块
  const ai = req('/api/agent/ai').catch(() => null);
  req('/api/agent').then(agSet).catch(() => {});
  const [r] = await Promise.all([req('/api/projects').catch(e => { why = e.message; }), tmFetch()]);
  if(generation!==teamPageGeneration||teamNeedsReopen)return;
  if (!r) return pj ? toast(why) : put($('pjBody'), dsErr(why, 'loadPj()'));
  pj = r;
  sideRender();
  if (view === 'pj') pjRender();
  pjAi = await ai;
  if(generation!==teamPageGeneration||teamNeedsReopen)return;
  if (view === 'pj') pjRender();
  // 发现只在打开项目页时查一次（读本机会话记录的目录名与时间）
  req('/api/projects/found').then(x => { if(generation!==teamPageGeneration||teamNeedsReopen)return;pjFound = x.found || []; if (view === 'pj') pjRender(); }).catch(() => {});
}
const pjShort = d => d.replace(/^([A-Za-z]:)?[\\/](Users|home)[\\/][^\\/]+/i, '~');
// 项目页：在推进的一个项目一张卡，其余一行一个；按最近会话排，做完的在最后。筛选、排序撤了，找项目用左栏的搜索
function pjViewProjects(){
  if (smp) return (pj?.projects || []).map(p=>({...p,__role:'personal'}));
  const teams=tm?.teams||[],seen=new Set(),rows=[],parts={};
  for(const p of pj?.projects||[]){
    const share=tm?.shares?.['project:'+p.id],t=share&&teams.find(t=>t.id===share.team),meta=t?.projects?.find(o=>o.obj===share.obj&&o.readable);
    // 并进团队项目的那份不单独占一行：算在那个团队项目上，它的会话状态挂在那一行
    if(share?.parent&&t?.projects?.some(o=>o.obj===share.parent&&o.readable)){parts[t.id+'/'+share.parent]=p;continue;}
    if(meta&&meta.authority==='enterprise')continue;
    if(meta){seen.add(t.id+'/'+meta.obj);rows.push({...p,__team:t,__object:meta.obj,__role:meta.owner===tm.me?'lead':'participant'});}
    else rows.push({...p,__role:'personal'});
  }
  for(const t of teams)for(const p of t.projects||[]){
    const key=t.id+'/'+p.obj;if(!p.readable||seen.has(key))continue;seen.add(key);
    rows.push({...p,name:p.title||L(['（等待钥匙）','(waiting for key)']),__team:t,__object:p.obj,__remote:true,__part:parts[key],__role:p.owner===tm.me?'lead':'participant'});
  }
  return rows;
}
function pjSesAllList(source=agData,includeLoose=false) {
  const live = s => s.asks > 0 || s.st === 'running' || s.st === 'waiting' ? 1 : 0;
  return (source?.sessions || []).map(s => { const c = (source.projects || []).find(c => c.id === s.project), id = c?.project_id; return id == null ? (includeLoose ? {...s,_pid:null,_pn:s.project_name||''} : null) : { ...s, _pid: id, _pn: (pj?.projects || []).find(p => p.id === id)?.name || c.name || '' }; })
    .filter(Boolean).sort((a, b) => live(b) - live(a) || b.updated - a.updated);
}
// 一个项目的会话：会话清单装得下就只看清单（缺的是删掉了的）；清单满了，更早的从项目自己那份补上
// 列出来的会话：只说过一句就没再动的收进「只说过一句的」，一天内动过的、在跑的、等你的照常列；左栏、看板、会话页都按它数
const sesMain = s => !s.once || s.asks > 0 || ['waiting', 'running'].includes(s.st) || Date.now() / 1000 - s.updated < 86400;
function pjSesOf(p) {
  if (!p) return [];
  const list = pjSesAllList().filter(s => s._pid === p.id), have = new Map(list.map(s => [s.id, s]));
  for (const s of bdPg[p.id]?.sessions || p.recent || []) have.has(s.id) ? have.get(s.id).once ??= s.once : agData?.sessions?.length >= SIDE_ALL && list.push(s);
  return list;
}
// 会话此刻的状态：等你、在跑，其余写多久以前
const pjSesSt = s => s.asks > 0 || s.st === 'waiting' ? `<small class="lk-st wait"><i class="sq wait"></i>${L(['等你', 'Needs you'])}</small>`
  : s.st === 'running' ? `<small class="lk-st"><i class="sq run"></i>${L(['在跑', 'Running'])}</small>` : `<small>${esc(fmtAgo(s.updated))}</small>`;
// 项目按最近一次会话排，在跑的在前、做完的在后；项目页和左栏同一个次序
function pjRows() {
  const at = r => r.s[0]?.st === 'running' ? Infinity : r.s[0]?.updated || 0;
  return pjViewProjects().map(p => { const own = p.__remote ? p.__part : p; return { p, pid: own?.id, s: pjSesOf(own) }; })
    .sort((a, b) => (a.p.status === 'done') - (b.p.status === 'done') || (at(a) === at(b) ? (b.p.updated || 0) - (a.p.updated || 0) : at(b) > at(a) ? 1 : -1));
}
function pjRender() {
  const rows = pjRows();
  const loose = (wkLoose || []).filter(i => !wkFin(i.status)).length, b = (js, t, n) => `<button class="ghost" onclick="${js}">${t}${n ? `<small class="num">${n}</small>` : ''}</button>`;
  if (!wkPjs && !pjRender.busy) pjRender.busy = wkPjsLoad().then(() => { pjRender.busy = null; if (wkPjs && view === 'pj') pjRender(); });   // 没取到就等下一次刷新，不在这里接着取
  put($('pjHd'), `<div class="sub-hd-l"><h2 class="sub-title">${L(['项目', 'Projects'])}</h2><span class="num">${rows.length || ''}</span></div><div class="sub-hd-r">${agMore(
    (rows.length ? b('pjWeekOpen()', L(['项目周报', 'Project report'])) + b('wkGo(-1)', L(['我的周报', 'My weekly report'])) + (loose ? b('wkGo(0)', L(['未归属', 'Not in a project']), loose) : '') : '')
    + b('pjRuleOpen(0)', L(['通用规则', 'Shared rules'])) + (pjFound?.length ? b('pjFoundOpen()', L(['用过 AI 的本机目录', 'Folders used with AI']), pjFound.length) : '') + (smp ? '' : b("gpStart('g1')", L(['看示例', 'See a sample']))))}
    <button class="btn-ok" data-tour="pj-new" onclick="pjNew(this)">${L(['新建项目', 'New project'])}</button></div>`);
  // 还没有项目：页面正中给第一个决定，不画空表格
  if (!rows.length && !smp) return put($('pjBody'), dsNone('boxes', L(['暂无项目', 'No projects yet']), L(['将工作目录、群聊与知识归入同一项目，交由 AI 持续推进', 'Put a folder, chats and knowledge into one project and let the AI keep it moving']),
    `<button class="btn-ok" onclick="pjNew(this)">${L(['新建项目', 'New project'])}</button><button class="ghost-pill" onclick="gpStart('g1')">${L(['体验示例', 'Try the sample'])}</button>${pjFound?.length ? `<button class="nds-link" onclick="pjFoundOpen()">${L([`发现 ${pjFound.length} 个已用过 AI 的本机目录`, `${pjFound.length} folders already used with AI`])}</button>` : ''}`));
  // 一个项目一张卡，张张一样高：名字和最近动静、几件在推进、眼下最要紧的一句、做完多少、哪几家 AI 在里面
  const at = p => `${p.__remote ? `data-team="${esc(p.__team.id)}" data-object="${esc(p.__object)}"` : `data-project="${p.id}"`} role="button" tabindex="0" onclick="${p.__remote ? `wkTmGo(${jsq(p.__team.id)},${jsq(p.__object)})` : `wkGo(${p.id})`}" onkeydown="if(event.target===this)keyAct(event,this)"`;
  const card = ({ p, pid, s }) => {
    const g = p.progress || {}, done = (g.delivered || 0) + (g.accepted || 0), st = s[0], live = st && (st.asks > 0 || ['waiting', 'running'].includes(st.st));
    const nums = [['bad', L(['受阻', 'Blocked']), g.blocked], ['bad', L(['逾期', 'Overdue']), p.overdue], ['run', L(['在做', 'Doing']), g.doing], ['', L(['要做', 'To do']), g.raised]].filter(x => x[2]).slice(0, 3);
    const [sq, one] = p.blocks?.[0] ? ['bad', p.blocks[0]] : p.now?.[0] ? ['run', p.now[0]] : ['', st?.title || p.goal || ''], ais = [...s.reduce((m, x) => m.has(x.agent) ? m : m.set(x.agent, x), new Map()).values()];
    return `<article class="pj-cd" ${at(p)}><header><i class="pj-ic">${ndsIcon(p.status === 'done' ? 'check' : 'folder')}</i><div><b translate="no" title="${esc(p.name + (p.goal ? ' · ' + p.goal : ''))}">${esc(p.name)}</b><small>${[p.sample ? L(['示例', 'Sample']) : p.status === 'done' ? L(['已完成', 'Done']) : '', p.__team ? esc(p.__team.name) : '', esc(fmtAgo(st?.updated || p.updated))].filter(Boolean).join(' · ')}</small></div>${live ? pjSesSt(st) : ''}</header>
      <p class="pj-n">${nums.map(([c, t, n]) => `<span><i class="sq ${c}"></i>${t}<b>${n}</b></span>`).join('') || (s.length ? L([`${s.length} 个会话`, `${s.length} chat${s.length > 1 ? 's' : ''}`]) : L(['暂无事项', 'No items yet']))}</p>
      <p class="pj-1${sq ? ' ' + sq : ''}" translate="no">${esc(tkPlain(one))}</p>
      <footer>${g.need ? `<span class="pj-bar"><i style="width:${Math.round(done / g.need * 100)}%"></i></span><small title="${L(['完成 / 全部', 'Done / all'])}">${done}/${g.need}</small>` : ''}<span class="grow"></span>${ais.map(x => `<button type="button" title="${esc(`${agName(x.agent)} · ${x.title || ''}`)}" aria-label="${esc(`${agName(x.agent)} · ${x.title || ''}`)}" onclick="event.stopPropagation();asOpen(${pid},${jsq(x.id)})">${agMark(x.agent)}</button>`).join('')}</footer></article>`;
  };
  put($('pjBody'), `<div class="pj-gal">${rows.map(card).join('')}</div>`);
}
// 会话一行：标题；哪家 AI · 哪个项目 · 时间；状态（等你 / 在跑 / 做完，同 Bot 任务表）
function asRowHtml(s, pid, withProj) {
  const st = s.asks > 0 ? ['warn', L(['等你', 'Needs you'])] : s.term ? ['ok', L(['终端运行中', 'In terminal'])] : s.st === 'running' ? ['ok', s.bg?.length ? L(['等后台任务', 'Background task']) : L(['在跑', 'Running'])] : s.st === 'error' ? ['hot', L(['出错', 'Error'])] : ['', s.st === 'waiting' ? L(['等你', 'Needs you']) : L(['做完', 'Done'])];
  return `<div class="as-row${ses.sid === s.id ? ' act' : ''}" role="button" tabindex="0" onclick="asOpen(${pid ?? 'null'},${jsq(s.id)})" onkeydown="keyAct(event,this)">${agMark(s.agent)}<b translate="no">${esc(s.title)}</b>${ses.sid !== s.id && String(chatDraft(resumeKey('asDraft:' + s.id))).trim() ? `<span class="tg w">${L(['草稿', 'Draft'])}</span>` : ''}<span class="f-st ${st[0]}">${st[0] === 'ok' || st[0] === 'warn' ? `<i class="run-dot${st[0] === 'warn' ? ' warn' : ''}"></i>` : ''}${st[1]}</span>`
    + `<small translate="no">${typeof withProj==='string'?`${asDoing(s)?`<span>${esc(asDoing(s))}</span>`:`${ndsIcon('folder')}<span>${esc(withProj)}</span>`}<time>${esc(fmtAgo(s.updated))}</time>`:esc([asDoing(s),s.agent_name||agName(s.agent),withProj===true?s.project_name:'',fmtAgo(s.updated)].filter(Boolean).join(' · '))}</small></div>`;
}
// 小组列表：会话面板、Bot 最近会话、项目页最近会话卡里各是单独一个「小组」页签，不混进会话（2026-12-22 用户定）
const crewFresh = c => !!c.last && c.last.from !== 'me' && c.last.id > crewSeen(c.project);
const crewDot = () => `<i class="crew-new" role="img" aria-label="${L(['有新消息', 'New messages'])}"></i>`;
// 话里单独一行的「[[img:路径]]」是图：拆成 [文字, 图的 HTML]
function asImgs(s) {
  const imgs = [], t = String(s || '').split('\n').filter(l => { const m = l.trim().match(/^\[\[img:(.+)\]\]$/); if (m) imgs.push(m[1].split(/[\\/]/).pop()); return !m; }).join('\n').trim();
  return [t, imgs.length ? `<div class="bc-imgs">${imgs.map(f => `<img src="/api/agent/img?f=${encodeURIComponent(f)}" alt="" loading="lazy" onclick="bcPic(this)">`).join('')}</div>` : ''];
}
// 以「人说的」送进会话、其实不是人说的那几种。小组消息、别的会话派的活 → {from, text, agent, job}；囤囤鼠的通知、定时任务开的第一句 → {h, list}：原文是写给 AI 的，这里只留人要看的一行，点开是哪几项。格式见 crew.rs MARK 与 agent.rs 的 SETTLE、派活、接力
function asCrewMsg(e) {
  const t = String(e.text || ''), w = e.from;   // w：后端认出的发话人（agent.rs mark_senders）
  if (w?.sub != null) return { h: L(['定时任务', 'Scheduled task']) + (w.sub ? L(['：', ': ']) + `<b translate="no">${esc(w.sub)}</b>` : ''), list: [t.trim()] };
  const m = t.match(/^\[(?:小组「[^」]*」· (.+?) → 你|Nuttle\s*[：:]?\s*([^\]]*))\]\s*([\s\S]*)$/);
  if (!m) return w ? { from: w.name || L(['已删除的会话', 'Deleted chat']), agent: w.agent, job: true, text: t } : null;
  const head = m[2], body = m[3].replace(/\n（要回就用 Nuttle 工具 team_say[^）]*）$/, '').trim();
  if (m[1]) return { from: w?.name || m[1], agent: w?.agent, text: body };
  const it = head.match(/(#\d+)「(.*)」/), b = it && `<b translate="no">${it[1]} ${esc(it[2])}</b>`;
  if (head === '待办收尾') { const list = body.match(/^\d+\. .+$/gm) || [], n = list.length; return { h: L([`待办收尾：<b>${n} 项没有结果</b>`, `To-do wrap-up: <b>${n} item${n > 1 ? 's' : ''} without a result</b>`]), list }; }
  if (b && head.startsWith('你把')) { const w = body.match(/它还在等 (.+?)，/)?.[1]; return { h: L([`你把 ${b} 交给了这个会话`, `You handed ${b} to this chat`]) + (w ? L([`，等 ${esc(w)} 完成后开始`, `; it starts after ${esc(w)}`]) : ''), list: [] }; }
  if (b && head.startsWith('自动接力')) return { h: L([`${b} 等的事项已完成，继续推进`, `What ${b} waited for is done; carrying on`]), list: body.match(/^#\d+「.*$/gm) || [] };
  return { h: L(['囤囤鼠：', 'Nuttle: ']) + `<b translate="no">${esc(head)}</b>`, list: body ? [body] : [] };
}
// 项目小组（2026-12-21，后端 crew.rs）：项目里的会话一个群，人和 AI 都能 @；人不 @ 只记录
// 小组会话（ses.crew = 项目编号）占满对话区，和会话同一个输入框、草稿、附件（2026-12-22 用户：「小组不也是一个对话框吗」）；从标题栏的小组按钮进出
const crewNew = sid => ({ sid, groups: [], g: 0, to: new Set(), sig: '', seen: null, all: new Map(), end: false });
let crew = crewNew(null);
const crewHere = () => ses.crew ? 'g' + ses.crew : ses.sid;
// 会话 ⇄ 小组：当场换好，新画面从来的方向滑入，标题、成员、右栏淡入，「小组」按钮原地变色。
// 动画挂在真实元素上：播放中照样能点、能滚，连着点从头接上（浏览器的 view transition 播放时会吞掉点击，不用）
function asSwap(dir, fn) {
  if (view !== 'as' || calm.matches) return fn();
  const o = { duration: motion('--t-mid'), easing: motion('--ease') }, b = $('asCrew') && getComputedStyle($('asCrew'));
  const was = b && { backgroundColor: b.backgroundColor, color: b.color, borderColor: b.borderColor };
  fn();
  asSwap.until = performance.now() + o.duration + 60;
  $('asFeed')?.animate([{ opacity: 0, transform: `translateX(${dir === 'in' ? 24 : -24}px)` }, { opacity: 1, transform: 'none' }], o);
  for (const el of document.querySelectorAll('#asTitle,#asMain .crew-pick>*')) el.animate([{ opacity: 0 }, { opacity: 1 }], o);
  if (was && $('asCrew')) $('asCrew').animate([was, {}], o);
}
// 滑入的那 0.2 秒里取到的新内容等滑完再画，不在半路卡一下
const asSettled = () => new Promise(r => setTimeout(r, Math.max(0, (asSwap.until || 0) - performance.now())));
// 看过的会话和小组各留一份：切回来先画出来，再去取新的（只在本页内存里，换身份 / 示例就对不上钥匙）
const asSeen = new Map(), asSeenKey = id => [teamPageGeneration, !!smp, id].join(':');
function asStash() {
  const y = feedAt($('asFeed')), id = crewHere();
  if (!id || view !== 'as' || (ses.crew ? !crew.groups[0] : !ses.hist)) return;
  const k = asSeenKey(id);
  asSeen.delete(k); asSeen.set(k, { hist: ses.hist, crew: crew.sid === id ? crew : null, y });
  if (asSeen.size > 8) asSeen.delete(asSeen.keys().next().value);
}
