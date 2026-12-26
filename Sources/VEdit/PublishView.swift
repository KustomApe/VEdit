import SwiftUI
import VEditCore

/// 公開の手順: 変更したファイルを Git にコミット → push → サーバーへ転送 (make deploy)。
@MainActor
@Observable
final class Publisher {
    enum Phase: Equatable { case idle, running(String), succeeded, failed(String) }

    let repo: BlogRepository
    var changes: [GitStatus.Change] = []
    var selected: Set<String> = []
    var message = ""
    var commit = true
    var push = UserDefaults.standard.bool(forKey: Defaults.pushOnPublish)
    var deploy = true
    var branch = ""
    var log: [String] = []
    var phase: Phase = .idle
    private var task: Task<Void, Never>?

    init(repo: BlogRepository, title: String?) {
        self.repo = repo
        if let title, !title.isEmpty { message = "記事「\(title)」を更新" } else { message = "記事を更新" }
    }

    var isRunning: Bool { if case .running = phase { true } else { false } }

    func refresh() async {
        let status = try? await Shell.run(PublishPlan.statusCommand, in: repo.root)
        changes = GitStatus.parse(porcelainZ: status?.output ?? "")
        selected = Set(changes.map(\.path))
        let b = try? await Shell.run("git rev-parse --abbrev-ref HEAD", in: repo.root)
        branch = b?.output.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }

    func dryRun() {
        let command = UserDefaults.standard.string(forKey: Defaults.dryRunCommand) ?? "make deploy-dry"
        start { [self] in
            try await step("転送内容を確認しています", command)
        }
    }

    func run() {
        let paths = changes.map(\.path).filter(selected.contains)
        let message = message
        let (commit, push, deploy) = (commit, push, deploy)
        let deployCommand = UserDefaults.standard.string(forKey: Defaults.deployCommand) ?? "make deploy"
        let steps = PublishPlan.steps(paths: paths, message: message, commit: commit, push: push,
                                      deployCommand: deploy ? deployCommand : nil)
        start { [self] in
            for s in steps { try await step(s.title, s.command) }
        }
    }

    func cancel() { task?.cancel() }

    private func start(_ body: @escaping @MainActor () async throws -> Void) {
        log = []
        task = Task {
            do {
                try await body()
                phase = .succeeded
                append("✓ 完了しました")
            } catch is CancellationError {
                phase = .failed("中止しました")
            } catch {
                phase = .failed(error.localizedDescription)
                append("✗ \(error.localizedDescription)")
            }
            await refresh()
        }
    }

    private func step(_ title: String, _ command: String) async throws {
        phase = .running(title)
        append("$ \(command)")
        let result = try await Shell.run(command, in: repo.root) { line in
            Task { @MainActor in self.append(line) }
        }
        try Task.checkCancellation()
        if !result.succeeded {
            throw StepError(message: "「\(title)」で失敗しました (終了コード \(result.status))")
        }
    }

    private func append(_ line: String) {
        log.append(line)
        if log.count > 5000 { log.removeFirst(log.count - 5000) }
    }

    struct StepError: LocalizedError {
        var message: String
        var errorDescription: String? { message }
    }
}

struct PublishView: View {
    @Environment(\.dismiss) private var dismiss
    @State var publisher: Publisher
    var draftWarning: String?
    @State private var confirming = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("サイトに公開").font(.title2.bold())

            if let draftWarning {
                Label(draftWarning, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
            }

            GroupBox("変更したファイル (content/ と static/)") {
                if publisher.changes.isEmpty {
                    Text("コミットしていない変更はありません。")
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(4)
                } else {
                    List(publisher.changes) { change in
                        Toggle(isOn: Binding(
                            get: { publisher.selected.contains(change.path) },
                            set: { if $0 { publisher.selected.insert(change.path) } else { publisher.selected.remove(change.path) } }
                        )) {
                            HStack {
                                Text(change.label).font(.caption).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
                                Text(change.path).lineLimit(1).truncationMode(.middle)
                            }
                        }
                    }
                    .frame(minHeight: 90, maxHeight: 160)
                }
            }

            Form {
                Toggle("選んだファイルを Git にコミットする", isOn: $publisher.commit)
                TextField("コミットメッセージ", text: $publisher.message)
                    .disabled(!publisher.commit)
                Toggle("GitHub に push する (ブランチ: \(publisher.branch))", isOn: $publisher.push)
                Toggle("サーバーへ転送する (make deploy)", isOn: $publisher.deploy)
            }
            .formStyle(.columns)

            logView

            HStack {
                status
                Spacer()
                Button("転送内容を確認") { publisher.dryRun() }
                    .disabled(publisher.isRunning)
                    .help("make deploy-dry を実行して、何が転送・削除されるかを見ます")
                if publisher.isRunning {
                    Button("中止") { publisher.cancel() }
                } else {
                    Button("閉じる") { dismiss() }
                        .keyboardShortcut(.cancelAction)
                }
                Button("公開する") { confirming = true }
                    .keyboardShortcut(.defaultAction)
                    .disabled(publisher.isRunning || !(publisher.commit || publisher.push || publisher.deploy))
            }
        }
        .padding(20)
        .frame(width: 640, height: 600)
        .task { await publisher.refresh() }
        .confirmationDialog("本番のサイトに公開しますか?", isPresented: $confirming) {
            Button("公開する") { publisher.run() }
            Button("やめる", role: .cancel) {}
        } message: {
            Text(summary)
        }
    }

    private var summary: String {
        var parts: [String] = []
        let n = publisher.changes.filter { publisher.selected.contains($0.path) }.count
        if publisher.commit, n > 0 { parts.append("\(n) 個のファイルをコミット") }
        if publisher.push { parts.append("\(publisher.branch) を push") }
        if publisher.deploy { parts.append("eisukenakanishi.com へ転送") }
        return parts.joined(separator: " → ")
    }

    @ViewBuilder private var status: some View {
        switch publisher.phase {
        case .idle: EmptyView()
        case .running(let s): HStack { ProgressView().controlSize(.small); Text(s) }
        case .succeeded: Label("完了しました", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
        case .failed(let s): Label(s, systemImage: "xmark.octagon.fill").foregroundStyle(.red).lineLimit(2)
        }
    }

    private var logView: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 1) {
                    ForEach(Array(publisher.log.enumerated()), id: \.offset) { i, line in
                        Text(line).font(.system(.caption, design: .monospaced)).textSelection(.enabled).id(i)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(8)
            }
            .background(Color(nsColor: .textBackgroundColor))
            .clipShape(RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(.separator))
            .onChange(of: publisher.log.count) { _, n in
                if n > 0 { proxy.scrollTo(n - 1, anchor: .bottom) }
            }
        }
    }
}
