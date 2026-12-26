import AppKit
import Foundation
import Observation
import VEditCore

enum Defaults {
    static let repoPath = "repoPath"
    static let deployCommand = "deployCommand"
    static let dryRunCommand = "dryRunCommand"
    static let pushOnPublish = "pushOnPublish"
    static let showPreview = "showPreview"
    static let previewMode = "previewMode"

    static func register() {
        UserDefaults.standard.register(defaults: [
            deployCommand: "make deploy",
            dryRunCommand: "make deploy-dry",
            pushOnPublish: true,
            showPreview: true,
            previewMode: "site",
        ])
    }
}

/// 開いている記事。
struct OpenPost: Equatable {
    var url: URL
    var kind: PostKind
    /// ディスクにある内容 (最後に読み込んだ・保存した内容)。
    var saved: PostDocument
}

@MainActor
@Observable
final class AppModel {
    private(set) var repo: BlogRepository?
    var kind: PostKind = .post { didSet { if oldValue != kind { reloadList() } } }
    private(set) var summaries: [PostSummary] = []
    var search = ""
    private(set) var open: OpenPost?
    /// 編集中の内容。変わると少し待ってから自動で保存する。
    var doc: PostDocument? { didSet { if doc != oldValue { scheduleAutosave() } } }
    var errorMessage: String?
    private(set) var terms: (categories: [String], tags: [String]) = ([], [])
    private(set) var lastSaved: Date?

    var showNewPost = false
    var showPublish = false

    private var autosaveTask: Task<Void, Never>?
    let site = SiteBuilder()

    init() {
        Defaults.register()
        if let path = UserDefaults.standard.string(forKey: Defaults.repoPath), BlogRepository.isBlogRoot(URL(fileURLWithPath: path)) {
            setRepo(URL(fileURLWithPath: path))
        } else {
            let guess = FileManager.default.homeDirectoryForCurrentUser.appending(path: "dev/eisukenakanishi.com")
            if BlogRepository.isBlogRoot(guess) { setRepo(guess) }
        }
    }

    var isDirty: Bool {
        guard let open, let doc else { return false }
        return open.saved != doc
    }

    var filteredSummaries: [PostSummary] {
        let q = search.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty else { return summaries }
        return summaries.filter { $0.title.localizedCaseInsensitiveContains(q) || $0.fileName.localizedCaseInsensitiveContains(q) }
    }

    // MARK: - リポジトリ

    func setRepo(_ url: URL) {
        guard BlogRepository.isBlogRoot(url) else {
            errorMessage = "\(url.path) にはブログ (site.toml と content/) がありません。"
            return
        }
        saveIfNeeded()
        repo = BlogRepository(root: url)
        UserDefaults.standard.set(url.path, forKey: Defaults.repoPath)
        open = nil
        doc = nil
        reloadList()
        reloadTerms()
        site.reset()
        site.build(root: url)
    }

    func chooseRepo() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.message = "ブログのフォルダ (site.toml のあるフォルダ) を選んでください"
        panel.prompt = "選ぶ"
        if let repo { panel.directoryURL = repo.root }
        if panel.runModal() == .OK, let url = panel.url { setRepo(url) }
    }

    func reloadList() {
        guard let repo else { summaries = []; return }
        summaries = repo.list(kind)
    }

    func reloadTerms() {
        guard let repo else { return }
        Task.detached { [repo] in
            let t = repo.knownTerms()
            await MainActor.run { self.terms = t }
        }
    }

    /// アプリに戻ってきたとき、ほかで書き換えられたファイルを読み直す。
    func refreshFromDisk() {
        reloadList()
        if let repo { site.build(root: repo.root) }
        guard let open, let repo, !isDirty else { return }
        guard FileManager.default.fileExists(atPath: open.url.path) else {
            self.open = nil
            doc = nil
            return
        }
        if let fresh = try? repo.load(open.url), fresh != open.saved {
            self.open?.saved = fresh
            doc = fresh
        }
    }

    // MARK: - 開く・保存

    func select(_ url: URL?) {
        guard url != open?.url else { return }
        saveIfNeeded()
        guard let url, let repo else { open = nil; doc = nil; return }
        do {
            let loaded = try repo.load(url)
            let kind = summaries.first { $0.url == url }?.kind ?? self.kind
            open = OpenPost(url: url, kind: kind, saved: loaded)
            doc = loaded
        } catch {
            errorMessage = "\(url.lastPathComponent) を開けません: \(error.localizedDescription)"
            open = nil
            doc = nil
        }
    }

    private func scheduleAutosave() {
        autosaveTask?.cancel()
        guard isDirty else { return }
        autosaveTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1.5))
            guard !Task.isCancelled else { return }
            self?.save()
        }
    }

    func saveIfNeeded() {
        if isDirty { save() }
    }

    func save() {
        autosaveTask?.cancel()
        guard let repo, let open, var doc, open.saved != doc else { return }
        // 公開済みの記事の中身を変えたら、更新日時を付ける
        if !doc.draft, !open.saved.draft,
           doc.body != open.saved.body || doc.title != open.saved.title {
            doc.updated = PostDate.string(from: Date())
        }
        do {
            try repo.save(doc, to: open.url)
            self.open?.saved = doc
            if self.doc != doc { self.doc = doc }
            lastSaved = Date()
            site.build(root: repo.root)
            if let i = summaries.firstIndex(where: { $0.url == open.url }) {
                summaries[i].title = doc.title
                summaries[i].draft = doc.draft
                summaries[i].date = PostDate.date(from: doc.date)
            }
        } catch {
            errorMessage = "保存できませんでした: \(error.localizedDescription)"
        }
    }

    func createPost(kind: PostKind, title: String, slug: String) -> Bool {
        guard let repo else { return false }
        do {
            saveIfNeeded()
            let url = try repo.create(kind: kind, title: title, slug: slug)
            if self.kind != kind { self.kind = kind } else { reloadList() }
            select(url)
            site.build(root: repo.root)
            return true
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }

    /// Finder などから渡された記事ファイルを開く。ブログのフォルダは上にたどって探す。
    func openFile(_ url: URL) {
        var dir = url.deletingLastPathComponent()
        while dir.path != "/" {
            if BlogRepository.isBlogRoot(dir) { break }
            dir = dir.deletingLastPathComponent()
        }
        guard BlogRepository.isBlogRoot(dir) else {
            errorMessage = "\(url.lastPathComponent) はブログのフォルダの中にありません。"
            return
        }
        if repo?.root != dir.standardizedFileURL { setRepo(dir) }
        let kind: PostKind = url.deletingLastPathComponent().lastPathComponent == "pages" ? .page : .post
        if self.kind != kind { self.kind = kind }
        select(URL(fileURLWithPath: url.standardizedFileURL.path))
    }

    func revealInFinder() {
        guard let open else { return }
        NSWorkspace.shared.activateFileViewerSelecting([open.url])
    }

    /// 本番サイトでの URL。
    var liveURL: URL? {
        guard let repo, let open, let doc, !doc.draft else { return nil }
        let base = repo.baseURL()
        let path = repo.sitePath(of: doc, kind: open.kind)
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? path
        return URL(string: base + encoded)
    }

    // MARK: - 画像

    /// 画像をブログの static/ に取り込んで、本文に書く Markdown を返す。
    func importImages(_ urls: [URL]) -> String? {
        guard let repo else { return nil }
        var parts: [String] = []
        for url in urls {
            do {
                let path = try repo.importImage(from: url)
                let alt = url.deletingPathExtension().lastPathComponent
                parts.append("![\(alt)](\(path))")
            } catch {
                errorMessage = "\(url.lastPathComponent) を取り込めません: \(error.localizedDescription)"
            }
        }
        return parts.isEmpty ? nil : parts.joined(separator: "\n\n")
    }

    func importImage(data: Data, ext: String) -> String? {
        guard let repo else { return nil }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyyMMdd-HHmmss"
        do {
            let path = try repo.importImage(data: data, fileName: "image-\(f.string(from: Date())).\(ext)")
            return "![](\(path))"
        } catch {
            errorMessage = "画像を保存できません: \(error.localizedDescription)"
            return nil
        }
    }
}
