import QuartzCore
import SwiftUI

/// What the padlock of the lock does.
@Observable
final class LockMotion {
  @ObservationIgnored private var came = CACurrentMediaTime()
  @ObservationIgnored private var was = 0.0
  @ObservationIgnored private var turned = 0.0
  @ObservationIgnored private var dipped = -9.0
  @ObservationIgnored private var refusedAt = -9.0
  @ObservationIgnored private var looksFrom: Double?
  fileprivate private(set) var opened: Double?
  @ObservationIgnored fileprivate let model = PadlockModel()
  /// The lock has gone through: it is large and clear.
  fileprivate(set) var through = false

  init() {}

  /// Each digit turns the cylinder a notch and loads the shackle.
  var digits = 0 {
    willSet {
      let now = CACurrentMediaTime()
      was = turn(now)
      turned = now
      if newValue > digits { dipped = now }
    }
  }
  /// Face ID looks: the padlock looks round.
  var looks = false {
    didSet {
      guard looks != oldValue else { return }
      let now = CACurrentMediaTime()
      (was, turned) = (looksFrom.map { -0.55 * sin((now - $0) * 5.2) } ?? turn(now), now)
      looksFrom = looks ? now : nil
    }
  }
  /// Not that one: it is rattled, and holds.
  func refused() {
    (looks, digits) = (false, 0)
    refusedAt = CACurrentMediaTime()
    Feel.play(.error, .no)
  }
  /// The cylinder turns home, the shackle springs, and what is behind comes through it. Returns when the page may come.
  func opens() async {
    looks = false
    let now = CACurrentMediaTime()
    opened = now
    try? await Task.sleep(for: .milliseconds(160))
    Feel.play(.success, .open)
    try? await Task.sleep(for: .milliseconds(420))
    through = true
  }
  /// As it was at first, for the next time.
  func locks() {
    (opened, through, came) = (nil, false, CACurrentMediaTime())
    (looks, digits) = (false, 0)
    was = 0
  }

  private func turn(_ now: Double) -> Double {
    let to = -Double.pi / 3 * Double(digits)
    return to + (was - to) * exp(-16.5 * (now - turned))
  }
  fileprivate func picture(still: Bool, night: Bool) -> Pressing {
    let now = CACurrentMediaTime()
    var s = PadlockModel.Stand()
    s.turn = turn(now)
    if let looksFrom, !still {
      let t = now - looksFrom
      (s.turn, s.shake) = (-0.55 * sin(t * 5.2), 0.13 * sin(t * 2.6))
    }
    s.dip = exp(-9.05 * (now - dipped))
    s.shake += 0.34 * Curve.settle(Curve.part(now - refusedAt, 0, 0.46), turns: 3, damp: 4)
    s.slip = still ? 0 : 1 - Curve.spring(Curve.part(now - came, 0, 0.62), 1.4)
    if let opened {
      let t = now - opened
      let u = Curve.part(t, 0.16, 0.58)
      let from = s.turn
      s.turn = Curve.mix(from, -2 * .pi, Curve.out(t / 0.3))
      s.dip = u < 0.2 ? u * 5 : max(0, 1 - (u - 0.2) * 5)
      s.up = Curve.spring(max(0, (u - 0.2) / 0.8), 2.4)
      if u < 0.2 { s.up = 0 }
      s.swing = Curve.both((u - 0.45) / 0.55)
    }
    return model.print(s, lean: .zero, night: night)
  }
}

/// The padlock: as wide as the screen, 336 high.
struct Padlock3D: View {
  let lock: LockMotion
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var still
  init(_ lock: LockMotion) { self.lock = lock }
  var body: some View {
    let night = scheme == .dark
    let still = self.still
    PressView { _ in lock.picture(still: still, night: night) }
      .frame(height: 336)
      .scaleEffect(lock.through && !still ? 3.4 : 1)
      .offset(y: lock.through && !still ? 120 : 0)
      .opacity(lock.through ? 0 : 1)
      .animation(.timingCurve(0.5, 0, 0.6, 1, duration: 0.46), value: lock.through)
      .accessibilityHidden(true)
  }
}

/// The television of Connect.
@Observable
final class TelevisionMotion {
  @ObservationIgnored private var was = 1.0
  @ObservationIgnored private var turned = 0.0
  @ObservationIgnored private var hopped = -9.0
  @ObservationIgnored private var dived: Double?
  @ObservationIgnored fileprivate let model = TelevisionModel()
  init() {}

  /// How good the signal is, 0 to 1: the static thins. Half for an address, all of it with a token.
  var signal = 0.0 {
    willSet {
      let now = CACurrentMediaTime()
      (was, turned) = (noise(now), now)
    }
  }
  /// Something was put into it.
  func hops() {
    hopped = CACurrentMediaTime()
    Feel.play(.tap, .tube)
  }
  /// In through the glass, past the planet, and the stars open onto the page. Returns when the page may come; the view
  /// can go 630 ms later.
  func dives() async {
    dived = CACurrentMediaTime()
    Feel.play(.rise, .dive)
    try? await Task.sleep(for: .milliseconds(770))
  }
  private func noise(_ now: Double) -> Double {
    let to = 1 - signal
    let n = to + (was - to) * exp(-3.08 * (now - turned))
    return n < 0.02 ? 0 : n
  }

  fileprivate func picture(still: Bool, night: Bool) -> Pressing {
    let now = CACurrentMediaTime()
    var z = 0.0
    var yaw = 0.46
    var open = 0.0
    var through = false
    var noise = self.noise(now)
    if let dived {
      let t = Curve.clamp((now - dived) / 1.4)
      let k = Curve.both(Curve.part(t, 0.1, 0.6))
      z = k - (t < 0.14 ? sin(t / 0.14 * .pi) * 0.03 : 0)
      yaw *= 1 - min(1, t * 3)
      (noise, through, open) = (0, k > 0.89, max(0, (t - 0.55) / 0.45))
    }
    let q = Curve.part(now - hopped, 0, 0.38)
    let hop = 0.25 * sin(q * .pi) * (1 - q)
    model.turns(yaw, tilt: 0.05, y: 1.9 * (1 - z) + hop)
    let moving = still ? 0 : now
    model.planet.turned = [0.12, moving / 4, 0.3]
    model.planet.at = [1.5 * tan(yaw) * (1 - z), 0, -1.5]
    for (i, (whip, rest)) in model.whips.enumerated() {
      whip.turned.z = rest + sin(moving / (0.26 + Double(i) * 0.06)) * 0.05 * noise
    }
    var made = Pressing(thing: model.scene, inks: .television(night))
    made.eye = .moved([z * TelevisionModel.middle, 0, 21 - z * 20.4])
    made.pitch = 4.6 + 4 * z
    made.open = open
    made.tube = .init(line: 1, all: 1, noise: noise, clear: noise <= 0.94)
    made.seconds = moving.truncatingRemainder(dividingBy: 1000)
    made.through = through
    return made
  }
}

/// Over the whole screen, behind Connect's card. It is clear around the set, so that a page can come under it.
struct Television3D: View {
  let set: TelevisionMotion
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var still
  init(_ set: TelevisionMotion) { self.set = set }
  var body: some View {
    let night = scheme == .dark
    let still = self.still
    PressView { _ in set.picture(still: still, night: night) }
      .ignoresSafeArea()
      .accessibilityHidden(true)
  }
}

/// A metric opened: a row for each day, today in front, 14 readings each, 0 to 1. A finger picks a pin.
struct Pins3D: View {
  let rows: [[Double?]]
  var cool = false
  @Binding var picked: Pin
  struct Pin: Hashable, Sendable {
    var day: Int, reading: Int
  }
  @State private var field: PinsModel?
  @State private var turn = Turn()
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var still

  private final class Turn {
    var was = 0.6, to = 0.24, from = CACurrentMediaTime(), touched = CACurrentMediaTime()
    func at(_ now: Double) -> Double { to + (was - to) * exp(-6.3 * (now - from)) }
    func goes(_ next: Double) {
      let now = CACurrentMediaTime()
      (was, from, to, touched) = (at(now), now, next, now)
    }
  }

  /// What stands at the end of each row.
  var names: [String] = []
  /// How far the finger has turned it.
  @State private var swing = 0.24

  /// Where a row ends on the screen, for a field of such a size that is turned so far.
  nonisolated static func end(of row: Int, of rows: Int, turned: Double, in size: CGSize) -> CGPoint
  {
    let (x, z) = (7.3, (Double(row) - Double(rows - 1) / 2) * 1.25)
    let at = (
      x: x * cos(turned) + z * sin(turned), y: 0.0, z: -x * sin(turned) + z * cos(turned)
    )
    // the eye of `PinsModel`: from (0, 27, 35) to (0, 0.9, 0.4), 30 degrees high
    let (up, back) = (27 - 0.9, 35 - 0.4)
    let long = (up * up + back * back).squareRoot()
    let (s, c) = (up / long, back / long)
    let (dy, dz) = (at.y - 27, at.z - 35)
    let (y, far) = (dy * c - dz * s, -(dy * s + dz * c))
    let f = Double(size.height) / 2 / tan(15 * Double.pi / 180)
    return CGPoint(x: size.width / 2 + at.x / far * f, y: size.height / 2 - y / far * f)
  }

  init(rows: [[Double?]], names: [String] = [], cool: Bool = false, picked: Binding<Pin>) {
    (self.rows, self.names, self.cool) = (rows, names, cool)
    _picked = picked
  }

  var body: some View {
    GeometryReader { box in
      let night = scheme == .dark
      let pin = picked
      let rows = self.rows
      let cool = self.cool
      let still = self.still
      PressView { s in
        guard let field else { return nil }
        let now = CACurrentMediaTime()
        let rests = still || now - turn.touched > 60
        return field.print(turn: still ? turn.to : turn.at(now), cool: cool, night: night) { i, j in
          let v = rows.indices.contains(j) && rows[j].indices.contains(i) ? rows[j][i] ?? 0 : 0
          let grown =
            still
            ? 1 : Curve.spring(Curve.clamp(s * 1.5 - Double(i) * 0.035 - Double(j) * 0.07), 1.6)
          let x = Double(i - pin.reading)
          let y = Double(j - pin.day) * 1.2
          let wave = rests ? 0 : 0.12 * sin(s * 2.4 - Double(13 - i) * 0.6 + Double(j))
          return (0.2 + 9 * max(0, v - 0.22)) * grown + 1.5 * exp(-0.7 * (x * x + y * y)) + wave
        }
      }
      .contentShape(Rectangle())
      .gesture(
        DragGesture(minimumDistance: 0).onChanged { g in
          let x = g.location.x / max(1, box.size.width)
          let y = g.location.y / max(1, box.size.height)
          swing = 0.24 + (x - 0.5) * 0.5
          turn.goes(swing)
          let next = Pin(
            day: max(0, min(rows.count - 1, Int(((y - 0.24) * 11).rounded()))),
            reading: max(0, min(13, Int(((x - 0.08) * 15.4).rounded()))))
          guard next != picked else { return }
          picked = next
          Feel.play(.tick)
        }
      )
      .overlay(alignment: .topLeading) {
        // one under the other, beside the row that comes out furthest: over the pins no name can be read
        let ends = names.indices.map {
          Self.end(of: $0, of: names.count, turned: swing, in: box.size)
        }
        let right = ends.map(\.x).max() ?? 0
        ForEach(Array(names.enumerated()), id: \.offset) { i, name in
          Text(name)
            .foregroundStyle(i == picked.day ? Ink.text : Ink.quiet)
            .fixedSize()
            .alignmentGuide(.top) { $0.height / 2 }
            .offset(x: right + 5, y: ends[i].y)
        }
        .animation(.easeOut(duration: 0.4), value: swing)
        .allowsHitTesting(false)
      }
    }
    .task { if field == nil { field = PinsModel(days: max(1, rows.count)) } }
    .accessibilityHidden(true)
  }
}
