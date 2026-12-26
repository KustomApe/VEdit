import Foundation

/// 記事ファイル 1 つ分 (`+++` で囲んだ TOML の前付け + Markdown の本文)。
/// 前付けのうち、このアプリで編集しない項目 (`[extra]` など) は書いてあったまま残す。
public struct PostDocument: Equatable, Sendable {
    public var title: String
    public var date: String
    public var updated: String?
    public var slug: String
    public var draft: Bool
    public var description: String?
    public var categories: [String]
    public var tags: [String]
    public var body: String

    /// 編集対象外として残す、表の外のエントリ (title などの既知のキー以外)。
    var otherTopLevel: [TOMLLite.Item] = []
    /// `[taxonomies]` の categories / tags 以外の行。
    var otherTaxonomies: [TOMLLite.Item] = []
    /// `[taxonomies]` 以外の区画 (`[extra]` など)。
    var otherSections: [TOMLLite.Section] = []
    /// 元のファイルに書いてあったか (空の配列を書き足して差分を出さないため)。
    /// 既知のキーの元の行。値が変わっていなければ、その書き方のまま書き戻す。
    var originalLines: [String: RawLine] = [:]
    var hadCategories = false
    var hadTags = false
    /// `[taxonomies]` が `[extra]` などの後ろにあったときの位置。
    var taxonomiesIndex: Int?

    struct RawLine: Equatable, Sendable {
        var value: String
        var raw: String
    }

    public init(title: String, date: String, slug: String, draft: Bool = true, body: String = "") {
        self.title = title
        self.date = date
        self.slug = slug
        self.draft = draft
        self.categories = []
        self.tags = []
        self.body = body
    }

    /// WordPress から移した記事なら、その時の URL。
    public var wpPermalink: String? {
        for section in otherSections where section.name == "extra" {
            for case .entry(let e) in section.items where e.key == "wp_permalink" {
                if case .string(let s)? = try? TOMLLite.parseValue(e.rawValue) { return s }
            }
        }
        return nil
    }

    // MARK: - 読み込み

    public static func parse(_ text: String) throws -> PostDocument {
        let text = text.replacingOccurrences(of: "\r\n", with: "\n")
        guard text.hasPrefix("+++\n") else {
            throw TOMLLite.ParseError(message: "先頭に +++ で囲んだ前付けがありません")
        }
        let rest = text.dropFirst(4)
        let front: Substring
        let body: Substring
        if rest.hasPrefix("+++\n") {
            front = ""
            body = rest.dropFirst(4)
        } else if let r = rest.range(of: "\n+++\n") {
            front = rest[..<r.lowerBound]
            body = rest[r.upperBound...]
        } else if rest.hasSuffix("\n+++") {
            front = rest.dropLast(4)
            body = ""
        } else {
            throw TOMLLite.ParseError(message: "前付けの終わりの +++ がありません")
        }

        var doc = PostDocument(title: "", date: "", slug: "", draft: false, body: String(body))
        var seen: Set<String> = []
        for section in TOMLLite.sections(String(front)) {
            switch section.name {
            case nil:
                for item in section.items {
                    guard case .entry(let e) = item else {
                        doc.otherTopLevel.append(item)
                        continue
                    }
                    if let v = try? string(e) { doc.originalLines[e.key] = RawLine(value: v, raw: e.raw) }
                    switch e.key {
                    case "title": doc.title = try string(e); seen.insert("title")
                    case "date": doc.date = try string(e); seen.insert("date")
                    case "updated": doc.updated = try string(e)
                    case "slug": doc.slug = try string(e); seen.insert("slug")
                    case "draft":
                        guard case .bool(let b) = try TOMLLite.parseValue(e.rawValue) else {
                            throw TOMLLite.ParseError(message: "draft は true か false にしてください")
                        }
                        doc.draft = b
                    case "description": doc.description = try string(e)
                    default: doc.otherTopLevel.append(item)
                    }
                }
            case "taxonomies":
                doc.taxonomiesIndex = doc.otherSections.count
                for item in section.items {
                    if case .entry(let e) = item, e.key == "categories" || e.key == "tags" {
                        guard case .stringArray(let a) = try TOMLLite.parseValue(e.rawValue) else {
                            throw TOMLLite.ParseError(message: "\(e.key) は文字列の配列にしてください")
                        }
                        if e.key == "categories" { doc.categories = a; doc.hadCategories = true } else { doc.tags = a; doc.hadTags = true }
                    } else {
                        doc.otherTaxonomies.append(item)
                    }
                }
            default:
                doc.otherSections.append(section)
            }
        }
        for key in ["title", "date", "slug"] where !seen.contains(key) {
            throw TOMLLite.ParseError(message: "前付けに \(key) がありません")
        }
        return doc
    }

    private static func string(_ e: TOMLLite.Entry) throws -> String {
        guard case .string(let s) = try TOMLLite.parseValue(e.rawValue) else {
            throw TOMLLite.ParseError(message: "\(e.key) は文字列にしてください")
        }
        return s
    }

    // MARK: - 書き出し

    public func serialized() -> String {
        var lines: [String] = []
        func line(_ key: String, _ value: String) -> String {
            if let o = originalLines[key], o.value == value { return o.raw }
            return "\(key) = \(TOMLLite.encode(value))"
        }
        lines.append(line("title", title))
        lines.append(line("date", date))
        if let updated, !updated.isEmpty { lines.append(line("updated", updated)) }
        lines.append(line("slug", slug))
        lines.append("draft = \(draft)")
        if let description, !description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            lines.append(line("description", description))
        }
        lines += Self.render(Self.trimmingBlankLines(otherTopLevel))

        var taxonomies: [String] = []
        if !categories.isEmpty || hadCategories { taxonomies.append("categories = \(TOMLLite.encode(categories))") }
        if !tags.isEmpty || hadTags { taxonomies.append("tags = \(TOMLLite.encode(tags))") }
        taxonomies += Self.render(Self.trimmingBlankLines(otherTaxonomies))

        var sections: [[String]] = otherSections.map { section in
            (section.header.map { [$0] } ?? []) + Self.render(Self.trimmingBlankLines(section.items))
        }
        if !taxonomies.isEmpty || taxonomiesIndex != nil {
            sections.insert(["[taxonomies]"] + taxonomies, at: min(taxonomiesIndex ?? 0, sections.count))
        }
        for section in sections {
            lines.append("")
            lines += section
        }
        return "+++\n" + lines.joined(separator: "\n") + "\n+++\n" + body
    }

    private static func render(_ items: [TOMLLite.Item]) -> [String] {
        items.map {
            switch $0 {
            case .entry(let e): e.raw
            case .other(let s): s
            }
        }
    }

    private static func trimmingBlankLines(_ items: [TOMLLite.Item]) -> [TOMLLite.Item] {
        func blank(_ i: TOMLLite.Item) -> Bool {
            if case .other(let s) = i { return s.trimmingCharacters(in: .whitespaces).isEmpty }
            return false
        }
        var a = items
        while let f = a.first, blank(f) { a.removeFirst() }
        while let l = a.last, blank(l) { a.removeLast() }
        return a
    }
}

public enum PostDate {
    /// sitegen が読める RFC 3339 の形 (例: 2026-12-26T18:00:00+09:00)。
    public static func string(from date: Date, timeZone: TimeZone = .current) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = timeZone
        f.dateFormat = "yyyy-MM-dd'T'HH:mm:ssxxx"
        return f.string(from: date)
    }

    public static func date(from string: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        if let d = f.date(from: string.trimmingCharacters(in: .whitespaces)) { return d }
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.date(from: string.trimmingCharacters(in: .whitespaces))
    }
}
