// 视频号完整数据（Nuttle 配套插件）：「微信视频号」插件的钩子只发 {objectDesc, createtime}。
// 它改写完页面脚本后（优先级比它低，拿到的是改写后的正文），在同一处补一个 nuttle 字段：
// 整个视频对象的安全快照——去掉函数、循环引用，序列化超过 512 KB 就不带。官方插件只读 objectDesc，不受影响。
//
// 缓存：官方插件给页面引用的脚本加 ?v=<版本>，浏览器按这个地址缓存。缓存里是没有本插件改动的旧脚本，
// 所以把版本号再加一段 REV（页面里 .js?v=X" → .js?v=X-REV"），逼浏览器重新请求。官方插件只认自己的版本号，
// 不会再给这些依赖脚本加版本参数，这一步由本插件照它的写法补上；挂钩子那一步官方插件按路径匹配，不受影响。
// 钩子改了就把 REV 加一。
// 打开评论时（type=2）还带 nuttleRest：同一次接口返回里除视频对象外的部分（评论列表在这里）。
// 评论列表（含翻页）走 finderGetCommentList({objectId, lastBuffer, …})，官方插件没有钩它；本插件把每一页
// 发到 wxapp.tc.qq.com/nuttle/wechat?type=comments，带上视频 id 和翻页游标。这个地址由本插件在代理里直接应答，不会发到网站。
//
// 官方插件 1.0.x（2026-10）改了写法：不再改写页面里的 body:JSON.stringify({objectDesc…})，而是往播放器脚本注入
// wechatPlaybackPageBridge，report(feed,…) 只挑几个字段发到 channels.weixin.qq.com/res-downloader/wechat，
// 上面两条 HOOKS 找不到原文、视频卡也收不到 nuttle 字段——视频号视频一条都提取不出来（评论不受影响）。
// 对策：在它去重之后那行 sent.set(feedId, body); 后面，把整条 feed 按旧格式 {objectDesc, createtime, nuttle}（pagePlay）
// 另发到 wxapp.tc.qq.com/nuttle/wechat/res-downloader/wechat：落在本插件 /nuttle/wechat* 的应答范围里（不发到网站），
// 路径里又含 /res-downloader/wechat，原有视频卡照常命中。不动官方插件自己的上报（它有 64 KB 上限）。
//
// 微信 2026-12 换了播放页脚本：播放器组件多了 expose、事件处理换了写法，官方插件（到 1.0.7）的播放器钩子挂不上，
// 视频一条都不来（评论、直播照常）。对策：本插件自己也挂一个（hookPlayer），不再只靠官方那个。只认两样新旧两版都有的东西：
// 组件的 setup(props…) 和 ["loadstart",…].forEach(事件=>{…on(事件,()=>{。挂在事件处理的最前面，页面后面怎么写都不影响。
// 两个钩子都挂上时同一条只发一次（pagePlay 按视频 id 去重）。
//
// 直播间（对着北鼎直播间的真实脚本核对）：评论、在线人数、商品都走两个通道类共用的
// async post(t){try{return await this.invoke(t)}…，接口名在 t.name。挂在这里，只把 LIVE 里的几个接口
// 连同请求（去掉 finderBasereq）发到 wxapp.tc.qq.com/nuttle/wxlive/<接口名>（不用 /nuttle/wechat 开头：视频号评论卡按路径包含匹配，会抢走）。
// GetLiveMsg 是评论消息流，页面每隔一两秒拉一次增量；宿主入库前整理评论、去掉 liveCookies（live.rs）。
// 离开直播间：原来只能等 90 秒没消息才算人走了。直播页关掉（pagehide）时发一条 Leave（sendBeacon，页面卸载时也送得出）；
// 不在 LIVE 里、名字带 live 的接口只发名字和直播编号（other），用来找出退出直播间时页面调了哪个接口（关窗口不一定有 pagehide）。
var REV = "n12";

var LIVE = ["GetLiveMsg", "JoinLive", "FinderGetLiveInfo", "FinderGetLiveOnlineMember", "FinderLiveGetShopShelf"];
var POST_HOOK = /async post\((\w+)\)\{try\{return await this\.invoke\(\1\)\}/g;
var LIVE_URL = "https://wxapp.tc.qq.com/nuttle/wxlive/";
var LIVE_FN = "self.__nuttleLive=self.__nuttleLive||function(t,r){try{if(!t||!t.name)return;" +
  "var full=" + JSON.stringify(LIVE) + ".indexOf(t.name)>=0,id=t.data&&t.data.liveId;" +
  "if(!full&&!/live/i.test(t.name))return;" +
  "if(full&&id){self.__nuttleLiveId=id;if(!self.__nuttleBye){self.__nuttleBye=1;addEventListener(\"pagehide\",function(){try{" +
  "navigator.sendBeacon(\"" + LIVE_URL + "Leave\",JSON.stringify({name:\"Leave\",request:{liveId:self.__nuttleLiveId}}))}catch(e){}})}}" +
  "fetch(\"" + LIVE_URL + "\"+t.name,{method:\"POST\",mode:\"no-cors\",body:JSON.stringify(full?{name:t.name," +
  "request:self.__nuttleSnap(Object.assign({},t.data,{finderBasereq:undefined}))," +
  "data:self.__nuttleSnap(r&&r.data),errCode:r&&r.errCode}:{name:t.name,request:{liveId:id},other:true})})}catch(e){}};\n";

var SNAP = "self.__nuttleSnap=self.__nuttleSnap||function(o){try{var seen=new WeakSet();" +
  "var s=JSON.stringify(o,function(k,v){if(typeof v==='function')return undefined;" +
  "if(v&&typeof v==='object'){if(seen.has(v))return undefined;seen.add(v);}return v;});" +
  "return s&&s.length<524288?JSON.parse(s):null;}catch(e){return null;}};\n";

var HOOKS = [
  ["body:JSON.stringify({objectDesc:this.objectDesc,createtime:this.createtime})",
   "body:JSON.stringify({objectDesc:this.objectDesc,createtime:this.createtime,nuttle:self.__nuttleSnap(this)})"],
  ["body:JSON.stringify({objectDesc:res.data.object.objectDesc,createtime:res.data.object.createtime})",
   "body:JSON.stringify({objectDesc:res.data.object.objectDesc,createtime:res.data.object.createtime,nuttle:self.__nuttleSnap(res.data.object),nuttleRest:self.__nuttleSnap(Object.assign({},res.data,{object:undefined}))})"],
  // 官方插件 1.0.x 的 wechatPlaybackPageBridge（见文件头）：每条视频去重后发一次
  ["sent.set(feedId, body);",
   "sent.set(feedId, body);self.__nuttlePlay(feed);"]
];

// 官方插件改写后的评论函数：async finderGetCommentDetail(参数){var res=await…;if(res&&res.data&&res.data.object&&res.data.object.objectDesc){
var COMMENT_HOOK = /async finderGetCommentDetail\((\w+)\)\{var res=await([\s\S]*?);if\(res&&res\.data&&res\.data\.object&&res\.data\.object\.objectDesc\)\{/;
var COMMENT_LIST = /async finderGetCommentList\((\w+)\)\{return ([\s\S]*?)\}(?=async )/;
function hookCommentPages(body) {
  body = body.replace(COMMENT_LIST, function (all, arg, expr) {
    return "async finderGetCommentList(" + arg + "){var __r=await " + expr + ";try{if(__r&&__r.data&&__r.data.commentInfo)" +
      "fetch(\"https://wxapp.tc.qq.com/nuttle/wechat?type=comments\",{method:\"POST\",mode:\"no-cors\"," +
      "body:JSON.stringify({request:self.__nuttleSnap(Object.assign({}," + arg + ",{finderBasereq:undefined}))," +
      // comments：每条评论带上所属视频 id，映射卡逐条提取时用得到
      "comments:(__r.data.commentInfo||[]).map(function(c){return Object.assign({objectId:" + arg + ".objectId},self.__nuttleSnap(c))})," +
      "nuttleRest:self.__nuttleSnap(__r.data)})});}catch(e){}return __r}";
  });
  return body.replace(COMMENT_HOOK, function (all, arg) {
    return all.replace(/if\(res&&res\.data&&res\.data\.object&&res\.data\.object\.objectDesc\)\{$/,
      "if(res&&res.data&&res.data.commentInfo&&!(res.data.object&&res.data.object.objectDesc)){" +
      "fetch(\"https://wxapp.tc.qq.com/nuttle/wechat?type=comments\",{method:\"POST\",mode:\"no-cors\"," +
      "body:JSON.stringify({request:self.__nuttleSnap(" + arg + "),nuttleRest:self.__nuttleSnap(res.data)})});}" +
      "if(res&&res.data&&res.data.object&&res.data.object.objectDesc){");
  });
}

// 在页面里跑：一条视频开始播放，整条对象发给囤囤鼠。带 player = 官方插件没挂上，再照它的格式报给它，视频才能下载
function pagePlay(feed, player) {
  try {
    var id = String(feed && feed.id || ""), sent = self.__nuttlePlayed || (self.__nuttlePlayed = new Set());
    if (!id || !feed.objectDesc || feed.isImage || sent.has(id)) return;
    sent.add(id);
    fetch("https://wxapp.tc.qq.com/nuttle/wechat/res-downloader/wechat", {method: "POST", mode: "no-cors",
      body: JSON.stringify({objectDesc: feed.objectDesc, createtime: feed.createtime, nuttle: self.__nuttleSnap(feed)})});
    if (!player) return;
    var m = feed.media, raw = feed.objectDescMedia || {}, src = player.currentSource().src;
    self.__resdWechatSender.send({event: "playing", feedId: id, playbackUrl: src, pageUrl: location.href, createtime: feed.createtime,
      objectDesc: {description: String(feed.objectDesc.description || "").slice(0, 4096), media: [{
        mediaType: 4, url: m.url, urlToken: m.urlToken, decodeKey: m.decodeKey, fileSize: raw.url === m.url ? raw.fileSize || 0 : 0,
        coverUrl: m.fullCoverUrl || m.coverUrl || m.fullThumbUrl || m.thumbUrl,
        spec: (m.spec || []).concat(m.hdrSpec && m.hdrSpec.hdrList || []).slice(0, 128).map(function (s) {
          return {fileFormat: s.fileFormat, width: s.width, height: s.height, bitRate: s.bitRate, codingFormat: s.codingFormat, dynamicRangeType: s.dynamicRangeType};
        })
      }]}}).catch(function () {});
  } catch (e) {}
}

function hookPlayer(body) {
  var start = body.indexOf('__name:"VideoPlayer"');
  if (start < 0) return body;
  var official = body.indexOf("/* resd-wechat-playing:main */") >= 0;
  var end = body.indexOf('__name:"', start + 8), part = body.slice(start, end < 0 ? body.length : end);
  var next = part.replace(/(\["loadstart",[^\]]*\]\.forEach\(([$\w]+)=>\{[^{}]*\|\|([$\w]+)\.on\(\2,\(\)=>\{)/,
    '$1$2==="playing"&&__nuttleProps.active&&self.__nuttlePlay(__nuttleProps.feed' + (official ? "" : ",$3") + ');');
  var done = next === part ? part : next.replace(/setup\(([$\w]+),\{[^{}]*\}\)\{/, "$&const __nuttleProps=$1;");
  return done === next ? body : body.slice(0, start) + done + body.slice(start + part.length);
}

function endsWith(s, x) { return s.length >= x.length && s.slice(s.length - x.length) === x; }

// 页面里官方插件加的 .js?v=X" 换成 .js?v=X-REV"（已经换过的不再换）
function bumpVersions(body) {
  return body.replace(/\.js\?v=([^"&]+)"/g, function (all, v) {
    return endsWith(v, "-" + REV) ? all : ".js?v=" + v + "-" + REV + "\"";
  });
}

function onObservation(observation, api) {
  var request = observation.request, response = observation.response;
  // 本插件自己的上报地址：数据已由宿主存进「原始接口」，这里只给页面一个空响应
  if (observation.stage === "request") {
    return { decision: "stop", syntheticResponse: { statusCode: 204, headers: { "Access-Control-Allow-Origin": "*" }, body: "" } };
  }
  if (!response || response.statusCode !== 200 || response.truncated) return { decision: "continue" };
  var body = response.body || "", next = body;
  var host = request.host || "", url = request.url || "";

  if (endsWith(host, "channels.weixin.qq.com")) next = bumpVersions(body);

  if (endsWith(host, "res.wx.qq.com")) {
    var m = /\.js\?v=([^&#]+)$/.exec(url);
    // 本插件换过版本号的依赖脚本：照官方插件的写法，给它引用的脚本也带上同一个版本号
    if (m && endsWith(m[1], "-" + REV)) next = next.split(".js\"").join(".js?v=" + m[1] + "\"");
    next = hookCommentPages(next);
    next = next.replace(POST_HOOK, function (all, arg) {
      return "async post(" + arg + "){try{var __r=await this.invoke(" + arg + ");self.__nuttleLive&&self.__nuttleLive(" + arg + ",__r);return __r}";
    });
    if (next.indexOf("self.__nuttleLive(") >= 0 && next.indexOf("self.__nuttleLive=") < 0) next = LIVE_FN + next;
    next = hookPlayer(next);
    for (var i = 0; i < HOOKS.length; i++) next = next.split(HOOKS[i][0]).join(HOOKS[i][1]);
    if (next.indexOf("self.__nuttlePlay(") >= 0) next = "self.__nuttlePlay=" + pagePlay.toString() + ";\n" + next;
    if (next.indexOf("__nuttleSnap(") >= 0 && next.indexOf("self.__nuttleSnap=") < 0) next = SNAP + next;
  }
  if (next === body) return { decision: "continue" };
  return { decision: "continue", patch: { body: next } };
}
