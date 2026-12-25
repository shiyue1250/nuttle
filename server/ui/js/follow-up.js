// ── 群聊跟进：首页一屏一个场景（今天 / 关注 / 项目看板），
// 看板三列、卡片详情、核对、登记、汇报。全部从事项与经过算，只写程序能确定的事实；不调模型 ──
let fuData = null, fuAt = 0, mbAt = 0, fuBusy = false;
const FU_DONE = ['accepted', 'done', 'resolved', 'dropped', 'noted'];
const fuDay0 = (d = new Date()) => { const x = new Date(d); x.setHours(0, 0, 0, 0); return x; };
const fuYmd = d => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
const fuMd = t => { const d = new Date(t * 1000); return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`; };
// 日期说成 今天 / 昨天 / 明天，其余 月-日；带时间时今天只写几点
function fuRel(t, hm) {
  const d = new Date(t * 1000), n = Math.round((fuDay0(d) - fuDay0()) / 86400000), h = d.toTimeString().slice(0, 5);
  const w = n === 0 ? L(['今天', 'Today']) : n === -1 ? L(['昨天', 'Yesterday']) : n === 1 ? L(['明天', 'Tomorrow']) : fuMd(t);
  return hm ? (n === 0 ? h : `${w} ${h}`) : w;
}
// 截止日 → [文字, 急不急]
function fuDue(due) {
  const n = Math.round((new Date(due + 'T00:00:00') - fuDay0()) / 86400000);
  return n < 0 ? [L([`过期 ${-n} 天`, `${-n}d overdue`]), 'hot'] : n === 0 ? [L(['今天到期', 'Due today']), 'hot'] : n === 1 ? [L(['明天', 'Tomorrow']), ''] : [due.slice(5), ''];
}
// AI 想改、人还没看的那一步：最后一条没生效（applied=0）的 AI 经过；人动过这条就记成看过（applied=2），同后端 home.suggest
const fuPend = it => { const e = (it.events || []).filter(e => e.by === 'ai' && e.applied === 0).sort((a, b) => b.id - a.id)[0]; return e && e.to_status !== it.status ? e : null; };
const fuOff = it => ['delivered', 'accepted'].includes(it.status) && ['raised', 'doing'].includes(fuPend(it)?.to_status);   // 对不上：你说上线了，之后 AI 从群里看出还有问题
// 老数据：改规则前 AI 直接改成上线 / 验收、人一直没碰过的（by=ai），同样算待核对；依据是 AI 那条生效的经过
const fuLegacy = it => it.kind === 'need' && it.by === 'ai' && ['delivered', 'accepted'].includes(it.status) && !fuPend(it);
const fuEv = it => fuPend(it) || (fuLegacy(it) ? (it.events || []).filter(e => e.by === 'ai' && e.applied === 1 && e.to_status === it.status).sort((a, b) => b.id - a.id)[0] || null : null);
const fuChk = it => (!!fuPend(it) && !fuOff(it)) || (fuLegacy(it) && !!fuEv(it));   // 待核对：AI 判的上线 / 验收等，人还没点
const fuStale = it => it.status === 'doing' && !it.due && it.updated < Date.now() / 1000 - 21 * 86400;   // 三周以上没动静
const fuOn = it => (it.events || []).filter(e => e.applied === 1 && e.to_status === 'delivered').sort((a, b) => b.msg_ts - a.msg_ts)[0]?.msg_ts || it.updated;   // 你告诉客户的日子
// ponytail: 加类别列（cat）之前整理的需求没有类别，按标题猜一个；人在卡片里可改
const fuCat = it => it.cat || (/修|bug|错位|不能|失败|报错|异常|不显示|不刷新/i.test(it.title) ? '修复' : /新增|增加|加个|支持|接入/.test(it.title) ? '新增' : /优化|加快|提升|加大/.test(it.title) ? '优化' : '调整');
const fuCatT = c => L([c, { 新增: 'New', 修复: 'Fix', 优化: 'Improve', 调整: 'Change' }[c] || c]);
const fuClient = items => { const n = {}; items.forEach(i => { if (i.asker && !wkMe(i.asker)) n[i.asker] = (n[i.asker] || 0) + 1; }); return Object.entries(n).sort((a, b) => b[1] - a[1])[0]?.[0] || ''; };
// 今天的四组 + 等别人的 + 待核对 + 没动静的（首页「今天」与群右栏共用）
function fuGroups(items) {
  const tmr = fuYmd(new Date(Date.now() + 86400000)), open = items.filter(i => !FU_DONE.includes(i.status) && !i.dismissed);
  const soon = i => i.due && i.due <= tmr;
  return {
    due: open.filter(i => i.status !== 'delivered' && soon(i) && (i.kind === 'need' || (i.kind === 'todo' && wkMe(i.owner)))).sort((a, b) => a.due.localeCompare(b.due)),
    off: items.filter(fuOff),
    mine: open.filter(i => i.kind === 'todo' && wkMe(i.owner) && !soon(i)),
    // 等待他人：负责人不是你，且属于某个项目或是你提出的；群里别人之间的事不算你在等
    wait: open.filter(i => ['todo', 'block'].includes(i.kind) && !wkMe(i.owner) && (i.project_id != null || wkMe(i.asker))),
    chk: items.filter(fuChk), stale: open.filter(fuStale),
  };
}
const fuRow = ({ t, sm = '', st = '', cls = '', act = '', go = '', open = '', faded = false, rc = '' }) => `<div class="rw${faded ? ' faded' : ''}${rc ? ' ' + rc : ''}" role="button" tabindex="0" onclick="${open}" onkeydown="keyAct(event,this)"><div class="t" translate="no">${t}${sm ? `<small>${sm}</small>` : ''}</div>`
  + `<span class="f-st ${cls}">${st}</span>${act ? `<span class="f-go" onclick="event.stopPropagation();${go}" role="button" tabindex="0" onkeydown="keyAct(event,this)">${act}</span>` : '<span></span>'}</div>`;
// 一行事项：已到期 / 说法不一致 / 已承诺
function fuItemRow(i, g) {
  const open = `fuCard(${i.id})`;
  if (g === 'off') { const e = fuPend(i); return fuRow({ t: esc(i.title) + (e?.quote ? `<small>${W('「', '“')}${wxEmo(esc(e.quote))}${W('」', '”')}</small>` : ''), st: L([`客户 ${fuMd(e.msg_ts)} 说`, `client ${fuMd(e.msg_ts)}`]), cls: 'warn', act: L(['查看 ›', 'View ›']), go: open, open }); }
  // 天数从记下这条（答应的那天）起算（原来只写「19 天」看不出起点）
  if (g === 'mine') { const d = Math.floor((Date.now() / 1000 - i.created) / 86400); return fuRow({ t: esc(i.title), st: d ? L([`承诺后 ${d} 天`, `promised ${d}d ago`]) : L(['今天承诺', 'promised today']), cls: d >= 7 ? 'hot' : '', act: L(['标记完成 ›', 'Mark done ›']), go: `fuSet(${i.id},{status:'done'})`, open }); }
  const [st, cls] = fuDue(i.due), late = st && cls === 'hot' && i.due < fuYmd(new Date());
  // 已过期的先写原截止日；「处理」给 完成 / 改日期 / 取消 三条出路（原来只能改日子，没意义的事项结束不了）
  const lateSt = late && L([`截止 ${i.due.slice(5)} · 已过 ${fuLateDays(i.due)} 天`, `due ${i.due.slice(5)} · ${fuLateDays(i.due)}d overdue`]);
  return fuRow({ t: esc(i.title), st: lateSt || st, cls, open, act: late ? L(['处理 ›', 'Resolve ›']) : i.kind === 'need' ? L(['已上线 ›', 'Shipped ›']) : L(['标记完成 ›', 'Mark done ›']),
    go: late ? `fuLateAsk(this,${i.id})` : `fuSet(${i.id},{status:'${i.kind === 'need' ? 'delivered' : 'done'}'})` });
}
// 一组白卡：放不下的收成「还有 N 条 ›」，点开在抽屉里看全
const fuMore = {};
function fuCardGrp(key, title, rows, { em = '', wide = false, max = 4 } = {}) {
  if (!rows.length) return '';
  fuMore[key] = [title, rows];
  return `<div class="gc${wide ? ' wide' : ''}"><div class="gh"><b>${title}</b><span>${rows.length}</span>${em ? `<em translate="no">${em}</em>` : ''}</div>${rows.slice(0, max).join('')}`
    + (rows.length > max ? `<a class="rw more" onclick="fuList('${key}')" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L([`还有 ${rows.length - max} 条 ›`, `${rows.length - max} more ›`])}</a>` : '') + '</div>';
}
function fuList(key, extra = '') {
  const [t, rows] = fuMore[key] || ['', []];
  $('fuT').textContent = t;
  put($('fuB'), extra + rows.join(''));
  drOpen('drFu');
}
// @你：跟进的群里昨天到现在 @ 你的（消息自带的 @ 名单）；你引用回复过的变淡
// bare：整行即「去群里」，不再重复动作文字（首页今天）
const fuAtRows = (at, chat, bare) => (at || []).filter(c => !chat || c.chat_id === chat).flatMap(c => c.list.map(m => ({ ...m, chat: c.chat_id, name: c.name })))
  .sort((a, b) => !!a.re - !!b.re || b.ts - a.ts)
  .map(m => fuRow({ t: esc(m.text || ''), sm: esc(bare ? [m.who, m.name].filter(Boolean).join(' · ') : m.who || ''), st: fuRel(m.ts, true), faded: !!m.re, act: bare ? '' : L(['去群里 ›', 'Open ›']), go: `wxGoto(${jsq(m.chat)},${m.ts},${jsq((m.text || '').slice(0, 20))})`, open: `wxGoto(${jsq(m.chat)},${m.ts},${jsq((m.text || '').slice(0, 20))})` }));
async function fuLoad(force) {
  if (!force && (fuBusy || (fuData && Date.now() - fuAt < 10000))) return fuData;
  const request = fuBusy = {}, sample = smp, generation = teamPageGeneration;
  // 定时那一轮带上手里那份的版本号：没变后端只回「@你」，不重发全部事项（带经过近 1 MB）；邮件一天出一份，一分钟看一次
  const have = !force && fuData?.ver, mail = force || !mb || Date.now() - mbAt > 60000;
  try {
    const [r, m] = await Promise.all([fetch('/api/work/today' + (have ? '?have=' + have : '')).then(x => x.json()).catch(() => null), mail ? req('/api/mailbot').catch(() => null) : null]);
    if (fuBusy !== request || sample !== smp || generation !== teamPageGeneration) return fuData;
    if (r && !r.error) { fuData = r.items ? r : { ...fuData, ...r }; fuAt = Date.now(); }
    if (m) { mb = m; mbAt = Date.now(); }   // 等你回的邮件进「今天」
    if (!pj) req('/api/projects').then(x => { if (sample === smp && generation === teamPageGeneration) pj = x; }).catch(() => {});   // 卡片上「交给 AI 做」要知道项目接没接目录
  } finally { if (fuBusy === request) fuBusy = false; }
  if (view === 'ov') nwRender();
  renderFocus();   // 小窗里勾掉一件，当场就少一件
  return fuData;
}
// 改一条事项（状态、日子、类别、补一句），状态改了给「撤销」
// 同一列里的卡片，按屏幕上看到的顺序（从第 3 张点开处理完，应接着第 4 张，不是回到第一张）
function fuSibs(id) {
  const el = document.querySelector(`#wkBd [data-id="${id}"]`), ids = el ? [...el.closest('[data-k]').querySelectorAll('[data-id]')].map(x => +x.dataset.id) : [];
  return { ids, i: ids.indexOf(id) };
}
function fuNextId(id) { const { ids, i } = fuSibs(id); return i < 0 ? null : ids[i + 1] ?? ids[i - 1] ?? null; }
// 列内拖动后的顺序存成 rank 1..n（只排位置，不算改了这条）
async function bdReorder(pid, ids) {
  const pg = bdPg[pid];
  ids.forEach((id, i) => { const it = pg?.items.find(x => x.id === id); if (it) it.rank = i + 1; });
  if (pg && bdEl()) bdRender(bdEl(), pid);
  await Promise.all(ids.map((id, i) => postT('/api/work/item', { id, rank: i + 1 })));
}
async function fuSet(id, b, quiet) {
  if (id < 0) return tmBdSet(id, b);
  const nxt = b.status && $('drFuCard').open && fuCur === id ? fuNextId(id) : undefined;
  const it = fuFind(id), r = await post('/api/work/item', { id, ...b });
  if (r.error) return toast('✗ ' + r.error);
  if (nxt !== undefined) { if (nxt) fuCur = nxt; else { drClose('drFuCard'); fuCur = null; } }
  const undo = { label: L(['撤销', 'Undo']), run: () => fuSet(id, { status: it.status }, true) };
  // 上线了顺手问花了多久（知识页估工时用）：放进提示条，不占详情（自动跳下一张后详情里看不到；最少半天）
  if (!quiet && b.status === 'delivered' && it?.kind === 'need' && it.spent == null)
    toast(L(['已完成，实际用时？', 'Done. How long did it take?']), [[0.5, L(['半天', 'Half a day'])], [1, L(['1 天', '1 day'])], [2, L(['2 天', '2 days'])], [4, L(['更久', 'Longer'])]].map(([d, t]) => ({ label: t, run: () => fuSpent(id, d) })).concat(undo));
  else if (!quiet && b.status && it) toast(L([`已改为「${wkSt(b.status)}」`, `Marked ${wkSt(b.status)}`]), undo);
  fuRefresh();
}
