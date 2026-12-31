// 项目会话、小组、Bot 共用的输入框：上面写字，下面一行「+」、技能、模型、发送。空着时发送是灰的，在做时换成停止，一写字又变回发送（样式里切换）
function chatIn(c) {
  const k = c.k;
  return (k === 'as' && ses.crew ? crewPick() : '') + chatReceipts(k)
    + `<div class="bc-in${c.busy ? ' busy' : ''}${c.slim ? ' slim' : ''}" ondragover="event.preventDefault();this.classList.add('drop')" ondragleave="this.classList.remove('drop')" ondrop="event.preventDefault();this.classList.remove('drop');chatDrop('${k}',event)"><i class="bc-grip" onpointerdown="inGrip(event)" ondblclick="inGrip()"></i><button type="button" class="bc-down" id="${k}Down" hidden onclick="feedDown(this)">${ndsIcon('down')}</button><div class="sk-slash" id="${k}Slash" hidden></div>${dsMentions(k)}`
    + `<div class="bc-att" id="${k}Att">${c.att}</div>`
    + `<textarea id="${c.tx}" rows="1" placeholder="${c.ph}" onkeydown="chatKey('${k}',event)" oninput="chatInput('${k}',this)" onpaste="chatPaste('${k}',event)">${esc(c.draft || '')}</textarea>`
    + `<div class="bc-tools">${chatAdd(c)}${ndsChatSkill(k)}${c.tools}<span class="grow"></span>`
    + (c.busy ? `<button type="button" class="nds-stop" onclick="${c.stop}" title="${L(['停止', 'Stop'])}" aria-label="${L(['停止', 'Stop'])}"><i></i></button>` : '')
    + `<button type="button" class="pri${c.note ? ' crew-note' : ''}" onclick="${c.send}" title="${c.note || L(['发送', 'Send'])}" aria-label="${c.note || L(['发送', 'Send'])}">${ndsIcon(c.note ? 'edit' : 'up')}</button></div><input type="file" id="${c.file}" accept="${CHAT_ACCEPT}" multiple hidden onchange="CHAT.${k}.add([...this.files]);this.value=''"></div>`;
}
// 输入框左下的「+」：附件、引用资料、技能、工作流程；还没开始聊时带几句常用提问
function chatAdd(c) {
  const k = c.k, own = !(k === 'as' && ses.crew), full = own && resumeAllowed() && teamPageScope;   // 小组里只有附件：引用、技能都是给一个会话用的
  const it = (run, icon, t, off) => `<button type="button" class="ghost" onclick="${run}"${off ? ' disabled' : ''}>${ndsIcon(icon)}<span>${t}</span></button>`;
  return `<details class="more bc-add"><summary title="${W('添加', 'Add')}" aria-label="${W('添加', 'Add')}">${ndsIcon('add')}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">`
    + it(`$('${c.file}').click()`, 'clip', W('附件', 'Attachment'), c.clipOff) + (k === 'as' && own ? it(`asScopeEdit(this.closest('details'))`, 'book', W('引用资料', 'Sources')) : '')
    + (full ? it(`abilityOpen('${k}')`, 'boxes', W('技能', 'Skills')) + it(`wfOpen('${k}')`, 'fork', W('工作流程', 'Workflows')) : '')
    + (k === 'bc' && dsContext(k) ? it(`dsAtShow('bc',true)`, 'users', W('邀请协作成员', 'Invite collaborators')) : '')
    + (full && c.fresh ? `<div class="gh">${W('常用提问', 'Prompts')}</div>` + ndsChatPresets(k).map(t => it(`ndsInsertPrompt('${k}',${jsq(t)})`, 'chat', esc(t))).join('') : '') + '</div></details>';
}
function chatKey(k, e) { if (e.isComposing || e.keyCode === 229) return; if (dsAtKey(k,e)||skSlashKey(e,k)||k==='as'&&ses.crew&&crewAtKey(e)) return; if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); CHAT[k].send(); } }
// 没发出去的字留着（切走、重开都在），发了就清
function chatInput(k, el) {
  const key = CHAT[k].dk();
  if (smp) smp.drafts.set(key, el.value);
  else try { el.value ? localStorage[key] = el.value : localStorage.removeItem(key); } catch {}
  CHAT[k].input?.(el);
  skSlash(k);
  if (!ds && !smp) dsAtShow(k);
}
// 自己发出去的那条整条复制（字 + 图）：系统剪贴板里放字和第一张图（贴到别的应用用），应用内再记一份全部的图；
// 贴进任一对话输入框时认出是这一份（text/html 里的记号），就把字和全部图一起放进去
let chatClip = null;
async function chatCopyMsg(el, btn) {
  try {
    const c = el.cloneNode(true); c.querySelectorAll('.bc-imgs,.bc-cp').forEach(x => x.remove());
    const text = c.textContent.trim(), id = 'ntclip-' + Date.now();
    const files = await Promise.all([...el.querySelectorAll('.bc-imgs img')].map(async (im, i) => { const b = await (await fetch(im.src)).blob(); return new File([b], `image-${i + 1}.${(b.type.split('/')[1] || 'png').replace('jpeg', 'jpg')}`, { type: b.type || 'image/png' }); }));
    const item = { 'text/plain': new Blob([text], { type: 'text/plain' }), 'text/html': new Blob([`<span data-clip="${id}">${esc(text)}</span>`], { type: 'text/html' }) };
    if (files[0]) { const bmp = await createImageBitmap(files[0]), cv = new OffscreenCanvas(bmp.width, bmp.height); cv.getContext('2d').drawImage(bmp, 0, 0); item['image/png'] = await cv.convertToBlob({ type: 'image/png' }); }
    await navigator.clipboard.write([new ClipboardItem(item)]);
    chatClip = { id, text, files };
    okMark(btn, L(['已复制', 'Copied']));
  } catch (err) { toast(err.message); }
}
function chatPaste(k, e) {
  if (chatClip && (e.clipboardData?.getData('text/html') || '').includes(chatClip.id)) {
    e.preventDefault();
    const ta = e.target; ta.setRangeText(chatClip.text, ta.selectionStart, ta.selectionEnd, 'end'); ta.dispatchEvent(new Event('input', { bubbles: true }));
    if (chatClip.files.length) CHAT[k].add(chatClip.files);
    return;
  }
  const fs = [...e.clipboardData?.files || []].filter(f => f.type.startsWith('image/')); if (fs.length) { e.preventDefault(); CHAT[k].add(fs); }
}
function chatDrop(k, e) { const fs = [...e.dataTransfer?.files || []]; skDrop(e.dataTransfer).then(n => n || CHAT[k].add(fs)); }
// 对话里的代码块和整条回复：鼠标移上去才出一个复制按钮（移上去时才建，不进每条消息的源码）
document.addEventListener('mouseover', e => {
  const t = e.target.closest?.('.bc-feed pre,.bc-feed .bc-a:not(.bt-card),.bc-feed .bc-u');
  if (!t || t.querySelector(':scope>.bc-cp')) return;
  const b = document.createElement('button');
  b.type = 'button'; b.className = 'bc-cp'; b.title = L(['复制', 'Copy']); b.setAttribute('aria-label', b.title);
  b.innerHTML = '<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 3.5v-1h-8v8h1"/></svg>';
  b.onclick = async ev => { ev.stopPropagation(); if (t.classList.contains('bc-u')) return chatCopyMsg(t, b); try { await navigator.clipboard.writeText(((t.tagName === 'PRE' && t.querySelector('code')) || t).innerText.trim()); okMark(b, L(['已复制', 'Copied'])); } catch (err) { toast(err.message); } };
  t.append(b);
});
// 放不下被截断的文字：悬停给全文。只在真的截断、自己又没写提示时补上，放得下了就撤掉
document.addEventListener('mouseover', e => {
  for (let x = e.target, i = 0; i < 4 && x instanceof HTMLElement && x !== document.body; x = x.parentElement, i++) {
    if (x.title && !x._cut) return;
    const s = getComputedStyle(x), row = s.textOverflow === 'ellipsis' && s.overflowX !== 'visible', rows = s.webkitLineClamp !== 'none';
    if (!row && !rows) continue;
    x._cut = row && x.scrollWidth > x.clientWidth + 1 || rows && x.scrollHeight > x.clientHeight + 1;
    if (x._cut) x.title = x.innerText.trim().slice(0, 800); else x.removeAttribute('title');
    return;
  }
}, { passive: true });
// 对话区重画（Bot 与项目会话共用，两页的滚动只有这一处）：人在底部就跟到底；往上翻着看时，眼前那一条停在原处不动
// （按那一条本身定位，不按滚动距离：记录只留最近若干条，来一条新的顶上就掉一条，按距离会被一点点往下带）。key 换了（换会话）或 pane._end（自己刚发了一句）就到底
function feedPut(pane, html, inId, key) {
  const old = pane.querySelector('.bc-feed'), same = !!old && pane._k === key, away = same && !pane._end && old._end === false, top = away ? old.scrollTop : 0;   // _end 只在滚动时记：图片晚加载把内容撑高、页面藏着时画的，都不算人往上翻了
  let anc = null, off = 0;
  if (away) { const ft = old.getBoundingClientRect().top; anc = [...old.children].find(k => !k.classList.contains('bc-earlier') && k.getBoundingClientRect().bottom > ft); if (anc) off = anc.getBoundingClientRect().top - ft; }
  pane._k = key; pane._end = 0;
  const nf = putKeep(pane, html, inId, same ? '.bc-feed' : '');
  const f = pane.querySelector('.bc-feed');
  if (!f) return;
  if (nf) { if (feedPatch(f, nf) && away) pane._new = 1; }
  else if (f !== old) { for (const x of f.children) x._src = feedSrc(x); if (away) { f.scrollTop = top; f._end = false; pane._new = 1; } }
  if (!away) f.scrollTop = f.scrollHeight;
  else if ((anc = anc?.isConnected ? anc : anc?._to)?.isConnected) f.scrollTop += anc.getBoundingClientRect().top - f.getBoundingClientRect().top - off;
  feedFit(f, 1);
}
// 对话区只换变了的那几条：没变的原样留着（展开的步骤、选中的文字、滚动位置都不丢，也不用每次把几千个元素重排一遍）。
// 按每条画出来时的源码（_src）比，不按现在的样子比：人点开过的 <details> 不算变了，图和视频读到尺寸后多出来的比例也不算。
// 哪里对不上就只换那几条，后面接着对：顶上掉几条、第一条的步骤数变了、中间变了一条、底下来新的，都不牵连别的——全换掉的话高度要重新估，往上翻着看的人会被带走
const feedSrc = x => x.outerHTML.replace(/ style="--ar:[\d.]+"/g, '');
function feedPatch(f, nf) {
  const o = [...f.children], n = [...nf.children], src = x => offStuck(x) ? '' : x._src ??= feedSrc(x), at = new Map();
  for (const x of n) x._src = feedSrc(x);
  o.forEach((x, i) => { const s = src(x); at.has(s) ? at.get(s).push(i) : at.set(s, [i]); });
  let i = 0, j = 0, same = 0, gone = [], tail = [];   // i / j：旧的、新的各对到第几条；gone / tail：最后一条对得上的后面，旧的和新的各剩哪些
  while (i < o.length || j < n.length) {
    if (i < o.length && j < n.length && src(o[i]) === n[j]._src) { i++; j++; same++; gone = tail = []; continue; }
    let a = o.length - i, b = n.length - j, best = Infinity;   // 往后找最近的一处重新对得上的：旧的跳过 a 条，新的多出 b 条
    for (let d = 0; j + d < n.length && d < best; d++) { const t = at.get(n[j + d]._src)?.find(y => y >= i) - i; if (t + d < best) { best = t + d; a = t; b = d; } }
    gone = o.slice(i, i + a); tail = n.slice(j, j + b);
    if (a === b) gone.forEach((x, k) => x._to = tail[k]);   // 一换一：正看着的那一条换了，按换上来的那条对位置
    if (o[i + a]) o[i + a].before(...tail); else f.append(...tail);
    for (const x of gone) x.remove();
    i += a; j += b;
  }
  // 新来的那几条淡入；只是内容变了的（步骤数、「正在囤…」，旧的里有同类的）不动，不然每轮刷新都闪一下
  if (same && tail.length && !calm.matches) {
    // 旧的里原样还在的（「正在囤…」被挤到后面）不算；剩下的按顺序一换一是更新，多出来的才是新来的
    const left = gone.map(src), fresh = tail.filter(x => { const k = left.indexOf(x._src); return k < 0 || !left.splice(k, 1); });
    for (const x of fresh.slice(left.length)) x.animate([{ opacity: 0, transform: 'translateY(4px)' }, { opacity: 1, transform: 'none' }], { duration: motion('--t-fast'), easing: motion('--ease') });
  }
  return tail.length > 0;   // 底下来了新的才算「有新消息」
}
// 人动手滚对话区（滚轮、触摸、按住滚动条、翻页键、查找）之后这一小段里滚开的，才算「往上翻」；切回页面、屏幕外的消息排出真实高度带来的位移不算
let feedHand = 0;
for (const k of ['wheel', 'touchmove', 'pointerdown', 'keydown']) addEventListener(k, e => {
  const find = k === 'keydown' && e.ctrlKey && e.key === 'f';
  if (find || (k === 'keydown' ? e.key === 'Tab' || !e.target.matches?.('input,textarea') : e.target.closest?.('.bc-feed'))) feedHand = Math.max(feedHand, performance.now() + (find ? 60000 : k === 'pointerdown' ? 8000 : 1500));
}, { capture: true, passive: true });
// 往上翻着看时，输入区上方浮一个「回到底部」；期间来了新内容就写「有新消息」
function feedFit(f, drawn) {
  const pane = f.closest('#asMain,#botPane'), b = pane?.querySelector('.bc-down');
  if (!b) return;
  const gap = f.scrollHeight - f.scrollTop - f.clientHeight;
  if (!drawn && f._end !== false && gap > 2 && !gp && performance.now() > feedHand) { f.scrollTop = f.scrollHeight; return; }   // 不是人滚开的：留在底部
  if (!drawn) f._end = gap < 80;
  if (gap < 80) pane._new = 0;
  b.hidden = gap < 240;
  ndsLabel(b, pane._new ? L(['有新消息', 'New messages']) : L(['回到底部', 'Jump to bottom'])); b.classList.toggle('on', !!pane._new);
}
// 看到哪了：记眼前那一条和它离顶多远（没往上翻 = null，回来就停在底部）。不记滚动距离：屏幕外的高度是估的、顶上也会掉旧的，距离对不上
const feedTag = x => x.textContent.slice(0, 60);
function feedAt(f, any) {
  if (!f || !any && f._end !== false) return null;
  const ft = f.getBoundingClientRect().top, kids = [...f.children], i = kids.findIndex(k => !k.matches('.bc-earlier') && k.getBoundingClientRect().bottom > ft);
  return i < 0 ? null : { i, t: feedTag(kids[i]), off: kids[i].getBoundingClientRect().top - ft };
}
function feedTo(f, at) {
  if (!f || at?.i == null) return;
  const kids = [...f.children], same = kids.filter(k => feedTag(k) === at.t).sort((a, b) => Math.abs(kids.indexOf(a) - at.i) - Math.abs(kids.indexOf(b) - at.i))[0] || kids[at.i];
  if (!same) return;
  // 藏起来过的页面，屏幕外那些条的高度浏览器不记得了，边滚边补会把人推走几千像素：先整段排一遍再对齐，两帧后高度都记住了再收回去
  f.classList.add('all');
  f.scrollTop += same.getBoundingClientRect().top - f.getBoundingClientRect().top - at.off;
  f._end = false; feedFit(f, 1);
  requestAnimationFrame(() => requestAnimationFrame(() => f.classList.remove('all')));
}
function feedDown(btn) { const f = btn.closest('#asMain,#botPane').querySelector('.bc-feed'); f.scrollTop = f.scrollHeight; feedFit(f); }
