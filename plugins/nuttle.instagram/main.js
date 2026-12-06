// Instagram 帖子与评论（Nuttle 配套插件）：Instagram 网页的数据在 GraphQL 接口（有时一次返回多行 JSON）
// 和页面里内嵌的 <script type="application/json"> 中，层层包装且结构常变；评论里也没有帖子短码。
// 本插件按「长什么样」找：有 code + taken_at 的是帖子 / Reels，有 text + created_at + user 的是评论，拍平交回宿主（emit-record）：
//   /nuttle/instagram/posts     { posts: [...] }
//   /nuttle/instagram/comments  { comments: [...] }   所属帖子取自请求页地址（Referer 里的 /p/<code>/、/reel/<code>/）
// 帖子 id 用短码 code，与官方 Instagram 插件资源里的 instagram.shortcode 一致。只读，不改页面、不改响应。

function str(v) { return v === undefined || v === null ? "" : String(v); }
function num(v) { var n = Number(v); return v === undefined || v === null || v === "" || isNaN(n) ? null : n; }

function isMedia(o) { return typeof o.code === "string" && typeof o.taken_at === "number" && (o.user || o.owner); }
function isComment(o) { return typeof o.text === "string" && typeof o.created_at === "number" && o.user && !o.code && (o.pk || o.id); }

function post(m) {
  var u = m.user || m.owner || {};
  var c = m.image_versions2 && m.image_versions2.candidates;
  var reel = m.media_type === 2 || m.product_type === "clips";
  return {
    id: m.code,
    url: "https://www.instagram.com/" + (reel ? "reel" : "p") + "/" + m.code + "/",
    title: str(m.caption && m.caption.text),
    author: str(u.username),
    author_id: str(u.pk || u.id),
    create_time: m.taken_at,
    like_count: num(m.like_count),
    comment_count: num(m.comment_count),
    view_count: num(m.play_count !== undefined ? m.play_count : m.view_count),
    media_type: m.media_type === 2 ? "video" : m.media_type === 8 ? "carousel" : m.media_type === 1 ? "photo" : "",
    // 封面地址带签名会过期，囤囤鼠看过的图片会自己缓存
    cover: str(c && c[0] && c[0].url)
  };
}

function comment(c, code) {
  var u = c.user || {};
  return {
    id: str(c.pk || c.id),
    post_id: code,
    content: c.text,
    author: str(u.username),
    author_id: str(u.pk || u.id),
    head: str(u.profile_pic_url),
    create_time: c.created_at,
    like_count: num(c.comment_like_count),
    reply_count: num(c.child_comment_count),
    reply_to: str(c.parent_comment_id) || "0"
  };
}

function walk(o, posts, comments, code, depth) {
  if (!o || typeof o !== "object" || depth > 80) return;
  if (Array.isArray(o)) {
    for (var i = 0; i < o.length; i++) walk(o[i], posts, comments, code, depth + 1);
    return;
  }
  if (isMedia(o)) posts.push(post(o));
  else if (isComment(o)) comments.push(comment(o, code));
  // 帖子正文 caption 也有 text + created_at + user，长得像评论，不往里走
  for (var k in o) if (Object.prototype.hasOwnProperty.call(o, k) && k !== "caption") walk(o[k], posts, comments, code, depth + 1);
}

function header(h, name) {
  for (var k in h || {}) if (k.toLowerCase() === name) return Array.isArray(h[k]) ? h[k][0] : h[k];
  return "";
}

// 请求所在页面（Referer）或页面本身的帖子短码
function pageCode(req) {
  var re = /\/(?:p|reel|reels)\/([A-Za-z0-9_-]+)/;
  var m = re.exec(header(req.headers, "referer") || "") || re.exec(req.path || "");
  return m ? m[1] : "";
}

// 正文里的 JSON：整段一个、多行各一个（GraphQL 流式返回），或 HTML 里的 <script type="application/json">
function docs(body, html) {
  var out = [];
  var parse = function (s) { try { out.push(JSON.parse(s)); return true; } catch (e) { return false; } };
  if (!html) {
    var t = body.replace(/^for \(;;\);/, "");
    if (!parse(t)) t.split("\n").forEach(function (line) { if (line.trim()) parse(line); });
    return out;
  }
  var re = /<script[^>]*type="application\/json"[^>]*>([\s\S]*?)<\/script>/g, m;
  while ((m = re.exec(body))) parse(m[1]);
  return out;
}

function onObservation(observation, api) {
  var res = observation.response, req = observation.request || {};
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var html = /text\/html/i.test(res.contentType || "") || /^\s*</.test(res.body);
  var code = pageCode(req), posts = [], comments = [];
  docs(res.body, html).forEach(function (d) { walk(d, posts, comments, code, 0); });
  var seen = {}, uniq = [];
  posts.forEach(function (p) { if (!seen[p.id]) { seen[p.id] = true; uniq.push(p); } });
  var cseen = {}, cs = [];
  comments.forEach(function (c) { if (c.id && !cseen[c.id]) { cseen[c.id] = true; cs.push(c); } });
  var records = [];
  if (uniq.length) records.push({ path: "/nuttle/instagram/posts", data: { posts: uniq } });
  if (cs.length) records.push({ path: "/nuttle/instagram/comments", data: { comments: cs } });
  return { decision: "continue", records: records };
}
