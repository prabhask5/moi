import SwiftUI
import UIKit

/// moi's inks. Each is two colours, by night and by day; views take them as `Ink.pink`, `Ink.text`.
nonisolated enum Ink {
  static let paper = two(0x17181F, 0xF5F0E6)
  static let text = two(0xE6E3F4, 0x2B3A8F)
  static let quiet = two(0xA8A6C2, 0x56608F)
  static let soft = two(0x7E8FE8, 0x8FA0EA)
  static let sky = two(0x2C3052, 0xD5D8EC)
  static let pink = two(0xFF8CC0, 0xFF7EB6)
  static let stamp = two(0xFF8CC0, 0xE85A9A)
  static let line = two(0x9DB0FF, 0x2B3A8F)
  static let up = two(0x7FD3A4, 0x2F8A5F)
  static let bad = two(0xFF7A6B, 0xC94132)
  static let red = two(0xCB4231, 0xCB4231)
  /// The pink that stands beside a title and under a card: out of register.
  static let slip = two(0xFF8CC0, 0xFF7EB6, 0.5, 0.55)
  static let film = two(0x424874, 0xFFFDF8, 0.34, 0.6)
  static let film2 = two(0x7882C8, 0x8FA0EA, 0.10, 0.10)
  static let field = two(0x0C0D16, 0xFFFFFF, 0.5, 0.55)
  static let rim = two(0xD6DCFF, 0xFFFFFF, 0.62, 0.95)
  static let rim2 = two(0xD6DCFF, 0x2B3A8F, 0.10, 0.16)
  static let lit = two(0xFFFFFF, 0xFFFFFF, 0.16, 0.6)
  static let key = two(0xECE8FA, 0x2B3A8F, 0.93, 0.94)
  static let onKey = two(0x1B1C26, 0xF8F4EC)
  static let badge = two(0x2B3A8F, 0x2B3A8F)
  static let terminal = two(0x0F1016, 0x2B3A8F)
  static let onTerminal = two(0xE6E3F4, 0xF5F0E6)

  static func two(_ night: UInt32, _ day: UInt32, _ a: Double = 1, _ b: Double = 1) -> Color {
    // (SwiftUI asks for it on the thread that draws)
    Color(
      uiColor: UIColor { @Sendable (traits: UITraitCollection) -> UIColor in
        traits.userInterfaceStyle == .dark ? .of(night, a) : .of(day, b)
      })
  }
}

extension UIColor {
  nonisolated static func of(_ hex: UInt32, _ alpha: Double = 1) -> UIColor {
    UIColor(
      red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255,
      blue: Double(hex & 255) / 255, alpha: alpha)
  }
}

/// Sizes of the board, which grow with the phone's text size, up to 1.7 times.
struct Face: ViewModifier {
  enum Kind { case sans, serif, mono }
  let size: Double
  let weight: Font.Weight
  let kind: Kind
  let most: Double
  @ScaledMetric(relativeTo: .body) private var unit = 1.0

  func body(content: Content) -> some View {
    content.font(
      .system(
        size: size * min(unit, most), weight: weight,
        design: kind == .serif ? .serif : kind == .mono ? .monospaced : .default))
  }
}

extension View {
  /// The board's letters: `.face(15)`, `.face(13.5)`, `.face(21, .semibold, .serif)`.
  func face(
    _ size: Double, _ weight: Font.Weight = .regular, _ kind: Face.Kind = .sans, most: Double = 1.7
  ) -> some View { modifier(Face(size: size, weight: weight, kind: kind, most: most)) }
  /// A title's pink, out of register under it.
  func slipped(_ x: Double = 2, _ y: Double = 1.5) -> some View {
    shadow(color: Ink.slip, radius: 0, x: x, y: y)
  }
}

/// A sheet of acetate that lies on the page: a fill, a rim and the pink under it. It blurs nothing, so a list of them
/// costs nothing. What floats has real glass.
struct Acetate: ViewModifier {
  var radius = 22.0
  var slip = true
  var line = Ink.line.opacity(0.46)

  func body(content: Content) -> some View {
    let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
    content
      .background {
        ZStack {
          if slip { shape.fill(Ink.slip).offset(x: 3, y: 3) }
          shape.fill(Ink.paper)
          shape.fill(Ink.film)
          shape.fill(
            LinearGradient(
              stops: [.init(color: Ink.lit, location: 0), .init(color: .clear, location: 0.38)],
              startPoint: .topLeading, endPoint: .bottomTrailing))
          shape.strokeBorder(line, lineWidth: 0.8)
          shape.strokeBorder(
            LinearGradient(
              stops: [.init(color: Ink.rim, location: 0), .init(color: .clear, location: 0.3)],
              startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 1)
        }
        .compositingGroup()
      }
      .contentShape(shape)
  }
}

extension View {
  func acetate(_ radius: Double = 22, slip: Bool = true) -> some View {
    modifier(Acetate(radius: radius, slip: slip))
  }
}

/// The board's curves.
enum Move {
  static let sheet = Animation.timingCurve(0.16, 1, 0.3, 1, duration: 0.46)
  static let pop = Animation.spring(response: 0.34, dampingFraction: 0.62)
  static let spring = Animation.spring(response: 0.46, dampingFraction: 0.8)
  static let quick = Animation.easeOut(duration: 0.2)
}
