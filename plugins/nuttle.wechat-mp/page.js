// 新版微信里，文章页的留言（/mp/appmsg_comment）和阅读数（/mp/getappmsgext）不走 HTTP：
// 页面调 WeixinJSBridge.invoke 交给客户端原生通道发请求，代理看不到：
// 电脑版是 "H5ExtTransfer"（{url, req_json} → 回调里 jsapi_resp.resp_json），手机版是 "webTransfer"（{reqUrl} → result）。
// 和视频号插件同一个思路：不自己发请求，只在结果回到页面时抄一份，
// POST 到同源地址 /nuttle/wechat-mp/ext，由本插件在代理里直接应答 204，不会发到微信。
// diag：钩子挂不上、结果为空时的诊断，只进「原始接口」，不出记录。
var TRANSFER = { H5ExtTransfer: 1, webTransfer: 1 };
var WANT = /\/mp\/(appmsg_comment\?action=(getcomment|getcommentreply)|getappmsgext|getappmsgad|videoplayer)/;
var post = window.fetch && window.fetch.bind(window);
var diags = 0;

function send(o) {
  try {
    // keepalive 的请求体浏览器限 64KB，超了直接拒发：留言多的文章（几十条带回复）就整页丢了，大的不带 keepalive
    var body = JSON.stringify(o);
    if (post) post("/nuttle/wechat-mp/ext", { method: "POST", keepalive: body.length < 30000, body: body }).catch(function () {});
  } catch (e) {}
}
function diag(what, extra) {
  if (diags++ < 40) send({ diag: what, extra: extra || null, t: Date.now() });
}
function wrap(bridge, k) {
  if (!bridge || bridge.__nuttle || typeof bridge.invoke !== "function") return;
  var invoke = bridge.invoke;
  var hooked = function (name, args, cb) {
    var url = TRANSFER[name] && args ? String(args.url || args.reqUrl || "") : "";
    if (url && WANT.test(url) && typeof cb === "function") {
      var orig = cb;
      cb = function (res) {
        try {
          var result = res && (res.result || (res.jsapi_resp && res.jsapi_resp.resp_json));
          if (result) {
            send({ reqUrl: url, reqBody: args.reqBody || args.req_json || "", result: result,
              article: { biz: window.biz || "", mid: window.mid || window.appmsgid || "", idx: window.idx || "1", title: window.msg_title || document.title || "" } });
          } else {
            diag("empty-result", { keys: res ? Object.keys(res) : null });
          }
        } catch (e) {}
        return orig.apply(this, arguments);
      };
    }
    return invoke.apply(this, [name, args, cb].concat([].slice.call(arguments, 3)));
  };
  try {
    bridge.invoke = hooked;
    if (bridge.invoke !== hooked) Object.defineProperty(bridge, "invoke", { value: hooked, configurable: true, writable: true });
    bridge.__nuttle = true;
    return bridge;
  } catch (e) {
    // 桥对象被冻结：换一个以它为原型、只覆盖 invoke 的对象
    var alt = Object.create(bridge, { invoke: { value: hooked }, __nuttle: { value: true } });
    diag("wrap-proxy", { bridge: k, error: String(e) });
    return alt;
  }
}

// 桥对象由客户端注入，时机不定：已经有就直接包，没有就在赋值时包，再加 Ready 事件兜底
["WeixinJSBridge", "WeixinPrefecherJSBridge"].forEach(function (k) {
  var v = window[k];
  if (v) {
    var w = wrap(v, k);
    if (w && w !== v) try { Object.defineProperty(window, k, { value: w, configurable: true, writable: true }); } catch (e) { diag("replace-failed", { bridge: k, error: String(e) }); }
    return;
  }
  try {
    Object.defineProperty(window, k, { configurable: true, get: function () { return v; }, set: function (x) { v = wrap(x, k) || x; } });
  } catch (e) {
    diag("define-failed", { bridge: k, error: String(e) });
  }
});
document.addEventListener("WeixinJSBridgeReady", function () {
  var b = window.WeixinJSBridge, w = wrap(b, "WeixinJSBridge");
  if (w && w !== b) try { Object.defineProperty(window, "WeixinJSBridge", { value: w, configurable: true, writable: true }); } catch (e) { diag("replace-failed", { error: String(e) }); }
});
