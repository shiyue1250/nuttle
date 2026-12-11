// X 帖子与回复（Nuttle 配套插件）：X 网页的接口是 GraphQL，帖子散在首页、主页、搜索、详情等十几种接口里，
// 层层嵌套（instructions → entries → items → tweet_results → result），映射卡的点号路径取不到。
// 本插件在这些接口返回时找出其中所有帖子，拍平成统一字段交回宿主（emit-record）：
//   /nuttle/x/posts    { posts: [...] }    不是回复的帖子（含被转发的原帖、被引用的帖子）
//   /nuttle/x/replies  { replies: [...] }  回复（打开帖子详情时才有）
// 宿主把它们当作 x.com 下的原始记录入库，由平台包 x 的两张映射卡解析。只读，不改页面、不改响应。

var MONTHS = { Jan: 0, Feb: 1, Mar: 2, Apr: 3, May: 4, Jun: 5, Jul: 6, Aug: 7, Sep: 8, Oct: 9, Nov: 10, Dec: 11 };

// "Wed Oct 01 12:34:56 +0000 2026" → Unix 秒
function unix(s) {
  var m = /^\w+ (\w+) (\d+) (\d+):(\d+):(\d+) \+0000 (\d+)$/.exec(s || "");
  return m && MONTHS[m[1]] !== undefined ? Math.floor(Date.UTC(+m[6], MONTHS[m[1]], +m[2], +m[3], +m[4], +m[5]) / 1000) : null;
}

// 显示用正文，与 X 网页一致：只取 display_text_range 那一段（回复开头自动带的 @ 提及不显示），
// t.co 短链换回原网址，配图 / 视频自带的那条 t.co 链接去掉（媒体另有字段），HTML 转义还原
function display(L, note) {
  var text, urls, media = [];
  if (note && note.text) {
    text = note.text;
    urls = (note.entity_set && note.entity_set.urls) || [];
  } else {
    var chars = Array.from(L.full_text || "");
    var r = L.display_text_range || [0, chars.length];
    text = chars.slice(r[0], r[1]).join("");
    urls = (L.entities && L.entities.urls) || [];
    media = (L.extended_entities && L.extended_entities.media) || (L.entities && L.entities.media) || [];
  }
  for (var i = 0; i < urls.length; i++) if (urls[i].url) text = text.split(urls[i].url).join(urls[i].expanded_url || urls[i].url);
  for (var j = 0; j < media.length; j++) if (media[j].url) text = text.split(media[j].url).join("");
  return text.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&").trim();
}

// X 文章（长文）：帖子本身只有一个 x.com/i/article 链接，标题、正文在 article.article_results.result 里。
// 正文是 content_state.blocks（Draft.js 段落：标题、列表、引用；atomic 段是图片或表格，表格带 markdown）——只有帖子详情接口带，
// 首页、搜索里只有标题和开头摘要。所以标题当正文（text），全文另放 body；没有全文时 body 留空，入库时就不会盖掉之前存下的全文
function article(t) {
  var a = t.article && t.article.article_results && t.article.article_results.result;
  if (!a || !a.title) return null;
  var cs = a.content_state, body = null;
  if (cs && cs.blocks) {
    var ents = {}, em = cs.entityMap || [];
    for (var i = 0; i < em.length; i++) ents[em[i].key] = em[i].value;
    var lines = [], n = 0;
    for (var j = 0; j < cs.blocks.length; j++) {
      var b = cs.blocks[j], tx = b.text || "";
      n = b.type === "ordered-list-item" ? n + 1 : 0;
      if (b.type === "atomic") {
        var r = b.entityRanges && b.entityRanges[0], e = r && ents[String(r.key)];
        if (e && e.data && e.data.markdown) lines.push(e.data.markdown);
        continue;
      }
      if (!tx.trim()) continue;
      lines.push(b.type === "header-one" ? "# " + tx : b.type === "header-two" ? "## " + tx : b.type === "unordered-list-item" ? "- " + tx
        : b.type === "ordered-list-item" ? n + ". " + tx : b.type === "blockquote" ? "> " + tx : tx);
    }
    body = lines.join("\n\n");
  }
  var c = a.cover_media && a.cover_media.media_info;
  return { title: a.title, body: body, cover: (c && c.original_img_url) || "" };
}

// 广告帖、带网站卡片的帖子：图或视频不在 extended_entities，在 card 的 unified_card 里（一段 JSON 字符串）
function cardMedia(t) {
  var bv = (t.card && t.card.legacy && t.card.legacy.binding_values) || [];
  for (var i = 0; i < bv.length; i++) {
    if (bv[i].key !== "unified_card" || !bv[i].value || !bv[i].value.string_value) continue;
    try {
      var me = JSON.parse(bv[i].value.string_value).media_entities || {}, out = [];
      for (var k in me) if (Object.prototype.hasOwnProperty.call(me, k)) out.push(me[k]);
      return out;
    } catch (e) { return []; }
  }
  return [];
}

function int(v) {
  var n = parseInt(v, 10);
  return isNaN(n) ? null : n;
}

// 找出全部帖子对象（__typename 为 Tweet）；可见性包装（TweetWithVisibilityResults）里的 tweet 也会被走到
// ads: rest_id -> true for promoted posts. The marker sits on an outer layer (promotedMetadata next to
// tweet_results, or an entryId starting with "promoted-"), so it is carried down to the tweets inside.
function collect(o, out, depth, ads, ad) {
  if (!o || typeof o !== "object" || depth > 80) return;
  if (Array.isArray(o)) {
    for (var i = 0; i < o.length; i++) collect(o[i], out, depth + 1, ads, ad);
    return;
  }
  ad = ad || !!o.promotedMetadata || !!o.promoted_metadata || /^promoted-/.test(o.entryId || o.entry_id || "");
  if (o.__typename === "Tweet" && o.legacy && o.rest_id) {
    out.push(o);
    if (ad) ads[o.rest_id] = true;
  }
  for (var k in o) if (Object.prototype.hasOwnProperty.call(o, k)) collect(o[k], out, depth + 1, ads, ad);
}

function flat(t) {
  var L = t.legacy, u = (t.core && t.core.user_results && t.core.user_results.result) || {};
  var uc = u.core || {}, ul = u.legacy || {};
  var handle = uc.screen_name || ul.screen_name || "";
  var note = t.note_tweet && t.note_tweet.note_tweet_results && t.note_tweet.note_tweet_results.result;
  var media = (L.extended_entities && L.extended_entities.media) || (L.entities && L.entities.media) || [];
  if (!media.length) media = cardMedia(t);
  var m0 = media[0] || {};
  var dur = m0.video_info && m0.video_info.duration_millis;
  var replyTo = L.in_reply_to_status_id_str || "";
  var conv = L.conversation_id_str || t.rest_id;
  var art = article(t);
  return {
    id: t.rest_id,
    url: "https://x.com/" + (handle || "i") + "/status/" + t.rest_id,
    text: art ? art.title : display(L, note),
    body: art ? art.body : null,
    author: uc.name || ul.name || "",
    handle: handle,
    author_id: L.user_id_str || u.rest_id || "",
    verified: !!u.is_blue_verified,
    // 新版接口在 relationship_counts.followers，旧版在 legacy.followers_count
    followers: int(u.relationship_counts ? u.relationship_counts.followers : ul.followers_count),
    avatar: (u.avatar && u.avatar.image_url) || ul.profile_image_url_https || "",
    create_time: unix(L.created_at),
    like_count: int(L.favorite_count),
    retweet_count: int(L.retweet_count),
    reply_count: int(L.reply_count),
    quote_count: int(L.quote_count),
    bookmark_count: int(L.bookmark_count),
    view_count: int(t.views && t.views.count),
    lang: L.lang || "",
    media_type: m0.type || "",
    media_count: media.length,
    cover: m0.media_url_https || (art && art.cover) || "",
    duration_s: dur ? Math.round(dur / 1000) : null,
    conversation_id: conv,
    quote_of: L.quoted_status_id_str || "",
    // 回复：挂在哪个帖子下（会话根），回复的是哪一条（直接回复帖子记为 "0"，楼中楼记上级回复的 id）
    post_id: replyTo ? conv : "",
    reply_to: replyTo ? (replyTo === conv ? "0" : replyTo) : "",
    reply_to_user: replyTo && replyTo !== conv ? (L.in_reply_to_screen_name || "") : ""
  };
}

function onObservation(observation, api) {
  var res = observation.response;
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var data;
  try { data = JSON.parse(res.body); } catch (e) { return { decision: "continue" }; }
  var found = [], seen = {}, posts = [], replies = [];
  var ads = {};
  collect(data, found, 0, ads, false);
  for (var i = 0; i < found.length; i++) {
    var t = found[i];
    if (seen[t.rest_id]) continue;
    seen[t.rest_id] = true;
    // 转发只是外壳：原帖作为它自己的 Tweet 已经被收进来了
    if (t.legacy.retweeted_status_result) continue;
    var f = flat(t);
    f.promoted = !!ads[t.rest_id];
    (f.post_id ? replies : posts).push(f);
  }
  var records = [];
  if (posts.length) records.push({ path: "/nuttle/x/posts", data: { posts: posts } });
  if (replies.length) records.push({ path: "/nuttle/x/replies", data: { replies: replies } });
  return { decision: "continue", records: records };
}
