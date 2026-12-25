// ── 数据查看：左原始 JSON（每个值带锚点），右按类型拆出的字段；点右边定位左边，反之亦然 ──
// 类型：文本 / 数字 / 布尔 / 时间 / 链接 / 图片 / 视频 / 音频；字符串里套的 JSON 自动展开
const IMG_EXT = /\.(jpe?g|png|gif|webp|bmp|svg|avif|heic)$/i, VID_EXT = /\.(mp4|m3u8|mov|webm|flv|m4v|avi|mkv)$/i,
  AUD_EXT = /\.(mp3|m4a|aac|wav|ogg|flac)$/i;
const KIND_NAME = { text:'文本', number:'数字', bool:'布尔', time:'时间', link:'链接', image:'图片', video:'视频', audio:'音频' };
const VW_TREE_MAX = 400 * 1024;   // ponytail: 超过 400 KB 左侧退化成纯文本，不建锚点，免得 DOM 过大卡死
const VW_ROWS = 500;              // 右侧先列这么多个字段，「显示更多」再加
let vw = {};
function urlKind(v) {
  if (/^data:image\//i.test(v)) return 'image';
  if (!/^(https?:)?\/\/\S+$/i.test(v)) return null;
  let u; try { u = new URL(v, location.href); } catch { return null; }
  if (IMG_EXT.test(u.pathname) || /wx_fmt=/.test(u.search) || /qpic\.cn$/.test(u.hostname)) return 'image';
  if (VID_EXT.test(u.pathname)) return 'video';
  if (AUD_EXT.test(u.pathname)) return 'audio';
  return 'link';
}
function timeOf(k, v) {
  // 键名像时间、值是 10 位秒 / 13 位毫秒且落在 2000~2100 年；或 ISO 日期字符串
  if (typeof v === 'number' && /(time|date|_at$|^ts$|stamp)/i.test(k)) {
    const ms = v > 1e12 ? v : v * 1000;
    if (ms > 946684800000 && ms < 4102444800000) return new Date(ms);
  }
  if (typeof v === 'string' && /^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}/.test(v)) { const d = new Date(v); if (!isNaN(d)) return d; }
  return null;
}
const fmtDate = d => new Date(d.getTime() - d.getTimezoneOffset() * 6e4).toISOString().slice(0, 19).replace('T', ' ');
function embedded(v) {
  if (typeof v !== 'string' || v.length < 2 || !/^\s*[\[{]/.test(v)) return undefined;
  try { const o = JSON.parse(v); return o && typeof o === 'object' ? o : undefined; } catch { return undefined; }
}
// 一次遍历：生成左侧 HTML，并收集叶子字段 {path, key, v, kind, a}，a 为左侧锚点 id
function vwBuild(v, path, key, ind, leaves, anchor, tree) {
  const pad = '  '.repeat(ind);
  if (v !== null && typeof v === 'object') {
    const arr = Array.isArray(v), ks = arr ? v.map((_, i) => i) : Object.keys(v);
    let h = arr ? '[' : '{';
    ks.forEach((k, i) => {
      const p = arr ? `${path}[${k}]` : (path ? `${path}.${k}` : String(k));
      h += '\n' + pad + '  ' + (arr ? '' : `<span class="k">${esc(JSON.stringify(String(k)))}</span>: `)
        + vwBuild(v[k], p, arr ? key : String(k), ind + 1, leaves, anchor, tree) + (i < ks.length - 1 ? ',' : '');
    });
    return h + (ks.length ? '\n' + pad : '') + (arr ? ']' : '}');
  }
  const id = anchor || (tree ? 'j' + (vw.n++) : '');
  const inner = embedded(v);
  if (inner !== undefined) vwBuild(inner, path, key, 0, leaves, id, false);   // 套娃 JSON：字段展开，锚点指回这个字符串
  else leaves.push({ path, key, v, a: id, kind: vwKind(key, v) });
  if (!tree || anchor) return '';
  const cls = typeof v === 'string' ? 's' : typeof v === 'number' ? 'n' : 'b';
  const txt = cls === 's' ? hl(JSON.stringify(v), vw.q) : esc(String(v));
  return `<span id="${id}" class="${cls}" onclick="vwLocate('${id}')">${txt}</span>`;
}
function vwKind(k, v) {
  if (timeOf(k, v)) return 'time';
  if (typeof v === 'number') return 'number';
  if (typeof v === 'boolean' || v === null) return 'bool';
  const u = urlKind(v);
  // 无后缀的图床 / 视频地址（如微信 headImage）靠字段名兜底；认错了图片会加载失败并退回文字
  if (u === 'link' && /(img|image|pic|photo|cover|avatar|thumb|icon|logo|banner|poster)/i.test(k)) return 'image';
  if (u === 'link' && /(video|play_?url|stream)/i.test(k)) return 'video';
  return u || 'text';
}
// 找「主列表」：元素最多的对象数组，右侧按条拆卡片
function mainList(v, path) {
  let best = null;
  (function walk(o, p) {
    if (!o || typeof o !== 'object') return;
    if (Array.isArray(o)) {
      if (o.length > 1 && o.every(x => x && typeof x === 'object' && !Array.isArray(x)) && (!best || o.length > best.n)) best = { p, n: o.length };
      o.forEach((x, i) => walk(x, `${p}[${i}]`));
    } else for (const k of Object.keys(o)) walk(o[k], p ? `${p}.${k}` : k);
  })(v, path);
  return best;
}
function vwValue(f) {
  const v = f.v, s = String(v);
  switch (f.kind) {
    case 'image': return `<img src="${esc(cimg(s))}" referrerpolicy="no-referrer" loading="lazy" alt="${esc(f.key)}"
      onerror="this.replaceWith(Object.assign(document.createElement('span'),{className:'muted',textContent:'${L(['图片无法加载：', 'Image failed to load: '])}'+this.getAttribute('src').slice(0, 80)}))">`;
    case 'video': return /\.m3u8/i.test(s) ? `${extLink(s, esc(s), '')}<span class="tag">${L(['m3u8，需在浏览器打开', 'm3u8, open it in a browser'])}</span>`
      : `<video src="${esc(s)}" controls preload="metadata" referrerpolicy="no-referrer"></video>`;
    case 'audio': return `<audio src="${esc(s)}" controls preload="none"></audio>`;
    case 'link': return extLink(s, esc(s), '');
    case 'time': return `${fmtDate(timeOf(f.key, v))}<span class="tag">${L(['原值', 'Raw value'])} ${esc(s)}</span>`;
    case 'bool': return `<span class="muted">${esc(s)}</span>`;
    default: return s === '' ? `<span class="muted">${L(['（空）', '(empty)'])}</span>` : hl(s, vw.q);
  }
}
function vwRender() {
  const on = vw.filter, shown = f => !on || (on === 'text' ? ['text', 'number', 'bool', 'time'].includes(f.kind) : f.kind === on);
  const cnt = {}; vw.leaves.forEach(f => { const g = ['number', 'bool', 'time'].includes(f.kind) ? 'text' : f.kind; cnt[g] = (cnt[g] || 0) + 1; });
  $('vwChips').innerHTML = [['', '全部', vw.leaves.length], ...['text', 'image', 'video', 'audio', 'link'].filter(k => cnt[k]).map(k => [k, KIND_NAME[k], cnt[k]])]
    .map(([k, n, c]) => `<button class="vchip${on === k ? ' on' : ''}" onclick="vw.filter='${k}';vw.max=VW_ROWS;vwRender()">${n} ${c}</button>`).join(' ');
  const row = (f, base) => `<div class="fr" data-a="${f.a}" onclick="vwLocate('${f.a}', this)" title="${esc(f.path)}">
      <div class="fk">${esc(base && f.path.startsWith(base) ? f.path.slice(base.length).replace(/^\./, '') : f.path)}</div>
      <div class="fv${f.kind === 'text' ? ' t' : ''}">${vwValue(f)}</div></div>`;
  // 按条分组；不在主列表里的归「其他字段」（-1，排最前）
  const m = vw.list, recs = new Map();
  for (const f of vw.leaves) if (shown(f)) {
    const i = m && f.path.startsWith(m.p + '[') ? parseInt(f.path.slice(m.p.length + 1)) : -1;
    recs.has(i) ? recs.get(i).push(f) : recs.set(i, [f]);
  }
  const all = [...recs].sort((a, b) => a[0] - b[0]);
  vw.rows = all.flatMap(x => x[1]);
  let left = vw.max, html = '';
  for (const [i, fs] of all) {
    if (left <= 0) break;
    const base = i < 0 ? '' : `${m.p}[${i}]`, title = i >= 0 ? W(`第 ${i + 1} 条 / 共 ${m.n} 条`, `${i + 1} of ${m.n}`) : m ? W('其他字段', 'Other fields') : W('字段', 'Fields');
    html += `<div class="rec"><h4>${title}</h4>${fs.slice(0, left).map(f => row(f, base)).join('')}</div>`;
    left -= fs.length;
  }
  if (vw.rows.length > vw.max) html += `<button type="button" class="nds-link" onclick="vw.max+=2*VW_ROWS;vwRender()">${W('显示更多', 'Show more')}</button>`;
  $('vwPrev2').innerHTML = html || `<div class="empty">${W('暂无字段', 'No fields')}</div>`;
}
function vwLocate(id, fromRow) {
  if (!id) return;
  document.querySelectorAll('#dlgView .hit').forEach(e => e.classList.remove('hit'));
  const left = document.getElementById(id);
  if (left) { left.classList.add('hit'); if (fromRow) longSeek(left); }
  const find = () => [...document.querySelectorAll(`#vwPrev2 .fr[data-a="${id}"]`)];
  let rows = find();
  const i = fromRow || rows.length ? -1 : vw.rows.findIndex(f => f.a === id);
  if (i >= 0) { vw.max = i + VW_ROWS; vwRender(); rows = find(); }   // 右边还没列到的，接着列到它
  rows.forEach(r => r.classList.add('hit'));
  if (!fromRow && rows[0]) rows[0].scrollIntoView({ block: 'center' });
}
async function vwLoad() {
  // 带上 host 精确到这一个接口（走索引）；翻页带回第一页的总数，不让服务端重数
  const my = ++vwSeq;
  const r = await req(`/api/raw?path=${encodeURIComponent(vw.path)}&host=${encodeURIComponent(vw.host || '')}&index=${vw.index}`
    + (vw.q ? '&q=' + encodeURIComponent(vw.q) : '') + (vw.index && vw.total ? '&total=' + vw.total : '')).catch(e => ({ error: e.message }));
  if (my !== vwSeq) return;   // 连点上一条 / 下一条：只认最后一次

  if (r.error) return toast(r.error);
  vw.total = r.total;
  $('vwTitle').textContent = r.url || vw.path;
  $('vwSub').textContent = `${vw.index + 1} / ${r.total} · ${fmtAgo(r.ts)}`;
  $('vwPrev').disabled = vw.index <= 0;
  $('vwNext').disabled = vw.index >= r.total - 1;
  let data;
  try { data = JSON.parse(r.body); } catch { data = undefined; }
  vw.text = data === undefined ? r.body : JSON.stringify(data, null, 2);
  vw.leaves = []; vw.n = 0; vw.filter = ''; vw.max = VW_ROWS;
  if (data === undefined) { $('vwJson').innerHTML = longText(hl(r.body, vw.q)); vw.list = null; vwRender(); return; }
  const tree = vw.text.length <= VW_TREE_MAX;
  const html = vwBuild(data, '', '', 0, vw.leaves, '', tree);
  $('vwJson').innerHTML = longText(tree ? html : hl(vw.text, vw.q));
  vw.list = mainList(data, '');
  vwRender();
  $('vwJson').scrollTop = 0; $('vwPrev2').scrollTop = 0;
  const m = $('vwJson').querySelector('mark');
  if (m) longSeek(m);
}
let vwSeq = 0;
async function viewRaw(path, q, host) {
  vw = { path, q, host, index: 0 };
  await vwLoad();
  if (!dlgView.open) dlgView.showModal();
}
