import AppKit
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let sizes = [16, 32, 64, 128, 256, 512, 1024]

func rgba(_ hex: UInt32, _ alpha: CGFloat) -> CGColor {
    CGColor(srgbRed: CGFloat((hex >> 16) & 0xff) / 255.0,
            green: CGFloat((hex >> 8) & 0xff) / 255.0,
            blue: CGFloat(hex & 0xff) / 255.0,
            alpha: alpha)
}

func drawIcon(size: Int, variant: String, path: String) throws {
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
                        space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    let u = CGFloat(size) / 1024.0
    // 背景（不透明）
    let bgTop: UInt32 = variant == "dark" ? 0x101A2B : 0xF4F7FB
    let bgBottom: UInt32 = variant == "dark" ? 0x18263B : 0xE3EBF5
    if variant != "mono" {
        let colors = [rgba(bgTop, 1), rgba(bgBottom, 1)] as CFArray
        let gradient = CGGradient(colorsSpace: space, colors: colors, locations: [0, 1])!
        ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: CGFloat(size)), end: CGPoint(x: 0, y: 0), options: [])
    } else {
        ctx.setFillColor(rgba(0x1A1A1A, 1))
        ctx.fill(CGRect(x: 0, y: 0, width: size, height: size))
    }
    let nodeColor: UInt32 = variant == "dark" ? 0x4FA3D1 : (variant == "mono" ? 0xFFFFFF : 0x1F3A6E)
    let litColor: UInt32 = variant == "dark" ? 0x7FD4F0 : (variant == "mono" ? 0xFFFFFF : 0x00A6C0)
    let lineAlpha: CGFloat = variant == "mono" ? 0.45 : 0.45
    let nodeAlpha: CGFloat = 0.72
    // 坐标按 1024 基准，y 翻转（CG 原点左下）
    func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x * u, y: CGFloat(size) - y * u) }
    let top = (512.0, 310.0)
    let left = (356.0, 640.0)
    let right = (668.0, 640.0)
    // 连线
    ctx.setStrokeColor(rgba(nodeColor, lineAlpha))
    ctx.setLineWidth(84 * u)
    ctx.setLineCap(.round)
    for (a, b) in [(top, left), (top, right), (left, right)] {
        ctx.move(to: pt(CGFloat(a.0), CGFloat(a.1)))
        ctx.addLine(to: pt(CGFloat(b.0), CGFloat(b.1)))
        ctx.strokePath()
    }
    func node(centerX: CGFloat, topY: CGFloat, w: CGFloat, color: UInt32, alpha: CGFloat) {
        let rect = CGRect(x: centerX * u, y: CGFloat(size) - (topY + w) * u, width: w * u, height: w * u)
        let path = CGPath(roundedRect: rect, cornerWidth: 52 * u, cornerHeight: 52 * u, transform: nil)
        ctx.addPath(path)
        ctx.setFillColor(rgba(color, alpha))
        ctx.fillPath()
    }
    node(centerX: 412, topY: 210, w: 200, color: nodeColor, alpha: alphaFor(variant: variant, base: nodeAlpha))
    node(centerX: 568, topY: 540, w: 200, color: nodeColor, alpha: alphaFor(variant: variant, base: nodeAlpha))
    node(centerX: 250, topY: 534, w: 212, color: litColor, alpha: 1.0)
    // 高光（Regular 玻璃，仅 default）
    if variant == "default" {
        ctx.setFillColor(rgba(0xFFFFFF, 0.06))
        ctx.fill(CGRect(x: 0, y: CGFloat(size) * 2.0 / 3.0, width: CGFloat(size), height: CGFloat(size) / 3.0))
    }
    let image = ctx.makeImage()!
    let url = URL(fileURLWithPath: path)
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, image, nil)
    guard CGImageDestinationFinalize(dest) else { throw NSError(domain: "icon", code: 1) }
}

func alphaFor(variant: String, base: CGFloat) -> CGFloat { base }

try FileManager.default.createDirectory(atPath: "assets/icon/png", withIntermediateDirectories: true)
for s in sizes {
    try drawIcon(size: s, variant: "default", path: "assets/icon/png/icon_\(s).png")
}
try drawIcon(size: 1024, variant: "dark", path: "assets/icon/png/icon_1024_dark.png")
try drawIcon(size: 1024, variant: "mono", path: "assets/icon/png/icon_1024_mono.png")
try drawIcon(size: 16, variant: "mono", path: "assets/icon/png/icon_16_mono.png")
try drawIcon(size: 1024, variant: "default", path: "assets/icon/AppIcon.icon/Assets/background-default.png")
try drawIcon(size: 1024, variant: "dark", path: "assets/icon/AppIcon.icon/Assets/background-dark.png")
try drawIcon(size: 1024, variant: "mono", path: "assets/icon/AppIcon.icon/Assets/mono.png")
print("icons rendered")
