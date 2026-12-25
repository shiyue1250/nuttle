function tmMemberRole(m) {
  const teamRole=L(m.role==='owner'?['团队所有者','Team owner']:['团队成员','Team member']);
  if(tm?.realm!=='enterprise')return L(m.role==='owner'?['所有者','Owner']:['成员','Member']);
  const role=m.enterprise_role||(m.user===tm.me?tm.enterprise_role:null);
  return teamRole+' · '+L(({admin:['企业管理员','Enterprise administrator'],member:['企业成员','Enterprise member'],guest:['访客 · 只读','Guest · read-only']})[role]||['企业角色未同步','Enterprise role unavailable']);
}
function tmMemberProjectCount(t,user) {
  return (t.projects||[]).filter(p=>p.readable&&(p.owner===user||(p.members||[]).some(m=>(typeof m==='number'?m:m?.user)===user))).length;
}
let tmMemberState=null;
function tmMemberReset(){tmMemberState=null;const d=$('drTmMember');if(d?.open)d.close();put($('tmMemberBody'),'');put($('tmMemberFoot'),'');}
$('drTmMember').addEventListener('close',()=>{if($('drTmMember').open)return;tmMemberState=null;put($('tmMemberBody'),'');put($('tmMemberFoot'),'');});
function tmMemberLive(s){return !!s&&tmMemberState===s&&tm?.realm==='enterprise'&&tm.namespace===s.namespace&&teamPageGeneration===s.generation&&!teamNeedsReopen&&view==='tm'&&tmCur===s.team&&tmTeam()?.members?.some(m=>m.user===s.user&&m.left==null);}
function tmMemberOpen(user,mode='permissions'){
  const t=tmTeam();if(tm?.realm!=='enterprise'||!t||!t.members.some(m=>m.user===user&&m.left==null))return;
  tmMemberState={team:t.id,user,mode,namespace:tm.namespace,generation:teamPageGeneration};tmMemberRender();drOpen('drTmMember');
}
function tmMemberPermissions(project,member){
  const target=(project.members||[]).find(x=>(typeof x==='number'?x:x.user)===member.user),read=!!target,role=member.enterprise_role,known=['admin','member','guest'].includes(role),expired=tm.enterprise_request_writable===false,archived=project.authority==='enterprise'&&['archived','unassigned'].includes(project.enterprise?.state);
  const corporateDenied=project.authority==='enterprise'&&['admin','member'].includes(tm.enterprise_role)&&tm.corporate_writable===false,corporateUnknown=project.authority==='enterprise'&&tm.enterprise_role==='guest'&&tm.corporate_writable===false;
  const writable=!read||role==='guest'||expired||archived||corporateDenied?false:corporateUnknown?null:target?.writable===0?false:target?.writable===1||known?true:null;
  const status=value=>value===true?L(['已允许','Allowed']):value===false?L(['未允许','Not allowed']):L(['待读取','Not yet known']);
  const row=(label,value)=>`<div class="set-row"><span>${L(label)}</span><span class="sub">${esc(value)}</span></div>`;
  return `${row(['阅读项目 / 共享消息','Read project / shared messages'],read?L(['项目已授权 · 群聊按来源范围','Project allowed · chats follow source scope']):status(false))}${row(['更新事项、交回结果','Update items and hand back'],status(writable))}${row(['管理项目成员','Manage project members'],status(project.owner===member.user&&read?writable:false))}${row(['下载共享附件','Download shared attachments'],L(['按来源受众及附件类型授权','Controlled by source audience and media types']))}`;
}
async function tmMemberScope(obj){
  const s=tmMemberState;if(!tmMemberLive(s)||!tmTeam()?.projects?.some(p=>p.obj===obj&&p.readable))return;
  const team=s.team,namespace=s.namespace,generation=s.generation;tmMemberReset();
  if(tm?.namespace===namespace&&teamPageGeneration===generation&&!teamNeedsReopen)await tsScopeOpen({team,obj});
}
function tmMemberRender(){
  const s=tmMemberState;if(!tmMemberLive(s)){if(s)tmMemberReset();return;}
  const t=tmTeam(),m=t.members.find(m=>m.user===s.user),projects=(t.projects||[]).filter(p=>p.readable&&(p.owner===s.user||(p.members||[]).some(x=>(typeof x==='number'?x:x?.user)===s.user))),handoff=s.mode==='handoff';
  $('tmMemberTitle').textContent=m.nick+' · '+L(handoff?['移交与离开','Handoff and departure']:['权限与项目','Permissions and projects']);
  const rows=projects.map(p=>`<div class="mini-list"><div class="set-row"><span><b translate="no">${esc(p.title)}</b><small class="sub">${L(p.owner===s.user?['项目负责人','Project lead']:['项目参与人','Project participant'])} · ${L(p.authority==='enterprise'?['企业项目','Corporate project']:['个人共享项目','Personal shared project'])}</small></span><button class="mini" onclick="tmMemberProject(${jsq(p.obj)})">${L(['查看项目','View project'])}</button><button class="mini" onclick="tmMemberScope(${jsq(p.obj)})">${L(['共享消息与附件','Messages and attachments'])}</button></div>${tmMemberPermissions(p,m)}</div>`).join('');
  put($('tmMemberBody'),`<p>${tmMemberRole(m)} ${tmTip(['企业角色决定账号可执行的操作；项目负责人设置参与人。群消息和附件由来源人另行授权，管理员不能代为开放私人来源。','The enterprise role determines account capabilities; project leads manage participants. Source owners separately authorize chat messages and attachments. Administrators cannot open private sources for others.'])}</p>${handoff?`<p role="status">${L(['先由当前负责人发起移交，再由接收人确认，最后返回成员列表移除或离开。确认接收前，原负责人继续负责。','The current lead sends a handoff, the recipient accepts, then the member can be removed or leave. Until acceptance, the original lead remains responsible.'])}</p>`:''}<h3>${L(['当前可见项目','Currently visible projects'])} ${tmTip(['只列出你获准查看的项目。项目负责人由项目归属决定；企业角色在账号管理中调整。许可到期时，所有项目更新统一只读。最终移除前，服务端还会检查其余企业项目是否已移交。','Only projects you are authorized to view appear here. Project ownership determines the lead; enterprise account management sets the role. Expired licenses make all project updates read-only. Before removal, the server also checks that other corporate projects have been handed off.'])}</h3>${rows||`<p class="sub">${L(['当前没有可查看的参与项目','No participating projects are currently available to view'])}</p>`}`);
  put($('tmMemberFoot'),`${tm.enterprise_role==='admin'?`<button class="mini" onclick="tmMemberAccounts()">${L(['管理企业账号','Manage enterprise accounts'])}</button>`:''}`);
}
function tmMemberAccounts(){const s=tmMemberState;if(!tmMemberLive(s)||tm.enterprise_role!=='admin')return;const scope={team:s.team,user:s.user};tmMemberReset();tmAdminOpen('users',scope);}
async function tmMemberProject(obj){
  const s=tmMemberState,t=tmTeam(),p=t?.projects?.find(p=>p.obj===obj&&p.readable);if(!tmMemberLive(s)||!p)return;
  tmMemberReset();tmTab='pj';tmSel=obj;const loaded=await tmRender();
  if(!loaded||tmObj?.meta!==loaded.meta||tm?.namespace!==s.namespace||teamPageGeneration!==s.generation||teamNeedsReopen||tmCur!==s.team||tmSel!==obj||tmObj?.team!==s.team||tmObj.meta?.obj!==obj)return;
  const o=tmObj,m=o.meta,participant=(m.members||[]).find(x=>x.user===o.me);if(m.authority!=='enterprise'||!tm.corporate_writable||m.enterprise?.state==='archived'||!participant||participant.writable===0)return;
  if(s.mode==='handoff'&&m.owner===o.me)return tmCorpAction('handoff');
  if(s.mode==='handoff'&&m.enterprise?.handoff_to===o.me)return tmCorpAction('handoff_accept');
  if(s.mode==='permissions'&&m.owner===o.me)return tmCorpAction('members');
  if(s.mode==='handoff')toast(L(['由当前负责人发起移交，并由接收人确认','Ask the current lead to send a handoff and the recipient to accept it']));
}
function tmMemberNeedsHandoff(t,user){return (t.projects||[]).some(p=>[p,...(p.parts||[])].some(x=>x.authority==='enterprise'&&x.owner===user));}
function tmRender() {
  if (view !== 'tm') return;
  if(tmTab!=='lib'||!tmTeam()||!tm?.signed_in)ndsTeamRevoke();
  if(tmDocDraft&&!tmDocCurrent(tmDocDraft))tmDocClose(true);
  if(tmTab!=='lib'){tmLibraryViewState=null;$('drTmLibraryRead')?.close();}
  if(tmTab!=='pj'){tmMaterialViewState=null;$('drTmMaterialRead')?.close();tmItemState=null;$('drTmItem')?.close();}
  if(tmMemberState)tmMemberRender();
  const t = tmTeam(), hd = $('tmHd'), el = $('tmBody');
  if (t) tmCur = t.id;
  svcRail();
  const owner = t?.role === 'owner', ps = t?.projects || [], lib = t?.library || [];
  // 任务 133①：囤囤鼠账号下团队页不再放一份项目界面，项目在「项目」页的同一个看板里推进；企业空间没有项目页，照旧
  const pjTab = tm?.realm === 'enterprise';
  if (!pjTab && tmTab === 'pj') { const p = ps.find(p => p.obj === tmSel && p.readable); if (p) return tmOpenProject(t.id, p.obj); tmTab = 'lib'; }
  // 囤囤鼠账号下团队页是一页（团队项目、成员、通用资料），不分页签；成员页签的入口也落到这里
  if (!pjTab && tmTab === 'mem') tmTab = 'lib';
  // 团队名就是切换入口：这个身份下的各个团队 + 其它身份（囤囤鼠账号 / 已保存的企业连接）。原来换身份要进 设置 → 账号 → 企业服务 → 设置 → 切换
  const others = pjTab && entState ? [
    ...(tm?.realm === 'enterprise' ? [[`entChoose('public',null,null)`, L(['囤囤鼠账号', 'Nuttle account']), entState.public?.email || L(['未登录', 'Signed out'])]] : []),
    ...(entState.connections || []).filter(c => !c.selected && c.auth_state === 'active').map(c => [`entChoose('select',${jsq(c.namespace_id)},null)`, L(['企业服务', 'Enterprise service']), c.email])] : [];
  const sw = (tm?.teams || []).length > 1 || others.length || (t && !pjTab)
    ? `<details class="more tm-pick" onclick="event.stopPropagation()"><summary translate="no" aria-label="${L(['切换团队或身份', 'Switch team or identity'])}">${esc(t?.name || L(['团队', 'Teams']))}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">`
      + (tm?.teams || []).map(x => `<button class="ghost${x.id === t?.id ? ' act' : ''}" translate="no" onclick="tmCur=${jsq(x.id)};tmSel=null;tmRender()">${esc(x.name)}</button>`).join('')
      + (!pjTab ? `<hr class="wk-hr"><button class="ghost" onclick="tmNew(this.closest('details'))">${L(['新建团队…', 'New team…'])}</button>` : '')
      + (others.length ? `<div class="sep">${L(['换一个身份', 'Switch identity'])}</div>` + others.map(([act, n, who]) => `<button class="ghost" onclick="${act}"><span>${n}<small translate="no">${esc(who)}</small></span></button>`).join('') : '')
      + `</div></details>`
    : t ? `<span class="tm-name" translate="no">${esc(t.name)}</span>` : '';
  const seg = t && pjTab ? `<div class="seg-pill tm-seg" role="tablist">${[...(pjTab ? [['pj', L(['项目', 'Projects']), ps.length]] : []), ['lib', L(['资料', 'Library']), ndsTeamReadable(t).length], ['mem', L(['成员', 'Members']), `${t.seats.used}/${t.seats.free}`]]
    .map(([k, n, c]) => `<button role="tab" aria-selected="${tmTab === k}" class="${tmTab === k ? 'act' : ''}" onclick="tmTab='${k}';tmSel=null;tmRender()">${n}<small>${tm.err && c === 0 ? '—' : c}</small></button>`).join('')}</div>` : '';
  // 真正为空时中间的空状态已给出同样的入口，顶部不再重复；读取失败的空页面没有中间入口，顶部照留（UX-G09）
  const blank = t && !tm.err && (tmTab === 'pj' ? !ps.length : tmTab === 'lib' && !lib.length);
  const act = !t || blank || (tm?.realm==='enterprise'&&!tm.enterprise_writable) ? '' : tmTab === 'pj' ? dropMenu(L(['＋ 共享项目', '+ Share a project']), `<button class="ghost" onclick="tmNewProject(this.closest('details'))">${L(['新建项目…', 'New project…'])}</button><button class="ghost" onclick="tmShareProject(this.closest('details'))">${L(['共享一个项目…', 'Share a project…'])}</button>`)
    : tmTab === 'lib' ? ''
    : owner ? `<button class="btn-ok" onclick="tmInvite(this)">${ndsIcon('add')}${L(['邀请成员', 'Invite'])}</button>` : '';
  const ent=tm?.realm==='enterprise',nTransfer=t?.transfers?.length||0,nRecover=t?.recoveries?.length||0;
  const confirmTools=(t?`<button class="ghost" onclick="tmAccessOpen(${jsq(t.id)})">${L(['访问申请','Access requests'])}</button>`:'')
    +(ent&&t?`<button class="ghost" onclick="tmTransferOpen(${jsq(t.id)})">${L(['归属确认','Ownership'])}${nTransfer?' · '+nTransfer:''}</button>`:'')
    +(ent&&tm.signed_in?`<button class="ghost" onclick="tmAdminOpen('inbox')">${L(['接管确认','Recovery requests'])}${nRecover?' · '+nRecover:''}</button>`:'');
  const teamTools=(ent&&t&&(tm.enterprise_role==='admin'||t.role==='owner')?`<button class="ghost" onclick="tmCorpGovernance(this)">${L(['资产交接','Asset handoff'])}</button>`:'')
    +(tmCorpRecords().some(x=>x.team_id===t?.id)?`<button class="ghost" onclick="tmCorpPending(this)">${L(['操作记录','Operations'])}</button>`:'');
  const waiting=nTransfer+nRecover&&ent&&tm?.signed_in&&confirmTools?dropMenu(L(['待我确认','Awaiting me'])+' '+(nTransfer+nRecover),confirmTools):'';
  const menuConfirm=waiting?'':confirmTools;
  const studio=t&&tm?.signed_in&&!ent&&tmTab==='lib';
  const actions=studio?`<button class="ghost-pill" type="button" id="tmScopeLink" onclick="tmStudioScope()">${ndsIcon('users')}${W('共享范围','Sharing scope')}</button>
    ${ndsTeamTab==='members'&&owner?`<button class="btn-ok" type="button" onclick="tmInvite(this)">${ndsIcon('add')}${W('邀请成员','Invite member')}</button>`:
    ndsTeamTab==='projects'?`<button class="btn-ok" type="button" onclick="tmNewProject(this)">${ndsIcon('add')}${W('新建项目','New project')}</button>`:
    `<button class="btn-ok" id="tmDocNew" type="button" onclick="tmEditMaterial()">${ndsIcon('add')}${W('新建资料','New material')}</button>`}`:'';
  const shareMenu=studio&&tmMaterialWritable()?(ndsTeamTab==='projects'?`<button class="ghost" onclick="tmShareProject(this.closest('details'))">${L(['共享一个项目…','Share a project…'])}</button>`:tmLibActs(t,false))+'<hr class="wk-hr">':'';
  put(hd, `<div class="sub-hd-l"><h2 class="sub-title">${L(ent?['企业','Company']:['团队','Team'])}</h2>${sw}${seg}</div><div class="sub-hd-r">${tm?.realm==='enterprise'&&tm.enterprise_role==='admin'?`<button class="ghost-pill" onclick="tmAdminOpen()">${L(['企业管理','Enterprise management'])}</button>`:''}${waiting.replace('<details class="more"', '<details class="more tm-warn-m"')}${actions}${act.replace('<details class="more"', '<details class="more tm-pri"')}`
    + (tm?.signed_in ? wkMore(shareMenu + menuConfirm + (teamTools?`${menuConfirm?'<hr class="wk-hr">':''}${teamTools}`:'') + (menuConfirm||teamTools?'<hr class="wk-hr">':'')
      + (t ? `<button class="ghost" onclick="tmNick(this.closest('details'))">${L(['改昵称…', 'Nickname…'])}</button>` : '')
      + (pjTab || !t ? `<button class="ghost" onclick="tmNew(this.closest('details'))">${L(['新建团队…', 'New team…'])}</button>` : '')
      + (pjTab ? `<button class="ghost" onclick="entOpen()">${L(['企业服务…','Enterprise service…'])}</button>` : '')
      + (t ? `<hr class="wk-hr"><button class="ghost danger-t" onclick="tmLeave(this.closest('details'))">${L(['离开团队…', 'Leave team…'])}</button>` : '')) : '') + '</div>');
  const empty = (h, p, acts) => `<div class="nds-team-empty"><div class="nds-empty">${ndsIcon('users')}<strong>${h}</strong>${p ? `<span>${p}</span>` : ''}${acts ? `<div class="acts">${acts}</div>` : ''}</div></div>`;
  if (!tm) return put(el, empty(L(['读不出团队信息', 'Could not load teams'])));
  const identityError = LANG === 'en' && tm.identity_error === '团队身份尚未恢复，请重新选择个人或企业服务'
    ? 'Choose a personal or enterprise service again to restore team access.' : tm.identity_error;
  if (!tm.signed_in) return put(el, empty(L(['登录后使用团队', 'Sign in to use teams']), tm.identity_error ? esc(identityError) : L(['和同事共享项目与知识，端到端加密', 'Share projects and topics with colleagues, end-to-end encrypted']), `<button class="btn-ok" onclick="${tm.realm === 'enterprise' || tm.identity_error ? 'entOpen()' : 'loginPop()'}">${L(tm.realm === 'enterprise' || tm.identity_error ? ['连接设置', 'Connection settings'] : ['登录', 'Sign in'])}</button>`));
  // 读取失败：有本机数据就照常显示并提示；没有就说读取失败，不冒充「暂无」
  const warn = tm.err ? `<p class="tm-warn" role="status">${L(['最新读取失败，显示的是本机已有的数据', 'Could not refresh; showing what is on this computer'])} <button type="button" class="nds-link" onclick="tmLoad()">${L(['重试 ›', 'Retry ›'])}</button></p>` : '';
  const fail = what => empty(L([`无法读取团队${what[0]}`, `Could not load team ${what[1]}`]), L(['网络请求失败，团队内容未加载。本机数据不受影响。', 'The request failed, so team content is not loaded. Data on this computer is unaffected.']) + `<br><small class="mute" translate="no">${esc(tm.err)}</small>`, `<button class="btn-ok" onclick="tmLoad()">${L(['重试', 'Retry'])}</button>`);
  const av = n => `<span class="fl-av" style="--h:${flHue(n || '')}" aria-hidden="true" translate="no">${esc(flInit(n || ''))}</span>`;
  const inv = (tm.invites || []).length ? `<div class="card tm-card tm-inv"><div class="wk-roles">${tm.invites.map(i => `<div class="wk-role">${av(i.inviter_nick)}<span class="nm"><b translate="no">${L([`${esc(i.inviter_nick)} 邀请你加入「${esc(i.team_name)}」`, `${esc(i.inviter_nick)} invited you to “${esc(i.team_name)}”`])}</b></span>`
    + `<button class="mini" onclick="tmRespond(${jsq(i.id)},false)">${L(['不加入', 'Decline'])}</button><button class="mini pri" onclick="tmRespond(${jsq(i.id)},true)">${L(['加入', 'Join'])}</button></div>`).join('')}</div></div>` : '';
  if (!t && tm.err) return put(el, inv + fail(['', 's']));
  if (!t) return put(el, warn + inv + empty(L(['暂无团队', 'No team yet']), L(['和同事共享项目与知识，端到端加密，免费 3 人', 'Share projects and topics with colleagues — end-to-end encrypted, free for 3']), `<button class="btn-ok" onclick="tmNew(this)">${L(['新建团队', 'New team'])}</button>`));
  const wait = t.keyed === false && (ps.some(p=>p.authority!=='enterprise')||lib.length) ? `<p class="tm-warn">${L(['等其他成员的电脑上线后才看得到内容', 'Content shows once another member’s computer is online'])}</p>` : '';
  // 成员行：企业的成员页签和囤囤鼠账号的团队概览共用
  const on = t.members.filter(m => m.left == null), gone = t.members.filter(m => m.left != null);
    const rows = on.map(m => `<div class="wk-role">${av(m.nick)}<span class="nm"><b translate="no">${esc(m.nick)}${m.user === tm.me ? `<small class="tm-me">${L(['我', 'me'])}</small>` : ''}</b>`
      + `<i>${tmMemberRole(m)} · ${L([`${wkDay(m.joined)} 加入`, `joined ${wkDay(m.joined)}`])}${m.new_device ? ` · <b class="tm-dev" title="${L(['不是本人加的电脑就要问一问', 'Ask them if they did not add a computer'])}">${L([`${wkDay(m.new_device)} 登记了新电脑`, `new computer ${wkDay(m.new_device)}`])}</b>` : ''}</i></span>`
      + (tm.realm==='enterprise'?`<span class="sub" title="${L(['只统计你当前可以查看的项目，不包含无权查看的项目','Only projects you can currently view are counted'])}">${L([`可见项目 ${tmMemberProjectCount(t,m.user)}`,`${tmMemberProjectCount(t,m.user)} visible projects`])}</span>`:'')
      + (tm.realm==='enterprise'?`<button class="mini" onclick="tmMemberOpen(${m.user})">${L(['权限与项目','Permissions and projects'])}</button>`:'')
      + (owner && m.user !== tm.me ? wkMore(`<button class="ghost" onclick="tmTransfer(${m.user},this.closest('details'))">${L(['转让所有者…', 'Make owner…'])}</button><button class="ghost danger-t" onclick="tmRemove(${m.user},this.closest('details'))">${L(['移出团队…', 'Remove…'])}</button>`) : '') + '</div>').join('')
      + (t.invited || []).map(i => `<div class="wk-role">${av(i.email)}<span class="nm"><b translate="no">${esc(i.email)}</b><i>${L(['邀请中', 'Invited'])} · ${fmtAgo(i.created)}</i></span>`
        + (owner ? `<button class="mini" onclick="tmAct({revoke:{team:${jsq(t.id)},invite:${jsq(i.id)}}},L(['已撤销邀请','Invite revoked']))">${L(['撤销', 'Revoke'])}</button>` : '') + '</div>').join('');
    const left = gone.length ? `<details class="tm-left"><summary>${L([`已离开 ${gone.length}`, `Left ${gone.length}`])}</summary><div class="wk-roles">${gone.map(m => `<div class="wk-role tm-gone">${av(m.nick)}<span class="nm"><b translate="no">${esc(m.nick)}</b><i>${L([`${wkDay(m.left)} 离开`, `left ${wkDay(m.left)}`])}</i></span></div>`).join('')}</div></details>` : '';
  const memRows = rows + left;
  if (tmTab === 'mem') {
    const full = tm.realm==='enterprise'?`<p class="tm-foot">${L([`本团队现有 ${on.length} 人 · 企业许可人数上限 ${Number.isSafeInteger(t.seats.free)?t.seats.free:'—'}`,`${on.length} current team members · enterprise licensed member limit ${Number.isSafeInteger(t.seats.free)?t.seats.free:'—'}`])}</p>`:t.seats.used >= t.seats.free ? `<p class="tm-foot">${L([`免费名额已满（${t.seats.free} 人，含所有者）`, `All ${t.seats.free} free seats are used (owner included)`])}</p>` : '';
    return put(el, warn + inv + wait + `<div class="lk-pg tm-mem"><div class="wk-roles">${rows}</div>${left}${full}</div>`);
  }
  const list = tmTab === 'pj' ? ps : lib;
  if (!list.length && tm.err && tmTab!=='lib') return put(el, inv + fail(tmTab === 'pj' ? ['项目', 'projects'] : ['资料', 'library']));
  if (!list.length && tmTab!=='lib') return put(el, warn + inv + wait + (tmTab === 'pj'
    ? empty(L(['暂无项目', 'No projects yet']), tm.realm==='enterprise'&&!tm.enterprise_writable?'':L(['新建一个，或把已有项目共享进来', 'Create one, or share one of your projects']), tm.realm==='enterprise'&&!tm.enterprise_writable?'':`<button class="btn-ok" onclick="tmNewProject(this)">${L(['新建项目', 'New project'])}</button><button class="ghost-pill" onclick="tmShareProject(this)">${L(['共享一个项目…', 'Share a project…'])}</button>`)
    : empty(L(['暂无资料', 'Library is empty']), L(['共享知识主题、收藏或关注清单，全队可见', 'Share a topic, saved items or a follow list with the whole team']), tmLibActs(t, true))));
  const readable = list.filter(o => o.readable);
  if (!list.some(o => o.obj === tmSel && o.readable)) tmSel = readable[0]?.obj ?? null;
  if(tmTab==='lib'){
    tmLibraryScope(t);tmDetailSequence++;tmSel=null;tmObj=null;
    // 囤囤鼠账号：团队页只管团队这层——团队项目、成员、通用资料（跨项目共用）
    if(!pjTab){
      tmStudioMount(t,warn+inv+wait);
      return;
    }
    if(!$('tmLibraryRows')||!$('tmLibraryFooter')||el.dataset.scope!==tmLibrary.scope){
      el._h=null;el.dataset.scope=tmLibrary.scope;
      put(el,`<div id="tmLibraryStatus">${warn+inv+wait}</div><div class="tm-library-shell">${tmLibraryToolbar(t)}<div id="tmLibraryRows"></div><footer id="tmLibraryFooter" class="tm-work-footer"></footer></div>`);
    }else{put($('tmLibraryStatus'),warn+inv+wait);const selected=$('tmLibraryKind').value,readable=ndsTeamReadable(t);put($('tmLibraryKind'),tmLibraryKinds().map(([kind,label])=>`<option value="${kind}"${selected===kind?' selected':''}>${label} · ${readable.filter(o=>!kind||o.kind===kind).length}</option>`).join(''));}
    tmLibraryRefresh(t);return;
  }
  const row = o => o.readable
    ? `<button type="button" class="team-row" aria-current="${o.obj === tmSel}" onclick="tmSel=${jsq(o.obj)};tmRender()"><span translate="no"><b>${esc(o.title || L(['（等待钥匙）', '(waiting for key)']))}</b><small>${L([`负责人 ${tmWho(o.owner_nick, o.owner_left)} · ${o.members.length} 人`, `Lead ${tmWho(o.owner_nick, o.owner_left)} · ${o.members.length}`]) + (o.pending ? L([` · ${o.pending} 条等确认`, ` · ${o.pending} pending`]) : '')}</small></span></button>`
    // 所有者看到的别人的私密项目：只有名字、负责人、人数（分享时提示过分享人），点不开
    : `<div class="team-row off" title="${L(['仅参与者可见：所有者只看到名字、负责人和人数', 'Participants only: the owner sees just the name, lead and head count'])}"><span translate="no"><b>${esc(o.title)}</b><small>${L([`私密 · 负责人 ${tmWho(o.owner_nick, o.owner_left)} · ${o.count} 人`, `Private · lead ${tmWho(o.owner_nick, o.owner_left)} · ${o.count}`])}</small></span></div>`;
  put(el, warn + inv + wait + `<section class="tm-two"><div class="team-list">${list.map(row).join('')}</div>`
    + `<div class="tm-project-shell"><div id="tmMain">${tmSel ? tmLoadingState(['正在读取项目…','Loading project…']) : dsNone('lock', L(['暂无可查看的项目', 'No project to show']))}</div></div></section>`);
  if (tmSel) return tmDetail(t.id, tmSel);
}
function tmSelectProject(team,obj){
  if(view!=='tm'||tmTab!=='pj'||tmCur!==team||!tmTeam()?.projects.some(p=>p.obj===obj&&p.readable))return;
  tsReadSeq++;tsReleaseMedia();tmSel=obj;tmObj=null;return tmRender();
}
function tmProjectHeading(title,team,obj){
  const projects=view==='tm'&&tmTab==='pj'&&tmCur===team?tmTeam()?.projects||[]:[];
  if(projects.length<2)return `<h2 translate="no">${esc(title)}</h2>`;
  return `<details class="more wk-tt tm-project-switch"><summary aria-label="${L(['切换项目','Switch project'])}"><h2 translate="no">${esc(title)}</h2><i aria-hidden="true">▾</i></summary><div class="more-pop">${projects.map(p=>`<button class="ghost" data-project="${esc(p.obj)}" ${p.readable?`onclick="tmSelectProject(${jsq(team)},${jsq(p.obj)})"`:'disabled'} ${p.obj===obj?'aria-current="true"':''}><b translate="no">${p.readable?'':L(['（私密）','(Private) '])}${esc(p.title||L(['等待钥匙','Waiting for key']))}</b><span class="sub" translate="no">${L([`负责人 ${tmWho(p.owner_nick,p.owner_left)}`,`Lead ${tmWho(p.owner_nick,p.owner_left)}`])}</span></button>`).join('')}</div></details>`;
}
let tmCitationPending=null,tmDetailSequence=0;
async function tmDetail(team, obj) {
  const namespace=tm?.namespace,generation=teamPageGeneration,seq=++tmDetailSequence;
  const o = await fetch(`/api/teams/object?team=${encodeURIComponent(team)}&obj=${encodeURIComponent(obj)}`).then(r => r.ok ? r.json() : null).catch(() => null);
  if (seq!==tmDetailSequence||view !== 'tm' || tmCur!==team || tmSel !== obj || !$('tmMain')||namespace!==tm?.namespace||generation!==teamPageGeneration) return;
  if(tmMaterialViewState&&(tmMaterialViewState.team!==team||tmMaterialViewState.obj!==obj||tmMaterialViewState.namespace!==namespace)){tmMaterialViewState=null;$('drTmMaterialRead')?.close();}
  if(tmItemState&& (tmItemState.team!==team||tmItemState.obj!==obj||tmItemState.namespace!==namespace)){$('drTmItem')?.close();tmItemState=null;}
  const draw = { project: tmProjectHtml, topic: tmTopicHtml, favs: tmFavsHtml, follows: tmFollowsHtml }[o?.meta?.kind] || tmTopicHtml;
  put($('tmMain'), !o ? `<div class="kb-hd tm-project-hd">${tmProjectHeading(tmTeam()?.projects.find(p=>p.obj===obj)?.title||L(['项目','Project']),team,obj)}</div><p class="sub">${L(['该共享不存在，或你没有访问权限','This share is unavailable or you do not have access'])}</p><button class="mini" onclick="tmAccessOpen(${jsq(team)},${jsq(obj)})">${L(['申请访问','Request access'])}</button>` : draw(o));
  if(o?.meta?.kind==='project'){tmPublishedLoad(o);if(tmItemState&&tmItemState.obj===obj&&tmItemState.team===team&&tmItemState.namespace===namespace&&$('drTmItem')?.open)tmItemOpen(tmItemState.itemObj,tmItemState.item);const priorTab=tmProjectTabState;if(priorTab.namespace===namespace&&priorTab.team===team&&priorTab.obj===obj&&priorTab.tab!=='work')tsProjectTab(priorTab.tab);const c=tmCitationPending;if(c?.namespace===namespace&&c.generation===generation&&c.team===team&&c.project===obj){tmCitationPending=null;tsProjectTab('chats',c.source,c.sourceObject);}}
  return o;
}
// 详情页头的 ⋯：我本机共享出去的能在本机打开、改参与人；参与人（不是负责人）能把自己的在做并进来、把并进来的移出；负责人或团队所有者取消共享
function tmMineMenu(o, kind, extra = '') {
  if(o.meta.scope_project&&tm?.realm==='enterprise'&&!tm.enterprise_writable)return extra?wkMore(extra):'';
  if (o.meta.authority==='enterprise') {
    const m=o.meta,can=tm.corporate_writable&&m.enterprise?.state!=='archived'&&(m.members||[]).find(x=>x.user===o.me)?.writable!==0;
    if(!can)return extra?wkMore(extra):'';
    const button=(action,label)=>`<button class="ghost" onclick="tmCorpAction('${action}',this.closest('details'))">${L(label||TM_CORP_ACTIONS[action])}</button>`;
    let h=button('item_add');
    if(m.owner===o.me)h+=button('edit')+button('members')+button('handoff')+button('archive');
    if(m.enterprise?.handoff_to===o.me)h+=button('handoff_accept');
    if(m.enterprise?.handoff_to&&(m.owner===o.me||m.enterprise.handoff_to===o.me))h+=button('handoff_cancel');
    return wkMore(h+(h&&extra?'<hr class="wk-hr">':'')+extra);
  }
  const src = Object.keys(tm?.shares || {}).find(k => tm.shares[k].obj === o.meta.obj), id = src ? +src.split(':')[1].split('@')[0] : 0;
  let h = '';
  if (src && kind === 'project') h += `<button class="ghost" onclick="wkGo(${id})">${L(['打开我的项目', 'Open my project'])}</button><button class="ghost" onclick="tmShare('project',${id},this.closest('details'))">${L(['改参与人…', 'Change people…'])}</button>`;
  if (src && kind === 'topic') h += `<button class="ghost" onclick="kbSel=${id};kbPg=null;tab('kb')">${L(['打开我的知识主题', 'Open my topic'])}</button>`;
  if(src&&kind==='project'&&o.meta.mine&&tm.realm==='enterprise'&&tm.corporate_writable)h+=`<button class="ghost" onclick="tmCorpAction('convert',this.closest('details'))">${L(TM_CORP_ACTIONS.convert)}…</button>`;
  if (kind === 'project' && !o.meta.mine) h += `<button class="ghost" onclick="tmJoinPart(${jsq(o.team)},${jsq(o.meta.obj)},this.closest('details'))">${L(['把我的项目并进来…', 'Add one of my projects…'])}</button>`;
  for (const p of (o.data?.parts || []).filter(p => p.owner === o.me)) h += (tsPartId(p.obj) ? `<button class="ghost" onclick="wkGo(${tsPartId(p.obj)},true)" translate="no">${L([`打开本机的「${esc(p.title)}」`, `Open my “${esc(p.title)}”`])}</button>` : '') + `<button class="ghost" onclick="tmUnshare(${jsq(o.team)},${jsq(p.obj)},this.closest('details'))" translate="no">${L([`把「${esc(p.title)}」移出…`, `Take “${esc(p.title)}” out…`])}</button>`;
  if (o.meta.mine || tmTeam()?.role === 'owner') h += (h ? '<hr class="wk-hr">' : '') + `<button class="ghost danger-t" onclick="tmUnshare(${jsq(o.team)},${jsq(o.meta.obj)},this.closest('details'))">${L(['取消共享…', 'Stop sharing…'])}</button>`;
  return h||extra ? wkMore(h+(h&&extra?'<hr class="wk-hr">':'')+extra) : '';
}
