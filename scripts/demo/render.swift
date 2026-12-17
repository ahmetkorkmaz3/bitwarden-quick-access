// Renders 1920x1080 scene frames for the QuickVault usage video.
// Usage: swift scripts/demo/render.swift <screenshots dir> <out dir>. scripts/demo/make-demo.sh runs it.
import AppKit

let args = CommandLine.arguments
let shots = URL(fileURLWithPath: args[1])
let out = URL(fileURLWithPath: args[2])
try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

let W: CGFloat = 1920, H: CGFloat = 1080
let brand = NSColor(srgbRed: 0.07, green: 0.36, blue: 0.85, alpha: 1)
let ink = NSColor(srgbRed: 0.09, green: 0.11, blue: 0.15, alpha: 1)
let muted = NSColor(srgbRed: 0.38, green: 0.42, blue: 0.50, alpha: 1)

struct Scene { let image: String?; let title: String; let caption: String }

let scenes: [Scene] = [
    Scene(image: nil, title: "QuickVault", caption: "Quick Access for Bitwarden on macOS"),
    Scene(image: "01-panel-empty-light.png", title: "Press ⇧⌘Space", caption: "The panel opens over any app. It does not take the focus."),
    Scene(image: "02-panel-suggestions-light.png", title: "Suggestions first", caption: "Logins for the front app and the browser site show at the top."),
    Scene(image: "03-panel-results-light.png", title: "Type to search", caption: "Press ↩ to fill the login into the front app. Press ⌘↩ to fill and submit."),
    Scene(image: "04-panel-detail-light.png", title: "Copy a field", caption: "⌘C copies the username. ⇧⌘C copies the password. ⌥⌘C copies the code."),
    Scene(image: "05-panel-actions-light.png", title: "All actions with ⌘K", caption: "Fill, copy, large type, open the website."),
    Scene(image: "15-large-type.png", title: "Large type with ⌘L", caption: "Read a password from across the room."),
    Scene(image: "06-panel-shortcuts-light.png", title: "Every key with ⌘/", caption: "You do every action with the keyboard."),
    Scene(image: "13-unlock-window-light.png", title: "Unlock with Touch ID", caption: "The key stays in the Secure Enclave."),
    Scene(image: "14-settings-security-light.png", title: "Your settings", caption: "Set the lock time and the clipboard time."),
    Scene(image: nil, title: "github.com/ahmetkorkmaz3/bitwarden-quick-access", caption: "Open source (GPL-3.0)  ·  macOS 14 or later  ·  DMG or Homebrew"),
]

func draw(_ text: String, size: CGFloat, weight: NSFont.Weight, color: NSColor, centerY: CGFloat, mono: Bool = false) {
    let font = mono ? NSFont.monospacedSystemFont(ofSize: size, weight: weight) : NSFont.systemFont(ofSize: size, weight: weight)
    let p = NSMutableParagraphStyle(); p.alignment = .center
    let s = NSAttributedString(string: text, attributes: [.font: font, .foregroundColor: color, .paragraphStyle: p])
    let h = s.boundingRect(with: NSSize(width: W - 200, height: 400), options: .usesLineFragmentOrigin).height
    s.draw(with: NSRect(x: 100, y: centerY - h / 2, width: W - 200, height: h), options: .usesLineFragmentOrigin)
}

for (i, scene) in scenes.enumerated() {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(W), pixelsHigh: Int(H), bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                               bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)

    // Background: a soft vertical gradient.
    NSGradient(starting: NSColor(srgbRed: 0.93, green: 0.95, blue: 0.99, alpha: 1),
               ending: NSColor(srgbRed: 0.84, green: 0.89, blue: 0.97, alpha: 1))!
        .draw(in: NSRect(x: 0, y: 0, width: W, height: H), angle: 90)

    if let name = scene.image, let img = NSImage(contentsOf: shots.appendingPathComponent(name)),
       let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) {
        draw(scene.title, size: 64, weight: .bold, color: ink, centerY: H - 110)
        draw(scene.caption, size: 34, weight: .regular, color: muted, centerY: H - 185)
        // Fit the screenshot in the area below the text, at most 2x.
        let iw = CGFloat(cg.width), ih = CGFloat(cg.height)
        let scale = min(2.0, 1500 / iw, 760 / ih)
        let w = iw * scale, h = ih * scale
        let rect = NSRect(x: (W - w) / 2, y: (H - 240 - h) / 2 + 10, width: w, height: h)
        NSGraphicsContext.current?.imageInterpolation = .high
        let shadow = NSShadow()
        shadow.shadowColor = NSColor.black.withAlphaComponent(0.25)
        shadow.shadowBlurRadius = 40
        shadow.shadowOffset = NSSize(width: 0, height: -12)
        NSGraphicsContext.saveGraphicsState()
        shadow.set()
        let clip = NSBezierPath(roundedRect: rect, xRadius: 24, yRadius: 24)
        NSColor.white.setFill(); clip.fill()
        NSGraphicsContext.restoreGraphicsState()
        NSGraphicsContext.saveGraphicsState()
        clip.addClip()
        NSImage(cgImage: cg, size: NSSize(width: iw, height: ih)).draw(in: rect)
        NSGraphicsContext.restoreGraphicsState()
    } else if i == 0 {
        draw(scene.title, size: 150, weight: .heavy, color: brand, centerY: H / 2 + 60)
        draw(scene.caption, size: 52, weight: .medium, color: ink, centerY: H / 2 - 70)
        draw("Not affiliated with Bitwarden, Inc.", size: 26, weight: .regular, color: muted, centerY: 90)
    } else {
        draw("Get QuickVault", size: 80, weight: .heavy, color: brand, centerY: H / 2 + 140)
        draw(scene.title, size: 46, weight: .medium, color: ink, centerY: H / 2, mono: true)
        draw(scene.caption, size: 34, weight: .regular, color: muted, centerY: H / 2 - 110)
    }

    NSGraphicsContext.restoreGraphicsState()
    let data = rep.representation(using: .png, properties: [:])!
    try data.write(to: out.appendingPathComponent(String(format: "scene-%02d.png", i)))
}
print("rendered \(scenes.count) scenes")
