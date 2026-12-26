import AppKit
import SwiftUI

@main
struct VEditApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()

    var body: some Scene {
        Window("VEdit", id: "main") {
            ContentView(model: model)
                .frame(minWidth: 1180, minHeight: 640)
                .onAppear {
                    delegate.model = model
                    if let url = delegate.pendingOpen {
                        delegate.pendingOpen = nil
                        model.openFile(url)
                    }
                }
        }
        .defaultSize(width: 1480, height: 920)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("新しい記事…") { model.showNewPost = true }
                    .keyboardShortcut("n")
                    .disabled(model.repo == nil)
                Button("ブログのフォルダを開く…") { model.chooseRepo() }
                    .keyboardShortcut("o")
            }
            CommandGroup(replacing: .saveItem) {
                Button("保存") { model.save() }
                    .keyboardShortcut("s")
                    .disabled(model.doc == nil)
                Divider()
                Button("公開…") {
                    model.saveIfNeeded()
                    model.showPublish = true
                }
                .keyboardShortcut("p", modifiers: [.command, .shift])
                .disabled(model.repo == nil)
            }
        }

        Settings {
            SettingsView(model: model)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    var model: AppModel?

    func applicationDidFinishLaunching(_ notification: Notification) {
        // swift run で起動したときも、普通のアプリとして前面に出す
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
    }

    @MainActor
    func application(_ application: NSApplication, open urls: [URL]) {
        guard let url = urls.first(where: { $0.pathExtension == "md" }) else { return }
        if let model { model.openFile(url) } else { pendingOpen = url }
    }

    var pendingOpen: URL?

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    @MainActor
    func applicationWillTerminate(_ notification: Notification) {
        model?.saveIfNeeded()
    }
}
