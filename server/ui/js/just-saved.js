// 刚记下：每次轮询顺带问上次之后第一次进库的内容（重看已记过的不算），像手机通知那样只给平台和标题（
// 这类解释多余），3 秒后淡出；显示时又进来的换成最新那条；收起后 10 秒内进来的先攒着，到点报最新那条
let capCur = null, capAcc = null, capLatest = null, capHideT = 0, capNext = 0, capOn = false;
const CAP_SHOW = 3000, CAP_GAP = 10000;
async function capPoll() {
  const r = await fetch('/api/new' + (capCur == null ? '' : '?after=' + capCur)).then(r => r.json()).catch(() => null);
  if (!r || r.error) return;
  const first = capCur == null;
  capCur = r.cursor;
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
async function cp(id, btn) {
  await navigator.clipboard.writeText($(id).textContent);
  okMark(btn, L(['已复制', 'Copied']));
}

