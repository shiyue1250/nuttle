// X 页面上的帖子标记（ISOLATED world，只在顶层页面）：作者名下面一行——粉丝数、「破圈 N×」、「高收藏」和「选题」按钮。
// 数字不从页面拿：X 经本机代理采集，帖子进库后向囤囤鼠要（刷到 → 进库有一点延迟，没要到的隔一会儿再要，最多 4 次）。
// 流速（浏览 / 小时）≥ 1,000 蓝色、≥ 1 万橙色。引用卡片里的作者也标一行。
// 流速默认是发布以来的平均；同一条帖子隔 5 分钟以上又采到一次，就改显示这两次之间的「近 N/小时」（现在还涨不涨）。
// 浏览不到 100 的不显示流速（样本太少，算出来没意义）；不按发帖时间卡——串门要看的正是刚发就起量的帖子。发帖不满 6 分钟的按 6 分钟算。
// 「可串门」= 发帖 3 小时内、回复不超过 12 条、不是广告（X 运营手册给串门定的标准）。
// 「选题」= 囤囤鼠里的收藏（唯一的标记）：点了之后在「刚记下」的收藏里，AI 按收藏取。
// 门槛照 XPand 的口径：破圈 = 粉丝不超过 5 万（没有下限，几个粉丝的小号也算）、浏览 ≥ 1 万、浏览 ÷ 粉丝 ≥ 10；
// 高收藏 = 点赞 ≥ 20、收藏 ≥ 20、收藏 ÷ 点赞 ≥ 50%。推广帖（广告）的浏览是买来的，两个标记都不给。
// ponytail: 帖子靠 article[data-testid=tweet] 和时间链接里的 /status/<id> 认，X 改结构后只是不出标记，不影响采集
(() => {
  if (window.__nuttleX) return;   // 静态注册与补注入可能落到同一页面
  window.__nuttleX = true;
  const ZH = /^zh/i.test(navigator.language);
  const T = ZH ? { fans: ' 粉丝', hot: '破圈 ', sav: '高收藏', rate: '/小时', near: '近 ', go: '可串门', pick: '☆ 选题', picked: '★ 已记选题' } : { fans: ' followers', rate: '/h', near: 'now ', go: 'Reply now', hot: 'Reach ', sav: 'High saves', pick: '☆ Pick', picked: '★ Picked' };
  const num = (n) => (ZH && n >= 1e4 ? (n / 1e4).toFixed(1).replace(/\.0$/, '') + ' 万' : Math.round(n).toLocaleString());
  const css = document.createElement('style');
  css.textContent = `.nuttle-x{display:flex;align-items:center;gap:6px;margin:2px 0 3px;font:12.5px/1.3 system-ui,"Microsoft YaHei UI",sans-serif;color:rgb(113,118,123)}
.nuttle-x b{display:inline-flex;align-items:center;height:19px;padding:0 8px;border-radius:10px;font-weight:700;font-size:12px}
.nuttle-x .r1{color:#1d8fd6;font-weight:600}.nuttle-x .r2{color:#d9661f;font-weight:700}.nuttle-x.q{margin:1px 0 2px;font-size:12px}
.nuttle-x b.go{background:rgba(29,143,214,.15);color:#1d8fd6}
.nuttle-x b.hot{background:rgba(224,117,45,.16);color:#d9661f}.nuttle-x b.sav{background:rgba(42,157,111,.16);color:#22916a}
.nuttle-x button{margin-left:auto;height:21px;padding:0 9px;border:1px solid rgba(113,118,123,.45);border-radius:11px;background:transparent;color:inherit;font:600 12px/1 inherit;cursor:pointer;white-space:nowrap}
.nuttle-x button:hover{border-color:#22916a;color:#22916a}.nuttle-x button.on{background:#1e372e;border-color:#1e372e;color:#fff}`;
  (document.head || document.documentElement).appendChild(css);

  const data = new Map(), tries = new Map();   // 帖子编号 → 数字；→ 已经要过几次
  const first = new Map(), asked = new Map();   // 第一次采到时的 { 浏览, 时间 }；上次去要是什么时候（旧数字隔一分钟再要一次）
  const sec = () => Date.now() / 1000;
  const ask = (msg) => new Promise((r) => { try { chrome.runtime.sendMessage(msg, (v) => r(chrome.runtime.lastError ? null : v)); } catch { r(null); } });   // 扩展重载后旧页面里发不出去
  const idOf = (a) => { const m = /\/status\/(\d+)/.exec(a.querySelector('a[href*="/status/"] time')?.closest('a')?.getAttribute('href') || ''); return m ? m[1] : ''; };
  const NAME = '[data-testid="User-Name"]', QUOTE = 'div[role="link"]';

  // 屏幕上要标的位置：[外框, 作者名, 帖子编号, 是不是引用帖]。引用卡片里的时间没有链接，编号取外层帖子记下的 quote_of
  function spots() {
    const out = [];
    for (const a of document.querySelectorAll('article[data-testid="tweet"]')) {
      const id = idOf(a), names = [...a.querySelectorAll(NAME)];
      const card = (n) => { const q = n.closest(QUOTE); return q && a.contains(q) ? q : null; };
      const main = names.find((n) => !card(n));
      if (id && main) out.push([a, main, id, false]);
      const qid = data.get(id)?.quote_of;
      for (const n of names) if (qid && card(n)) out.push([card(n), n, qid, true]);
    }
    return out;
  }

  function paint(box, name, id, quote) {
    const d = data.get(id), sel = quote ? '.nuttle-x.q' : '.nuttle-x:not(.q)';
    let row = box.querySelector(sel);
    // 引用卡片：发布时间对得上才算同一条（同 XPand，不按名字猜）
    const ok = d && d.followers > 0 && (!quote || Date.parse(name.querySelector('time')?.dateTime || '') / 1000 === d.create_time);
    if (!ok) { if (row && row.dataset.id !== id) row.remove(); return; }   // X 复用帖子节点：上一条的标记不能留在这一条上
    if (!row) {
      // 放在作者名那一行的下面：主帖往上找到与操作栏（role=group）同一层的那一块；引用卡片往上找到旁边还有别的内容的那一层
      let h = name;
      const stop = (p) => (quote ? p === box || p.textContent !== h.textContent : p === box || p.querySelector('[role="group"]'));
      while (h.parentElement && !stop(h.parentElement)) h = h.parentElement;
      row = document.createElement('div'); row.className = 'nuttle-x' + (quote ? ' q' : '');
      (!quote && h.parentElement === box ? name : h).after(row);
    }
    const age = sec() - d.create_time, go = !d.promoted && age >= 0 && age <= 3 * 3600 && d.reply_count <= 12;
    const sig = [id, d.fav, d.view_count, d.seen, go].join();
    if (row.dataset.sig === sig) return;
    row.dataset.id = id; row.dataset.sig = sig;
    const x = d.view_count / d.followers, live = !d.promoted && d.view_count > 0;
    const hot = live && d.followers <= 50000 && d.view_count >= 10000 && x >= 10;
    const sav = live && d.like_count >= 20 && d.bookmark_count >= 20 && d.bookmark_count / d.like_count >= 0.5;
    // 流速 = 浏览 ÷ 发布到采到这个数时的小时数（最短按 6 分钟），发布以来的平均，不是最近一小时的增量
    const hrs = Math.max((d.seen - d.create_time) / 3600, 0.1), avg = live && d.seen && d.create_time && d.view_count >= 100 ? d.view_count / hrs : 0;
    const rate = d.recent >= 0 ? d.recent : avg;
    row.textContent = '';
    const add = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; e.textContent = text; row.appendChild(e); return e; };
    add('span', '', num(d.followers) + T.fans);
    if (avg >= 1) add('span', rate >= 10000 ? 'r2' : rate >= 1000 ? 'r1' : '', (d.recent >= 0 ? T.near : '') + num(rate) + T.rate).title = `${d.view_count.toLocaleString()} ÷ ${hrs.toFixed(1)} h = ${num(avg)}${T.rate}`;
    if (go) add('b', 'go', T.go).title = `${Math.round(age / 60)} min · ${d.reply_count}`;
    if (hot) add('b', 'hot', T.hot + Math.round(x).toLocaleString() + '×').title = `${d.view_count.toLocaleString()} ÷ ${d.followers.toLocaleString()}`;
    if (sav) add('b', 'sav', T.sav).title = `${d.bookmark_count.toLocaleString()} ÷ ${d.like_count.toLocaleString()} = ${Math.round(d.bookmark_count / d.like_count * 100)}%`;
    const btn = add('button', d.fav ? 'on' : '', d.fav ? T.picked : T.pick);
    btn.type = 'button';
    btn.onclick = async (ev) => {
      ev.preventDefault(); ev.stopPropagation();   // 帖子整块是个链接，不拦会跳进详情
      const on = !data.get(id).fav;
      const r = await ask({ action: 'X_PICK', id, on });
      if (r && r.ok) { data.get(id).fav = on; draw(); }
    };
  }
  const draw = () => { for (const s of spots()) paint(...s); };

  let timer = 0;
  async function scan() {
    draw();
    // 还没数字的去要（最多 4 次）；有数字但已经是 3 分钟前采到的，隔一分钟再要一次（X 刷新、点进详情后库里会有新数字）
    const old = (id) => data.has(id) && sec() - data.get(id).seen > 180 && sec() - (asked.get(id) || 0) > 50;
    const want = [...new Set(spots().map((s) => s[2]).filter((id) => (!data.has(id) && (tries.get(id) || 0) < 4) || old(id)))];
    if (!want.length) return;
    for (const id of want) { tries.set(id, (tries.get(id) || 0) + 1); asked.set(id, sec()); }
    const r = await ask({ action: 'X_LOOKUP', ids: want.slice(0, 100) });
    // 只收半小时内采到的：以前刷到过的帖子，库里先是旧数字，等这次的进库了才算数（同 XPand：过期的数字不显示）
    for (const [id, v] of Object.entries((r && r.items) || {})) {
      if (sec() - v.seen >= 1800) continue;   // 旧版应用不给 seen：照收
      const f = first.get(id);
      if (!f) first.set(id, { v: v.view_count, t: v.seen });
      else if (v.seen - f.t >= 300 && v.view_count >= f.v) v.recent = (v.view_count - f.v) / ((v.seen - f.t) / 3600);
      else if (data.get(id)?.recent >= 0) v.recent = data.get(id).recent;
      data.set(id, v);
    }
    draw();
    // 还没进库的等一下再要；刚拿到外层帖子、才知道引用帖编号的，马上再要一轮
    if (spots().some((s) => !data.has(s[2]) && (tries.get(s[2]) || 0) < 4)) later(want.some((id) => !data.has(id)) ? 1500 : 50);
  }
  const later = (ms) => { clearTimeout(timer); timer = setTimeout(scan, ms); };
  new MutationObserver(() => later(400)).observe(document.documentElement, { childList: true, subtree: true });
  setInterval(scan, 60000);   // 页面不动时也隔一分钟看一次：旧数字要不要重新要、「可串门」过没过时
  later(600);
})();
