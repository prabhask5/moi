import SwiftUI
import UIKit
import WidgetKit

/// A print that stands still, as one picture: for widgets, Live Activities and controls. In a tinted or clear widget
/// its ground is left out, and the rest takes the tint.
struct PrintPicture: View {
  let print: Print
  let width: Double, height: Double
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var scale
  @Environment(\.widgetRenderingMode) private var mode

  init(_ print: Print, width: Double, height: Double) {
    (self.print, self.width, self.height) = (print, width, height)
  }
  /// A square one.
  init(_ print: Print, size: Double) { self.init(print, width: size, height: size) }

  var body: some View {
    let full = mode == .fullColor
    if let image = Self.draw(
      print, width: width, height: height, scale: min(3, max(1, scale)),
      night: scheme == .dark || !full, ground: full)
    {
      Image(uiImage: image)
        .resizable()
        .widgetAccentedRenderingMode(.accentedDesaturated)
        .frame(width: width, height: height)
        .accessibilityHidden(true)
    }
  }

  /// The three plates in one picture, and nothing of them kept.
  nonisolated static func draw(
    _ print: Print, width: Double, height: Double, scale: Double, night: Bool, ground: Bool = true
  ) -> UIImage? {
    guard width > 0, height > 0 else { return nil }
    let f = Framing(width: width, height: height, rises: 0, scale: scale, night: night)
    let plates = PlateImages.draw(print, f)
    let all = CGRect(x: 0, y: 0, width: width, height: height)
    let how = UIGraphicsImageRendererFormat()
    (how.scale, how.opaque, how.preferredRange) = (scale, false, .standard)
    return UIGraphicsImageRenderer(size: all.size, format: how).image { c in
      func lay(_ plate: CGImage?, _ x: Double = 0, _ y: Double = 0) {
        if let plate { UIImage(cgImage: plate).draw(in: all.offsetBy(dx: x, dy: y)) }
      }
      if ground { lay(plates.ground) }
      if print.fell {
        // it lies on its side
        c.cgContext.translateBy(x: width / 2, y: height / 2 + height * 0.03)
        c.cgContext.rotate(by: -13 * .pi / 180)
        c.cgContext.translateBy(x: -width / 2, y: -height / 2)
      }
      lay(plates.colours, f.register.width, f.register.height)
      lay(plates.dots)
    }
  }
}

/// A line of dots that says how far something is, or how much time is left: `left` has the one that goes in pink.
struct DotLine: View {
  let value: Double
  var count = 36
  var left = false
  init(_ value: Double, count: Int = 36, left: Bool = false) {
    (self.value, self.count, self.left) = (value, count, left)
  }
  var body: some View {
    let (value, count, left) = (value, count, left)
    Canvas { @Sendable c, size in
      let pitch = size.width / Double(count)
      let unit = pitch / 9
      for i in 0..<count {
        let k = Curve.clamp(value) * Double(count) - Double(i)
        let q = Curve.clamp(k)
        let r = (0.9 + 3.1 * q) * unit
        c.fill(
          Path(
            ellipseIn: CGRect(
              x: (Double(i) + 0.5) * pitch - r, y: size.height / 2 - r, width: 2 * r, height: 2 * r)
          ),
          with: .color(left && q > 0 && k <= 1 ? Ink.pink : Ink.text))
      }
    }
    .aspectRatio(Double(count), contentMode: .fit)
    .accessibilityHidden(true)
  }
}

/// Sixteen dots in a ring, filled from the top: 72 across on the board.
struct DotRing: View {
  let value: Double
  var count = 16
  var color = Color.white
  init(_ value: Double, count: Int = 16, color: Color = .white) {
    (self.value, self.count, self.color) = (value, count, color)
  }
  var body: some View {
    let (value, count, color) = (value, count, color)
    Canvas { @Sendable c, size in
      let unit = min(size.width, size.height) / 72
      for i in 0..<count {
        let a = Double(i) / Double(count) * 2 * .pi - .pi / 2
        let r = (Double(i) / Double(count) < value ? 3.6 : 1.3) * unit
        let x = size.width / 2 + 29 * unit * cos(a)
        let y = size.height / 2 + 29 * unit * sin(a)
        c.fill(
          Path(ellipseIn: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r)),
          with: .color(color))
      }
    }
    .aspectRatio(1, contentMode: .fit)
    .accessibilityHidden(true)
  }
}
