// 看演示（21a 起公开）：选行业直接进，演示码可选；进出都重启，演示用独立目录、退出即删
async function demoPick() {
  $('dmNote').dataset.tip = L(['进出演示都会重启，本机数据不受影响', 'Nuttle restarts to enter and leave the demo; your data is untouched']);
  // 只写「演示码」，输入显示成圆点
  $('dmCode').placeholder = L(['演示码', 'Demo code']); $('dmCode').setAttribute('aria-label', L(['演示码', 'Demo code']));
  $('dmGo').textContent = L(['进入演示', 'Open the demo']);
  put($('dmList'), `<span class="sub">${L(['读取中…', 'Loading…'])}</span>`);
  $('dmCode').value = ''; dmCodeIn();
  drOpen('dlgDemo');
  let r;
  try { r = await req('/api/demo/list'); } catch (e) { return put($('dmList'), `<span class="sub">${esc(e.message)}</span>`); }
  dmSel = r.packs[0]?.id || '';
  put($('dmList'), r.packs.map(p => `<button data-id="${esc(p.id)}" class="${p.id === dmSel ? 'act' : ''}" onclick="dmPick(this)">
    <b>${esc(txt(p.name))}</b><small>${esc((p.cards || []).join(W('、', ', ')))}</small></button>`).join(''));
}
// 行业与演示码二选一：输入演示码时取消行业选中，进入的是该码的第一个包（有客户专属数据就是客户的）；点行业时清空演示码，进公开演示
function dmPick(b) {
  dmSel = b.dataset.id; $('dmCode').value = '';
  document.querySelectorAll('#dmList button').forEach(x => x.classList.toggle('act', x === b));
  $('dmGo').textContent = L(['进入演示', 'Open the demo']);
}
function dmCodeIn() {
  const has = !!$('dmCode').value.trim();
  if (has) { dmSel = ''; document.querySelectorAll('#dmList button').forEach(x => x.classList.remove('act')); }
  $('dmGo').textContent = has ? L(['用演示码进入', 'Open with code']) : L(['进入演示', 'Open the demo']);
}
async function demoGo(btn) {
  const code = $('dmCode').value.trim();
  if (!code && !dmSel) return toast(L(['选择行业或输入演示码', 'Pick an industry or enter a code']));
  btn.disabled = true;
  try { await postJ('/api/demo/open', { pack: code ? null : dmSel, code }); toast(L(['正在进入演示…', 'Opening the demo…'])); }
  catch (e) { toast(e.message); btn.disabled = false; }
}
async function demoSwitch(pack) {
  try { await postJ('/api/demo/switch', { pack }); toast('正在重启…'); } catch (e) { toast(e.message); }
}
async function demoInit() {
  demo = await fetch('/api/demo').then(r => r.json()).catch(() => null);
  if (demo?.on) {
    document.documentElement.classList.add('demo');
    // 讲解模式（演示码进入，官网才下发讲稿）：演示条上明示，讲稿随时可看
    const talk = (demo.tour || []).some(s => s.talk);
    put($('demoBar'), `<span>${L(['演示', 'Demo'])} · <b>${esc(demo.name)}</b></span>${talk ? `<span class="dm-mode">${L(['讲解模式', 'Presenting'])}</span>` : ''}${demo.presenter ? `<span>${L([`由 ${esc(demo.presenter)} 为你演示`, `Presented by ${esc(demo.presenter)}`])}</span>` : ''}${demo.note ? `<button type="button" class="qm" data-tip="${esc(demo.note)}">?</button>` : ''}<span class="grow"></span>
      ${talk ? `<button class="mini" onclick="demoTalk()">讲稿</button>` : ''}${demo.tour?.length ? `<button class="mini" onclick="demoAuto()">导览</button>` : ''}
      ${demo.packs.length > 1 ? `<nt-select class="mini" aria-label="切换行业" onchange="demoSwitch(this.value)">${demo.packs.map(p => `<option value="${esc(p.id)}"${p.id === demo.id ? ' selected' : ''}>${esc(p.name)}</option>`).join('')}</nt-select>` : ''}
      <button class="mini" onclick="demoSwitch(null)">退出演示</button>`);
    $('demoBar').hidden = false;
  }
  await indLoad();
  // 演示每次都是新目录：进来先播一遍行业导览（首页卡片要先画出来）
  if (demo?.on && demo.tour?.length) setTimeout(demoAuto, 600);   // 进演示直接自动讲解（进来放的那遍没声音）
}
// 讲稿：本行业每一步怎么讲、客户常问什么，不开导览也能看
function demoTalk() {
  put($('talkBody'), (demo?.tour || []).filter(s => s.talk).map((s, i) => `<div class="talk-it"><b>${i + 1}. ${esc(s.title)}</b><p>${esc(s.talk)}</p></div>`).join(''));
  drOpen('drTalk');
}
// 导览 = 自动讲解（演示条只这一个入口，原来的手动「导览」并进来：碰一下界面就停自动、留着手动翻）：导览每步先做 action（tab 切页 / click 点开），高亮后放这一步的配音（audio，demo_code.py voice 生成），
// 放完自动下一步；没有配音或放不出来（没网）按字数停留。用户自己点了界面任何地方（控制条除外）= 接手，自动停、导览留着手动翻。
// 每到一步计一次 page:demoauto<n>、放完计 demoautoend，看在哪一步走掉的
let dmA = null;
const dmHit = k => post('/api/usage', { page: k }).catch(() => {});
function demoAuto() {
  const tour = demo?.tour || [];
  if (!tour.length) return;
  dmEnd();
  if (view !== 'ov') tab('ov');
  const steps = tour.map(s => ({ element: () => vis(s.el) || undefined, popover: { title: esc(s.title),
    description: esc(s.text) + (s.talk ? `<div class="dm-talk"><b>讲稿</b>${esc(s.talk)}</div>` : '') } }));
  drv({ steps, overlayOpacity: .78, stagePadding: 12, stageRadius: 16, onDestroyed: () => { dmEnd(true); drvCur = null; poll(); } });
  dmA = { tour, i: -1, au: null, timer: 0, paused: false, muted: dmA?.muted || false };
  addEventListener('pointerdown', dmTouch, true);
  addEventListener('keydown', dmTouch, true);
  $('dmAutoM').textContent = dmA.muted ? '取消静音' : '静音';
  $('dmAuto').hidden = false;
  dmStep(0);
}
function dmTouch(e) {
  if (e.target.closest?.('#dmAuto')) return;
  if (e.type === 'keydown' && e.key === 'Escape') return;   // Esc 由导览自己关
  dmEnd(true);
}
// keep=true：只停自动，导览留着
function dmEnd(keep) {
  if (!dmA) return;
  clearTimeout(dmA.timer);
  dmA.au?.pause();
  dmA = null;
  removeEventListener('pointerdown', dmTouch, true);
  removeEventListener('keydown', dmTouch, true);
  $('dmAuto').hidden = true;
  if (!keep) drvCur?.destroy?.();
}
async function dmStep(i) {
  if (!dmA) return;
  const s = dmA.tour[i];
  // 讲完自动退出演示，回到自己的数据
  if (!s) { dmHit('demoautoend'); dmEnd(); toast(L(['演示结束，返回你的数据', 'Demo over — back to your data'])); return setTimeout(() => demoSwitch(null), 1200); }
  clearTimeout(dmA.timer);
  dmA.au?.pause();
  dmA.i = i;
  const a = s.action || {};
  // tab() 切页会收起导览：自动讲解自己切页时先把导览拿开，切完放回
  if (a.tab && view !== a.tab) { const d = drvCur; drvCur = null; tab(a.tab); drvCur = d; }
  if (a.click) document.querySelector(a.click)?.click();
  if (a.tab || a.click) await new Promise(r => setTimeout(r, 400));   // 等页面画好再高亮
  if (!dmA) return;
  i ? drvCur.moveTo(i) : drvCur.drive(0);
  $('dmAutoN').textContent = `${i + 1} / ${dmA.tour.length}`;
  dmHit('demoauto' + (i + 1));
  dmA.paused = false;
  $('dmAutoP').textContent = '暂停';
  const wait = () => { if (dmA?.i === i) dmA.timer = setTimeout(() => dmStep(i + 1), Math.max(4000, (s.narration || s.text).length * 230)); };
  if (!s.audio) return wait();
  const au = dmA.au = new Audio(s.audio);
  au.muted = dmA.muted;
  au.onended = () => dmA?.au === au && !dmA.paused && (dmA.timer = setTimeout(() => dmStep(i + 1), 600));
  au.onerror = wait;
  au.play().catch(wait);
}
function dmNext() { if (dmA) dmStep(dmA.i + 1); }
function dmPause() {
  if (!dmA) return;
  dmA.paused = !dmA.paused;
  $('dmAutoP').textContent = dmA.paused ? '继续' : '暂停';
  clearTimeout(dmA.timer);
  if (dmA.paused) return dmA.au?.pause();
  // 继续：配音接着放；没有配音的那一步重新计时
  if (dmA.au && !dmA.au.ended && !dmA.au.error) dmA.au.play().catch(() => {}); else dmA.timer = setTimeout(() => dmStep(dmA.i + 1), 2500);
}
function dmMute() {
  if (!dmA) return;
  dmA.muted = !dmA.muted;
  if (dmA.au) dmA.au.muted = dmA.muted;
  $('dmAutoM').textContent = dmA.muted ? '取消静音' : '静音';
}
demoInit();

