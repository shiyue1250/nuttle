// 采集总开关：暂停 / 恢复采集，同时关 / 开系统代理（证书已装时）
function capPill(paused) {
  document.querySelectorAll('.cap-pill:not(#capTrack)').forEach(b => {   // 小窗顶栏那个：点一下暂停 / 恢复
    b.className = 'cap-pill' + (paused ? ' off' : '');
    b.lastElementChild.textContent = paused ? L(['已暂停', 'Paused']) : L(['记录中', 'Recording']);
    b.title = paused ? L(['已暂停采集，点击恢复', 'Capture is paused — click to resume']) : L(['正在采集，点击暂停', 'Capturing — click to pause']);
  });
  $('recSw').setAttribute('aria-checked', String(!paused)); $('recSt').textContent = paused ? L(['已暂停', 'Paused']) : L(['记录中', 'Recording']);
  railStatus(paused);
}
// 左栏状态牌（v19）：记录中 / N 待重连 / 已暂停。待重连 = 采集中断的来源（stalls）+ 扩展或采集服务的故障（problem）
const railIssues = () => !state ? [] : [
  ...[problem(state)].filter(Boolean).map(p => ({ t: p[2], s: p[3].replace(/<[^>]+>/g, ''), go: "tab('sc')" })),
  ...(state.proxy?.error ? [{ t: L(['采集服务未启动', 'Capture service is not running']), s: L(['需重开囤囤鼠', 'Restart Nuttle']), go: "tab('sc')" }] : []),
  ...srcIssues().filter(x => !x.soft),
  ...(home ? stalls() : []).map(x => ({ t: x.name, s: L([`${x.days} 天未采集到新内容`, `Nothing new for ${x.days} days`]) + ' · ' + stallWhy(x.key), go: `stallOk(${jsq(x.id)});${x.pf ? `pfGo(${jsq(x.pf)})` : 'srcOpen()'}` })),
];
function railStatus(paused = !!state?.paused) {
  const b = $('capTrack'), n = paused ? 0 : railIssues().length;
  b.className = 'cap-pill' + (paused ? ' off' : n ? ' warn' : '');
  b.lastElementChild.textContent = paused ? L(['已暂停', 'Paused']) : n ? L([`${n} 待重连`, `${n} to fix`]) : L(['记录中', 'Recording']);
  if ($('railPop').matches(':popover-open') && railKind === 'status') railPopRender();
}
let railKind = 'space';
function railPopRender() {
  const close = "$('railPop').hidePopover();";
  if (railKind === 'status') {
    const list = state?.paused ? [] : railIssues();
    return put($('railPop'), `<div class="rp-h"><b>${L(['采集状态', 'Capture'])}</b><button class="mini" onclick="toggleCapture()">${state?.paused ? L(['恢复记录', 'Resume']) : L(['暂停记录', 'Pause'])}</button></div>`
      + (list.length ? `<div class="dd-grp-lbl">${L([`需要处理 (${list.length})`, `Needs attention (${list.length})`])}</div>`
        + list.map(x => `<div class="rp-row"><div><b translate="no">${esc(x.t)}</b><small>${esc(x.s)}</small></div>${x.go ? `<button class="mini pri" onclick="${close}${esc(x.go)}">${L(['去处理', 'Fix'])}</button>` : ''}</div>`).join('')
        : state?.paused ? '' : `<div class="rp-ok">${ndsIcon('check')}${L(['全部来源运行正常', 'All sources are working'])}</div>`)
      + `<button class="dd-opt" onclick="${close}srcOpen()"><span>${L(['来源', 'Sources'])}</span></button>`);
  }
  // 工作台（原右上角那颗切换，菜单内容还是 indMenuRender 画的那份）+ 企业空间
  const ent = entState?.connections || [], cur = ent.find(c => c.selected);
  put($('railPop'), (cur || $('indSw').hidden || !$('indMenu').innerHTML ? '' : `<div class="dd-grp-lbl">${L(['工作台', 'Workspace'])}</div><div class="rp-ind" onclick="if(event.target.closest('button')){${close}}">${$('indMenu').innerHTML}</div>`)
    + `<div class="dd-grp-lbl">${L(['空间', 'Space'])}</div>
      <button class="dd-opt" onclick="${close}tab('tm');setTimeout(() => { const d = document.querySelector('#tmHd details.tm-pick'); if (d) d.open = true; }, 400)"><span>${cur ? L(['切换空间', 'Switch space']) : L(['企业空间', 'Company space'])}</span><span class="dd-opt-sub" translate="no">${esc(cur ? cur.email : ent.length ? L([`${ent.length} 个`, `${ent.length}`]) : '')}</span></button><hr>
      <button class="dd-opt" onclick="${close}gpMenu()"><span>${L(['引导与示例', 'Guide and demos'])}</span></button>`
    + (cur ? '' : `<button class="dd-opt" onclick="${close}focusMode(true)"><span>${L(['小窗', 'Mini window'])}</span><span class="dd-opt-sub">F8</span></button>`));
}
$('railPop').addEventListener('beforetoggle', e => { if (e.newState === 'open') railPopRender(); });
async function toggleCapture() {
  capPill(!state.paused);   // 当帧翻过去（的开关同理），之后按服务端状态重画
  const r = await post('/api/capture', { on: !!state.paused });
  if (r.error) toast(r.error);
  poll();
}

