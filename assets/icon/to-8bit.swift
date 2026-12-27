import AppKit

let args = CommandLine.arguments
guard args.count >= 3 else { fatalError("usage: to-8bit.swift <in.png> <out.png>") }
let inPath = args[args.count - 2], outPath = args[args.count - 1]
guard let src = NSImage(contentsOfFile: inPath) else { fatalError("cannot read \(inPath)") }
let w = Int(src.size.width), h = Int(src.size.height)
guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: h,
                                 bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                 isPlanar: false, colorSpaceName: .deviceRGB,
                                 bitmapFormat: [], bytesPerRow: 0, bitsPerPixel: 0) else {
  fatalError("cannot allocate bitmap")
}
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
src.draw(in: NSRect(x: 0, y: 0, width: w, height: h), from: .zero, operation: .copy, fraction: 1.0)
NSGraphicsContext.restoreGraphicsState()
guard let data = rep.representation(using: .png, properties: [:]) else { fatalError("encode") }
try data.write(to: URL(fileURLWithPath: outPath))
