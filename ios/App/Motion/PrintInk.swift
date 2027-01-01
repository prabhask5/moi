import SwiftUI
import UIKit

/// The inks by night and by day, as the prints take them.
nonisolated enum Riso: Sendable {
  case white, sky, soft, pink, rose, blue, bare, dim

  func hex(_ night: Bool) -> UInt32 {
    switch self {
    case .white: night ? 0xE6E3F4 : 0xFBF8F1
    case .sky: night ? 0x2C3052 : 0xD5D8EC
    case .soft: night ? 0x7E8FE8 : 0x8FA0EA
    case .pink: night ? 0xFF8CC0 : 0xFF7EB6
    case .rose: night ? 0xA8587F : 0xFDC2D9
    case .blue: night ? 0x17181F : 0x2B3A8F
    case .bare: night ? 0x22243A : 0xFBF8F1
    case .dim: 0x8488B0
    }
  }
  func cg(_ night: Bool, _ alpha: Double = 1) -> CGColor {
    let h = hex(night)
    return CGColor(
      srgbRed: Double(h >> 16 & 255) / 255, green: Double(h >> 8 & 255) / 255,
      blue: Double(h & 255) / 255, alpha: alpha)
  }
  func color(_ night: Bool, _ alpha: Double = 1) -> Color { Color(cgColor: cg(night, alpha)) }
}

nonisolated extension Inks {
  /// The ground, the three colours, and the dots of a ground that has them.
  func set(_ night: Bool) -> (ground: Riso?, cut: [Riso?], dots: Riso?) {
    switch self {
    case .a: (.sky, [.pink, .soft, .white], nil)
    case .b: (.pink, [.soft, .rose, .white], nil)
    case .c: (.soft, [.pink, .sky, .white], nil)
    case .d: (.rose, [.soft, .pink, .white], nil)
    case .e: (.bare, [.soft, .pink, .rose], .pink)
    case .f: (.bare, [.pink, .soft, .sky], .soft)
    case .g: (.blue, [.pink, .soft, .white], nil)
    case .h: (.sky, [.soft, .pink, .white], .soft)
    case .pa: (.sky, [.white, .white, .white], nil)
    case .pb: (.rose, [.white, .white, .white], nil)
    case .pc: (.soft, [.white, .white, .white], nil)
    case .pd: (.bare, [.white, .white, .white], .soft)
    case .ghost: (nil, night ? [.dim, .dim, .dim] : [nil, nil, nil], nil)
    }
  }
}

/// The pictures themselves, from pictures.bin: a line of JSON, then 4 bits of gray for each point.
nonisolated struct Pictures: @unchecked Sendable {
  let side: Int
  let gray: [Picture: [Float]]
  let cut: [Picture: [CGPath?]]
  /// The same grays as pictures, for what the graphics chip draws.
  let image: [Picture: CGImage]

  static let all = Pictures()

  private struct Head: Decodable {
    var side: Int
    var names: [String]
    var cut: [[String: String]]
  }

  private init() {
    guard let url = Bundle.main.url(forResource: "pictures", withExtension: "bin"),
      let packed = try? Data(contentsOf: url),
      let data = try? (packed as NSData).decompressed(using: .zlib) as Data,
      let end = data.firstIndex(of: 10),
      let head = try? JSONDecoder().decode(Head.self, from: data[..<end])
    else {
      (side, gray, cut, image) = (1, [:], [:], [:])
      return
    }
    side = head.side
    var gray: [Picture: [Float]] = [:], cut: [Picture: [CGPath?]] = [:]
    var image: [Picture: CGImage] = [:]
    let size = head.side * head.side / 2
    for (i, name) in head.names.enumerated() {
      let from = end + 1 + i * size
      guard let picture = Picture(rawValue: name), from + size <= data.endIndex else { continue }
      var points = [Float](), bytes = [UInt8]()
      for two in data[from..<from + size] {
        points += [Float(two >> 4) / 15, Float(two & 15) / 15]
        bytes += [(two >> 4) * 17, (two & 15) * 17]
      }
      gray[picture] = points
      cut[picture] = ["a", "b", "l"].map { head.cut[i][$0].map(Self.path) }
      // as colour, not as gray: a shader then reads the numbers as they are
      let four = bytes.flatMap { [$0, $0, $0, 255] }
      if let space = CGColorSpace(name: CGColorSpace.sRGB),
        let from = CGDataProvider(data: Data(four) as CFData)
      {
        image[picture] = CGImage(
          width: head.side, height: head.side, bitsPerComponent: 8, bitsPerPixel: 32,
          bytesPerRow: head.side * 4, space: space,
          bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
          provider: from, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
      }
    }
    (self.gray, self.cut, self.image) = (gray, cut, image)
  }

  /// M, L and Z with absolute numbers, in a square of 100.
  private static func path(_ d: String) -> CGPath {
    let path = CGMutablePath(), scan = Scanner(string: d)
    while !scan.isAtEnd {
      guard let c = scan.scanCharacter() else { break }
      if c == "Z" {
        path.closeSubpath()
      } else if let x = scan.scanDouble(), let y = scan.scanDouble() {
        c == "M" ? path.move(to: CGPoint(x: x, y: y)) : path.addLine(to: CGPoint(x: x, y: y))
      }
    }
    return path
  }

  /// How dark the picture is there, 0 to 1 in both directions.
  func dark(_ grays: [Float], _ x: Double, _ y: Double) -> Double {
    guard x >= 0, y >= 0, x <= 1, y <= 1, side > 1 else { return 0 }
    let most = Double(side) - 1.001
    let u = min(most, max(0, x * Double(side) - 0.5)), v = min(most, max(0, y * Double(side) - 0.5))
    let a = Int(u), b = Int(v), p = u - Double(a), q = v - Double(b), o = b * side + a
    let one = Double(grays[o]) * (1 - p) + Double(grays[o + 1]) * p
    let two = Double(grays[o + side]) * (1 - p) + Double(grays[o + side + 1]) * p
    return one * (1 - q) + two * q
  }
}

/// Where a print stands in its place, which goes up by `rises` behind the clock.
nonisolated struct Framing: Hashable, Sendable {
  var width: Double
  var height: Double
  var rises: Double
  var scale: Double
  var night: Bool

  var full: Double { height + rises }
  func side(_ print: Print) -> Double { min(width, height) * print.fit }
  var middle: CGPoint { CGPoint(x: width / 2, y: rises + height / 2) }
  func pitch(_ print: Print) -> Double {
    let least = min(width, full)
    return print.cell ?? (least < 100 ? 2.6 : least < 150 ? 3.1 : 4)
  }
  var register: CGSize { min(width, full) < 60 ? .init(width: 1, height: 0.8) : .init(width: 1.6, height: 1.2) }
}

/// The three plates of a print, each drawn once.
nonisolated struct PlateImages: @unchecked Sendable {
  var ground: CGImage?
  var colours: CGImage?
  var dots: CGImage?

  static func draw(_ print: Print, _ f: Framing) -> PlateImages {
    let all = Pictures.all, set = print.inks.set(f.night)
    let side = f.side(print), pitch = f.pitch(print)
    let corner = CGPoint(x: f.middle.x - side / 2, y: f.middle.y - side / 2)
    var made = PlateImages()
    if let ground = set.ground {
      made.ground = sheet(f) { c in
        c.setFillColor(ground.cg(f.night))
        c.fill(CGRect(x: 0, y: 0, width: f.width, height: f.full))
        guard let dots = set.dots else { return }
        c.setFillColor(dots.cg(f.night, f.night ? 0.55 : 0.8))
        grid(f, pitch * 1.5) { x, y in circle(c, x, y, pitch * 0.4) }
        c.fillPath()
      }
    }
    if let cut = all.cut[print.picture], set.cut.contains(where: { $0 != nil }) {
      made.colours = sheet(f) { c in
        c.translateBy(x: corner.x, y: corner.y)
        c.scaleBy(x: side / 100, y: side / 100)
        for (path, ink) in zip(cut, set.cut) {
          guard let path, let ink else { continue }
          c.setFillColor(ink.cg(f.night))
          c.addPath(path)
          c.fillPath(using: .evenOdd)
        }
      }
    }
    if let grays = all.gray[print.picture] {
      made.dots = sheet(f) { c in
        // a dark ground by night, or none: the dots are then what is light
        c.setFillColor(Riso.blue.cg(f.night))
        grid(f, pitch) { x, y in
          let r = radius(all.dark(grays, (x - corner.x) / side, (y - corner.y) / side), pitch) * (1 - print.thin)
          if r > 0.18 { circle(c, x, y, r) }
        }
        c.fillPath()
      }
    }
    return made
  }

  static func radius(_ dark: Double, _ pitch: Double) -> Double {
    dark < 0.05 ? 0 : dark > 0.93 ? 0.76 * pitch : pitch * (0.12 + 0.6 * pow(dark, 0.85))
  }
  private static func circle(_ c: CGContext, _ x: Double, _ y: Double, _ r: Double) {
    c.addEllipse(in: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r))
  }
  /// Rows turned by 45 degrees.
  private static func grid(_ f: Framing, _ pitch: Double, _ each: (Double, Double) -> Void) {
    let s = pitch * 0.5.squareRoot()
    var j = -1
    while Double(j) * s < f.full + pitch {
      var i = j & 1 == 0 ? 0 : -1
      while Double(i) * s < f.width + pitch {
        each(Double(i) * s, Double(j) * s)
        i += 2
      }
      j += 1
    }
  }
  private static func sheet(_ f: Framing, _ paint: (CGContext) -> Void) -> CGImage? {
    guard let space = CGColorSpace(name: CGColorSpace.sRGB),
      let c = CGContext(
        data: nil, width: Int((f.width * f.scale).rounded()), height: Int((f.full * f.scale).rounded()),
        bitsPerComponent: 8, bytesPerRow: 0, space: space,
        bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
    else { return nil }
    c.translateBy(x: 0, y: Double(c.height))
    c.scaleBy(x: f.scale, y: -f.scale)
    paint(c)
    return c.makeImage()
  }
}

/// What was drawn lately.
final class PlateStore {
  static let shared = PlateStore()
  private final class Kept {
    let images: PlateImages
    init(_ images: PlateImages) { self.images = images }
  }
  private final class Key: NSObject {
    let print: Print, framing: Framing
    init(_ print: Print, _ framing: Framing) { (self.print, self.framing) = (print, framing) }
    override var hash: Int { var h = Hasher(); h.combine(print); h.combine(framing); return h.finalize() }
    override func isEqual(_ other: Any?) -> Bool {
      (other as? Key).map { $0.print == print && $0.framing == framing } ?? false
    }
  }
  private let kept = NSCache<Key, Kept>()
  private init() { kept.totalCostLimit = 64_000_000 }

  /// At once where it is small or was drawn before; else drawn beside the main thread.
  func plates(_ print: Print, _ f: Framing, then: @escaping (PlateImages) -> Void) -> PlateImages? {
    var print = print
    (print.waits, print.fell) = (false, false)
    let key = Key(print, f)
    if let it = kept.object(forKey: key) { return it.images }
    let cost = Int(f.width * f.full * f.scale * f.scale * 12)
    if f.width * f.full < 4000 {
      let made = PlateImages.draw(print, f)
      kept.setObject(Kept(made), forKey: key, cost: cost)
      return made
    }
    Task {
      let made = await Task.detached(priority: .userInitiated) { [print] in PlateImages.draw(print, f) }.value
      kept.setObject(Kept(made), forKey: key, cost: cost)
      then(made)
    }
    return nil
  }
}
