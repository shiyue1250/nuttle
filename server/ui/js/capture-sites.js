// ── 平台：决定插件在哪些网站上注入采集脚本 ──
// 某个 host 落在哪个平台下，多个命中取最具体的（与插件 platformOf 同一规则）
function platOf(host) {
  return (state.platforms || []).filter(x => {
    const base = (x.host || '').replace(/^\*\./, '');
    return base && (host === base || (x.host.startsWith('*.') && host.endsWith('.' + base)));
  }).sort((a, b) => b.host.length - a.host.length)[0] || null;
}
// 平台下的接口 = 采到过的 host+path 里落在该平台的；点平台弹框逐个开关
const epsOf = host => (state.endpoints || []).filter(e => platOf(e.host)?.host === host);
let ifHost = null;
function openIfaces(host) { ifHost = host; renderIfaces(); drOpen('dlgIface'); }
dlgIface.addEventListener('close', () => { ifHost = null; });
// 接口用途：用户自己填的优先，其次映射市场平台包的标注（域名命中 + 路径含 match）
function hostIn(host, pats) {
  return pats.some(p => { const b = p.replace(/^\*\./, '');
    return host === b || (p.startsWith('*.') && host.endsWith('.' + b)); });
}
function ifaceLabel(e) {
  const n = (state.iface_notes || []).find(x => x.host === e.host && x.path === e.path);
  if (n) return { text: n.note, mine: true };
  const l = (state.iface_labels || []).find(x => e.path.includes(x.match) && hostIn(e.host, JSON.parse(x.hosts || '[]')));
  return l ? { text: l.label, mine: false } : null;
}
// 用途输入框失焦 / 回车即保存；与当前显示值相同则不提交，清空则删除自填备注（回落到市场标注）
async function saveNote(el) {
  const v = el.value.trim();
  if (v === el.dataset.orig) return;
  el.dataset.orig = v;
  const r = await post('/api/interface/note', { host: el.dataset.host, path: el.dataset.path, note: v });
  if (r.error) return toast(r.error);
  toast(v ? '已保存' : '已清除');
  poll();
}
function renderIfaces() {
  if (!ifHost) return;
  // 正在输入用途时不重绘，否则 3 秒一次的轮询会把输入框连同光标一起冲掉
  if (dlgIface.contains(document.activeElement) && document.activeElement.tagName === 'INPUT') return;
  const p = (state.platforms || []).find(x => x.host === ifHost), eps = epsOf(ifHost);
  const off = eps.filter(e => e.muted).length;
  $('ifTitle').textContent = p?.label || ifHost;
  $('ifSub').textContent = L([`${eps.length} 个接口${off ? ` · 已关 ${off} 个` : ''}`, `${eps.length} endpoints${off ? ` · ${off} off` : ''}`]);
  put($('ifBody'), eps.length ? eps.map(e => { const lab = ifaceLabel(e), v = lab ? lab.text : ''; return `
    <tr class="${e.muted ? 'muted' : ''}">
      <td style="max-width:0;width:45%"><div class="mono ell" title="${esc(e.host + e.path)}">${esc(e.path)}</div>
        <div class="sub" style="font-size:var(--fs-xs)">${L([`${e.hits} 次 · ${fmtAgo(e.last_ts)}`, `${e.hits}× · ${fmtAgo(e.last_ts)}`])}</div></td>
      <td><div style="display:flex;align-items:center;gap:var(--sp-2)">
            <input class="purpose" value="${esc(v)}" data-orig="${esc(v)}" data-host="${esc(e.host)}" data-path="${esc(e.path)}"
                   placeholder="添加用途" onblur="saveNote(this)" onkeydown="if(event.key==='Enter')this.blur()">
            ${lab && !lab.mine ? '<span class="chip m" style="margin:0" title="平台插件标注">插件</span>' : ''}</div></td>
      <td class="r" style="width:1%">
        <span class="track${e.muted ? '' : ' on'}" style="display:inline-block;cursor:pointer;vertical-align:middle"
              title="${e.muted ? '已关闭，点击开启' : '已开启，点击关闭'}"
              onclick="setIface(${jsq(e.host)},${jsq(e.path)}, ${e.muted ? 'true' : 'false'})"><span class="knob"></span></span></td></tr>`; }).join('')
    : '<tr><td colspan="3" class="empty">暂无接口，打开该网站后列出</td></tr>');
}
function fold(k) {
  const el = $('fold' + k), closed = el.classList.toggle('closed');
  try { localStorage.setItem('fold' + k, closed ? '1' : ''); } catch {}
}
async function setIface(host, path, enabled) {
  const r = await post('/api/interface', { items: [{ host, path }], enabled });
  if (r.error) toast(r.error);
  poll();
}
async function setIfaces(platform, enabled) {
  const items = epsOf(platform).map(e => ({ host: e.host, path: e.path }));
  const r = await post('/api/interface', { items, enabled });
  if (r.error) return toast(r.error);
  toast(L([`已${enabled ? '开启' : '关闭'}全部 ${items.length} 个接口`, `All ${items.length} endpoints turned ${enabled ? 'on' : 'off'}`]));
  poll();
}

// ── 发现的网站：插件上报的已开标签页，按注册域名去重，已被平台覆盖的不再列 ──
function siteRule(host) {
  // ponytail: 不引完整 Public Suffix List；两字母国家域名下的 com/net/org/gov/edu/co/ac 当二级后缀，
  // 覆盖 com.cn / co.uk / com.my 这类。漏判（如 github.io 上的子站）会合得偏宽，可在「接口」里逐个关
  if (/^[\d.]+$/.test(host) || !host.includes('.')) return host;
  const parts = host.split('.');
  const sld = parts.length > 2 && /^[a-z]{2}$/.test(parts.at(-1)) && /^(com|net|org|gov|edu|co|ac)$/.test(parts.at(-2));
  const n = sld ? 3 : 2;
  return '*.' + parts.slice(-n).join('.');
}
// 发现：用户自己加的网站（不属于任何已装平台）+ 浏览器里开着、还没被市场覆盖的网站
const wild = (pat, h) => pat === h || (pat.startsWith('*.') && (h === pat.slice(2) || h.endsWith(pat.slice(1))));
const covered = h => (state.platforms || []).some(p => p.pack && wild(p.host, h)) || (state.plugin_domains || []).some(d => wild(d, h));
const discSeen = new Map(); // 网站 → 上次看到的采集条数，用来算「+N 新」
function renderDiscover() {
  const mine = (state.platforms || []).filter(p => !p.pack);
  const groups = new Map();
  for (const t of state.tabs || []) {
    if (/^(localhost|127\.0\.0\.1)$/.test(t.host) || platOf(t.host) || covered(t.host)) continue;
    const rule = siteRule(t.host);
    const g = groups.get(rule) || { rule, hosts: [], title: '' };
    g.hosts.push(t.host); g.title = g.title || t.title;
    groups.set(rule, g);
  }
  const gs = [...groups.values()];
  const ago = state.ext.config_ago, alive = ago !== null && ago < EXT_ALIVE;
  $('dsNote').textContent = '';
  const rows = mine.map(p => {
    const eps = epsOf(p.host), off = eps.filter(e => e.muted).length;
    // 发现来的数据没有映射卡，首页和侧栏都看不到：在这里给每个网站报「采了多少、最近何时」，新进来时亮 15 秒
    const hits = eps.reduce((s, e) => s + (e.hits || 0), 0), last = Math.max(0, ...eps.map(e => e.last_ts || 0));
    const seen = discSeen.get(p.host) || { hits, at: 0, delta: 0 };
    if (hits > seen.hits) { seen.delta = hits - seen.hits; seen.at = Date.now(); }
    seen.hits = hits; discSeen.set(p.host, seen);
    const fresh = Date.now() - seen.at < 15000;
    return `<tr><td><div class="${p.enabled ? '' : 'muted'}" translate="no">${esc(p.label || p.host)}</div>
      <div class="muted" style="font-size:var(--fs-xs);margin-top:2px">${p.label && p.label !== p.host ? `<span class="mono" translate="no">${esc(p.host)}</span> · ` : ''}${hits ? W(`已采 ${hits} 条 · `, `${hits} captured · `) + fmtAgo(last) : W('暂无数据，刷新该网页', 'No data yet — reload the page')}${fresh ? ` <span class="stt on">+${seen.delta} 新</span>` : ''}</div></td>
      <td style="width:1%"><button type="button" role="switch" aria-checked="${!!p.enabled}" class="track" aria-label="${esc(W('采集 ', 'Capture ') + (p.label || p.host))}" title="${p.enabled ? '发现中，点击暂停' : '已暂停，点击继续'}" onclick="togglePlatform(${jsq(p.host)}, ${!p.enabled})"><span class="knob"></span></button></td>
      <td style="width:1%"><div class="acts"><button class="mini" style="min-width:84px" onclick="openIfaces(${jsq(p.host)})">${W(`接口 ${eps.length}${off ? ` · 关 ${off}` : ''}`, `${eps.length} endpoints${off ? ` · ${off} off` : ''}`)}</button>${wkMore(`<button class="ghost danger-t" onclick="delPlatform(${jsq(p.host)})">${W('移除', 'Remove')}</button>`)}</div></td></tr>`;
  }).concat(gs.map(g => `<tr><td><div translate="no">${esc(g.title || g.hosts[0])}</div><div class="muted mono" style="font-size:var(--fs-xs);margin-top:2px">${esc(g.hosts.join('  '))}</div></td>
      <td colspan="2" class="r"><button class="mini" onclick="adoptSite(${jsq(g.rule)},${jsq(g.title)})">开始发现</button></td></tr>`));
  // 扩展断开时即使已有自己加的网站也要提示，否则「开着的网站」整段消失却看不出原因
  const offNote = '浏览器扩展未连接';
  put($('discover'), rows.length ? `<table><tbody>${rows.join('')}</tbody></table>${alive ? '' : `<div class="empty" style="padding:12px 18px">${offNote}</div>`}`
    : `<div class="empty" style="padding:18px">${!alive ? offNote : '暂无可发现的网站'}</div>`);
}
function siteName(title) {
  // 「商品详情 - 京东」这类标题，站点名一般在最后一段
  const parts = (title || '').split(/\s[-|–—_]\s/).map(x => x.trim()).filter(Boolean);
  return parts.length > 1 ? parts[parts.length - 1] : (title || '').trim();
}
async function adoptSite(rule, title) {
  await platformPost({ host: rule, label: siteName(title) });
  toast('已开始发现，刷新该网页');
}
async function installExt(browser) {
  // Windows 写外部扩展注册表、Mac 写 External Extensions 文件，浏览器启动时才读——进程还在（含后台常驻）就装不上（Chrome 实测），
  // 所以先征得同意关掉浏览器，后端写好后重新打开；写不进去或其他系统时拖入商店版 .crx
  const name = browser === 'edge' ? 'Edge' : 'Chrome';
  if (/Windows|Mac/.test(navigator.userAgent) && await askPop(null, { title:W(`安装到 ${name}`,`Install in ${name}`), actions: [['', W('取消','Cancel')], ['ok', W(`关闭 ${name} 并安装`,`Close ${name} and install`), 'pri']],
    msg:W(`需要先关闭 ${name} 浏览器，未保存的网页内容需先保存`,`${name} has to close first. Save anything unsaved in it.`) }) !== 'ok') return;
  const r = await post('/api/extension/install', { browser });
  if (r.error) return toast(r.error);
  const old = W('此前手动加载过旧版的，启用后在扩展页移除旧版','If you loaded an older copy by hand, remove it on the extensions page afterwards');
  if (r.mode === 'store') return askPop(null, { title:W(`安装到 ${name}`,`Install in ${name}`), actions: [['ok', W('知道了','OK'), 'pri']],
    msg:W(`${name} 已重新打开，在右上角弹出的提示中点击「启用扩展程序」（${r.version}）`,`${name} is open again. Click “Enable extension” in the prompt at the top right (${r.version}).`)+'\n\n'+old });
  await askPop(null, { title:W(`安装到 ${name}`,`Install in ${name}`), actions: [['ok', W('知道了','OK'), 'pri']],
    msg:W('扩展文件：','Extension file: ')+r.file+'\n\n1. '+(r.opened ? W('在已打开的扩展页中','Go to the extensions page that just opened') : W(`在 ${name} 地址栏输入 ${browser}://extensions 打开扩展页`,`Open ${browser}://extensions in ${name}`))+'\n'
      + W('2. 将已选中的文件拖入扩展页，点击「添加扩展程序」','2. Drag the selected file onto that page and click “Add extension”')+'\n\n'+old });
}
async function platformPost(body) {
  const r = await post('/api/platform', body);
  if (r.error) toast(r.error); else gdPlatChecked();
  poll();
}
const togglePlatform = (host, enabled) => platformPost({ host, enabled });
// 移除发现的网站（原来点了直接删、没有任何提示）：后端只删这一行设置，撤销按原样加回
async function delPlatform(host) {
  const p = (state.platforms || []).find(x => x.host === host);
  const r = await post('/api/platform', { host }, 'DELETE');
  poll();
  if (r.error) return toast('✗ ' + r.error);
  toast(L(['已移除', 'Removed']), p && { label: L(['撤销', 'Undo']), run: () => platformPost({ host, label: p.label || '', enabled: !!p.enabled }) });
}

