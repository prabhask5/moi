import SwiftUI

/// moi's own signs: a line on 24 by 24, and where it is chosen its pink, out of register under it.
enum Glyph: String, CaseIterable {
  case home =
    "M4 8.5Q4 4 12 4T20 8.5V10q0 1-1 1H16.5q-1 0-1-1V9q-3.5-1-7 0v1q0 1-1 1H5q-1 0-1-1ZM7 12.5Q12 10.5 17 12.5L19 19q.2 1-1 1H6q-1.2 0-1-1ZM12 14.6a1.7 1.7 0 1 0 .01 0"
  case apps = "M3.5 8L12 4L20.5 8V16.5L12 20.5L3.5 16.5ZM3.5 8L12 12L20.5 8M12 12V20.5"
  case terminal =
    "M3 5.5q0-1 1-1H20q1 0 1 1V18.5q0 1-1 1H4q-1 0-1-1ZM7 9.5L10 12L7 14.5M12.5 15H16.5"
  case mcp =
    "M3 7H21V10a2 2 0 0 0 0 4V17H3V14a2 2 0 0 0 0-4ZM15.5 8.5V9.5M15.5 11.5V12.5M15.5 14.5V15.5"
  case server =
    "M4 4.5H20V10.5H4ZM4 13.5H20V19.5H4ZM7.5 7.5h.01M7.5 16.5h.01M12 7.5H17M12 16.5H17"
  case settings =
    "M4 7H13M18 7H20M4 12H6M11 12H20M4 17H12M17 17H20M15.5 4.8a2.2 2.2 0 1 0 .01 0M8.5 9.8a2.2 2.2 0 1 0 .01 0M14.5 14.8a2.2 2.2 0 1 0 .01 0"
  case link =
    "M10 14L14 10M11 7.5L13 5.5a3.9 3.9 0 0 1 5.5 5.5L16.5 13M13 16.5L11 18.5a3.9 3.9 0 0 1-5.5-5.5L7.5 11"
  case tick = "M5 12.5L10 17.5L19.5 7"
  case back = "M14.5 5.5L8 12L14.5 18.5"
  case next = "M9 5l7 7-7 7"
  case out = "M8 16L17 7M9.5 7H17v7.5"
  case down = "M12 5v13M6 12.5l6 6 6-6"
  case close = "M6 6l12 12M18 6L6 18"
  case copy =
    "M10.5 8H17.5Q20 8 20 10.5V17.5Q20 20 17.5 20H10.5Q8 20 8 17.5V10.5Q8 8 10.5 8ZM16 5.5V5a1.5 1.5 0 0 0-1.5-1.5H5A1.5 1.5 0 0 0 3.5 5v9.5A1.5 1.5 0 0 0 5 16h.5"
  case face =
    "M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2M8.5 9.2v1.3M15.5 9.2v1.3M12 9v4h-1M9 15.6q3 2 6 0"
}

/// A sign, as large as its place.
struct Drawn: View {
  let sign: Glyph
  let line: Double
  let on: Bool

  init(_ sign: Glyph, line: Double = 1.6, on: Bool = false) {
    self.sign = sign
    self.line = line
    self.on = on
  }

  var body: some View {
    GeometryReader { g in
      let k = g.size.width / 24
      ZStack {
        Lines(sign: sign).fill(Ink.pink).offset(x: 1.8 * k, y: 1.5 * k).opacity(on ? 1 : 0)
          .animation(Move.spring, value: on)
        Lines(sign: sign).stroke(
          style: StrokeStyle(lineWidth: line * k, lineCap: .round, lineJoin: .round))
      }
    }
    .aspectRatio(1, contentMode: .fit)
    .accessibilityHidden(true)
  }

  private nonisolated struct Lines: Shape {
    let sign: Glyph
    func path(in r: CGRect) -> Path {
      SVG.path(sign.rawValue).applying(CGAffineTransform(scaleX: r.width / 24, y: r.width / 24))
    }
  }
}

/// The little of SVG's paths that the signs need: M L H V Q T A Z, small and large.
nonisolated enum SVG {
  static func path(_ text: String) -> Path {
    var made = Making()
    var word = ""
    func close() {
      if let v = Double(word) { made.numbers.append(v) }
      word = ""
    }
    for c in text {
      if c.isLetter {
        close()
        made.run()
        made.command = c
      } else if c == " " || c == "," {
        close()
      } else if c == "-" || (c == "." && word.contains(".")) {
        close()
        word = String(c)
      } else {
        word.append(c)
      }
    }
    close()
    made.run()
    return made.path
  }

  private struct Making {
    var path = Path()
    var numbers: [Double] = []
    var command: Character?
    var at = CGPoint.zero
    var start = CGPoint.zero
    var bend: CGPoint?

    mutating func run() {
      guard let command else { return }
      let small = command.isLowercase
      var left = numbers[...]
      numbers = []
      func next() -> Double { left.popFirst() ?? 0 }
      func point() -> CGPoint {
        let (x, y) = (next(), next())
        return small ? CGPoint(x: at.x + x, y: at.y + y) : CGPoint(x: x, y: y)
      }
      var first = true
      repeat {
        var new: CGPoint?
        switch command {
        case "m", "M":
          at = point()
          if first {
            path.move(to: at)
            start = at
          } else {
            path.addLine(to: at)
          }
        case "l", "L":
          at = point()
          path.addLine(to: at)
        case "h", "H":
          at.x = small ? at.x + next() : next()
          path.addLine(to: at)
        case "v", "V":
          at.y = small ? at.y + next() : next()
          path.addLine(to: at)
        case "q", "Q":
          let c = point()
          at = point()
          path.addQuadCurve(to: at, control: c)
          new = c
        case "t", "T":
          let c = bend.map { CGPoint(x: 2 * at.x - $0.x, y: 2 * at.y - $0.y) } ?? at
          at = point()
          path.addQuadCurve(to: at, control: c)
          new = c
        case "a", "A":
          let radius = next()
          _ = (next(), next())
          let (large, sweep) = (next() != 0, next() != 0)
          let end = point()
          arc(to: end, radius, large, sweep)
          at = end
        default:
          path.closeSubpath()
          at = start
        }
        bend = new
        first = false
      } while !left.isEmpty
    }

    /// A part of a circle, as SVG says it: y goes down, `sweep` is clockwise on the screen.
    private mutating func arc(to b: CGPoint, _ radius: Double, _ large: Bool, _ sweep: Bool) {
      let (dx, dy) = (b.x - at.x, b.y - at.y)
      let d = hypot(dx, dy)
      guard d > 0 else { return }
      let r = max(radius, d / 2)
      let h = sqrt(max(0, r * r - d * d / 4)) * (large == sweep ? -1 : 1)
      let middle = CGPoint(x: (at.x + b.x) / 2 - dy / d * h, y: (at.y + b.y) / 2 + dx / d * h)
      let from = atan2(at.y - middle.y, at.x - middle.x)
      var turn = atan2(b.y - middle.y, b.x - middle.x) - from
      if sweep, turn < 0 { turn += 2 * .pi }
      if !sweep, turn > 0 { turn -= 2 * .pi }
      path.addRelativeArc(
        center: middle, radius: r, startAngle: .radians(from), delta: .radians(turn))
    }
  }
}
