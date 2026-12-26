import Foundation

public enum PostKind: String, CaseIterable, Sendable, Identifiable {
    case post
    case page

    public var id: String { rawValue }
    public var label: String { self == .post ? "投稿" : "固定ページ" }
    var directory: String { self == .post ? "content/posts" : "content/pages" }
}

/// 一覧に出す記事の要約。
public struct PostSummary: Identifiable, Equatable, Sendable {
    public var id: URL { url }
    public var url: URL
    public var kind: PostKind
    public var title: String
    public var date: Date?
    public var draft: Bool
    /// 読めなかったときの理由。
    public var error: String?
    public var fileName: String { url.lastPathComponent }
}

/// eisukenakanishi.com のリポジトリ (site.toml と content/ のあるフォルダ)。
public struct BlogRepository: Sendable {
    public let root: URL

    public init(root: URL) {
        self.root = root.standardizedFileURL
    }

    public static func isBlogRoot(_ url: URL) -> Bool {
        let fm = FileManager.default
        return fm.fileExists(atPath: url.appending(path: "site.toml").path)
            && fm.fileExists(atPath: url.appending(path: "content").path)
    }

    public var staticDir: URL { root.appending(path: "static") }

    public func directory(for kind: PostKind) -> URL {
        root.appending(path: kind.directory)
    }

    /// サイトの本番 URL (site.toml の base_url)。
    public func baseURL() -> String {
        guard let text = try? String(contentsOf: root.appending(path: "site.toml"), encoding: .utf8) else {
            return ""
        }
        for section in TOMLLite.sections(text) where section.name == nil {
            for case .entry(let e) in section.items where e.key == "base_url" {
                if case .string(let s)? = try? TOMLLite.parseValue(e.rawValue) { return s }
            }
        }
        return ""
    }

    // MARK: - 一覧と読み書き

    public func list(_ kind: PostKind) -> [PostSummary] {
        let dir = directory(for: kind)
        let urls = (try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? []
        return urls
            .filter { $0.pathExtension == "md" }
            .map { URL(fileURLWithPath: $0.standardizedFileURL.path) }
            .map { url in
                do {
                    let doc = try load(url)
                    return PostSummary(url: url, kind: kind, title: doc.title, date: PostDate.date(from: doc.date), draft: doc.draft)
                } catch {
                    return PostSummary(url: url, kind: kind, title: url.deletingPathExtension().lastPathComponent,
                                       date: nil, draft: false, error: error.localizedDescription)
                }
            }
            .sorted { ($0.date ?? .distantPast) > ($1.date ?? .distantPast) }
    }

    public func load(_ url: URL) throws -> PostDocument {
        try PostDocument.parse(String(contentsOf: url, encoding: .utf8))
    }

    public func save(_ doc: PostDocument, to url: URL) throws {
        try doc.serialized().write(to: url, atomically: true, encoding: .utf8)
    }

    /// 新しい記事のファイルを作る。ファイル名はスラッグ。
    public func create(kind: PostKind, title: String, slug: String, now: Date = Date()) throws -> URL {
        let slug = slug.trimmingCharacters(in: .whitespaces)
        guard Slug.isValid(slug) else { throw RepositoryError.invalidSlug }
        let dir = directory(for: kind)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = URL(fileURLWithPath: dir.appending(path: "\(slug).md").standardizedFileURL.path)
        if FileManager.default.fileExists(atPath: url.path) { throw RepositoryError.alreadyExists(url.lastPathComponent) }
        if kind == .post, list(.post).contains(where: { (try? load($0.url))?.slug == slug }) {
            throw RepositoryError.alreadyExists(slug)
        }
        let doc = PostDocument(title: title, date: PostDate.string(from: now), slug: slug, draft: true, body: "\n")
        try save(doc, to: url)
        return url
    }

    /// 記事のサイト内パス (sitegen と同じ決め方)。
    public func sitePath(of doc: PostDocument, kind: PostKind) -> String {
        if let link = doc.wpPermalink, let path = Self.permalinkPath(link), path != "/" {
            return path
        }
        switch kind {
        case .post:
            guard let date = PostDate.date(from: doc.date) else { return "/\(doc.slug)/" }
            // 前付けに書かれた時差のまま年月日を出す
            let tz = Self.timeZone(of: doc.date) ?? .current
            var cal = Calendar(identifier: .gregorian)
            cal.timeZone = tz
            let c = cal.dateComponents([.year, .month, .day], from: date)
            return String(format: "/%04d/%02d/%02d/", c.year!, c.month!, c.day!) + doc.slug + "/"
        case .page:
            return "/\(doc.slug)/"
        }
    }

    static func timeZone(of rfc3339: String) -> TimeZone? {
        let s = rfc3339.trimmingCharacters(in: .whitespaces)
        if s.hasSuffix("Z") { return TimeZone(secondsFromGMT: 0) }
        guard s.count >= 6 else { return nil }
        let tail = s.suffix(6) // +09:00
        let sign: Int = tail.first == "-" ? -1 : 1
        let parts = tail.dropFirst().split(separator: ":")
        guard parts.count == 2, let h = Int(parts[0]), let m = Int(parts[1]) else { return nil }
        return TimeZone(secondsFromGMT: sign * (h * 3600 + m * 60))
    }

    static func permalinkPath(_ link: String) -> String? {
        let afterScheme = link.range(of: "://").map { String(link[$0.upperBound...]) } ?? link
        var path = afterScheme.firstIndex(of: "/").map { String(afterScheme[$0...]) } ?? "/"
        if let q = path.firstIndex(where: { $0 == "?" || $0 == "#" }) { path = String(path[..<q]) }
        path = path.removingPercentEncoding ?? path
        if !path.hasSuffix("/") { path += "/" }
        return path
    }

    // MARK: - カテゴリ・タグの候補

    public func knownTerms() -> (categories: [String], tags: [String]) {
        var cats: Set<String> = []
        var tags: Set<String> = []
        if let text = try? String(contentsOf: root.appending(path: "content/taxonomies.toml"), encoding: .utf8) {
            for section in TOMLLite.sections(text) {
                for case .entry(let e) in section.items {
                    if section.name == "categories" { cats.insert(e.key) }
                    if section.name == "tags" { tags.insert(e.key) }
                }
            }
        }
        for kind in PostKind.allCases {
            for summary in list(kind) {
                if let doc = try? load(summary.url) {
                    cats.formUnion(doc.categories)
                    tags.formUnion(doc.tags)
                }
            }
        }
        return (cats.sorted(), tags.sorted())
    }

    // MARK: - 画像

    /// 画像を static/images/年/月/ にコピーし、記事に書くパス (/images/...) を返す。
    public func importImage(from source: URL, now: Date = Date()) throws -> String {
        let data = try Data(contentsOf: source)
        return try importImage(data: data, fileName: source.lastPathComponent, now: now)
    }

    public func importImage(data: Data, fileName: String, now: Date = Date()) throws -> String {
        let cal = Calendar(identifier: .gregorian)
        let c = cal.dateComponents([.year, .month], from: now)
        let sub = String(format: "images/%04d/%02d", c.year!, c.month!)
        let dir = staticDir.appending(path: sub)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)

        let name = Self.safeFileName(fileName)
        let base = (name as NSString).deletingPathExtension
        let ext = (name as NSString).pathExtension
        var candidate = name
        var n = 2
        while FileManager.default.fileExists(atPath: dir.appending(path: candidate).path) {
            if let existing = try? Data(contentsOf: dir.appending(path: candidate)), existing == data {
                return "/\(sub)/\(candidate)" // 同じ画像はもう入っている
            }
            candidate = ext.isEmpty ? "\(base)-\(n)" : "\(base)-\(n).\(ext)"
            n += 1
        }
        try data.write(to: dir.appending(path: candidate), options: .atomic)
        return "/\(sub)/\(candidate)"
    }

    /// URL にそのまま使える名前にする (英数字・-・_・. 以外は - に)。
    static func safeFileName(_ name: String) -> String {
        let ext = (name as NSString).pathExtension.lowercased()
        let base = (name as NSString).deletingPathExtension
        var out = ""
        for s in base.lowercased().unicodeScalars {
            if ("a"..."z").contains(s) || ("0"..."9").contains(s) || s == "_" || s == "-" {
                out.unicodeScalars.append(s)
            } else if !out.hasSuffix("-") {
                out += "-"
            }
        }
        out = out.trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        if out.isEmpty { out = "image" }
        return ext.isEmpty ? out : "\(out).\(ext == "jpeg" ? "jpg" : ext)"
    }
}

public enum RepositoryError: Error, LocalizedError, Equatable {
    case invalidSlug
    case alreadyExists(String)

    public var errorDescription: String? {
        switch self {
        case .invalidSlug: "スラッグには /、空白、先頭の . を使えません。"
        case .alreadyExists(let s): "「\(s)」はもうあります。別のスラッグにしてください。"
        }
    }
}

public enum Slug {
    /// ファイル名と URL に使えるか。日本語は使える (既存の記事にもある)。
    public static func isValid(_ s: String) -> Bool {
        guard !s.isEmpty, !s.hasPrefix(".") else { return false }
        return !s.contains { $0 == "/" || $0 == "\\" || $0 == "?" || $0 == "#" || $0 == "%" || $0.isWhitespace }
    }

    /// タイトルから作るスラッグの候補。英数字だけの部分を - でつなぐ。何も残らなければ日付。
    public static func suggest(from title: String, now: Date = Date()) -> String {
        var out = ""
        for s in title.lowercased().unicodeScalars {
            if ("a"..."z").contains(s) || ("0"..."9").contains(s) {
                out.unicodeScalars.append(s)
            } else if !out.isEmpty, !out.hasSuffix("-") {
                out += "-"
            }
        }
        out = out.trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        if out.count >= 3 { return out }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyyMMdd-HHmm"
        return "post-" + f.string(from: now)
    }
}
