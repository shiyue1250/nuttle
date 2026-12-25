// 任务抽屉：一张表，表头固定 任务 · 类型 · 怎么来的 · 时间 · 结果 · 状态；每行同高同六格，没结果写「—」。
// 同一天同样结果的例行任务后端并成一行（tasks::page 的 FOLD）：卡上 n = 次数、tokens = 合计，「结果」前写「N 次 ·」，时间是最近一次
// 在跑 / 排队 / 等你在前，其余新到旧；一页条数按抽屉高度算满，底部页码，不滚动加载。点一行在抽屉里换成详情
const TK_PL = { running: ['执行中', 'Running', 'run'], queued: ['排队中', 'Queued', ''], waiting: ['待确认', 'Needs you', 'wait'], failed: ['未完成', 'Failed', 'bad'], dropped: ['已取消', 'Cancelled', 'done'], done: ['完成', 'Done', 'done'] };
const tkPl = c => { const s = TK_PL[c.status] || ['', '', '']; return `<span class="tk-pl ${s[2]}">${L([s[0], s[1]])}</span>`; };
const tkFrom = c => L(c.origin === 'chat' ? ['你问的', 'You asked'] : c.origin === 'ui' ? ['你点的', 'You clicked'] : c.kind === 'custom' ? ['定时', 'Scheduled'] : ['自动', 'Automatic']);
// markdown 写成一行字：链接只留字，表格竖线换成「·」；「#840」这种编号不动
const tkPlain = s => String(s || '').replace(/!?\[([^\]]*)\]\([^)]*\)?/g, '$1').replace(/\|[\s:|-]*-{3,}[\s:|-]*/g, ' ').replace(/\s*\|\s*/g, ' · ').replace(/(^|\s)(#{1,6}|>)(?=\s)/g, '$1').replace(/\*\*|__|`/g, '').replace(/\s+/g, ' ').replace(/^[\s·]+|[\s·]+$/g, '');
const tkRes = c => c.status === 'waiting' ? tkPlain(c.question) || L(['等你决定', 'Waiting for you']) : ['done', 'failed'].includes(c.status) ? tkPlain(c.summary) || '—' : '—';
// 同一天同样结果的例行任务并成一行（规则同 tasks::page 的 FOLD）：留最近一次，n = 次数。Bot 页任务栏用；抽屉由后端并
const tkFold = list => { const m = new Map(); for (const c of list) { const k = ['done', 'failed'].includes(c.status) && c.origin !== 'chat' ? [c.status, c.kind, c.target, c.title, c.summary, new Date(c.created * 1000).toDateString()].join('\x1f') : 'id' + c.id; const g = m.get(k); if (g) g.n++; else m.set(k, { ...c, n: 1 }); } return [...m.values()]; };
// 定时任务做好的一次 = 一份报告
const tkRep = c => c?.status === 'done' && c.origin === 'chat' && String(c.target || '').startsWith('sub:');
let tkPg = 1, tkPer = 12, tkTotal = 0, tkCur = null;
async function tkOpen() {
  tkCur = null; tkPg = 1;
  drOpen('drTask');
  await tkDrawer();
}
async function tkDrawer() {
  if (tkCur) return tkDetail(tkCur);
  const body = $('tkBody');
  // 一页放多少：抽屉正文高度减去上下留白和页码一行，每条 60
  tkPer = Math.max(5, Math.floor((body.clientHeight - 96) / 60));
  const l = await tkReq(`/api/tasks?offset=${(tkPg - 1) * tkPer}&limit=${tkPer}`).catch(() => null);
  if (!l) return put(body, `<div class="side-alert">${L(['任务列表读取失败', 'Could not load tasks'])} <a class="olink" onclick="tkDrawer()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>`);
  tkTotal = l.total; tk = { ...(tk || {}), page: l.items };
  const pages = Math.max(1, Math.ceil(tkTotal / tkPer)), a = (tkPg - 1) * tkPer;
  const nums = [...new Set([1, tkPg - 1, tkPg, tkPg + 1, pages])].filter(n => n >= 1 && n <= pages).sort((x, y) => x - y);
  put($('tkHd'), `<b style="flex:1">${L(['任务', 'Tasks'])}</b><a class="f-go" onclick="tkHow()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['自动任务 ›', 'Automatic tasks ›'])}</a><button class="ghost-pill dr-x" aria-label="${L(['关闭', 'Close'])}" title="${L(['关闭', 'Close'])}" onclick="drClose('drTask')">✕</button>`);
  put(body, (l.items.length ? l.items.map(c => `<div class="tk-tr" role="button" tabindex="0" onclick="tkDetail(${c.id})" onkeydown="keyAct(event,this)"><div><b translate="no">${esc(c.title)}</b><small translate="no">${c.n > 1 ? L([`${c.n} 次 · `, `${c.n}× · `]) : ''}${esc(tkRes(c))}</small></div>`
      + `<span class="tk-tm">${fuRel(c.ended || c.started || c.created, true)}</span>${c.status === 'done' ? '' : tkPl(c)}</div>`).join('')
      : `<div class="nds-empty">${ndsIcon('timer')}<span>${L(['暂无任务', 'No tasks yet'])}</span></div>`)
    + `<div class="tk-pg"><span class="grow">${tkTotal ? L([`第 ${a + 1}–${a + l.items.length} 条，共 ${tkTotal} 条`, `${a + 1}–${a + l.items.length} of ${tkTotal}`]) : ''}</span>`
    + (pages > 1 ? `<button class="ghost mini" ${tkPg === 1 ? 'disabled' : ''} onclick="tkPg--;tkDrawer()">‹</button>${nums.map((n, i) => (i && n - nums[i - 1] > 1 ? '<span>…</span>' : '') + `<button class="ghost mini${n === tkPg ? ' act' : ''}" onclick="tkPg=${n};tkDrawer()">${n}</button>`).join('')}<button class="ghost mini" ${tkPg === pages ? 'disabled' : ''} onclick="tkPg++;tkDrawer()">›</button>` : '') + '</div>');
}
// 任务详情：标题 + 状态；类型 · 怎么来的 · 时间 · 用时；结果一段；结果下按状态给按钮；经过几步带时间
async function tkDetail(id) {
  tkCur = id;
  const c = (tk?.page || []).find(x => x.id === id) || (tk?.items || []).find(x => x.id === id);
  if (!c) { tkCur = null; return tkDrawer(); }
  put($('tkHd'), `<a class="f-go" style="flex:1;text-align:left" onclick="tkCur=null;tkDrawer()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['‹ 任务', '‹ Tasks'])}</a><button class="ghost-pill dr-x" aria-label="${L(['关闭', 'Close'])}" title="${L(['关闭', 'Close'])}" onclick="drClose('drTask')">✕</button>`);
  put($('tkBody'), tkDetailHtml(c, "drClose('drTask');"));
}
// 详情正文抽屉和 Bot 任务栏共用一份；leave = 去别处之前要先做的（抽屉先关，栏里不用）
function tkDetailHtml(c, leave) {
  const id = c.id;
  const t = s => s ? new Date(s * 1000).toTimeString().slice(0, 8) : '';
  const dur = c.started && c.ended ? Math.max(1, c.ended - c.started) : 0;
  const go = tkResultGo(c, leave);
  const acts = { running: `<button class="mini" onclick="tkCancel(${id},this)">${L(['停止', 'Stop'])}</button>`, queued: `<button class="mini" onclick="tkCancel(${id},this)">${L(['取消', 'Cancel'])}</button>`,
    waiting: c.origin === 'auto' && c.kind !== 'custom' ? `<button class="mini" onclick="tkAnswer(${id},'off',this)">${L(['不用', 'No'])}</button><button class="mini pri" onclick="tkAnswer(${id},'auto',this)">${L(['以后自动做', 'Automate'])}</button>` : `<button class="mini" onclick="tkCancel(${id},this)">${L(['驳回', 'Reject'])}</button>${go ? `<button class="mini pri" onclick="${go}">${L(['去处理', 'Handle it'])}</button>` : ''}`,
    failed: `<button class="mini" onclick="${leave}llmOpen()">${L(['更换模型', 'Switch model'])}</button>${go ? `<button class="mini pri" onclick="${go}">${L(['去重试', 'Retry there'])}</button>` : ''}`,
    done: go ? `<button class="mini pri" onclick="${go}">${L(['查看结果', 'See the result'])}</button>` : '' }[c.status] || '';
  const res = c.result_ref?.text || (c.status === 'failed' ? L([`未完成：${tkPlain(c.summary)}`, `Failed: ${tkPlain(c.summary)}`]) : c.status === 'waiting' ? tkPlain(c.question) : tkPlain(c.summary)) || '—';
  const steps = [[c.created, L(['登记', 'Created'])], [c.started, L(['开始', 'Started'])], [c.ended, (c.status === 'failed' ? L(['未完成', 'Failed']) : c.status === 'dropped' ? L(['已取消', 'Cancelled']) : L(['完成', 'Finished'])) + (c.tokens && !(c.n > 1) ? ` · ${c.tokens.toLocaleString()} token` : '')]].filter(x => x[0]);
  const more = (Number.isSafeInteger(id)&&dsContext('bc')?`<button class="mini" onclick="dsOpen('bc','recover',{id:${id}})">${W('排查与接续','Diagnose and resume')}</button>`:'')
    + (tkPrompt(c)?`<button class="mini" onclick="methodPrompts(${id})">${L(['另存为常用提问','Save as prompt'])}</button>`:'')
    + (c.kind==='custom'&&c.status==='done'&&c.table_ok?`<button class="mini" onclick="mmFromTask(${id})">${L(['保存表格报告模板','Save table report template'])}</button>`:'');
  return `<div class="tk-dh"><h3 translate="no">${esc(c.title)}</h3>${tkPl(c)}</div>
    <div class="tk-kv"><div><small>${L(['类型', 'Type'])}</small>${esc(L([c.kind_name || c.kind, c.kind_name_en || c.kind]))}</div><div><small>${L(['来源', 'Source'])}</small>${tkFrom(c)}</div><div><small>${L(['时间', 'Time'])}</small>${fuRel(c.created, true)}</div><div><small>${L(['用时', 'Took'])}</small>${dur ? fmtTook(dur) : '—'}</div></div>
    ${c.n > 1 ? `<p class="sub" style="margin:8px 0 0">${L([`这一天同样的结果共 ${c.n} 次，合计 ${(c.tokens || 0).toLocaleString()} token；以下为最近一次`, `Same result ${c.n} times that day, ${(c.tokens || 0).toLocaleString()} tokens in total; the latest run is below`])}</p>` : ''}
    <div class="tk-sec2">${L(['结果', 'Result'])}</div><div class="tk-res" translate="no">${artifactLinks(esc(res))}</div>${more||acts?`<div class="tk-acts">${more}${acts}</div>`:''}<div class="tk-sec2">${L(['经过', 'Steps'])}</div>${steps.map(([s, x]) => `<div class="tk-step"><span>${t(s)}</span><span>${x}</span></div>`).join('')}${c.kind==='custom'?`<details ontoggle="if(this.open)tkPiTrace(${id},this.querySelector('[data-trace]'))"><summary>${L(['执行过程','Execution history'])}</summary><div data-trace></div></details>`:''}`;
}
let piTraceSeq=0;
async function tkPiTrace(id,el){if(!el)return;const seq=++piTraceSeq;el.textContent=L(['正在读取执行过程…','Loading execution history…']);try{const runs=await req('/api/bot/runs?task_id='+id);if(seq!==piTraceSeq||!el.isConnected)return;if(!runs.list.length){el.textContent=L(['这项任务没有 Pi 执行记录','No Pi execution record for this task']);return;}const last=runs.list[0];const detail=await req('/api/bot/runs?run_id='+encodeURIComponent(last.run_id));if(seq!==piTraceSeq||!el.isConnected)return;const r=detail.list[0];put(el,`<p class="sub">${esc(r.project_name||L(['无项目任务','Task without a project']))} · ${esc(r.model)}</p>${(r.trace||[]).map(v=>`<div class="tk-step"><small>${esc(v.tool||v.role)}</small><pre style="white-space:pre-wrap;overflow-wrap:anywhere">${esc(v.text)}</pre></div>`).join('')}`);}catch(e){if(seq===piTraceSeq&&el.isConnected)errIn(el,e.message);}}
