// ── 微信聊天记录：微信导出只有昵称、时间（到分钟）、正文，没有「哪条是我」，由用户点一次参与者指定 ──
let wcInfo = null;
async function wcLoad() { wcInfo = await req('/api/wechat-chat').catch(() => wcInfo); }
const wcMine = n => (wcInfo?.self || []).includes(n);
// [图片] [旺柴] 这类占位与表情名淡一点显示
const wcText = t => esc(t || '').replace(/\[[^\[\]\n]{1,10}\]/g, s => { const e = wxEmo(s); return e === s ? `<span class="wc-tag">${s}</span>` : e; });   // [旺柴] 画成表情，[图片] 这类才是标签
// rec：合并转发的聊天记录也用这套气泡——不分「我」、有头像就用头像、表情按微信本机的写法转、嵌套的聊天记录给现成的卡（html）；没有时间就不插时间行；
// 回复的消息气泡下面一行灰字引用「被引用人：那句」（同微信），被引用的那条在这份记录里时点了跳过去
function wcBubbles(items, focus, rec) {
  const ms = [...items].sort((a, b) => (+a.seq || 0) - (+b.seq || 0));
  let last = null;
  return ms.map(m => {
    // 隔 5 分钟以上插一行时间，同微信
    const gap = !last || m.create_time - last.create_time >= 300;
    const me = !rec && wcMine(m.nickname), cont = !gap && last?.nickname === m.nickname, ini = esc([...(m.nickname || '?')][0]);
    last = m;
    return `${gap && m.create_time ? `<div class="wc-t">${esc(thTime(m.create_time))}</div>` : ''}<div class="wc-m${me ? ' me' : ''}${cont ? ' cont' : ''}${m.id && m.id === focus ? ' focus' : ''}"${m.id ? ` id="cm-${esc(m.id)}"` : ''}>
      <span class="av" translate="no">${m.avatar ? `<img src="/api/img?u=${encodeURIComponent(m.avatar)}" alt="${ini}" loading="lazy" onerror="this.replaceWith(this.alt)">` : ini}</span>
      <div>${me || cont ? '' : `<div class="wc-n" translate="no">${esc(m.nickname)}</div>`}${m.html || `<div class="wc-b" translate="no">${rec ? wxEmo(esc(m.content || '')) : wcText(m.content)}</div>`}${m.quote
        ? `<div class="wc-q${m.quote.here ? ' go' : ''}" translate="no"${m.quote.here ? ` role="button" title="${L(['跳转到此条', 'Jump to it'])}" onclick="recJump(${jsq(m.quote.id)})"` : ''}>${esc(m.quote.from)}${m.quote.from ? W('：', ': ') : ''}${wxEmo(esc(m.quote.text))}</div>` : ''}${!rec && m.id && m.__kind ? refChip(th.platform, m.__kind, m.id, '', 1) : ''}</div></div>`;
  }).join('');
}
function wcLeft(r) {
  const it = r.item || {}, others = (wcInfo?.chats || []).filter(c => c.id !== r.id);
  const ps = Array.isArray(it.participants) ? it.participants : [];
  const files = (it.files || []).length;
  return `<div class="wc-ctl">
    <div><span class="k">${L(['我是', 'I am'])}</span>${ps.map(p => `<span class="chip${wcMine(p) ? ' w' : ''}" translate="no" onclick="wcSelf(${jsq(p)})">${esc(p)}</span>`).join('')}</div>
    <div><a href="#" class="olink" onclick="event.preventDefault();wcRename()">${L(['改名', 'Rename'])}</a>
      ${files > 1 ? ` · <span class="sub">${L([`由 ${files} 次转发合并`, `Combined from ${files} exports`])}</span>` : ''}
      ${(wcInfo?.manual || []).includes(r.id) ? ` · <a href="#" class="olink" onclick="event.preventDefault();wcSplit()">${L(['撤销手动合并', 'Undo manual merges'])}</a>` : ''}</div>
    ${others.length ? `<div><nt-select onchange="wcMerge(this.value);this.value=''">
      <option value="">${L(['合并到…', 'Merge into…'])}</option>${others.map(c => `<option value="${esc(c.id)}">${esc(c.title)} · ${esc(thTime(c.end_time))}</option>`).join('')}</nt-select></div>` : ''}
  </div>`;
}
const wcReopen = id => openThread({ platform: 'wechat-chat', kind: 'chat', id });
async function wcSelf(name) {
  const s = new Set(wcInfo?.self || []);
  s.has(name) ? s.delete(name) : s.add(name);
  try { await postJ('/api/wechat-chat/self', { names: [...s] }); } catch (e) { return toast(e.message); }
  await wcLoad(); renderThread();
}
async function wcRename() {
  const n = await askPop(document.activeElement, { title: L(['设置聊天名称', 'Name this chat']), msg: L(['留空则恢复默认名称', 'Leave empty for the default name']), value: th.item?.title || '', ok: L(['保存', 'Save']) });
  if (n === null) return;
  try { await postJ('/api/wechat-chat/name', { chat: th.id, name: n }); } catch (e) { return toast(e.message); }
  wcReopen(th.id);
}
async function wcMerge(into) {
  const c = (wcInfo?.chats || []).find(c => c.id === into), from = th.id;
  if (!c) return;
  // 可撤销的直接做、给撤销（原来先弹确认）；重复消息只留一份。
  // 撤销只退这一次、回到原来那段（M110 验证：原来调 split，把之前并进去的也拆开；又读点击时的 th.id，聊天没切过去时撤了个空）
  let r;
  try { r = await postJ('/api/wechat-chat/merge', { from, into }); } catch (e) { return toast(e.message); }
  wcReopen(into);
  toast(L([`已合并到「${c.title}」`, `Merged into “${c.title}”`]), { label: L(['撤销', 'Undo']), run: () => wcUnmerge(from, into, r.undo) });
}
async function wcUnmerge(from, into, undo) {
  try { await postJ('/api/wechat-chat/unmerge', { into, undo }); } catch (e) { return toast(e.message); }
  toast(L(['已撤销合并', 'Merge undone']));
  wcReopen(from);
}
async function wcSplit() {
  try { await postJ('/api/wechat-chat/split', { chat: th.id }); } catch (e) { return toast(e.message); }
  toast(L(['已撤销合并', 'Merge undone']));
  wcReopen(th.id);
}
