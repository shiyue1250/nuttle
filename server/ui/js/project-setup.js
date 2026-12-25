// 项目小组：会话在做哪项、还在等谁
const asDoing = s => s.item ? L(['在做 #', 'Doing #']) + s.item.id + ' ' + s.item.title + (s.item.waits?.length ? L([' · 等 ', ' · after ']) + s.item.waits.map(x => '#' + x).join(' ') : '') : '';
// 给项目接一个目录（开发连接器）：选目录 → 装了的 Claude Code / Codex、完全访问（新目录默认档）
async function pjAttach(pid) {
  if (smp) return smpDirDlg(pid);
  let dir = null;
  try { dir = (await postJ('/api/files/pick', {})).path; } catch (e) { return toast(e.message); }
  if (dir) await pjAddDir(dir, pid);
}
async function pjAddDir(dir, pid, name) {
  const agents = (await req('/api/agent/ai').catch(() => ({}))).installed?.filter(a=>a.ready!==false).map(a => a.id) || [];
  if (!agents.length) return toast(L(['没有可用的 AI，需检查本机 AI 或准备 Pi 执行组件', 'No AI is ready. Check installed agents or prepare Pi.']));
  const r = await postJ('/api/agent/projects', { dir, agents, project_id: pid ?? undefined, name: name || undefined }).catch(e => { toast('✗ ' + e.message); return null; });
  if (r) { toast(L(['已接上', 'Attached'])); await loadPj(); if (view === 'wk') loadWk(); }
  return r;
}
async function pjNew(btn) {
  const v = await askPop(btn, { title: L(['新项目', 'New project']), placeholder: L(['一件在推进的事，起个名字', 'Name something you’re working on']), ok: L(['建好', 'Create']) });
  if (!v?.trim()) return;
  const r = await post('/api/work/projects', { name: v.trim() });
  if (r.error) return toast('✗ ' + r.error);
  // 建好直接进这个项目：原来留在列表里，要自己再找到刚建的那一行点进去
  await loadPj();
  if (r.id && !smp && state.guide?.gp_first === 'next') guideSet({ gp_first: r.id });
  if (r.id) wkGo(r.id);
}
// 这台电脑上的 AI：装了的写版本，没装的收成一行，底下可加自定义；打开时查一遍
// 「这台电脑上的 AI」并进设置 →「组件」：各处的入口都跳到那一页
function pjAiOpen(recheck) { tab('sc'); scGo('scComp', recheck); }
const cpOn = () => $('page-sc')?.classList.contains('act') && $('scComp').classList.contains('cur');
let cpEng = null, cpMissOpen = false, cpSeq = 0, cpT = 0;
// 窄窗口下设置各组连着排，不点左侧导航也会滚到这一块：第一次露出来时读一次
new IntersectionObserver(es => es.some(e => e.isIntersecting) && !cpSeq && cpLoad()).observe($('scComp'));
const cpSt = (on, t) => `<span class="cp-st${on ? ' on' : ''}">${t}</span>`;
// 一页读齐：本机 AI（每家 --version，慢）、Pi 的 Node、yt-dlp、转写模型、HEVC、各家额度；谁先回谁先画
async function cpLoad(recheck) {
  const seq = ++cpSeq, live = () => seq === cpSeq;
  if (recheck || !pjAi) { if (recheck) put($('cpAi'), `<div class="ai-row"><div class="lb"><small>${L(['正在检查…', 'Checking…'])}</small></div></div>`); req('/api/agent/ai' + (recheck ? '?recheck=1' : '')).then(v => { if (live()) { pjAi = v; cpAiRender(); } }).catch(e => live() && put($('cpAi'), `<div class="ai-row"><div class="lb"><small>${L(['读取失败：', 'Failed to load: '])}${esc(e.message)}</small></div><button class="mini" onclick="cpLoad(true)">${L(['重试', 'Retry'])}</button></div>`)); }
  else cpAiRender();
  req('/api/bot/engine').then(v => { if (live()) { cpEng = v; cpAiRender(); } }).catch(() => {});
  useGet(() => { if (live()) cpAiRender(); }).catch(() => {});
  compLoad(); cpAsrLoad(); cpExtRender();
  req('/api/hevc').then(v => { if (!live() || !v.supported) return; $('cpHevc').hidden = false; $('cpHevcV').textContent = v.version || ''; $('cpHevcSt').className = 'cp-st' + (v.version ? ' on' : ''); $('cpHevcSt').textContent = v.version ? L(['就绪', 'Ready']) : L(['未安装', 'Not installed']); $('cpHevcBtn').hidden = !!v.version; }).catch(() => {});
}
// 一家 AI 的额度窗口：Antigravity 有两组（Gemini 自己的、Claude / GPT 的），other=true 取后一组；5 小时排在 7 天前，标签去掉组名
const AGY_OTHER = 'Claude / GPT ';
// 额度圆环（设置 →「组件」与会话输入框底部共用）：用掉多少，≥ 70% 橙、≥ 90% 红
function aiRing(p, size, mid) {
  const c = p >= 90 ? 'var(--danger)' : p >= 70 ? 'var(--viz2)' : 'var(--accent)', sw = size >= 24 ? 3 : 2.5, R = (size - sw) / 2 - .5, C = 2 * Math.PI * R, m = size / 2;
  return `<svg width="${size}" height="${size}" viewBox="0 0 ${size} ${size}" aria-hidden="true"><circle cx="${m}" cy="${m}" r="${R}" fill="none" stroke="var(--line)" stroke-width="${sw}"/><circle cx="${m}" cy="${m}" r="${R}" fill="none" stroke="${c}" stroke-width="${sw}" stroke-linecap="round" stroke-dasharray="${(p / 100 * C).toFixed(1)} ${C.toFixed(1)}" transform="rotate(-90 ${m} ${m})"/>${mid ? `<text x="${m}" y="${m}" text-anchor="middle" dominant-baseline="central" font-size="${p >= 99.5 ? 9 : 10.5}" font-weight="700" fill="var(--ink)">${Math.round(p)}</text>` : ''}</svg>`;
}
// 什么时候重置：今天的只写钟点，别的日子带星期
function aiReset(ts) {
  const d = new Date(ts * 1000), hm = d.toLocaleTimeString(LANG === 'en' ? 'en' : 'zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false });
  return d.toDateString() === new Date().toDateString() ? hm : d.toLocaleDateString(LANG === 'en' ? 'en' : 'zh-CN', { weekday: 'short' }) + ' ' + hm;
}
function aiQuota(id, other) {
  return ((useData?.agents || []).find(a => a.id === id)?.quota?.windows || []).filter(w => w.label.startsWith(AGY_OTHER) === !!other)
    .map(w => ({ ...w, label: w.label.replace(AGY_OTHER, '') })).sort((a, b) => b.label.includes('5') - a.label.includes('5')).slice(0, 2);
}
function cpAiRender() {
  const r = pjAi; if (!r || !$('cpAi')) return;
  const ic = a => `<span class="ai-ic">${agMark(a.id, 18)}</span>`;
  const ver = v => esc(String(v || '').replace(/^codex-cli /, '').replace(/ [(]Claude Code[)]$/, ''));
  const ring = p => aiRing(p, 28);
  // 额度：一行两个窗口；Antigravity 的 Claude / GPT 那一组另起一条子行
  const quota = (id, other) => aiQuota(id, other).map(w => `<span class="cp-q">${ring(w.pct)}<span><b>${Math.round(w.pct)}%</b><small>${esc(ndsWindowLabel(w.label))}${w.resets ? ' · ' + aiReset(w.resets) : ''}</small></span></span>`).join('');
  const hasUse = id => (useData?.agents || []).some(a => a.id === id);
  const node = (cpEng?.components || []).find(c => c.id === 'node');
  const pi = (r.installed || []).find(a => a.id === 'pi') || (r.missing || []).find(a => a.id === 'pi');
  const piReady = (r.installed || []).some(a => a.id === 'pi');
  const piRow = pi ? `<div class="ai-row">${ic(pi)}<div class="lb"><b translate="no">Pi<span class="tg">${L(['Bot 引擎', 'Bot engine'])}</span></b><small class="mono" translate="no">${esc(pi.version || cpEng?.version || '')}</small></div>${piReady ? cpSt(1, L(['就绪', 'Ready'])) + `<button class="mini" onclick="sdkOpen()">${L(['管理', 'Manage'])}</button>` : pi.installed ? cpSt(0, L(['未配置模型', 'No model'])) + `<button class="mini pri" onclick="llmOpen('chat')">${L(['配置模型', 'Configure'])}</button>` : cpSt(0, L(['未准备', 'Not set up'])) + `<button class="mini pri" onclick="bcEngine()">${L(['准备', 'Set up'])}</button>`}</div>`
    + (node ? `<div class="ai-row cp-sub"><span class="cp-br"></span><div class="lb"><b translate="no">Node</b><small><span class="mono">${esc(node.version || '')}</span> · ${L(['Pi 自带', 'bundled with Pi'])}</small></div>${cpSt(node.installed, node.installed ? L(['就绪', 'Ready']) : L(['未准备', 'Not set up']))}</div>` : '') : '';
  const rows = (r.installed || []).filter(a => a.id !== 'pi').map(a => `<div class="ai-row">${ic(a)}<div class="lb"><b translate="no">${esc(a.id === 'antigravity' ? 'Gemini（agy）' : a.name)}</b><small class="mono" translate="no">${a.custom ? esc(a.command || '') : ver(a.version)}</small></div>${quota(a.id)}${cpSt(1, L(['就绪', 'Ready']))}${a.custom ? `<button class="mini danger-t" onclick="agDelCustom(${jsq(a.id)}, ${jsq(a.name)}, this)">${L(['删除', 'Delete'])}</button>` : hasUse(a.id) ? `<button class="mini" onclick="useOpen()">${L(['用量', 'Usage'])}</button>` : ''}</div>${quota(a.id, 1) ? `<div class="ai-row cp-sub"><span class="cp-br"></span><div class="lb"><b translate="no">${L(['Claude / GPT 模型', 'Claude / GPT models'])}</b></div>${quota(a.id, 1)}<span aria-hidden="true" style="visibility:hidden;display:contents">${cpSt(1, L(['就绪', 'Ready']))}<button class="mini" tabindex="-1">${L(['用量', 'Usage'])}</button></span></div>` : ''}`).join('');
  const miss = (r.missing || []).filter(a => a.id !== 'pi');
  const missRow = miss.length ? `<div class="ai-row"><div class="lb"><small translate="no">${esc(miss.slice(0, 6).map(a => a.name).join(W('、', ', ')))}${miss.length > 6 ? L([` 等 ${miss.length} 家`, ` and ${miss.length - 6} more`]) : ''}</small></div>${cpSt(0, L(['未安装', 'Not installed']))}<button class="mini" aria-expanded="${cpMissOpen}" onclick="cpMissOpen=!cpMissOpen;cpAiRender()">${cpMissOpen ? L(['收起', 'Hide']) : L(['查看', 'View'])}</button></div>`
    + (cpMissOpen ? `<div class="cp-miss" translate="no">${miss.map(a => `<span>${esc(a.name)} <code>${esc(a.cmd || '')}</code></span>`).join('')}</div>` : '') : '';
  put($('cpAi'), piRow + rows + missRow + `<div class="ai-row"><div class="lb"><a class="f-go" role="button" tabindex="0" style="min-width:0" onclick="agCustomForm()" onkeydown="keyAct(event,this)">${L(['手动添加（支持 ACP 的命令）', 'Add manually (ACP command)'])}</a></div></div>`);
}
// 转写模型：这里只看装没装、下载；选哪个用在「配置模型 → 语音」
async function cpAsrLoad() {
  const v = await req('/api/asr/local').catch(() => null); clearTimeout(cpT);
  if (!v || !$('cpAsr')) return;
  put($('cpAsr'), v.models.map(m => { const pct = m.total ? Math.min(99, Math.floor(m.done * 100 / m.total)) : 0, tag = v.mode === 'local' && v.model === m.id ? L(['在用', 'In use']) : v.live_model === m.id ? L(['实时', 'Live']) : '';
    return `<div class="ai-row"><span class="ai-ic">${esc(m.name[0])}</span><div class="lb"><b translate="no">${esc(m.name)}${tag && m.ready ? `<span class="tg">${tag}</span>` : ''}</b><small class="mono">${m.mb} MB${m.error ? ` · <span style="color:var(--danger)">${esc(m.error)}</span>` : ''}</small></div>${m.downloading ? cpSt(0, L([`下载中 ${pct}%`, `Downloading ${pct}%`])) : m.ready ? cpSt(1, L(['就绪', 'Ready'])) : cpSt(0, L(['未下载', 'Not downloaded'])) + `<button class="mini" onclick="asrDl('${m.id}',this).then(cpAsrLoad)">${L(['下载', 'Download'])}</button>`}</div>`; }).join(''));
  if (v.models.some(m => m.downloading) && cpOn()) cpT = setTimeout(cpAsrLoad, 1000);
}
function cpExtRender() {
  if (!state?.ext || !$('cpExtSt')) return;
  const ago = state.ext.config_ago, alive = ago !== null && ago < EXT_ALIVE, old = alive && extOld(state.ext.version, state.ext.latest);
  $('cpExtV').textContent = alive ? state.ext.version || '' : '';
  $('cpExtSt').className = 'cp-st' + (alive && !old ? ' on' : ''); $('cpExtSt').textContent = !alive ? L(['未连接', 'Not connected']) : old ? L(['需要更新', 'Update needed']) : L(['已连接', 'Connected']);
}
// 绑定客户群（客户群没有，我怎么选？）：列本机微信的群，点一个 = 设成「参与」+ 挂到这个项目 + 整理一次（同微信聊天页「建看板」那条路）
// 读取：分清「读取失败 / 真的没有会话 / 都已绑定 / 搜索无匹配」——读取失败只写原因 + 重试，不引导去打开一个没证明关着的功能；
// 重试保留目标项目、搜索与已选；切到别的项目后旧请求不覆盖
let pjGrpPid = null, pjGrpAll = null, pjGrpErr = '', pjGrpRaw = 0, pjGrpSeq = 0, pjGrpEnterprise = null;
function tsBindingReset(){if(pjGrpEnterprise){pjGrpEnterprise=null;pjGrpAll=null;pjGrpSel=new Set();pjGrpSeq++;if(dlgPjGrp.open)dlgPjGrp.close();}}
function tsBindingLive(c){return pjGrpEnterprise===c&&dlgPjGrp.open&&tsScope===c.scope&&c.namespace===tm?.namespace&&c.generation===teamPageGeneration&&!teamNeedsReopen&&$('drTmSources').open;}
async function tsScopeBind(){
  if(!tsScope?.corporate||!tsScope.canBind||!tm?.corporate_writable)return;
  pjGrpEnterprise={scope:tsScope,namespace:tm.namespace,generation:teamPageGeneration};pjGrpPid=null;pjGrpSel=new Set();$('pjGrpQ').value='';dlgPjGrp.showModal();await pjGrpLoad();
}
async function pjGrpOpen(pid) {
  pjGrpEnterprise=null;
  pjGrpPid = pid; pjGrpSel = new Set(); $('pjGrpQ').value = '';
  dlgPjGrp.showModal();
  await pjGrpLoad();
}
async function pjGrpLoad() {
  const pid = pjGrpPid, seq = ++pjGrpSeq, enterprise=pjGrpEnterprise;
  pjGrpAll = null; pjGrpErr = '';
  put($('pjGrpB'), `<p class="sub" style="padding:12px 0">${L(['正在读微信会话…', 'Loading WeChat chats…'])}</p>`);
  let r, e = '';
  try { r = await req('/api/wechat-local/chats'); if (r?.error) throw new Error(r.error); } catch (x) { e = x.message || String(x); }
  if (seq !== pjGrpSeq || pid !== pjGrpPid) return;
  if(enterprise&&!tsBindingLive(enterprise))return;
  if (e) { pjGrpErr = e; return pjGrpList(); }
  pjGrpRaw = (r.chats || []).length;
  const have = new Set((enterprise?enterprise.scope.directory.bound.filter(c=>c.bound!==0):((pj?.projects || []).find(x => x.id === pid)?.convos || [])).map(c => c.chat_id));
  // 标题写项目名、上面一行列已绑的（原来看不出这个项目已经绑了谁）
  const pn = enterprise?enterprise.scope.title:(pj?.projects || []).find(x => x.id === pid)?.name, nm = new Map((r?.chats || []).map(c => [c.username, c.name || c.username]));
  $('pjGrpH').textContent = pn ? L([`绑定群聊到「${pn}」`, `Link chats to “${pn}”`]) : L(['绑定群聊', 'Link chats']);
  pjGrpHave = [...have].map(u => ({ username: u, name: nm.get(u) || u }));
  // 群在前，单聊在后，各按最近消息；已经绑在这个项目上的不再列
  pjGrpAll = (r?.chats || []).filter(c => !have.has(c.username) && !/^(gh_|@|brand)/.test(c.username)).sort((a, b) => (b.is_group - a.is_group) || (b.last_time || 0) - (a.last_time || 0));
  pjGrpList();
}
let pjGrpSel = new Set(), pjGrpHave = [];
const pjGrpHaveHtml = () => pjGrpHave.map(c => `<div class="me-row pj-on" style="align-items:center"><input type="checkbox" checked disabled><div class="lb"><b translate="no">${esc(c.name)}</b><small>${L(['已绑定', 'Linked'])}</small></div>${pjGrpEnterprise ? '' : `<button class="mini" onclick="pjGrpUnbind(${pjGrpPid},${jsq(c.username)},${jsq(c.name)},this).then(()=>dlgPjGrp.open&&pjGrpLoad())">${L(['解绑', 'Unlink'])}</button>`}</div>`).join('');
function pjGrpList() {
  if (pjGrpErr) { put($('pjGrpB'), `<div class="wk-err" role="alert">${L(['无法读取微信会话：', 'Couldn’t load WeChat chats: '])}${esc(pjGrpErr)} · <a class="olink" role="button" tabindex="0" onclick="pjGrpLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>`); return pjGrpCount(); }
  if (!pjGrpAll) return;   // 还在读
  if (!pjGrpAll.length) { put($('pjGrpB'), pjGrpRaw ? pjGrpHaveHtml() + `<p class="sub" style="padding:12px 0">${L(['读到的会话都已绑定到该项目', 'Every chat found is already linked to this project'])}</p>`
    : `<p class="sub" style="padding:12px 22px">${L(['暂无微信会话，需先开启微信聊天记录', 'No WeChat chats. Turn on WeChat chat history first'])} <a class="f-go" onclick="dlgPjGrp.close();pfGo('weixin')" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['去打开 ›', 'Open ›'])}</a></p>`); return pjGrpCount(); }
  const q = $('pjGrpQ').value.trim().toLowerCase(), hit = pjGrpAll.filter(c => !q || (c.name || '').toLowerCase().includes(q)).slice(0, 80);
  put($('pjGrpB'), (q ? '' : pjGrpHaveHtml()) + hit.map(c => `<label class="me-row" style="cursor:pointer;align-items:center"><input type="checkbox" ${pjGrpSel.has(c.username) ? 'checked' : ''} onchange="this.checked?pjGrpSel.add(${jsq(c.username)}):pjGrpSel.delete(${jsq(c.username)});pjGrpCount()"><div class="lb"><b translate="no">${esc(c.name || c.username)}</b><small translate="no">${esc([c.is_group ? L(['群', 'Group']) : '', (c.summary || '').split('\n')[0]].filter(Boolean).join(' · '))}</small></div><span class="sub">${fmtAgo(c.last_time)}</span></label>`).join('') || `<p class="sub" style="padding:12px 22px">${L([`没有匹配「${$('pjGrpQ').value.trim()}」的会话`, `No chat matches “${$('pjGrpQ').value.trim()}”`])}</p>`);
  pjGrpCount();
}
function pjGrpCount() { const n = pjGrpSel.size; $('pjGrpOk').disabled = !n; $('pjGrpOk').textContent = n ? L([`绑定 ${n} 个`, `Link ${n}`]) : L(['绑定', 'Link']); $('pjGrpN').textContent = n ? L([`已选 ${n} 个`, `${n} selected`]) : ''; }
async function pjGrpPick(btn) {
  btn.disabled = true;
  const pick = (pjGrpAll || []).filter(c => pjGrpSel.has(c.username));
  const enterprise=pjGrpEnterprise;
  if(enterprise){
    if(!tsBindingLive(enterprise)||!tm?.corporate_writable){btn.disabled=false;return}
    for(const c of pick){
      try{await tsRequest('/api/teams/sources',{binding:{...enterprise.scope.target,chat_id:c.username,name:c.name||c.username,confirm:true}})}catch(e){if(tsBindingLive(enterprise)){btn.disabled=false;toast('✗ '+e.message)}return}
      if(!tsBindingLive(enterprise))return;pjGrpSel.delete(c.username);
    }
    dlgPjGrp.close();pjGrpEnterprise=null;toast(L(['已绑定，消息尚未共享。需逐群确认共享范围。','Linked locally. Messages are not shared until you confirm each scope.']));return tsScopeOpen(enterprise.scope.target);
  }
  for (const c of pick) {
    const a = await post('/api/work/convo', { platform: WK_P, chat_id: c.username, relation: 'participate', days: 30, name: c.name || '' });
    if (a.error) { btn.disabled = false; return toast('✗ ' + a.error); }
    const b = await post('/api/work/projects', { id: pjGrpPid, add_convo: { platform: WK_P, chat_id: c.username } });
    if (b.error) { btn.disabled = false; return toast('✗ ' + b.error); }
    postT('/api/work/convo/update', { platform: WK_P, chat_id: c.username }).then(() => { if (view === 'pj') loadPj(); });
  }
  dlgPjGrp.close();
  toast(L([`已绑定 ${pick.length} 个，正在整理最近 30 天的消息`, `Linked ${pick.length}; organizing the last 30 days`]));
  loadPj(); if (view === 'wk') loadWk();
}
// 项目的群和会话：居中弹窗，一行一个（头像字 + 名字 / 群或单聊 + 解绑），底下再绑
function pjCvOpen(pid) {
  const p = (pj?.projects || []).find(x => x.id === pid);
  if (!p) return dlgPjCv.close();
  if (!(p.convos || []).length) { dlgPjCv.close(); return pjGrpOpen(pid); }
  $('pjCvT').textContent = L([`「${p.name}」的绑定群聊`, `Chats of “${p.name}”`]); $('pjCvH').textContent = '';
  put($('pjCvB'), `<div class="ai-list">${p.convos.map((c, i) => { const n = p.groups?.[i] || c.name || c.chat_id; return `<div class="ai-row"><div class="lb"><b><a class="pj-gn" onclick="dlgPjCv.close();wxGoto(${jsq(c.chat_id)})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(n)}</a></b><small>${/@chatroom$/.test(c.chat_id) ? L(['群', 'Group']) : L(['单聊', 'Direct chat'])}</small></div><button class="mini" onclick="pjGrpUnbind(${pid},${jsq(c.chat_id)},${jsq(n)},this)">${L(['解绑', 'Unlink'])}</button></div>`; }).join('')}</div>`
    + `<div class="ai-ft"><a class="f-go" style="min-width:0" onclick="dlgPjCv.close();pjGrpOpen(${pid})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['＋ 再绑定群聊', '+ Link more chats'])}</a></div>`);
  if (!dlgPjCv.open) { dlgPjCv.showModal(); document.activeElement?.blur(); }
}
// 解绑：从项目摘掉；没有别的在做项目挂着它，就停掉整理（不再读这个群的新消息）。已整理出的条目留在项目里
async function pjGrpUnbind(pid, chat, name, el) {
  const other = (pj?.projects || []).some(x => x.id !== pid && x.status !== 'done' && (x.convos || []).some(c => c.chat_id === chat));
  if (await askPop(el, { title: L([`解绑「${name}」？`, `Unlink “${name}”?`]), msg: other ? L(['只从该项目移除；仍关联另一个项目，群照常整理', 'Removed from this project only; another project still uses it']) : L(['群内的新消息不再整理；已整理出的条目留在该项目中', 'New messages are no longer organized; existing items stay in this project']), input: false, ok: L(['解绑', 'Unlink']) }) === null) return;
  const r = await post('/api/work/projects', { id: pid, remove_convo: { platform: WK_P, chat_id: chat } });
  if (r.error) return toast('✗ ' + r.error);
  const off = other ? {} : await post('/api/work/convo', { platform: WK_P, chat_id: chat, enabled: false });
  toast(off.error ? '✗ ' + off.error : L(['已解绑', 'Unlinked']));
  await loadPj(); if (view === 'wk') loadWk();
  if (dlgPjCv.open) pjCvOpen(pid);
}
// 换目录：选新文件夹接上，再移除旧的（旧目录里的会话还能在本机找到，但不再列在这个项目里——AI 的会话记录跟目录走，换了目录接不上）
async function pjDirSwap(pid, cid, el) {
  let dir = null;
  try { dir = (await postJ('/api/files/pick', {})).path; } catch (e) { return toast(e.message); }
  if (!dir) return;
  if (await askPop(el, { title: L(['更换到该目录？', 'Switch to this folder?']), msg: dir + '\n' + L(['旧目录中的 AI 会话不再列在该项目中（Claude Code / Codex 的会话跟随目录，更换后无法接续）', 'Sessions in the old folder leave this project (they are tied to their folder)']), input: false, ok: L(['换', 'Switch']) }) === null) return;
  if (!(await pjAddDir(dir, pid))) return;
  await postJ('/api/agent/projects/remove', { id: cid }).catch(e => toast(e.message));
  loadPj(); if (view === 'wk') loadWk();
}
async function pjDirDel(cid, dir, el) {
  if (await askPop(el, { title: L([`移除目录 ${dir}？`, `Remove ${dir}?`]), msg: L(['运行中的 AI 将停止；会话记录保留在本机', 'Running sessions stop; their history stays on this computer']), input: false, danger: true, ok: L(['移除', 'Remove']) }) === null) return;
  await postJ('/api/agent/projects/remove', { id: cid }).catch(e => toast(e.message));
  loadPj(); if (view === 'wk') loadWk();
}
// 发现：你用 AI 干过活、没加进来的目录；可各成一个项目，也可并到已有项目
// 弹窗里的目录列表在打开时冻结：加入过程中 loadPj 会重读「发现的目录」，不能再按变化后的序号取
let pjFoundView = [], pjFoundBad = [], pjFoundSum = '';
function pjFoundOpen() { pjFoundView = (pjFound || []).slice(); pjFoundBad = []; pjFoundSum = ''; pjFoundRender(); dlgPjFound.showModal(); }
function pjFoundRender() {
  const ps = (pj?.projects || []).filter(p => p.status !== 'done'), to = $('pjFoundTo')?.value ?? '', bad = d => pjFoundBad.find(x => x.dir === d);
  put($('pjFoundB'), (pjFoundSum ? `<div class="wk-err" role="alert" style="margin:0 0 8px">${esc(pjFoundSum)}</div>` : '') + pjFoundView.map((f, i) => `<label class="me-row" style="align-items:center;cursor:pointer"><input type="checkbox" class="pjF" value="${i}"${bad(f.dir) ? ' checked' : ''} onchange="pjFoundBtn()"><div class="lb"><b class="mono" translate="no">${esc(pjShort(f.dir))}</b>${bad(f.dir) ? `<small style="color:var(--danger)">${L(['未添加：', 'Not added: '])}${esc(bad(f.dir).err)}</small>` : ''}<small>${esc(f.agents.map(agName).join(' · '))} · ${L([`${f.sessions} 个会话`, `${f.sessions} sessions`])} · ${fmtAgo(f.last)}</small>${/(^|[\\/])(tmp|temp|[^\\/]*test[^\\/]*)([\\/]|$)/i.test(f.dir) ? `<small style="color:var(--warn)">${L(['疑似临时或测试目录', 'Looks like a temp or test folder'])}</small>` : ''}</div></label>`).join('')
    + `<div style="display:flex;gap:8px;padding:14px 16px;border-top:1px solid var(--line);align-items:center"><nt-select id="pjFoundTo" class="mini" onchange="pjFoundBtn()"><option value="">${L(['各成一个项目', 'Each as its own project'])}</option>${ps.map(p => `<option value="${p.id}">${L(['并到：', 'Into: '])}${esc(p.name)}</option>`).join('')}</nt-select><span class="grow"></span><button class="mini" onclick="dlgPjFound.close()">${L(['取消', 'Cancel'])}</button><button class="mini pri" id="pjFoundGo" onclick="pjFoundAdd(this)"></button></div>`);
  if (to) $('pjFoundTo').value = to;   // 重画后保留「并到」的选择
  pjFoundBtn();
}
// 默认一个不勾；按钮写点了的后果（原来全勾、只写「加进来」，一点就建出一批不要的项目）
function pjFoundBtn() {
  const n = document.querySelectorAll('.pjF:checked').length, to = $('pjFoundTo'), b = $('pjFoundGo');
  b.disabled = !n;
  b.textContent = !n ? L(['选择目录', 'Pick folders']) : to.value ? L([`关联到「${to.selectedOptions[0].text.replace(/^并到：/, '')}」（${n} 个目录）`, `Add ${n} to ${to.selectedOptions[0].text}`]) : L([`创建 ${n} 个项目`, `Create ${n} projects`]);
}
// 批量加入（83B）：提交时冻结勾选的路径与目标项目；逐个记成败，最后统一刷新一次；全成才关，部分失败留着弹窗——
// 成功的移走，失败的保持勾选并写原因，再点只发失败的
async function pjFoundAdd(btn) {
  if (btn.getAttribute('aria-busy')) return;
  const to = $('pjFoundTo').value ? +$('pjFoundTo').value : null, dirs = [...document.querySelectorAll('.pjF:checked')].map(x => pjFoundView[+x.value]?.dir).filter(Boolean);
  if (!dirs.length) return;
  const agents = (await req('/api/agent/ai').catch(() => ({}))).installed?.filter(a=>a.ready!==false).map(a => a.id) || [];
  if (!agents.length) return toast(L(['没有可用的 AI，需检查本机 AI 或准备 Pi 执行组件', 'No AI is ready. Check installed agents or prepare Pi.']));
  btn.setAttribute('aria-busy', 'true');
  const ok = [], bad = [];
  for (const dir of dirs) {
    try { await postJ('/api/agent/projects', { dir, agents, project_id: to ?? undefined }); ok.push(dir); } catch (e) { bad.push({ dir, err: e.message || String(e) }); }
  }
  btn.removeAttribute('aria-busy');
  await loadPj(); if (view === 'wk') loadWk();
  if (!bad.length) { dlgPjFound.close(); return toast(L([`已加入 ${ok.length} 个目录`, `Added ${ok.length} folders`])); }
  pjFoundView = pjFoundView.filter(f => !ok.includes(f.dir));
  pjFoundBad = bad;
  pjFoundSum = ok.length ? L([`已加入 ${ok.length} 个，${bad.length} 个失败，失败项仍保持选中`, `${ok.length} added, ${bad.length} failed; the failed ones stay ticked`]) : L([`${bad.length} 个均未加入，可重试`, `None of the ${bad.length} were added`]);
  pjFoundRender();
  $('pjFoundGo').focus();
}

