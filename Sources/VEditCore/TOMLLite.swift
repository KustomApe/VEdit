import Foundation

/// 記事の前付けに出てくる範囲だけを扱う、小さな TOML の読み書き。
/// 文字列 (基本・リテラル)、真偽値、文字列の配列を値として読める。それ以外の値は生のまま残す。
public enum TOMLLite {
    /// `key = value` 1 つ分。`raw` は元の行 (複数行の配列なら複数行) をそのまま持つ。
    public struct Entry: Equatable, Sendable {
        public var key: String
        public var rawValue: String
        public var raw: String
    }

    /// ファイル中の 1 区画。`header` が nil なら先頭の (表の外の) 区画。
    public struct Section: Equatable, Sendable {
        public var header: String?
        /// 区画の名前。`[taxonomies]` なら "taxonomies"。
        public var name: String?
        /// 行のまとまり。キーと値の組か、空行・コメントなどの生の行。
        public var items: [Item]
    }

    public enum Item: Equatable, Sendable {
        case entry(Entry)
        case other(String)
    }

    public enum Value: Equatable, Sendable {
        case string(String)
        case bool(Bool)
        case stringArray([String])
    }

    public struct ParseError: Error, LocalizedError, Equatable {
        public var message: String
        public var errorDescription: String? { message }
    }

    // MARK: - 区画とエントリへの分割

    public static func sections(_ text: String) -> [Section] {
        var result = [Section(header: nil, name: nil, items: [])]
        let lines = text.components(separatedBy: "\n")
        var i = 0
        while i < lines.count {
            let line = lines[i]
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.hasPrefix("["), !trimmed.hasPrefix("[["), trimmed.hasSuffix("]") {
                let name = String(trimmed.dropFirst().dropLast()).trimmingCharacters(in: .whitespaces)
                result.append(Section(header: line, name: name, items: []))
                i += 1
                continue
            }
            if trimmed.hasPrefix("[[") {
                // 表の配列。中身は解釈せず、区画として残す。
                result.append(Section(header: line, name: trimmed, items: []))
                i += 1
                continue
            }
            if trimmed.isEmpty || trimmed.hasPrefix("#") {
                result[result.count - 1].items.append(.other(line))
                i += 1
                continue
            }
            guard let eq = indexOfAssignment(in: line) else {
                result[result.count - 1].items.append(.other(line))
                i += 1
                continue
            }
            let key = unquoteKey(String(line[..<eq]).trimmingCharacters(in: .whitespaces))
            var value = String(line[line.index(after: eq)...]).trimmingCharacters(in: .whitespaces)
            var rawLines = [line]
            // 複数行の配列・文字列は閉じるまで読む
            while !isComplete(value), i + 1 < lines.count {
                i += 1
                rawLines.append(lines[i])
                value += "\n" + lines[i]
            }
            result[result.count - 1].items.append(.entry(Entry(key: key, rawValue: value, raw: rawLines.joined(separator: "\n"))))
            i += 1
        }
        return result
    }

    /// 引用符の外にある最初の `=` の位置。
    static func indexOfAssignment(in line: String) -> String.Index? {
        var quote: Character?
        for idx in line.indices {
            let c = line[idx]
            if let q = quote {
                if c == q { quote = nil }
            } else if c == "\"" || c == "'" {
                quote = c
            } else if c == "=" {
                return idx
            } else if c == "#" {
                return nil
            }
        }
        return nil
    }

    static func unquoteKey(_ key: String) -> String {
        if key.count >= 2, let f = key.first, f == key.last, f == "\"" || f == "'" {
            if f == "\"", case .string(let s)? = try? parseValue(key) { return s }
            return String(key.dropFirst().dropLast())
        }
        return key
    }

    /// 値が閉じているか (配列の括弧、三重引用符)。
    static func isComplete(_ value: String) -> Bool {
        if value.hasPrefix("\"\"\"") {
            return value.count >= 6 && value.dropFirst(3).contains("\"\"\"")
        }
        if value.hasPrefix("'''") {
            return value.count >= 6 && value.dropFirst(3).contains("'''")
        }
        guard value.hasPrefix("[") else { return true }
        var depth = 0
        var quote: Character?
        var escaped = false
        for c in value {
            if let q = quote {
                if escaped { escaped = false; continue }
                if c == "\\" && q == "\"" { escaped = true; continue }
                if c == q { quote = nil }
                continue
            }
            switch c {
            case "\"", "'": quote = c
            case "[": depth += 1
            case "]": depth -= 1
            case "#":
                // 行末までコメント。複数行の配列の途中のコメントは改行まで飛ばすのが正しいが、
                // ここでは括弧の数え方に影響しないよう何もしない。
                break
            default: break
            }
        }
        return depth <= 0
    }

    // MARK: - 値

    public static func parseValue(_ raw: String) throws -> Value {
        var p = Scanner(raw)
        let v = try p.value()
        p.skipSpaceAndComments()
        guard p.atEnd else { throw ParseError(message: "値の後ろに余分な文字があります: \(raw)") }
        return v
    }

    public static func encode(_ s: String) -> String {
        var out = "\""
        for scalar in s.unicodeScalars {
            switch scalar {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            case "\u{08}": out += "\\b"
            case "\u{0C}": out += "\\f"
            default:
                if scalar.value < 0x20 || scalar.value == 0x7F {
                    out += String(format: "\\u%04X", scalar.value)
                } else {
                    out.unicodeScalars.append(scalar)
                }
            }
        }
        return out + "\""
    }

    public static func encode(_ array: [String]) -> String {
        "[" + array.map { encode($0) }.joined(separator: ", ") + "]"
    }

    public static func encodeKey(_ key: String) -> String {
        let bare = key.unicodeScalars.allSatisfy {
            ("a"..."z").contains($0) || ("A"..."Z").contains($0) || ("0"..."9").contains($0) || $0 == "_" || $0 == "-"
        }
        return bare && !key.isEmpty ? key : encode(key)
    }

    struct Scanner {
        let chars: [Character]
        var pos = 0
        init(_ s: String) { chars = Array(s) }
        var atEnd: Bool { pos >= chars.count }
        var peek: Character? { atEnd ? nil : chars[pos] }

        mutating func skipSpaceAndComments() {
            while let c = peek {
                if c == " " || c == "\t" || c == "\n" || c == "\r" {
                    pos += 1
                } else if c == "#" {
                    while let d = peek, d != "\n" { _ = d; pos += 1 }
                } else {
                    break
                }
            }
        }

        mutating func value() throws -> Value {
            skipSpaceAndComments()
            guard let c = peek else { throw ParseError(message: "値がありません") }
            switch c {
            case "\"", "'":
                return .string(try string())
            case "[":
                pos += 1
                var items: [String] = []
                while true {
                    skipSpaceAndComments()
                    if peek == "]" { pos += 1; break }
                    guard let q = peek, q == "\"" || q == "'" else {
                        throw ParseError(message: "配列には文字列だけを書けます")
                    }
                    items.append(try string())
                    skipSpaceAndComments()
                    if peek == "," { pos += 1; continue }
                    skipSpaceAndComments()
                    if peek == "]" { pos += 1; break }
                    throw ParseError(message: "配列の区切りが違います")
                }
                return .stringArray(items)
            default:
                let rest = String(chars[pos...])
                if rest.hasPrefix("true") { pos += 4; return .bool(true) }
                if rest.hasPrefix("false") { pos += 5; return .bool(false) }
                throw ParseError(message: "この形式の値は読めません: \(rest)")
            }
        }

        mutating func string() throws -> String {
            let q = chars[pos]
            let triple = pos + 2 < chars.count && chars[pos + 1] == q && chars[pos + 2] == q
            if triple {
                pos += 3
                // 開きの直後の改行は捨てる
                if peek == "\n" { pos += 1 }
                var out = ""
                while true {
                    guard !atEnd else { throw ParseError(message: "文字列が閉じていません") }
                    if chars[pos] == q, pos + 2 < chars.count, chars[pos + 1] == q, chars[pos + 2] == q {
                        pos += 3
                        return out
                    }
                    if q == "\"", chars[pos] == "\\" {
                        out += try escape()
                    } else {
                        out.append(chars[pos]); pos += 1
                    }
                }
            }
            pos += 1
            var out = ""
            while true {
                guard let c = peek, c != "\n" else { throw ParseError(message: "文字列が閉じていません") }
                if c == q { pos += 1; return out }
                if q == "\"", c == "\\" {
                    out += try escape()
                } else {
                    out.append(c); pos += 1
                }
            }
        }

        mutating func escape() throws -> String {
            pos += 1 // バックスラッシュ
            guard let c = peek else { throw ParseError(message: "エスケープが途中で終わっています") }
            pos += 1
            switch c {
            case "n": return "\n"
            case "t": return "\t"
            case "r": return "\r"
            case "b": return "\u{08}"
            case "f": return "\u{0C}"
            case "\"": return "\""
            case "\\": return "\\"
            case "u", "U":
                let n = c == "u" ? 4 : 8
                guard pos + n <= chars.count, let v = UInt32(String(chars[pos..<pos + n]), radix: 16),
                      let s = Unicode.Scalar(v) else {
                    throw ParseError(message: "\\u の後ろの 16 進数が違います")
                }
                pos += n
                return String(Character(s))
            case "\n":
                // 行末のバックスラッシュ: 次の空白まで読み飛ばす
                while let d = peek, d == " " || d == "\t" || d == "\n" { _ = d; pos += 1 }
                return ""
            default:
                throw ParseError(message: "知らないエスケープです: \\\(c)")
            }
        }
    }
}
