// 首页「今天」（精简版）：
// 页签 需要我行动 / 需要判断 / 等待对方；行动：最该先做的一件（fuHero）排首行，其余 对不上 → 到日子 → @你；已承诺的、等你回的邮件过了 TD_FEW 条就各收成一行一组（承诺的按项目），点开才列；
// 行里不写「查看 / 标记完成」，整行点开详情。逾期提醒（我的待办、截止日已过）单列一小框，「结束」= 标记完成，提示条里可撤销；点标题看详情、改日期
const tdLate = i => i.kind === 'todo' && !!i.due && i.due < fuYmd(new Date());
const TD_FEW = 8;
let tdTab = 'act';
const tdPn = i => esc((fuData?.projects || []).find(p => p.id === i.project_id)?.name || '');
function tdItem(i, g, bare) {   // bare：已经按项目分好组，行里不再写项目名
  const open = `fuCard(${i.id})`;
  if (g === 'off') { const e = fuPend(i); return fuRow({ t: esc(i.title) + (e?.quote ? `<small>${W('「', '“')}${wxEmo(esc(e.quote))}${W('」', '”')}</small>` : ''), st: L([`${fuMd(e.msg_ts)} 群里说`, `in chat ${fuMd(e.msg_ts)}`]), cls: 'warn', open }); }
  if (g === 'mine') { const d = Math.floor((Date.now() / 1000 - i.created) / 86400); return fuRow({ t: esc(i.title), sm: bare ? '' : tdPn(i), st: d ? L([`承诺后 ${d} 天`, `promised ${d}d ago`]) : L(['今天承诺', 'promised today']), cls: '', open }); }
  const [st, cls] = fuDue(i.due), late = cls === 'hot' && i.due < fuYmd(new Date());
  return fuRow({ t: esc(i.title), sm: tdPn(i), st: late ? L([`截止 ${fmtYmd(i.due)} · 已过 ${fuLateDays(i.due)} 天`, `due ${fmtYmd(i.due)} · ${fuLateDays(i.due)}d overdue`]) : st, cls, open });
}
const tdBy = (list, key) => { const m = new Map(); for (const i of list) m.set(key(i), [...m.get(key(i)) || [], i]); return [...m].sort((a, b) => b[1].length - a[1].length); };
const tdOld = l => `<small>${(n => L([`最久 ${n} 天`, `oldest ${n}d`]))(Math.max(...l.map(i => Math.max(0, Math.floor((Date.now() / 1000 - i.created) / 86400)))))}</small>`;
function tdAct() {
  const g = fuGroups(fuData?.items || []), h = fuHero(), hid = h?.x.id, not = i => i.id !== hid, mine = g.mine.filter(not), many = mine.length > TD_FEW;
  const mails = (mb?.awaiting || []).map(m => fuRow({ t: esc(m.subject || L(['（无主题）', '(no subject)'])), sm: esc(m.from_name || ''), st: fuRel(m.at, true), act: L(['无需回复 ›', 'No reply ›']), go: `mbDismiss(${jsq(m.id)})`, open: `mbOpenMail(${jsq(m.id)})` }));
  const rows = [...(h ? [fuRow({ t: esc(h.x.title), sm: esc(h.pn), st: esc(h.why), cls: h.cls, open: `fuCard(${hid})`, rc: 'top' })] : []),
    ...g.off.filter(not).map(i => tdItem(i, 'off')), ...g.due.filter(i => not(i) && !tdLate(i)).map(i => tdItem(i, 'due')),
    ...fuAtRows(fuData?.at, null, true), ...many ? [] : mine.map(i => tdItem(i, 'mine')), ...mails.length > TD_FEW ? [] : mails];
  const folds = [...many ? tdBy(mine, tdPn).map(([k, l]) => lkFold('p:' + k, k || L(['不属于项目', 'No project']), l.map(i => tdItem(i, 'mine', true)).join(''), { n: l.length, end: tdOld(l), by: 'tdAct' })) : [],
    ...mails.length > TD_FEW ? [lkFold('mail', L(['等你回的邮件', 'Emails to answer']), mails.join(''), { n: mails.length, by: 'tdAct' })] : []];
  return { g, rows, folds, late: g.due.filter(i => not(i) && tdLate(i)), n: rows.filter(r => !r.includes('rw faded')).length + (many ? mine.length : 0) + (mails.length > TD_FEW ? mails.length : 0) };
}
// 逾期提醒一次全结束（原来 9 条要点 9 次）。先确认；结束后提示条里可一次撤销
async function tdEndAll(el) {
  const was = tdAct().late.map(i => [i.id, i.status]);
  if (!was.length || !await askPop(el, { input: false, title: L([`结束这 ${was.length} 条逾期提醒？`, `End these ${was.length} overdue reminders?`]), ok: L(['全部结束', 'End all']) })) return;
  let n = 0;
  for (const [id] of was) { const r = await post('/api/work/item', { id, status: 'done' }); if (r.error) { toast('✗ ' + r.error); break; } n++; }
  if (n) toast(L([`已结束 ${n} 条`, `Ended ${n}`]), { label: L(['撤销', 'Undo']), run: async () => { for (const [id, st] of was.slice(0, n)) await postT('/api/work/item', { id, status: st }); fuRefresh(); } });
  fuRefresh();
}
// 等待对方：这一页回答「谁欠我什么」——按人分组（件数多的在前，写最久等了几天），过了 TD_FEW 条一人收成一行；三周以上没动静的收进最后一组「久未回应」
function tdWaitHtml(wait) {
  const day = s => Math.max(0, Math.floor((Date.now() / 1000 - s) / 86400)), old = i => day(i.created) >= 21;
  const row = i => fuRow({ t: esc(i.title), sm: tdPn(i), st: fuRel(i.created), open: `fuCard(${i.id})` });
  const stale = wait.filter(old), by = tdBy(wait.filter(i => !old(i)), i => i.owner || L(['未注明负责人', 'Unassigned'])), many = wait.length - stale.length > TD_FEW;
  return `<div class="gc td-box">` + by.map(([k, l]) => many ? lkFold('w:' + k, esc(k), l.map(row).join(''), { n: l.length, end: tdOld(l), by: 'tdWait' }) : `<div class="gh"><b translate="no">${esc(k)}</b><span>${l.length}</span>${tdOld(l)}</div>${l.map(row).join('')}`).join('')
    + (stale.length ? lkFold('old', L(['久未回应', 'No reply']), stale.map(i => fuRow({ t: esc(i.title), sm: esc(i.owner || ''), st: fuRel(i.created), open: `fuCard(${i.id})` })).join(''), { n: stale.length, end: `<small>${L(['三周以上', '3+ weeks'])}</small>`, by: 'tdWait', open: !by.length }) : '') + `</div>`;
}
// 今天要你动手的件数（「需要我行动」页签与「⌄」里同一个数）：不含逾期提醒
const tdCount = () => tdAct().n;
const tdGo = k => { tdTab = k; $('scWrap').scrollTop = 0; tdRender(); };
// 需要判断：一张列表分组，同一个判断只出现一次——
// 事项判断只取 fuChk（/api/home 的 suggest 是它的子集，首页不再另列）；知识争议、事物确认来自 /api/home；其余「其他待处理」照旧。
// 一次只展开一组（默认第一组），其余只留标题行。没内容的组不出现；行里不写动作，点开进原有的核对弹窗 / 知识页 / 事物页
// 「需要判断」有几件；首页「等你拍板」的数 = 它 + 需要我行动。「提醒」「在做但无进展」只是顺手看一眼，不算
const tdJn = g => (home?.decisions || []).length + g.chk.length + (home?.kb_conflicts || []).length + (home?.things_pending || []).filter(t => !t.new).length + (home ? todoHtml().n : 0);
function tdJudge(g, stale) {
  const gs = [];
  const grp = (k, t, sub, rows) => rows.length && gs.push([k, t, sub, rows]);
  const items = g.chk.map(it => { const e = fuEv(it) || {}, old = e.applied === 1;
    return fuRow({ t: esc(it.title), sm: e.msg_ts ? esc(fuMd(e.msg_ts) + ' ' + L(['群里', 'in chat']) + (e.quote ? W('：「', ': “') + e.quote + W('」', '”') : '')) : '',
      st: old ? L([`${wkSt(e.to_status)} · 待核实`, `${wkSt(e.to_status)} · to verify`]) : `${wkSt(e.from_status || it.status)} → ${wkSt(e.to_status)}`, cls: old ? '' : 'warn', open: `fuCheck(fuData.items.filter(x=>x.id===${it.id}))` }); });
  const cs = home?.kb_conflicts || [], tps = [...new Set(cs.map(c => c.topic))];
  const kb = cs.map(c => fuRow({ t: esc(c.title), sm: esc((c.relation === 'contradict' ? L(['另一说：', 'Other view: ']) : L(['拟取代：', 'Would replace: '])) + (c.target_title || '')), st: tps.length > 1 ? esc(c.topic) : '', open: `kbGoClaim(${c.topic_id},${c.id})` }));
  const ts = (home?.things_pending || []).filter(t => !t.new), merge = ts.length;
  const th = ts.map(t => { const al = (t.aliases || []).filter(a => a !== t.name);
    return fuRow({ t: esc(t.name), sm: al.length ? esc(L(['也写作 ', 'aka ']) + al.join(W('、', ', '))) : '', st: t.new ? '' : L(['并入别名', 'Merge alias']), open: `tgGo(${t.id})` }); });
  const other = home ? todoHtml() : { n: 0 };
  const dec = (home?.decisions || []).map(d => fuRow({ t: esc(d.question), sm: esc([d.project, d.blocked?.length ? L([`挡住 ${d.blocked.length} 件`, `blocks ${d.blocked.length}`]) : ''].filter(Boolean).join(' · ')), st: L(['待决定', 'To decide']), cls: 'warn', open: `dcOpen(${d.id})` }));
  grp('decide', L(['等你决定', 'Your calls']), '', dec);
  grp('items', L(['事项判断', 'Item calls']), '', items);
  grp('kb', L(['知识争议', 'Knowledge conflicts']), tps.length === 1 ? esc(tps[0]) : '', kb);
  grp('things', L(['事物确认', 'Things to confirm']), merge ? L([`${merge} 条并入别名`, `${merge} alias merges`]) : '', th);
  if (other.n) gs.push(['other', L(['其他待处理', 'Other']), '', [other.html], other.n]);
  const rm = home ? remindRows() : [];
  if (rm.length) gs.push(['remind', L(['提醒', 'Reminders']), '', [`<div class="td-list">${rm.join('')}</div>`], rm.length]);
  if (stale) gs.push(['stale', L(['在做但无进展', 'Stalled']), '', [stale], g.stale.length]);
  return gs.map(([k, t, sub, rows, n], i) => lkFold('j:' + k, t, rows.join(''), { n: n ?? rows.length, end: sub ? `<small translate="no">${sub}</small>` : '', by: 'tdJudge', open: !i })).join('');
}
function tdRender() {
  const { g, rows, folds, late, n } = tdAct(), wait = g.wait, best = Object.entries(g.stale.reduce((m, i) => (m[i.project_id] = (m[i.project_id] || 0) + 1, m), {})).sort((a, b) => b[1] - a[1])[0];
  if (tdTab === 'wait' && !wait.length) tdTab = 'act';
  const jn = tdJn(g);
  const tb = (k, t, c) => `<button type="button" aria-pressed="${tdTab === k}" onclick="tdGo('${k}')">${t}${c ? `<span class="num">${c}</span>` : ''}</button>`;
  put($('scR'), `<div class="seg-pill td-tabs">${tb('act', L(['需要我行动', 'Needs me']), n)}${tb('judge', L(['需要判断', 'To decide']), jn)}${wait.length ? tb('wait', L(['等待对方', 'Waiting on others']), wait.length) : ''}</div>`);
  const empty = (b, s) => dsNone('check', b, s);
  const none = !(fuData.projects || []).some(p => p.convos?.length);
  let body;
  if (tdTab === 'judge') {
    const stale = best ? `${fuRow({ t: L([`${g.stale.length} 条在做超过三周无进展`, `${g.stale.length} in progress with no news for 3+ weeks`]), sm: esc((fuData.projects || []).find(p => p.id === +best[0])?.name || ''), open: `wkGo(${best[0]})` })}` : '';
    body = (s => s ? `<div class="td-judge">${s}</div>` : empty(L(['暂无需要你判断的事', 'Nothing to decide']), L(['AI 的申请、知识矛盾与待核对的判断显示在此', 'AI requests, knowledge conflicts and calls to check show up here'])))(tdJudge(g, stale));
  } else if (tdTab === 'wait') body = tdWaitHtml(wait);
  else body = (rows.length || folds.length ? `<div class="gc td-box">${rows.join('') + folds.join('')}</div>`
      : none ? dsNone('chat', L(['尚未跟进任何群', 'No chats followed yet']), L(['在微信群右栏点击「跟进该群」后，客户提出、已到期与说法不一致的事项显示在此', 'Open a WeChat group and choose “Follow this chat”: requests, due dates and mismatches show up here']), `<button class="btn-ok" onclick="tab('wx')">${L(['打开会话', 'Open chats'])}</button>${smp ? '' : `<button class="ghost-pill" onclick="gpStart('g2')">${L(['体验示例', 'Try the sample'])}</button>`}`)
      : empty(L(['今天暂无待处理事项', 'Nothing to handle today']), L(['跟进的群中出现新的 @你、到期或说法不一致的事项时，显示在此', 'New @mentions, due dates and mismatches will show up here'])))
    + (late.length ? (l => `<div class="gc td-box quiet"><div class="gh"><b>${L(['逾期提醒', 'Overdue reminders'])}</b><span>${late.length}</span>${late.length > 1 ? `<a class="olink" role="button" tabindex="0" onclick="tdEndAll(this)" onkeydown="keyAct(event,this)">${L(['全部结束', 'End all'])}</a>` : ''}</div>${l.length > TD_FEW ? l.slice(0, 3).join('') + lkFold('late', L(['其余', 'The rest']), l.slice(3).join(''), { n: l.length - 3, by: 'tdAct' }) : l.join('')}</div>`)(late.map(i => fuRow({ t: esc(i.title), sm: tdPn(i), st: L([`截止 ${fmtYmd(i.due)}`, `due ${fmtYmd(i.due)}`]), act: L(['结束', 'End']), go: `fuSet(${i.id},{status:'done'})`, open: `fuCard(${i.id})` }))) : '');
  put($('scToday'), body);
}

