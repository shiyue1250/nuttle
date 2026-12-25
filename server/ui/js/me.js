// ── 首页「关于我」（→ CLARITY-R2 一页）：画像 + 本机 AI 会话活动。/api/me 五分钟取一次；
// 一周图总按本周取，左上切「今天」时另取今天的 24 小时；读不到就说读不到，不当成没数据 ──
const me = { d: null, td: null, at: 0, range: 'week', gen: false, fail: '', err: '' };
async function meLoad(force) {
  if (!force && Date.now() - me.at < 300000) return;
  me.at = Date.now();
  const get = r => fetch('/api/me?range=' + r).then(x => x.json()).catch(e => ({ error: e.message || String(e) }));
  const [d, td] = await Promise.all([get('week'), me.range === 'today' ? get('today') : null]);
  me.err = d?.error || '';
  if (!d.error) me.d = d;
  me.td = td && !td.error ? td.time : null;
  if (view === 'ov') nwRender();
}
const meIc = d => `<span class="me-ic"><svg viewBox="0 0 24 24">${d}</svg></span>`;
// 分享弹窗开关行的图标
const ME_TR = ['<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>', '<path d="M20 6L9 17l-5-5"/>', '<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>', '<path d="M12 3l2.6 5.6 6.1.7-4.5 4.2 1.2 6L12 16.6 6.6 19.5l1.2-6L3.3 9.3l6.1-.7z"/>', '<path d="M21 12a8 8 0 0 1-11.6 7.1L3 21l1.9-6.4A8 8 0 1 1 21 12z"/>'];
// 「11 月第 2 周」
function meWeek(t) { const d = new Date((t || Date.now() / 1000) * 1000); return L([`${d.getMonth() + 1} 月第 ${Math.ceil(d.getDate() / 7)} 周`, d.toLocaleDateString('en', { month: 'short', day: 'numeric' })]); }
const ME_MARK = '<svg class="ab-mark" viewBox="0 0 180 180" aria-hidden="true"><circle cx="90" cy="90" r="69" fill="none" stroke="currentColor"/><circle cx="90" cy="90" r="48" fill="none" stroke="currentColor" stroke-dasharray="5 6"/><path d="M65 92l16 16 35-41M90 4v24M90 152v24M4 90h24M152 90h24" fill="none" stroke="currentColor" stroke-width="3"/></svg>';
const meHrs = s => L([`${Math.floor(s / 3600)}时${Math.floor(s % 3600 / 60)}分`, `${Math.floor(s / 3600)}h ${Math.floor(s % 3600 / 60)}m`]);
// 24 小时柱：没活动的钟点画浅底槽，不画假走势
function meHourSvg(hours) {
  const a = hours?.length === 24 ? hours : Array(24).fill(0), mx = Math.max(...a, 1);
  return `<svg viewBox="0 0 400 150" role="img" aria-label="${L(['24 小时 AI 会话活动分布', 'AI session activity by hour'])}">${[30, 65, 100].map(y => `<line class="g" x1="0" y1="${y}" x2="400" y2="${y}"/>`).join('')}`
    + a.map((v, i) => { const h = v / mx * 95; return `<rect class="${v ? 'v' : 'e'}" x="${i * 16 + 4}" y="${119 - h}" width="9" height="${Math.max(h, 2)}"><title>${i}${L(['点', ':00'])} · ${Math.floor(v / 60)}${L(['分钟', ' min'])}</title></rect>`; }).join('')
    + `<text x="0" y="142">00:00</text><text x="94" y="142">06:00</text><text x="191" y="142">12:00</text><text x="288" y="142">18:00</text><text x="400" y="142" text-anchor="end">24:00</text></svg>`;
}
// 一周七个槽：还没到的日子（或读不到）写 —，与真实 0 分开
function meWeekSvg(days) {
  const a = days || [], mx = Math.max(...a.filter(v => v != null), 1), wd = L(['一,二,三,四,五,六,日', 'M,T,W,T,F,S,S']).split(',');
  return `<svg viewBox="0 0 400 165" role="img" aria-label="${L(['本周每天的 AI 会话时长', 'AI session time per day this week'])}">` + wd.map((d, i) => { const v = a[i], h = v == null ? 0 : v / mx * 110;
    return `<rect class="e" x="${i * 56 + 12}" y="10" width="32" height="120"/>` + (v == null ? `<text x="${i * 56 + 23}" y="78">—</text>` : v ? `<rect class="v" x="${i * 56 + 12}" y="${130 - h}" width="32" height="${Math.max(h, 2)}"><title>${d} · ${meHrs(v)}</title></rect>` : '')
      + `<text x="${i * 56 + 24}" y="154">${d}</text>`; }).join('') + '</svg>';
}
function meRender() {
  const p = me.d?.portrait, wk = me.d?.time, t = me.range === 'today' ? me.td : wk;
  if (!p && me.d?.can && !me.fail && !me.gen) meGen('new');
  // 画像：旧版存的是 line / line2，新版是 story 段落
  const story = p ? (p.story?.length ? p.story : [p.line, p.line2].filter(Boolean)) : [];
  const [eye, title, body] = p ? [p.kernel || meWeek(p.week), p.title, story.map(x => `<p>${esc(x)}</p>`).join('')]
    : me.gen ? ['', L(['正在写你的画像…', 'Writing your portrait…']), '']
    : me.fail ? ['', L(['画像生成失败', 'Portrait not written']), `<p>${esc(me.fail)}</p>`]
    : me.err && !me.d ? ['', L(['记录读取失败', 'Could not load your records']), `<p>${esc(me.err)}</p>`]
    : ['', L(['你的故事，正在发生', 'Your story is just starting']), `<p>${L(['使用记录不足', 'Not enough activity yet'])}</p>`];
  const v = x => x == null ? '—' : x, day = (wk?.days || []), days = wk ? day.filter(x => x > 0).length : 0;
  $('scT').textContent = L(['我的 AI 活动画像', 'My AI activity profile']); $('scS').textContent = '';
  put($('scR'), `<div class="seg-pill">${[['today', L(['今天', 'Today'])], ['week', L(['本周', 'This week'])]].map(([k, n]) => `<button type="button" aria-pressed="${me.range === k}" onclick="me.range='${k}';meLoad(true)">${n}</button>`).join('')}</div>`
    + (p ? `<button class="btn-ok" onclick="meShare()">${L(['生成分享竖图', 'Share as an image'])}</button>` : me.fail || (me.err && !me.d) ? `<button class="btn-ok" onclick="${me.fail ? "me.fail='';meGen('new')" : 'meLoad(true)'}">${L(['重试', 'Retry'])}</button>` : ''));
  const items = p ? [[p.title, story[0] || ''], ...story.slice(1).map(x => ['', x]), ...(p.gold ? [['', p.gold]] : [])] : [];
  const h = (t, n = '', end = '') => `<h3 class="lk-h">${t}<span class="num">${n}</span>${end}</h3>`, num = (t, x) => `<div class="lk-ln">${t}<span class="lk-r">${x}</span></div>`;
  put($('scMe'), `<div class="nw-two"><section>${h(L(['AI 眼里的工作习惯', 'How AI sees your habits']), items.length || '', p ? `<button type="button" class="lk-more" onclick="meLine()">${L(['换种说法', 'Rephrase'])}</button><button type="button" class="lk-more" onclick="meNotMe(this)">${L(['不像我', 'Not me'])}</button>` : '')}`
    + (items.map(([t1, d]) => `<div class="me-p">${t1 ? `<b>${esc(t1)}</b>` : ''}<p>${esc(d)}</p></div>`).join('') || dsNone('person', title, body.replace(/<\/?p>/g, '')))
    + `</section><section>${h(L(['活跃时段', 'Active hours']), t ? meHrs(t.total) : '')}<div class="ab-ch">${meHourSvg(t?.hours)}</div>`
    + h(L(['这一周', 'This week']), wk ? meHrs(wk.total) : '') + `<div class="ab-ch">${meWeekSvg(wk ? [...day, ...Array(Math.max(0, 7 - day.length)).fill(null)] : null)}</div>`
    + num(L(['代码提交', 'Commits']), v(t?.commits)) + num(L(['最长连续活动', 'Longest run']), t?.longest ? meHrs(t.longest.s) : '—') + num(L(['有记录的天数', 'Active days']), wk ? days : '—') + num(L(['22—2 点活动占比', 'Share 22:00–02:00']), wk?.total ? Math.round(wk.night / wk.total * 100) + '%' : '—')
    + `</section></div>`);
}
// 生成 / 换一句：过不了出处核对的话程序不出，失败就把这屏收起（不出空壳）
async function meGen(act) {
  me.gen = true;
  const r = await post('/api/me/portrait', { act }).catch(e => ({ error: e.message }));
  me.gen = false;
  if (r.error) {
    if (act === 'new') { me.fail = r.error; if (view === 'ov') nwRender(); }
    return toast('✗ ' + r.error);
  }
  if (me.d) me.d.portrait = r;
  if (view === 'ov') nwRender();
  if ($('dlgMe').open) meDraw();
}
function meLine() { toast(L(['正在换一种表达…', 'Rewriting…'])); meGen('line'); }
// 不像我：说一句哪里不像（可不写），记下后按这句重写；记下的会一直影响以后的画像
async function meNotMe(at) {
  const why = await askPop(at, { title: L(['哪一项与你不符？', 'What doesn’t sound like you?']), placeholder: L(['例如：不是熬夜，是在等待海外回复', 'e.g. I am not a night owl, I wait for overseas replies']), area: true, ok: L(['调整画像', 'Adjust']) });
  if (why === null) return;
  const r = await post('/api/me/portrait', { act: 'not_me', why: why.trim() });
  if (r.error) return toast('✗ ' + r.error);
  toast(L(['已记录，正在重写…', 'Noted. Rewriting…']));
  meGen('new');
}

// ── 分享：一张竖图（第一人称，不带客户、项目、同事的名字），原话和数字默认不带 ──
const meSh = { q: false, n: false, size: '3:4' };
function meShare() { meMs(); meDraw(); dlgMe.showModal(); }
function meMs() {
  const tog = (k, t, ic) => `<div class="me-row">${meIc(ic)}<div class="lb"><b>${t}</b></div><span class="track${meSh[k] ? ' on' : ''}" role="switch" tabindex="0" aria-checked="${meSh[k]}" aria-label="${t}" onclick="meSh.${k}=!meSh.${k};meDraw()" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span></div>`;
  put($('meMs'), tog('q', L(['带上我说过的原话', 'Include my own words']), ME_TR[4])
    + tog('n', L(['带上这周的数字', 'Include this week’s numbers']), '<path d="M5 9h14M5 15h14M10 3L8 21M16 3l-2 18"/>')
    + `<div class="me-row" role="button" tabindex="0" onclick="meLine()" onkeydown="keyAct(event,this)" style="cursor:pointer">${meIc('<path d="M21 12a9 9 0 1 1-3-6.7L21 8M21 3v5h-5"/>')}<div class="lb"><b>${L(['换一种说法', 'Say it differently'])}</b></div><span class="sub">›</span></div>`
    + `<div class="me-row">${meIc('<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="M21 16l-5-5-9 9"/>')}<div class="lb"><b>${L(['尺寸', 'Size'])}</b></div><span class="seg">${[['3:4', L(['竖图 3:4', 'Portrait 3:4'])], ['1:1', L(['方图', 'Square'])], ['9:16', L(['长图', 'Story'])]].map(([k, t]) => `<button class="${meSh.size === k ? 'act' : ''}" onclick="meSh.size='${k}';meMs();meDraw()">${t}</button>`).join('')}</span></div>`
    + `<div class="me-ft"><button class="mini" onclick="meSave()">${L(['保存图片', 'Save image'])}</button><button class="mini pri" onclick="meCopy()">${L(['复制图片', 'Copy image'])}</button></div>`);
}
let meImg = null;
// 画分享图（2 倍分辨率）；同一人同一周星星位置固定（种子 = 周）
let meDrawN = 0;
async function meDraw() {
  const p = me.d?.portrait, c = $('meCv');
  if (!p) return;
  const n0 = ++meDrawN;
  await document.fonts?.ready;   // 字体没到就量，宽度不准
  if (!meImg) { meImg = new Image(); meImg.src = '/vendor/nut.png'; await meImg.decode().catch(() => { }); }
  if (n0 !== meDrawN) return;   // 连点开关时只画最后一次
  const W = 600, H = { '3:4': 800, '1:1': 600, '9:16': 1066 }[meSh.size];
  c.width = W; c.height = H;
  const g = c.getContext('2d'), F = '"Inter",-apple-system,"PingFang SC","Microsoft YaHei",sans-serif';
  const bg = g.createLinearGradient(0, 0, W * .3, H);
  bg.addColorStop(0, '#121418'); bg.addColorStop(1, '#1d2433');
  g.fillStyle = bg; g.fillRect(0, 0, W, H);
  let sd = p.seed || 7;
  const rnd = () => (sd = (sd * 9301 + 49297) % 233280) / 233280;
  g.fillStyle = 'rgba(255,255,255,.55)';
  for (let i = 0; i < 40; i++) { g.beginPath(); g.arc(rnd() * W, rnd() * H * .45, rnd() * 1.6 + .6, 0, 7); g.fill(); }
  const X = 44, CW = W - 88, SAFE = H - 108;   // 底部两行署名（基线 H-64 / H-32）上面留出来，内容不许越过
  const sh = p.share || '', cut = sh.search(/[，,]/), a = cut > 0 ? sh.slice(0, cut + 1) : '', b = cut > 0 ? sh.slice(cut + 1) : sh;
  const tags = (p.traits || []).map(t => t.name).filter(Boolean), qs = meSh.q ? (p.traits || []).slice(0, 2).map(t => t.quote).filter(Boolean) : [];
  const tm = meSh.n && me.d?.time, num = tm ? [tm.total && L([`AI 会话 ${meDur(tm.total)}`, `${meDur(tm.total)} with AI`]), tm.commits && L([`${tm.commits} 次提交`, `${tm.commits} commits`])].filter(Boolean).join(' · ') : '';
  g.textBaseline = 'alphabetic';
  // 同一套排版先空跑量高度（draw=false），返回内容最低点
  const flow = (o, draw) => {
    let bot = 0;
    const wrap = (t, x, y, w, lh, color, font) => { g.font = font; g.fillStyle = color; let line = ''; const out = s => { if (draw) g.fillText(s, x, y); bot = y + 8; y += lh; }; for (const ch of t) { if (g.measureText(line + ch).width > w && line) { out(line); line = ch; } else line += ch; } if (line) out(line); return y; };
    let y = 64;
    y = wrap(L([`我的囤囤鼠画像 · ${meWeek(p.week)}`, `My Nuttle portrait · ${meWeek(p.week)}`]), X, y, CW, 30, '#9aa6b8', `22px ${F}`);
    y = wrap(p.title, X, y + 52, CW, 52, '#fff', `700 44px ${F}`);
    if (o.ns) { if (draw && meImg.complete) g.drawImage(meImg, (W - o.ns) / 2, y + 6, o.ns, o.ns); bot = y + 6 + o.ns; y += o.ns + 34; } else y += 12;
    // 第一人称那句：逗号后半句金色
    if (a) y = wrap(a, X, y, CW, 44, '#fff', `500 30px ${F}`);
    y = wrap(b, X, y, CW, 44, '#efd08a', `500 30px ${F}`);
    if (o.q) for (const q of qs) y = wrap(`${W('「', '“')}${q}${W('」', '”')}`, X, y + 6, CW, 32, '#cfd5df', `22px ${F}`);
    if (o.n && num) y = wrap(num, X, y + 6, CW, 32, '#9aa6b8', `22px ${F}`);
    // 性格名小标签
    g.font = `22px ${F}`;
    let x = X; y += 16;
    for (const t of tags.slice(0, o.t)) {
      const w = g.measureText(t).width + 28;
      if (x + w > W - X && x > X) { x = X; y += 48; }
      if (draw) { g.fillStyle = 'rgba(255,255,255,.08)'; g.strokeStyle = 'rgba(255,255,255,.14)'; g.beginPath(); g.roundRect(x, y, w, 38, 12); g.fill(); g.stroke(); g.fillStyle = '#d8dde6'; g.fillText(t, x + 14, y + 27); }
      bot = y + 38; x += w + 12;
    }
    return bot;
  };
  const big = meSh.size === '1:1' ? 170 : 260, opts = [];
  for (let ns = big; ns >= 100; ns -= 20) opts.push({ ns, t: tags.length, q: 1, n: 1 });
  for (let t = tags.length; t >= 0; t--) opts.push({ ns: 0, t, q: 1, n: 1 });
  opts.push({ ns: 0, t: 0, q: 1, n: 0 }, { ns: 0, t: 0, q: 0, n: 0 });
  flow(opts.find(o => flow(o, false) <= SAFE) || opts[opts.length - 1], true);
  // 底部：品牌与网址（ponytail: 二维码等有现成的生成库再换）
  g.fillStyle = '#8e98aa'; g.font = `22px ${F}`;
  g.fillText(L(['囤囤鼠 Nuttle', 'Nuttle']), X, H - 64); g.fillText(L(['测测你是哪只 · nuttle.dev', 'Find yours · nuttle.dev']), X, H - 32);
}
const meBlob = () => new Promise(r => $('meCv').toBlob(r, 'image/png'));
async function meSave() { const a = document.createElement('a'); a.href = URL.createObjectURL(await meBlob()); a.download = L(['我的囤囤鼠画像.png', 'my-nuttle-portrait.png']); a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 5000); }
async function meCopy() {
  try { await navigator.clipboard.write([new ClipboardItem({ 'image/png': meBlob() })]); toast(L(['已复制图片', 'Image copied'])); }
  catch (e) { toast('✗ ' + e.message); }
}

// 分享图上的时长
const meDur = s => { const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60); return h ? L([`${h} 小时 ${String(m).padStart(2, '0')} 分`, `${h}h ${String(m).padStart(2, '0')}m`]) : L([`${m} 分`, `${m}m`]); };
