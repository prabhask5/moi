import Foundation
import simd

/// The television of the icon, with a universe that is really behind its glass.
final class TelevisionModel {
  static let middle = -0.42, glass = 0.75
  let scene = Thing(), set = Thing(), space = Thing(), planet = Thing()
  private(set) var knob = Thing()
  private(set) var whips: [(Thing, Double)] = []

  init() {
    let (h, d, sx) = (2.55, 1.5, Self.middle)
    set.children = [
      Thing(
        .board(3.3, 2.35, 0.26, depth: 1.3, edge: 0.1, edges: 5, hole: (2.06, 1.72, 0.3, sx)), .a,
        bias: -0.16,
        k: 1.05),
      Thing(
        .board(2.1, 1.76, 0.3, depth: 0.1, edge: 0.05, edges: 3, hole: (1.72, 1.4, 0.3, 0)), .l,
        bias: -0.12, k: 0.9
      )
      .placed(sx, 0, d / 2 + 0.03),
      Thing(.pane(1.8, 1.48, 0.32), .k, k: 0, kind: .portal).placed(sx, 0, d / 2),
      Thing(.pane(1.8, 1.48, 0.32), .k, kind: .tube).placed(sx, 0, d / 2 + 0.004),
      Thing(.ball(0.42, around: 26, rows: 14, from: 0), .b, bias: -0.1).placed(
        -0.1, h / 2 - 0.03, 0),
    ]
    for (i, y) in [0.62, 0.02].enumerated() {
      let g = Thing(
        nil, .b,
        [
          Thing(.cylinder(top: 0.25, bottom: 0.27, height: 0.16, around: 28), .b, bias: -0.1)
            .placed(0, 0, 0, .pi / 2),
          Thing(.slab(0.07, 0.3, 0.1, 0.03, edge: 0.01), .k, k: 0.2).placed(0, 0.08, 0.1),
        ]
      ).placed(1.24, y, d / 2 + 0.05, 0, 0, i == 0 ? -0.5 : -1.45)
      if i == 0 { knob = g }
      set.children.append(g)
    }
    let line = Solid.slab(0.44, 0.075, 0.05, 0.03, edge: 0.01)
    for i in 0..<4 {
      set.children.append(
        Thing(line, .k, k: 0.1).placed(1.24, -0.46 - Double(i) * 0.15, d / 2 + 0.02))
    }
    for (i, a) in [0.72, -0.66].enumerated() {
      let g = Thing(
        nil, .k,
        [
          Thing(.cylinder(top: 0.05, bottom: 0.06, height: 1.55, around: 10), .k, k: 0.15).placed(
            0, 0.78, 0),
          Thing(.ball(0.15, around: 20, rows: 14), .l, bias: -0.15).placed(0, 1.6, 0),
        ]
      ).placed(i == 0 ? -0.22 : 0.02, h / 2 + 0.2, 0, 0, 0, a)
      whips.append((g, a))
      set.children.append(g)
    }
    let leg = Solid.cylinder(top: 0.115, bottom: 0.085, height: 0.86, around: 14)
    for (x, z, a, b) in [
      (-1.15, 0.45, -0.2, -0.22), (1.15, 0.45, -0.2, 0.26), (-1.15, -0.45, 0.25, -0.22),
      (1.15, -0.45, 0.25, 0.26),
    ] {
      set.children.append(
        Thing(leg, .k, k: 0.2).placed(x + (x < 0 ? -0.08 : 0.08), -h / 2 - 0.33, z, a, 0, b))
    }
    let stars = Thing(.disc(around: 24), .k, star: true, behind: true)
    stars.spots = (0..<620).map { n in
      let i = Double(n)
      let z = -1.5 - 46 * pow(Curve.chance(i, 1), 1.3)
      let near = 0.7 - z * 0.36
      let r = Float(0.035 + 0.05 * Curve.chance(i, 4) - z * 0.0035)
      return (
        [
          Float((Curve.chance(i, 2) - 0.5) * 2.6 * near),
          Float((Curve.chance(i, 3) - 0.5) * 3.4 * near), Float(z),
        ],
        [r, r, 1]
      )
    }
    planet.children = [
      Thing(.ball(0.95, around: 44, rows: 30), .a, bias: -0.18, k: 1.15, behind: true),
      Thing(.ring(1.32, 1.72, around: 70), .l, k: 0.35, behind: true).placed(
        0, 0, 0, 1.28, 0.18, 0),
      Thing(.ball(0.2, around: 20, rows: 14), .b, bias: -0.1, behind: true).placed(2.2, 0.5, 0.4),
    ]
    planet.size = SIMD3(repeating: 0.52)
    (planet.at, planet.turned) = ([0, 0, -1.5], [0.12, 0, 0.3])
    space.children = [
      Thing(.ball(120, around: 24, rows: 16), .k, k: 0, behind: true, kind: .sky), stars, planet,
    ]
    scene.children = [set, space]
  }

  /// The universe stays behind the glass, however the set is turned.
  func turns(_ yaw: Double, tilt: Double = 0, roll: Double = 0, y: Double = 0) {
    set.turned = [tilt, yaw, roll]
    set.at.y = y
    space.turned = set.turned
    space.at = [
      cos(yaw) * Self.middle + sin(yaw) * Self.glass, y,
      -sin(yaw) * Self.middle + cos(yaw) * Self.glass,
    ]
  }

  /// One moment of the opening, `ms` since moi was started.
  func film(_ ms: Double, night: Bool) -> Pressing {
    func seg(_ a: Double, _ b: Double) -> Double { Curve.part(ms, a, b) }
    let fall = seg(0, 340)
    let land = seg(340, 900)
    let hit = land > 0 && land < 1 ? Curve.settle(land, turns: 2.2, damp: 5.5) : 0
    let face = Curve.both(seg(620, 1120))
    let yaw = 0.46 * (1 - face) - 1.1 * (1 - fall)
    turns(
      yaw, tilt: 0.05 * (1 - face), roll: 0.5 * (1 - fall) - 0.05 * hit,
      y: 5.4 * (1 - fall * fall) - 0.12 * hit)
    set.size = [1 + 0.05 * hit, 1 - 0.1 * hit, 1]
    let whip = seg(340, 1300)
    for (i, (w, rest)) in whips.enumerated() {
      let swing =
        land > 0 && whip < 1 ? 0.42 * Curve.settle(whip, turns: 4 + Double(i), damp: 4.2) : 0
      w.turned.z = rest + (i == 0 ? 1 : -1) * 0.5 * (1 - fall) + swing
    }
    knob.turned.z = -0.5 - 1.5 * Curve.out(seg(430, 540))
    let all = Curve.both(seg(650, 740))
    let calmer = Curve.both(seg(860, 1120))
    var tube = Pressing.Tube(point: 0, line: 0, all: 0, noise: 0, clear: false)
    if ms >= 520 {
      tube = .init(
        point: Curve.out(seg(520, 570)), line: Curve.out(seg(570, 650)), all: all,
        noise: all >= 0.95 ? 1 - calmer : 0,
        clear: calmer > 0.05)
    }
    planet.at = [1.5 * tan(max(0, yaw)), -1.9 * (1 - Curve.out(seg(900, 1350))), -1.5]
    planet.turned = [0.12, ms / 1500, 0.3]
    // a breath back, then through the glass, past the planet and out among the stars
    let breath = sin(.pi * seg(1080, 1330))
    let z = pow(seg(1240, 2060), 2.1)
    let inside = z > 0.955
    let far = 21 + 1.4 * breath
    let deep = seg(2010, 2600)
    let along = far + (Self.glass - 0.06 - far) * min(1, z / 0.955)
    let eye = SIMD3(
      Self.middle * min(1, z * 1.6) + (inside ? 0.9 * Curve.both(seg(2010, 2300)) : 0),
      inside ? 0.25 * deep : 0,
      inside ? Self.glass - 0.06 - 7.5 * deep : along)
    let p = 74 * (1 - Curve.spring(seg(60, 520), 1.6))
    var made = Pressing(thing: scene, inks: .television(night))
    made.eye = .moved(eye) * .turned([0, 0, inside ? 0.5 * Curve.both(deep) : 0])
    made.light = [0.55, 0.75, 0.8 + 1.5 * face]
    (made.slipA, made.slipB) = (CGPoint(x: p, y: -p * 0.5), CGPoint(x: -p, y: p * 0.3))
    (made.slipL, made.slipDots) = (CGPoint(x: -p * 0.4, y: -p), CGPoint(x: p * 0.25, y: p * 0.8))
    made.pitch = 4.8 + 5 * z
    made.paper = night ? 0x17181F : 0xF5F0E6
    made.open = Curve.both(seg(2080, 2600))
    made.tube = tube
    made.seconds = ms / 1000
    // once the glass is all there is to see, the set is behind us
    made.through = inside || along - Self.glass < 2.4
    return made
  }
}

/// A padlock: a body, a cylinder that turns, a shackle that springs.
final class PadlockModel {
  let all = Thing(), shackle = Thing(), cylinder = Thing()
  init() {
    let bar = Solid.slab(1.86, 0.16, 0.06, 0.06, edge: 0.02)
    cylinder.children = [
      Thing(.cylinder(top: 0.13, bottom: 0.13, height: 0.08, around: 20), .k, bias: 0.95, k: 0)
        .placed(0, 0.07, 0.55, .pi / 2),
      Thing(.slab(0.12, 0.34, 0.08, 0.02, edge: 0.01), .k, bias: 0.95, k: 0).placed(0, -0.1, 0.55),
    ]
    let r = 0.72
    var line: [SIMD2<Double>] = []
    for i in 0..<20 { line.append([-r, Curve.mix(-0.9, 0.42, Double(i) / 20)]) }
    for i in 0...40 {
      let t = Double(i) / 40
      let u = 1 - t
      line.append([
        -r * (u * u * u + 3 * u * u * t) + r * (3 * u * t * t + t * t * t),
        0.42 * (u * u * u + t * t * t) + 1.4 * 3 * u * t,
      ])
    }
    for i in 1...6 { line.append([r, 0.42 * (1 - Double(i) / 6)]) }
    shackle.children = [Thing(.tube(line, 0.18), .b, bias: -0.08).placed(r, 0, 0)]
    shackle.at = [-r, 0.95, 0]
    all.children = [
      Thing(.slab(2.3, 1.95, 0.95, 0.3, edge: 0.14), .a, bias: -0.1, k: 1.1),
      Thing(bar, .b).placed(0, 0.6, 0.48), Thing(bar, .b).placed(0, -0.68, 0.48),
      Thing(.cylinder(top: 0.42, bottom: 0.42, height: 0.1, around: 36), .l, bias: -0.1).placed(
        0, 0, 0.5, .pi / 2),
      cylinder, shackle,
    ]
  }
  struct Stand { var turn = 0.0, up = 0.0, swing = 0.0, dip = 0.0, shake = 0.0, slip = 0.0 }
  func print(_ s: Stand, lean: CGPoint, night: Bool) -> Pressing {
    all.turned = [0.1 + lean.y * 0.12, -0.42 + s.shake + lean.x * 0.25 + s.swing * 0.2, 0]
    all.at.y = -0.72 - s.dip * 0.08 - s.up * 0.45
    shackle.at.y = 0.95 - s.dip * 0.13 + s.up * 0.46
    shackle.turned.y = -s.swing * 1.25
    cylinder.turned.z = s.turn
    var made = Pressing(
      thing: all, degrees: 26, eye: .moved([0, 0, 11.6]), light: [0.35, 0.55, 1], inks: .tool(night)
    )
    let p = s.slip * 60
    (made.slipA, made.slipB) = (CGPoint(x: p, y: -p * 0.4), CGPoint(x: -p * 0.8, y: p * 0.5))
    (made.slipL, made.slipDots) = (CGPoint(x: p * 0.3, y: p), CGPoint(x: -p * 0.2, y: 0))
    made.pitch = 4.8
    return made
  }
}

/// The rubber stamp, its handle towards whoever holds the phone.
final class StampModel {
  let all = Thing()
  init() {
    let profile: [SIMD2<Double>] = [
      [0, 0], [0.42, 0], [0.36, 0.16], [0.19, 0.42], [0.17, 0.72], [0.3, 0.96], [0.47, 1.18],
      [0.5, 1.42], [0.4, 1.64],
      [0.2, 1.76], [0.001, 1.79],
    ]
    all.children = [
      Thing(.slab(3.1, 1.15, 0.5, 0.1, edge: 0.06), .b, bias: -0.06, k: 1.1).placed(0, 0, 0.42),
      Thing(.slab(3.02, 1.07, 0.18, 0.08, edge: 0.02), .k, bias: 0.5).placed(0, 0, 0.09),
      Thing(.slab(1.7, 0.72, 0.16, 0.12, edge: 0.05), .l, bias: -0.05).placed(0, 0, 0.74),
      Thing(.turned(Self.curve(profile, 40), around: 32, smooth: true), .a, bias: -0.06, k: 1.1)
        .placed(0, 0, 0.8, .pi / 2),
    ]
  }
  /// A smooth line through these points.
  private static func curve(_ p: [SIMD2<Double>], _ n: Int) -> [SIMD2<Double>] {
    (0...n).map { i in
      let t = Double(i) / Double(n) * Double(p.count - 1)
      let k = min(p.count - 2, Int(t))
      let u = t - Double(k)
      let (a, b, c, d) = (p[max(0, k - 1)], p[k], p[k + 1], p[min(p.count - 1, k + 2)])
      let v0 = (c - a) * 0.5
      let v1 = (d - b) * 0.5
      let first = (b * 2 - c * 2 + v0 + v1) * (u * u * u)
      let second = (c * 3 - b * 3 - v0 * 2 - v1) * (u * u)
      return first + second + v0 * u + b
    }
  }
  /// It hangs `height` over (x, y) of a screen of this size; 0 is on the paper. `width` is the mark's.
  func print(
    height h: Double, x: Double, y: Double, width: Double, screen: CGSize,
    turned: SIMD3<Double> = .zero,
    squash: Double = 1, dry: Bool = false, night: Bool
  ) -> Pressing {
    let unit = screen.height / (2 * 14 * tan(.pi / 12))
    let s = width / unit / 3.1
    let near = min(1, h * 2.4)
    all.size = [s, s, s * squash]
    all.at = [
      (x - screen.width / 2) / unit + 0.35 * h, (screen.height / 2 - y) / unit - 0.5 * h, 6.4 * h,
    ]
    all.turned = [-0.42 * near + turned.x, 0.4 * near + turned.y, -0.12 + 0.3 * h + turned.z]
    var inks = PressInks.tool(night)
    if dry { (inks.a, inks.b, inks.l) = (0x8488B0, 0x5A5E86, 0xC9CAE0) }
    var made = Pressing(
      thing: all, degrees: 30, eye: .moved([0, 0, 14]), light: [0.4, 0.6, 1], inks: inks)
    made.pitch = 4.4
    return made
  }
}

/// A metric opened: a field of pins, a row for each day, a pin for each reading.
final class PinsModel {
  static let across = 14
  let all = Thing(), pins: Thing, heads: Thing
  let days: Int
  init(days: Int = 7) {
    self.days = days
    pins = Thing(
      .turned([[0, 0], [0.4, 0], [0.4, 1], [0, 1]], around: 18, smooth: false), .a, bias: -0.2,
      k: 1.15)
    heads = Thing(
      .cylinder(top: 0.4, bottom: 0.4, height: 0.12, around: 18), .l, bias: -0.25, k: 0.4)
    (pins.spotsMove, heads.spotsMove) = (true, true)
    all.children = [
      pins, heads,
      Thing(.box(Double(Self.across) + 1, 0.3, Double(days) * 1.25 + 1), .k, k: 0.3).placed(
        0, -0.16, 0),
    ]
  }
  func print(turn: Double, cool: Bool, night: Bool, height: (Int, Int) -> Double) -> Pressing {
    var stands: [(SIMD3<Float>, SIMD3<Float>)] = []
    var tops: [(SIMD3<Float>, SIMD3<Float>)] = []
    for j in 0..<days {
      for i in 0..<Self.across {
        let h = Float(max(0.08, height(i, j)))
        let x = Float(i) - Float(Self.across - 1) / 2
        let z = (Float(j) - Float(days - 1) / 2) * 1.25
        stands.append(([x, 0, z], [1, h, 1]))
        tops.append(([x, h + 0.05, z], [1, 1, 1]))
      }
    }
    pins.spots = stands.map { (at: $0.0, size: $0.1) }
    heads.spots = tops.map { (at: $0.0, size: $0.1) }
    all.turned.y = turn
    var inks = PressInks.tool(night)
    inks.k = night ? 0x2C3052 : 0xD5D8EC
    if cool { inks.a = night ? 0x7E8FE8 : 0x8FA0EA }
    var made = Pressing(
      thing: all, degrees: 30, eye: .looks(from: [0, 27, 35], to: [0, 0.9, 0.4]),
      light: [0.25, 0.7, 1], inks: inks)
    made.pitch = 4.2
    return made
  }
}
