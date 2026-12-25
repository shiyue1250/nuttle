// ── 用量（同批）：设置一行摘要 + 抽屉；数据与手机用量同一份（/api/ai-usage = quota::report），只算本机 ──
let useData = null, useSpan = 'week';
const USE_C = { claude: 'var(--ai)', codex: 'var(--viz2)', nuttle: 'var(--warn)' };   // 囤囤鼠用橡果色，和 Claude 的深绿分得开
const useN = n => !n ? '0' : LANG === 'en' ? (n >= 1e9 ? `${(n / 1e9).toFixed(2)}B` : n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : String(n))
  : n >= 1e8 ? `${(n / 1e8).toFixed(1).replace(/\.0$/, '')} 亿` : n >= 1e4 ? `${(n / 1e4).toFixed(n >= 1e7 ? 0 : 1).replace(/\.0$/, '')} 万` : n.toLocaleString();
const useTok = x => (x?.in || 0) + (x?.read || 0) + (x?.out || 0);
// 按公开标价估算，不是账单（原来「≈ $595」紧跟用量，像实际花费）
// 你配的模型（DeepSeek 官方价，分高峰 / 非高峰）：金额小，保留两位；有旧记录或别家模型没单价时数字后加「+」
const useCostOwn = x => x?.cost > 0 ? `<span title="${esc(L([`按 DeepSeek 官方标价估算（分高峰 / 非高峰），非实际账单${x.unpriced ? '；部分记录没有单价，未计入' : ''}`, `Estimated at DeepSeek list prices (peak / off-peak); not your bill${x.unpriced ? '; some records have no price' : ''}`]))}">${'≈ '}$${x.cost < 10 ? x.cost.toFixed(2) : Math.round(x.cost).toLocaleString()}${x.unpriced ? '+' : ''}</span>` : '—';
const useCost = x => x?.cost > 0 ? `<span title="${L(['按公开标价估算，非实际账单；订阅用户实际不按此计费', 'Estimated at list prices; not your bill. Subscriptions are not billed this way'])}">${`≈ $${Math.round(x.cost).toLocaleString()}`}</span>` : '—';
// 旧日志里的任务名并到现名
const USE_ALIAS = { 在做跟进: '项目跟进' };
// 任务的标题与结果：囤囤鼠自己写的随界面语言；自定义任务的名字是用户起的，原样
const tkReq = async path => {
  const l = await req(path), t = s => s && (window.EN[s] ?? errTr(s) ?? s);
  if (LANG === 'en') for (const c of l?.items || []) if (c.kind === 'custom') c.summary = errEN[c.summary] ?? c.summary; else { c.title = t(c.title); c.summary = t(c.summary); if (c.origin === 'auto') c.question = t(c.question)?.replace(c.kind_name, c.kind_name_en); }
  return l;
};
const useKinds = (a, k) => Object.values((a.kinds || []).reduce((m, x) => { const n = USE_ALIAS[x.name] || x.name; m[n] ||= { name: n, [k]: 0 }; m[n][k] += x[k] || 0; return m; }, {})).filter(x => x[k]).sort((x, y) => y[k] - x[k]);
const useWin = a => (a.quota?.windows || []).map(w => ({ ...w, who: a.name }));
// 设置行：近 7 天合计 · 囤囤鼠自己 · 读得到的额度里最紧的那个（不起进程探额度，只读记录）
// 额度要起各家的命令行（3~5 秒）：先画本机记录里的用量，pending 时等额度读完再取一次
async function useGet(draw) {
  useData = await req('/api/ai-usage'); draw();
  if (useData.pending) setTimeout(() => req('/api/ai-usage').then(d => { useData = d; draw(); }).catch(() => {}), 6000);
}
const useRow = () => useGet(useRowDraw).catch(() => put($('useSum'), `<span class="sub">${L(['读取失败', 'Failed to load'])}</span>`));
function useRowDraw() {
  const ag = useData.agents || [], tot = ag.reduce((s, a) => s + useTok(a.tokens?.week), 0), own = ag.find(a => a.own);
  put($('useAis'), ag.map(a => [a, aiQuota(a.id)]).filter(x => x[1].length).map(([a, q]) => `<div class="set-row"><span class="set-k" translate="no">${agMark(a.id, 16)}${esc(a.name)}</span><span class="set-v num">${q.map(w => `${esc(ndsWindowLabel(w.label))} <b${w.pct >= 90 ? ' class="bad"' : ''}>${Math.round(w.pct)}%</b>`).join(' · ')}</span></div>`).join(''));
  if (!tot) return put($('useSum'), `<span class="sub">${L(['近 7 天暂无用量', 'No usage in the last 7 days'])}</span>`);
  put($('useSum'), L([`近 7 天 <b>${useN(tot)}</b> token`, `<b>${useN(tot)}</b> tokens in 7 days`])
    + (own ? L([` · 囤囤鼠 ${useN(useTok(own.tokens.week))}`, ` · Nuttle ${useN(useTok(own.tokens.week))}`]) : ''));
}
async function useOpen() {
  drOpen('drUse');
  if (!useData) { put($('useBody'), `<p class="sub">${L(['读取中…', 'Loading…'])}</p>`); useData = await req('/api/ai-usage').catch(() => null); }
  if (useData) useRender();
  // 打开时才等各家额度（起进程），读完刷新
  const d = await req('/api/ai-usage?probe=1').catch(() => null);
  if (d) { useData = d; useRender(); } else if (!useData) put($('useBody'), `<div class="side-alert">${L(['用量读取失败', 'Could not load usage'])} <a class="olink" onclick="useOpen()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>`);
}
function useRender() {
  const ag = useData?.agents || [], wk = useSpan === 'week', k = wk ? 'week' : 'today';
  const tot = ag.reduce((s, a) => s + useTok(a.tokens?.[k]), 0), today = ag.reduce((s, a) => s + useTok(a.tokens?.today), 0);
  const days = ag[0]?.tokens?.daily?.map(x => x.d) || [];
  const dayTot = days.map((_, i) => ag.reduce((s, a) => s + (a.tokens?.daily?.[i]?.tok || 0), 0)), max = Math.max(1, ...dayTot);
  const WD = L([['日', '一', '二', '三', '四', '五', '六'], ['Su', 'Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa']]);
  const wd = d => { const [m, dd] = d.split('-').map(Number), x = new Date(); x.setMonth(m - 1, dd); return WD[x.getDay()]; };
  const bars = days.map((d, i) => { const last = i === days.length - 1;
    return `<div class="use-bar${last ? ' now' : ''}" title="${esc(d)} · ${useN(dayTot[i])}">${last && dayTot[i] ? `<em>${useN(dayTot[i])}</em>` : ''}${ag.map(a => { const v = a.tokens?.daily?.[i]?.tok || 0;
      return v ? `<i style="height:${(v / max * 100).toFixed(1)}%;background:${USE_C[a.id] || 'var(--viz3)'}"></i>` : ''; }).join('')}<span>${last ? L(['今天', 'Today']) : wd(d)}</span></div>`; }).join('');
  const amax = Math.max(1, ...ag.map(a => useTok(a.tokens?.[k])));
  const row = (name, sub, v, c, cost, cls = '') => `<div class="use-row${cls}"><span style="min-width:0"><b style="font-weight:${cls ? 400 : 600}">${esc(name)}</b>${sub ? `<span class="sub" style="display:block">${esc(sub)}</span>` : ''}</span>
      <span class="meter"><i style="width:${Math.max(v ? 3 : 0, v / amax * 100).toFixed(1)}%;background:${c}"></i></span><b>${useN(v)}</b><small class="sub">${cost}</small></div>`;
  const rows = ag.map(a => row(a.name, a.own ? L(['你配的模型', 'Your models']) : a.error || '', useTok(a.tokens?.[k]), USE_C[a.id] || 'var(--viz3)', a.own ? useCostOwn(a.tokens?.[k]) : useCost(a.tokens?.[k]))
    // 细项写占比、不画条：和上面共用一列却是另一把尺子，1349 万会比 20 亿还长
    + (a.own ? (ks => { const all = Math.max(1, ks.reduce((s, x) => s + x[k], 0)); return ks.map(x => row(`└ ${x.name}`, '', x[k], '', x[k] && x[k] * 100 < all ? '<1%' : Math.round(x[k] * 100 / all) + '%', ' sub2')).join(''); })(useKinds(a, k)) : '')).join('');
  const now = Date.now() / 1000;
  const left = r => { const s = typeof r === 'number' ? r : Date.parse(r) / 1000; if (!s) return ''; const m = Math.max(0, Math.round((s - now) / 60));
    return m >= 1440 ? L([`${Math.floor(m / 1440)} 天 ${Math.floor(m % 1440 / 60)} 小时后重置`, `resets in ${Math.floor(m / 1440)}d ${Math.floor(m % 1440 / 60)}h`]) : m < 60 ? L([`${m} 分钟后重置`, `resets in ${m}m`]) : L([`${Math.floor(m / 60)} 小时 ${m % 60} 分后重置`, `resets in ${Math.floor(m / 60)}h ${m % 60}m`]); };
  const lim = w => `<div class="use-row lim"><span>${esc(ndsWindowLabel(w.who))} · ${esc(ndsWindowLabel(w.label))}</span><span class="meter"><i style="width:${Math.min(100, w.pct)}%;background:${w.pct >= 90 ? 'var(--danger)' : w.pct >= 70 ? 'var(--viz2)' : 'var(--accent)'}"></i></span><b>${Math.round(w.pct)}%</b><small class="sub">${left(w.resets)}</small></div>`;
  const wins = ag.flatMap(useWin);
  put($('useBody'), `<span class="seg" style="align-self:flex-start"><button class="${wk ? '' : 'act'}" onclick="useSpan='today';useRender()">${L(['今天', 'Today'])}</button><button class="${wk ? 'act' : ''}" onclick="useSpan='week';useRender()">${L(['近 7 天', '7 days'])}</button></span>
    <div class="use-big"><b>${useN(tot)}</b><span class="sub">${L(['token（含缓存读取）', 'tokens (incl. cache reads)'])}${wk ? L([` · 今天 ${useN(today)}`, ` · today ${useN(today)}`]) : ''} · ${L(['本机', 'this computer'])}</span></div>
    ${days.length ? `<div class="use-bars">${bars}</div>` : ''}
    <div class="tk-sec">${L(['按 AI 统计', 'By AI'])}</div>${rows ? `<div>${rows}</div>` : `<p class="sub">${L(['暂无用量', 'No usage yet'])}</p>`}
    ${wins.length ? `<div class="tk-sec">${L(['订阅额度', 'Plan limits'])}</div><div>${wins.map(lim).join('')}</div>` : ''}`);
}
