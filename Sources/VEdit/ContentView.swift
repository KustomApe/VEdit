import SwiftUI
import VEditCore

struct ContentView: View {
    @Bindable var model: AppModel
    @AppStorage(Defaults.showPreview) private var showPreview = true
    @State private var showInspector = true
    @State private var scrollFraction = 0.0
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        Group {
            if model.repo == nil {
                WelcomeView(model: model)
            } else {
                NavigationSplitView {
                    Sidebar(model: model)
                        .navigationSplitViewColumnWidth(min: 200, ideal: 250, max: 400)
                } detail: {
                    detail
                }
            }
        }
        .sheet(isPresented: $model.showNewPost) {
            NewPostSheet(model: model)
        }
        .sheet(isPresented: $model.showPublish) {
            if let repo = model.repo {
                PublishView(
                    publisher: Publisher(repo: repo, title: model.doc?.title),
                    draftWarning: model.doc?.draft == true
                        ? "開いている記事は下書きです。下書きはサイトに出ません。公開するには「下書き」を外してください。" : nil)
            }
        }
        .alert("エラー", isPresented: Binding(get: { model.errorMessage != nil }, set: { if !$0 { model.errorMessage = nil } })) {
            Button("OK") { model.errorMessage = nil }
        } message: {
            Text(model.errorMessage ?? "")
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            model.refreshFromDisk()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.willResignActiveNotification)) { _ in
            model.saveIfNeeded()
        }
    }

    @ViewBuilder private var detail: some View {
        if let docBinding = Binding($model.doc), let repo = model.repo {
            HSplitView {
                MarkdownEditor(
                    text: docBinding.body,
                    onScroll: { scrollFraction = $0 },
                    importFiles: { model.importImages($0) },
                    importImageData: { model.importImage(data: $0, ext: $1) }
                )
                .frame(minWidth: 280)
                .id(model.open?.url)
                if showPreview {
                    PreviewPane(model: model, doc: docBinding.wrappedValue, repo: repo, scrollFraction: scrollFraction)
                        .frame(minWidth: 300)
                }
            }
            .navigationTitle(docBinding.wrappedValue.title.isEmpty ? "(タイトルなし)" : docBinding.wrappedValue.title)
            .navigationSubtitle(subtitle)
            .inspector(isPresented: $showInspector) {
                InspectorView(model: model, doc: docBinding)
                    .inspectorColumnWidth(min: 250, ideal: 290, max: 420)
            }
            .toolbar { toolbar }
        } else {
            ContentUnavailableView("記事を選んでください", systemImage: "doc.text",
                                   description: Text("左の一覧から選ぶか、⌘N で新しい記事を作ります。"))
                .toolbar { toolbar }
        }
    }

    private var subtitle: String {
        if model.isDirty { return "編集中" }
        if let d = model.lastSaved { return "保存しました \(d.formatted(date: .omitted, time: .shortened))" }
        return ""
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            Button { model.showNewPost = true } label: { Label("新しい記事", systemImage: "square.and.pencil") }
                .help("新しい記事 (⌘N)")
            Toggle(isOn: $showPreview) { Label("プレビュー", systemImage: "eye") }
                .help("プレビューを表示")
            Button {
                model.saveIfNeeded()
                model.showPublish = true
            } label: {
                Label("公開", systemImage: "paperplane")
            }
            .help("Git にコミットしてサイトへ転送 (⇧⌘P)")
            Toggle(isOn: $showInspector) { Label("情報", systemImage: "sidebar.right") }
                .help("記事の情報")
        }
    }
}

struct Sidebar: View {
    @Bindable var model: AppModel

    var body: some View {
        List(selection: Binding(get: { model.open?.url }, set: { model.select($0) })) {
            ForEach(model.filteredSummaries) { s in
                PostRow(summary: s, dirty: model.isDirty && model.open?.url == s.url)
                    .tag(s.url)
                    .contextMenu {
                        Button("Finder で表示") { NSWorkspace.shared.activateFileViewerSelecting([s.url]) }
                    }
            }
        }
        .searchable(text: $model.search, placement: .sidebar, prompt: "タイトルで検索")
        .safeAreaInset(edge: .top) {
            Picker("", selection: $model.kind) {
                ForEach(PostKind.allCases) { Text($0.label).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
        .safeAreaInset(edge: .bottom) {
            HStack {
                Text("\(model.filteredSummaries.count) 件").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button { model.reloadList() } label: { Image(systemName: "arrow.clockwise") }
                    .buttonStyle(.borderless)
                    .help("読み直す")
            }
            .padding(8)
        }
    }
}

struct PostRow: View {
    var summary: PostSummary
    var dirty: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 4) {
                if summary.error != nil {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                }
                Text(summary.title.isEmpty ? summary.fileName : summary.title)
                    .lineLimit(2)
                if dirty { Circle().fill(.secondary).frame(width: 6, height: 6) }
            }
            HStack(spacing: 6) {
                if let d = summary.date {
                    Text(d.formatted(date: .numeric, time: .omitted))
                }
                if summary.draft {
                    Text("下書き")
                        .padding(.horizontal, 5)
                        .background(.orange.opacity(0.2), in: Capsule())
                        .foregroundStyle(.orange)
                }
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            if let error = summary.error {
                Text(error).font(.caption2).foregroundStyle(.orange).lineLimit(2)
            }
        }
        .padding(.vertical, 2)
    }
}

struct WelcomeView: View {
    var model: AppModel

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: "doc.richtext").font(.system(size: 48)).foregroundStyle(.secondary)
            Text("ブログのフォルダを選んでください").font(.title2)
            Text("site.toml と content/ のあるフォルダ (例: ~/dev/eisukenakanishi.com)")
                .foregroundStyle(.secondary)
            Button("フォルダを選ぶ…") { model.chooseRepo() }
                .controlSize(.large)
                .keyboardShortcut(.defaultAction)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct NewPostSheet: View {
    @Environment(\.dismiss) private var dismiss
    var model: AppModel
    @State private var kind: PostKind = .post
    @State private var title = ""
    @State private var slug = ""
    @State private var slugEdited = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("新しい記事").font(.title2.bold())
            Form {
                Picker("種類", selection: $kind) {
                    ForEach(PostKind.allCases) { Text($0.label).tag($0) }
                }
                .pickerStyle(.segmented)
                TextField("タイトル", text: $title)
                    .onChange(of: title) { _, t in
                        if !slugEdited { slug = Slug.suggest(from: t) }
                    }
                TextField("スラッグ", text: Binding(get: { slug }, set: { slug = $0; slugEdited = true }))
                Text(kind == .post ? "URL は /年/月/日/\(slug.isEmpty ? "スラッグ" : slug)/ になります。下書きとして作ります。"
                                   : "URL は /\(slug.isEmpty ? "スラッグ" : slug)/ になります。下書きとして作ります。")
                    .font(.caption).foregroundStyle(.secondary)
            }
            HStack {
                Spacer()
                Button("キャンセル") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("作る") {
                    if model.createPost(kind: kind, title: title, slug: slug) { dismiss() }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(title.trimmingCharacters(in: .whitespaces).isEmpty || !Slug.isValid(slug))
            }
        }
        .padding(20)
        .frame(width: 460)
        .onAppear {
            kind = model.kind
            slug = Slug.suggest(from: "")
        }
    }
}

struct SettingsView: View {
    var model: AppModel
    @AppStorage(Defaults.deployCommand) private var deployCommand = "make deploy"
    @AppStorage(Defaults.dryRunCommand) private var dryRunCommand = "make deploy-dry"
    @AppStorage(Defaults.pushOnPublish) private var pushOnPublish = true

    var body: some View {
        Form {
            LabeledContent("ブログのフォルダ") {
                HStack {
                    Text(model.repo?.root.path ?? "未設定").lineLimit(1).truncationMode(.middle)
                    Button("変更…") { model.chooseRepo() }
                }
            }
            TextField("転送のコマンド", text: $deployCommand)
            TextField("転送内容の確認のコマンド", text: $dryRunCommand)
            Toggle("公開するときに GitHub へ push する", isOn: $pushOnPublish)
            Text("コマンドはブログのフォルダで、ログインシェル (zsh -l) から実行します。")
                .font(.caption).foregroundStyle(.secondary)
        }
        .formStyle(.grouped)
        .frame(width: 520)
    }
}

/// プレビュー。「サイト」は sitegen で生成した本物のページ (保存すると更新)、「すぐ反映」は打つたびに更新する簡易表示。
struct PreviewPane: View {
    var model: AppModel
    var doc: PostDocument
    var repo: BlogRepository
    var scrollFraction: Double
    @AppStorage(Defaults.previewMode) private var mode = "site"
    @State private var showLog = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Picker("", selection: $mode) {
                    Text("サイトの見た目").tag("site")
                    Text("すぐ反映").tag("quick")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                Spacer()
                if mode == "site" { siteStatus }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(.bar)
            Divider()
            if mode == "site", let open = model.open {
                ZStack {
                    SitePreviewView(outDir: model.site.outDir,
                                    path: repo.sitePath(of: open.saved, kind: open.kind),
                                    generation: model.site.generation)
                    if model.site.generation == 0, model.site.state == .building {
                        ProgressView("サイトを生成しています…\n(初回は sitegen のビルドで時間がかかります)")
                            .multilineTextAlignment(.center)
                    }
                }
            } else {
                PreviewView(doc: doc, staticDir: repo.staticDir, scrollFraction: scrollFraction)
            }
        }
        .popover(isPresented: $showLog) {
            if case .failed(let log) = model.site.state {
                ScrollView {
                    Text(log).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading).padding()
                }
                .frame(width: 560, height: 320)
            }
        }
    }

    @ViewBuilder private var siteStatus: some View {
        switch model.site.state {
        case .building:
            ProgressView().controlSize(.small)
        case .failed:
            Button { showLog = true } label: {
                Label("生成に失敗", systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            }
            .buttonStyle(.borderless)
        default:
            if model.isDirty {
                Text("保存すると反映").font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}
