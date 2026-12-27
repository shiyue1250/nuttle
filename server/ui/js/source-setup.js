// 飞书群聊：用户自建应用的凭据 + 关注的群
let fs = null;
async function fsOpen() {
  fs = await req('/api/feishu').catch(e => (toast(e.message), null));
  if (!fs) return;
  $('fsId').value = fs.app_id; $('fsSecret').value = '';
  $('fsSecret').placeholder = fs.has_secret ? L(['已保存，留空则不修改', 'Saved — leave blank to keep']) : '';
  fsRenderChats(fs.chats, new Set(fs.chats.map(c => c.chat_id)));
  const ls = fs.last_sync;
  $('fsNote').textContent = !ls ? '' : ls.error ? L([`上次同步失败：${ls.error}`, `Last sync failed: ${oneLang(ls.error)}`]) : L([`上次同步：${fmtAgo(ls.at)}，${ls.messages} 条新消息`, `Last sync: ${fmtAgo(ls.at)}, ${ls.messages} new messages`]);
  dlgFs.showModal();
}
function fsRenderChats(list, sel) {
  put($('fsChats'), list.length ? list.map(c => `<label><input type="checkbox" value="${esc(c.chat_id)}" data-name="${esc(c.name || '')}"${sel.has(c.chat_id) ? ' checked' : ''}> <span translate="no">${esc(c.name || c.chat_id)}</span></label>`).join('')
    : `<span class="sub">${L(['暂无群', 'No groups yet'])}</span>`);
}
async function fsSaveBody() {
  const b = { app_id: $('fsId').value.trim(), chats: [...$('fsChats').querySelectorAll('input:checked')].map(i => ({ chat_id: i.value, name: i.dataset.name })) };
  if ($('fsSecret').value.trim()) b.secret = $('fsSecret').value.trim();
  const r = await post('/api/feishu', b);
  if (!r.error) drDirtySet.delete('dlgFs');   // 存上了就不算有改动（保存后关抽屉还问「放弃修改」）
  return r;
}
async function fsList(btn) {
  btn.disabled = true;
  const s = await fsSaveBody();
  const r = s.error ? s : await req('/api/feishu/chats').catch(e => ({ error: e.message }));
  btn.disabled = false;
  if (r.error) return toast(r.error);
  fsRenderChats(r.chats, new Set((s.chats || []).map(c => c.chat_id)));
}
async function fsSave() {
  const r = await fsSaveBody();
  toast(r.error || L(['已保存', 'Saved']));
  if (!r.error) drClose('dlgFs');
}
async function fsSync(btn) {
  btn.disabled = true;
  const s = await fsSaveBody();
  const r = s.error ? s : await post('/api/feishu/sync', {});
  btn.disabled = false;
  toast(r.error || L([`已同步 ${r.chats} 个群，${r.messages} 条新消息`, `Synced ${r.chats} groups, ${r.messages} new messages`]));
  loadPlatforms().then(renderMarket);
}
// ── 邮箱：一个平台多个账户。抽屉先列账户，点一个编辑、或添加；平台页的开关是总开关，没有账户时直接打开抽屉 ──
let ml = null, mlCur = '';
// ── 本机文件夹：列表 + 系统选文件夹框；没选文件夹时打开开关 = 先打开抽屉
let fi = null;
// ── 伙伴网页：一个伙伴一条允许评论、不过期的分享；评论 = 需求，进首页「待处理」 ──
async function ptLoad() {
  let why = '';
  const r = await req('/api/partners').catch(e => { why = e.message; });
  const l = r?.items || [];
  put($('ptSum'), !r ? `<span class="sub">${errTiny(why, 'ptLoad()')}</span>` : l.length ? esc(l.map(x => x.name).join(W('、', ', '))) : `<span class="sub">${L(['未添加', 'None'])}</span>`);
  put($('ptList'), !r ? errBar(L(['无法读取伙伴', 'Couldn’t load partners']), why, 'ptLoad()') : l.map(x => `<div class="ml-row"><div class="ml-main"><b translate="no">${esc(x.name)}</b><span class="sub">${L([`已发 ${x.sent} 篇评估`, `${x.sent} assessments sent`])}</span>${x.error ? `<span class="sub danger-t">${esc(oneLang(x.error))}</span>` : ''}</div>
    ${x.url ? `<button class="mini" onclick="navigator.clipboard.writeText(${jsq(x.url)}).then(()=>toast(L(['链接已复制，可发送给伙伴','Link copied'])))">${L(['复制链接', 'Copy link'])}</button>` : ''}
    <details class="more"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false"><button class="ghost danger-t" onclick="ptRemove(${jsq(x.id)}, this)">${L(['收回网页', 'Revoke page'])}</button></div></details></div>`).join('')
    || dsNone('users', L(['尚未添加伙伴', 'No partners yet'])));
  $('ptPullW').hidden = !l.length;
}
async function ptOpen() { await ptLoad(); drOpen('drPartner'); $('ptName').focus(); }
async function ptAdd(btn) {
  const name = $('ptName').value.trim();
  if (!name) return $('ptName').focus();
  btn.disabled = true;
  const r = await postJ('/api/partners', { name }).catch(e => { toast(e.message); return null; });
  btn.disabled = false;
  if (!r) return;
  $('ptName').value = '';
  drDirtySet.delete('drPartner');
  await navigator.clipboard.writeText(r.url).catch(() => {});
  toast(L(['已添加，链接已复制', 'Added; link copied']));
  ptLoad();
}
async function ptRemove(id, el) {
  if (await askPop(el, { title: L(['收回伙伴网页？', 'Take back the partner page?']), msg: L(['链接立即失效，网页上的需求一并删除', 'The link stops working and its requests are deleted']), input: false, danger: true, ok: L(['收回', 'Revoke']) }) === null) return;
  await postJ('/api/partners/remove', { id }).catch(e => toast(e.message));
  ptLoad();
}
