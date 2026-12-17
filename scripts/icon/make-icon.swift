// Draws the QuickVault app icon and the menu bar icons as PNG files in an asset catalog.
//
// Usage: swift scripts/icon/make-icon.swift app/QuickVault/Assets.xcassets
//
// The drawing: a blue rounded square, a white magnifying glass and a lightning bolt in the
// glass. The menu bar icons are the same glass and bolt in black, as template images. The
// locked menu bar icon adds a small padlock. The script uses AppKit only.
import AppKit

let canvas: CGFloat = 1024

/// A point in the 1024 design, with y counted from the top.
func p(_ x: CGFloat, _ y: CGFloat) -> NSPoint { NSPoint(x: x, y: canvas - y) }

func color(_ hex: UInt32) -> NSColor {
    NSColor(
        srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
        blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
}

/// The glass ring, the handle and the bolt, filled or stroked in `ink`.
func drawGlyph(ink: NSColor, ringAlpha: CGFloat = 1) {
    let ring = NSBezierPath(ovalIn: NSRect(x: 450 - 210, y: canvas - 450 - 210, width: 420, height: 420))
    ring.lineWidth = 72
    ink.withAlphaComponent(ringAlpha).setStroke()
    ring.stroke()

    let handle = NSBezierPath()
    handle.move(to: p(612, 612))
    handle.line(to: p(790, 790))
    handle.lineWidth = 96
    handle.lineCapStyle = .round
    ink.setStroke()
    handle.stroke()

    let bolt = NSBezierPath()
    let points: [(CGFloat, CGFloat)] = [
        (482, 318), (390, 470), (446, 470), (418, 584), (514, 420), (456, 420), (500, 318),
    ]
    bolt.move(to: p(points[0].0, points[0].1))
    for point in points.dropFirst() { bolt.line(to: p(point.0, point.1)) }
    bolt.close()
    bolt.lineJoinStyle = .round
    bolt.lineWidth = 10
    ink.setFill()
    ink.setStroke()
    bolt.fill()
    bolt.stroke()
}

func drawPadlock(ink: NSColor) {
    let body = NSBezierPath(
        roundedRect: NSRect(x: 150, y: canvas - 900, width: 250, height: 190), xRadius: 30, yRadius: 30)
    ink.setFill()
    body.fill()
    let shackle = NSBezierPath()
    shackle.appendArc(withCenter: p(275, 710), radius: 80, startAngle: 0, endAngle: 180)
    shackle.lineWidth = 44
    ink.setStroke()
    shackle.stroke()
}

func drawAppIcon() {
    let tile = NSBezierPath(
        roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
    NSGradient(starting: color(0x2F6FE4), ending: color(0x0E3781))!.draw(in: tile, angle: -90)
    // Scale the glyph into the tile: the design spans about 240...790.
    let transform = NSAffineTransform()
    transform.translateX(by: 512, yBy: 512)
    transform.scale(by: 0.8)
    // The glyph's center in the design: x 521, y 521 from the top.
    transform.translateX(by: -521, yBy: -(canvas - 521))
    transform.concat()
    drawGlyph(ink: .white)
}

func drawStatusIcon(locked: Bool) {
    // The glyph and the padlock fill the square: the design spans about 150...840.
    let transform = NSAffineTransform()
    transform.translateX(by: 512, yBy: 512)
    transform.scale(by: 1.22)
    transform.translateX(by: -500, yBy: -(canvas - 545))
    transform.concat()
    drawGlyph(ink: .black, ringAlpha: locked ? 0.55 : 1)
    if locked { drawPadlock(ink: .black) }
}

func png(pixels: Int, draw: () -> Void) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: canvas, height: canvas)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current?.imageInterpolation = .high
    draw()
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

func write(_ object: Any, to url: URL) throws {
    let data = try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys])
    try data.write(to: url)
}

let args = CommandLine.arguments
guard args.count == 2 else {
    FileHandle.standardError.write("usage: make-icon.swift <Assets.xcassets>\n".data(using: .utf8)!)
    exit(2)
}
let catalog = URL(fileURLWithPath: args[1])
let fm = FileManager.default

// The app icon.
let appIcon = catalog.appendingPathComponent("AppIcon.appiconset")
try fm.createDirectory(at: appIcon, withIntermediateDirectories: true)
var images: [[String: String]] = []
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = "icon_\(size)x\(size)\(scale == 2 ? "@2x" : "").png"
        try png(pixels: size * scale, draw: drawAppIcon).write(to: appIcon.appendingPathComponent(name))
        images.append(["idiom": "mac", "size": "\(size)x\(size)", "scale": "\(scale)x", "filename": name])
    }
}
try write(["images": images, "info": ["author": "xcode", "version": 1]],
          to: appIcon.appendingPathComponent("Contents.json"))

// The menu bar icons: 18 pt, template.
for (name, locked) in [("StatusIcon", false), ("StatusIconLocked", true)] {
    let set = catalog.appendingPathComponent("\(name).imageset")
    try fm.createDirectory(at: set, withIntermediateDirectories: true)
    var entries: [[String: String]] = []
    for scale in [1, 2] {
        let file = "\(name)\(scale == 2 ? "@2x" : "").png"
        try png(pixels: 18 * scale) { drawStatusIcon(locked: locked) }
            .write(to: set.appendingPathComponent(file))
        entries.append(["idiom": "mac", "scale": "\(scale)x", "filename": file])
    }
    try write(
        ["images": entries, "info": ["author": "xcode", "version": 1],
         "properties": ["template-rendering-intent": "template"]],
        to: set.appendingPathComponent("Contents.json"))
}
print("wrote \(catalog.path)")
