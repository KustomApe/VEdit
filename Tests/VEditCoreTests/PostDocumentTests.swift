import Foundation
import Testing
@testable import VEditCore

struct PostDocumentTests {
    let sample = """
    +++
    title = "知人向けGMO \\"まとめ\\""
    date = "2026-11-06T18:44:35+09:00"
    updated = "2026-11-06T18:48:14+09:00"
    slug = "知人向けgmo分析観点まとめ"
    draft = false

    [taxonomies]
    categories = ["サイバーエンジニアリング", "セキュリティ"]
    tags = ["セキュリティ"]

    [extra]
    wp_id = 847
    wp_permalink = "https://eisukenakanishi.com/2026/11/06/%e7%9f%a5/"
    wp_status = "publish"
    +++

    ## 見出し

    本文
    """

    @Test func parsesKnownKeys() throws {
        let doc = try PostDocument.parse(sample)
        #expect(doc.title == "知人向けGMO \"まとめ\"")
        #expect(doc.slug == "知人向けgmo分析観点まとめ")
        #expect(doc.draft == false)
        #expect(doc.categories == ["サイバーエンジニアリング", "セキュリティ"])
        #expect(doc.tags == ["セキュリティ"])
        #expect(doc.body == "\n## 見出し\n\n本文")
        #expect(doc.wpPermalink == "https://eisukenakanishi.com/2026/11/06/%e7%9f%a5/")
    }

    @Test func roundTripKeepsFileUnchanged() throws {
        let doc = try PostDocument.parse(sample)
        #expect(doc.serialized() == sample)
    }

    @Test func editKeepsExtra() throws {
        var doc = try PostDocument.parse(sample)
        doc.title = "新しい\nタイトル"
        doc.tags = ["Rust", "a\"b"]
        let again = try PostDocument.parse(doc.serialized())
        #expect(again.title == "新しい\nタイトル")
        #expect(again.tags == ["Rust", "a\"b"])
        #expect(again.serialized().contains("wp_id = 847"))
    }

    @Test func multilineArrayAndLiteralStrings() throws {
        let text = "+++\ntitle = 'a\\b'\ndate = \"2020-01-01T00:00:00+09:00\"\nslug = \"s\"\n\n[taxonomies]\ntags = [\n  \"x\",\n  'y', # c\n]\n+++\nbody"
        let doc = try PostDocument.parse(text)
        #expect(doc.title == "a\\b")
        #expect(doc.tags == ["x", "y"])
        #expect(doc.draft == false)
    }

    @Test func missingKeysFail() {
        #expect(throws: (any Error).self) { try PostDocument.parse("+++\ntitle = \"a\"\n+++\n") }
        #expect(throws: (any Error).self) { try PostDocument.parse("no front matter") }
    }

    @Test func realPostsRoundTrip() throws {
        let dir = URL(fileURLWithPath: NSHomeDirectory()).appending(path: "dev/eisukenakanishi.com/content")
        guard FileManager.default.fileExists(atPath: dir.path) else { return }
        var count = 0
        for sub in ["posts", "pages"] {
            for url in try FileManager.default.contentsOfDirectory(at: dir.appending(path: sub), includingPropertiesForKeys: nil)
            where url.pathExtension == "md" {
                let text = try String(contentsOf: url, encoding: .utf8)
                let doc = try PostDocument.parse(text)
                let again = try PostDocument.parse(doc.serialized())
                #expect(again == doc, "\(url.lastPathComponent)")
                #expect(doc.serialized() == text, "書き戻すと変わる: \(url.lastPathComponent)")
                count += 1
            }
        }
        #expect(count > 0)
    }
}

struct RepositoryTests {
    func tempRepo() throws -> BlogRepository {
        let root = FileManager.default.temporaryDirectory.appending(path: "vedit-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root.appending(path: "content/posts"), withIntermediateDirectories: true)
        try "base_url = \"https://example.com\"\n".write(to: root.appending(path: "site.toml"), atomically: true, encoding: .utf8)
        return BlogRepository(root: root)
    }

    @Test func createListAndPath() throws {
        let repo = try tempRepo()
        #expect(BlogRepository.isBlogRoot(repo.root))
        let now = PostDate.date(from: "2026-12-26T23:30:00+09:00")!
        let url = try repo.create(kind: .post, title: "テスト", slug: "hello-world", now: now)
        #expect(throws: RepositoryError.self) { try repo.create(kind: .post, title: "x", slug: "hello-world") }
        #expect(throws: RepositoryError.self) { try repo.create(kind: .post, title: "x", slug: "a/b") }
        let list = repo.list(.post)
        #expect(list.count == 1)
        #expect(list[0].draft)
        var doc = try repo.load(url)
        doc.date = "2026-12-26T23:30:00+09:00"
        #expect(repo.sitePath(of: doc, kind: .post) == "/2026/12/26/hello-world/")
        #expect(repo.baseURL() == "https://example.com")
    }

    @Test func importImage() throws {
        let repo = try tempRepo()
        let p1 = try repo.importImage(data: Data([1, 2]), fileName: "スクリーンショット 2026.PNG")
        let p2 = try repo.importImage(data: Data([1, 2]), fileName: "スクリーンショット 2026.PNG")
        let p3 = try repo.importImage(data: Data([3]), fileName: "スクリーンショット 2026.PNG")
        #expect(p1.hasSuffix("/2026.png"))
        #expect(p1 == p2)
        #expect(p3.hasSuffix("/2026-2.png"))
        #expect(p1.hasPrefix("/images/"))
    }

    @Test func slugs() {
        #expect(Slug.suggest(from: "Hello, Rust World!") == "hello-rust-world")
        #expect(Slug.suggest(from: "日本語だけ").hasPrefix("post-"))
        #expect(Slug.isValid("日本語スラッグ"))
        #expect(!Slug.isValid("a b"))
    }

    @Test func gitStatus() {
        let out = " M content/posts/a.md\0?? static/images/2026/12/x.png\0R  new.md\0old.md\0"
        let changes = GitStatus.parse(porcelainZ: out)
        #expect(changes.map(\.path) == ["content/posts/a.md", "static/images/2026/12/x.png", "new.md"])
    }

    @Test func shellQuoting() {
        #expect(shellQuote("it's") == "'it'\\''s'")
    }

    @Test func preview() {
        let html = PreviewHTML.renderBody("# T\n\n![a](//x.com/a.png)\n\n| a |\n|---|\n| b |\n\n<div>raw</div>")
        #expect(html.contains("<h1>T</h1>"))
        #expect(html.contains("src=\"https://x.com/a.png\""))
        #expect(html.contains("<table>"))
        #expect(html.contains("<div>raw</div>"))
    }

    @Test func shellRuns() async throws {
        let r = try await Shell.run("echo hi; echo err 1>&2; exit 3", in: URL(fileURLWithPath: "/tmp"))
        #expect(r.status == 3)
        #expect(r.output.contains("hi"))
        #expect(r.output.contains("err"))
    }
}

struct PublishTests {
    /// 一時的なリポジトリ (と push 先の bare リポジトリ) で、公開の手順を実際に動かす。
    @Test func commitAndPushOnlySelectedFiles() async throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "vedit-pub-\(UUID().uuidString)")
        let remote = tmp.appending(path: "remote.git")
        let work = tmp.appending(path: "work")
        try FileManager.default.createDirectory(at: work.appending(path: "content/posts"), withIntermediateDirectories: true)
        let setup = """
        git init -q --bare \(shellQuote(remote.path)) && git init -q -b main && git config user.email t@example.com && git config user.name t \
        && git remote add origin \(shellQuote(remote.path)) && echo a > content/posts/a.md && echo x > other.txt \
        && git add -A && git commit -qm init && git push -q origin main
        """
        #expect(try await Shell.run(setup, in: work).succeeded)

        // 日本語のファイル名、画像の追加、関係ない変更
        try "+++\n+++\n".write(to: work.appending(path: "content/posts/日本語の記事.md"), atomically: true, encoding: .utf8)
        try FileManager.default.createDirectory(at: work.appending(path: "static/images/2026/12"), withIntermediateDirectories: true)
        try Data([1]).write(to: work.appending(path: "static/images/2026/12/x.png"))
        try "b\n".write(to: work.appending(path: "content/posts/a.md"), atomically: true, encoding: .utf8)
        try "y\n".write(to: work.appending(path: "other.txt"), atomically: true, encoding: .utf8)

        let status = try await Shell.run(PublishPlan.statusCommand, in: work)
        let changes = GitStatus.parse(porcelainZ: status.output)
        #expect(Set(changes.map(\.path)) == ["content/posts/日本語の記事.md", "static/images/2026/12/x.png", "content/posts/a.md"])

        // a.md は選ばない
        let paths = ["content/posts/日本語の記事.md", "static/images/2026/12/x.png"]
        let steps = PublishPlan.steps(paths: paths, message: "記事「it's」を更新", commit: true, push: true,
                                      deployCommand: "echo deployed > deployed.txt")
        for s in steps {
            let r = try await Shell.run(s.command, in: work)
            #expect(r.succeeded, "\(s.command)\n\(r.output)")
        }
        let log = try await Shell.run("git --git-dir=\(shellQuote(remote.path)) log -1 --name-only --format=%s main", in: work)
        #expect(log.output.contains("記事「it's」を更新"))
        #expect(log.output.contains("x.png"))
        #expect(!log.output.contains("a.md"))
        let after = try await Shell.run("git status --porcelain -- content/posts/a.md other.txt", in: work)
        #expect(after.output.contains("a.md"))
        #expect(after.output.contains("other.txt"))
        #expect(FileManager.default.fileExists(atPath: work.appending(path: "deployed.txt").path))
    }
}
