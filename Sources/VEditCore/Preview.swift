import Foundation
import Markdown

/// プレビュー用の HTML。サイトの post.html と同じ骨組みにして、サイトの CSS がそのまま効くようにする。
public enum PreviewHTML {
    /// プレビューで static/ の中身を読むための URL スキーム。
    public static let scheme = "vedit-site"

    public static func renderBody(_ markdown: String) -> String {
        let doc = Document(parsing: markdown, options: [.disableSmartOpts, .disableSourcePosOpts])
        return rewriteURLs(HTMLFormatter.format(doc))
    }

    /// `//host/...` (プロトコル省略) は https に。`/...` はページの基準 URL (vedit-site:///) で static/ を指す。
    static func rewriteURLs(_ html: String) -> String {
        html.replacingOccurrences(of: "src=\"//", with: "src=\"https://")
            .replacingOccurrences(of: "href=\"//", with: "href=\"https://")
    }

    public static func escape(_ s: String) -> String {
        s.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
            .replacingOccurrences(of: "\"", with: "&quot;")
    }

    /// 本文以外 (タイトル・日付・カテゴリ・タグ) の HTML。
    public static func header(for doc: PostDocument) -> String {
        var h = "<h1 class=\"entry-title\">\(escape(doc.title.isEmpty ? "(タイトルなし)" : doc.title))"
        if doc.draft { h += " <span class=\"draft\">下書き</span>" }
        h += "</h1><p class=\"entry-meta meta\"><time>\(escape(displayDate(doc.date)))</time>"
        if let u = doc.updated, !u.isEmpty { h += "（更新: <time>\(escape(displayDate(u)))</time>）" }
        for c in doc.categories { h += "<a class=\"badge\">\(escape(c))</a>" }
        h += "</p>"
        return h
    }

    public static func tags(for doc: PostDocument) -> String {
        guard !doc.tags.isEmpty else { return "" }
        return "<p class=\"tags\">" + doc.tags.map { "<a>#\(escape($0))</a>" }.joined() + "</p>"
    }

    static func displayDate(_ s: String) -> String {
        // "2026-11-06T18:44:35+09:00" → "2026年11月6日" (サイトの表示に合わせる)
        let parts = s.prefix(10).split(separator: "-")
        guard parts.count == 3, let y = Int(parts[0]), let m = Int(parts[1]), let d = Int(parts[2]) else { return s }
        return "\(y)年\(m)月\(d)日"
    }

    /// 最初に 1 回だけ読み込むページ。中身は JavaScript の `vedit.update` で差し替える。
    public static func shell(siteTitle: String = "") -> String {
        """
        <!DOCTYPE html>
        <html lang="ja">
        <head>
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <link rel="stylesheet" href="/css/style.css">
        <style>
          body { margin: 0; }
          .vedit-page { max-width: 820px; margin: 0 auto; padding: 24px 28px 64px; }
          .vedit-page .badge, .vedit-page .tags a { margin-right: .6em; }
        </style>
        <script>
          window.vedit = {
            update(header, body, tags) {
              document.getElementById('vedit-header').innerHTML = header;
              document.getElementById('vedit-body').innerHTML = body;
              document.getElementById('vedit-tags').innerHTML = tags;
            },
            scrollToFraction(f) {
              const max = document.documentElement.scrollHeight - window.innerHeight;
              window.scrollTo(0, Math.max(0, max * f));
            }
          };
        </script>
        </head>
        <body>
        <div class="container"><main class="main vedit-page">
          <article class="entry post">
            <header id="vedit-header"></header>
            <div class="entry-content content" id="vedit-body"></div>
            <div id="vedit-tags"></div>
          </article>
        </main></div>
        </body>
        </html>
        """
    }
}

/// シェルに渡す文字列を単一引用符で囲む。
public func shellQuote(_ s: String) -> String {
    "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'"
}
