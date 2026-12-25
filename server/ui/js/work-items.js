async function loadWk() {
  const aiGeneration=teamPageGeneration, cur0 = wkCur, pg0 = cur0 > 0 ? fetch('/api/work/project?id=' + cur0).then(x => x.json()).catch(() => null) : null;   // 项目页和项目清单一起取
  if (!tm) await tmFetch();
  if (!wkKbT) wkKbT = (await fetch('/api/kb').then(x => x.json()).catch(() => ({}))).topics || [];
  // 本机 AI 检测慢（每家 --version，见 loadPj），不等它
  req('/api/agent/ai').then(x=>{if(aiGeneration===teamPageGeneration)pjAi=x}).catch(()=>{if(aiGeneration===teamPageGeneration)pjAi=null});
  const [r] = await Promise.all([wkPjsLoad(), req('/api/projects').then(x => pj = x).catch(() => {})]);
  if (!r || r.error) return;
  const corporateSources=new Set(Object.entries(tm?.shares||{}).filter(([src,sh])=>src.startsWith('project:')&&sh.mode==='enterprise'&&(tm.teams||[]).some(t=>t.id===sh.team&&(t.projects||[]).some(p=>p.obj===sh.obj&&p.authority==='enterprise'&&p.readable))).map(([src])=>+src.split(':')[1]));
  r.projects=r.projects.filter(p=>!corporateSources.has(p.id));
  const act = r.projects.filter(p => p.status === 'active'), done = r.projects.filter(p => p.status === 'done');
  if (wkCur == null || (wkCur > 0 && !r.projects.some(p => p.id === wkCur)) || (wkCur === 0 && !wkLoose.length)) wkCur = act[0]?.id ?? (wkLoose.length ? 0 : done[0]?.id ?? null);
  if (wkCur == null) for (const t of tm?.teams || []) { const p = (t.projects || []).find(p => p.readable && (!p.mine || p.authority==='enterprise')); if (p) { wkCur = -2; wkTm = t.id + '/' + p.obj; break; } }
  wkMine = r.mine || [];
  if (wkCur !== cur0) sideRender();   // 没指定项目时挑的那个，左栏也跟着标出来
  if (wkCur === -2) return wkTmPage();
  if (wkCur === -1) return wkMinePage();
  if (wkCur == null) return tab('pj');   // 没有项目可看：项目页有新建和示例，不另画一张空看板
  if (wkCur === 0) return wkLoosePage();
  const want = wkCur, pg = await (want === cur0 && pg0 || fetch('/api/work/project?id=' + want).then(x => x.json()).catch(() => null));
  if (!pg || pg.error || view !== 'wk' || wkCur !== want) return;
  wkPage = pg; wkPageRender();
}
const wkItemsHtml = (items, move) => ['need', 'todo', 'block', 'decision'].map(k => { const l = items.filter(i => i.kind === k); return l.length ? `<div class="wk-sec">${L(WK_KIND[k])} ${l.length}</div><div class="kb-items" style="padding:4px 8px">${l.map(it => wkItem(it, true, move)).join('')}</div>` : ''; }).join('')
  || `<p class="sub">${L(['暂无事项', 'No items yet'])}</p>`;
// 未归属页（W06）：默认未完，已结束可切过去看；过期在前。未归属不等于有问题，个人待办可以一直不归，不催
let wkLooseTab = 'open', wkLooseY = null;
function wkLoosePage() {
  wkPage = { items: wkLoose };
  const open = wkLoose.filter(i => !wkFin(i.status)), done = wkLoose.filter(i => wkFin(i.status));
  if (wkLooseTab === 'done' && !done.length) wkLooseTab = 'open';
  const today = new Date().toLocaleDateString('sv'), late = i => !!(i.due && i.due < today);
  const list = (wkLooseTab === 'open' ? open : done).slice().sort((a, b) => (wkLooseTab === 'open' ? late(b) - late(a) : 0));
  const seg = done.length ? `<span class="seg"><button class="${wkLooseTab === 'open' ? 'act' : ''}" onclick="wkLooseTab='open';wkLoosePage()">${L([`未完 ${open.length}`, `Open ${open.length}`])}</button><button class="${wkLooseTab === 'done' ? 'act' : ''}" onclick="wkLooseTab='done';wkLoosePage()">${L([`已结束 ${done.length}`, `Closed ${done.length}`])}</button></span>` : '';
  put($('wkMain'), `<div class="sub-hd" data-bar><div class="sub-hd-l"><h2 class="sub-title">${L(['未归属', 'Not in a project'])}</h2></div><div class="sub-hd-r">${seg}</div></div>`
    + `<div class="lk-pg">${list.length ? wkItemsHtml(list, wkLooseTab === 'open') : `<p class="lk-none">${L(['没有未完的事项', 'Nothing open'])}</p>`}</div>`);
  if (wkLooseY != null) { pgTo(0, wkLooseY); wkLooseY = null; }   // 归类完回到刚才读的位置
}
// 归类：记下阅读位置，保存后列表重画时滚回去；取消或失败不重画，事项留在原处
function wkLooseMove(btn, id) { wkLooseY = pgY(); wkEdit(btn, id, 'project'); }
function wkPageRender() {
  // 挂了群的项目 = 看板（周报、阶段总结、需求池、案例交给 Bot，只留「复制汇报」）；只挂知识主题的写稿项目照旧
  // 看板：挂了群的，或从评估建的（有需求条目、还没关联群）
  const pj0 = (pj?.projects || []).find(x => x.id === wkPage.project?.id);
  const board = !smp || !!wkPage.convos?.length || (wkPage.items || []).some(i => i.kind === 'need');
  if (board) {
    const p = wkPage.project;
    bdPg[p.id] = wkPage;
    const pjp = (pj?.projects || []).find(x => x.id === p.id), kbFree = (wkKbT || []).filter(t => !(wkPage.topics || []).some(x => x.id === t.id));
    // 刚建的项目什么都没接：先选从哪开始，不画空看板
    const bare = !smp && !!pjp && !(pjp.dirs || []).length && !['convos', 'items', 'topics', 'outputs', 'lives', 'pieces'].some(k => wkPage[k]?.length);
    put($('wkMain'), `<div class="sub-hd" data-bar><div class="sub-hd-l">${sideHue(p.name)}<h2 class="sub-title pj-nm" translate="no" title="${L(['点击改名', 'Click to rename'])}" onclick="pjNmEdit(${p.id})">${esc(p.name)}</h2>${p.status === 'done' ? `<span class="num">${L(['已完成', 'Done'])}</span>` : ''}${wkTeamChip(p.id)}</div><div class="sub-hd-r" id="wkBdR"></div></div>${bare ? `<div class="lk-pg">${wkStartHtml(p.id, kbFree)}</div>` : '<div id="wkBd"></div>'}`);
    if (bare) return put($('wkBdR'), bdBar(p.id, wkPage, 0, []));
    return (bdMode[p.id] === 'rp' ? rpRender : bdRender)($('wkBd'), p.id);
  }
  const { project: p, items, outputs, convos, topics = [] } = wkPage, g = p.progress, pct = g.need ? Math.round((g.accepted + g.delivered) / g.need * 100) : 0;
  bdPg[p.id] = wkPage;
  const ev = items.flatMap(it => (it.events || []).filter(e => e.applied).map(e => ({ ...e, title: it.title }))).sort((a, b) => b.msg_ts - a.msg_ts).slice(0, 40);
  const outName = k => L(WK_OUT[k] || [k, k]);
  // 挂知识分类：下拉里是知识页还没挂上的分类
  const kbFree = (wkKbT || []).filter(t => !topics.some(x => x.id === t.id));
  // 空项目：三块空区块并成一张「从哪开始」。项目列表没读到时目录数不可知，不算空
  const pjp = (pj?.projects || []).find(x => x.id === p.id), bare = !!pjp && !(pjp.dirs || []).length && !convos.length && !items.length && !topics.length && !outputs.length && !(wkPage.lives || []).length;
  put($('wkMain'), `<div class="kb-hd pj-hd2" data-bar><h2 class="pj-nm" translate="no" title="${L(['点击改名', 'Click to rename'])}" onclick="pjNmEdit(${p.id})">${esc(p.name)}</h2>${bare || !smp ? '' : pjTri(p.id)}${p.status === 'done' ? `<span class="sub">${L(['已完成', 'Done'])}</span>` : ''}<span style="flex:1"></span>`
    // 页头只留一个主按钮：挂了会话是「出周报」，只挂知识分类是「出稿」（菜单里四种）；其余交付物和设置进 ⋯
    + (convos.length || items.length ? `<button class="mini pri" onclick="wkOut(${p.id},'weekly')">${L(['生成周报', 'Weekly report'])}</button>`
      : topics.length ? `<details class="more wk-out-m"><summary>${L(['生成文稿', 'Write'])}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${['post', 'script', 'storyboard', 'selection'].map(k => `<button class="ghost" onclick="wkCreate(this.closest('details'),'${k}')">${L(WK_OUT[k])}</button>`).join('')}</div></details>` : '')
    + (bare || smp ? '' : `<button class="mini" onclick="pjCfgOpen(${p.id})">${L(['项目配置与关联', 'Setup & links'])}</button>`)
    + `<button class="mini" onclick="fuReg(this,${p.id})">${L(['＋ 记需求', '+ Request'])}</button>`
    + (smp ? `<button class="mini" onclick="ntOpen(${p.id})">${L(['笔记', 'Notes'])}</button>` : '')
    + wkMore((convos.length || items.length ? `<button class="ghost" onclick="wkOut(${p.id},'client_report')">${L(['生成客户交付报告', 'Delivery report'])}</button>` : '')
      + (convos.length && topics.length ? ['post', 'script', 'storyboard', 'selection'].map(k => `<button class="ghost" onclick="wkCreate(this.closest('details'),'${k}')">${L(['出', 'New '])}${L(WK_OUT[k])}</button>`).join('') : '')
      + `<hr class="wk-hr"><button class="ghost" onclick="obShare('project:${p.id}', this.closest('details'))">${L(['分享链接…', 'Share link…'])}</button>${tmShareBtn('project', p.id)}<button class="ghost" onclick="pjNmEdit(${p.id})">${L(['重命名', 'Rename'])}</button><button class="ghost" onclick="$('pjGoal')?.focus()">${L(['修改目标', 'Edit goal'])}</button>`
      + `<button class="ghost" onclick="wkPjSave({status:'${p.status === 'done' ? 'active' : 'done'}'})">${p.status === 'done' ? L(['重新打开', 'Reopen']) : L(['标为完成', 'Mark done'])}</button>`
      + `<button class="ghost" onclick="botAskFromK(${jsq(L([`/案例 项目「${p.name}」（编号 ${p.id}）`, `/case project “${p.name}” (id ${p.id})`]))})">${L(['写成案例（交给 Bot）', 'Write a case study (via Bot)'])}</button>`
      + (items.length ? `<button class="ghost" onclick="wkOut(${p.id},'recap')">${L(['生成阶段总结', 'Write a recap'])}</button><button class="ghost" onclick="wkOut(${p.id},'backlog')">${L(['生成需求池', 'Write the backlog'])}</button>` : '')
      + `<button class="ghost danger-t" onclick="wkPjDel(this)">${L(['删除…', 'Delete…'])}</button>`) + '</div>'
    + `<input class="kb-need pj-goal" id="pjGoal" translate="no" value="${esc(p.goal || '')}" placeholder="${L(['＋ 写一句目标', '+ Add a goal'])}" aria-label="${L(['目标', 'Goal'])}" onkeydown="if(event.key==='Enter')this.blur();else if(event.key==='Escape'){this.value=this.defaultValue;this.blur()}" onblur="pjGoalSave(this,${p.id})">${obRel('project:' + p.id)}${bare ? wkStartHtml(p.id, kbFree) : pjAsHtml(p.id) + pjDirsHtml(p.id)}`
    + (items.length || convos.length ? `<div class="sub">${wkProg(g)}</div><div class="wk-bar"><i style="width:${pct}%"></i></div>` : '')
    + (!outputs.length && !convos.length && !items.length && !topics.length ? '' : wkHeroHtml(outputs, convos.length || items.length ? L(['暂无周报，生成后在此查看进展', 'No report yet. Once written, progress shows here']) : L(['暂无文稿。右上「生成文稿」可将关联的知识写成图文、口播或分镜', 'No drafts yet. Use Write to turn linked knowledge into a post or script'])))
    + (items.length || convos.length ? `<div class="kb-h">${L(['事项', 'Items'])}</div>${wkItemsHtml(items)}`
    + `<div class="kb-h">${L(['时间线', 'Timeline'])}</div>` + (ev.length ? `<div class="wk-tl">${ev.map(e => `<div class="r"><span class="d">${wkDay(e.msg_ts)}</span><span translate="no">${esc(e.title)} → ${wkSt(e.to_status)}${e.quote ? ` <span class="q">${W('「', '“')}${esc(e.quote)}${W('」', '”')}</span>` : ''}</span></div>`).join('')}</div>` : `<p class="sub">${L(['暂无变化', 'No changes yet'])}</p>`) : '')
    + (outputs.length > 1 ? `<div class="kb-h">${L(['以往交付物', 'Earlier deliverables'])}<span class="sub">${outputs.length - 1}</span></div><div class="kb-items">${outputs.slice(1).map(wkOutRow).join('')}</div>` : '')
    + (bare || (!convos.length && topics.length) ? '' : `<div class="kb-h">${L(['绑定群聊', 'Linked chats'])}<button class="mini" onclick="tsScopeOpen(${p.id})">${L(['共享范围', 'Sharing scope'])}</button></div><div class="kb-items">` + (convos.map(c => `<div class="kb-it" onclick="wxGoto(${jsq(c.chat_id)})" role="button" tabindex="0" onkeydown="keyAct(event,this)"><span class="tt" translate="no">${esc(c.name || c.chat_id)}</span><button class="ghost mini" onclick="event.stopPropagation();pjGrpUnbind(${p.id},${jsq(c.chat_id)},${jsq(c.name || c.chat_id)},this)">${L(['解绑', 'Unlink'])}</button></div>`).join('')
      + `<p style="padding:10px 16px;margin:0"><button class="pj-add" onclick="pjGrpOpen(${p.id})">${L(['＋ 绑定群聊', '+ Link chats'])}</button></p>`) + '</div>')
    // 知识主题只给写稿项目；写代码的项目（接了目录、没挂主题）不出这一块（是否所有内容都应该在这个页面呈现）
    + (bare || (!topics.length && pjp?.dirs?.length) ? '' : `<div class="kb-h">${L(['关联知识', 'Knowledge'])}</div><div class="kb-items">`
    + topics.map(t => `<div class="kb-it" onclick="wkKbGo(${t.id})" role="button" tabindex="0" onkeydown="keyAct(event,this)"><span class="tt" translate="no">${esc(t.name)}</span><span class="k">${L([`当前方案 ${t.current}`, `${t.current} current`])}</span><button class="ghost mini" onclick="event.stopPropagation();wkPjSave({remove_topic:${t.id}})">${L(['取消关联', 'Remove'])}</button></div>`).join('')
    + (kbFree.length ? `<div class="kb-it" style="cursor:default"><details class="more"><summary>${L(['＋ 关联知识', '+ Add a topic'])}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${kbFree.map(t => `<button class="ghost" onclick="wkPjSave({add_topic:${t.id}})" translate="no">${esc(t.name)}</button>`).join('')}</div></details></div>`
      : topics.length ? '' : `<p class="sub" style="padding:10px 16px;margin:0">${L(['知识页暂无主题', 'No knowledge topics yet'])}</p>`) + '</div>') + wkLivesHtml(p.id, wkPage.lives || []));
  obFill();   // 页头下的「相关」（原来只放了占位、没填）
  wkHeroFill(outputs[0]);
}
// 在做页的视觉主体：用户打开一件事，要知道「推进到哪了、能交出去什么」——答案就是最新那份交付物。
// 第三阶段：不再是渐隐的正文缩略图，改成清楚的入口——类型 · 时间 · 状态一行 → 标题 → 节选（原段落、截断处「…」）→「阅读全文」
const wkHead = b => (b || '').split('\n').map(x => x.trim()).find(Boolean) || '';
const wkWhen = o => o.since ? `<span>${wkDay(o.since)}–${wkDay(o.until - 1)}</span>` : `<span title="${esc(new Date(o.created * 1000).toLocaleString())}">${fmtAgo(o.created)}</span>`;
const wkHeroHtml = (outs, empty) => !outs.length ? `<div class="wk-hero empty"><p>${empty}</p></div>`
  : `<div class="kb-h">${L(['最新交付物', 'Latest deliverable'])}</div><article id="wkHero" class="wk-hero">`
  + `<div class="wk-hero-m"><span>${L(WK_OUT[outs[0].kind] || [outs[0].kind, outs[0].kind])}</span><i>·</i>${wkWhen(outs[0])}<i>·</i>`
  + (outs[0].status === 'delivered' ? `<span class="stt on">${L(['已交付', 'Delivered'])}</span>` : `<span>${L(['草稿', 'Draft'])}</span>`) + '</div>'
  + `<div class="wk-hero-b"><p class="sub">${L(['正在读取…', 'Loading…'])}</p></div>`
  + `<div class="wk-hero-a"><button data-oid="${outs[0].id}" onclick="wkOutOpen(${outs[0].id})">${L(['阅读全文', 'Read in full'])}</button><span class="grow"></span><span class="sub" id="wkHeroN"></span></div></article>`;
// 节选：有开头语用开头语；否则正文前一两段，共约 200 字，超出处写「…」
function wkExcerpt(r) {
  if (r.summary) return { lb: L(['开头语', 'Opening line']), ps: [r.summary] };
  const ps = [];
  let left = 200;
  for (let t of (r.body || '').split('\n').slice(1).map(x => x.trim())) {
    if (!t || /^(一句话|In short)[:：]/.test(t) || /^.{1,24}?[（(]\d+[）)]$/.test(t)) continue;   // 小标题「海鲜（3）」不算段落
    const f = /^(镜头|Shot)\s*\d+\s*\|/.test(t) && t.split('|');
    if (f) t = (f[2] || '').trim().replace(/^(字幕|台词|旁白|Caption|Line|VO)\s*[:：]\s*/, '');   // 分镜取台词
    t = t.replace(/^【[^】]{1,12}】/, '').replace(/^· /, '');
    if (!t) continue;
    const cs = [...t], over = cs.length > left;
    ps.push(over ? cs.slice(0, left).join('') + '…' : t);
    left -= cs.length;
    if (over || ps.length === 2 || left < 40) break;
  }
  return { lb: L(['正文节选', 'Excerpt']), ps };
}
async function wkHeroFill(o) {
  if (!o) return;
  const r = await fetch('/api/work/output?id=' + o.id).then(x => x.json()).catch(() => null), b = document.querySelector('#wkHero .wk-hero-b');
  if (!b || wkPage?.outputs?.[0]?.id !== o.id) return;   // 读回来时已换了一件事
  if (!r || r.error) return put(b, `<p class="sub">${L(['正文读取失败，可点击「阅读全文」重试', 'Could not load; open it to retry'])}</p>`);
  const x = r.kind === 'client_report' ? { lb: L(['开头语', 'Opening line']), ps: r.summary ? [r.summary] : [] } : wkExcerpt(r);
  put(b, `<h3 translate="no">${esc(r.kind === 'client_report' ? L(WK_OUT.client_report) : wkHead(r.body))}</h3>`
    + (x.ps.length ? `<span class="lb">${x.lb}</span>${x.ps.map(p => `<p translate="no">${esc(p)}</p>`).join('')}` : r.kind === 'client_report' ? `<p class="sub">${L(['网页报告，点「阅读全文」预览', 'HTML report — open to preview'])}</p>` : ''));
  const n = (r.meta?.used || []).length;
  $('wkHeroN').textContent = n ? L([`引用 ${n} 条方案`, `Cites ${n} solutions`]) : '';   // 固定节点只改字：返回在做时主卡 HTML 没变、不重画，原来往里追加会越加越多
}
// 以往交付物一行：主列是稿件 / 报告的真实标题（正文第一行），次列类型 · 时间 · 状态；客户交付报告是 HTML，退回类型名
const wkOutRow = o => {
  const n = L(WK_OUT[o.kind] || [o.kind, o.kind]), t = o.kind !== 'client_report' && o.title;
  return `<div class="kb-it wk-or" role="button" tabindex="0" data-oid="${o.id}" onclick="wkOutOpen(${o.id})" onkeydown="keyAct(event,this)"><div class="rt"><b translate="no">${esc(t || n)}</b>`
    + `<span>${t ? n + ' · ' : ''}${o.since ? `${wkDay(o.since)}–${wkDay(o.until - 1)} · ` : ''}${o.status === 'delivered' ? L(['已交付', 'Delivered']) : L(['草稿', 'Draft'])} · ${fmtAgo(o.created)}</span></div><i class="go" aria-hidden="true">›</i></div>`;
};
let wkKbT = null;
const wkKbGo = id => { kbSel = id; kbPg = null; tab('kb'); };
let wkMine = [];
