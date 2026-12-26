// ── 媒体：不依赖 JSON 结构，服务端把响应里所有字符串扫一遍认出图片 / 视频链接 ──
let media = [], mediaPath = '', mediaDir = '', mdSel = new Set();
async function viewMedia(path, host) {
  mediaPath = path; mediaDir = ''; mdSel = new Set();
  // 带上 host 精确到这一个接口（走索引）
  const r = await req('/api/media?path=' + encodeURIComponent(path) + '&host=' + encodeURIComponent(host || '')).catch(e => toast(e.message));
  if (!r) return;
  media = r.items || [];
  media.forEach(m => mdSel.add(m.url));          // 默认全选
  $('mdKind').value = '';
  renderMedia();
  dlgMedia.showModal();
}
const mdShown = () => media.filter(m => !$('mdKind').value || m.kind === $('mdKind').value);
function renderMedia() {
  const list = mdShown();
  $('mdTitle').textContent = L(['媒体文件', 'Media files']) + (list.length ? ` · ${list.length}` : ''); $('mdPath').textContent = mediaPath;
  $('mdTbl').hidden = $('mdAll').hidden = $('mdDl').hidden = !list.length; $('mdKind').hidden = !media.length;
  put($('mdNone'), list.length ? '' : dsNone('tiles', L(['暂无图片或视频', 'No images or videos'])));
  $('mdBody').innerHTML = list.map(m => `
    <tr>
      <td><input type="checkbox" ${mdSel.has(m.url) ? 'checked' : ''}
             onchange="this.checked ? mdSel.add(${jsq(m.url)}) : mdSel.delete(${jsq(m.url)});mdSync()"></td>
      <td>${m.kind === 'image'
            ? `<img src="${esc(cimg(m.url))}" referrerpolicy="no-referrer" loading="lazy"
                    style="width:44px;height:44px;object-fit:cover;border-radius:6px;background:var(--bg)"
                    onerror="this.replaceWith(Object.assign(document.createElement('span'),{className:'chip w',textContent:'图片'}))">`
            : '<span class="chip m" style="margin:0">视频</span>'}</td>
      <td style="width:100%;max-width:0"><a href="${esc(m.url)}" onclick="event.preventDefault();openUrl(this.href)" class="mono ell" style="display:block;max-width:none;color:var(--fg)"
             title="${esc(m.url)}">${esc(m.url)}</a></td>
      <td class="r muted">${m.n}</td>
    </tr>`).join('');
  mdSync();
}
// 全选按钮跟着现状写「全选 / 全不选」，一个没选时「下载选中」不能点
function mdSync() {
  const list = mdShown(), n = list.filter(m => mdSel.has(m.url)).length;
  $('mdAll').textContent = list.length && n === list.length ? L(['全不选', 'Select none']) : L(['全选', 'Select all']);
  $('mdDl').disabled = !n;
}
function mdToggleAll() {
  const list = mdShown();
  const all = list.every(m => mdSel.has(m.url));
  list.forEach(m => all ? mdSel.delete(m.url) : mdSel.add(m.url));
  renderMedia();
}
async function mdDownload() {
  const urls = mdShown().filter(m => mdSel.has(m.url)).map(m => m.url);
  if (!urls.length) return;
  toast(L([`正在下载 ${urls.length} 个文件…`, `Downloading ${urls.length}…`]));
  const r = await post('/api/media/download', { path: mediaPath, urls });
  if (r.error) return toast(r.error);
  mediaDir = r.dir || '';
  toast(L([`已下载 ${r.downloaded} 个`, `Downloaded ${r.downloaded}`]) + (r.failed?.length ? L([`，${r.failed.length} 个失败`, `, ${r.failed.length} failed`]) : ''), mediaDir && { label: L(['打开', 'Open']), run: mdOpen });
}
const mdOpen = () => postT('/api/open', { path: mediaDir });

// 映射记账：命中过但连续 3 次一条都提不出来的卡标 stale
// 卡的路径片段可带 * 通配（同 store.rs path_has）
const pathHas = (path, pat) => { let at = 0; for (const s of pat.split('*')) { const i = path.indexOf(s, at); if (i < 0) return false; at = i + s.length; } return true; };
const staleFor = e => (state.mappings || []).some(m => m.status === 'stale' && m.pattern && pathHas(e.path, m.pattern)
  && (!m.host || e.host.includes(m.host)));
async function exportCard(path) {
  const r = await post('/api/mapping/export', { path });
  if (r.error) return toast(r.error);
  toast(`已导出映射卡（${r.expected} 条期望产出，${r.placeholders} 处脱敏）→ ${r.card}`);
}

async function exportJson(path,host) {
  const r = await post('/api/export', { path,host,kind:'json' });
  r.file ? toast(L([`已导出 ${r.rows} 条`, `Exported ${r.rows}`]), { label: L(['打开', 'Open']), run: openExports }) : toast(L(['导出失败：', 'Export failed: ']) + (r.error || ''));
}
async function exportCsv() {
  const r = await post('/api/export', { kind:'csv' });
  r.file ? toast(L([`已导出 ${r.rows} 个商品`, `Exported ${r.rows} products`]), { label: L(['打开', 'Open']), run: openExports }) : toast(L(['导出失败：', 'Export failed: ']) + (r.error || ''));
}
async function dlCovers() {
  // 下「本页」的商品：分页之后「全量下载」语义模糊，本页 25 张更可控，
  // 也能和 toast 里的数字对上。不在商品页时退回原来的 limit 行为。
  const ids = kind === 'product' ? products.map(p => p.id).filter(Boolean) : [];
  toast(ids.length ? `正在下载本页 ${ids.length} 个商品的主图…` : '正在下载主图…');
  const r = await post('/api/covers', ids.length ? { ids } : { limit:200 });
  if (r.error) return toast('✗ ' + r.error);
  toast(L([`主图已下载 ${r.downloaded} 张${r.failed.length ? `，${r.failed.length} 张失败` : ''} → ${r.dir}`, `Downloaded ${r.downloaded} main images${r.failed.length ? `, ${r.failed.length} failed` : ''} → ${r.dir}`]));
}
const openExports = () => postT('/api/open', {});

// 原始记录是「原料」，解析数据是「成品」，两边独立清
function purge(){return epClear();}
async function clearParsed() {
  const src = $('src').value;
  const back = state.stats.raw > 0
    ? W('原始记录保留，可重新解析恢复','The raw records stay, so parsing again brings them back')
    : W('原始记录已清理，清空后无法恢复','The raw records are gone. This cannot be undone');
  const name = ($('src').selectedOptions[0]?.textContent || src).replace(/（[\d,]+）$/, '');   // 下拉里的名字去掉条数
  const r = await ask({ title: src ? W(`清空「${name}」？`,`Clear “${name}”?`) : W('清空全部商品？','Clear all products?'), input:false, ok:W('清空','Clear'), danger: true, msg: back });
  if (r === null) return;
  const res = await post('/api/parsed?source=' + encodeURIComponent(src), {}, 'DELETE');
  if (res.error) return toast('✗ ' + res.error);
  toast(W(`已清空 ${res.deleted} 条`,`${res.deleted} cleared`)); poll();
}


