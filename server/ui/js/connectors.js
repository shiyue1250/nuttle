// ── 声明式 HTTP 连接器（20e）：要填什么由平台包的 connector.inputs 决定，界面照着画 ──
let hc = null;
async function hcLoad(pack) {
  const r = await req('/api/connectors').catch(e => (toast(e.message), null));
  hc = r?.items.find(x => x.pack === pack) || null;
  return hc;
}
async function hcToggle(pid, mid, pack, on) {
  if (!on) return pfPart(pid, mid, false);
  const c = await hcLoad(pack);
  // 输入都填过（要密钥的也有了）才直接开，否则先打开设置
  const ready = c && c.inputs.every(i => Array.isArray(i.value) ? i.value.length : i.value) && (!c.needs_secret || c.has_secret);
  if (ready) return pfPart(pid, mid, true);
  hcOpen(pack);
}
async function hcOpen(pack) {
  if (!await hcLoad(pack)) return toast(L(['该平台包无连接器', 'This pack has no connector']));
  $('hcTitle').textContent = hc.label || pack;
  $('hcHelp').dataset.tip = hc.help || ''; $('hcHelp').hidden = !hc.help;
  const ls = hc.last;
  put($('hcBody'), `    ${hc.inputs.map(i => `<label class="fld"><span>${esc(i.label)}${i.list ? L(['（多个用逗号隔开）', ' (comma-separated)']) : ''}</span>
      <input data-in="${esc(i.id)}" value="${esc(Array.isArray(i.value) ? i.value.join(', ') : i.value || '')}" placeholder="${esc(i.placeholder || '')}"></label>`).join('')}
    ${hc.needs_secret ? `<label class="fld"><span>${esc(hc.secret_label || L(['密钥', 'Key']))}</span>
      <input id="hcSecret" type="password" autocomplete="off" placeholder="${hc.has_secret ? L(['已保存，留空不改', 'Saved; leave blank to keep']) : L(['仅存于本机，仅发给该平台官方地址', 'Kept on this computer; sent only to the platform'])}"></label>` : ''}
    <p class="sub" style="margin:0">${!ls ? L(['尚未获取', 'Not fetched']) : L([`上次 ${fmtAgo(ls.at)}：${ls.pages} 页`, `Last ${fmtAgo(ls.at)}: ${ls.pages} pages`]) + (ls.error ? ` · ${esc(oneLang(ls.error))}` : '')}</p>`);
  drOpen('dlgConn');
}
async function hcSave(btn) {
  const inputs = {};
  document.querySelectorAll('#hcBody [data-in]').forEach(e => inputs[e.dataset.in] = e.value);
  btn.disabled = true;
  try {
    await postJ('/api/connectors', { pack: hc.pack, inputs, secret: $('hcSecret')?.value || '' });
    const pf = PLATS?.platforms.find(p => (p.parts || []).some(m => m.local === 'http' && (m.packs || [])[0] === hc.pack));
    const m = pf?.parts.find(m => m.local === 'http' && (m.packs || [])[0] === hc.pack);
    if (pf && m && !m.enabled) await pfPart(pf.id, m.id, true);
  } catch (e) { btn.disabled = false; return toast(e.message); }
  btn.disabled = false; toast(L(['已保存，正在获取…', 'Saved; fetching…']));
  hcRun(null);
}
async function hcRun(btn) {
  if (btn) btn.disabled = true;
  let r;
  try { r = await postJ('/api/connectors/run', { pack: hc.pack }); } catch (e) { if (btn) btn.disabled = false; return toast(e.message); }
  if (btn) btn.disabled = false;
  toast(r.error ? '✗ ' + r.error : L([`已获取 ${r.pages} 页`, `${r.pages} pages fetched`]));
  hcOpen(hc.pack); loadPlatforms().then(renderMarket);
}
async function fiToggle(pid, mid, on) {
  if (!on) return pfPart(pid, mid, false);
  fi = await req('/api/files').catch(e => (toast(e.message), null));
  if (fi?.folders.length) return pfPart(pid, mid, true);
  fiOpen();
}
async function fiOpen() {
  if(!smp&&resumeAllowed()){
    if(view!=='sc')tab('sc');
    if(view==='sc')scGo('scCap',false,'folders',true);
    return;
  }
  fi = await req('/api/files').catch(e => (toast(e.message), null));
  if (!fi) return;
  fiRender();
  dlgFiles.showModal();
}
function fiRender() {
  $('fiScanBtn').disabled = !fi.folders.length && !(fi.webdav || []).length;   // 没有文件夹时扫不了，不给点
  put($('fiList'), fi.folders.map(f => `<div class="ml-row"><div class="ml-main"><b translate="no" title="${esc(f)}">${esc(f.split(/[\\/]/).pop() || f)}</b><span class="sub" translate="no">${esc(f)}</span></div>
      <button class="mini" onclick="fiRemove(${jsq(f)})">${L(['移除', 'Remove'])}</button></div>`).join('') + (fi.webdav || []).map(w => `<div class="ml-row"><div class="ml-main"><b translate="no">WebDAV · ${esc(w.url.replace(/^https?:\/\//, ''))}</b><span class="sub" translate="no">${esc(w.user || '')}</span></div>
      <button class="mini" onclick="fiDavRemove(${jsq(w.url)})">${L(['移除', 'Remove'])}</button></div>`).join('') || `<span class="sub">${L(['暂无文件夹', 'No folders yet'])}</span>`);
  const ls = fi.last_scan;
  $('fiNote').textContent = L([`共 ${fi.count} 个文件`, `${fi.count} files`]) + (!ls ? '' : ls.error ? ` · ${oneLang(ls.error)}`
    : L([` · 上次扫描 ${fmtAgo(ls.at)}，看了 ${ls.files} 个、新收或更新 ${ls.new} 个`, ` · last scan ${fmtAgo(ls.at)}: ${ls.files} seen, ${ls.new} new or changed`]));
}
// WebDAV：群晖、威联通、坚果云等经 WebDAV 共享的文件夹，地址 → 账号 → 密码三步问，加之前先连一次
// 添加 WebDAV：抽屉里就地展开表单（不连弹三个输入框）
function fiDav(show) {
  $('fiDavForm').hidden = !show; $('fiFt').hidden = !!show;
  if (show) $('fiDavUrl').focus();
  else ['fiDavUrl', 'fiDavUser', 'fiDavPw'].forEach(k => $(k).value = '');
}
async function fiDavGo(btn) {
  const url = $('fiDavUrl').value.trim();
  if (!url) return $('fiDavUrl').focus();
  btn.disabled = true;
  try { fi = await postJ('/api/files/webdav', { url, user: $('fiDavUser').value.trim(), password: $('fiDavPw').value }); }
  catch (e) { btn.disabled = false; return toast('✗ ' + e.message); }
  btn.disabled = false; fiDav(false); fiRender(); loadPlatforms().then(renderMarket); fiScan(null);
}
async function fiDavRemove(url) {
  try { fi = await postJ('/api/files/webdav/remove', { url }); } catch (e) { return toast(e.message); }
  fiRender(); loadPlatforms().then(renderMarket);
}
async function fiSave(folders) {
  const r = await post('/api/files', { folders });
  if (r.error) return toast('✗ ' + r.error);
  fi = r; fiRender(); loadPlatforms().then(renderMarket);
  return true;
}
async function fiAdd(btn) {
  btn.disabled = true;
  const r = await post('/api/files/pick', {});
  btn.disabled = false;
  let path = r.path;
  // 选择框打不开（没有这个系统的选择框）就让人直接填路径
  if (r.error) path = (await askPop(btn, { title: L(['文件夹路径', 'Folder path']), msg: r.error, placeholder: /Mac/.test(navigator.platform) ? '/Users/me/Documents' : 'D:\\Documents', ok: L(['添加', 'Add']) }))?.trim();
  if (!path) return;
  if (await fiSave([...fi.folders, path])) { fiScan(null); pfEnsureOn('files'); }
}
const fiRemove = f => fiSave(fi.folders.filter(x => x !== f));
async function fiScan(btn) {
  if (btn) btn.disabled = true;
  $('fiNote').textContent = L(['正在扫描…', 'Scanning…']);
  const r = await post('/api/files/scan', {});
  if (btn) btn.disabled = false;
  if (r.error && !r.at) return toast('✗ ' + r.error);
  fi = await req('/api/files').catch(() => fi);
  fiRender();
}
async function mlToggle(pid, mid, on) {
  if (!on) return pfPart(pid, mid, false);
  const c = await req('/api/mail').catch(e => (toast(e.message), null));
  if (c?.accounts.length) return pfPart(pid, mid, true);
  mlOpen();
}
async function mlOpen() {
  ml = await req('/api/mail').catch(e => (toast(e.message), null));
  if (!ml) return;
  if (!ml.installed) return toast(L(['先在「设置 → 采集」中开启邮箱', 'Turn Mail on under Settings → Capture first']));
  ml.accounts.length ? mlBack() : mlEdit('');
  drOpen('dlgMail');
}
const mlFind = u => ml.accounts.find(a => a.user === u);
const mlProvOf = id => ml.providers.find(p => p.id === id);
function mlNoteText(ls) {
  // warn：部分没成（某个文件夹出错、几封解析不了），新邮件照样收了
  return !ls ? L(['尚未同步', 'Not synced yet']) : ls.error ? L([`上次同步失败：${ls.error}`, `Last sync failed: ${oneLang(ls.error)}`])
    : L([`上次同步：${fmtAgo(ls.at)}，${ls.messages} 封新邮件`, `Last sync: ${fmtAgo(ls.at)}, ${ls.messages} new emails`]) + (ls.warn ? L([`；${ls.warn}`, `; ${ls.warn}`]) : '');
}
// 各类信多少封：通知、订阅、广告不交给 AI 加工
const ML_CATS = [['personal', '往来', 'Personal'], ['notification', '通知', 'Notifications'], ['subscription', '订阅', 'Subscriptions'], ['ad', '广告', 'Ads']];
function mlCounts(c) {
  const parts = ML_CATS.filter(([k]) => c?.[k]).map(([k, zh, en]) => `${L([zh, en])} ${c[k]}`);
  return parts.length ? `<span class="sub" title="${L(['通知、订阅、广告不交给 AI（关注的发件人除外）', 'Notices, newsletters and ads skip the AI (except senders you follow)'])}">${esc(parts.join(' · '))}</span>` : '';
}
// 列表：地址 · 服务商 · 上次同步，右侧编辑与开关
function mlBack() {
  mlCur = '';
  $('mlTitle').textContent = L(['邮箱账户', 'Mail accounts']);
  $('mlForm').hidden = $('mlFtForm').hidden = $('mlBackB').hidden = $('mlOlder').hidden = true;
  $('mlList').hidden = $('mlFtList').hidden = false;
  $('mlHelp').hidden = true; $('mlNote').textContent = '';
  $('mlFtList').firstElementChild.hidden = !ml.accounts.length;
  put($('mlList'), ml.accounts.length ? ml.accounts.map(a => `<div class="ml-row">
      <div class="ml-main"><b translate="no">${esc(a.user)}</b><span class="sub">${esc([a.provider_name || a.host || '', a.last_sync?.error ? '' : mlNoteText(a.last_sync)].filter(Boolean).join(' · '))}</span>${a.last_sync?.error ? `<span class="sub danger-t" style="white-space:normal;overflow-wrap:anywhere">${esc(mlNoteText(a.last_sync))}</span>` : ''}${mlCounts(a.counts)}</div>
      <button class="mini" onclick="mlEdit(${jsq(a.user)})">编辑</button>
      <span class="track${a.enabled ? ' on' : ''}" role="switch" aria-checked="${a.enabled}" tabindex="0" title="${a.enabled ? '已开启，点击关闭' : '已关闭，点击开启'}"
        onclick="mlAcctOn(${jsq(a.user)},${!a.enabled})" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>
    </div>`).join('') : dsNone('inbox', L(['尚未添加邮箱', 'No mail accounts yet'])));
}
async function mlAcctOn(user, on) {
  const r = await post('/api/mail', { user, enabled: on });
  if (r.error) return toast(r.error);
  ml = r; mlBack(); loadPlatforms().then(renderMarket);
}
// 表单：user 为空 = 添加。地址添加后不能改（换地址就删掉重加），服务器、授权码、文件夹可改
function mlEdit(user) {
  mlCur = user; drDirtySet.delete('dlgMail');   // 每次进表单从干净开始，免得上一次保存前的改动让「←」误问
  const a = user ? mlFind(user) : null;
  $('mlTitle').textContent = user ? user : L(['添加邮箱账户', 'Add a mail account']);
  $('mlList').hidden = $('mlFtList').hidden = true;
  $('mlForm').hidden = $('mlFtForm').hidden = false; $('mlBackB').hidden = !ml.accounts.length;
  $('mlDel').hidden = $('mlSyncB').hidden = $('mlOlder').hidden = !user;
  $('mlUser').value = user; $('mlUser').disabled = !!user;
  put($('mlProv'), ml.providers.map(p => `<option value="${esc(p.id)}">${esc(p.name)}</option>`).join('') + `<option value="custom">${L(['其他', 'Other'])}</option>`);
  $('mlProv').value = a?.provider || ml.providers[0]?.id || 'custom';
  $('mlHost').value = a?.provider === 'custom' ? a.host || '' : ''; $('mlPort').value = a?.provider === 'custom' ? a.port || 993 : 993;
  $('mlSecret').value = '';
  $('mlSecret').placeholder = a?.has_secret ? L(['已保存，留空则不修改', 'Saved — leave blank to keep']) : '';
  const fl = a ? a.folders : [{ name: 'INBOX', label: 'INBOX' }];
  mlRenderFolders(fl, new Set(fl.map(f => f.name)));
  $('mlNote').textContent = a ? mlNoteText(a.last_sync) : '';
  mlProvShow();
}
// 输入地址时按后缀选服务商（qq.com → QQ 邮箱）；认不出就留着用户选的
function mlGuess() {
  const d = $('mlUser').value.trim().toLowerCase().split('@')[1] || '';
  const p = ml.providers.find(p => (p.domains || []).includes(d));
  if (p) { $('mlProv').value = p.id; mlProvShow(); }
}
function mlProvShow() {
  const p = mlProvOf($('mlProv').value);
  document.querySelectorAll('#mlForm .ml-srv').forEach(e => e.hidden = !!p);
  $('mlSecretK').textContent = p?.secret_label || L(['密码或授权码', 'Password or app code']);
  $('mlHelp').dataset.tip = p?.help || L(['IMAP 服务器与端口（加密连接，通常 993）', 'IMAP server and port (TLS, usually 993)']);
  $('mlHelp').hidden = false;
}
function mlRenderFolders(list, sel) {
  put($('mlFolders'), list.map(f => `<label><input type="checkbox" value="${esc(f.name)}"${sel.has(f.name) ? ' checked' : ''}> <span translate="no">${esc(f.label)}</span></label>`).join(''));
}
async function mlSaveBody() {
  const b = { user: $('mlUser').value.trim(), provider: $('mlProv').value, folders: [...$('mlFolders').querySelectorAll('input:checked')].map(i => i.value) };
  if (b.provider === 'custom') { b.host = $('mlHost').value.trim(); b.port = +$('mlPort').value || 993; }
  if ($('mlSecret').value.trim()) b.secret = $('mlSecret').value.trim();
  const r = await post('/api/mail', b);
  if (!r.error) { drDirtySet.delete('dlgMail'); ml = r; mlCur = b.user.toLowerCase(); $('mlUser').disabled = true; $('mlDel').hidden = $('mlSyncB').hidden = false; $('mlSecret').value = ''; $('mlSecret').placeholder = L(['已保存，留空则不修改', 'Saved — leave blank to keep']); }
  return r;
}
async function mlListFolders(btn) {
  btn.disabled = true;
  const s = await mlSaveBody();
  const r = s.error ? s : await post('/api/mail/folders', { user: mlCur });
  btn.disabled = false;
  if (r.error) return toast(r.error);
  const sel = new Set([...$('mlFolders').querySelectorAll('input:checked')].map(i => i.value));
  mlRenderFolders(r.folders, sel.size ? sel : new Set(['INBOX']));
}
async function mlSave() {
  const r = await mlSaveBody();
  toast(r.error || L(['已保存', 'Saved']));
  if (!r.error) { await pfEnsureOn('mail'); mlBack(); loadPlatforms().then(renderMarket); }
}
// 加完账户 / 文件夹就把模块开上（在平台详情点开关时没有账户先进抽屉，加完回来模块仍是关的）
async function pfEnsureOn(local) {
  const pf = PLATS?.platforms.find(p => (p.parts || []).some(m => m.local === local));
  const m = pf?.parts.find(m => m.local === local);
  if (pf && m && !m.enabled) await pfPart(pf.id, m.id, true);
}
async function mlRemove() {
  if (await askPop($('mlDel'), { title: L(['删除该账户？', 'Remove this account?']), msg: L(['已同步的邮件保留', 'Synced mail is kept']), input: false, danger: true, ok: L(['删除', 'Remove']) }) === null) return;
  const r = await post('/api/mail/remove', { user: mlCur });
  if (r.error) return toast(r.error);
  ml = r; mlBack(); loadPlatforms().then(renderMarket);
}
// one = 表单里的「立即同步」：先保存再只同步这个账户；列表里的同步所有开着的
async function mlSync(btn, one) {
  btn.disabled = true;
  const s = one ? await mlSaveBody() : {};
  const r = s.error ? s : await post('/api/mail/sync', one ? { user: mlCur } : {});
  btn.disabled = false;
  if (r.error) return toast(r.error);
  const res = Object.values(r);
  if (!res.length) return toast(L(['暂无开启的账户', 'No accounts on']));
  const bad = res.filter(x => x.error), n = res.reduce((t, x) => t + (x.messages || 0), 0);
  toast(bad.length ? bad[0].error : res.some(x => x.busy) ? L(['正在后台同步', 'Syncing in the background']) : L([`已同步，${n} 封新邮件`, `Synced, ${n} new emails`]) + (res.find(x => x.warn) ? L([`；${res.find(x => x.warn).warn}`, `; ${res.find(x => x.warn).warn}`]) : ''));
  ml = await req('/api/mail').catch(() => ml);
  one ? ($('mlNote').textContent = mlNoteText(mlFind(mlCur)?.last_sync)) : mlBack();
  loadPlatforms().then(renderMarket);
}
// 往前补拉：第一次只取 7 天；选多少天，取已收下最早那封之前的，一次每个文件夹最多 1000 封，要更早再点
async function mlBackfill(btn) {
  const d = await askPop(btn, { title: L(['拉取更早的邮件', 'Fetch older mail']), options: [['30', L(['近 30 天', 'Last 30 days'])], ['90', L(['近 90 天', 'Last 90 days'])], ['365', L(['近一年', 'Last year'])], ['3650', L(['全部', 'All'])]], value: '90', ok: L(['拉取', 'Fetch']) });
  if (d === null) return;
  btn.disabled = true;
  toast(L(['正在拉取，邮件多时要几分钟', 'Fetching; may take a few minutes']));
  const r = await post('/api/mail/sync', { user: mlCur, back_days: +d });
  btn.disabled = false;
  if (r.error) return toast(r.error);
  const x = r[mlCur] || {};
  toast(x.busy ? L(['正在同步，稍后再试', 'Syncing; try again shortly']) : x.error ? x.error : L([`已拉取 ${x.messages || 0} 封`, `Fetched ${x.messages || 0} emails`]) + (x.warn ? W('；', '; ') + x.warn : ''));
  ml = await req('/api/mail').catch(() => ml);
  $('mlNote').textContent = mlNoteText(mlFind(mlCur)?.last_sync);
}
