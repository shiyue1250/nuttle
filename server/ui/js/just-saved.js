// 刚记下：每次轮询顺带问上次之后第一次进库的内容（重看已记过的不算），像手机通知那样只给平台和标题（
// 这类解释多余），3 秒后淡出；显示时又进来的换成最新那条；收起后 10 秒内进来的先攒着，到点报最新那条
let capCur = null, capAcc = null, capLatest = null, capHideT = 0, capNext = 0, capOn = false;
const CAP_SHOW = 3000, CAP_GAP = 10000;
async function capPoll() {
  const r = await fetch('/api/new' + (capCur == null ? '' : '?after=' + capCur)).then(r => r.json()).catch(() => null);
  if (!r || r.error) return;
  const first = capCur == null;
  capCur = r.cursor;
  if (!first && r.latest && $('capPop').matches(':popover-open')) return capList();   // 清单开着就直接更新它，不再弹提示
  if (!first && r.latest) capAcc = r.latest;
  // 有弹窗 / 抽屉时先攒着：提示条在右下角，会盖住「保存」这类按钮，点下去变成打开那条内容
  if (capAcc && !document.querySelector('dialog[open]') && (capOn || Date.now() >= capNext)) capShow();
}
function capShow() {
  const a = appOf(capAcc.platform, capAcc.kind), el = $('capNote');   // 按应用：视频号、公众号、微信聊天各是各的
  put(el, `${appIco(a, 'ic')}
    <div class="b"><b class="h" translate="no">${esc(a.name)}</b>${capAcc.title ? `<div class="s" translate="no">${wxEmo(esc(capAcc.title))}</div>` : ''}</div>`);
  capLatest = capAcc; capAcc = null;
  if (!capOn) {
    capOn = true;
    try { el.showPopover(); } catch {}
    requestAnimationFrame(() => requestAnimationFrame(() => el.classList.add('show')));
  }
  capHold(false);
}
// 悬停不消失；移开后重新计时
function capHold(on) { clearTimeout(capHideT); if (!on && capOn) capHideT = setTimeout(capHide, CAP_SHOW); }
function capHide() {
  const el = $('capNote');
  el.classList.remove('show'); capOn = false; capNext = Date.now() + CAP_GAP;
  setTimeout(() => { if (!capOn) try { el.hidePopover(); } catch {} }, 350);
}
function capOpen() { const l = capLatest; clearTimeout(capHideT); capHide(); if (l) homeOpen('entity', l.platform, l.kind, l.id); }
// 最近记下：窗口右上角的入口，每一页都有，提示条消失以后从这里翻。和「刚记下」同一份、同一个顺序。
// 点标题打开原文，点编号复制；正开着会话或 Bot 时多一个「引用」，直接放进输入框
let capRows = null;
const capChat = () => { const k = view === 'as' ? 'as' : view === 'bot' ? 'bc' : '', i = k && dsInput(k); return i && !i.disabled && i.checkVisibility() ? k : ''; };
async function capList() {
  const r = await req('/api/products?source=*&page=1&size=12').catch(e => ({ error: e.message }));
  if (r.list) capRows = r.list;
  if ($('capPop').matches(':popover-open')) capRender(r.list ? '' : r.error);
}
function capRender(bad) {
  const el = $('capPop'), top = el.querySelector('.cap-l')?.scrollTop || 0, k = capChat();
  const row = x => {
    const a = appOf(x.__platform, x.__kind), t = String(x.title || x.content || '').trim();
    return `<div class="lk-ln">${appIco(a, 'sm')}<button type="button" class="lk-x" onclick="$('capPop').hidePopover();homeOpen('entity',${jsq(x.__platform)},${jsq(x.__kind)},${jsq(x.__id)})"><b${t ? ' translate="no"' : ''}>${t ? wxEmo(esc(t.slice(0, 200))) : noTitle()}</b><small translate="no">${esc([a.name, x.author, fmtAgo(x.__last_seen)].filter(Boolean).join(' · '))}</small></button>${refChip(x.__platform, x.__kind, x.__id, t)}${k ? `<button type="button" class="mini ghost" onclick="capQuote(this,'${k}')">${L(['引用', 'Quote'])}</button>` : ''}</div>`;
  };
  put(el, `<div class="rp-h"><b>${L(['最近记下', 'Just saved'])}</b><button type="button" class="lk-more" onclick="$('capPop').hidePopover();tab('pr')">${L(['全部', 'All'])}</button></div>
    ${bad && !capRows ? dsErr(bad, 'capList()') : !capRows ? tmLoadingState() : `<div class="cap-l">${capRows.map(row).join('') || `<p class="lk-none">${L(['暂无内容', 'Nothing yet'])}</p>`}</div>`}`);
  if (top) el.querySelector('.cap-l').scrollTop = top;
}
function capQuote(b, k) {
  const ref = b.parentNode.querySelector('[data-ref]').dataset.ref;
  $('capPop').hidePopover();
  ndsInsertPrompt(k, ref + ' ');
}
$('capPop').addEventListener('beforetoggle', e => { if (e.newState === 'open') { capRender(); capList(); } });
async function cp(id, btn) {
  await navigator.clipboard.writeText($(id).textContent);
  okMark(btn, L(['已复制', 'Copied']));
}

