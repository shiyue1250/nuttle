// 进出示例空间时，把各页面缓存的数据作废重读（首页「今天」「关注」、微信跟进栏、周报）
function smpRefresh() {   // 进出都忘掉存着的内容：进去不露自己的，出来不留示例的
  home = kb = kbPg = sh = qa = tm = mb = digestP = useData = pjAi = nw.pieces = null; homeAt = sideAt = sesAt = nw.piecesAt = 0;
  fuData = null; follows = null; wk = null; wkU = ''; wkPjs = null; mwSel = null; mwWk = null;
  loadFollows(); fuLoad(true).then(() => view === 'ov' && nwRender());
}
// 退出演示：数据本来就没进库，收起来就干净了，真实内容照原样回来
function smpOff(quit) {
  if (!smp) return;
  mkReadReset();
  inReadReset(true);
  const was = smp; smp = null; document.body.classList.remove('smp-on');
  document.body.style.removeProperty('--smp-room');
  document.querySelectorAll('nav a.smp-allow').forEach(a => a.classList.remove('smp-allow'));
  if (was.g === 'g4' || was.g === 'p3') {
    kn.tab = was.knTab; kn.recs = kn.recsBusy = null;
    put($('knView'), '');
  }
  if (was.g === 'g2') { nw.sub = ''; tdTab = 'act'; }
  if (was.g === 'g3') smp3Off(was);
  if (was.g === 'g4') smp4Off(was);
  if (was.g === 'p1') smpP1Off(was);
  if (was.g === 'p5') smpP5Off(was);
  if (was.g === 'p3') smpP3Off(was);
  smpRefresh();
  document.querySelectorAll('dialog[open]').forEach(d => d.close());   // 演示里开着的弹窗一并关掉，不留半截
  for (const k of ['smpDock', 'smpShield', 'smpCursor', 'smpSpot', 'smpDim']) $(k).hidden = true;
  $('smpCursor').classList.remove('on', 'dn');
  pj = null; wkPjs = null; wkKbT = null; wkCur = null; ses.pid = null; ses.crew = null; ses.sid = null; ses.hist = null; pc.cur = null; pc.want = null;
  smpChatLeave(was);
  if (gp) gpEnd();
  if (quit) tab({ g3: 'mk', g4: 'kb', p1: 'bot', p5: 'sc', p3: 'kb' }[was.g] || 'pj');
}
// 演示空间里点了别的页面：先问一句，不直接把真实数据露出来
async function smpLeave(v) {
  const r = await askPop($('smpDock'), { title: L(['当前处于示例空间', 'You are in the sample space']), msg: L(['其余页面暂不展示', 'Other pages are not shown here']), ok: L(['退出演示并前往', 'Leave and go']), input: false });
  if (r == null || r === false) return;
  smpOff(false); tab(v);
}
// 「开始建我的项目」：随时可点。退出演示，回到真实的项目页，直接打开起名的框；建好后项目页顶上给一条清单
async function gpMine(create) {
  const veteran = gp?.hadReal;
  gpEnd(true); smpOff(false); tab('pj');
  if (!create) return;
  if (!veteran) await guideSet({ gp_first: 'next' });
  await new Promise(r => setTimeout(r, 900));
  const b = document.querySelector('[data-tour=pj-new]'); if (b) pjNew(b);
}
function gpTodo() {
  const el = $('gpTodo'), g = state?.guide || {}, p = (pj?.projects || []).find(x => x.id === g.gp_first);
  if (!el) return;
  if (smp || view !== 'wk' || !p || wkCur !== p.id) return void (el.hidden = true);
  const ok = [(p.dirs || []).length, (bdPg[p.id]?.convos || p.convos || []).length, (bdPg[p.id]?.topics || []).length, p.sessions?.n], t = [L(['工作目录', 'Folder']), L(['绑定群聊', 'Chats']), L(['关联知识', 'Knowledge']), L(['发出首条指令', 'First instruction'])];
  if (ok[0] && ok[3]) return void (el.hidden = true, guideSet({ gp_first: 0 }));   // 目录接上、话也说了：用起来了，清单收起
  const go = [`pjDirOpen(${p.id})`, `pjCvOpen(${p.id})`, `pjKbOpen(${p.id})`, `asOpen(${p.id},null)`];
  put(el, `<b>${L(['开始使用', 'Get started'])}</b>${t.map((x, i) => ok[i] ? `<span class="ok">☑ ${x}</span>` : `<a class="f-go" onclick="${go[i]}" role="button" tabindex="0" onkeydown="keyAct(event,this)">☐ ${x}</a>`).join('')}<span class="grow"></span><button class="mini" onclick="navigator.clipboard.writeText(GP_ASK).then(()=>toast(L(['已复制','Copied'])))">${L(['复制示例指令', 'Copy the sample instruction'])}</button><button class="mini" aria-label="${L(['关闭', 'Close'])}" onclick="guideSet({gp_first:0});$('gpTodo').hidden=true">×</button>`);
  el.hidden = false;
}
const gpOpen = id => !!$(id)?.open;
const GP_ASK = '梳理本项目关联群聊里最近的需求和讨论，结合关联的知识主题，先告诉我你的理解、缺口和下一步动作清单。先不要直接改文件，等我确认后再开始执行。';
// G1「项目 AI 助理」16 步（逐步规格见 演示交互规格书.md 第 4 节）。用户全程只点演示台上那一个「下一步」。
// 一步 = { spot: 框出谁, t / d: 台子上的标题与一句话, acts: 点了「下一步」假光标依次去点谁（el）、点完等多久（wait）、等到什么（until）,
//          done: 这一步的结果出现了没有, leave: 离开这一步时顺手做的（预填下一句话）, read: 只看的一步 }
const gpW = ms => new Promise(r => setTimeout(r, ms));
const gpType = (id, v) => { const e = $(id); if (e && e.value !== v) { e.value = v; e.dispatchEvent(new Event('input', { bubbles: true })); } return e; };
const gpRow = () => [...document.querySelectorAll('#pjGrpB label.me-row')].find(x => x.innerText.includes(smp.chat.name));
const gpOne = q => () => document.querySelector(q);
const gpSendBtn = () => document.querySelector('#asMain .bc-in button.pri');
// 最新那一轮 AI 回复：长对话只框这一条气泡；阅读时从这一轮读了什么开始看
const gpLastA = () => [...document.querySelectorAll('#asFeed .bt-bm .bc-a')].pop() || null;
const gpLastTop = () => gpLastA()?.closest('.bt-bm') || null;
const gpG3Btn = () => document.querySelector('#mkDetR button[onclick^="pfInstall"]');
const gpG3Th = k => [...document.querySelectorAll('#prHead th')].find(t => t.dataset.field === k);
// 表格比窗口宽时，先把要点的那一列横向滚进来（只动表格自己的横向滚动）
const gpG3Col = k => { const t = gpG3Th(k), b = $('viewPr'); if (!t || !b) return; const r = t.getBoundingClientRect(), br = b.getBoundingClientRect(); if (r.left < br.left || r.right > br.right) b.scrollLeft += r.left - br.left - (br.width - r.width) / 2; };
const gpRealCount = () => (pj?.projects || []).filter(p => !p.sample).length;
const GP = {
  g1: { t: L(['项目 AI 助理', 'Project AI assistant']), d: L(['查看示例：建立项目、接入目录与群聊，AI 梳理并交付', 'Create a project, link a folder and a chat, then review the assistant’s work.']), sample: 1, entryPage: 'pj', allowedPages: ['pj', 'wk', 'as', 'pc'],
    hasReal: () => gpRealCount() > 0,
    finish: {
      fresh: { d: L(['周报附带 6 条群聊与知识出处。现在即可创建你的真实项目。', 'The report cites six chat messages and knowledge sources. You can now start your own project.']), primaryText: L(['创建我的第一个项目', 'Create my first project']), primaryRun: 'gpMine(1)', secondaryText: L(['退出演示', 'Leave demo']), secondaryRun: 'smpOff(true)' },
      veteran: { d: L(['周报附 6 条群聊和知识出处。可返回项目列表或新建项目。', 'The report cites six chat messages and knowledge sources. Go back to your projects or create one.']), primaryText: L(['回到我的项目', 'Back to my projects']), primaryRun: 'gpMine(0)', secondaryText: L(['新建项目', 'New project']), secondaryRun: 'gpMine(1)' },
    },
    steps: [
    { spot: gpOne('[data-tour=pj-new]'), t: L(['新建示例项目', 'Create a sample project']), d: L(['以虚构项目「青禾 618 礼盒上新」演示。点击「下一步」。', 'Follow a fictional gift box launch at Qinghe. Choose Next to step through the demo.']),
      acts: [{ el: gpOne('[data-tour=pj-new]'), until: () => gpOpen('popAsk') }], leave: () => gpType('paInput', smp.st.name), done: () => gpOpen('popAsk') },
    { spot: () => $('paOk'), keep: () => gpType('paInput', smp.st.name), t: L(['命名并创建', 'Name the project']), d: L(['示例项目名已填好，点击下一步完成创建并进入项目页', 'The sample name is ready. Choose Next to create the project and open it.']),
      acts: [{ pre: () => gpType('paInput', smp.st.name), el: () => $('paOk'), wait: 300 }], done: () => smp.st.project && view === 'wk' && !gpOpen('popAsk') && !!document.querySelector('.wk-start') },
    { spot: gpOne('.wk-start [onclick^="pjAttach"]'), t: L(['接入工作目录', 'Link a working folder']), d: L(['新项目尚未关联文件。先接入本地文件夹，供 AI 读写文档。', 'Link a local folder so the assistant can read and write the project files.']),
      acts: [{ el: gpOne('.wk-start [onclick^="pjAttach"]') }], done: () => gpOpen('dlgPjCv') },
    { spot: gpOne('[data-tour=smp-dir-ok]'), t: L(['确认目录文件', 'Check the files']), d: L(['初版需求清单仍按 169 元、3000 盒计算', 'The original brief lists a price of ¥169 and an order of 3,000 boxes']),
      acts: [{ el: gpOne('[data-tour=smp-dir-ok]'), wait: 280 }], done: () => smp.st.dir && !gpOpen('dlgPjCv') && !!document.querySelector('.pj-tris') },
    { spot: gpOne('.pj-tris [onclick^="pjCvOpen"]'), t: L(['绑定项目群聊', 'Connect a group chat']), d: L(['接入讨论该项目的微信群，群中需求将自动成为上下文', 'Link the project’s WeChat group so the assistant can see requirements discussed there']),
      acts: [{ el: gpOne('.pj-tris [onclick^="pjCvOpen"]') }], done: () => gpOpen('dlgPjGrp') && !!gpRow() },
    { spot: gpRow, t: L(['选择目标群聊', 'Pick the group']), d: L(['从会话列表中勾选「青禾 618 礼盒筹备群」并完成绑定', 'Select “青禾 618 礼盒筹备群” in the chat list and link it']),
      acts: [{ el: () => gpRow()?.querySelector('input'), wait: 450 }, { el: () => $('pjGrpOk'), wait: 350 }], done: () => smp.st.chat && !gpOpen('dlgPjGrp') && !!document.querySelector('.bd-chk') },
    { read: 1, dwell: 3400, spot: gpOne('#wkBd'), t: L(['群聊自动整理为看板', 'From chat to board']), d: L(['近 4 日的 24 条群聊已整理成 6 项，1 项待核对', 'The assistant grouped 24 messages from four days into six items. One needs your review.']) },
    { spot: gpOne('.bd-chk'), t: L(['核对 AI 判断', 'Check a suggested update']), d: L(['AI 判断样盒已达标。核对群聊原话后再更新状态。', 'AI thinks the sample meets the criteria. Check the original message before changing the status.']),
      acts: [{ el: gpOne('.bd-chk'), until: () => gpOpen('dlgFuChk') && !!document.querySelector('#fuChkB .kr') }], done: () => gpOpen('dlgFuChk') && !!document.querySelector('#fuChkB .kr') },
    { dwell: 2000, spot: gpOne('#fuChkB .kr'), t: L(['对照原话确认', 'Confirm against the source']), d: L(['核对老陈的原话并确认上线，事项将移入待验收，窗口关闭', 'Read Chen’s message and confirm the launch. The item moves to review and the window closes.']),
      acts: [{ el: gpOne('#fuChkB .kr .a button[data-confirm-state="delivered"]'), wait: 450, until: () => !!document.querySelector('#fuChkB .kr.done') },
             { el: gpOne('#dlgFuChk .dft button'), wait: 350 }],
      done: () => !gpOpen('dlgFuChk') && smp.items[2]?.status === 'delivered' && !document.querySelector('.bd-chk') },
    { spot: gpOne('#wkBdR details.more'), t: L(['接入知识规则', 'Link project rules']), d: L(['在「项目配置与关联」关联规则主题，AI 执行时会核对红线', 'Link existing knowledge topics from project settings. The assistant checks these rules during the task.']),
      acts: [{ el: gpOne('#wkBdR details.more>summary'), wait: 350, until: () => !!document.querySelector('#wkBdR details.more[open]') }, { el: gpOne('#wkBdR button[onclick^="pjCfgOpen(' + SMP_PID + ')"]'), wait: 500, until: () => gpOpen('drPjCfg') && !!document.querySelector('#pjCfgB button[onclick*="pjKbOpen"]') }, { el: gpOne('#pjCfgB button[onclick*="pjKbOpen"]') }], done: () => gpOpen('dlgPjCv') && !!document.querySelector('#pjCvB button[onclick*="add_topic"]') },
    { dwell: 1600, spot: gpOne('#pjCvB'), t: L(['关联两条规则主题', 'Add two topics']), d: L(['接入包装合规规范与 45% 毛利红线，随后自动关闭窗口', 'Add packaging requirements and the 45% minimum gross margin. The window closes when both are linked.']),
      acts: [{ el: gpOne('#pjCvB button[onclick*="add_topic"]'), wait: 500, until: () => smp.st.topics.length >= 1 && !!document.querySelector('#pjCvB button[onclick*="remove_topic"]') },
             { el: gpOne('#pjCvB button[onclick*="add_topic"]'), wait: 450, until: () => smp.st.topics.length >= 2 && !document.querySelector('#pjCvB button[onclick*="add_topic"]') },
             { el: gpOne('#dlgPjCv .dr-x'), wait: 300, until: () => !gpOpen('dlgPjCv') }],
      done: () => smp.st.topics.length >= 2 && !gpOpen('dlgPjCv') },
    { spot: gpOne('[data-tour=wk-as]'), t: L(['打开 AI 会话', 'Open an AI session']), d: L(['已关联目录、群聊与知识。进入项目会话梳理需求。', 'With the folder, chat and topics in place, ask the assistant to review the requirements.']),
      acts: [{ el: gpOne('[data-tour=wk-as]'), wait: 300 }], done: () => view === 'as' && ses.pid === SMP_PID && !!document.querySelector('#asMdl') },
    { read: 1, dwell: 2800, spot: gpOne('.nw-ai'), t: L(['可选多类执行引擎', 'Choose a local engine']), d: L(['此处展示示例引擎。实际可用的引擎取决于本机配置。', 'These are sample engines. Your local setup determines which engines are available.']), leave: () => gpType('asTx', smp.turns[0].content) },
    { spot: () => smp.st.busy || smp.st.turn >= 1 ? $('asFeed') : document.querySelector('#asMain .bc-in'), keep: () => smp.st.turn === 0 && gpType('asTx', smp.turns[0].content), t: L(['发出首条指令', 'Send the first request']), d: L(['先让 AI 梳理需求、风险和计划，确认后再改文件', 'Ask for the requirements, risks and a plan. File changes will wait for your approval.']),
      acts: [{ pre: () => gpType('asTx', smp.turns[0].content), el: gpSendBtn }], done: () => smp.st.turn >= 1 && !smp.st.busy },
    { read: 1, dwell: 6600, autoScroll: 1, spot: gpLastA, scrollTo: gpLastTop, t: L(['查看 AI 梳理与预警', 'Review the findings']), d: L(['降价后毛利低于 45% 红线，另有两处待澄清', 'The price cut brings the margin below 45%. Two details need clarification.']), leave: () => gpType('asTx', smp.turns[2].content) },
    { spot: () => smp.st.busy || smp.st.turn >= 2 ? $('asFeed') : document.querySelector('#asMain .bc-in'), keep: () => smp.st.turn === 1 && gpType('asTx', smp.turns[2].content), t: L(['确认计划并执行', 'Approve the plan']), d: L(['核对方案无误后发送确认，AI 即写入本地文件并生成周报', 'Once you confirm, the assistant writes the files and prepares a weekly report']),
      acts: [{ pre: () => gpType('asTx', smp.turns[2].content), el: gpSendBtn }], done: () => smp.st.turn >= 2 && !smp.st.busy },
    { dwell: 4800, autoScroll: 1, spot: gpLastA, scrollTo: gpLastTop, t: L(['文件与话术已生成', 'Review the new files and message']), d: L(['新方案已写入目录，并附发群确认话术。点击下一步查看周报成品。', 'The folder now has the revised plan and a draft message for the group. Choose Next for the report.']),
      acts: [{ pre: () => { smp.st.piece = true; pc.want = SMP_PC; }, el: () => $('navPc'), wait: 300 }], done: () => view === 'pc' && !!document.querySelector('#pcView .pc-rd') },
    { fin: 1, spot: () => document.querySelector('#pcView .pc-rd') || $('pcView'), t: L(['演示完成 · 最终交付', 'Review the final delivery']), d: '' },
  ] },
  g2: { t: L(['群聊跟进与周报', 'Group follow-up and weekly reports']), d: L(['关注业务群，在首页集中处理 @我、核对进展并一键生成周报', 'Follow work groups, review mentions and updates on Home, then prepare a weekly report.']), sample: 1, entryPage: 'ov', allowedPages: ['ov', 'wx', 'pj', 'wk'],
    hasReal: () => (follows?.wechat || []).length > 0 || (fuData?.projects || []).some(p => !p.sample && (p.convos || []).length > 0),
    finish: {
      fresh: { d: L(['周报已生成，可复制发送。现在可以关注首个业务群。', 'The report is ready to copy. You can now follow a group of your own.']), primaryText: L(['关注我的第一个群', 'Follow my first group']), primaryRun: 'gpFollowFirst()', secondaryText: L(['退出演示', 'Leave demo']), secondaryRun: 'smpOff(true)' },
      veteran: { d: L(['周报可复制发送。返回「等你处理」或查看自己的周报。', 'The report is ready to copy. Return to Home or open your own weekly report.']), primaryText: L(['回到「等你处理」', 'Back to pending items']), primaryRun: 'gpG2Back(0)', secondaryText: L(['打开我的周报', 'Open my weekly report']), secondaryRun: 'gpG2Back(1)' },
    },
    steps: [
    { spot: gpOne('#nwWx .lk-more'), t: L(['关注业务群聊', 'Follow work groups']), d: L(['用虚构品牌「青禾生活」演示群聊跟进和周报。点击「下一步」。', 'Use Next to see how Qinghe, a fictional brand, tracks group conversations and reports progress.']),
      acts: [{ el: gpOne('#nwWx .lk-more'), wait: 320, until: () => gpOpen('drFollowMgr') }, { el: gpOne('#cardFollow .fl-add > summary'), wait: 220 }], done: () => !!document.querySelector('#cardFollow .fl-add[open]') && !!$('flPickBtn') },
    { spot: () => $('flPickBtn'), t: L(['选择微信群', 'Pick a WeChat group']), d: L(['打开会话列表，勾选需要持续跟进的业务群', 'Open the chat list and choose the work groups you want to follow']),
      acts: [{ el: () => $('flPickBtn'), until: () => gpOpen('dlgFollow') && document.querySelectorAll('#flPickList input').length >= 2 }], done: () => gpOpen('dlgFollow') && document.querySelectorAll('#flPickList input').length >= 2 },
    { dwell: 1600, spot: gpOne('#flPickList'), t: L(['勾选两个核心群', 'Select two key groups']), d: L(['勾选青禾 618 礼盒筹备群和青禾客服售后反馈群并保存', 'Select “青禾 618 礼盒筹备群” and “青禾客服售后反馈群”, then save']),
      acts: [{ el: gpOne('#flPickList input[value="sample:wx-qinghe-618@chatroom"]'), wait: 380 }, { el: gpOne('#flPickList input[value="sample:wx-qinghe-service@chatroom"]'), wait: 420 }, { el: gpOne('#dlgFollow .dft button.pri'), wait: 300 }],
      done: () => !gpOpen('dlgFollow') && document.querySelectorAll('#flBody .fl-item').length >= 2 },
    { read: 1, dwell: 3000, spot: gpOne('#cardFollow'), t: L(['集中查看群动态', 'Catch up on group activity']), d: L(['已关注群聊的最新消息与未读数集中呈现，无需逐个打开微信会话', 'See the latest messages and unread counts for every followed group in one place']) },
    { spot: gpOne('#nwNodL .lk-h button'), t: L(['打开首页「等你拍板」', 'See what needs your attention']), d: L(['系统自动跨群汇总今日要处理的事项、到期需求与 @提及', 'Home collects today’s tasks, deadlines and mentions across groups']),
      acts: [{ el: gpOne('#drFollowMgr .dhd button'), wait: 300, until: () => !gpOpen('drFollowMgr') }, { el: gpOne('#nwNodL .lk-h button'), wait: 300 }], done: () => nw.sub === 'today' && document.querySelectorAll('#scToday .td-box .rw').length >= 3 },
    { read: 1, dwell: 3600, spot: gpOne('#scToday .td-box'), t: L(['今日待办一目了然', 'Review today’s priorities']), d: L(['两群的到期需求、2 条未回复的 @我、1 条过期提醒已排序', 'Due items from both groups, two unanswered mentions and one overdue reminder are sorted by urgency']) },
    { spot: () => [...document.querySelectorAll('#scToday .td-box .rw')].find(r => r.innerText.includes('华东区那两家大客户')), t: L(['直达群聊原话', 'Open the original message']), d: L(['点击任一 @提及，直接打开该群并定位到对应原话', 'Choose a mention to open its group and jump to the exact message']),
      acts: [{ el: () => [...document.querySelectorAll('#scToday .td-box .rw')].find(r => r.innerText.includes('华东区那两家大客户')), wait: 350 }],
      done: () => view === 'wx' && !$('wxConvoView').hidden && document.querySelectorAll('#wxConvoMsgs .wx-msg').length >= 20 && !!document.querySelector('#wkPanel .fu-hd') },
    { dwell: 4000, keep: () => $('wxView').classList.add('wk-open'), spot: gpOne('#wxConvoView'), t: L(['群聊原话与事项对照', 'Compare the chat with open items']), d: L(['左侧定位至何总原话且已标出登记状态，右侧同步列出本群待办', 'Mr. He’s message and its registration status appear on the left. Tasks from the same group appear on the right.']),
      acts: [{ el: () => $('ndsLevelBack'), wait: 300 }], done: () => view === 'ov' && !$('scToday').hidden },
    { spot: gpOne(`#scR .td-tabs button[onclick="tdGo('judge')"]`), t: L(['查看待核对判断', 'Check suggested updates']), d: L(['AI 从群聊识别的状态变化归入「需要判断」，确认后生效', 'AI suggestions from the chat wait for your decision before any status changes']),
      acts: [{ el: gpOne(`#scR .td-tabs button[onclick="tdGo('judge')"]`), wait: 280 }], done: () => tdTab === 'judge' && !!document.querySelector('#scToday .td-judge .rw') },
    { spot: gpOne('#scToday .td-judge .rw'), t: L(['打开核对弹窗', 'Open the review']), d: L(['AI 依据老陈群中发言判断样盒已达标，点击对照原话核实', 'Chen’s message suggests that the sample box is ready. Check the original wording.']),
      acts: [{ el: gpOne('#scToday .td-judge .rw'), until: () => gpOpen('dlgFuChk') && !!document.querySelector('#fuChkB .kr') }], done: () => gpOpen('dlgFuChk') && !!document.querySelector('#fuChkB .kr') },
    { dwell: 2000, spot: gpOne('#fuChkB .kr'), t: L(['对照原话确认', 'Confirm against the source']), d: L(['确认老陈的 2.0mm 样盒达标，事项将转入待验收', 'Confirm that Chen’s 2.0 mm sample meets the criteria. The item moves to review and the window closes.']),
      acts: [{ el: gpOne('#fuChkB .kr .a button[data-confirm-state="delivered"]'), wait: 450, until: () => !!document.querySelector('#fuChkB .kr.done') },
             { el: gpOne('#dlgFuChk .dft button'), wait: 320 }],
      done: () => !gpOpen('dlgFuChk') && smp.st.confirmed.includes('item-03') },
    { spot: gpOne(`#scR .td-tabs button[onclick="tdGo('wait')"]`), t: L(['查看等待对方', 'See who owes a response']), d: L(['切至「等待对方」，按人列出别人尚未交付的卡点与已等天数', 'Open the waiting list to see what each person owes and how long you’ve been waiting']),
      acts: [{ el: gpOne(`#scR .td-tabs button[onclick="tdGo('wait')"]`), wait: 300 }], done: () => tdTab === 'wait' && !!document.querySelector('#scToday .td-box .gh') },
    { dwell: 2400, spot: gpOne('#scToday .td-box'), t: L(['前往我的周报', 'Go to my weekly report']), d: L(['查看跨群跟进后，打开「我的周报」自动汇总本周全部进展', 'After reviewing the groups, open your weekly report to collect this week’s progress']),
      acts: [{ el: () => $('navPj'), wait: 320, until: () => view === 'pj' && !!document.querySelector('#pjHd .more>summary') }, { el: gpOne('#pjHd .more>summary'), wait: 280, until: () => document.querySelector('#pjHd .more').open }, { el: gpOne('#pjHd .more-pop [onclick="wkGo(-1)"]'), wait: 320 }],
      done: () => view === 'wk' && wkCur === -1 && !!document.querySelector('#mwBody .mw-kpi') },
    { dwell: 2600, spot: gpOne('#wkMain [data-bar] button.pri[onclick^="mwGen"]'), t: L(['一键生成本周周报', 'Generate the weekly report']), d: L(['本周验收、交付、在做与对方卡点已实时算好，点击生成正式周报', 'Review approvals, deliveries, ongoing work and delays, then generate the report']),
      acts: [{ el: gpOne('#wkMain [data-bar] button.pri[onclick^="mwGen"]'), wait: 400 }],
      done: () => !!smp.st.weekly && !!document.querySelector('#wkMain [data-bar] button.pri[onclick="mwCopy()"]') && !!document.querySelector('#mwBody .mw-one:not(.prog)') },
    { fin: 1, spot: gpOne('#mwBody'), scrollTo: gpOne('#mwBody .mw-one'), t: L(['演示完成 · 周报已就绪', 'Weekly report ready']), d: '' },
  ] },
  // G3「跨境选品数据桥」15 步（逐步规格见 G3-跨境选品数据桥演示规格.md 第 2 节）
  g3: { t: L(['跨境选品数据桥', 'Compare products for overseas markets']), d: L(['接入选品平台，筛选并导出商品表，由 Bot 生成对比报告', 'Connect a product source, filter and export the table, then ask Bot for a comparison.']), sample: 1, entryPage: 'mk', allowedPages: ['mk', 'pr', 'bot', 'pc'],
    hasReal: () => (state?.platforms || []).some(p => p.enabled) || (state?.stats?.raw || 0) > 0,
    finish: {
      fresh: { d: L(['选品报告已附数据出处。现在可以连接常用选品平台。', 'The report includes all its sources. You can now connect a platform you use.']), primaryText: L(['连接我的选品平台', 'Connect my platform']), primaryRun: 'gpG3Connect()', secondaryText: L(['退出演示', 'Leave demo']), secondaryRun: 'smpOff(true)' },
      veteran: { d: L(['选品报告已附数据出处。可前往数据页或让 Bot 继续分析。', 'The report includes all its sources. Continue in your own data or ask Bot another question.']), primaryText: L(['打开我的数据页', 'Open my data']), primaryRun: 'gpG3Back(0)', secondaryText: L(['打开 Bot 提问', 'Ask Bot']), secondaryRun: 'gpG3Back(1)' },
    },
    steps: [
    { dwell: 2200, spot: gpOne('#mkBody'), t: L(['从亚马逊开始', 'Start with Amazon']), d: L(['用虚构品牌「青禾出海线」演示跨境选品。点击「下一步」。', 'Use Next to follow Qinghe’s fictional export team as it chooses a product.']) },
    { dwell: 1600, spot: gpG3Btn, t: L(['连接亚马逊采集能力', 'Connect Amazon']), d: L(['点击「连接」，勾选商品列表与详情并确认。演示仅在内存中生效。', 'Select Connect, choose Listings & Details, then confirm. This only changes the sample.']),
      acts: [{ el: gpG3Btn, until: () => gpOpen('catalogConnect') },
             { el: gpOne('#catalogChoices input[value="0"]'), until: () => !$('catalogSave').disabled },
             { el: () => $('catalogSave'), wait: 350 }],
      done: () => !gpOpen('catalogConnect') && smp.st.connected.includes('amazon') && !gpG3Btn() && !!document.querySelector('#mkBody .mk-mod') },
    { dwell: 2600, spot: gpOne('#mkBody'), t: L(['数据源已就绪', 'Source connected']), d: L(['浏览亚马逊时会自动记录商品字段。点击「下一步」查看数据。', 'Browsing Amazon can now capture structured product data. Choose Next to see the sample table.']),
      acts: [{ el: () => $('navPr'), wait: 350 }], done: () => view === 'pr' && document.querySelectorAll('#prBody tr').length === 12 },
    { read: 1, dwell: 3400, spot: gpOne('#prTable'), t: L(['查看自动采集的商品表', 'Inspect captured products']), d: L(['表中列出 12 款茶杯的 ASIN、价格、月销、评分和差评', 'The table lists ASINs, prices, monthly sales, ratings and complaints for 12 cold brew cups']), leave: () => gpG3Col('material') },
    { dwell: 1500, spot: () => gpG3Th('material')?.querySelector('button.th-f'), t: L(['按材质筛选竞品', 'Filter by material']), d: L(['每列均支持按值或区间筛选，点击「材质」列的筛选按钮查看分布', 'Filter each column by value or range. Open the material filter to see product counts.']),
      acts: [{ el: () => gpG3Th('material')?.querySelector('button.th-f'), until: () => !!$('thPop') && document.querySelectorAll('#fpVals a').length >= 3 }],
      done: () => !!$('thPop') && document.querySelectorAll('#fpVals a').length >= 3 },
    { dwell: 1800, spot: () => $('thPop'), t: L(['锁定中端主力材质', 'Focus on a midrange material']), d: L(['弹层列出各材质商品数量，选中「高硼硅玻璃」仅查看该细分款', 'Select “高硼硅玻璃” to see only high borosilicate glass cups']),
      acts: [{ el: () => [...document.querySelectorAll('#fpVals a')].find(a => a.innerText.includes('高硼硅玻璃')), wait: 350 }],
      done: () => !$('thPop') && !$('prChips').hidden && document.querySelectorAll('#prBody tr').length === 5 },
    { dwell: 2400, spot: gpOne('#viewPr'), t: L(['按月销排序定位头部款', 'Find the top sellers']), d: L(['已筛出 5 款高硼硅玻璃竞品。点击「月销」按销量降序排列。', 'Five glass cups remain. Select the monthly sales heading to sort from highest to lowest.']),
      acts: [{ pre: () => gpG3Col('monthly_sales'), el: () => gpG3Th('monthly_sales')?.querySelector('.thl'), wait: 350 }],
      done: () => prSort?.field === 'monthly_sales' && !!document.querySelector('#prBody tr:first-child')?.innerText.includes('B0QH001DEMO') },
    { dwell: 1800, spot: gpOne('#prMore > summary'), t: L(['一键导出结构化表格', 'Export a table']), d: L(['可导出整个来源的 CSV 文件，演示期间不会写入磁盘', 'You can export a source as CSV for further analysis. The demo saves no file.']),
      acts: [{ el: () => $('btnExport'), wait: 420 }],
      done: () => !!smp.st.exported && !$('prMore')?.open },
    { dwell: 2200, spot: () => $('navWk'), t: L(['交由 Bot 做选品分析', 'Ask Bot for a comparison']), d: L(['数据已保存在本机。前往 Bot 对比 12 款竞品。', 'Open Bot to compare all 12 products in the local sample.']),
      acts: [{ el: () => $('navWk'), wait: 350 }], done: () => view === 'bot' && !!$('bcIn'), leave: () => gpType('bcIn', smp.d.bot_conversation.user_prompt) },
    { dwell: 1800, spot: gpOne('#page-bot .bc-in'), keep: () => { if (!smp.st.botAsked) gpType('bcIn', smp.d.bot_conversation.user_prompt); }, t: L(['发出一句选品分析指令', 'Send the sample question']), d: L(['点击「下一步」发送指令，Bot 将查询本机商品数据并制表', 'The question is ready. Choose Next to send it and build a table from local product data.']),
      acts: [{ el: gpOne('#page-bot .bc-in button.pri'), wait: 300 }],
      done: () => !smp.st.busy && !bcBusy && !!document.querySelector('#bcFeed .bt-bm .bc-tbl') && !!document.querySelector('#bcFeed .as-pc') },
    { read: 1, dwell: 5400, autoScroll: 1, spot: () => [...document.querySelectorAll('#bcFeed .bt-bm')].pop(), scrollTo: () => [...document.querySelectorAll('#bcFeed .bt-bm')].pop(),
      t: L(['Bot 生成价格带对比表', 'Compare price ranges']), d: L(['正文按价格带列出选品机会，下方的步骤可查所用的本机数据', 'The answer lists opportunities by price range. The steps below it show the local source.']) },
    { dwell: 1600, spot: gpBcSteps, t: L(['核对数据来源', 'Verify the source']), d: L(['点击回答下方的步骤，核对分析所用的本机数据', 'Open the steps to check that Bot used only captured data on this computer']),
      acts: [{ el: gpBcSteps, wait: 350 }], done: () => btSide?.k === 'steps', leave: () => btSideSet(null) },
    { dwell: 2200, spot: () => [...document.querySelectorAll('#bcFeed .as-pc')].pop(), t: L(['打开选品分析成品', 'Open the product report']), d: L(['Bot 已保存对比结论和出处。点击下方卡片查看报告。', 'Bot saved the comparison and its sources in a report. Open the card below to read it.']),
      acts: [{ el: () => [...document.querySelectorAll('#bcFeed .as-pc')].pop(), wait: 350 }], done: () => view === 'pc' && !!document.querySelector('#pcView .pc-rd') },
    { fin: 1, spot: () => document.querySelector('#pcView .pc-rd') || $('pcView'), scrollTo: () => document.querySelector('#pcView .pc-rd'), t: L(['演示完成 · 选品报告已就绪', 'Product report ready']), d: '' },
  ] },
  // G4「看直播与存内容 → 出成品」16 步（逐步规格见 G4-看直播与存内容沉淀知识出成品演示规格.md 第 2 节）
  g4: { t: L(['看直播与存内容 → 出成品', 'Turn a livestream into an article']), d: L(['从直播逐字稿和总结提炼主题，由 Bot 撰写带出处的图文', 'Review a transcript and summary, collect key points by topic, then ask Bot for an article with sources.']), sample: 1, entryPage: 'pr', allowedPages: ['pr', 'kb', 'rd', 'bot', 'pc'],
    hasReal: () => (state?.stats?.raw || 0) > 0 || (kb?.topics || []).length > 0 || (pc?.items || []).length > 0,
    finish: {
      fresh: { d: L(['图文已附原文出处。连接内容平台可开始积累知识。', 'The article links to its sources. Connect a platform to start your own knowledge base.']), primaryText: L(['连接内容平台', 'Connect a content platform']), primaryRun: 'gpG4Connect()', secondaryText: L(['退出演示', 'Leave demo']), secondaryRun: 'smpOff(true)' },
      veteran: { d: L(['图文已附原文出处。可前往知识页或成品页继续整理。', 'The article links to its sources. Continue in your knowledge base or your saved piece.']), primaryText: L(['打开我的知识页', 'Open my knowledge base']), primaryRun: 'gpG4Back(0)', secondaryText: L(['打开我的成品页', 'Open my pieces']), secondaryRun: 'gpG4Back(1)' },
    },
    steps: [
    { dwell: 2200, spot: gpOne('#prList .pr-it'), t: L(['查看已记录的直播', 'View a captured livestream']), d: L(['用虚构品牌「青禾生活」演示。点击「下一步」查看直播详情。', 'Explore a sample from the fictional Qinghe brand. Choose Next to open the stream details.']),
      acts: [{ el: gpOne('#prList .pr-it .data-row-t'), wait: 300 }, { pre: () => document.querySelector('#ndsDetail [data-open]')?.scrollIntoView({ block: 'center' }), el: gpOne('#ndsDetail [data-open]'), until: () => gpOpen('dlgThread') && document.querySelectorAll('#thList .lv-seg').length >= 4 }],
      done: () => gpOpen('dlgThread') && document.querySelectorAll('#thList .lv-seg').length >= 4 },
    { read: 1, dwell: 3200, spot: gpOne('#dlgThread .th-r'), t: L(['直播口播按时间线留存', 'Read the transcript by time']), d: L(['直播已按时间转写，左侧列出主题和引用编号', 'Speech is grouped by timestamp. Check the topic and citation numbers on the left.']) },
    { dwell: 1600, spot: gpOne('#thTabs button[data-t="cm"]'), t: L(['查看直播间观众评论', 'Read viewer comments']), d: L(['点击「评论」页签，查看同步记录的观众提问与互动原话', 'Open Comments to see audience questions and replies captured during the stream']),
      acts: [{ el: gpOne('#thTabs button[data-t="cm"]'), wait: 300 }], done: () => !!document.querySelector('#thTabs button[data-t="cm"].act') && document.querySelectorAll('#thList .lv-cm').length >= 3 },
    { dwell: 1800, spot: gpOne('#thTabs button[data-t="sum"]'), t: L(['查看直播结构化总结', 'Read the stream summary']), d: L(['点击「总结」页签，查看基于口播与评论整理的要点时间线', 'Open Summary to see the main points from the transcript and comments in time order']),
      acts: [{ el: gpOne('#thTabs button[data-t="sum"]'), until: () => !!document.querySelector('#thTabs button[data-t="sum"].act') && !!document.querySelector('#thList .lv-sum') }],
      done: () => !!document.querySelector('#thTabs button[data-t="sum"].act') && !!document.querySelector('#thList .lv-sum') },
    { dwell: 2800, spot: gpOne('#thList .lv-sum'), t: L(['前往知识页看沉淀结果', 'Find the saved knowledge']), d: L(['直播和文章已归入对应主题。点击「下一步」前往知识页。', 'The stream and article are grouped by topic. Choose Next to close the details and open Knowledge.']),
      acts: [{ el: gpOne('#dlgThread .dhd > .pf-back'), wait: 260, until: () => !gpOpen('dlgThread') }, { el: () => $('navPc'), wait: 350, until: () => view === 'pc' && !!$('pcGBody') }, { el: gpOne('#pcView .seg-pill button:nth-child(2)'), wait: 350 }],
      done: () => view === 'kb' && kn.v === 'home' && !!document.querySelector('#knView .pane-box') },
    { read: 1, dwell: 3000, spot: gpOne('#knView .pane-box'), t: L(['知识页：项目经验', 'Review what you know']), d: L(['「项目经验」记录做过的事，「主题」归纳直播、文章和群聊要点', 'Project experience is saved separately from Topics, where streams, articles and chats are grouped by subject']) },
    { dwell: 1600, spot: gpKnSeg(0), t: L(['进入主题查看提炼方案', 'Explore a topic']), d: L(['在「主题」中打开「冷泡茶饮私域复购打法」查看在用方案', 'Under Topics, choose “冷泡茶饮私域复购打法” to see how the team encourages repeat orders']),
      acts: [{ el: gpKnSeg(0), wait: 400, until: () => !!gp4Topic() }, { el: gp4Topic, wait: 350 }], done: () => kn.v === 'topics' && document.querySelectorAll('#kbRows .kb-r').length >= 3 },
    { dwell: 1800, spot: () => $('kbSumB'), t: L(['展开主题全局摘要', 'Expand the topic summary']), d: L(['点击「AI 摘要」查看共识，下方列出在用方案', 'Open the AI summary to see the current consensus. The list below shows methods in use.']),
      acts: [{ el: () => $('kbSumB'), wait: 280 }], done: () => !!document.querySelector('#kbMain .kb-sumx') },
    { dwell: 2200, spot: gpOne('#kbRows .kb-r'), t: L(['打开方案核对逐字原话', 'Check a method against the source']), d: L(['每条方案均标明原话条数，点击首条方案查看完整说明与来源引文', 'The count shows how many quotes support each method. Open the first one for details and sources.']),
      acts: [{ el: gpOne('#kbRows .kb-r'), wait: 350 }], done: () => view === 'rd' && document.querySelectorAll('#wkOutDoc .rd-q').length >= 2 },
    { dwell: 3200, spot: gpOne('#wkOutDoc'), t: L(['每条结论均可溯源原话', 'Trace a conclusion to the original']), d: L(['方案下方照录直播与文章原话，点击「查看原文」可直达原记录', 'Read the exact words from the stream and article. Use the source link to see the full record.']),
      acts: [{ el: () => $('rdBack'), wait: 300, until: () => view === 'kb' && kn.v === 'topics' }, { el: gpOne('#kbBack button.pf-back'), wait: 300, until: () => kn.v === 'home' }, { el: gpKnSeg(3), wait: 300 }],
      done: () => view === 'kb' && kn.v === 'home' && !!document.querySelector('#knView form.kn-ask textarea[name="q"]'), leave: gp4FillAsk },
    { dwell: 1800, spot: gpOne('#knView form.kn-ask'), keep: () => { if (!smp.st.knAsked) gp4FillAsk(); }, t: L(['在知识库中直接提问', 'Ask from Knowledge']), d: L(['问题已填入。点击「下一步」，按在用方案生成操作步骤。', 'The question is ready at the top. Choose Next to get steps based on current methods.']),
      acts: [{ el: gpOne('#knView form.kn-ask button.pri'), wait: 350 }], done: () => kn.v === 'answer' && document.querySelectorAll('#knView .kn-steps li').length >= 3 },
    { dwell: 3400, spot: gpOne('#knView .kn-ans'), t: L(['按在用方案输出执行步骤', 'Review the suggested steps']), d: L(['答复引用在用方案并标明分歧和出处。下一步由 Bot 成稿。', 'The answer cites active methods, disagreements and quote numbers. Choose Next to draft with Bot.']),
      acts: [{ el: () => $('navWk'), wait: 350 }], done: () => view === 'bot' && !!$('bcIn'), leave: () => gpType('bcIn', smp.d.bot_conversation.user_prompt) },
    { dwell: 1800, spot: gpOne('#page-bot .bc-in'), keep: () => { if (!smp.st.botAsked) gpType('bcIn', smp.d.bot_conversation.user_prompt); }, t: L(['让 Bot 结合直播与知识成稿', 'Draft with the transcript and knowledge']), d: L(['点击「下一步」发送，Bot 将据直播逐字稿和知识主题撰稿', 'Choose Next to send the request. Bot will use the stream transcript and topic to write the article.']),
      acts: [{ el: gpOne('#page-bot .bc-in button.pri'), wait: 300 }],
      done: () => !smp.st.busy && !bcBusy && !!document.querySelector('#bcFeed .bt-bm .bc-a') && !!document.querySelector('#bcFeed .as-pc') },
    { read: 1, dwell: 4800, autoScroll: 1, spot: () => [...document.querySelectorAll('#bcFeed .bt-bm')].pop(), scrollTo: () => [...document.querySelectorAll('#bcFeed .bt-bm')].pop(),
      t: L(['成稿摘要与原文链接已生成', 'Review the draft and links']), d: L(['回复附直播和文章的引用链接，底部显示图文成品卡', 'The reply includes links to the stream and article, with a card for the finished piece below']) },
    { dwell: 2000, spot: () => [...document.querySelectorAll('#bcFeed .as-pc')].pop(), t: L(['打开带出处的图文成品', 'Read the article and its sources']), d: L(['点击成品卡，核对复盘全文和文末引用', 'Open the card to review the full article and the references at the end']),
      acts: [{ el: () => [...document.querySelectorAll('#bcFeed .as-pc')].pop(), wait: 350 }], done: () => view === 'pc' && !!document.querySelector('#pcView .pc-rd'),
      leave: () => document.querySelector('#pcView .pc-side details')?.setAttribute('open', '') },
    { fin: 1, spot: () => document.querySelector('#pcView .pc-rd') || $('pcView'), scrollTo: () => document.querySelector('#pcView .pc-rd'), t: L(['演示完成 · 图文成品已就绪', 'Article ready']), d: '' },
  ] },
  p1: { t: L(['Bot 数据提问与就地批准', 'Ask Bot and approve actions in the chat']), d: L(['查看示例：用本机数据提问、核对原文出处并就地批准改动', 'Ask about local data, check the source and decide whether to allow a change.']), group: 'single', here: [L(['体验 Bot 交互示例', 'Try a sample Bot conversation']), L(['查本机原文并体验就地批准', 'Look up a source and approve an action in the chat.'])], sample: 1, entryPage: 'bot', allowedPages: ['bot'],
    hasReal: llm => llm && (!!state?.use?.bot_asked || (bc?.items || []).some(m => m.role === 'user')),
    finish: {
      fresh: { get d() { return gp?.hadLlm ? L(['可查本机原文。常规工具默认直接执行，技能脚本须批准。', 'Ask about local sources. Routine tools run by default. Skill scripts need approval.']) : L(['连接模型后可查本机原文。常规工具默认执行，技能脚本须批准。', 'Connect a model to check local sources. Routine tools run by default. Skill scripts need approval.']); },
        get primaryText() { return gp?.hadLlm ? L(['去真实 Bot 提问', 'Ask my Bot']) : L(['接模型', 'Connect model']); }, get primaryRun() { return gp?.hadLlm ? "gpP1Go('ask')" : "gpP1Go('llm')"; }, secondaryText: L(['退出演示', 'Leave demo']), secondaryRun: 'smpOff(true)' },
      veteran: { d: L(['已演示本机检索、原文核对和脚本批准。可返回真实对话。', 'You’ve tried local search, checking sources and approving a skill script. Return to your own chat.']), primaryText: L(['回到我的 Bot', 'Back to my Bot']), primaryRun: "gpP1Go('back')", secondaryText: L(['新对话', 'New chat']), secondaryRun: "gpP1Go('new')" },
    },
    steps: [
    { dwell: 2200, spot: gpOne('#bcFeed .nds-prompts'), t: L(['从近期数据选问句', 'Pick a question about recent data']), d: L(['建议由本机近期采集自动生成，点击即可填入输入框', 'Suggestions use recent captures. Select one to put it in the message box.']),
      acts: [{ el: gpOne('#bcFeed .nds-prompts button'), wait: 300 }], done: () => !!($('bcIn')?.value || '').trim(),
      leave: () => gpType('bcIn', smp.d.bot_conversation.user_prompt) },
    { read: 1, dwell: 2400, spot: gpOne('#botPane .bc-in .bc-model-picker'), t: L(['补充要求与确认模型', 'Add details and check the model']), d: L(['填入建议后可补充测算与定时要求，左下角可切换模型与思考强度', 'Add calculations or a schedule. Choose the model and reasoning level at the lower left.']),
      keep: () => gpType('bcIn', smp.d.bot_conversation.user_prompt) },
    { dwell: 1600, spot: gpOne('#botPane .bc-in button.pri'), t: L(['发送提问并运行工具', 'Send the question and run tools']), d: L(['检索和定时任务直接执行，技能 Python 脚本须批准', 'Search and scheduling start immediately. The skill’s Python script waits for approval.']),
      acts: [{ pre: () => gpType('bcIn', smp.d.bot_conversation.user_prompt), el: gpOne('#botPane .bc-in button.pri'), until: () => !!document.querySelector('#bcAp .bc-apr') && !!document.querySelector('#bcSteps .sq.wait') }],
      done: () => !!document.querySelector('#bcAp .bc-apr') && !!document.querySelector('#bcSteps .sq.wait') },
    { read: 1, dwell: 2400, spot: () => $('btTk'), keep: () => { if (!btSide) btSideSet({ k: 'steps', id: '0' }); }, leave: () => btSideSet(null), t: L(['常规直行、脚本暂停', 'See which actions need approval']), d: L(['检索和定时任务默认显示对勾，技能脚本始终等待批准', 'Check marks show completed searches and scheduling. The script pauses for approval before running.']) },
    { dwell: 2400, spot: gpOne('#bcAp .bc-apr'), t: L(['就地批准技能脚本', 'Approve the skill script']), d: L(['在输入框上方核对脚本和参数，点击「批准本次」', 'Check the script and its arguments above the message box. Approve it for this run only.']),
      acts: [{ el: gpP1ApproveOnce, until: () => smp.st.approved && !smp.st.busy && !document.querySelector('#bcAp .bc-apr') && !!gpP1LastReply() }],
      done: () => smp.st.approved && !smp.st.busy && !document.querySelector('#bcAp .bc-apr') && !!gpP1LastReply() },
    { read: 1, autoScroll: 1, spot: gpP1LastReply, scrollTo: gpP1ReplyTop, t: L(['阅读推荐与测算结果', 'Read the recommendations and estimates']), d: L(['批准后可查看毛利测算、3 篇精读推荐和定时任务结果', 'After approval, the script calculates margin. Bot suggests three articles and confirms the schedule.']) },
    { dwell: 1800, spot: gpBcSteps, scrollTo: gpBcSteps, t: L(['核对检索记录', 'Check the search history']), d: L(['点击回答下方的步骤，核对 Bot 读取的来源', 'Open the steps under the answer to see which sources Bot actually read']),
      acts: [{ el: gpBcSteps, wait: 400 }], done: () => btSide?.k === 'steps', leave: () => btSideSet(null) },
    { dwell: 1800, spot: gpP1FirstCite, scrollTo: gpP1FirstCite, t: L(['点击链接核对原文', 'Verify a source']), d: L(['回复中的链接直达本机采集原文，点击即可核验关键数据出处', 'Links in the answer open the original local records. Follow one to check the figures.']),
      acts: [{ el: gpP1FirstCite, until: () => gpOpen('dlgThread') && !!document.querySelector('#thList .th-art') }], done: () => gpOpen('dlgThread') && !!document.querySelector('#thList .th-art') },
    { autoScroll: 1, spot: () => $('thList'), scrollTo: () => $('thList'), t: L(['核验全文与留言后关闭', 'Check the article and comments']), d: L(['详情页完整保留长文与读者留言，切换核验后关闭弹窗回到对话', 'Switch between the full article and reader comments. Close the details to return to the chat.']),
      acts: [{ el: gpOne('#thTabs button[data-t="cm"]'), wait: 1500, until: () => !!document.querySelector('#thList .cm') }, { el: gpOne('#dlgThread .dhd > .pf-back'), wait: 300 }], done: () => !gpOpen('dlgThread') },
    { dwell: 1800, spot: gpOne('#btTabs [data-bt-tab="caps"]'), t: L(['查看可用能力与技能', 'Review available skills and tools']), d: L(['打开「能力」查看已安装的技能、外部服务与插件', 'Open Abilities to see installed skills, external services and plugins']),
      acts: [{ el: gpOne('#btTabs [data-bt-tab="caps"]') }], done: () => btTab === 'caps' && !!gpP1SkillRow() },
    { dwell: 1800, spot: gpP1SkillRow, t: L(['查看技能详情', 'Inspect a skill']), d: L(['选择定价测算技能，查看用法与调用次数', 'Select the pricing skill to see how to use it and how often it ran']),
      acts: [{ el: gpP1SkillRow, until: () => btSkSrc?.id === 'custom:coldbrew-pricing' && !!document.querySelector('#btPane .bt-sk-md'), wait: 1400 }],
      done: () => !!gpP1SkillRow()?.classList.contains('act') && !!document.querySelector('#btPane .bt-sk-md') },
    { dwell: 2000, spot: gpOne('#btTabs [data-bt-tab="tasks"]'), t: L(['查看执行任务记录', 'View task history']), d: L(['打开「任务」查看定时汇总和群聊巡检等执行记录', 'Open Tasks to review scheduled summaries, group checks and other background work']),
      acts: [{ el: gpOne('#btTabs [data-bt-tab="tasks"]') }], done: gpP1TaskList },
    { dwell: 2400, spot: () => $('btRuns'), t: L(['核对记录，返回对话', 'Review tasks and return to chat']), d: L(['核对任务状态与结果后，点击「对话」返回上一条回答', 'Check each task’s status and result, then select Chat to return to the reply']),
      acts: [{ el: gpOne('#btTabs [data-bt-tab="chat"]'), wait: 300 }], done: () => btTab === 'chat' && !!gpP1LastReply() },
    { fin: 1, spot: () => $('botPane'), t: L(['演示完成', 'Demo complete']), d: '' },
  ] },
  p5: { t: L(['双向接通外部 MCP 与本机 AI', 'Use MCP with external services and local AI']), d: L(['接入外部服务，并连接 Claude Code 和 Codex', 'Connect an external service, Claude Code and Codex.']), group: 'single', here: [L(['体验双向 MCP 示例', 'Try the two-way MCP demo']), L(['接外部服务并接入 Claude Code / Codex', 'Connect a service and try Claude Code or Codex.'])], sample: 1, entryPage: 'sc', allowedPages: ['sc'],
    hasReal: () => !!(state?.use?.mcp || (ext?.items || []).length),
    finish: {
      fresh: { d: L(['已演示外部服务和本机 MCP 配置。现在可接入你的 AI。', 'You’ve seen an external service and local MCP settings. Now you can connect your own AI client.']), primaryText: L(['配置囤囤鼠 MCP', 'Configure Nuttle MCP']), primaryRun: "gpP5Go('mcp')", secondaryText: L(['添加外部服务', 'Add external service']), secondaryRun: "gpP5Go('ext')" },
      veteran: { d: L(['已演示双向 MCP 接入和读取记录。可返回 AI 设置。', 'You’ve tried both connections and checked the access log. Return to your own AI settings.']), primaryText: L(['回到 AI 设置', 'Back to AI settings']), primaryRun: "gpP5Go('back')", secondaryText: L(['打开囤囤鼠 MCP', 'Open Nuttle MCP']), secondaryRun: "gpP5Go('mcp')" },
    },
    steps: [
    { dwell: 2000, spot: gpOne('#scNav a[data-g="scAi"]'), t: L(['进入 AI 设置分组', 'Open AI settings']), d: L(['点击左侧「AI」，管理外部服务、囤囤鼠 MCP 和权限', 'Choose AI on the left to manage external services, Nuttle MCP and permissions']),
      acts: [{ el: gpOne('#scNav a[data-g="scAi"]'), wait: 250 }], done: () => !!$('scAi')?.classList.contains('cur') },
    { dwell: 2000, spot: gpOne('#rowExt button[onclick="extOpen()"]'), t: L(['打开外部服务抽屉', 'Open external services']), d: L(['点击外部服务的「管理」，接入其他平台的 MCP 服务', 'Select Manage under External services to add an MCP service']),
      acts: [{ el: gpOne('#rowExt button[onclick="extOpen()"]'), until: () => gpOpen('drExt') && !$('extForm').hidden }], done: () => gpOpen('drExt') && !$('extForm').hidden, leave: gpP5FillExt },
    { dwell: 2000, spot: gpOne('#extFormFt button.pri'), t: L(['填写并连接外部 MCP', 'Connect the external MCP service']), d: L(['填入名称、HTTPS 地址和令牌，点击「保存并连接」', 'Review the sample name, HTTPS address and local token. Save and connect to load its tools.']), keep: gpP5FillExt,
      acts: [{ pre: gpP5FillExt, el: gpOne('#extFormFt button.pri'), until: () => !$('extList').hidden && !!document.querySelector('#extList .ext-caps') }],
      done: () => !$('extList').hidden && !!document.querySelector('#extList .ext-caps') },
    { read: 1, autoScroll: 1, spot: gpOne('#extList .ext-caps'), scrollTo: gpOne('#extList .ext-row.open'), t: L(['自动区分只读与改数据能力', 'Separate read access from changes']), d: L(['共 11 项能力。只读项直接调用，3 项写入操作单列。', 'There are 11 tools. Read-only tools run directly. The three that write data are listed separately.']) },
    { dwell: 1800, spot: gpOne('#drExt .dhd button[onclick*="drClose"]'), t: L(['关闭外部服务抽屉', 'Close external services']), d: L(['令牌仅存于本机凭据管理器。关闭面板，返回 AI 设置。', 'Tokens are kept in the system credential store. Close the panel to review the connection status.']),
      acts: [{ el: gpOne('#drExt .dhd button[onclick*="drClose"]'), wait: 300 }], done: () => !gpOpen('drExt') && ($('extSum')?.innerText || '').includes('青禾供应链知识库') },
    { dwell: 2000, spot: gpOne('#rowMcp button[onclick*="drMcp"]'), t: L(['打开囤囤鼠 MCP', 'Open Nuttle MCP']), d: L(['点击囤囤鼠 MCP 的「管理」，供外部 AI 读取本机数据', 'Choose Manage next to Nuttle MCP to see how other AI clients can access local data']),
      acts: [{ el: gpOne('#rowMcp button[onclick*="drMcp"]'), until: () => gpOpen('drMcp') && !!document.querySelector('#platSeg button[data-p="claude-code"].act') }],
      done: () => gpOpen('drMcp') && !!document.querySelector('#platSeg button[data-p="claude-code"].act') },
    { dwell: 2200, spot: () => $('platAct'), t: L(['一键添加到 Claude Code', 'Add Nuttle to Claude Code']), d: L(['本机 claude 命令将写入用户配置，新会话可读取数据', 'See how the local Claude command updates your settings for future sessions']),
      acts: [{ el: () => $('platAct'), wait: 650 }], done: () => !!smp.st.claudeAdded },
    { dwell: 2000, spot: gpOne('#platSeg button[data-p="codex"]'), t: L(['切换查看 Codex 配置', 'Switch to Codex']), d: L(['可接入多个客户端。切到 Codex 查看 TOML 配置。', 'Select Codex to inspect the TOML settings for that client.']),
      acts: [{ el: gpOne('#platSeg button[data-p="codex"]'), wait: 350 }], done: () => !!document.querySelector('#platSeg button[data-p="codex"].act') && ($('snipCode')?.textContent || '').includes('[mcp_servers.nuttle]') },
    { read: 1, dwell: 2400, spot: gpOne('#drMcp .snip'), t: L(['核对本机接入地址片段', 'Check the local address']), d: L(['各客户端经本机地址接入，AI 读到的内容会送往你所选的模型', 'Clients connect locally. Data they read can be sent to the model you choose.']) },
    { dwell: 1800, spot: gpOne('#drMcp button[onclick="showUsage()"]'), t: L(['查看 AI 可用工具清单', 'Review available tools']), d: L(['点击「可用工具」，查看外部 AI 可调用的本机工具', 'Open the tools list to see what an external AI client can call through MCP']),
      acts: [{ el: gpOne('#drMcp button[onclick="showUsage()"]'), until: () => gpOpen('dlgUsage') && !!document.querySelector('#usageBody table.tools') }], done: () => gpOpen('dlgUsage') && !!document.querySelector('#usageBody table.tools') },
    { autoScroll: 1, spot: () => $('usageBody'), scrollTo: gpOne('#dlgUsage .usage'), t: L(['浏览工具分组后关闭', 'Inspect tool groups']), d: L(['工具按读数据、知识和在做分组。关闭清单返回 MCP 面板。', 'Browse data, knowledge and work tools, then close the list to return to MCP.']),
      acts: [{ el: gpOne('#dlgUsage .dhd .dr-x'), wait: 300 }], done: () => !gpOpen('dlgUsage') },
    { dwell: 1800, spot: gpOne('#drMcp details.dr-fold:last-of-type > summary'), scrollTo: gpP5LogFold, t: L(['展开 AI 读取记录', 'Expand the access log']), d: L(['展开「AI 读取记录」，核对外部 AI 的每次读取', 'Every MCP read by an external AI client is logged. Expand the log to check it.']),
      acts: [{ el: gpOne('#drMcp details.dr-fold:last-of-type > summary'), wait: 450 }], done: () => !!gpP5LogFold()?.open && !!document.querySelector('#agentBody .it') },
    { dwell: 2400, spot: gpOne('#drMcp .dhd button[onclick*="drClose"]'), scrollTo: () => $('agentBody'), t: L(['核对调用记录并关闭', 'Check the calls and close the panel']), d: L(['记录按工具合并次数并标出条数与时间，核对后关闭抽屉回到设置', 'The log groups calls by tool and shows counts and times. Close the panel to return to settings.']),
      acts: [{ el: gpOne('#drMcp .dhd button[onclick*="drClose"]'), wait: 300 }], done: () => !gpOpen('drMcp') && ($('mcpSum')?.innerText || '').includes(L(['最近读取', 'Last read'])) },
    { read: 1, dwell: 2400, spot: () => $('rowPolicy'), scrollTo: () => $('rowPolicy'), t: L(['按需调节 AI 权限边界', 'Adjust AI permissions']), d: L(['默认 9 类须批准，2 类直接执行。可改为每次写入前询问。', 'In this example, nine categories need approval and two run directly. You can require approval for each write.']) },
    { fin: 1, spot: () => $('scAi'), t: L(['演示完成', 'Demo complete']), d: '' },
  ] },
  p3: { t: L(['客户需求评估与转项目', 'Turn a client brief into a project']), d: L(['查看示例：贴入客户需求，自动对照经验评估，勾选后建立项目', 'Compare a request with past work, select the scope and create a project.']), group: 'single', here: [L(['体验需求评估转项目示例', 'Try the assessment demo']), L(['粘贴客户需求出人天评估并一键建项目', 'Estimate effort in person-days and create a project from the brief.'])], sample: 1, entryPage: 'kb', allowedPages: ['kb', 'wk'],
    hasReal: () => !!(kn?.d && ((kn.d.assess_open || 0) > 0 || (kn.d.cases || 0) > 0 || (kn.d.abilities || []).length > 0)),
    finish: {
      fresh: { get d() { return gp?.hadLlm ? L(['在知识页贴入需求，可对照过往经验评估并创建项目', 'Paste a brief in Knowledge to compare it with past work and start a project']) : L(['连接对话模型后，可在知识页贴入需求进行评估', 'Connect a chat model, then paste a brief in Knowledge to assess it']); },
        get primaryText() { return gp?.hadLlm ? L(['去知识页贴需求', 'Paste my brief']) : L(['接模型', 'Connect model']); }, get primaryRun() { return gp?.hadLlm ? "gpP3Go('ask')" : "gpP3Go('llm')"; }, secondaryText: L(['退出演示', 'Leave demo']), secondaryRun: 'smpOff(true)' },
      veteran: { d: L(['已演示需求评估、对照案例和转成项目。可返回知识页。', 'You’ve reviewed a brief, compared cases and created a sample project. Return to your knowledge base.']), primaryText: L(['回到我的知识', 'Back to my knowledge base']), primaryRun: "gpP3Go('back')", secondaryText: L(['看评估和案例', 'View assessments and cases']), secondaryRun: "gpP3Go('records')" },
    },
    steps: [
    { read: 1, dwell: 2400, spot: gpOne('#knView .pane-box.full .pane-scroll'), t: L(['已有项目经验与案例积累', 'Review past work']), d: L(['列出 6 项过往能力及验证状态，供评估参考', 'Review six capabilities from earlier projects and see how well each has been verified']) },
    { dwell: 2000, spot: gpOne('#knView a.f-go[onclick="knRecords()"]'), t: L(['查看历史评估与案例', 'Browse assessments and cases']), d: L(['点击「看评估和案例」，过往交付案例与估时对比均集中在此备查', 'Open assessments and cases to compare past deliveries with their estimates']),
      acts: [{ el: gpOne('#knView a.f-go[onclick="knRecords()"]'), until: () => !!document.querySelector('#knView table.pj-tb tbody tr') }], done: () => !!document.querySelector('#knView table.pj-tb tbody tr') },
    { dwell: 2200, spot: gpOne('#knView table.pj-tb tbody tr:first-child'), t: L(['打开一篇已验证案例', 'Open a verified case']), d: L(['转成项目后，评估和案例合为一行。打开可对比预估和实际人天。', 'After conversion, the assessment and case share a row. Open it to compare estimated and actual person-days.']),
      acts: [{ el: gpOne('#knView table.pj-tb tbody tr:first-child'), until: () => !!document.querySelector('#knView .kn-rd .kn-body') }], done: () => !!document.querySelector('#knView .kn-rd .kn-body') },
    { autoScroll: 1, spot: gpOne('#knView .kn-rd'), scrollTo: gpOne('#knView .kn-rd'), t: L(['浏览案例后返回首页', 'Read the case and return']), d: L(['案例列出需求、做法、效果和原话。返回首页贴入新需求。', 'Review the client’s request, solution, outcome and quotes. Return to the start to paste a new brief.']),
      acts: [{ el: gpOne('#kbBack button.pf-back'), until: () => kn.v === 'home' }, { el: gpKnSeg(3), until: () => !!document.querySelector('#knView form.kn-ask textarea[name="q"]') }], done: () => !!document.querySelector('#knView form.kn-ask textarea[name="q"]'), leave: gpP3FillReq },
    { dwell: 2200, spot: gpOne('#knView form.kn-ask'), t: L(['粘贴客户需求并提交', 'Submit a client request']), d: L(['在顶部贴入客户原话并提问，模型会识别新需求并发起评估', 'Paste the client’s words at the top. The model distinguishes a question from a new brief.']), keep: gpP3FillReq,
      acts: [{ pre: gpP3FillReq, el: gpOne('#knView form.kn-ask button.pri'), until: () => !!document.querySelector('#knView .kn-busy') }], done: () => !!document.querySelector('#knView .kn-busy') },
    { dwell: 2400, spot: gpOne('#knView .kn-busy'), t: L(['识别为需求并后台评估', 'Assess the new brief']), d: L(['模型会在后台对照经验评估新需求，通常需要 1 至 2 分钟', 'The configured model compares the brief with past work. This usually takes one to two minutes.']),
      acts: [{ pre: gpP3FinishAssess }], done: () => !!document.querySelector('#knView .kn-big') },
    { read: 1, dwell: 2400, spot: gpOne('#knView .kn-big'), scrollTo: gpOne('#knView .kn-as-hd'), t: L(['总人天与一句话结论', 'Check effort and the conclusion']), d: L(['评估完成后自动打开详情，顶部列出总人天、待估项和结论', 'The summary shows estimated person-days, outstanding estimates and the main finding']) },
    { read: 1, autoScroll: 1, spot: gpOne('#knView table.kn-tb'), scrollTo: gpOne('#knView table.kn-tb'), t: L(['逐项核对结论与依据', 'Verify each finding']), d: L(['6 个功能点分为现成、改造、新做和有前提，浅底标出有前提项', 'Check the six features. Shading marks prerequisites. The others are ready or need changes or new work.']) },
    { read: 1, autoScroll: 1, spot: gpOne('#knView .kn-3'), scrollTo: gpOne('#knView .kn-3'), t: L(['要问客户的、风险与参考', 'Check questions, risks and references']), d: L(['下方三栏列出待问客户的问题、风险和接单参考', 'Review questions for the client, risks and terms to consider before accepting']) },
    { dwell: 1800, spot: gpOne('#knView .kn-as-hd button.pri[onclick="knConvert()"]'), scrollTo: gpOne('#knView .kn-as-hd'), t: L(['一键转成项目', 'Create a project from the assessment']), d: L(['核对范围后点击「转成项目」，评估明细将带入项目', 'Confirm the scope and choose Convert to project to carry the breakdown into the project']),
      acts: [{ el: gpOne('#knView .kn-as-hd button.pri[onclick="knConvert()"]'), until: () => gpOpen('dlgKnCv') && !!$('knCvGoB') }], done: () => gpOpen('dlgKnCv') && !!$('knCvGoB') },
    { dwell: 2000, spot: gpOne('#dlgKnCv #knCvB'), t: L(['核对勾选范围与有前提项', 'Review scope and prerequisites']), d: L(['有前提项默认不选，可展开核对原因。底栏合计已选人天。', 'Items with prerequisites start unchecked. Review why and check the total person-days below.']),
      acts: [{ el: gpOne('#dlgKnCv .cv-pt details > summary'), wait: 1100, until: () => !!document.querySelector('#dlgKnCv .cv-pt details[open]') }, { el: gpOne('#dlgKnCv details.cv-q > summary'), wait: 1000, until: () => !!document.querySelector('#dlgKnCv details.cv-q[open]') }],
      done: () => !!document.querySelector('#dlgKnCv details.cv-q[open]') },
    { dwell: 1800, spot: () => $('knCvGoB'), t: L(['创建项目并同步建案例', 'Create the project and a linked case']), d: L(['点击「创建项目」，生成看板需求、待办和关联案例', 'Choose Create project to add requirements and tasks to the board and save a linked case']),
      acts: [{ el: () => $('knCvGoB'), until: () => !gpOpen('dlgKnCv') && view === 'wk' && !!document.querySelector('#wkBd') }], done: () => !gpOpen('dlgKnCv') && view === 'wk' && !!document.querySelector('#wkBd') },
    { read: 1, dwell: 3200, spot: () => $('wkBd'), scrollTo: () => $('wkBd'), t: L(['评估范围已落入项目看板', 'Check the project board']), d: L(['5 项估时已记入「要做」，待问客户的问题列入「今天」', 'Five features are in To do with estimates. Questions for the client are grouped under Today on Home.']) },
    { fin: 1, spot: () => $('wkBd'), t: L(['演示完成', 'Demo complete']), d: '' },
  ] },
};
let gp = null, gpTimer = null;
let gpGen = 0;
new ResizeObserver(() => {
  if (smp) document.body.style.setProperty('--smp-room', ($('smpDock').offsetHeight + 32) + 'px');
}).observe($('smpDock'));
function gpStart(id) {
  gpHide();
  if (chatInFlight.size) return toast(L(['消息发送中，完成后可打开演示', 'Open the demo after the message finishes sending.']));
  if (!smp) resumeSave();
  const hadLlm = !!(state?.use?.llm || sdkData?.config?.nativeModel);
  if (smp) smpOff(false);
  gp = { id, i: 0, ctx: {}, gen: ++gpGen, auto: false, due: 0, cx: innerWidth / 2, cy: innerHeight - 140, hadLlm, hadReal: !!GP[id].hasReal?.(hadLlm) };
  smpOn(id); tab(GP[id].entryPage || 'pj');
  clearInterval(gpTimer); gpTimer = setInterval(gpTick, 100); gpTick();
}
function gpEnd(finished) {
  const id = gp?.id; gp = null; gpGen++; clearInterval(gpTimer); gpTimer = null;
  if (finished && id) guideSet({ gp_done: [...new Set([...(state.guide?.gp_done || []), id])] });
}
function gpNext() { if (!gp) return; gp.i = Math.min(gp.i + 1, GP[gp.id].steps.length - 1); gp.due = 0; gp.scrolled = false; gp.flow = null; gpTick(); gpEnter(); }
// 进到一步：要读的长内容，等 0.25 秒后一次性平滑滚到这一轮开头（距顶 12px），之后滚动交还给用户
async function gpEnter() {
  const g = gp?.gen, i = gp?.i, st = gp && GP[gp.id].steps[i]; if (!st?.scrollTo) return;
  await gpW(250); if (!gp || gp.gen !== g || gp.i !== i) return;
  const t = st.scrollTo(), box = t && gpBox(t); if (!box) return;
  box.scrollTo({ top: box.scrollTop + t.getBoundingClientRect().top - box.getBoundingClientRect().top - 12, behavior: 'smooth' });
}
// 元素所在的滚动容器
const gpBox = e => { for (let a = e.parentElement; a && a !== document.body; a = a.parentElement) if (a.scrollHeight > a.clientHeight + 4 && /(auto|scroll)/.test(getComputedStyle(a).overflowY)) return a; return null; };
// 这一步自动播放停多久：写了 dwell 用它；只看的步按字数（最短 2.8 秒、最长 7.5 秒）；其余 1.4 秒
const gpDwell = st => st.dwell || (st.read ? Math.min(7500, Math.max(2800, 1800 + Math.round(((st.spot?.()?.innerText) || '').length * 10))) : 1400);
// 自动播放、长内容：顶上停 0.4 → 用 1.8 秒匀速滚到底 → 底下停剩下的
async function gpFlow(st) {
  const g = gp.gen, i = gp.i, alive = () => gp && gp.gen === g && gp.i === i && gp.auto;
  const t = st.spot?.(), box = t && gpBox(t), total = gpDwell(st);
  if (!box || t.getBoundingClientRect().height <= box.clientHeight + 40) return;
  await gpW(total * 0.4); if (!alive()) return;
  const from = box.scrollTop, to = box.scrollTop + t.getBoundingClientRect().bottom - box.getBoundingClientRect().bottom + 12, t0 = performance.now();
  while (alive()) { const k = Math.min(1, (performance.now() - t0) / 1800); box.scrollTop = from + (to - from) * k; if (k >= 1) break; await gpW(16); }
}
function gpAuto() { if (!gp || gp.failed || fcMQ.matches) return; gp.auto = !gp.auto; gp.due = 0; gpTick(); }
// 假光标点一下：移过去（320ms）→ 按下，带一圈涟漪（180ms）
async function gpClick(e, alive) {
  const c = $('smpCursor'), r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
  c.style.transform = `translate(${gp.cx}px,${gp.cy}px)`; c.classList.add('on'); await gpW(20);
  if (!alive()) return;
  gp.cx = x; gp.cy = y; c.style.transform = `translate(${x}px,${y}px)`; await gpW(320);
  if (!alive()) return;
  c.classList.add('dn'); await gpW(180); c.classList.remove('dn');
}
// 「下一步」：这一步要点的地方由假光标依次点过去，等结果出现，再进下一步
async function gpAct() {
  if (!gp || gp.acting || fcMQ.matches) return;
  if (gp.failed) {
    const { id, hadReal, hadLlm } = gp;
    gpStart(id);
    if (gp) Object.assign(gp, { hadReal, hadLlm });
    return;
  }
  if (smp?.st.busy) return;
  const g = gp.gen, i = gp.i, st = GP[gp.id].steps[i], alive = () => !!gp && gp.gen === g && gp.i === i;
  if (st.fin) return;
  const waitForWindow = async () => {
    while (alive() && fcMQ.matches) await gpW(120);
    return alive();
  };
  gp.acting = true; gp.due = 0; gpTick();
  try {
    for (const op of st.acts || []) {
      if (!await waitForWindow()) return;
      op.pre?.();
      if (!op.el) continue;
      const control = () => {
        const el = op.el();
        return el?.isConnected && el.getClientRects().length && !el.disabled ? el : null;
      };
      let el = control();
      for (let k = 0; !el && k < 30; k++) {
        await gpW(100);
        if (!await waitForWindow()) return;
        el = control();
      }
      if (!el) throw Error('Demo control unavailable');
      await gpClick(el, alive); if (!await waitForWindow()) return;
      const current = control();   // 轮询重绘后原节点可能已脱离页面
      if (!current) throw Error('Demo control changed');
      current.click();
      await gpW(op.wait ?? 250);
      if (!await waitForWindow()) return;
      for (let k = 0; k < 60 && op.until && !op.until(); k++) {
        await gpW(100);
        if (!await waitForWindow()) return;
      }
      if (op.until && !op.until()) throw Error('Demo action did not finish');
    }
    $('smpCursor').classList.remove('on');
    for (let k = 0; k < 600 && alive() && st.done && !st.done(); k++) {
      await gpW(100);
      if (!await waitForWindow()) return;
    }
    if (!await waitForWindow()) return;
    if (alive() && st.done && !st.done()) throw Error('Demo step did not finish');
    if (alive()) st.leave?.();
  } catch (x) {
    if (alive()) { gp.failed = x.message || true; gp.auto = false; console.warn(x); }
  } finally {
    if (alive()) {
      gp.acting = false;
      $('smpCursor').classList.remove('on', 'dn');
      if (gp.failed) gpTick(); else gpNext();
    }
  }
}
// 每 0.1 秒：台子上的字和按钮状态、高亮框的位置、弹窗后面的暗层、自动播放的计时
function gpTick() {
  if (!gp || !smp) return;
  const steps = GP[gp.id].steps, st = steps[gp.i], busy = !!smp.st.busy && !gp.failed, off = !!gp.acting || busy, dock = $('smpDock').getBoundingClientRect();
  const compact = fcMQ.matches;
  if (compact) { gp.auto = false; gp.due = 0; gp.scrolled = false; }
  const fin = compact ? {
    d: L(['切回完整窗口或拉宽窗口，继续当前步骤', 'Switch to the full window or widen it to continue this step']),
    primaryText: L(['完整窗口', 'Full window']), primaryRun: 'focusMode(false)',
    secondaryText: L(['退出演示', 'Leave']), secondaryRun: 'smpOff(true)'
  } : st.fin ? GP[gp.id].finish[gp.hadReal ? 'veteran' : 'fresh'] : null, waitAuto = gp.auto && !off && !st.fin;
  const left = waitAuto && gp.due ? Math.max(0, Math.ceil((gp.due - Date.now()) / 1000)) : null;
  $('smpStep').textContent = `${gp.i + 1} / ${steps.length}` + (left != null ? ` · ${left}s` : ''); $('smpPg').style.width = (gp.i + 1) / steps.length * 100 + '%';
  const title = compact ? L(['演示已暂停', 'Demo paused']) : st.t;
  if ($('smpT').textContent !== title) $('smpT').textContent = title;
  const d = gp.failed && !compact ? L(['本步未完成。可重新开始演示，或退出后重试。', 'This step didn’t finish. Restart the demo or leave and try again.']) : fin ? fin.d : st.d; if ($('smpD').textContent !== d) { $('smpD').textContent = d; $('smpD').title = d; }
  const nb = $('smpNext'), txt = gp.failed && !compact ? L(['重新开始', 'Restart']) : fin ? fin.primaryText : busy ? L(['生成中…', 'Writing…']) : gp.acting ? L(['演示中…', 'Showing…']) : L(['下一步', 'Next']);
  if (nb.textContent !== txt) nb.textContent = txt;
  nb.disabled = off && !fin; nb.classList.toggle('fin', !!fin); nb.classList.toggle('still', waitAuto); nb.setAttribute('onclick', fin ? fin.primaryRun : 'gpAct()');
  const qb = $('smpQuit'), qt = fin ? fin.secondaryText : L(['退出演示', 'Leave']); if (qb.textContent !== qt) qb.textContent = qt; qb.setAttribute('onclick', fin ? fin.secondaryRun : 'smpOff(true)');
  const ab = $('smpAuto'); ab.hidden = compact || !!st.fin || !!gp.failed; ab.textContent = gp.auto ? L(['暂停', 'Pause']) : L(['自动播放', 'Autoplay']); ab.disabled = off && !gp.auto;
  if (compact) return;
  if (!off && !gp.failed) st.keep?.();
  $('smpDim').hidden = !document.querySelector('dialog[open]');
  // 高亮框：贴着目标外扩 4px，不越过台子
  const sp = $('smpSpot'), dlg = [...document.querySelectorAll('dialog[open]')].sort((a, b) => b.style.zIndex - a.style.zIndex)[0]; let e = st.spot?.();
  if (e && dlg && !dlg.contains(e)) e = st.acts?.map(a => a.el?.()).find(x => x && dlg.contains(x)) || e;   // 目标被弹窗挡着：先框弹窗里要点的那个（一般是关闭）
  if (e && e.isConnected && e.getClientRects().length) {
    const r = e.getBoundingClientRect(), bx = e.id === 'asFeed' ? null : gpBox(e);
    const br = bx?.getBoundingClientRect();
    const y0 = Math.max(6, br?.top ?? 0), y1 = Math.min(dock.top - 10, br?.bottom ?? dock.top);
    const x0 = Math.max(6, br?.left ?? 0), x1 = Math.min(innerWidth - 6, br?.right ?? innerWidth);
    // 列表和技能详情可能在各自的滚动区内。只在进入这一步时定位一次，之后由用户滚动。
    const outside = r.top < y0 - 1 || r.bottom > y1 + 1 || r.left < x0 - 1 || r.right > x1 + 1;
    if (!gp.scrolled && !off && !st.scrollTo && outside && r.height < dock.top - 40) {
      gp.scrolled = true;
      e.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'smooth' });
    }
    const top = Math.max(y0, r.top - 4), bottom = Math.min(y1, r.bottom + 4);
    const left = Math.max(x0, r.left - 4), right = Math.min(x1, r.right + 4);
    sp.hidden = bottom - top < 8 || right - left < 8;
    if (!sp.hidden) sp.style.cssText = `left:${left}px;top:${top}px;width:${right - left}px;height:${bottom - top}px`;
  } else sp.hidden = true;
  // 自动播放：动作步停 1.4 秒、只看的步停 3.2 秒；到最后一步自己停
  if (st.fin) gp.auto = false;
  if (gp.auto && !off && !st.fin) {
    if (!gp.due) { gp.due = Date.now() + gpDwell(st); if (st.autoScroll && !gp.flow) gp.flow = gpFlow(st); }
    if (Date.now() >= gp.due) gpAct();
  }
}
// 演示期间的键盘：空格 / 回车 / → 等于点「下一步」（最后一步空格不算，防误触；自动播放时空格是暂停），Esc 退出演示
addEventListener('keydown', ev => {
  if (!smp || !gp || ev.isComposing || ev.keyCode === 229) return;
  if (ev.key === 'Tab') {
    const buttons = [...$('smpDock').querySelectorAll('button:enabled')].filter(b => b.getClientRects().length);
    if (buttons.length) {
      ev.preventDefault(); ev.stopPropagation();
      const current = buttons.indexOf(document.activeElement);
      const start = current < 0 && ev.shiftKey ? 0 : current;
      buttons[(start + (ev.shiftKey ? -1 : 1) + buttons.length) % buttons.length].focus();
    }
    return;
  }
  if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); return smpOff(true); }
  if (![' ', 'Enter', 'ArrowRight'].includes(ev.key)) return;
  if (ev.key !== 'ArrowRight' && ev.target.closest?.('#smpDock button')) {
    ev.stopPropagation();
    return;
  }
  ev.preventDefault(); ev.stopPropagation();
  const st = GP[gp.id].steps[gp.i];
  if (gp.auto && ev.key === ' ') return gpAuto();
  if (st.fin) return;
  gpAct();
}, true);
// 页面只看不可点，但长内容要能用滚轮翻：挡板接到滚轮后，转给它下面那一层里能滚的那个
addEventListener('wheel', ev => {
  if (!smp || ev.target !== $('smpShield')) return;
  const under = document.elementsFromPoint(ev.clientX, ev.clientY).find(x => !['smpShield', 'smpSpot', 'smpCursor', 'smpDim'].includes(x.id));
  for (let a = under; a && a !== document.body; a = a.parentElement) if (a.scrollHeight > a.clientHeight + 4 && /(auto|scroll)/.test(getComputedStyle(a).overflowY)) { a.scrollTop += ev.deltaY; break; }
}, { passive: true, capture: true });
// 演示期间弹窗不进最上层：进了最上层，它外面的一切（包括演示台）都点不到
const smpShowModal = HTMLDialogElement.prototype.showModal;
// 示例里弹窗不进顶层（演示台要在它上面）：后开的往上叠，不然按代码先后被压在先开的下面
// 每次打开都从顶上开始：浏览器记着上一份内容滚到哪，换一份打开就落在半截
HTMLDialogElement.prototype.showModal = function () {
  if (!smp) smpShowModal.call(this);
  else { this.show(); this.style.zIndex = 1000 + document.querySelectorAll('dialog[open]').length; }
  for (const b of this.querySelectorAll('.dbd,.th,#thLeft,#thList')) b.scrollTop = 0;
};
// 帮助按钮的菜单：进行中的引导在最上面；本页导览；黄金路径
function gpHide(restore = false) {
  if ($('gpMenu').hidden) return;
  $('gpMenu').hidden = true;
  $('ndsSpace').removeAttribute('aria-expanded');
  if (restore) $('ndsSpace').focus({preventScroll:true});
}
function gpMenu() {
  const m = $('gpMenu'); if (!m.hidden) return gpHide(true);
  const done = state?.guide?.gp_done || [], tour = (TOURS[view] || []).some(([el]) => { const e = document.querySelector(el); return e && (e.offsetParent || e.closest('.sc-grp')); });   // 一步都指不到的页不给「本页导览」；vis() 会切设置的分组，这里不能用
  const btn = ([id, x]) => `<button onclick="gpStart('${id}')"><b>${x.t}${done.includes(id) ? ' ✓' : ''}</b><small>${x.d}</small></button>`, all = Object.entries(GP);
  const here = all.filter(([, x]) => x.group === 'single' && x.entryPage === view).map(([id, x]) => [id, { t: x.here[0], d: x.here[1] }]);
  put(m, `<button onclick="gpHide();drOpen('drGuide')"><b>${W('上手清单','Getting started')}</b><small>${esc(gdNote||W('查看引导','View guide'))}</small></button><h4>${L(['我', 'Me'])}</h4><button onclick="gpHide();nwSubGo('me')"><b>${L(['我的 AI 画像', 'My AI portrait'])}</b></button>` + (tour || here.length ? `<h4>${L(['本页', 'This page'])}</h4>${tour ? `<button onclick="gpHide();pageTour(view)"><b>${L(['本页导览', 'Tour this page'])}</b></button>` : ''}${here.map(btn).join('')}` : '')
    + `<h4>${L(['黄金路径', 'Guided projects'])}</h4>` + all.filter(([, x]) => x.group !== 'single').map(btn).join('')
    + `<h4>${L(['单页玩法', 'Quick demos'])}</h4>` + all.filter(([, x]) => x.group === 'single').map(btn).join(''));
  m.hidden = false;
  $('ndsSpace').setAttribute('aria-expanded', 'true');
  placeMenu(m, $('ndsSpace'));
  m.scrollTop = 0;
  m.querySelector('button')?.focus({preventScroll:true});
}
function gpDismissOutside(e) {
  if (!e.target.closest?.('#ndsSpace,#gpMenu')) gpHide();
}
document.addEventListener('pointerdown', gpDismissOutside, true);
document.addEventListener('focusin', gpDismissOutside);
window.addEventListener('resize', () => {
  if (!$('gpMenu').hidden) placeMenu($('gpMenu'), $('ndsSpace'));
});
window.addEventListener('keydown', e => {
  const m = $('gpMenu');
  if (m.hidden || e.isComposing || e.keyCode === 229) return;
  if (e.key === 'Escape') {
    e.preventDefault(); e.stopPropagation(); gpHide(true);
  } else if (['ArrowUp','ArrowDown','Home','End'].includes(e.key)) {
    e.preventDefault(); e.stopPropagation();
    const a = [...m.querySelectorAll('button')], i = a.indexOf(document.activeElement);
    const n = e.key === 'Home' ? 0 : e.key === 'End' ? a.length - 1 : (i + (e.key === 'ArrowUp' ? -1 : 1) + a.length) % a.length;
    a[n]?.focus();
  }
}, true);

