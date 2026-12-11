// X 页面上的帖子标记（ISOLATED world，只在顶层页面）：作者名下面一行——粉丝数、「破圈 N×」、「高收藏」和「选题」按钮。
// 数字不从页面拿：X 经本机代理采集，帖子进库后向囤囤鼠要（刷到 → 进库有一点延迟，没要到的隔一会儿再要，最多 4 次）。
// 「选题」= 囤囤鼠里的收藏（唯一的标记）：点了之后在「刚记下」的收藏里，AI 按收藏取。
// 门槛照 XPand 的口径：破圈 = 粉丝不超过 5 万（没有下限，几个粉丝的小号也算）、浏览 ≥ 1 万、浏览 ÷ 粉丝 ≥ 10；
// 高收藏 = 点赞 ≥ 20、收藏 ≥ 20、收藏 ÷ 点赞 ≥ 50%。推广帖（广告）的浏览是买来的，两个标记都不给。
// ponytail: 帖子靠 article[data-testid=tweet] 和时间链接里的 /status/<id> 认，X 改结构后只是不出标记，不影响采集
(() => {
  if (window.__nuttleX) return;   // 静态注册与补注入可能落到同一页面
  window.__nuttleX = true;
  const ZH = /^zh/i.test(navigator.language);
  const T = ZH ? { fans: ' 粉丝', hot: '破圈 ', sav: '高收藏', pick: '☆ 选题', picked: '★ 已记选题' } : { fans: ' followers', hot: 'Reach ', sav: 'High saves', pick: '☆ Pick', picked: '★ Picked' };
  const num = (n) => (ZH && n >= 1e4 ? (n / 1e4).toFixed(1).replace(/\.0$/, '') + ' 万' : Math.round(n).toLocaleString());
  const css = document.createElement('style');
  css.textContent = `.nuttle-x{display:flex;align-items:center;gap:6px;margin:2px 0 3px;font:12.5px/1.3 system-ui,"Microsoft YaHei UI",sans-serif;color:rgb(113,118,123)}
.nuttle-x b{display:inline-flex;align-items:center;height:19px;padding:0 8px;border-radius:10px;font-weight:700;font-size:12px}
.nuttle-x b.hot{background:rgba(224,117,45,.16);color:#d9661f}.nuttle-x b.sav{background:rgba(42,157,111,.16);color:#22916a}
.nuttle-x button{margin-left:auto;height:21px;padding:0 9px;border:1px solid rgba(113,118,123,.45);border-radius:11px;background:transparent;color:inherit;font:600 12px/1 inherit;cursor:pointer;white-space:nowrap}
.nuttle-x button:hover{border-color:#22916a;color:#22916a}.nuttle-x button.on{background:#1e372e;border-color:#1e372e;color:#fff}`;
  (document.head || document.documentElement).appendChild(css);

  const data = new Map(), tries = new Map();   // 帖子编号 → 数字；→ 已经要过几次
  const ask = (msg) => new Promise((r) => { try { chrome.runtime.sendMessage(msg, (v) => r(chrome.runtime.lastError ? null : v)); } catch { r(null); } });   // 扩展重载后旧页面里发不出去
  const idOf = (a) => { const m = /\/status\/(\d+)/.exec(a.querySelector('a[href*="/status/"] time')?.closest('a')?.getAttribute('href') || ''); return m ? m[1] : ''; };

  function paint(a, id) {
    const d = data.get(id), name = a.querySelector('[data-testid="User-Name"]');
    if (!d || !name || !(d.followers > 0)) return;
    let row = a.querySelector(':scope .nuttle-x');
    if (!row) {
      // 放在「头像右边那一栏」里、作者名那一行的下面：从作者名往上找到与操作栏（role=group）同一层的那一块，插在它后面
      let h = name;
      while (h.parentElement && h.parentElement !== a && !h.parentElement.querySelector('[role="group"]')) h = h.parentElement;
      row = document.createElement('div'); row.className = 'nuttle-x';
      (h.parentElement === a ? name : h).after(row);
    }
    if (row.dataset.id === id && row.dataset.fav === String(d.fav)) return;
    row.dataset.id = id; row.dataset.fav = String(d.fav);
    const x = d.view_count / d.followers;
    const hot = !d.promoted && d.followers <= 50000 && d.view_count >= 10000 && x >= 10;
    const sav = !d.promoted && d.like_count >= 20 && d.bookmark_count >= 20 && d.bookmark_count / d.like_count >= 0.5;
    row.textContent = '';
    const add = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; e.textContent = text; row.appendChild(e); return e; };
    add('span', '', num(d.followers) + T.fans);
    if (hot) add('b', 'hot', T.hot + Math.round(x).toLocaleString() + '×').title = `${d.view_count.toLocaleString()} ÷ ${d.followers.toLocaleString()}`;
    if (sav) add('b', 'sav', T.sav).title = `${d.bookmark_count.toLocaleString()} ÷ ${d.like_count.toLocaleString()} = ${Math.round(d.bookmark_count / d.like_count * 100)}%`;
    const btn = add('button', d.fav ? 'on' : '', d.fav ? T.picked : T.pick);
    btn.type = 'button';
    btn.onclick = async (ev) => {
      ev.preventDefault(); ev.stopPropagation();   // 帖子整块是个链接，不拦会跳进详情
      const cur = data.get(id), on = !cur.fav;
      const r = await ask({ action: 'X_PICK', id, on });
      if (r && r.ok) { data.get(id).fav = on; paint(a, id); }
    };
  }

  let timer = 0;
  async function scan() {
    const want = [];
    for (const a of document.querySelectorAll('article[data-testid="tweet"]')) {
      const id = idOf(a);
      if (!id) continue;
      if (data.has(id)) { paint(a, id); continue; }
      const old = a.querySelector('.nuttle-x');   // X 复用帖子节点：上一条帖子的标记不能留在这一条上
      if (old && old.dataset.id !== id) old.remove();
      if ((tries.get(id) || 0) < 4 && !want.includes(id)) want.push(id);
    }
    if (!want.length) return;
    for (const id of want) tries.set(id, (tries.get(id) || 0) + 1);
    const r = await ask({ action: 'X_LOOKUP', ids: want.slice(0, 100) });
    // 只收半小时内采到的：以前刷到过的帖子，库里先是旧数字，等这次的进库了才算数（同 XPand：过期的数字不显示）
    for (const [id, v] of Object.entries((r && r.items) || {})) if (!(Date.now() / 1000 - v.seen >= 1800)) data.set(id, v);   // 旧版应用不给 seen：照收
    for (const a of document.querySelectorAll('article[data-testid="tweet"]')) { const id = idOf(a); if (data.has(id)) paint(a, id); }
    if (want.some((id) => !data.has(id))) later(1500);   // 还没进库的：等一下再要
  }
  const later = (ms) => { clearTimeout(timer); timer = setTimeout(scan, ms); };
  new MutationObserver(() => later(400)).observe(document.documentElement, { childList: true, subtree: true });
  later(600);
})();
