import AppKit
import SwiftUI
import VEditCore

/// 前付け (タイトル・日時・スラッグ・カテゴリ・タグなど) の編集欄。
struct InspectorView: View {
    @Bindable var model: AppModel
    @Binding var doc: PostDocument

    var body: some View {
        Form {
            Section("記事") {
                TextField("タイトル", text: $doc.title, axis: .vertical)
                    .lineLimit(1...4)
                TextField("スラッグ", text: $doc.slug)
                    .help("URL の最後の部分。ファイル名は変わりません。")
                if !Slug.isValid(doc.slug) {
                    Label("スラッグに / や空白は使えません", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange).font(.caption)
                }
                Toggle("下書き", isOn: $doc.draft)
                    .help("下書きはサイトに出ません")
            }

            Section("日時") {
                DateField(label: "公開日時", value: $doc.date)
                Button("公開日時を今にする") { doc.date = PostDate.string(from: Date()) }
                if let updated = doc.updated, !updated.isEmpty {
                    LabeledContent("更新日時", value: PreviewHTMLDate.display(updated))
                }
                if doc.wpPermalink != nil {
                    Text("WordPress から移した記事なので、URL は以前のまま変わりません。")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }

            Section("分類") {
                LabeledContent("カテゴリ") {
                    TokenField(tokens: $doc.categories, completions: model.terms.categories)
                }
                LabeledContent("タグ") {
                    TokenField(tokens: $doc.tags, completions: model.terms.tags)
                }
            }

            Section("説明 (検索結果・SNS 用。空なら本文の冒頭)") {
                TextField("", text: Binding(
                    get: { doc.description ?? "" },
                    set: { doc.description = $0.isEmpty ? nil : $0 }
                ), axis: .vertical)
                .lineLimit(2...6)
                .labelsHidden()
            }

            if let open = model.open, let repo = model.repo {
                Section("ファイル") {
                    LabeledContent("URL", value: repo.sitePath(of: doc, kind: open.kind))
                        .textSelection(.enabled)
                    LabeledContent("ファイル", value: open.url.lastPathComponent)
                        .textSelection(.enabled)
                    HStack {
                        Button("Finder で表示") { model.revealInFinder() }
                        if let live = model.liveURL {
                            Button("サイトで開く") { NSWorkspace.shared.open(live) }
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}

enum PreviewHTMLDate {
    static func display(_ s: String) -> String {
        guard let d = PostDate.date(from: s) else { return s }
        return d.formatted(date: .abbreviated, time: .shortened)
    }
}

/// RFC 3339 の文字列を DatePicker で編集する。
struct DateField: View {
    var label: String
    @Binding var value: String

    var body: some View {
        if let date = PostDate.date(from: value) {
            DatePicker(label, selection: Binding(
                get: { date },
                set: { value = PostDate.string(from: $0) }
            ))
        } else {
            TextField(label, text: $value)
                .help("例: 2026-12-26T18:00:00+09:00")
        }
    }
}

/// NSTokenField を使った、カテゴリ・タグの入力欄。
struct TokenField: NSViewRepresentable {
    @Binding var tokens: [String]
    var completions: [String]

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSTokenField {
        let field = NSTokenField()
        field.delegate = context.coordinator
        field.tokenizingCharacterSet = CharacterSet(charactersIn: ",、")
        field.completionDelay = 0.1
        field.placeholderString = "入力して Return"
        field.objectValue = tokens
        field.lineBreakMode = .byWordWrapping
        field.cell?.wraps = true
        field.cell?.isScrollable = false
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateNSView(_ field: NSTokenField, context: Context) {
        context.coordinator.parent = self
        let current = (field.objectValue as? [String]) ?? []
        if current != tokens, field.currentEditor() == nil {
            field.objectValue = tokens
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTokenFieldDelegate {
        var parent: TokenField
        init(_ parent: TokenField) { self.parent = parent }

        func controlTextDidChange(_ obj: Notification) { sync(obj) }
        func controlTextDidEndEditing(_ obj: Notification) { sync(obj) }

        private func sync(_ obj: Notification) {
            guard let field = obj.object as? NSTokenField else { return }
            var seen: Set<String> = []
            let values = ((field.objectValue as? [Any]) ?? [])
                .compactMap { ($0 as? String)?.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty && seen.insert($0).inserted }
            if values != parent.tokens { parent.tokens = values }
        }

        func tokenField(_ tokenField: NSTokenField, completionsForSubstring substring: String,
                        indexOfToken tokenIndex: Int, indexOfSelectedItem selectedIndex: UnsafeMutablePointer<Int>?) -> [Any]? {
            let existing = Set((tokenField.objectValue as? [String]) ?? [])
            return parent.completions
                .filter { $0.localizedCaseInsensitiveContains(substring) && !existing.contains($0) }
                .sorted { a, b in
                    let pa = a.lowercased().hasPrefix(substring.lowercased())
                    let pb = b.lowercased().hasPrefix(substring.lowercased())
                    return pa != pb ? pa : a < b
                }
        }
    }
}
