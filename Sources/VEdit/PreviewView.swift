import AppKit
import SwiftUI
import UniformTypeIdentifiers
import VEditCore
import WebKit

/// サイトの CSS で記事を表示する。`/css/style.css` や `/wp-content/...` はブログの static/ から読む。
struct PreviewView: NSViewRepresentable {
    var doc: PostDocument
    var staticDir: URL
    var scrollFraction: Double

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        let handler = StaticFileHandler(root: staticDir)
        config.setURLSchemeHandler(handler, forURLScheme: PreviewHTML.scheme)
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        web.setValue(false, forKey: "drawsBackground")
        context.coordinator.handler = handler
        context.coordinator.web = web
        web.loadHTMLString(PreviewHTML.shell(), baseURL: URL(string: "\(PreviewHTML.scheme):///")!)
        return web
    }

    func updateNSView(_ web: WKWebView, context: Context) {
        let c = context.coordinator
        c.handler?.root = staticDir
        c.render(doc)
        c.scroll(to: scrollFraction)
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        weak var web: WKWebView?
        var handler: StaticFileHandler?
        private var loaded = false
        private var pending: PostDocument?
        private var lastRendered: PostDocument?
        private var renderTask: Task<Void, Never>?
        private var lastScroll: Double = -1

        func render(_ doc: PostDocument) {
            guard doc != lastRendered else { return }
            pending = doc
            guard loaded else { return }
            renderTask?.cancel()
            // 打つたびに描き直すと重いので少し待つ
            let delay = lastRendered == nil ? 0 : 200
            renderTask = Task { [weak self] in
                try? await Task.sleep(for: .milliseconds(delay))
                guard !Task.isCancelled, let self, let doc = self.pending else { return }
                await self.apply(doc)
            }
        }

        private func apply(_ doc: PostDocument) async {
            let body = await Task.detached { PreviewHTML.renderBody(doc.body) }.value
            let args: [String: Any] = [
                "header": PreviewHTML.header(for: doc),
                "body": body,
                "tags": PreviewHTML.tags(for: doc),
            ]
            _ = try? await web?.callAsyncJavaScript("vedit.update(header, body, tags)", arguments: args, contentWorld: .page)
            lastRendered = doc
            if lastScroll >= 0 { scroll(to: lastScroll, force: true) }
        }

        func scroll(to f: Double, force: Bool = false) {
            guard force || abs(f - lastScroll) > 0.001 else { return }
            lastScroll = f
            guard loaded else { return }
            web?.evaluateJavaScript("vedit.scrollToFraction(\(f))")
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            loaded = true
            if let pending { lastRendered = nil; render(pending) }
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
            // リンクはブラウザで開く
            if action.navigationType == .linkActivated, let url = action.request.url {
                if url.scheme == "http" || url.scheme == "https" { NSWorkspace.shared.open(url) }
                return .cancel
            }
            return .allow
        }
    }
}

/// `vedit-site:///path` を static/path のファイルとして返す。
final class StaticFileHandler: NSObject, WKURLSchemeHandler, @unchecked Sendable {
    var root: URL

    init(root: URL) { self.root = root }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url else { return }
        var file = root.appending(path: String(url.path.drop { $0 == "/" })).standardizedFileURL
        var isDir: ObjCBool = false
        if FileManager.default.fileExists(atPath: file.path, isDirectory: &isDir), isDir.boolValue {
            file = file.appending(path: "index.html")
        }
        guard file.path.hasPrefix(root.standardizedFileURL.path + "/"),
              let data = try? Data(contentsOf: file) else {
            task.didReceive(HTTPURLResponse(url: url, statusCode: 404, httpVersion: nil, headerFields: nil)!)
            task.didFinish()
            return
        }
        let mime = UTType(filenameExtension: file.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
        task.didReceive(URLResponse(url: url, mimeType: mime, expectedContentLength: data.count, textEncodingName: mime.hasPrefix("text/") ? "utf-8" : nil))
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {}
}

/// sitegen で生成したページをそのまま表示する。生成し直すたびに、スクロール位置を保って読み直す。
struct SitePreviewView: NSViewRepresentable {
    var outDir: URL
    /// サイト内のパス (/2026/12/26/slug/)。
    var path: String
    var generation: Int

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        let handler = StaticFileHandler(root: outDir)
        config.setURLSchemeHandler(handler, forURLScheme: PreviewHTML.scheme)
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        context.coordinator.handler = handler
        return web
    }

    func updateNSView(_ web: WKWebView, context: Context) {
        context.coordinator.handler?.root = outDir
        context.coordinator.show(path: path, generation: generation, in: web)
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        var handler: StaticFileHandler?
        private var shownPath: String?
        private var shownGeneration = -1
        private var restoreY: Double?

        func show(path: String, generation: Int, in web: WKWebView) {
            guard generation > 0, path != shownPath || generation != shownGeneration else { return }
            let samePage = path == shownPath
            shownPath = path
            shownGeneration = generation
            let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? path
            guard let url = URL(string: "\(PreviewHTML.scheme)://\(encoded)") else { return }
            if samePage {
                web.evaluateJavaScript("window.scrollY") { [weak self] y, _ in
                    MainActor.assumeIsolated {
                        self?.restoreY = y as? Double
                        web.load(URLRequest(url: url))
                    }
                }
            } else {
                restoreY = nil
                web.load(URLRequest(url: url))
            }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            if let y = restoreY {
                webView.evaluateJavaScript("window.scrollTo(0, \(y))")
                restoreY = nil
            }
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
            // サイト内のリンクはそのまま、外のリンクはブラウザで開く
            if action.navigationType == .linkActivated, let url = action.request.url, url.scheme != PreviewHTML.scheme {
                NSWorkspace.shared.open(url)
                return .cancel
            }
            return .allow
        }
    }
}
