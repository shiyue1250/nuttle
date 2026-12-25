// 企业服务：真实本机连接管理，探测不携带密码；确认指纹后才允许登录。
let entState = null, entProbe = null, entBusy = false, entSso = null, entSsoSeq = 0, entSsoTimer = null, entSsoRequest = 0;
function entMethodChanged(preservePassword = false) {
  entSsoCancel();const mode=$('entMethod').value;if(!preservePassword||mode!=='password')$('entPassword').value='';const sso=(mode==='oidc'||mode==='saml');$('entEmail').parentElement.hidden=sso;$('entPassword').parentElement.hidden=mode!=='password';$('entEmail').disabled=sso;$('entPassword').disabled=mode!=='password';$('entCodeRow').hidden=true;$('entCode').disabled=true;$('entCode').required=false;
  $('entSubmit').textContent=L((mode==='oidc'||mode==='saml')?['在浏览器登录','Sign in with browser']:mode==='email'?['发送验证码','Send code']:['连接','Connect']);
}
async function entSsoCancel() {
  entSsoSeq++;entSsoRequest++; clearTimeout(entSsoTimer); const flow = entSso; entSso = null;
  $('entSsoInfo').hidden = true;$('entCodeRow').hidden=true;$('entCode').value='';$('entCode').disabled=true;$('entCode').required=false;
  $('entSubmit').textContent = L(['oidc','saml'].includes($('entMethod').value) ? ['在浏览器登录','Sign in with browser'] : $('entMethod').value==='email'?['发送验证码','Send code']:entProbe ? ['连接','Connect'] : ['下一步','Next']);
  if (!entBusy) entBusySet(false);
  if (flow?.handle) try { await postJ('/api/enterprise', {action:flow.email?'email_cancel':flow.saml?'saml_cancel':'sso_cancel', handle:flow.handle}); } catch {}
  if (!entBusy) entBusySet(false);
}
function entSsoDisplay() {
  if(!entSso)return;$('entSsoInfo').hidden=false;const email=entSso.email===true,ready=entSso.status==='ready';$('entCodeRow').hidden=!email||ready;$('entCode').disabled=!email||ready||entBusy;$('entCode').required=email&&!ready;
  $('entSsoStatus').textContent=ready?`${entSso.identity.email} · ${L(({admin:['管理员','Administrator'],member:['成员','Member'],guest:['访客','Guest']})[entSso.identity.role]||['未知角色','Unknown role'])} · ${L(entSso.identity.license_status==='valid'?['企业授权有效','Enterprise license valid']:['企业授权不可用','Enterprise license unavailable'])}`:L(email?['查收工作邮箱中的 8 位验证码，10 分钟内有效。','Check your work email for an 8-digit code, valid for 10 minutes.']:['在系统浏览器完成登录，完成后在此确认账号。','Complete sign-in in your browser, then confirm the account here.']);
  $('entSubmit').textContent=L(ready?['确认并连接','Confirm and connect']:email?['验证并预览账号','Verify and preview account']:['等待浏览器登录…','Waiting for browser sign-in…']);
}
async function entSsoPoll(sequence) {
  if (sequence !== entSsoSeq || !entSso || entSso.status === 'ready' || !$('drEnterprise').open) return;
  clearTimeout(entSsoTimer);if(entBusy){entSsoTimer=setTimeout(()=>entSsoPoll(sequence),2000);return;}const request=++entSsoRequest;
  if (entSso.expires <= Date.now()/1000) { await entSsoCancel(); $('entError').textContent = L(['登录已过期，需重新登录','Sign-in expired; sign in again']); entMethodChanged(); return; }
  try {
    const result = await postJ('/api/enterprise', {action:entSso.email?'email_poll':entSso.saml?'saml_poll':'sso_poll', handle:entSso.handle});
    if (sequence !== entSsoSeq || request!==entSsoRequest || !entSso) return;
    Object.assign(entSso, result); $('entError').textContent = ''; entSsoDisplay(); entBusySet(false);
  } catch(e) { if (sequence !== entSsoSeq) return; $('entError').textContent = e.message; }
  if (sequence === entSsoSeq && entSso?.status !== 'ready') entSsoTimer = setTimeout(() => entSsoPoll(sequence), 2000);
}
$('drEnterprise').addEventListener('close', () => { entSsoCancel(); $('entPassword').value = ''; });
let entSummarySeq = 0, entSummaryPending;
function entSummaryLoad() {
  // Open drawers and background refreshes must agree on the most recent selection.
  return entSummaryPending = entSummaryRead(++entSummarySeq);
}
async function entSummaryRead(seq) {
  try {
    const next = await req('/api/enterprise');
    if (seq !== entSummarySeq) return entSummaryPending;
    entState = next;
    const current = entState.connections.find(c => c.selected);
    const nt = $('navTm');
    // 企业空间的外壳：左栏的「团队」写成「企业」；左上角采集状态的位置写当前登录的企业账号
    if (nt) {
      delete nt.dataset.ent;
      const label = [...nt.childNodes].find(n => n.nodeType === 3);
      if (label) label.nodeValue = current ? L(['企业', 'Company']) : L(['团队', 'Team']);
      sideTips(); if (current) nt.title = current.email;
    }
    let who = $('entWho');
    if (!who && $('capTrack')) { who = document.createElement('span'); who.id = 'entWho'; who.setAttribute('translate', 'no'); $('capTrack').after(who);
      // 身份显示在哪，就在哪切：点一下打开企业页头那个切换下拉（回囤囤鼠账号 / 换另一家企业）
      who.setAttribute('role', 'button'); who.tabIndex = 0; who.onkeydown = e => keyAct(e, who);
      who.onclick = () => { tab('tm'); setTimeout(() => { const d = document.querySelector('#tmHd details.tm-pick'); if (d) d.open = true; }, 400); };
    }
    if (who) { who.textContent = current ? current.email : ''; who.hidden = !current; }
    // 一个身份一个空间：企业身份下不显示个人的页面与入口；正停在个人页面上就带去团队页
    document.documentElement.classList.toggle('ent-space', !!current);
    ndsSpaceStatus(current);
    if (current && ENT_HIDE.includes(view)) tab('tm');
    // 整个空间都是企业的了，Bot 不再单独带标记
    if ($('entSummary')) {
      // 没在用企业身份时写「未连接 / 未使用」（原来写「个人服务」，和左边「企业服务」连读不通）
      const saved = entState.connections.length;
      $('entSummary').textContent = current ? `${current.email} · ${L(current.auth_state === 'active' ? ['企业服务', 'Enterprise service'] : ['已断开', 'Disconnected'])}` : saved ? L([`未使用 · 已保存 ${saved} 个连接`, `Not in use · ${saved} saved`]) : L(['未连接', 'Not connected']);
      $('entSummary').parentElement.querySelector('.set-k').textContent = L(['企业私有化部署', 'Enterprise self-hosting']);
      $('entSummary').parentElement.querySelector('button').textContent = L(['设置', 'Settings']);
    }
    return entState;
  } catch(e) {
    if (seq !== entSummarySeq) return entSummaryPending;
    if ($('entSummary')) $('entSummary').textContent = L(['读取失败', 'Could not load']);
    throw e;
  }
}
function entBusySet(value) {
  entBusy = value;
  for (const el of $('drEnterprise').querySelectorAll('#entForm input, #entSubmit, #entConnections button')) el.disabled = value;
  if (entSso) {
    for (const el of $('drEnterprise').querySelectorAll('#entForm input, #entMethod, #entConnections button')) el.disabled = true;
    $('entSubmit').disabled = value || !entSso.email&&entSso.status !== 'ready';if(entSso.email&&entSso.status!=='ready')$('entCode').disabled=value;
  } else $('entMethod').disabled = value;
  if (['oidc','saml'].includes($('entMethod').value))$('entEmail').disabled=true;if($('entMethod').value!=='password')$('entPassword').disabled=true;
  $('entSubmit').setAttribute('aria-busy', String(value));
}
function entAddressChanged() {
  entSsoCancel(); $('entMethod').value = 'password'; $('entMethodRow').hidden = true;
  $('entEmail').parentElement.hidden = false; $('entPassword').parentElement.hidden = false;
  entProbe = null; $('entProbeInfo').hidden = true; $('entConfirmed').checked = false;
  $('entSubmit').textContent = L(['下一步', 'Next']);
}
function entNewToggle() { if (!$('entConnectPane').hidden) $('entConnectFoot').hidden = !$('entNew').open; }
function entRenderConnections() {
  const rows = entState?.connections || [];
  if (!rows.length) $('entNew').open = true;
  put($('entConnections'), `<div class="it"><div class="tt">${L(['囤囤鼠账号', 'Nuttle account'])}</div><div class="mt">${esc(entState?.public?.email || L(['未登录', 'Signed out']))}</div><div class="acts">${rows.some(c => c.selected) ? `<button class="mini" onclick="entChoose('public',null,this)">${L(['切换', 'Switch'])}</button>` : `<span class="sub">${L(['当前', 'Current'])}</span>`}</div></div>`
    + rows.map(c => `<div class="it"><div class="tt">${esc(c.email)} ${c.selected ? `<span class="chip">${L(['当前', 'Current'])}</span>` : ''}</div><div class="mt" translate="no" style="overflow-wrap:anywhere">${esc(c.endpoint)}</div><div class="mt">${L(c.auth_state !== 'active' ? ['已断开，需重新连接', 'Disconnected; reconnect'] : c.needs_renewal ? ['需续约验证', 'Needs renewal'] : ['已保存连接', 'Connection saved'])} · ${L(({missing:['未导入企业授权','No enterprise license'],valid:['企业授权有效','Enterprise license valid'],expired:['企业授权已到期','Enterprise license expired']})[c.license_status] || ['授权状态待验证','License status unverified'])}</div><div class="acts">${c.auth_state === 'active' ? `<button class="mini" onclick="entChoose('select',${jsq(c.namespace_id)},this)">${L(c.selected ? ['刷新身份','Refresh identity'] : ['切换','Switch'])}</button>` : ''}${c.auth_state === 'active' || c.selected ? `<button class="mini danger-t" onclick="entChoose('disconnect',${jsq(c.namespace_id)},this)">${L(['断开', 'Disconnect'])}</button>` : ''}</div></div>`).join(''));
}
async function entOpen() {
  if (entBusy) return;
  if (teamNeedsReopen) return teamReload();
  entIdentityBack();
  const drawer = $('drEnterprise'); drawer.querySelector('.dhd b').textContent = L(['企业服务','Enterprise service']);
  drawer.setAttribute('aria-label', L(['企业服务','Enterprise service']));
  drawer.querySelector('.dhd button').setAttribute('aria-label', L(['关闭','Close']));
  drawer.querySelector('#entNew summary').textContent = L(['连接企业服务','Connect enterprise service']);
  for (const [id, label] of [['entAddress',['服务地址','Service address']],['entEmail',['工作邮箱','Work email']],['entPassword',['密码','Password']],['entCode',['邮箱验证码','Email code']]]) $(id).parentElement.firstChild.textContent = L(label);
  $('entConfirmed').parentElement.lastChild.textContent = L([' 已向管理员核对实例与公钥',' I verified the instance and public key with the administrator']);
  $('entDescription').textContent = L(['连接后仅切换团队服务。个人项目、原始采集和语音模型设置保留在本机。','Only the team service changes. Personal projects, collected originals and speech model settings stay on this computer.']);
  $('entError').textContent = ''; $('entPassword').value = ''; entAddressChanged();
  put($('entConnections'), `<p class="sub">${L(['读取中…', 'Loading…'])}</p>`); drOpen('drEnterprise');
  try { await entSummaryLoad(); entRenderConnections(); entIdentityEntry(); } catch(e) { $('entError').textContent = e.message; }
}
async function entConnect() {
  if(entBusy||!$('entForm').reportValidity())return;const address=$('entAddress').value.trim();$('entError').textContent='';if(entProbe&&entProbe.address!==address)entAddressChanged();
  const mode=entProbe?$('entMethod').value:'password',flowMode=(mode==='oidc'||mode==='saml')||mode==='email',sequence=entSsoSeq;
  if(entProbe&&(!$('entConfirmed').checked||!['oidc','saml'].includes(mode)&&!entSso&&!$('entEmail').value.trim()||mode==='password'&&!$('entPassword').value)){$('entError').textContent=L(['需核对实例与公钥，并填写当前登录方式的信息','Verify the instance and key and complete the selected sign-in method']);return;}
  entBusySet(true);try{
    if(!entProbe){const r=await postJ('/api/enterprise',{action:'probe',address});entProbe={...r,address};$('entFingerprint').textContent=`${L(['实例','Instance'])} ${r.instance_id}\n${L(['公钥','Public key'])} ${r.server_public_key}`;$('entProbeInfo').hidden=false;$('entConfirmed').checked=false;
      const methods=[['password',L(['邮箱与密码','Email and password'])],...(r.sso_preview===true&&r.login_methods?.includes('oidc')?[['oidc',L(['企业统一登录','Enterprise single sign-on'])]]:[]),...(r.sso_preview===true&&r.saml_version===1&&r.login_methods?.includes('saml')?[['saml',L(['企业单点登录（SAML）','Enterprise sign-in (SAML)'])]]:[]),...(r.email_login_version===1&&r.login_methods?.includes('email')?[['email',L(['工作邮箱验证码','Work email code'])]]:[])];put($('entMethod'),methods.map(([id,label])=>`<option value="${id}">${label}</option>`).join(''));$('entMethodRow').hidden=methods.length===1;$('entMethodRow').firstChild.textContent=L(['登录方式','Sign-in method']);$('entSsoInfo').querySelector('button').textContent=L(['取消本次登录','Cancel sign-in']);entMethodChanged(true);
    }else if(flowMode){
      if(entSso?.status==='ready'){await postJ('/api/enterprise',{action:entSso.email?'email_confirm':entSso.saml?'saml_confirm':'sso_confirm',handle:entSso.handle});entSso=null;entSsoSeq++;entSsoRequest++;clearTimeout(entSsoTimer);$('entCode').value='';drDirtySet.delete('drEnterprise');teamReload();}
      else if(mode==='email'&&entSso){clearTimeout(entSsoTimer);const request=++entSsoRequest,result=await postJ('/api/enterprise',{action:'email_verify',handle:entSso.handle,code:$('entCode').value.trim()});if(sequence!==entSsoSeq||request!==entSsoRequest||!entSso)return;Object.assign(entSso,result);$('entCode').value='';entSsoDisplay();}
      else if(!entSso){const result=await postJ('/api/enterprise',{action:mode==='email'?'email_start':mode==='saml'?'saml_start':'sso_start',address,instance:entProbe.instance_id,pin:entProbe.server_public_key,...(mode==='email'?{email:$('entEmail').value.trim()}:{})});if(sequence!==entSsoSeq||!$('drEnterprise').open){await postJ('/api/enterprise',{action:mode==='email'?'email_cancel':mode==='saml'?'saml_cancel':'sso_cancel',handle:result.handle}).catch(()=>{});return;}entSso={...result,email:mode==='email',saml:mode==='saml'};entSsoDisplay();entSsoTimer=setTimeout(()=>entSsoPoll(sequence),1000);}
    }else{await postJ('/api/enterprise',{action:'login',address,instance:entProbe.instance_id,pin:entProbe.server_public_key,email:$('entEmail').value.trim(),password:$('entPassword').value});$('entPassword').value='';drDirtySet.delete('drEnterprise');teamReload();}
  }catch(e){if(sequence===entSsoSeq){$('entError').textContent=e.message;if(flowMode&&entSso?.status==='ready'){entSso.status='pending';entSsoDisplay();}if(flowMode&&entSso?.status!=='ready')entSsoTimer=setTimeout(()=>entSsoPoll(sequence),2000);}}
  finally{entBusySet(false);}
}
let entIdentity = null, entIdentitySeq = 0;
function entIdentityModes(protocol){return `<div class="seg" data-nodirty>${['oidc','saml'].map(mode=>`<button type="button" class="${protocol===mode?'act':''}" onclick="entIdentityMode('${mode}')">${mode.toUpperCase()}</button>`).join('')}</div>`;}
function entIdentityMode(protocol){if(entBusy||!['oidc','saml'].includes(protocol)||entIdentity?.protocol===protocol)return;return drBack('drEnterprise',()=>entIdentityOpen(1,protocol));}
function entSamlForm(c){
  const field=(id,label,value,attrs='')=>`<label>${label}<input id="${id}" value="${esc(value||'')}" ${attrs}></label>`;
  return `<form id="entIdentityForm" class="lgf" novalidate onsubmit="event.preventDefault();entIdentitySave()">
    <label><input id="entIdEnabled" type="checkbox" ${c.enabled?'checked':''} onchange="entIdentityEnabled()"> ${L(['开启SAML单点登录','Enable SAML single sign-on'])}</label>
    ${field('entSamlIssuer',L(['身份服务标识（IdP Issuer）','Identity provider issuer']),c.idp_issuer,'required maxlength="2048"')}
    ${field('entSamlEntry',L(['身份服务登录地址','Identity provider sign-in URL']),c.entry_point,'type="url" required maxlength="2048"')}
    ${field('entSamlEntity',L(['应用标识（SP Entity ID）','Service provider entity ID']),c.entity_id||c.metadata_url,'required maxlength="2048"')}
    <label>${L(['身份服务签名证书（PEM）','Identity provider signing certificate (PEM)'])}<textarea id="entSamlCert" rows="6" maxlength="16384" required style="width:100%;box-sizing:border-box;resize:vertical">${esc(c.idp_cert||'')}</textarea></label>
    ${c.certificate_sha256?`<p class="sub" translate="no" style="overflow-wrap:anywhere">SHA-256: ${esc(c.certificate_sha256)}<br>${L(['证书有效至','Certificate expires'])} ${esc(new Date(c.certificate_expires*1000).toLocaleString())}</p>`:''}
    ${field('entSamlEmail',L(['邮箱属性名称','Email attribute name']),c.email_attribute||'email','required maxlength="255"')}
    ${field('entIdDomains',L(['允许的邮箱域名','Allowed email domains']),(c.domains||[]).join(', '),'required')}
    <label><input id="entIdAuto" type="checkbox" ${c.auto_provision?'checked':''}> ${L(['允许新身份自动创建成员账号','Allow new identities to create member accounts'])}</label>
    <p class="sub">${L(['自动创建的账号只有成员权限', 'Auto-created accounts are members only'])}</p>
    ${field('entSamlAcs',L(['回调地址（ACS）','Assertion consumer service URL']),c.callback_url,'readonly data-nodirty')}
    ${field('entSamlMetadata',L(['应用元数据地址','Service provider metadata URL']),c.metadata_url,'readonly data-nodirty')}
  </form>`;
}
async function entSamlSave(){
  if(entBusy||!entIdentity||entIdentity.protocol!=='saml')return;
  const enabled=$('entIdEnabled').checked,sequence=entIdentitySeq;
  if(enabled&&!$('entIdentityForm').reportValidity())return;
  const body={action:'saml_save',confirm:true,revision:entIdentity.config.revision,enabled};let fingerprint='';
  if(enabled){Object.assign(body,{idp_issuer:$('entSamlIssuer').value.trim(),entry_point:$('entSamlEntry').value.trim(),entity_id:$('entSamlEntity').value.trim(),acs_url:$('entSamlAcs').value,idp_cert:$('entSamlCert').value.trim(),email_attribute:$('entSamlEmail').value.trim(),domains:$('entIdDomains').value.split(/[,，\s]+/).filter(Boolean),auto_provision:$('entIdAuto').checked});
    try{const pem=body.idp_cert.match(/^-----BEGIN CERTIFICATE-----([A-Za-z0-9+/=\r\n]+)-----END CERTIFICATE-----$/);if(!pem)throw Error();const der=Uint8Array.from(atob(pem[1].replace(/\s/g,'')),c=>c.charCodeAt(0));fingerprint=[...new Uint8Array(await crypto.subtle.digest('SHA-256',der))].map(x=>x.toString(16).padStart(2,'0')).join('');}catch{$('entIdentityError').textContent=L(['需填写有效的PEM签名证书','Enter a valid PEM signing certificate']);return;}
  }
  if(sequence!==entIdentitySeq||!$('drEnterprise').open)return;
  const msg=enabled?`${body.idp_issuer}\nSHA-256: ${fingerprint.match(/.{1,8}/g).join(' ')}\n${L(['将信任此证书签发的企业身份。现有SAML会话将失效。','Trust enterprise identities signed by this certificate. Existing SAML sessions will be revoked.'])}`:L(['关闭SAML后，现有SAML会话和待登录请求会失效','Disabling SAML revokes current SAML sessions and pending sign-ins']);
  if(await ask({input:false,danger:!enabled,title:L(['确认修改SAML身份设置？','Change SAML settings?']),msg,ok:L(['确认修改','Confirm change'])})===null||sequence!==entIdentitySeq||!$('drEnterprise').open)return;
  const intent=JSON.stringify(body);if(entIdentity.samlIntent!==intent){entIdentity.samlIntent=intent;entIdentity.samlRequest=tmCorpKey();}body.request_id=entIdentity.samlRequest;
  entBusy=true;entIdentityBusy(true);$('entIdentityError').textContent='';
  try{await postJ('/api/enterprise',body);if(sequence!==entIdentitySeq||!$('drEnterprise').open)return;drDirtySet.delete('drEnterprise');entBusy=false;await entIdentityOpen(entIdentity.users.page,'saml');}
  catch(e){if(sequence===entIdentitySeq&&$('entIdentityError'))$('entIdentityError').textContent=e.message;}
  finally{entBusy=false;entIdentityBusy(false);}
}
function entIdentityEntry() {
  const current = entState?.connections.find(c => c.selected && c.auth_state === 'active');
  if (current?.role === 'admin' && !current.needs_renewal) {
    const row = document.createElement('div'); row.className = 'it';
    put(row, `<button class="mini" onclick="entIdentityOpen()">${L(['统一身份设置','Single sign-on settings'])}</button>`); $('entConnections').append(row);
  }
}
function entIdentityBack() {
  entIdentitySeq++; entIdentity = null; put($('entIdentityPane'), '');
  $('entConnectPane').hidden = false; $('entConnectFoot').hidden = !$('entNew').open; $('entIdentityPane').hidden = true; $('entIdentityFoot').hidden = true;
}
function entIdentityEnabled(busy = false) {
  const enabled = $('entIdEnabled'); if (!enabled) return;
  for (const el of $('entIdentityForm').querySelectorAll('input,textarea,nt-select')) el.disabled = busy || (el !== enabled && !el.readOnly && !enabled.checked);
}
function entIdentityBusy(value) { for (const el of $('entIdentityPane').querySelectorAll('input,textarea,nt-select,button')) el.disabled = value; $('entIdentitySubmit').disabled = value; entIdentityEnabled(value); }
async function entIdentityOpen(page = 1, protocol = entIdentity?.protocol || 'oidc') {
  if (entBusy || entSso) return;
  const sequence = ++entIdentitySeq; entBusySet(true);
  try {
    const result = await postJ('/api/enterprise', {action:protocol==='saml'?'saml_info':'identity_info',page,size:20});
    if (sequence !== entIdentitySeq || !$('drEnterprise').open) return;
    entIdentity = {...result,protocol}; const c = result.config, users = protocol==='saml'?{...result.users,list:result.users.list.map(u=>({...u,sso_subject:u.saml_subject}))}:result.users;
    $('entConnectPane').hidden = true; $('entConnectFoot').hidden = true; $('entIdentityPane').hidden = false; $('entIdentityFoot').hidden = false;
    $('entIdentityFoot').querySelector('.mini').textContent = L(['返回连接','Back to connections']); $('entIdentitySubmit').textContent = L(['保存设置','Save settings']);
    $('entIdentityFoot').querySelector('.mini').onclick = () => drBack('drEnterprise', entIdentityBack);
    put($('entIdentityPane'), `<h3>${L(['统一身份设置','Single sign-on settings'])}</h3>${entIdentityModes(protocol)}${protocol==='saml'?entSamlForm(c):`<form id="entIdentityForm" class="lgf" novalidate onsubmit="event.preventDefault();entIdentitySave()">
      <label><input id="entIdEnabled" type="checkbox" ${c.enabled?'checked':''} onchange="entIdentityEnabled()"> ${L(['开启企业统一登录','Enable enterprise single sign-on'])}</label>
      <label>OIDC Issuer<input id="entIdIssuer" type="url" value="${esc(c.issuer)}" maxlength="2048"></label>
      <label>Client ID<input id="entIdClient" value="${esc(c.client_id)}" maxlength="512" autocomplete="off"></label>
      <label>${L(['客户端密钥','Client secret'])}<input id="entIdSecret" type="password" autocomplete="new-password" placeholder="${L(c.secret_set?['已设置，留空保留','Configured; leave empty to keep']:['未设置','Not configured'])}"></label>
      <label><input id="entIdClear" type="checkbox"> ${L(['清除已保存密钥（公共客户端）','Clear saved secret (public client)'])}</label>
      <label>${L(['允许的邮箱域名','Allowed email domains'])}<input id="entIdDomains" value="${esc(c.domains.join(', '))}" placeholder="example.com, example.org"></label>
      <label><input id="entIdAuto" type="checkbox" ${c.auto_provision?'checked':''}> ${L(['允许新身份自动创建成员账号','Allow new identities to create member accounts'])}</label>
      <p class="sub">${L(['自动创建的账号只有成员权限', 'Auto-created accounts are members only'])}</p>
      <label>${L(['回调地址','Callback URL'])}<input value="${esc(c.callback_url)}" readonly data-nodirty></label>
    </form>`}<p class="sub" id="entIdentityError" role="alert"></p><h3>${L(['成员身份绑定','Member identity bindings'])}</h3>
    <div class="mini-list">${users.list.map((u,i)=>`<div class="it"><div class="tt" translate="no">${esc(u.email)}</div><div class="mt">${L(({admin:['管理员','Administrator'],member:['成员','Member'],guest:['访客','Guest']})[u.role]||['未知角色','Unknown role'])} · ${L(u.state==='active'?['正常','Active']:['已停用','Disabled'])}</div><div class="mt" translate="no" style="overflow-wrap:anywhere">${esc(u.sso_subject || L(['尚未绑定','Not linked']))}</div><label>${L(protocol==='saml'?['身份主体 NameID','Identity subject (NameID)']:['身份主体 sub','Identity subject (sub)'])}<input id="entSubject${i}" value="${esc(u.sso_subject || '')}" maxlength="255" autocomplete="off"></label><div class="acts"><button class="mini" onclick="entIdentityLink(${i},false,this)">${L(['绑定身份','Link identity'])}</button>${u.sso_subject?`<button class="mini danger-t" onclick="entIdentityLink(${i},true,this)">${L(['解除绑定','Unlink identity'])}</button>`:''}</div></div>`).join('')}</div>
    <div class="acts"><button class="mini" ${users.page<=1?'disabled':''} onclick="entIdentityPage(${users.page-1})">${L(['上一页','Previous'])}</button><span class="sub">${users.page} · ${users.total} ${L(['位成员','members'])}</span><button class="mini" ${users.page*users.size>=users.total?'disabled':''} onclick="entIdentityPage(${users.page+1})">${L(['下一页','Next'])}</button></div>`);
    entIdentityEnabled(); drDirtySet.delete('drEnterprise');
  } catch(e) { if (sequence === entIdentitySeq && $('drEnterprise').open) { const target = $('entIdentityError') || $('entError'); target.textContent = e.message; } }
  finally { entBusySet(false); }
}
function entIdentityPage(page) { return drBack('drEnterprise', () => entIdentityOpen(page)); }
async function entIdentitySave() {
  if(entIdentity?.protocol==='saml')return entSamlSave();
  if (entBusy || !entIdentity) return;
  const enabled = $('entIdEnabled').checked, sequence = entIdentitySeq;
  if (enabled && !$('entIdentityForm').reportValidity()) return;
  if ((!enabled && entIdentity.config.enabled || $('entIdClear').checked) && await ask({input:false,danger:true,title:L(['确认修改统一身份？','Change single sign-on settings?']),msg:L(['现有统一登录会话将失效，密码登录保留','Existing single sign-on sessions will be revoked. Password sign-in remains available.']),ok:L(['确认修改','Confirm change'])}) === null) return;
  entBusy = true; entIdentityBusy(true); $('entIdentityError').textContent = '';
  try {
    await postJ('/api/enterprise',{action:'identity_save',confirm:true,revision:entIdentity.config.revision,enabled,issuer:$('entIdIssuer').value.trim(),client_id:$('entIdClient').value.trim(),client_secret:$('entIdSecret').value,clear_secret:$('entIdClear').checked,domains:$('entIdDomains').value.split(/[,，\s]+/).filter(Boolean),auto_provision:$('entIdAuto').checked});
    if (sequence !== entIdentitySeq || !$('drEnterprise').open) return;
    $('entIdSecret').value = ''; drDirtySet.delete('drEnterprise'); entBusy = false; await entIdentityOpen(entIdentity.users.page);
  } catch(e) { if (sequence === entIdentitySeq && $('entIdentityError')) $('entIdentityError').textContent = e.message; }
  finally { entBusy = false; entIdentityBusy(false); }
}
async function entIdentityLink(index, unlink, anchor) {
  if (entBusy || !entIdentity) return; const member = entIdentity.users.list[index], sequence = entIdentitySeq;
  const subject = unlink ? null : $('entSubject'+index).value.trim();
  if (!unlink && !subject) { $('entIdentityError').textContent = L(entIdentity.protocol==='saml'?['需填写身份主体 NameID','Enter an identity subject (NameID)']:['需填写身份主体 sub','Enter an identity subject']); return; }
  if (await askPop(anchor,{input:false,danger:unlink,title:L(unlink?['解除此成员的身份绑定？','Unlink this member’s identity?']:['绑定此成员的身份？','Link this member’s identity?']),msg:member.email,ok:L(unlink?['解除绑定','Unlink']:['确认绑定','Confirm link'])}) === null) return;
  if(sequence!==entIdentitySeq||!entIdentity||!$('drEnterprise').open)return;
  const body={action:entIdentity.protocol==='saml'?'saml_link':'identity_link',confirm:true,revision:entIdentity.config.revision,user:member.user,subject};
  if(entIdentity.protocol==='saml'){const intent=JSON.stringify(body);if(entIdentity.linkIntent!==intent){entIdentity.linkIntent=intent;entIdentity.linkRequest=tmCorpKey();}body.request_id=entIdentity.linkRequest;}
  entBusy = true; entIdentityBusy(true);
  try { await postJ('/api/enterprise',body); if (sequence !== entIdentitySeq || !$('drEnterprise').open) return; drDirtySet.delete('drEnterprise'); entBusy = false; await entIdentityOpen(entIdentity.users.page); }
  catch(e) { if (sequence === entIdentitySeq && $('entIdentityError')) $('entIdentityError').textContent = e.message; }
  finally { entBusy = false; entIdentityBusy(false); }
}
$('drEnterprise').addEventListener('close', entIdentityBack);
async function entChoose(action, namespace, anchor) {
  if (entBusy) return; entBusySet(true);
  try {
    const disconnect = action === 'disconnect';
    if (await askPop(anchor, {input:false, danger:disconnect, title:L(disconnect ? ['断开此企业连接？','Disconnect this enterprise connection?'] : ['切换团队服务？','Switch team service?']), msg:L(disconnect ? ['清理此身份的团队阅读副本并停止同步。个人原始数据保留。','Clear this identity’s team reading copies and stop syncing. Personal originals are retained.'] : ['重新加载团队项目与共享内容，个人原始数据保留。','Reload team projects and shared content. Personal originals are retained.']), ok:L(disconnect ? ['断开','Disconnect'] : ['切换','Switch'])}) === null) return;
    const result = await postJ('/api/enterprise', {action, namespace});
    if (disconnect && !result.remote_logout) { try { sessionStorage.setItem('entDisconnectNotice', 'remote-unconfirmed'); } catch {} }
    drDirtySet.delete('drEnterprise'); teamReload();
  } catch(e) { $('entError').textContent = e.message; if (!$('drEnterprise').open) toast('✗ ' + e.message); }
  finally { entBusySet(false); }
}
setTimeout(() => {
  try { if (sessionStorage.getItem('entDisconnectNotice')) { sessionStorage.removeItem('entDisconnectNotice'); toast(L(['本机已断开；服务端注销未确认', 'Disconnected locally; remote logout was not confirmed'])); } } catch {}
}, 500);
