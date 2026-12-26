// アプリのアイコン (packaging/AppIcon.icns) を作る。 swift scripts/make-icon.swift
import AppKit

func draw(size: CGFloat) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size), pixelsHigh: Int(size),
                               bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = size / 1024
    let rect = NSRect(x: 100 * s, y: 100 * s, width: 824 * s, height: 824 * s)
    let path = NSBezierPath(roundedRect: rect, xRadius: 185 * s, yRadius: 185 * s)
    NSGradient(colors: [NSColor(calibratedRed: 0.13, green: 0.15, blue: 0.22, alpha: 1),
                        NSColor(calibratedRed: 0.24, green: 0.27, blue: 0.38, alpha: 1)])!
        .draw(in: path, angle: 90)
    // 紙
    let paper = NSBezierPath(roundedRect: NSRect(x: 270 * s, y: 210 * s, width: 484 * s, height: 600 * s), xRadius: 36 * s, yRadius: 36 * s)
    NSColor(calibratedWhite: 0.97, alpha: 1).setFill()
    paper.fill()
    // 行
    NSColor(calibratedRed: 0.24, green: 0.27, blue: 0.38, alpha: 0.35).setFill()
    for (i, w) in [300, 380, 340, 260].enumerated() {
        NSBezierPath(roundedRect: NSRect(x: 330 * s, y: (560 - CGFloat(i) * 80) * s, width: CGFloat(w) * s, height: 28 * s),
                     xRadius: 14 * s, yRadius: 14 * s).fill()
    }
    // 見出しの V
    let attrs: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 150 * s, weight: .heavy),
        .foregroundColor: NSColor(calibratedRed: 0.95, green: 0.45, blue: 0.25, alpha: 1),
    ]
    NSAttributedString(string: "V", attributes: attrs).draw(at: NSPoint(x: 325 * s, y: 615 * s))
    // 紙飛行機 (送信)
    let plane = NSBezierPath()
    plane.move(to: NSPoint(x: 890 * s, y: 440 * s))
    plane.line(to: NSPoint(x: 580 * s, y: 330 * s))
    plane.line(to: NSPoint(x: 690 * s, y: 300 * s))
    plane.line(to: NSPoint(x: 700 * s, y: 190 * s))
    plane.close()
    NSColor(calibratedRed: 0.95, green: 0.45, blue: 0.25, alpha: 1).setFill()
    plane.fill()
    NSGraphicsContext.restoreGraphicsState()
    return rep
}

let out = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "packaging/AppIcon.iconset")
try? FileManager.default.removeItem(at: out)
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
for base in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let px = CGFloat(base * scale)
        let name = scale == 1 ? "icon_\(base)x\(base).png" : "icon_\(base)x\(base)@2x.png"
        try draw(size: px).representation(using: .png, properties: [:])!.write(to: out.appending(path: name))
    }
}
