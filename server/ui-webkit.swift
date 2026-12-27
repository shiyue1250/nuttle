// 屏幕外的系统 WebKit 窗口，给 ui-webkit.mjs 用：一行一条命令 {id, op, ...}，一行一条回答 {id, value|error}
import AppKit
import WebKit

setbuf(stdout, nil)
let app = NSApplication.shared
app.setActivationPolicy(.prohibited)

// 哪个键按着，WebKit 问的是系统；模拟的按键系统不知道，这里替它答
var held = false
let buttons: @convention(block) (AnyObject) -> UInt = { _ in held ? 1 : 0 }
method_setImplementation(class_getClassMethod(NSEvent.self, NSSelectorFromString("pressedMouseButtons"))!, imp_implementationWithBlock(buttons))

// 在 WebKit 眼里一直是当前窗口（控件照当前窗口的颜色画），实际不抢焦点
final class Front: NSWindow { override var isKeyWindow: Bool { true }; override var isMainWindow: Bool { true }; override var canBecomeKey: Bool { true } }

final class Host: NSObject, WKNavigationDelegate {
    let win: NSWindow
    let web: WKWebView
    var loading: Int?

    override init() {
        let cfg = WKWebViewConfiguration()
        cfg.websiteDataStore = .nonPersistent()
        cfg.preferences.isElementFullscreenEnabled = true   // 正式程序也开着
        win = Front(contentRect: NSRect(x: -9000, y: -9000, width: 1240, height: 880), styleMask: [.borderless], backing: .buffered, defer: false)
        web = WKWebView(frame: NSRect(x: 0, y: 0, width: 1240, height: 880), configuration: cfg)
        super.init()
        // 不在屏幕上也照常计时、照常画
        let sel = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
        if web.responds(to: sel) {
            typealias F = @convention(c) (NSObject, Selector, Bool) -> Void
            unsafeBitCast(web.method(for: sel), to: F.self)(web, sel, false)
        }
        web.navigationDelegate = self
        win.contentView = web
        win.orderBack(nil)
        win.makeFirstResponder(web)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: win)
    }

    func say(_ id: Int, _ v: Any?, _ err: String? = nil) {
        var o: [String: Any] = ["id": id]
        if let err { o["error"] = err } else { o["value"] = v ?? NSNull() }
        let d = try! JSONSerialization.data(withJSONObject: o)
        FileHandle.standardOutput.write(d + Data([10]))
    }

    func run(_ m: [String: Any]) {
        let id = m["id"] as! Int
        switch m["op"] as! String {
        case "load":
            loading = id
            web.load(URLRequest(url: URL(string: m["url"] as! String)!, cachePolicy: .reloadIgnoringLocalCacheData))
        case "size":
            let s = NSSize(width: m["w"] as! Int, height: m["h"] as! Int)
            win.setContentSize(s); web.frame = NSRect(origin: .zero, size: s)
            say(id, true)
        case "eval":
            // 同调试接口的 Runtime.evaluate：全局求值，取最后一个表达式的值，是 Promise 就等它
            let body = "const v = await (0, eval)(src); return v === undefined ? null : JSON.stringify(v);"
            web.callAsyncJavaScript(body, arguments: ["src": m["js"] as! String], in: nil, in: .page) { r in
                switch r {
                case .success(let v): self.say(id, v is NSNull ? nil : v)
                case .failure(let e): self.say(id, nil, ((e as NSError).userInfo["WKJavaScriptExceptionMessage"] as? String) ?? e.localizedDescription)
                }
            }
        case "shot":
            web.takeSnapshot(with: nil) { img, e in
                guard let t = img?.tiffRepresentation, let b = NSBitmapImageRep(data: t) else { return self.say(id, nil, e?.localizedDescription ?? "no image") }
                let q = m["type"] as? String == "png" ? b.representation(using: .png, properties: [:]) : b.representation(using: .jpeg, properties: [.compressionFactor: 0.75])
                self.say(id, q!.base64EncodedString())
            }
        case "mouse":   // 事件只交给这个窗口，不动真鼠标
            let t = m["t"] as! String, k: NSEvent.EventType = t == "down" ? .leftMouseDown : t == "up" ? .leftMouseUp : t == "drag" ? .leftMouseDragged : .mouseMoved
            let at = NSPoint(x: (m["x"] as! NSNumber).doubleValue, y: Double(web.frame.height) - (m["y"] as! NSNumber).doubleValue)
            let e = NSEvent.mouseEvent(with: k, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber, context: nil, eventNumber: 0, clickCount: (m["n"] as? Int) ?? 1, pressure: t == "up" ? 0 : 1)!
            held = t == "down" || t == "drag"
            switch t { case "down": web.mouseDown(with: e); case "up": web.mouseUp(with: e); case "drag": web.mouseDragged(with: e); default: web.mouseMoved(with: e) }
            // 页面处理完才回答：没处理完的鼠标事件会被 WebKit 合并
            let done: @convention(block) () -> Void = { self.say(id, true) }
            web.perform(NSSelectorFromString("_doAfterProcessingAllPendingMouseEvents:"), with: unsafeBitCast(done, to: AnyObject.self))
        case "key":
            let c = m["c"] as! String, code = UInt16((m["code"] as! NSNumber).intValue)
            for k in [NSEvent.EventType.keyDown, .keyUp] { let e = NSEvent.keyEvent(with: k, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber, context: nil, characters: c, charactersIgnoringModifiers: c, isARepeat: false, keyCode: code)!; k == .keyDown ? web.keyDown(with: e) : web.keyUp(with: e) }
            say(id, true)
        case "quit":
            exit(0)
        default: say(id, nil, "?")
        }
    }
    func webView(_ w: WKWebView, didFinish n: WKNavigation!) { if let id = loading { loading = nil; say(id, true) } }
    func webView(_ w: WKWebView, didFail n: WKNavigation!, withError e: Error) { if let id = loading { loading = nil; say(id, nil, e.localizedDescription) } }
    func webView(_ w: WKWebView, didFailProvisionalNavigation n: WKNavigation!, withError e: Error) { if let id = loading { loading = nil; say(id, nil, e.localizedDescription) } }
    func webViewWebContentProcessDidTerminate(_ w: WKWebView) { FileHandle.standardError.write("web process died\n".data(using: .utf8)!); exit(3) }
}

let host = Host()
Thread.detachNewThread {
    while let l = readLine(strippingNewline: true) {
        guard let m = try? JSONSerialization.jsonObject(with: Data(l.utf8)) as? [String: Any] else { continue }
        DispatchQueue.main.async { host.run(m) }
    }
    exit(0)   // 对面退了，跟着退
}
app.run()
