// 快手视频与评论（Nuttle 配套插件）：快手网页的作品详情、搜索、作者主页、评论都走同一个 /graphql 地址，
// 数据根路径各不相同，评论里也没有作品 id（在请求体里），映射卡一张卡管一个地址，取不全。本插件在这些响应里找出作品和评论，
// 拍平交回宿主（emit-record）：
//   /nuttle/kuaishou/videos    { videos: [...] }    首页推荐（/rest/v/feed/hot）、作品详情、搜索、作者主页里的作品
//   /nuttle/kuaishou/comments  { comments: [...] }  作品详情页的评论与回复；作品 id 取自请求页地址（Referer 里的 /short-video/<id>）
// 字段依据 MediaCrawler 的快手 GraphQL 查询与官方快手插件的样本。只读，不改页面、不改响应。

// 「1.2万」「3亿」「12,345」→ 数字
function count(v) {
  if (typeof v === "number") return v;
  var m = /^([\d.,]+)\s*(万|w|亿)?/i.exec(String(v === undefined || v === null ? "" : v).trim());
  if (!m) return null;
  var n = parseFloat(m[1].replace(/,/g, ""));
  if (isNaN(n)) return null;
  var mul = { "万": 1e4, w: 1e4, W: 1e4, "亿": 1e8 }[m[2] || ""] || 1;
  return Math.round(n * mul);
}

function str(v) { return v === undefined || v === null ? "" : String(v); }

function video(photo, author) {
  if (!photo || !photo.id) return null;
  author = author || {};
  var ms = Number(photo.timestamp);
  return {
    id: str(photo.id),
    url: "https://www.kuaishou.com/short-video/" + photo.id,
    title: str(photo.caption),
    author: str(author.name),
    author_id: str(author.id),
    cover: str(photo.coverUrl),
    duration_s: photo.duration ? Math.round(Number(photo.duration) / 1000) : null,
    create_time: isNaN(ms) || !ms ? null : Math.floor(ms / 1000),
    like_count: count(photo.realLikeCount !== undefined && photo.realLikeCount !== null ? photo.realLikeCount : photo.likeCount),
    view_count: count(photo.viewCount)
  };
}

function comment(c, vid, replyTo) {
  if (!c || !c.commentId) return null;
  var ms = Number(c.timestamp);
  return {
    id: str(c.commentId),
    video_id: vid,
    content: str(c.content),
    author: str(c.authorName),
    author_id: str(c.authorId),
    head: str(c.headurl),
    create_time: isNaN(ms) || !ms ? null : Math.floor(ms / 1000),
    like_count: count(c.realLikedCount !== undefined && c.realLikedCount !== null ? c.realLikedCount : c.likedCount),
    reply_count: count(c.subCommentCount),
    reply_to: replyTo,
    reply_to_user: str(c.replyToUserName)
  };
}

function header(h, name) {
  for (var k in h || {}) if (k.toLowerCase() === name) return Array.isArray(h[k]) ? h[k][0] : h[k];
  return "";
}

// 作品详情页地址里的作品 id：/short-video/<id>
function pageVideoId(req) {
  var m = /\/short-video\/([A-Za-z0-9_-]+)/.exec(header(req.headers, "referer") || "");
  return m ? m[1] : "";
}

function onObservation(observation, api) {
  var res = observation.response, req = observation.request || {};
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var data;
  try { data = JSON.parse(res.body.replace(/^﻿/, "")); } catch (e) { return { decision: "continue" }; }
  var videos = [], comments = [];
  function feeds(list) {
    (Array.isArray(list) ? list : []).forEach(function (f) { var v = video(f && f.photo, f && f.author); if (v) videos.push(v); });
  }
  if (Array.isArray(data.feeds)) feeds(data.feeds);              // /rest/v/feed/hot
  var d = data.data || {};
  for (var k in d) {
    if (!Object.prototype.hasOwnProperty.call(d, k) || !d[k] || typeof d[k] !== "object") continue;
    var node = d[k];
    if (node.photo) { var v = video(node.photo, node.author); if (v) videos.push(v); }   // visionVideoDetail
    if (node.feeds) feeds(node.feeds);                                                   // visionSearchPhoto / visionProfilePhotoList / 首页
    if (Array.isArray(node.rootComments)) {                                              // visionCommentList
      var vid = pageVideoId(req);
      node.rootComments.forEach(function (c) {
        var x = comment(c, vid, "0");
        if (!x) return;
        comments.push(x);
        (c.subComments || []).forEach(function (s) { var y = comment(s, vid, x.id); if (y) comments.push(y); });
      });
    }
    if (Array.isArray(node.subComments) && !node.rootComments) {                         // visionSubCommentList：展开回复
      var vid2 = pageVideoId(req), root = str(node.rootCommentId || "");
      node.subComments.forEach(function (s) { var y = comment(s, vid2, root || "0"); if (y) comments.push(y); });
    }
  }
  var seen = {}, uniq = [];
  for (var i = 0; i < videos.length; i++) if (!seen[videos[i].id]) { seen[videos[i].id] = true; uniq.push(videos[i]); }
  var records = [];
  if (uniq.length) records.push({ path: "/nuttle/kuaishou/videos", data: { videos: uniq } });
  if (comments.length) records.push({ path: "/nuttle/kuaishou/comments", data: { comments: comments } });
  return { decision: "continue", records: records };
}
