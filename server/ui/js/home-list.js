// 委托里对方退回、要我拿主意或验收的，和别人发来等我接的单
function nwJobs() {
  const ctx = dsContext('bc'), key = ctx && ctx.room + ':' + teamPageGeneration;
  if (nw.jobKey !== key) { nw.jobKey = key; nw.jobs = null; nw.jobAt = 0; }
  if (ctx && Date.now() - nw.jobAt > 30000) {
    nw.jobAt = Date.now();
    resumeJobRecent(ctx).then(r => { if (nw.jobKey !== key || !dsValid(ctx)) return; nw.jobs = { list: (r?.jobs || []).filter(j => !j.probe && ['returned', 'attention', 'review'].includes(j.state)), pending: r?.pending || 0 }; nwRender(); }).catch(() => { });
  }
  return nw.jobs || { list: [], pending: 0 };
}
// 刚整理好：成品、邮件简报、最近一次分析，新的在前
function nwRecent() {
  if (Date.now() - nw.piecesAt > 60000) {
    const gen=teamPageGeneration,sample=smp;
    nw.piecesAt=Date.now();
    req('/api/pieces').then(r=>{if(gen!==teamPageGeneration||sample!==smp)return; nw.pieces=r?.items||[];nw.pieceError=false;nwRender();})
      .catch(()=>{if(gen===teamPageGeneration){nw.pieceError=true;nwRender();}});
  }
  const out = (nw.pieces || []).map(x => ({ at: x.updated, t: x.title, h: () => pcTile(x, `pc.want=${x.id};tab('pc')`) }));
  const b = mb?.briefs?.[0], bt = b && L([`${mbDay(b)} 邮件简报`, `Mail brief ${mbDay(b)}`]);
  if (b) out.push({ at: b.created, t: bt, h: () => lkTile(`mbOpen(${b.id})`, bt, lkSheet((mb.awaiting || []).slice(0, 5).map(m => m.subject).filter(Boolean).join('\n') || bt), `${L(['邮件简报', 'Mail brief'])}<span>${fmtAgo(b.created)}</span>`) });
  const d = home?.insight?.done;
  if (d) out.push({ at: d.updated || d.created, t: d.title, h: () => lkTile(`openIn(${d.id})`, d.title, lkSheet(d.headline || d.title), `${L(['分析', 'Analysis'])}<span>${fmtAgo(d.updated || d.created)}</span>`) });
  return out.sort((a, b) => b.at - a.at).filter((x, i, l) => l.findIndex(y => y.t === x.t) === i).slice(0, 5);
}
// 今天记下多少、哪几个小时在记：一格 = 一份（多了按比例），点某个小时看那时记下的
function nwDayH() {
  const now = new Date().getHours(), by = Array.from({ length: 24 }, () => []);
  for (const r of home?.flow?.hours || []) by[r.h]?.push(r);
  const sum = by.map(l => l.reduce((n, r) => n + r.n, 0)), unit = Math.max(1, Math.ceil(Math.max(...sum) / 36));
  const all = (home?.flow?.seen || []).reduce((n, r) => n + (r.d === 13 ? r.n : 0), 0);
  const bar = (n, h) => { const c = n ? Math.max(1, Math.round(n / unit)) : 0;
    return `<button type="button" class="nw-hr${h === now ? ' on' : ''}" ${n ? `onclick="prHour(${h})"` : 'disabled'} title="${h}:00　${esc(by[h].sort((a, b) => b.n - a.n).map(r => `${appOf(r.key).name} ${r.n}`).join(' · ')) || W('没有新内容', 'Nothing new')}"><span>${c % 3 ? `<i style="--c:${c % 3}"></i>` : ''}${c > 2 ? `<i style="--r:${Math.floor(c / 3)}"></i>` : ''}</span><em class="num">${h % 3 ? '' : h}</em></button>`; };
  return `<button type="button" class="nw-tot" onclick="tab('pr')"><b class="num">${all.toLocaleString()}</b><span>${W('今天记下', 'Captured today')}</span></button><div class="nw-hrs">${sum.map(bar).join('')}</div>`;
}
function nwGreet() {
  const h = new Date().getHours(), hi = h < 5 ? L(['夜深了', 'Late night']) : h < 11 ? L(['早上好', 'Good morning']) : h < 13 ? L(['中午好', 'Good afternoon']) : h < 18 ? L(['下午好', 'Good afternoon']) : L(['晚上好', 'Good evening']);
  return hi;
}
// 点一个小时：刚记下只列那一小时的
function prHour(h) {
  const d = new Date(); d.setHours(h, 0, 0, 0); const t = Math.floor(d / 1000), field = '_first_seen';
  prWant = '*'; prPj = ''; prFav = false; prSort = null; pagePr = 1; $('prKw').value = $('prTime').value = '';
  prFilters = [{ field, op: 'gte', value: t, text: `${h}:00 – ${h + 1}:00` }, { field, op: 'lte', value: t + 3599, text: '' }];
  tab('pr');
}
// 等你拍板、群聊：此刻和小窗共用
const nwHd = (t, go = '') => `<h3 class="lk-h">${t}${go}</h3>`, nwLink = (t, go) => `<button type="button" class="lk-more" onclick="${go}">${t} ›</button>`;
function nwNodH() {
  const y = nwNods(), rest = y.length - 5;
  return !y.length ? '' : nwHd(`${L(['等你拍板', 'Needs you'])}<span class="num">${y.length}</span>`, nwLink(L(['全部', 'All']), "nwSubGo('today')")) + (nw.all ? y : y.slice(0, 5)).map(n => `<div class="lk-ln"><button type="button" class="lk-x" onclick="${n.ok[1]}" title="${esc([n.t, n.s].filter(Boolean).join('\n'))}"><b translate="no">${esc(n.t)}</b></button>${n.p ? `<span class="lk-r cut" translate="no">${esc(n.p)}</span>` : ''}${n.no ? `<button type="button" class="lk-ck" onclick="${n.no[1]}" title="${esc(n.no[0])}" aria-label="${esc(n.no[0])}">${ndsIcon('check')}</button>` : ''}</div>`).join('')
    + (rest > 0 ? `<button type="button" class="lk-rest" onclick="nw.all=!nw.all;nwRender();renderFocus()">${nw.all ? W('收起', 'Show less') : W(`其余 ${rest} 件`, `${rest} more`)}</button>` : '');
}
function nwWxH() {
  const w = (flView || []).filter(x => !x._gone && x.last_time).sort((a, b) => b.last_time - a.last_time).slice(0, 5);
  return !flView ? '' : nwHd(L(['群聊', 'Chats']), w.length ? nwLink(L(['全部', 'All']), "tab('wx')") : nwLink(W('关注', 'Follow'), "flRemoteLoad(true);drOpen('drFollowMgr')")) + w.map(x => `<button type="button" class="lk-ln" onclick="flOpen(${jsq(x.source)},${jsq(x.id)})"><span class="lk-x"><b translate="no">${esc(x.name || x.id)}</b><small translate="no">${x.missing ? L(['待读取', 'Not read yet']) : wxEmo(esc(x.summary || ''))}</small></span><time>${fmtAgo(x.last_time)}</time></button>`).join('');
}
// 接着做：上次看着的三个会话。左栏的会话收在项目里，回来不用先想是哪个项目；没在这台电脑上看过的按最近动过排
const nwAt = s => { try { return JSON.parse(localStorage[resumeKey('asDraft:' + s.id) + ':position'] || 'null')?.at || 0; } catch { return 0; } };
function nwGoH() {
  const l = !resumeAllowed() ? [] : pjSesAllList().map(s => ({ ...s, at: nwAt(s) })).filter(s => !s.once || s.at).sort((a, b) => b.at - a.at || b.updated - a.updated).slice(0, 3);
  const st = s => s.asks > 0 || s.st === 'waiting' ? `<i class="sq wait"></i>${L(['等你', 'Needs you'])}` : s.st === 'running' ? `<i class="sq run"></i>${L(['在跑', 'Running'])}` : String(chatDraft(resumeKey('asDraft:' + s.id))).trim() ? L(['草稿', 'Draft']) : esc(fmtAgo(s.updated));
  return !l.length ? '' : nwHd(L(['接着做', 'Resume']), nwLink(L(['全部', 'All']), 'resumeShow()')) + `<div class="nw-go">${l.map(s => { const t = esc(s.title || L(['新会话', 'New chat']));
    return `<button type="button" onclick="asOpen(${s._pid},${jsq(s.id)})" title="${t}">${agMark(s.agent, 20)}<b translate="no">${t}</b><small>${ndsIcon('folder')}<span translate="no">${esc(s._pn)}</span></small><small>${st(s)}</small></button>`; }).join('')}</div>`;
}
function nwRender() {
  if (view !== 'ov') return;
  nwTop();
  const sub = nw.sub;
  $('nwHome').hidden = !!sub; $('nwSub').hidden = !sub;
  ndsWelcomePaint();
  if (sub) {
    $('scToday').hidden = sub !== 'today'; $('scMe').hidden = sub !== 'me'; $('scMail').hidden = sub !== 'mail';
    $('scT').textContent = sub === 'me' ? L(['关于我', 'About me']) : L(['等你处理', 'Needs you']);
    if (sub === 'me') { meLoad(); return meRender(); }
    if (sub === 'mail') return mailRender();
    $('scS').textContent = '';
    return fuData ? tdRender() : put($('scR'), '');
  }
  put($('nwDay'), nwDayH());
  put($('nwNodL'), nwNodH());
  put($('nwWx'), nwWxH());
  const o = nwRecent();
  put($('nwOut'), nw.pieceError ? `<button type="button" class="lk-rest" onclick="nw.piecesAt=0;nwRender()">${W('成品读取失败，重试', 'Could not load pieces. Retry')}</button>`
    : !o.length ? '' : nwHd(L(['刚整理好', 'Just prepared']), nwLink(L(['成品', 'Pieces']), "tab('pc')")) + `<div class="lk-gal five">${o.map(x => x.h()).join('')}</div>`);
}
