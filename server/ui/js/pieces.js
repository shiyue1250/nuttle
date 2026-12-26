// ── 成品：产出层的统一容器——Markdown 正文、带出处的引用、状态、版本；在做的出稿也在这里 ──
const PC_KIND = { article: ['图文', 'Article'], xhs: ['小红书', 'RedNote'], script: ['口播稿', 'Script'], storyboard: ['分镜', 'Storyboard'], video: ['视频', 'Video'], report: ['报告', 'Report'], case: ['案例', 'Case'], assess: ['需求评估', 'Assessment'], other: ['其他', 'Other'] };
// 资料类成品（项目过程里攒下的文档，不往外发）：不显示「草稿 / 待发 / 已发」，不算进待处理
const PC_ICON = { article: 'doc', xhs: 'layout', script: 'type', storyboard: 'tiles', video: 'tri', report: 'board', case: 'star', assess: 'check', other: 'doc' };
const PC_DOC = new Set(['report', 'assess', 'case']);
const PC_ST = { draft: ['草稿', 'Draft'], ready: ['待发', 'Ready'], published: ['已发', 'Published'] };
let pc = { items: [], cur: null, mode: 'view', solo: false, dirty: false, dirtyT: false, fail: new Set(), sec: null, want: null, saving: null, shares: [], ver: null, railOff: { 1: true, 0: false }[localStorage.getItem('pcRailOff')] ?? null };
const pcRailHid = () => pc.railOff ?? true;   // 右边的来源栏要点开才有
// Remember the item and its offset, even if newer pieces change the page boundary.
let pcRequest = 0, pcPreviewRequest = 0, pcOrigin = null, pcReturning = null;
function pcRemember(id) {
  const list = $('pcGBody'), row = $('piece-' + id);
  if (view !== 'pc' || !list || !row || !list.contains(row)) return;
  pcOrigin = {id, generation:teamPageGeneration, top:list.scrollTop,
    offset:row.getBoundingClientRect().top - list.getBoundingClientRect().top};
}
function pcRestoreRow() {
  const pos = pcReturning, list = $('pcGBody');
  if (!pos || !list) return;
  pcReturning = null;
  if (pos.generation !== teamPageGeneration || view !== 'pc') return;
  const row = $('piece-' + pos.id);
  list.scrollTop = pos.top;
  if (!row || !list.contains(row)) {
    list.tabIndex = -1; list.focus({preventScroll:true});
    toast(L(['原成品已不在筛选结果中','This piece is no longer in the results']));
    return;
  }
  list.scrollTop += row.getBoundingClientRect().top - list.getBoundingClientRect().top - pos.offset;
  row.focus({preventScroll:true});
  row.classList.add('pc-returned');
  setTimeout(() => row.classList.remove('pc-returned'), 2200);
}
// Resolve by the renderer's title, type and row count. Never pair charts by list position.
function pcChartModels(markdown) {
  const models = new Map();
  for (const block of markdown.matchAll(/^```卡片\s*(走势|柱状|占比)[ \t]*\r?\n([\s\S]*?)^```[ \t]*\r?$/gm)) {
    const meta = new Map(), rows = [], kind = block[1];
    const split = s => s.split(/[|｜]/).map(x => x.trim());
    for (const line of block[2].split('\n')) {
      const m = line.trim().match(/^(标题|单位|列|出处)\s*[：:]\s*(.*)$/);
      if (m) meta.set(m[1],m[2]);
      else if (/[|｜]/.test(line)) rows.push(split(line));
    }
    const value = x => {
      const number = (x || '').replace(/[%％]+$/,'').replace(/[,， ]/g,'');
      return number && Number.isFinite(+number) ? +number : null;
    };
    const numeric = rows.map(row => row.slice(1).map(value));
    const valid = numeric.filter(row => row.some(x => x != null)).length;
    if (!valid) continue;
    const title = meta.get('标题') || kind, id = `${title}：${kind}，${valid}` + ' 行数据';   // 和 pieces.rs 写在图上的 aria-label 一字不差，靠它配对
    const model = {kind,title,rows,numeric,valid,unit:meta.get('单位') || '',head:split(meta.get('列') || ''),source:meta.get('出处') || ''};
    models.set(id,models.has(id) ? null : model);
  }
  return models;
}
function pcChartTable(model) {
  const {rows,head,unit} = model;
  const cols = rows.reduce((n,r) => Math.max(n,r.length),head.length);
  const table = document.createElement('table'), tr = table.createTHead().insertRow();
  for (let i=0;i<cols;i++) {
    const th = document.createElement('th');
    th.scope = 'col';
    th.textContent = (head[i] || (i ? L(['数值','Value']) + ' ' + i : L(['项目','Item']))) + (i && unit ? ' · ' + unit : '');
    tr.append(th);
  }
  const body = table.createTBody();
  for (const row of rows) {
    const line = body.insertRow();
    for (let i=0;i<cols;i++) line.insertCell().textContent = row[i] || '—';
  }
  return table;
}
// The export omits periods that have no samples in any series. Show the gaps in the reader.
function pcMissingPeriods(svg, model) {
  const {rows,numeric,head,unit} = model;
  const values = numeric.flat().filter(x => x != null);
  const min = values.reduce((a,b) => Math.min(a,b),0), max = values.reduce((a,b) => Math.max(a,b),0);
  const x = i => 60 + i * 510 / Math.max(rows.length-1,1);
  const y = v => 208 - 178 * (v-min) / (max-min || 1);
  const rendered = document.createElementNS(svg.namespaceURI,'svg');
  rendered.setAttribute('viewBox','0 0 640 254');
  rendered.setAttribute('class','nt-chart pc-gaps');
  rendered.setAttribute('role','img');
  rendered.setAttribute('aria-label',svg.getAttribute('aria-label'));
  const add = (name,attrs,label) => {
    const n = document.createElementNS(svg.namespaceURI,name);
    for (const [k,v] of Object.entries(attrs)) n.setAttribute(k,v);
    if (label != null) n.textContent = label;
    rendered.append(n); return n;
  };
  for (let i=0;i<=4;i++) {
    const val = min+(max-min || 1)*i/4;
    add('line',{x1:60,x2:570,y1:y(val),y2:y(val),stroke:'var(--line-2)'});
    add('text',{x:52,y:y(val)+4,'text-anchor':'end'},+val.toFixed(2));
  }
  for (const i of [0,rows.length-1]) add('text',{x:x(i),y:237,'text-anchor':i?'end':'start'},rows[i][0]);
  const colors = ['var(--brand)','var(--acorn)','var(--alert)','var(--ink-2)'];
  colors.forEach((color,j) => {
    let path = '', connected = false;
    numeric.forEach((r,i) => {
      const v = r[j];
      if (v == null) { connected = false; return; }
      path += (connected?'L':'M') + x(i) + ' ' + y(v);
      connected = true;
      const point = add('circle',{cx:x(i),cy:y(v),r:3,fill:color});
      const tip = document.createElementNS(svg.namespaceURI,'title');
      tip.textContent = rows[i][0] + ' · ' + (head[j+1] || '') + ' ' + v + unit;
      point.append(tip);
    });
    if (path) add('path',{d:path,fill:'none',stroke:color,'stroke-width':2});
  });
  svg.replaceWith(rendered);
  return rendered;
}
function pcChartTools(svg, model, details) {
  const bar = document.createElement('div');
  bar.className = 'pc-chart-tools';
  const add = (label,action) => {
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'mini'; b.textContent = label;
    b.onclick = action; bar.append(b); return b;
  };
  if (model) {
    const gap = model.kind === '走势' && model.valid !== model.rows.length;
    if (gap) svg = pcMissingPeriods(svg,model);
    const meta = document.createElement('span');
    meta.textContent = [model.kind === '走势' && model.rows[0][0] + ' – ' + model.rows.at(-1)[0], model.unit,
      gap && L(['缺测处断开','Missing periods shown as gaps'])].filter(Boolean).join(' · ');
    bar.append(meta);
    const box = document.createElement('div'); box.className = 'pc-chart-table'; box.hidden = true;
    const toggle = add(L(['数据表','Data table']), () => {
      if (!box.firstChild) box.append(pcChartTable(model));
      box.hidden = !box.hidden;
      toggle.setAttribute('aria-expanded',String(!box.hidden));
    });
    toggle.setAttribute('aria-expanded','false');
    details.before(box);
    box.before(bar);
  } else details.before(bar);
  add(L(['放大图表','Enlarge']), () => {
    const dlg = $('pcZoom'), plot = svg.cloneNode(true);
    $('pcZoomTitle').textContent = model?.title || svg.getAttribute('aria-label')?.replace(/：[^：]*$/, '') || L(['图表','Chart']);
    $('pcZoomBody').replaceChildren(plot);
    if (model) $('pcZoomBody').append(pcChartTable(model));
    dlg.showModal(); $('pcZoomBody').scrollTop = 0;
  });
}

function pcChartSources(pv, c, version, markdown) {
  const models = pcChartModels(markdown);
  for (const svg of pv.querySelectorAll('svg.nt-chart')) {
    const frame = svg.parentElement, source = frame.nextElementSibling;
    const label = source?.matches('p') ? source.textContent.trim() : '';
    const model = models.get(svg.getAttribute('aria-label'));
    const refs = new Set();
    if (label && !version) {
      for (const r of c.refs) if (r.label === label || r.ref === label) refs.add(r.ref);
      const link = model?.source.match(/^\[([^\]]+)\]\((nuttle[^)]+)\)$/);
      if (link && link[1] === label) refs.add(link[2]);
    }
    const details = document.createElement('details'), summary = document.createElement('summary');
    details.className = 'pc-chart-source';
    summary.textContent = L(['图表出处','Chart source']) + ' · ' + (label || L(['未标注','Not provided']));
    details.append(summary);
    const ref = [...refs][0];
    if (refs.size === 1 && /^nuttle(?:@[^:]+)?:[^/]+\/[^/]+\/.+/.test(ref)) {
      const record = c.refs.find(r => r.ref === ref);
      if (record?.quote) {
        const quote = document.createElement('blockquote'); quote.textContent = record.quote;
        details.append(quote);
      }
      const link = document.createElement('button');
      link.type = 'button'; link.className = 'mini'; link.textContent = L(['查看原文 ›','Open original ›']);
      link.onclick = () => pcRef(ref);
      details.append(link);
    } else {
      const note = document.createElement('p');
      note.textContent = version ? L(['历史版本仅显示当时的出处文字','Only the original source text is available for this version'])
        : L(['没有可唯一定位的原文链接','No unique source link available']);
      details.append(note);
    }
    if (label) source.replaceWith(details); else frame.after(details);
    pcChartTools(svg,model,details);
  }
}

async function pcLoad(id) {
  const seq = ++pcRequest, generation = teamPageGeneration;
  const stale = () => seq !== pcRequest || generation !== teamPageGeneration;
  const want = id ?? pc.want ?? (pc.solo ? pc.cur?.id : null);
  pc.want = null;
  pcWebClose();
  if (!$('pcView').firstChild) put($('pcView'), `<div class="sub-hd" data-bar><div class="sub-hd-l">${pcTabs('pc')}</div></div><div class="pc-wait" role="status" aria-label="${W('读取中…','Loading…')}">${'<i></i>'.repeat(8)}</div>`);
  let l;
  try { l = await req('/api/pieces'); } catch (e) { const w = $('pcView').querySelector('.pc-wait'); if (w) w.outerHTML = dsErr(e.message, "$('pcView').replaceChildren();pcLoad()"); else toast(L([`读取失败：${e.message}`, `Couldn’t load: ${e.message}`])); return; }
  if (stale()) return;
  const shares = (await req('/api/share-links').catch(() => null))?.items || pc.shares;
  if (stale()) return;
  let bad;
  const detail = want ? await req('/api/pieces/one?id=' + want).catch(e => { bad = e; }) : null;
  if (stale()) return;
  const prev = pc.cur?.id;
  if (bad && bad.status !== 404 && prev === want) return toast(L([`读取失败：${bad.message}`, `Couldn’t load: ${bad.message}`]));   // 正在看的这份留着，没存的字也在
  pc.items = l.items;
  pc.shares = shares;
  pc.cur = detail;
  if (want && !detail) {
    toast(L(['成品无法打开，刷新后重试','Could not open this piece. Refresh and retry.']));
    pcReturning = pcOrigin; pcOrigin = null;
  }
  if (pc.cur) { pc.cur.refs = (pc.cur.refs || []).filter(Boolean); pc.cur.versions = pc.cur.versions || []; }   // 引用里有空项时整页会打不开
  pc.cm = null; pcCmLoad();
  pc.solo = !!pc.cur;
  if (pc.cur?.id !== prev) { pc.dirty = pc.dirtyT = false; pc.fail.clear(); pc.ver = null; pc.findQ = ''; }
  pcRender();
  if ((pc.cur?.gen || []).some(x => ['submitted', 'running'].includes(x.state))) pcGenWatch();   // 回到成品页、重开应用后接着查生成进度
}
// 重画前留住还没存的正文、光标和「备注」展开状态（原来生成进度每 20 秒一刷新，正在打的字被旧正文冲掉、备注面板自己收起）
function pcRender() {
  if(view==='pc')ndsTrailSync();
  const box = $('pcBody'), live = pc.dirty && box ? { id: pc.cur?.id, v: box.value, s: box.selectionStart, e: box.selectionEnd, focus: document.activeElement === box } : null;
  const te = pcTitleEl(), lt = pc.dirtyT && te ? { id: pc.cur?.id, v: te.value, focus: document.activeElement === te } : null;   // 没存上的标题也留住（R74-03）
  const prior=document.querySelector('#pcView .nds-video');
  const inWork=prior?.dataset.work===String(pc.cur?.id);
  const scroll=inWork?prior.closest('.pc-vp').scrollTop:0;
  const side=document.querySelector('.pc-pane .as-pb')?.scrollTop;
  const open=inWork&&document.querySelector('#pcView .pc-note')?.open;
  pcRender0();
  const shell = document.querySelector('#pcView .pc-read-wrap');
  if (shell) {
    const search=shell.querySelector('.pc-search-in');
    if(search)search.ontoggle=()=>{if(search.open)$('pcFindQ')?.focus({preventScroll:true});};
    const pane=shell.querySelector('.pc-pane');
    if(pane&&side!=null){pane.style.animation='none';pane.lastElementChild.scrollTop=side;}
  }
  const nt = pcTitleEl();
  if (lt && nt && pc.cur?.id === lt.id) { nt.value = lt.v; if (lt.focus) nt.focus(); }
  const nb = $('pcBody');
  if (live && nb && pc.cur?.id === live.id) {
    nb.value = live.v;
    if (live.focus) { nb.focus(); nb.setSelectionRange(live.s, live.e); }
    if (pc.mode === 'view') pcPreview();
  }
  if (open) document.querySelector('#pcView .pc-note')?.setAttribute('open', '');
  const video=document.querySelector('#pcView .nds-video');if(inWork&&video)video.closest('.pc-vp').scrollTop=scroll;
  if ($('pcTitle')) pcGrow($('pcTitle'));
  if (pc.fail.size) pcSavedMark();   // 重画后失败提示还在
}
// 标题框按内容长高（长标题换行显示全）
const pcGrow = t => { t.style.height = 'auto'; t.style.height = t.scrollHeight + 'px'; };
// 标题存成一行：粘贴进来的换行换成空格（写在这里而不是模板里——模板字符串会吃掉正则里的 \n，验证时抓到）
const pcTitleEl = () => $('pcTitle'), pcTitleV = () => pcTitleEl()?.value.replace(/\s*\n\s*/g, ' ');
const pcSaveTitle = t => pcSave({ title: t.value.replace(/\s*\n\s*/g, ' ') });
function pcRender0() {
  const el = $('pcView');
  if (!el) return;
  const c = pc.cur;
  if (!(pc.solo && c)) return pcGallery(el);
  const opt = (m, v) => Object.entries(m).map(([k, n]) => `<option value="${k}"${k === v ? ' selected' : ''}>${L(n)}</option>`).join('');
  // 成品按任务分开：默认阅读、显式编辑；已发的「发布内容 / 发布后记录」分开；
  // 低频管理收进更多操作。视频作品按镜头顺序核对素材和脚本（pcWorkView）。
  const right = !c ? `<div class="empty">${L(['选一篇，或新建', 'Pick one, or create a new piece'])}</div>`
    : c.work ? pcWorkView(c, opt)
    : pc.mode === 'edit' ? pcEditView(c) : pcReadView(c, opt);
  put(el, `<div class="pc-read-wrap${right.includes('side-pane') ? ' with-pane' : ''}" onclick="paneOut(event,this,()=>pcRailHid()||pcRailT())">${right}</div>`);
  pcPreview();
  pcCount();
}
