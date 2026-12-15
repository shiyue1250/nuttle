// 飞书云文档（Nuttle 插件）：在浏览器里打开飞书文档（/docx/、/wiki/）时，正文分几段到——
//   首段嵌在页面 HTML 的 window.DATA = Object.assign({}, window.DATA, { clientVars: Object({...}) }) 里；
//   其余由页面的 Web Worker 按游标请求 /space/api/docx/pages/client_vars（每段最多 239 块，格式同首段）。
// 本插件把每段的块精简后交回宿主（emit-record）：
//   /nuttle/feishu/doc-chunks  { chunks: [{ doc, blocks, title?, url?, edit_time?, create_time? }] }
// 宿主（src-tauri/src/capture/feishu_docs.rs）按文档合并各段、按页面块的 children 顺序还原成全文，入成一条飞书文档。
// 只读：不改页面、不改响应、不自己发请求；后几段是页面自己加载的，用户不打开文档就什么都没有。

// 从 marker 之后的第一个 { 起按括号配对截出 JSON（跳过字符串里的括号）；只扫这一段，不在整页上跑正则
function embedded(html, marker) {
  var i = html.indexOf(marker);
  if (i < 0) return null;
  var s = html.indexOf("{", i), depth = 0, str = false, esc = false;
  for (var k = s; k < html.length; k++) {
    var ch = html[k];
    if (str) {
      if (esc) esc = false;
      else if (ch === "\\") esc = true;
      else if (ch === '"') str = false;
    } else if (ch === '"') str = true;
    else if (ch === "{") depth++;
    else if (ch === "}" && --depth === 0) {
      try { return JSON.parse(html.slice(s, k + 1)); } catch (e) { return null; }
    }
  }
  return null;
}

// 属性串（Etherpad 格式）："*0+8*0*1*2+1*0+2" = 一段段字：*n 套上属性池第 n 个属性，|k 是其中换行数，+m 是字数（都是 36 进制）
function segs(attribs) {
  var out = [], re = /((?:\*[0-9a-z]+)*)(?:\|[0-9a-z]+)?\+([0-9a-z]+)/g, m;
  while ((m = re.exec(attribs || ""))) {
    out.push({ a: (m[1].match(/\*[0-9a-z]+/g) || []).map(function (s) { return parseInt(s.slice(1), 36); }), n: parseInt(m[2], 36) });
  }
  return out;
}

// 一行文字套上属性：提及的文档 / 人（inline-component，正文里只留一个占位字）换成标题，超链接写成 [文字](地址)
function rich(text, attribs, pool) {
  if (!attribs || !pool) return text;
  var out = "", pos = 0, ss = segs(attribs);
  for (var i = 0; i < ss.length; i++) {
    var s = text.substr(pos, ss[i].n), link = "", comp = null;
    pos += ss[i].n;
    for (var j = 0; j < ss[i].a.length; j++) {
      var at = pool[ss[i].a[j]];
      if (!at) continue;
      if (at[0] === "inline-component") { try { comp = JSON.parse(at[1]); } catch (e) { comp = null; } }
      else if (at[0] === "link" && at[1]) { try { link = decodeURIComponent(at[1]); } catch (e) { link = at[1]; } }
    }
    var d = comp && comp.data, name = d && (d.title || d.name), url = d && (d.raw_url || d.url);
    if (name) s = url ? "[" + name + "](" + url + ")" : name;
    else if (/^https?:\/\//.test(link)) s = "[" + s + "](" + link + ")";
    out += s;
  }
  return out + text.slice(pos);
}

// 块里的文字：initialAttributedTexts.text 是 { "0": "…", "1": "…" }，按序号拼起来；attribs 同样按序号
function text(d) {
  var it = d.text && d.text.initialAttributedTexts, t = it && it.text;
  if (!t) return "";
  var pool = d.text.apool && d.text.apool.numToAttrib, at = it.attribs || {};
  var ks = Object.keys(t).sort(function (a, b) { return a - b; }), s = "";
  for (var i = 0; i < ks.length; i++) s += rich(t[ks[i]], at[ks[i]], pool);
  return s;
}

// 一个块 → 精简版：t 类型、c 子块、x 文字；表格另带 rows / cols / cells（「行 id + 列 id」→ 单元格块）
function slim(b) {
  var d = (b && b.data) || {}, o = { t: d.type || "" };
  if (d.children && d.children.length) o.c = d.children;
  var x = text(d);
  if (x) o.x = x;
  // 图片记 token（宿主据此找代理存下的图）与图注；附件记文件名；内嵌网页记地址
  if (d.type === "image" && d.image) {
    if (d.image.token) o.img = d.image.token;
    var cap = d.image.caption ? text(d.image.caption) : "";
    if (cap) o.x = cap;
  }
  // 附件另记文件 token、类型、大小：用户点「下载」时宿主按 token 下视频附件，图片附件用页面预览时缓存的图
  if (d.file && d.file.name) o.name = d.file.name;
  if (d.type === "file" && d.file && d.file.token) {
    o.file = d.file.token;
    if (d.file.mimeType) o.mime = d.file.mimeType;
    if (d.file.size) o.size = d.file.size;
  }
  var u = d.iframe && d.iframe.component && d.iframe.component.url;
  if (u) { try { o.url = decodeURIComponent(u); } catch (e) { o.url = u; } }
  if (d.type === "table") {
    o.rows = d.rows_id || [];
    o.cols = d.columns_id || [];
    o.cells = {};
    for (var k in d.cell_set || {}) if (d.cell_set[k] && d.cell_set[k].block_id) o.cells[k] = d.cell_set[k].block_id;
  }
  return o;
}

function unix(s) {
  var n = Date.parse(s || "");
  return isNaN(n) ? null : Math.floor(n / 1000);
}

// clientVars（首段或后几段）→ 交回的一段；只有首段带页面块，标题、链接也只在首段给
function chunk(cv, url) {
  var data = cv && cv.data;
  if (!data || !data.id || !data.block_map) return null;
  var blocks = {}, n = 0;
  for (var id in data.block_map) { blocks[id] = slim(data.block_map[id]); n++; }
  if (!n) return null;
  var c = { doc: data.id, blocks: blocks };
  var meta = data.meta_map && data.meta_map[data.id];
  if (meta) {
    c.edit_time = unix(meta.edit_time);
    c.create_time = unix(meta.create_time);
  }
  if (blocks[data.id]) {
    c.title = blocks[data.id].x || "";
    if (url) c.url = url;
  }
  return c;
}

function onObservation(observation, api) {
  var res = observation.response, req = observation.request || {};
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var path = req.path || "", c = null;
  if (path.indexOf("/space/api/docx/pages/client_vars") === 0) {
    try { c = chunk(JSON.parse(res.body), ""); } catch (e) { c = null; }
  } else {
    // 链接去掉查询串（分享来源之类），一篇文档一个地址
    c = chunk(embedded(res.body, "clientVars: Object("), "https://" + req.host + path);
  }
  if (!c) return { decision: "continue" };
  return { decision: "continue", records: [{ path: "/nuttle/feishu/doc-chunks", data: { chunks: [c] } }] };
}
