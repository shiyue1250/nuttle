// 被点后标了进行中的元素（按钮、表格行、链接……）：请求都回来后逐个恢复（原来只恢复 button，点开关、链接引出的写请求让它们一直标着）
const nativeFetch = window.fetch.bind(window), busyEls = new Set();
let teamPageScope = null, teamPageGeneration = 0, teamBootstrapPending = null, teamReloading = false, teamNeedsReopen = false;
const tmCorpDrafts = new Map();
const tmCorpAttempts = new Map(), TM_CORP_ATTEMPTS_KEY='nuttle_corporate_attempts_v1';
try {for(const a of JSON.parse(sessionStorage.getItem(TM_CORP_ATTEMPTS_KEY)||'[]').slice(-128)){if(a&&/^[a-f0-9]{64}$/.test(a.namespace)&&/^[a-f0-9]{64}$/.test(a.request_id)&&/^[a-f0-9]{24}$/.test(a.team)&&/^[a-f0-9]{64}$/.test(a.fingerprint)&&typeof a.action==='string')tmCorpAttempts.set(a.namespace+'/'+a.team+'/'+a.action+'/'+(a.obj||''),a)}}catch{}
function tmCorpSaveAttempts(){try{sessionStorage.setItem(TM_CORP_ATTEMPTS_KEY,JSON.stringify([...tmCorpAttempts.values()].slice(-128)))}catch{}}
function tmCorpClearAttempt(key){for(const [k,a] of tmCorpAttempts)if(a.request_id===key)tmCorpAttempts.delete(k);tmCorpSaveAttempts()}
function resumeReset() {
  ndsModelLeave(true);
  ndsSuggestReset();
  ndsMiniReset();
  home=null;homeBusy=false;homeAt=0;
  ndsCapTerm='';
  dsReset();
  wfClose();
  dlgK.close();kpClear();++sampleSeq;pfRows=null;
  $('dlgKnCv').close();put($('knCvB'),'');++knCheckSeq;
  $('dlgFuChk').close();put($('fuChkB'),'');
  $('abilityPanel').close(); $('abilityContent').replaceChildren(); abilityCtx=null;
  sbCutClose();
  $('deliverySheet').close(); put($('dvPanel'),''); dvCurrent=null;
  pjWeekClose(false);
  $('catalogConnect').close(); $('followQ').value=''; $('followUnread').checked=false;
  prResetSelection(); ++thSeq; $('dlgThread').close();
  nw.all = false; nw.jobs = nw.jobKey = null;
  $('pcZoom').close();
  pcOrigin = pcReturning = null; ++pcRequest; ++pcPreviewRequest;
  resumeStack.length = 0; resumeImages.clear(); resumeData = resumePending = null; ++resumeSeq;
  $('resumeDialog').close(); resumeShow.query = ''; $('resumeQ').value='';$('resumeQ').oninput=null;$('resumeRows').replaceChildren();
  ndsActionReset();
  for (const id of ['asTx','bcIn']) if ($(id)) $(id).value = '';
  ses.imgs = []; bcAtt.length = 0; asRender.imageKey = asRender.dk = null;
  draftMedia.clear();
  for (const id of ['asAtt','bcAtt']) $(id)?.replaceChildren();
}
function teamReload() {
  tmDocClose(true);tmPersonFilter=null;
  mkReadReset();
  inReadReset();
  resumeReset();
  bmIdentityChanged();
  tsBindingReset();
  tmTransferReset();
  tmAdminReset();tmAccessReset();
  tmCorpDrafts.clear();
  tmCorpAttempts.clear();tmCorpSaveAttempts();
  teamPageGeneration++; ndsWelcomeRequested=false;reportClose();svcClose();svcWorkspaces.clear();meetClose();mdvClose();ffClose();ndsTeamRevoke();ndsClearRecords(); teamPageScope = null; teamBootstrapPending = null;
  teamNeedsReopen = true;
  if (!teamReloading) { teamReloading = true; setTimeout(() => location.reload(), 0); }
}
function teamAccountChanged() {
  mkReadReset();
  inReadReset();
  resumeReset();
  bmIdentityChanged();
  tmCorpDrafts.clear();
  tmCorpAttempts.clear();tmCorpSaveAttempts();
  // Preserve the existing personal paid-action login continuation. Only active team
  // views reload; other pages invalidate team state without discarding their work.
  if (view === 'tm' || (view === 'wk' && wkTm) || $('drTmSources').open) return teamReload();
  teamPageGeneration++; ndsWelcomeRequested=false;reportClose();svcClose();svcWorkspaces.clear();meetClose();mdvClose();ffClose();ndsTeamRevoke();ndsClearRecords(); teamPageScope = null; teamBootstrapPending = null;
  teamNeedsReopen = true;
  tm = null; tmCur = null; tmSel = null; tmObj = null; tmBusy = false; tmTodoList = [];
  tsScope = null; tsRead = null; tsScopeSeq++; tsReadSeq++;
  for (const id of ['tmBody','tsScopeBody','tsScopeFoot']) if ($(id)) put($(id), '');
  $('tmBody')?.removeAttribute('aria-busy');
}
function teamResponse(r, generation) {
  const check = () => { if (generation !== teamPageGeneration) throw new Error(L(['团队身份已改变，需刷新', 'Team identity changed; reload'])); };
  const clone = r.clone.bind(r); r.clone = () => teamResponse(clone(), generation);
  for (const key of ['json','text','blob','arrayBuffer','formData']) {
    const read = r[key].bind(r); r[key] = async () => { check(); const value = await read(); check(); return value; };
  }
  return r;
}
async function teamBootstrap(u = '/api/teams', o) {
  if (teamNeedsReopen) { teamReload(); throw new Error(L(['需重新打开团队操作', 'Reopen the team action'])); }
  const generation = teamPageGeneration, r = await nativeFetch(u, o);
  const value = await r.clone().json();
  if (generation !== teamPageGeneration) throw new Error(L(['团队身份已改变', 'Team identity changed']));
  if (!r.ok || !value.namespace || !Number.isSafeInteger(value.epoch)) throw new Error(oneLang(value.error) || L(['无法读取团队身份', 'Could not load team identity']));
  if (teamPageScope && (teamPageScope.namespace !== value.namespace || teamPageScope.epoch !== value.epoch)) { teamReload(); throw new Error(L(['团队身份已改变', 'Team identity changed'])); }
  const bootstrapped=!teamPageScope;
  teamPageScope = {namespace:value.namespace, epoch:value.epoch};
  if(bootstrapped)queueMicrotask(svcRail);
  if(bootstrapped&&view==='ov')queueMicrotask(nwRender);
  return teamResponse(r, generation);
}
async function teamScopeReady() {
  if (teamNeedsReopen) { teamReload(); throw new Error(L(['需重新打开团队操作', 'Reopen the team action'])); }
  if (!teamPageScope) {
    if (!teamBootstrapPending) teamBootstrapPending = teamBootstrap().finally(() => { teamBootstrapPending = null; });
    await teamBootstrapPending;
  }
  return teamPageScope;
}
const fetch0 = async (u, o) => {
  const url = new URL(u instanceof Request ? u.url : String(u), location.href), method = String(o?.method || (u instanceof Request ? u.method : 'GET')).toUpperCase();
  const local = url.origin === location.origin, team = local && (url.pathname === '/api/teams' || url.pathname.startsWith('/api/teams/'));
  if (team && url.pathname === '/api/teams' && method === 'GET') return teamBootstrap(u, o);
  let enterprise = false, enterpriseActivation = false;
  if (local && url.pathname === '/api/enterprise' && method === 'POST') { let body; try { body = JSON.parse(o?.body || '{}'); } catch {} enterprise = body?.action !== 'probe'; enterpriseActivation = ['login','select','public','disconnect','sso_confirm','email_confirm','saml_confirm'].includes(body?.action); }
  if (team || enterprise) {
    const scope = await teamScopeReady(), generation = teamPageGeneration, headers = new Headers(o?.headers || (u instanceof Request ? u.headers : undefined));
    headers.set('x-nuttle-team-namespace', scope.namespace); headers.set('x-nuttle-team-epoch', String(scope.epoch));
    const r = await nativeFetch(u, {...o, headers});
    if (generation !== teamPageGeneration) throw new Error(L(['团队身份已改变', 'Team identity changed']));
    if (r.status === 409) {
      const active = await nativeFetch('/api/teams').then(v => v.json()).catch(() => null);
      if (active && (active.namespace !== scope.namespace || active.epoch !== scope.epoch)) { teamReload(); throw new Error(L(['团队身份已改变，需重新操作', 'Team identity changed; try again'])); }
    }
    if (enterpriseActivation && r.ok) { inReadReset(); resumeReset(); tmCorpAttempts.clear();tmCorpSaveAttempts();teamPageGeneration++; ndsWelcomeRequested=false;reportClose();svcClose();svcWorkspaces.clear();meetClose();mdvClose();ffClose();ndsTeamRevoke();ndsClearRecords(); teamPageScope = null; teamNeedsReopen = true; return r; }
    return teamResponse(r, generation);
  }
  const r = await nativeFetch(u, o);
  if (local && method === 'POST' && /^\/api\/account\/(verify|logout|delete)$/.test(url.pathname) && r.ok) teamAccountChanged();
  return r;
};
window.fetch = (u, o) => {
  // 洞察预览是带参数的读，用 POST 只为传范围：不算写请求（不然它在路上时轮询的状态被丢掉、按钮被标进行中）；
  // 模型列表同理（POST 只为不把 Key 放进网址）
  // 开关、星标当帧已经翻过去了，不再标进行中
  const el = clickEl && !clickEl.matches('.fav, .track, .cap-pill') ? clickEl : null;
  if (el) { el.setAttribute('aria-busy', 'true'); busyEls.add(el); }
  if (!o?.method || o.method === 'GET') {
    if (!el) return fetch0(u, o);
    return fetch0(u, o).finally(() => setTimeout(() => writes || (el.removeAttribute('aria-busy'), busyEls.delete(el)), 50));
  }
  writes++; wseq++; wlast = Date.now();
  // 要用到服务器的功能：没登录回 401 {need_login}——弹登录，登录完把同一个请求再发一次（接着做刚才那一步）；取消就照原样返回
  const go = fetch0(u, o).then(async r => {
    if (r.status !== 401 || !(await r.clone().json().catch(() => null))?.need_login) return r;
    if (String(u).startsWith('/api/teams')) { await loginPop(); return r; }
    return await loginPop() ? fetch0(u, o) : r;
  });
  return go.finally(() => {
    writes--; wseq++;
    // 一次点击常是几个写请求接连发（先装再开），中间留 50ms 不恢复，免得闪
    clearTimeout(busyT);
    busyT = setTimeout(() => { if (!writes) { busyEls.forEach(b => b.removeAttribute('aria-busy')); busyEls.clear(); } }, 50);
  });
};

