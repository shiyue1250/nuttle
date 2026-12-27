// 打开弹窗时浏览器把焦点给页头第一个按钮（「?」或 ✕），带着焦点圈像被选中：交出焦点，Tab 仍从弹窗里第一个开始
for (const k of ['show', 'showModal']) { const P = HTMLDialogElement.prototype, open = P[k];
  P[k] = function () { open.call(this); const a = document.activeElement; if (a?.closest('.dhd') && this.contains(a)) a.blur(); }; }
function drOpen(id) {
  // 单个提示（上手清单 / 「用起来」的「带我去」）高亮着时点了「管理」：先收掉提示。driver.js 高亮期间整页 pointer-events:none，
  // 不收的话抽屉打开了却点不动，整个页面像卡死（Mac 实测：「问囤囤鼠 Bot」带我去 → 管理 → 卡死）。多步导览不动
  if (drvOn() && !drvTour) drvCur.destroy();
  drDirtySet.delete(id);
  if (id === 'drMcp') { renderAgent(); renderRecipes(); }
  if (id === 'drRelay') rlLoad();
  if (id === 'drPolicy') loadPolicy();
  if (id === 'drPush') { pushView('list'); loadPush(); }
  const b = $(id).querySelector('.dr-b:empty'); if (b) b.innerHTML = tmLoadingState();   // 第一次打开、还没读到时不留空白
  if (!$(id).open) {
    if($(id).hasAttribute('data-ability-section'))$(id).show();else $(id).showModal();
  }
}
function drDirty(id) { drDirtySet.add(id); }
// 弹窗开着时只长不缩：换页签、筛选后内容变少，按钮不跟着跳位置
for (const k of ['click', 'input']) document.addEventListener(k, e => { const d = e.target.closest?.('dialog.drawer[open]'); if (d) d.style.setProperty('--dlg-h', d.offsetHeight + 'px'); }, true);
document.addEventListener('close', e => e.target.style?.removeProperty('--dlg-h'), true);
// 换页、指向页面上的东西时，盖在上面的抽屉和原文详情跟着收起；有没保存的改动就留着
const drFold = keep => document.querySelectorAll('dialog.drawer[open]:not([data-ability-section]),#dlgThread[open]').forEach(d => { if (!d.contains(keep) && !drDirtySet.has(d.id)) d.close(); });
// 抽屉里表单回列表的「←」：有改动先问，同关抽屉（推送、邮箱原来直接丢掉改动）
async function drBack(id, fn) {
  if (drDirtySet.has(id) && await ask({ title: L(['放弃修改？', 'Discard changes?']), input: false, ok: L(['放弃', 'Discard']), danger: true }) === null) return;
  drDirtySet.delete(id); fn();
}
async function drClose(id) {
  // 只在抽屉正显示着可编辑的表单时才问：保存后回到列表的（邮箱账户等），已经没有可丢的改动
  const editing = id==='drLlm' || [...$(id).querySelectorAll('input,nt-select,textarea')].some(e => e.offsetParent && !e.closest('[data-nodirty]')), prev = document.activeElement;
  if (drDirtySet.has(id) && editing && await ask({ title: L(['放弃修改？', 'Discard changes?']), input: false, ok: L(['放弃', 'Discard']), danger: true }) === null) return prev?.focus();   // 继续编辑：回到刚才在填的地方
  drDirtySet.delete(id);
  $(id).close();
}
// 表单弹窗（登记、添加需求、转项目）同一套：Esc 与「取消」有改动先问（原来 Esc 直接丢掉输入）
document.querySelectorAll('dialog.drawer:not(.dw),dialog[data-guard]').forEach(d => {
  d.addEventListener('cancel', e => { e.preventDefault(); drClose(d.id); });
  // 打字、勾选、改下拉都算改过；搜索框、改了就立即保存的（AI 权限）标 data-nodirty，不算
  d.addEventListener('input', e => { if (!e.target.closest('[data-nodirty]')) drDirtySet.add(d.id); });
  d.addEventListener('close', () => drDirtySet.delete(d.id));
});
// 设置的组目录：右边只显示选中的那一组（选了高级，右边就只显示高级；
// 原来一页滚动、按滚动位置标亮，末尾几组太矮，点了也不亮）
$('scNav').addEventListener('keydown',ev=>{
  const link=ev.target.closest('[data-g]');
  if(!link)return;
  if(['Enter',' '].includes(ev.key)){ev.preventDefault();link.click();return;}
  const keys=['ArrowUp','ArrowDown','Home','End'],i=keys.indexOf(ev.key);
  if(i<0)return;
  ev.preventDefault();
  const groups=[...$('scNav').querySelectorAll('[data-g]:not([hidden])')],n=groups.length;
  groups[i===2?0:i===3?n-1:(groups.indexOf(link)+(i?1:-1)+n)%n].focus();
});
