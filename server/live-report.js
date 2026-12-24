// 直播总结报告：一整页 HTML。界面里放进 iframe（vars = 应用当时的颜色，标题页头已经写了不再重复），分享时原样存成分享页（share=true：带标题、不带点击、浅色）。
// 文字来自总结的结构化结果（模型按 live.rs SUMMARY_PROMPT 给；还没总结时 rep 是空的，只出数字与节奏图），数字一律按每分钟记录（/api/live/summary 的 moments）现算。
// opt = { rep, mo, live: { title, author, secs }, goods: 商品卡（价格、讲解时段、链接累计已售）, share, vars, dark }
// 颜色变量与 ui.html 同名：下面写的是浅色默认值（分享页用），界面里由 vars 覆盖。--c1~4 是商品分色，两套都按 #fff / #232c2b 底色验过色觉区分
const LV_REPORT_CSS = `
:root{--bg:#f6f7f3;--panel:#fff;--panel2:#f2f5f0;--line:#dde3da;--line2:#b9c6bb;--fg:#192d26;--dim:#36493f;--mute:#586960;--accent:#256148;--accent-fg:#fff;--accent-soft:#e0efe5;--tint:#fcf0d7;--tint-fg:#895915;--font:"Inter","PingFang SC","Hiragino Sans GB","Microsoft YaHei",system-ui,sans-serif;--c1:#1b8a5e;--c2:#3f6fc4;--c3:#c8862f;--c4:#b8475a}
.dark{--c1:#35a67c;--c2:#5b8ee6;--c3:#c98a35;--c4:#d0699a;color-scheme:dark}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--fg);font:14px/1.65 var(--font);-webkit-font-smoothing:antialiased;overflow-wrap:anywhere}
p,ul,h1,h2,h3{margin:0;padding:0}
.page{max-width:960px;margin:0 auto;padding:24px;display:flex;flex-direction:column;gap:16px}
.app .page{max-width:none;padding:0}
.card{min-width:0;background:var(--panel);border:1px solid var(--line);border-radius:16px;padding:18px 20px}
.app .top{border:0;padding:0}
h1{margin-bottom:10px;font-size:22px;line-height:1.35}
h2{margin-bottom:14px;font-size:15px;font-weight:650;line-height:1.45}
h2 small,.sm{margin-left:8px;font-size:12px;font-weight:400;color:var(--mute)}
h3{font-size:14px;font-weight:650;line-height:1.5}
.sm{margin:0}
.nw{white-space:nowrap}.nw+.nw{margin-left:6px}
.row{display:flex;flex-wrap:wrap;align-items:center;gap:6px 8px}
.tag{display:inline-flex;align-items:center;gap:6px;padding:2px 9px;border-radius:999px;background:var(--panel2);font-size:12px;color:var(--dim);white-space:nowrap}
.tag.ok{background:var(--accent-soft);color:var(--accent)}.tag.wait{background:var(--tint);color:var(--tint-fg)}
.t{display:inline-flex;align-items:center;min-height:24px;padding:0 8px;border:0;border-radius:7px;background:var(--accent-soft);color:var(--accent);font:500 12px/1.5 var(--font);font-variant-numeric:tabular-nums;white-space:nowrap;vertical-align:middle}
button.t{cursor:pointer}button.t:hover{background:var(--accent);color:var(--accent-fg)}
:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
img[onclick]{cursor:zoom-in}
.one{margin-top:12px;font-size:15px;line-height:1.75}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:10px;margin-top:14px}
.kpi{padding:12px 14px;border:1px solid var(--line);border-radius:12px}
.kpi b{display:block;margin:2px 0;font-size:22px;font-weight:700;line-height:1.3;font-variant-numeric:tabular-nums}
.kpi b small{margin-left:3px;font-size:13px;font-weight:400;color:var(--mute)}
.ch{display:block;width:100%;height:auto}
.ch text{font:12px var(--font);fill:var(--mute);font-variant-numeric:tabular-nums}
.ch .ax{stroke:var(--line2)}.ch .gr{stroke:var(--line);stroke-dasharray:2 3}.ch .hit{fill:transparent}.ch .hit:hover{fill:var(--fg);fill-opacity:.07}.ch .hit[onclick]{cursor:pointer}
.ch.n{display:none}
.lg{margin-top:12px;gap:6px 16px;font-size:12px;color:var(--dim)}
.lg span{display:inline-flex;align-items:center;gap:6px}.lg i{flex:none;width:10px;height:10px;border-radius:3px;background:var(--line2)}.lg i.gap{background:repeating-linear-gradient(-45deg,var(--line2) 0 1.5px,transparent 1.5px 4px)}.lg b{font-variant-numeric:tabular-nums}
.steps{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:10px;margin-bottom:14px}
.step,.box{min-width:0;padding:12px 14px;border-radius:12px;background:var(--panel2)}
.step p,.box p{font-size:13px;color:var(--dim)}
.wave{padding:16px 0;border-top:1px solid var(--line)}.wave:last-child{padding-bottom:0}
.wave .hd{justify-content:space-between;margin-bottom:12px}
.wave .hd img{width:28px;height:28px;border-radius:7px;object-fit:cover}
.two{display:grid;grid-template-columns:minmax(0,1.5fr) minmax(0,1fr);gap:16px}
.said{display:grid;grid-template-columns:72px minmax(0,1fr);gap:6px 12px;align-items:start;font-size:13px}
.said>div{line-height:1.8}.said .tag{justify-self:start;margin-top:1px;white-space:normal}
.side{display:flex;flex-direction:column;gap:10px;font-size:13px;color:var(--dim)}.side b{color:var(--fg)}
.tl{display:grid;grid-template-columns:148px minmax(0,1fr);gap:4px 16px;padding:12px 0;border-top:1px solid var(--line)}
.tl:first-of-type{padding-top:0;border-top:0}.tl:last-child{padding-bottom:0}
.tl p{color:var(--dim)}
.bar{height:4px;margin-top:6px;border-radius:9px;background:var(--panel2);overflow:hidden}.bar i{display:block;height:100%;border-radius:9px;background:var(--c1)}
table{width:100%;border-collapse:collapse;font-size:13px;table-layout:fixed}
th{padding:0 0 8px;text-align:left;font-size:12px;font-weight:500;color:var(--mute)}
td{padding:12px 0;border-top:1px solid var(--line);vertical-align:top}
th:not(:first-child),td:not(:first-child){padding-left:16px}
th:nth-child(2){width:26%}th:nth-child(3){width:96px;text-align:right}td:nth-child(3){text-align:right}
td b{font-size:15px;font-variant-numeric:tabular-nums}
.pd{display:flex;gap:12px}.pd>img{flex:none;width:44px;height:44px;border-radius:9px;object-fit:cover}.pd>div{min-width:0;flex:1}.pd .row{margin-top:6px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,300px),1fr));gap:12px}
.box .hd{justify-content:space-between;flex-wrap:nowrap;align-items:flex-start;margin-bottom:8px}
.box .q{margin-bottom:8px}.box .q span{padding:1px 8px;border-radius:6px;background:var(--panel);font-size:12px}
.box .tag:not(.ok,.wait){background:var(--panel)}
.box .say{font-size:14px;color:var(--fg)}
.box ul{list-style:none;display:grid;gap:6px;font-size:13px;color:var(--dim)}.box li{padding-left:14px;position:relative}.box li::before{content:"";position:absolute;left:2px;top:.75em;width:4px;height:4px;border-radius:50%;background:var(--line2)}
@media(max-width:620px){.page{padding:14px}.card{padding:16px 14px}.two{grid-template-columns:1fr}.tl{grid-template-columns:1fr}.tl>div:first-child{display:flex;flex-wrap:wrap;align-items:center;gap:4px 10px}.tl .bar{display:none}.ch.w{display:none}.ch.n{display:block}.said{grid-template-columns:1fr}th:nth-child(2){width:30%}th:nth-child(3){width:64px}.pd>img{display:none}}
@media print{.card,.tl,.box,.wave{break-inside:avoid}}`;
function lvReport(opt) {
  const rep = opt.rep || {}, mo = opt.mo || {}, live = opt.live || {}, goods = opt.goods || [], share = !!opt.share, T = (zh, en) => L([zh, en]);
  const E = s => String(s ?? '').replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
  const md = s => E(s).replace(/\*\*(.+?)\*\*/g, '<b>$1</b>');
  const arr = x => Array.isArray(x) ? x : [], fmt = n => Number(n || 0).toLocaleString('en-US'), r1 = x => fmt(x < 10 ? Math.round(x * 10) / 10 : Math.round(x));
  const sec = t => { const m = String(t || '').match(/(\d{1,2}):(\d{2})(?::(\d{2}))?/); return m ? (m[3] != null ? +m[1] * 3600 + +m[2] * 60 + +m[3] : +m[1] * 60 + +m[2]) : null; };
  const clk = s => [s / 3600 | 0, (s / 60 | 0) % 60, s % 60].map(x => String(x).padStart(2, '0')).join(':'), hm = m => clk(m * 60).slice(0, 5);
  const seek = s => share ? '' : ` onclick="parent.lvSeek(${s})"`;
  const pill = (s, label) => s == null ? '' : `<${share ? 'span' : 'button'} class="t"${seek(s)}>${E(label || clk(s))}</${share ? 'span' : 'button'}>`;
  const pic = u => u ? `<img src="${E(u)}" alt="" referrerpolicy="no-referrer"${share ? '' : ` onclick="parent.lvPic(this.getAttribute('src'))"`}>` : '';
  const card = (title, note, body) => `<section class="card"><h2>${title}${note ? `<small>${note}</small>` : ''}</h2>${body}</section>`;
  const box = (title, right, body) => `<div class="box"><div class="row hd"><h3>${title}</h3>${right}</div>${body}</div>`;
  // 单调三次曲线（Fritsch–Carlson，同 ui.html smoothPath）：平滑但不冲出相邻两点之间
  const smooth = P => { const n = P.length, f = v => v.toFixed(1); if (n < 2) return n ? `M${f(P[0][0])},${f(P[0][1])}` : '';
    const d = P.slice(1).map((p, i) => (p[1] - P[i][1]) / (p[0] - P[i][0])), t = P.map((_, i) => i === 0 ? d[0] : i === n - 1 ? d[n - 2] : d[i - 1] * d[i] <= 0 ? 0 : (d[i - 1] + d[i]) / 2);
    d.forEach((s, i) => { if (!s) { t[i] = t[i + 1] = 0; return; } const a = t[i] / s, b = t[i + 1] / s, q = a * a + b * b; if (q > 9) { const k = 3 / Math.sqrt(q); t[i] = k * a * s; t[i + 1] = k * b * s; } });
    let o = `M${f(P[0][0])},${f(P[0][1])}`; for (let i = 0; i < n - 1; i++) { const h = (P[i + 1][0] - P[i][0]) / 3; o += ` C${f(P[i][0] + h)},${f(P[i][1] + t[i] * h)} ${f(P[i + 1][0] - h)},${f(P[i + 1][1] - t[i + 1] * h)} ${f(P[i + 1][0])},${f(P[i + 1][1])}`; } return o; };
  // 每分钟：[{m, sold:[[商品序号, 件数]], comments, arrivals}]
  const ms = arr(mo.minutes), ps = arr(mo.products), n = Math.max(1, ms.length), at = new Map(ms.map(m => [m.m, m]));
  const tot = m => arr(m.sold).reduce((a, x) => a + x[1], 0);
  const sum = (a, b, f) => { let s = 0; for (let m = a; m <= b; m++) { const x = at.get(m); if (x) s += f(x); } return s; };
  // totalSold：录制期间各商品已售涨了多少（含没在讲时陆续付款、中途没采到的）；其中能对到具体哪一分钟的才画进图与时间线
  const totalSold = ps.reduce((a, p) => a + (+p.sold || 0), 0) || ms.reduce((a, m) => a + tot(m), 0);
  // shown：商品卡上的已售（结束时那个数，抖音页面上看到的就是它）；没有就用录制期间的
  const shown = p => +(p.to ?? p.sold) || 0, totalShown = ps.reduce((a, p) => a + shown(p), 0) || totalSold;
  const totalC = ms.reduce((a, m) => a + m.comments, 0), totalA = ms.reduce((a, m) => a + m.arrivals, 0), avgC = totalC / n, avgA = totalA / n;
  // 商品分色：卖得最多的四款各一色，其余一律灰（再多就分不清了）
  const order = ps.map((p, i) => i).sort((a, b) => shown(ps[b]) - shown(ps[a])), color = {}, hero = order.length && totalSold ? order[0] : -1;
  order.forEach((i, k) => { color[i] = k < 4 && shown(ps[i]) ? `var(--c${k + 1})` : 'var(--line2)'; });
  const short = t => { const m = String(t || '').match(/【([^】]+)】/); return (m ? m[1] : String(t || '')).slice(0, 14); };
  const findP = name => { const s = String(name || '').replace(/[（(].*$/, '').trim(); return s ? ps.findIndex(p => String(p.title || '').includes(s) || s.includes(short(p.title))) : -1; };
  // 进场记录空档：连续 5 分钟以上有评论、进场却是 0（插件那段没收到进场消息）；整场一条进场都没有 = 这个平台不给进场（视频号、企业微信）：不显示进场、不判空档
  const hasA = totalA > 0, gaps = [];
  if (hasA) { let a = null; for (const m of ms) { const g = m.arrivals === 0 && m.comments > 0; if (g && a == null) a = m.m; if ((!g || m === ms[ms.length - 1]) && a != null) { const b = g ? m.m : m.m - 1; if (b - a >= 4) gaps.push([a, b]); a = null; } } }
  const inGap = (a, b) => gaps.some(([x, y]) => x <= b && y >= a);
  // 空档里一件成交也没有：多半整段没采到（直播页被切走等）
  const gapName = ([a, b]) => sum(a, b, tot) ? T('没采到进场', 'arrivals not captured') : T('没采到进场与成交', 'arrivals and sales not captured');
  const pcs = k => T(`${fmt(k)} 件`, `${fmt(k)} sold`);

  // ── 概览 ──
  const dur = live.secs || (ms.length ? (ms[ms.length - 1].m + 1) * 60 : 0), top = f => ms.reduce((a, m) => !a || f(m) > f(a) ? m : a, null), peak = top(tot), peakC = top(m => m.comments);
  const kpi = (label, val, unit, sub) => `<div class="kpi"><span class="sm">${label}</span><b>${val}${unit ? `<small>${unit}</small>` : ''}</b><div class="row sm">${sub || ''}</div></div>`, per = (v, u) => T(`平均每分钟 ${r1(v)}`, `${r1(v)} per minute`);
  const kpis = (dur ? kpi(T('时长', 'Length'), clk(Math.round(dur))) : '')
    + (totalSold ? kpi(T('已售', 'Sold'), fmt(totalShown), T('件', ' '), hero >= 0 && shown(ps[hero]) < totalShown ? `${E(short(ps[hero].title))} ${Math.round(shown(ps[hero]) / totalShown * 100)}%` : '') + (tot(peak || {}) ? kpi(T('最高一分钟', 'Best minute'), fmt(tot(peak)), T('件', 'sold'), pill(peak.m * 60, hm(peak.m))) : '') : '')
    + (totalC ? kpi(T('评论', 'Comments'), fmt(Math.max(totalC, live.comments || 0)), '', `${per(avgC)}${pill(peakC.m * 60, T(`峰值 ${hm(peakC.m)}`, `Peak ${hm(peakC.m)}`))}`) : '')
    + (hasA ? kpi(T('进场', 'Arrivals'), fmt(totalA), '', per(avgA)) : '')
    + (mo.online_max ? kpi(T('最高在线', 'Peak viewers'), fmt(mo.online_max)) : '') + (mo.likes ? kpi(T('点赞', 'Likes'), fmt(mo.likes)) : '');
  let h = `<section class="card top">${share ? `<h1>${E([live.author, live.title].filter(Boolean).join(' · ') || T('直播', 'Live stream'))}</h1>` : ''}${arr(rep.tags).length ? `<div class="row">${rep.tags.map(t => `<span class="tag">${E(t)}</span>`).join('')}</div>` : ''}
    ${rep.one_line ? `<p class="one">${md(rep.one_line)}</p>` : ''}${kpis ? `<div class="kpis">${kpis}</div>` : ''}</section>`;

  // ── 全场节奏：有成交时上层成交柱（按商品分色）、下层评论（面积）与进场（线）；没有成交只画评论与进场。宽窄两张，按版面宽度显示一张（一张图缩到手机宽度字就看不清了） ──
  const waves = arr(rep.waves).map(w => {
    const a = sec(w.from), b = sec(w.to), pi = findP(w.product), m1 = a == null ? 0 : a / 60 | 0, m2 = b == null || b <= a ? m1 : Math.max(m1, (b - 1) / 60 | 0);   // to 是这一段结束的时刻（不含）
    return { w, a, b, pi, m1, m2, k: m2 - m1 + 1, sold: sum(m1, m2, m => arr(m.sold).filter(x => pi < 0 || x[0] === pi).reduce((s, x) => s + x[1], 0)), c: sum(m1, m2, m => m.comments), ar: sum(m1, m2, m => m.arrivals) };
  });
  const chart = (W, cls) => {
    const PL = 34, PR = 6, PW = W - PL - PR, m0 = ms[0].m, mEnd = ms[ms.length - 1].m, span = mEnd - m0 + 1, B = [1, 2, 3, 5, 10, 15, 20, 30].find(b => span / b * 7 <= PW) || 60, nb = Math.ceil(span / B), ST = PW / nb;
    const bk = Array.from({ length: nb }, (_, i) => ({ m: m0 + i * B, sold: {}, c: 0, a: 0, k: 0 }));
    for (const m of ms) { const b = bk[Math.floor((m.m - m0) / B)]; for (const [pi, k] of arr(m.sold)) b.sold[pi] = (b.sold[pi] || 0) + k; b.c += m.comments; b.a += m.arrivals; b.k++; }
    const S = totalSold > 0, TOP = 26, SH = S ? 170 : 0, iy0 = TOP + (S ? SH + 40 : 0), IH = S ? 64 : 130, H = iy0 + IH + 24, bsum = b => Object.values(b.sold).reduce((x, y) => x + y, 0);
    const nice = v => { const e = 10 ** Math.floor(Math.log10(v)), f = v / e; return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 5 ? 5 : 10) * e; };
    const yS = nice(Math.max(4, ...bk.map(bsum))), yI = nice(Math.max(2, ...bk.map(b => b.k ? Math.max(b.c, b.a) / b.k : 0)));
    const x = m => PL + (m - m0) / B * ST, mid = b => x(b.m) + ST / 2, yi = v => iy0 + IH - v / yI * IH, f = v => v.toFixed(1);
    const line = (y, c, v) => `<line x1="${PL}" x2="${W - PR}" y1="${y}" y2="${y}" class="${c}"/>${v == null ? '' : `<text x="${PL - 6}" y="${y + 4}" text-anchor="end">${v}</text>`}`;
    let g = `<defs><pattern id="gh${W}" width="7" height="7" patternTransform="rotate(45)" patternUnits="userSpaceOnUse"><line y2="7" stroke="var(--line2)" stroke-width="1.5"/></pattern></defs>`;
    for (const [a, b] of gaps) { const gx = x(a), gw = (b - a + 1) / B * ST; g += `<rect x="${f(gx)}" y="${TOP}" width="${f(gw)}" height="${iy0 + IH - TOP}" fill="url(#gh${W})" fill-opacity=".6"/>`; }
    if (S) {
      g += `<text x="${PL}" y="13">${B > 1 ? T(`每 ${B} 分钟卖出（件）`, `Sold per ${B} minutes`) : T('每分钟卖出（件）', 'Sold per minute')}</text>` + line(TOP, 'gr', yS) + (yS % 2 ? '' : line(TOP + SH / 2, 'gr', yS / 2)) + line(TOP + SH, 'ax');
      const bw = Math.max(3, ST - Math.max(1.5, ST * .22));
      for (const b of bk) { let y = TOP + SH; for (const [pi, k] of Object.entries(b.sold).sort((p, q) => q[1] - p[1])) { const hh = Math.max(2, k / yS * SH); y -= hh; g += `<rect x="${f(mid(b) - bw / 2)}" y="${f(y)}" width="${f(bw)}" height="${f(Math.max(1, hh - 1))}" rx="1.5" fill="${color[pi]}"/>`; } }
      waves.forEach((v, i) => { let best = null; for (const b of bk) if (b.m + B - 1 >= v.m1 && b.m <= v.m2 && (!best || bsum(b) > bsum(best))) best = b; if (!best || !bsum(best)) return; const cx = Math.min(W - PR - 14, Math.max(PL + 14, mid(best))), cy = Math.max(TOP + 8, TOP + SH - bsum(best) / yS * SH - 12); g += `<circle cx="${f(cx)}" cy="${f(cy)}" r="9" fill="var(--fg)"/><text x="${f(cx)}" y="${f(cy + 4)}" text-anchor="middle" style="fill:var(--panel);font-weight:700">${i + 1}</text>`; });
    }
    g += `<text x="${PL}" y="${iy0 - 13}">${T('每分钟评论', 'Comments per minute')}${hasA ? `<tspan dx="14" fill="var(--c2)">━</tspan> ${T('进场', 'Arrivals')}` : ''}</text>` + line(iy0, 'gr', yI) + line(iy0 + IH, 'ax');
    const pt = k => bk.filter(b => b.k).map(b => [mid(b), yi(b[k] / b.k)]), cp = pt('c'), cl = smooth(cp);   // 互动线画成平滑曲线（同首页直播卡与成品图表）
    if (cp.length) g += `<path d="M${f(cp[0][0])},${iy0 + IH} L${cl.slice(1)} L${f(cp[cp.length - 1][0])},${iy0 + IH} Z" fill="var(--c1)" fill-opacity=".16"/><path d="${cl}" fill="none" stroke="var(--c1)" stroke-width="1.6"/>`;
    if (hasA) g += `<path d="${smooth(bk.filter(b => b.k && !inGap(b.m, b.m + B - 1)).map(b => [mid(b), yi(b.a / b.k)]))}" fill="none" stroke="var(--c2)" stroke-width="1.6"/>`;
    const tick = [5, 10, 20, 30, 60].find(t => span / t * 46 <= PW) || 120;
    for (let m = Math.ceil(m0 / tick) * tick; m <= mEnd; m += tick) g += `<text x="${f(x(m))}" y="${H - 6}" text-anchor="middle">${hm(m)}</text>`;
    // 整列都能指、能点（点一下从那一刻放）
    for (const b of bk) g += `<rect class="hit" x="${f(x(b.m))}" y="${TOP}" width="${f(ST)}" height="${iy0 + IH - TOP}"${seek(b.m * 60)}><title>${hm(b.m)}${bsum(b) ? ` · ${pcs(bsum(b))}` : ''} · ${T('评论', 'comments')} ${b.c}${hasA ? ` · ${T('进场', 'arrivals')} ${b.a}` : ''}</title></rect>`;
    return `<svg class="ch ${cls}" viewBox="0 0 ${W} ${H}" role="img" aria-label="${T('全场节奏', 'Pace of the stream')}">${g}</svg>`;
  };
  if (ms.length && (totalSold || totalC)) {
    const rest = order.slice(4).filter(i => shown(ps[i])), it = (c, name, k) => `<span><i${c ? ` style="background:${c}"` : ''}></i>${name} <b>${pcs(k)}</b></span>`;
    h += card(T('全场节奏', 'Pace of the stream'), '', chart(720, 'w') + chart(330, 'n') + (totalSold || gaps.length ? `<div class="row lg">${order.slice(0, 4).filter(i => shown(ps[i])).map(i => it(color[i], E(short(ps[i].title)), shown(ps[i]))).join('')}${rest.length ? it('', T(`其余 ${rest.length} 款`, `${rest.length} more`), rest.reduce((a, i) => a + shown(ps[i]), 0)) : ''}${gaps.length ? `<span><i class="gap"></i>${gapName(gaps[0])}</span>` : ''}</div>` : ''));
  }

  // ── 成交时刻：可复用结构 + 每段话术与互动（速率与全场平均比） ──
  if (waves.length) {
    const fm = rep.formula || {}, rate = (label, v, k, avg) => { const r = v / k, d = avg ? Math.round((r / avg - 1) * 100) : 0; return `<div>${label} <b>${T(`${r1(r)} / 分钟`, `${r1(r)} / min`)}</b> ${d ? T(`比全场平均${d > 0 ? '高' : '低'} ${Math.abs(d)}%`, `${Math.abs(d)}% ${d > 0 ? 'above' : 'below'} average`) : ''}</div>`; };
    h += card(T('成交时刻', 'Selling moments'), E(fm.cadence), (arr(fm.steps).length ? `<div class="steps">${fm.steps.map((s, i) => `<div class="step"><h3>${i + 1}. ${E(s.name)}</h3><p>${md(s.desc)}</p></div>`).join('')}</div>` : '')
      + waves.map((v, i) => { const w = v.w; return `<article class="wave"><div class="row hd"><div class="row"><h3>${i + 1}</h3>${pill(v.a, `${clk(v.a || 0)}–${clk(v.b ?? v.a ?? 0)}`)}${pic(ps[v.pi]?.img)}<h3>${E(w.product)}</h3></div><div>${T(`${v.k} 分钟`, `${v.k} min`)} <b>${pcs(v.sold)}</b></div></div>
        <div class="two"><div class="said">${arr(w.steps).map(s => `<span class="tag">${E(s.stage)}</span><div>${arr(s.quotes).map(q => `<div>${pill(sec(q.at))} “${E(q.text)}”</div>`).join('')}</div>`).join('')}</div>
        <div class="side">${rate(T('评论', 'Comments'), v.c, v.k, avgC)}${!hasA || inGap(v.m1, v.m2) ? '' : rate(T('进场', 'Arrivals'), v.ar, v.k, avgA)}${w.ask ? `<div><b>${T('观众在问', 'Viewers asked')}</b> ${md(w.ask)}</div>` : ''}${w.noise ? `<div><b>${T('刷屏', 'Spam')}</b> ${md(w.noise)}</div>` : ''}</div></div></article>`; }).join(''));
  }

  // ── 时间线：每段附这段的成交、评论、进场 ──
  const tl = arr(rep.timeline).map(t => { const a = sec(t.from) ?? 0, b = sec(t.to) ?? a, m1 = a / 60 | 0, m2 = Math.max(m1, (b / 60 | 0) - (b % 60 ? 0 : 1)); return { t, a, b, m1, m2, sold: sum(m1, m2, tot), c: sum(m1, m2, m => m.comments), ar: sum(m1, m2, m => m.arrivals) }; });
  if (tl.length) {
    const val = r => totalSold ? r.sold : r.c, mx = Math.max(1, ...tl.map(val));
    h += card(T('时间线', 'Timeline'), T(`${tl.length} 段`, `${tl.length} parts`), tl.map(r => `<div class="tl"><div>${pill(r.a, `${clk(r.a).slice(0, 5)}–${clk(r.b).slice(0, 5)}`)}<div class="sm">${[r.sold ? pcs(r.sold) : '', r.c ? T(`评论 ${fmt(r.c)}`, `${fmt(r.c)} comments`) : '', r.ar ? T(`进场 ${fmt(r.ar)}`, `${fmt(r.ar)} arrivals`) : ''].filter(Boolean).map(x => `<span class="nw">${x}</span>`).join(' ') || (inGap(r.m1, r.m2) ? gapName(gaps.find(([x, y]) => x <= r.m2 && y >= r.m1)) : '')}</div>${val(r) ? `<div class="bar"><i style="width:${Math.max(4, Math.round(val(r) / mx * 100))}%"></i></div>` : ''}</div><div><h3>${E(r.t.title)}</h3><p>${md(r.t.text)}</p></div></div>`).join(''));
  }

  // ── 商品：模型列的规格、价格、赠品、限时说法 + 已售与商品卡的讲解时段 ──
  const pr = arr(rep.products);
  if (pr.length) {
    const yuan = v => v == null ? '' : '¥' + (+v).toFixed(2).replace(/\.00$/, ''), mx = Math.max(1, ...ps.map(shown));
    h += card(T('商品', 'Products'), T(`${pr.length} 款`, `${pr.length}`), `<table><thead><tr><th>${T('商品', 'Product')}</th><th>${T('直播价', 'Price')}</th><th>${T('已售', 'Sold')}</th></tr></thead><tbody>${pr.map(r => {
      const pi = findP(r.title), p = ps[pi], gd = goods.find(g => String(g.title || '').includes(short(r.title))) || {}, k = p ? shown(p) : gd.orders;
      return `<tr><td><div class="pd">${pic(gd.img || p?.img)}<div><h3>${E(r.title)}</h3><p>${md(r.spec)}</p>${r.limit ? `<p class="sm">${md(r.limit)}</p>` : ''}${arr(gd.spans).length ? `<div class="row">${gd.spans.map(s => pill(s[0], `${clk(s[0]).slice(0, 5)}–${s[1] == null ? T('在讲', 'now') : clk(s[1]).slice(0, 5)}`)).join('')}</div>` : ''}</div></div></td>
        <td><b>${E(r.price || yuan(gd.price))}</b>${r.anchor ? `<p class="sm">${T('对比', 'Compared with')} ${E(r.anchor)}</p>` : ''}${r.gift ? `<p class="sm">${T('赠', 'Gift')} ${E(r.gift)}</p>` : ''}</td>
        <td>${k == null ? '—' : `<b>${fmt(k)}</b>${p && k ? `<div class="bar"><i style="width:${Math.round(k / mx * 100)}%;background:${color[pi]}"></i></div>` : ''}`}</td></tr>`; }).join('')}</tbody></table>`);
  }

  // ── 观众关注 ──
  const st = { ok: ['ok', T('已回应', 'Answered')], noise: ['', T('刷屏', 'Spam')] }, grid = x => `<div class="grid">${x}</div>`;
  if (arr(rep.audience).length) h += card(T('观众关注', 'What viewers asked'), '', grid(rep.audience.map(a => { const [c, t] = st[a.status] || ['wait', T('没回应', 'Unanswered')]; return box(E(a.title), `<span class="tag ${c}" title="${E(a.status_text)}">${t}</span>`, `<div class="row q">${arr(a.asks).map(q => `<span>${E(q.text)}${+q.n > 1 ? ` ×${+q.n}` : ''}</span>`).join('')}</div>${a.response ? `<p>${md(a.response)}</p>` : ''}`); }).join('')));

  // ── 知识分享：核心观点（带原话）、方法、案例与数据、提到的工具；带货：话术；都有：可复用的知识点 ──
  const li = (x, f) => `<ul>${arr(x).map(y => `<li>${f(y)}</li>`).join('')}</ul>`, say = (t, x) => `<p class="say">“${E(t)}”</p>${x.note ? `<p>${md(x.note)}</p>` : ''}`;
  if (arr(rep.points).length) h += card(T('核心观点', 'Key points'), '', grid(rep.points.map(x => box(E(x.title), pill(sec(x.at)), say(x.quote, x))).join('')));
  const know = [...arr(rep.methods).map(m => box(E(m.name), pill(sec(m.at)), li(m.steps, md))), ...(arr(rep.cases).length ? [box(T('案例与数据', 'Cases and figures'), '', li(rep.cases, c => `${pill(sec(c.at))} <b>${E(c.title)}</b> ${md(c.text)}`))] : []), ...(arr(rep.tools).length ? [box(T('提到的工具', 'Tools mentioned'), '', li(rep.tools, x => `<b>${E(x.name)}</b> ${md(x.use)}`))] : [])];
  if (know.length) h += card(T('方法、案例与工具', 'Methods, cases and tools'), '', grid(know.join('')));
  if (arr(rep.scripts).length) h += card(T('话术', 'Lines that worked'), '', grid(rep.scripts.map(s => box(E(s.role), pill(sec(s.at)), say(s.text, s))).join('')));
  if (arr(rep.knowledge).length) h += card(T('可复用的知识点', 'Reusable takeaways'), '', grid(rep.knowledge.map(g => box(E(g.group), '', li(g.items, md))).join('')));
  return `<!doctype html><html lang="${T('zh-CN', 'en')}" class="${share ? '' : 'app'}${opt.dark ? ' dark' : ''}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>${LV_REPORT_CSS}${opt.vars ? `\n:root{${opt.vars}}` : ''}</style></head><body><main class="page">${h}</main></body></html>`;
}
