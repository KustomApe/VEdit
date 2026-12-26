import Foundation
import Observation
import VEditCore

/// プレビュー用に、ブログの sitegen で下書きも含めたサイトを生成する。
/// テンプレートや CSS が変わっても、本番と同じ見た目で確認できる。
@MainActor
@Observable
final class SiteBuilder {
    enum State: Equatable {
        case idle
        case building
        case ready
        case failed(String)
    }

    private(set) var state: State = .idle
    /// 生成し終えるたびに増える。プレビューの再読み込みに使う。
    private(set) var generation = 0
    let outDir: URL

    private var running = false
    private var again = false
    private var root: URL?

    init() {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        outDir = caches.appending(path: "com.kustomape.vedit/site-preview")
    }

    var command: String {
        "cargo run -q --release -p sitegen -- build --drafts --out \(shellQuote(outDir.path))"
    }

    func build(root: URL) {
        self.root = root
        if running { again = true; return }
        running = true
        if generation == 0 { state = .building }
        Task {
            while true {
                again = false
                guard let root = self.root else { break }
                if generation == 0 { state = .building }
                do {
                    try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
                    let r = try await Shell.run(command, in: root)
                    if r.succeeded {
                        generation += 1
                        state = .ready
                    } else {
                        state = .failed(r.output.trimmingCharacters(in: .whitespacesAndNewlines))
                    }
                } catch {
                    state = .failed(error.localizedDescription)
                }
                if !again { break }
            }
            running = false
        }
    }

    func reset() {
        generation = 0
        state = .idle
    }
}
