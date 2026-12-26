// ── 决定（NDS 28「等你拍板」）：问题 + 前提 + 原话 + 挡住的事项 + 做法；也可以暂缓到明早、进项目会话讨论、不用决定了。
//    答完可另外「记为项目原则」（确认后只在本项目采用，进长期记忆，随时可停用），只决定一次也行
let dcCur = null;
// 决定页（NDS 28 today / empty）：左边按「待处理 / 暂缓 / 已处理」列，右边看一条；答完留在原处，标「已决定」，下一步去开工资料
async function dcOpen(id, tab = 'open') {
  const hit = (home?.decisions || []).find(x => x.id === id);
  dcCur = { tab: hit ? 'open' : tab, sel: id ?? null, list: hit ? home.decisions : null, counts: null, note: '' };
  dcRender();
  drOpen('drDc');
  await dcLoad();
}
async function dcLoad(tab = dcCur?.tab) {
  if (!dcCur) return;
  const cur = dcCur;
  cur.tab = tab;
  const r = await req('/api/decisions?status=' + tab).catch(e => ({ error: e.message }));
  if (dcCur !== cur || cur.tab !== tab) return;
  if (r.error) { cur.err = r.error; cur.list ? toast(r.error) : dcRender(); return; }
  cur.err = ''; cur.list = r.list; cur.counts = r.counts;
  if (!cur.list.some(x => x.id === cur.sel)) cur.sel = cur.list[0]?.id ?? null;
  dcRender();
}
function dcRender() {
  if (!dcCur) return;
  const { tab, list, counts } = dcCur, d = (list || []).find(x => x.id === dcCur.sel);
  put($('dcHd'), esc(L(['等你决定', 'Your calls'])));
  const seg = [['open', L(['待处理', 'To handle'])], ['deferred', L(['暂缓', 'Deferred'])], ['done', L(['已处理', 'Handled'])]];
  const st = x => x.status === 'answered' ? ['n', L(['已决定', 'Decided'])] : x.status === 'cancelled' ? ['g', L(['无需决定', 'Dropped'])] : x.status === 'deferred' && (x.remind_at || 0) > Date.now() / 1000 ? ['w', L(['已暂缓', 'Deferred'])] : ['w', L(['待决定', 'To decide'])];
  const rows = !list ? dcCur.err ? errBar('', dcCur.err, 'dcLoad()') : tmLoadingState() : list.length ? list.map(x => `<button type="button" class="dc-row${x.id === dcCur.sel ? ' on' : ''}" onclick="dcCur.sel=${x.id};dcCur.note='';dcRender()"><b translate="no">${esc(x.question)}</b><small>${esc([x.project, x.blocked?.length ? L([`挡住 ${x.blocked.length} 件`, `blocks ${x.blocked.length}`]) : ''].filter(Boolean).join(' · '))}</small><span class="tg ${st(x)[0]}">${st(x)[1]}</span></button>`).join('')
    : `<div class="nds-empty">${ndsIcon(tab === 'deferred' ? 'clock' : 'check')}<span>${tab === 'open' ? L(['暂无待决定的事', 'Nothing needs your call']) : tab === 'deferred' ? L(['没有暂缓的决定', 'Nothing deferred']) : L(['近 30 天没有处理过的决定', 'Nothing handled in 30 days'])}</span></div>`;
  const left = `<div class="dc-l"><div class="seg">${seg.map(([k, t]) => `<button class="${tab === k ? 'act' : ''}" onclick="dcCur.list=null;dcRender();dcLoad('${k}')">${t}${counts?.[k] ? ' ' + counts[k] : ''}</button>`).join('')}</div><div class="dc-list">${rows}</div></div>`;
  put($('dcBody'), `<div class="dc-two${d ? '' : ' one'}">${left}${d ? `<div class="dc-r">${dcDetail(d, st(d))}</div>` : ''}</div>`);
}
function dcDetail(d, st) {
  const refs = (d.refs || []).filter(r => r.text), done = d.status === 'answered' || d.status === 'cancelled';
  const first = d.blocked?.find(i => ['raised', 'doing'].includes(i.status));
  const foot = done
    ? `${d.status === 'answered' && d.project_id ? `<button class="ghost-pill" onclick="dcRule(dcCur.list.find(x=>x.id===${d.id}),${jsq(d.answer)})">${L(['记为项目原则', 'Keep as a project rule'])}</button>` : ''}<span class="grow"></span>${first && d.project_id ? `<button class="btn-ok" onclick="drClose('drDc');aiGive(null,{pid:${d.project_id},item:${first.id},title:${jsq(first.title)}})">${L(['核对开工资料 →', 'Review the brief →'])}</button>` : ''}`
    : `<button class="ghost-pill" onclick="dcAct('cancel')">${L(['先不做', 'Not now'])}</button>${d.status !== 'deferred' || (d.remind_at || 0) <= Date.now() / 1000 ? `<button class="ghost-pill" onclick="dcAct('defer')">${L(['明早提醒', 'Remind me tomorrow'])}</button>` : ''}<span class="grow"></span>${(d.options || []).map((o, i) => `<button class="${i ? 'ghost-pill' : 'btn-ok'}" onclick="dcAct('answer',${jsq(o)})">${esc(o)}</button>`).join('')}`;
  return `<div class="dc">
    <div class="dc-top"><span class="sub">${esc(d.project || L(['个人', 'Personal']))}</span><span class="tg ${st[0]}">${st[1]}</span></div>
    <h3 translate="no">${esc(d.question)}</h3>
    ${done && d.answer ? `<div class="dv-note n">${ndsIcon('check')}<span><b translate="no">${esc(d.answer)}</b><small>${esc([d.note, d.answered_at ? fuRel(d.answered_at, true) : ''].filter(Boolean).join(' · '))}</small></span></div>` : ''}
    ${d.status === 'deferred' && d.remind_at ? `<p class="sub">${L(['到点提醒：', 'Reminder: '])}${fmtAt(d.remind_at)}</p>` : ''}
    ${d.premise ? `<div class="dc-sec"><small>${L(['依据', 'Premise'])}</small><p translate="no">${esc(d.premise)}</p></div>` : ''}
    ${refs.length ? `<div class="dc-sec"><small>${L(['原话', 'In their words'])}</small>${refs.map(r => `<q translate="no">${wxEmo(esc(r.text))}</q>${r.ref ? `<button class="nds-link" onclick="dcRef(${jsq(r.ref)})">${L(['查看原文 ↗', 'Open source ↗'])}</button>` : ''}`).join('')}</div>` : ''}
    ${d.blocked?.length ? `<div class="dc-sec"><small>${L([`影响的工作 · ${d.blocked.length} 件`, `Affected work · ${d.blocked.length}`])}</small>${d.blocked.map((i, n) => `<div class="dc-item"><span class="num">${n + 1}</span><span class="grow" translate="no">${esc(i.title)}</span><span class="sub" translate="no">${esc(i.owner || '')}</span><span class="tg g">${wkSt(i.status)}</span></div>`).join('')}</div>` : ''}
    ${d.suggestion ? `<div class="dc-sec dc-sug"><small>${L(['AI 的建议', 'AI suggests'])}</small><p translate="no">${esc(d.suggestion)}</p></div>` : ''}
    ${done ? '' : `<div class="dc-sec"><small>${L(['补充一句（可留空）', 'Add a note (optional)'])}</small><input id="dcNote" maxlength="1000" value="${esc(dcCur.note)}" oninput="dcCur.note=this.value"></div>
    <div class="dc-more">${d.project_id ? `<button class="nds-link" onclick="dcTalk()">${L(['进项目会话讨论', 'Discuss in a project chat'])}</button>` : ''}</div>`}
    <p class="sub">${L([`${d.asker || 'AI'} 提出 · ${fuRel(d.created, true)}`, `Raised by ${d.asker || 'AI'} · ${fuRel(d.created, true)}`])}</p></div>
    <footer class="dc-ft">${foot}</footer>`;
}
function dcRef(ref) {
  const m = /nuttle:([^/\s]+)\/([^/\s]+)\/(\S+)/.exec(ref);
  if (!m && !/^https?:/.test(ref)) return toast(L(['原文出处无法打开', 'Cannot open this source']));
  drClose('drDc');
  return m ? openThread({ platform: m[1], kind: m[2], id: m[3] }) : openUrl(ref);
}
async function dcAct(action, answer) {
  const d = dcCur?.list?.find(x => x.id === dcCur.sel);
  if (!d) return;
  const b = { id: d.id, rev: d.rev, action, note: dcCur.note };
  if (action === 'answer') b.answer = answer;
  if (action === 'defer') { const t = new Date(); t.setDate(t.getDate() + 1); t.setHours(9, 0, 0, 0); b.remind_at = Math.floor(t / 1000); }
  let r;
  try { r = await postJ('/api/decisions', b); }
  catch (e) { toast(e.message); return; }
  if (home?.decisions) home.decisions = home.decisions.filter(x => x.id !== d.id);
  nwRender?.();
  if (action === 'answer') { Object.assign(d, r, { blocked: d.blocked, project: d.project }); dcCur.note = ''; dcRender(); dcLoad(dcCur.tab); toast(L([`已决定：${answer}`, `Decided: ${answer}`])); return; }
  toast(action === 'defer' ? L(['明早 9 点再提醒', 'Will remind you at 9 tomorrow']) : L(['已撤下', 'Removed']));
  dcCur.note = ''; dcLoad(dcCur.tab);
}
// 记为项目原则：另一步确认，只在本项目采用；之后在长期记忆里可改、可删
async function dcRule(d, answer) {
  const text = await pmAsk({ title: L(['记为项目原则', 'Keep as a project rule']), msg: L(['本项目以后遇到同类取舍，AI 按此执行。只在本项目采用，可在长期记忆中修改或删除。', 'For this project, AI will follow this on similar calls. Project only; edit or delete it in long-term memory.']), value: `${d.question} → ${answer}`, ok: L(['确认采用', 'Adopt']) });
  if (text == null || !text.trim()) return;
  const m = await req('/api/bot/memory?size=1').catch(e => ({ error: e.message }));
  if (m.error) return toast(m.error);
  try { await postJ('/api/bot/memory', { content: text.trim(), scope: 'project', project_id: String(d.project_id), source: `decision:${d.id}`, namespace: m.namespace, epoch: m.epoch }); toast(L(['已记为项目原则', 'Saved as a project rule'])); }
  catch (e) { toast(e.message); }
}
async function dcTalk() {
  const { d } = dcCur;
  drClose('drDc');
  const text = `${L(['需要一起确定：', 'Need to settle: '])}${d.question}\n${(d.options || []).map((o, i) => `${i + 1}. ${o}`).join('\n')}${d.premise ? '\n' + L(['依据：', 'Premise: ']) + d.premise : ''}`;
  await navigator.clipboard?.writeText(text).catch(() => { });
  wkGo(d.project_id);
  toast(L(['问题已复制，可在项目会话中粘贴讨论；该决定仍留在等你拍板', 'Question copied — paste it in a project chat; the decision stays in Needs you']));
}
