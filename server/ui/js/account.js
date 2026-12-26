// ── 账号：邮箱验证码登录。只有要经过服务器的功能（分享链接、手机、团队、中继）要登录 ──
// 两处填表：弹窗（lg…）与设置 → 账号页里（ac…），表单同一份（lgForm）；lgP 记这次用的哪一处
let lgRes = null, lgP = 'lg', lgTick = 0;
const lg = k => $(lgP + k);
const lgForm = p => `<div class="lgf">
  <input id="${p}Email" type="email" autocomplete="email" placeholder="${L(['邮箱', 'Email'])}" onkeydown="if(event.key==='Enter')$('${p}Code').focus()">
  <div class="code"><input id="${p}Code" inputmode="numeric" autocomplete="one-time-code" maxlength="6" placeholder="${L(['6 位验证码', '6-digit code'])}" onkeydown="if(event.key==='Enter')lgNext('${p}')"><button type="button" class="send" id="${p}Send" onclick="lgSend('${p}')">${L(['获取验证码', 'Send code'])}</button></div>
  <button class="pri go" id="${p}Go" onclick="lgNext('${p}')">${L(['登录', 'Sign in'])}</button>
  <label class="lg-agree"><input type="checkbox" id="${p}Agree"><span>同意${extLink('https://nuttle.dev/privacy/', '《隐私政策》')}</span></label>
  <p class="sub lg-err" id="${p}Err" hidden></p></div>`;
function loginPop() {
  return new Promise(res => {
    if (lgRes) lgRes(false);
    lgRes = res; lgP = 'lg';
    $('lgMsg').textContent = L(['新邮箱验证后自动注册', 'New emails sign up on verification']);
    $('lgBox').innerHTML = lgForm('lg');
    if (!dlgLogin.open) dlgLogin.showModal();
    setTimeout(() => $('lgEmail').focus(), 30);
  });
}
function lgDone(ok) {
  const r = lgRes; lgRes = null;
  if (dlgLogin.open) dlgLogin.close();
  if (r) r(ok);
}
dlgLogin.addEventListener('close', () => { if (lgRes) { const r = lgRes; lgRes = null; r(false); } });
const lgErr = m => { lg('Err').textContent = m; lg('Err').hidden = !m; };
// 发出后 60 秒内不能再发，按钮上倒数；表单被重画（换页、重开弹窗）就停
function lgCount(b) {
  let n = 60;
  clearInterval(lgTick);
  const f = () => {
    if (!b.isConnected) return clearInterval(lgTick);
    if (n <= 0) { clearInterval(lgTick); b.disabled = false; b.textContent = L(['重新获取', 'Resend']); }
    else b.textContent = L([`${n} 秒`, `${n}s`]);
    n--;
  };
  b.disabled = true; f(); lgTick = setInterval(f, 1000);
}
async function lgSend(p) {
  lgP = p;
  const email = lg('Email').value.trim();
  if (!email) { lgErr(L(['先填邮箱', 'Enter your email first'])); return lg('Email').focus(); }
  // type=email 会把带中文的域名悄悄转成 xn-- 开头的编码（实测：中文输入法把 g 打成「个」，验证码发到 xn--mail-kf5f.com）
  if (/@(.*\.)?xn--/i.test(email)) { lgErr(L(['邮箱中含有中文字符，检查输入法', 'The email contains non-Latin characters; check your input method'])); return lg('Email').focus(); }
  if (!lg('Agree').checked) return lgErr(L(['需先同意隐私政策', 'Tick the box to agree to the privacy policy first']));
  const b = lg('Send'); b.disabled = true;
  try {
    const r = await postJ('/api/account/code', { email, consent: true });
    lgErr('');
    lg('Msg').textContent = L([`验证码已发到 ${email}，10 分钟内有效`, `Code sent to ${email}, valid for 10 minutes`]);
    if (r.code) lg('Code').value = r.code;   // 只有本地测试的登录服务会把验证码直接回来
    lgCount(b);
    lg('Code').focus();
  } catch (e) { lgErr(e.message); b.disabled = false; }
}
async function lgNext(p) {
  lgP = p;
  const email = lg('Email').value.trim(), code = lg('Code').value.trim();
  if (!code) return lgErr(L(['先填写验证码', 'Enter the code first']));
  lg('Go').disabled = true;
  try {
    await postJ('/api/account/verify', { email, code });
    clearInterval(lgTick);
    lgDone(true);
    toast(L(['已登录', 'Signed in']));
    renderAccount(); loadHome();
  } catch (e) { lgErr(e.message); }
  finally { if (lg('Go')) lg('Go').disabled = false; }
}
let accountRequestId = 0;
async function renderAccount(a) {
  const id = ++accountRequestId;
  entSummaryLoad().catch(() => {});
  let why = '';
  a = a || await req('/api/account').catch(e => { why = e.message; });
  if (id !== accountRequestId) return;
  if (!a) { if ($('syncEntry').hidden && $('cyBox').hidden) { $('cyBox').hidden = false; cyBad(why, 'renderAccount()'); } return; }
  $('syncEntry').hidden=!!a.signed_in;
  $('cyBox').hidden=!a.signed_in;
  if (!a.signed_in) {
    ++cyRequest; cy=null; put($('cyBox'),'');
    if ($('drCy').open) drClose('drCy');
    $('acctBox').className = 'acct';
    return put($('acctBox'), `<div class="acct-login"><div class="acct-hd"><span class="acct-av"></span><div><b>${L(['登录囤囤鼠', 'Sign in to Nuttle'])}</b><p class="sub" id="acMsg">${L(['新邮箱验证后自动注册', 'New emails sign up on verification'])}</p></div></div>
      ${lgForm('ac')}</div>`);
  }
  // 登录后三行：账号、版本、我的设备（
  // 「限时免费」改「免费版」——「你说限时就随时有一种失去的感觉」；「已开通 / 一直可用」是做版本对比时才写的，去掉；退出登录不收进 ⋯）；
  // 注销账号收进账号行的 ⋯（正下方，像是设备的操作）
  const plan = { promo: ['免费版', 'Free plan'], free: ['免费版', 'Free plan'] }[a.tier] || [a.tier || '', a.tier || ''];
  $('acctBox').className = 'set-list';
  put($('acctBox'), `<div class="set-row"><span class="set-k">${L(['账号', 'Account'])}</span><span class="set-v" translate="no">${esc(a.email || '')}</span><button class="mini" onclick="acctLogout(this)">${L(['退出登录', 'Sign out'])}</button></div>
    <div class="set-row"><span class="set-k">${L(['版本', 'Plan'])}</span><span class="set-v">${L(plan)}</span></div>
    <div class="set-row"><span class="set-k">${L(['账号安全', 'Account security'])}</span><span class="set-v sub">${L(['邮箱验证码登录', 'Email code sign-in'])}</span><button class="btn-no danger-t" onclick="acctDelete(this)">${L(['注销账号', 'Delete account'])}</button></div>`);
  cyLoad();
}
