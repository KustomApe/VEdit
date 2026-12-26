import Foundation

/// コマンドを実行して、出力を 1 行ずつ渡す。
/// Finder から起動したアプリは PATH が最小限なので、ログインシェル経由で動かし、
/// Homebrew と cargo の場所も PATH に足す。
public enum Shell {
    public struct Result: Sendable {
        public var status: Int32
        public var output: String
        public var succeeded: Bool { status == 0 }
    }

    public static var environment: [String: String] {
        var env = ProcessInfo.processInfo.environment
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let extra = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "\(home)/.cargo/bin"]
        let current = env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        env["PATH"] = (extra + [current]).joined(separator: ":")
        // 端末が無いので、パスワードなどを聞かれたら止まらずに失敗させる
        env["GIT_TERMINAL_PROMPT"] = "0"
        env["LANG"] = env["LANG"] ?? "ja_JP.UTF-8"
        return env
    }

    /// `command` を `directory` で実行する。`onOutput` には標準出力と標準エラーを混ぜて行ごとに渡す。
    @discardableResult
    public static func run(
        _ command: String,
        in directory: URL,
        onOutput: @escaping @Sendable (String) -> Void = { _ in }
    ) async throws -> Result {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/zsh")
        process.arguments = ["-l", "-c", command]
        process.currentDirectoryURL = directory
        process.environment = environment
        process.standardInput = FileHandle.nullDevice
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe

        let collector = OutputCollector(onLine: onOutput)
        pipe.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
            } else {
                collector.append(data)
            }
        }

        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Result, Error>) in
                process.terminationHandler = { p in
                    pipe.fileHandleForReading.readabilityHandler = nil
                    let rest = (try? pipe.fileHandleForReading.readToEnd()) ?? nil
                    if let rest { collector.append(rest) }
                    collector.finish()
                    cont.resume(returning: Result(status: p.terminationStatus, output: collector.text))
                }
                do {
                    try process.run()
                } catch {
                    process.terminationHandler = nil
                    cont.resume(throwing: error)
                }
            }
        } onCancel: {
            if process.isRunning { process.terminate() }
        }
    }
}

/// パイプから来たバイト列を行に分けて渡す。
final class OutputCollector: @unchecked Sendable {
    private let lock = NSLock()
    private var buffer = Data()
    private var all = Data()
    private let onLine: @Sendable (String) -> Void

    init(onLine: @escaping @Sendable (String) -> Void) {
        self.onLine = onLine
    }

    func append(_ data: Data) {
        lock.lock()
        buffer.append(data)
        all.append(data)
        var lines: [String] = []
        while let nl = buffer.firstIndex(of: 0x0A) {
            let lineData = buffer[buffer.startIndex..<nl]
            lines.append(String(decoding: lineData, as: UTF8.self))
            buffer.removeSubrange(buffer.startIndex...nl)
        }
        lock.unlock()
        lines.forEach(onLine)
    }

    func finish() {
        lock.lock()
        let rest = buffer
        buffer.removeAll()
        lock.unlock()
        if !rest.isEmpty { onLine(String(decoding: rest, as: UTF8.self)) }
    }

    var text: String {
        lock.lock(); defer { lock.unlock() }
        return String(decoding: all, as: UTF8.self)
    }
}

/// Git の状態。
public enum GitStatus {
    public struct Change: Identifiable, Hashable, Sendable {
        public var id: String { path }
        /// リポジトリのルートからのパス。
        public var path: String
        /// `git status --porcelain` の 2 文字 (例: " M", "??")。
        public var code: String

        public var label: String {
            switch code.trimmingCharacters(in: .whitespaces) {
            case "??", "A": "新規"
            case "M", "MM", "AM": "変更"
            case "D": "削除"
            case "R": "名前変更"
            default: code
            }
        }
    }

    /// `git status --porcelain=v1 -z` の出力を読む。
    public static func parse(porcelainZ output: String) -> [Change] {
        var result: [Change] = []
        var fields = output.split(separator: "\0", omittingEmptySubsequences: true).map(String.init)[...]
        while let f = fields.popFirst() {
            guard f.count > 3 else { continue }
            let code = String(f.prefix(2))
            let path = String(f.dropFirst(3))
            if code.hasPrefix("R") || code.hasPrefix("C") { _ = fields.popFirst() } // 元の名前
            result.append(Change(path: path, code: code))
        }
        return result
    }
}

/// 公開の手順で実行するコマンド。
public enum PublishPlan {
    public struct Step: Equatable, Sendable {
        public var title: String
        public var command: String
    }

    public static func steps(paths: [String], message: String, commit: Bool, push: Bool,
                             deployCommand: String?) -> [Step] {
        var steps: [Step] = []
        if commit, !paths.isEmpty {
            let quoted = paths.map(shellQuote).joined(separator: " ")
            let msg = message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "記事を更新" : message
            steps.append(Step(title: "コミットしています",
                              command: "git add -A -- \(quoted) && git commit -m \(shellQuote(msg)) -- \(quoted)"))
        }
        if push {
            steps.append(Step(title: "push しています", command: "git push origin HEAD"))
        }
        if let deployCommand, !deployCommand.trimmingCharacters(in: .whitespaces).isEmpty {
            steps.append(Step(title: "サーバーへ転送しています", command: deployCommand))
        }
        return steps
    }

    /// コミットの対象を調べるコマンド。
    public static let statusCommand = "git status --porcelain=v1 -z -uall -- content static"
}
