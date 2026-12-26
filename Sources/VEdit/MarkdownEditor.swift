import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// Markdown を書く欄。画像ファイルのドロップと、画像の貼り付けに対応する。
struct MarkdownEditor: NSViewRepresentable {
    @Binding var text: String
    /// スクロール位置 (0...1)。プレビューを合わせるのに使う。
    var onScroll: (Double) -> Void = { _ in }
    var importFiles: ([URL]) -> String?
    var importImageData: (Data, String) -> String?

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = true
        let size = scroll.contentSize
        let editor = EditorTextView(frame: NSRect(origin: .zero, size: size))
        editor.minSize = NSSize(width: 0, height: size.height)
        editor.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
        editor.isVerticallyResizable = true
        editor.isHorizontallyResizable = false
        editor.autoresizingMask = [.width]
        editor.textContainer?.widthTracksTextView = true
        editor.textContainer?.containerSize = NSSize(width: size.width, height: .greatestFiniteMagnitude)
        scroll.documentView = editor

        editor.delegate = context.coordinator
        editor.coordinator = context.coordinator
        editor.isRichText = false
        editor.importsGraphics = false
        editor.allowsUndo = true
        editor.usesFindBar = true
        editor.isIncrementalSearchingEnabled = true
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isAutomaticDashSubstitutionEnabled = false
        editor.isAutomaticTextReplacementEnabled = false
        editor.isAutomaticSpellingCorrectionEnabled = false
        editor.isContinuousSpellCheckingEnabled = false
        editor.font = .monospacedSystemFont(ofSize: 14, weight: .regular)
        editor.textContainerInset = NSSize(width: 16, height: 16)
        let style = NSMutableParagraphStyle()
        style.lineHeightMultiple = 1.35
        editor.defaultParagraphStyle = style
        editor.typingAttributes[.paragraphStyle] = style
        editor.string = text
        editor.registerForDraggedTypes([.fileURL])

        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            context.coordinator, selector: #selector(Coordinator.didScroll(_:)),
            name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        context.coordinator.textView = editor
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let tv = context.coordinator.textView, tv.string != text else { return }
        // 別の記事を開いたとき・外から書き換わったときだけ入れ替える
        let selection = tv.selectedRanges
        tv.string = text
        let length = (text as NSString).length
        tv.selectedRanges = selection.filter { $0.rangeValue.location <= length }
        if tv.selectedRanges.isEmpty { tv.setSelectedRange(NSRange(location: 0, length: 0)) }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: MarkdownEditor
        weak var textView: EditorTextView?

        init(_ parent: MarkdownEditor) { self.parent = parent }

        func textDidChange(_ notification: Notification) {
            guard let tv = textView else { return }
            parent.text = tv.string
        }

        @objc func didScroll(_ note: Notification) {
            guard let tv = textView, let scroll = tv.enclosingScrollView else { return }
            let visible = scroll.contentView.bounds
            let max = tv.frame.height - visible.height
            parent.onScroll(max > 0 ? Double(visible.minY / max) : 0)
        }

        func insert(_ markdown: String, in tv: NSTextView, at range: NSRange? = nil) {
            let r = range ?? tv.selectedRange()
            if tv.shouldChangeText(in: r, replacementString: markdown) {
                tv.replaceCharacters(in: r, with: markdown)
                tv.didChangeText()
            }
        }
    }
}

final class EditorTextView: NSTextView {
    weak var coordinator: MarkdownEditor.Coordinator?

    static let imageTypes: [UTType] = [.png, .jpeg, .gif, .webP, .heic, .tiff, .svg]

    private func imageURLs(from pb: NSPasteboard) -> [URL] {
        let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
        return urls.filter { url in
            guard let type = UTType(filenameExtension: url.pathExtension) else { return false }
            return type.conforms(to: .image)
        }
    }

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        if !imageURLs(from: sender.draggingPasteboard).isEmpty { return .copy }
        return super.draggingEntered(sender)
    }

    override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        if !imageURLs(from: sender.draggingPasteboard).isEmpty {
            // カーソルの位置に挿入位置を出す
            let point = convert(sender.draggingLocation, from: nil)
            let index = characterIndexForInsertion(at: point)
            setSelectedRange(NSRange(location: index, length: 0))
            return .copy
        }
        return super.draggingUpdated(sender)
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        let urls = imageURLs(from: sender.draggingPasteboard)
        guard !urls.isEmpty, let coordinator else { return super.performDragOperation(sender) }
        guard let md = coordinator.parent.importFiles(urls) else { return false }
        let point = convert(sender.draggingLocation, from: nil)
        let index = characterIndexForInsertion(at: point)
        coordinator.insert(md, in: self, at: NSRange(location: index, length: 0))
        return true
    }

    override func paste(_ sender: Any?) {
        let pb = NSPasteboard.general
        guard let coordinator else { return super.paste(sender) }
        let files = imageURLs(from: pb)
        if !files.isEmpty {
            if let md = coordinator.parent.importFiles(files) { coordinator.insert(md, in: self) }
            return
        }
        // スクリーンショットなど、ファイルではない画像
        if pb.string(forType: .string) == nil,
           let image = NSImage(pasteboard: pb),
           let tiff = image.tiffRepresentation,
           let rep = NSBitmapImageRep(data: tiff),
           let png = rep.representation(using: .png, properties: [:]) {
            if let md = coordinator.parent.importImageData(png, "png") { coordinator.insert(md, in: self) }
            return
        }
        pasteAsPlainText(sender)
    }

    /// 選んだ文字を記号で囲む (太字・斜体・コード)。
    func wrapSelection(_ prefix: String, _ suffix: String) {
        let r = selectedRange()
        let s = (string as NSString).substring(with: r)
        let replacement = prefix + s + suffix
        if shouldChangeText(in: r, replacementString: replacement) {
            replaceCharacters(in: r, with: replacement)
            didChangeText()
            setSelectedRange(NSRange(location: r.location + (prefix as NSString).length, length: (s as NSString).length))
        }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard window?.firstResponder === self,
              event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command else {
            return super.performKeyEquivalent(with: event)
        }
        switch event.charactersIgnoringModifiers {
        case "b": wrapSelection("**", "**"); return true
        case "i": wrapSelection("*", "*"); return true
        case "k":
            let r = selectedRange()
            let s = (string as NSString).substring(with: r)
            let replacement = "[\(s)](https://)"
            if shouldChangeText(in: r, replacementString: replacement) {
                replaceCharacters(in: r, with: replacement)
                didChangeText()
                let urlStart = r.location + (s as NSString).length + 3
                setSelectedRange(NSRange(location: urlStart, length: 8))
            }
            return true
        default:
            return super.performKeyEquivalent(with: event)
        }
    }
}
