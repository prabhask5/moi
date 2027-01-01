import SwiftUI

/// A graph is a print too: its dots stand still, and the value goes through them. 97 readings from 0 to 1, the last
/// one now; nil where nobody measured. Nil instead of them: they are on their way.
struct DotGraph: View {
  enum Kind { case warm, cool }
  let values: [Double?]?
  var kind = Kind.warm
  /// Where a finger is, 0 to 1. Nil: none.
  @Binding var finger: Double?
  /// Another one (another range) turns the whole curve; else a reading moves it one step.
  var range: AnyHashable

  @State private var course = Course()
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var scale
  @Environment(\.accessibilityReduceMotion) private var still
  /// The page goes under a finger: then it has every frame, and the curve waits where it is.
  @Environment(\.scrolls) private var scrolls

  init(
    _ values: [Double?]?, kind: Kind = .warm, finger: Binding<Double?> = .constant(nil),
    range: AnyHashable = 0
  ) {
    (self.values, self.kind, self.range) = (values, kind, range)
    _finger = finger
  }

  var body: some View {
    GeometryReader { box in
      TimelineView(.animation(paused: !course.moves || still || scrolls)) { time in
        let m = course.at(still ? .distantFuture : time.date)
        let night = scheme == .dark
        let under =
          kind == .warm
          ? Riso.rose.color(night)
          : night ? Riso.soft.color(night) : Color(cgColor: UIColor.of(0xC5CEF6).cgColor)
        Rectangle().colorEffect(
          ShaderLibrary.graphDots(
            .float2(box.size), .float(m.ms), .float(m.dev), .float(m.puff), .float(finger ?? -1),
            .float(scale), .floatArray(m.values), .color(under.opacity(night ? 0.5 : 0.62)),
            .color((kind == .warm ? Riso.pink : .soft).color(night)),
            .color((night ? Riso.white : .blue).color(night))))
      }
    }
    .contentShape(Rectangle())
    .gesture(Reads(finger: $finger))
    .onChange(of: Input(values: values, range: range), initial: true) { was, now in
      course.takes(now.values, turned: was.range != now.range)
    }
    .task(id: course.stops) {
      // it is drawn only while something of it changes
      guard let stops = course.stops else { return }
      try? await Task.sleep(for: .seconds(max(0, stops.timeIntervalSinceNow) + 0.05))
      if !Task.isCancelled { course.rests() }
    }
  }

  private struct Input: Equatable {
    var values: [Double?]?
    var range: AnyHashable
  }
}

/// A finger that goes along reads; one that goes up or down scrolls the page.
private struct Reads: UIGestureRecognizerRepresentable {
  @Binding var finger: Double?
  func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }
  func makeUIGestureRecognizer(context: Context) -> UILongPressGestureRecognizer {
    let g = UILongPressGestureRecognizer()
    g.minimumPressDuration = 0.12
    g.allowableMovement = 12
    return g
  }
  func handleUIGestureRecognizerAction(_ g: UILongPressGestureRecognizer, context: Context) {
    guard let view = g.view, g.state == .began || g.state == .changed else {
      finger = nil
      context.coordinator.last = -1
      return
    }
    let at = Curve.clamp(context.converter.localLocation.x / max(1, view.bounds.width))
    let n = Int((at * 96).rounded())
    if n / 4 != context.coordinator.last { Feel.play(.tick, .paper) }
    context.coordinator.last = n / 4
    finger = at
  }
  final class Coordinator { var last = -1 }
}

/// What a graph goes through, from the time alone.
private struct Course {
  struct Moment { var values: [Float], ms: Double, dev: Double, puff: Double }
  private var to: [Double?]?, from: [Double?]?
  private var born: Date?, moved = Date.distantPast, swells: Date?
  private var takes = 0.6, sweeps = false
  private var resting = false

  var moves: Bool { !resting }
  /// When nothing of it changes any more. Nil: it goes on.
  var stops: Date? {
    guard to != nil else { return nil }
    return [
      born.map { $0 + 1.5 }, from.map { _ in moved + takes }, swells.map { $0 + 1 },
    ].compactMap(\.self).max() ?? .now
  }
  mutating func rests() {
    guard to != nil else { return }
    (born, from, swells, resting) = (nil, nil, nil, true)
  }

  mutating func takes(_ next: [Double?]?, turned: Bool) {
    let now = Date.now
    resting = false
    guard let next else {
      // another range is asked for: what is there stays, until the other comes
      if to == nil { born = nil }
      return
    }
    guard let was = to, was.count == next.count else {
      (to, from, born) = (next, nil, now)
      return
    }
    guard was != next else { return }
    let stood = blended(now) ?? was
    let jump = abs(((next.last ?? nil) ?? 0) - ((was.last ?? nil) ?? 0)) > 0.18
    (from, to, moved, sweeps) = (stood, next, now, turned)
    takes = turned ? 0.76 : jump ? 0.9 : 0.6
    if jump && !turned { swells = now + 0.2 }
  }

  private func blended(_ now: Date) -> [Double?]? {
    guard let to, let from else { return to }
    let t = Curve.clamp(now.timeIntervalSince(moved) / takes)
    guard t < 1, from.count == to.count else { return to }
    return to.indices.map { i in
      guard let a = from[i], let b = to[i] else { return to[i] }
      let e = sweeps ? Curve.both(t * 1.7 - Double(i) / Double(to.count - 1) * 0.7) : Curve.both(t)
      return Curve.mix(a, b, e)
    }
  }

  func at(_ now: Date) -> Moment {
    let ms = (now == .distantFuture ? 0 : now.timeIntervalSinceReferenceDate * 1000)
      .truncatingRemainder(dividingBy: 1_000_000)
    guard to != nil else { return Moment(values: [-1, -1], ms: ms, dev: 0, puff: -1) }
    let dev = born.map { Curve.clamp(now.timeIntervalSince($0) / 1.5) } ?? 1
    let puff = swells.map { now.timeIntervalSince($0) } ?? -1
    return Moment(
      values: (blended(now) ?? []).map { Float($0.map(Curve.clamp) ?? -1) }, ms: ms, dev: dev,
      puff: puff > 0 && puff < 1 ? puff : -1)
  }
}

// MARK: - dots that say how far something is

/// A row of dots, each as large as `radius` says for it.
private struct Dots: View, Animatable {
  var value: Double
  let count: Int
  var pitch = 9.0
  let dot: @Sendable (Int, Double) -> (radius: Double, color: Color)
  var animatableData: Double {
    get { value }
    set { value = newValue }
  }
  var body: some View {
    // (it may be drawn on any thread)
    Canvas { @Sendable [value, count, pitch, dot] c, size in
      let unit = size.width / (Double(count) * pitch)
      for i in 0..<count {
        let (r, color) = dot(i, value)
        let x = (Double(i) + 0.5) * pitch * unit
        let k = r * unit
        c.fill(
          Path(ellipseIn: CGRect(x: x - k, y: size.height / 2 - k, width: 2 * k, height: 2 * k)),
          with: .color(color))
      }
    }
    .aspectRatio(Double(count) * pitch / 9, contentMode: .fit)
    .accessibilityHidden(true)
  }
}

/// How far something really is, 0 to 1.
struct DotMeter: View {
  let value: Double
  var count = 38
  @State private var there = false
  @Environment(\.accessibilityReduceMotion) private var still
  init(_ value: Double, count: Int = 38) { (self.value, self.count) = (value, count) }
  var body: some View {
    Dots(value: there || still ? value : 0, count: count, pitch: 8) { [count] i, v in
      (3.6 * (0.22 + 0.78 * Curve.clamp(v * Double(count) - Double(i))), Ink.text)
    }
    .animation(.timingCurve(0.2, 1.3, 0.3, 1, duration: 0.45), value: value)
    .onAppear { withAnimation(.easeOut(duration: 0.56).delay(0.16)) { there = true } }
  }
}

/// Time left: the dots that are left, the one that is going in pink, specks where the others were.
struct TimeLeftDots: View {
  let value: Double
  var count = 40
  @State private var there = false
  @Environment(\.accessibilityReduceMotion) private var still
  init(_ value: Double, count: Int = 40) { (self.value, self.count) = (value, count) }
  var body: some View {
    Dots(value: there || still ? value : 0, count: count) { [count] i, v in
      let k = Curve.clamp(v) * Double(count) - Double(i)
      let q = Curve.clamp(k)
      return (0.9 + 3.1 * q, q > 0 && k <= 1 ? Ink.pink : Ink.text)
    }
    .animation(.linear(duration: 0.4), value: value)
    .onAppear { withAnimation(.easeOut(duration: 0.56).delay(0.16)) { there = true } }
  }
}

/// Something is on its way for about so long: the dots fill in that time, and swell on where it takes longer.
struct ComingDots: View {
  let seconds: Double
  let since: Date
  @Environment(\.accessibilityReduceMotion) private var still
  init(seconds: Double, since: Date) { (self.seconds, self.since) = (seconds, since) }
  var body: some View {
    TimelineView(.animation(minimumInterval: still ? 0.5 : 1 / 60)) { time in
      let gone = time.date.timeIntervalSince(since)
      Dots(value: gone, count: 40) { [seconds, still] i, gone in
        let own = gone - Double(i) * seconds / 40
        var k = 0.22 + 0.78 * Curve.spring(Curve.clamp(own / 0.5))
        if own <= 0 { k = 0.22 }
        let after = gone - seconds - 0.5 - Double(i) * 0.04
        if after > 0, !still {
          let t = (after / 1.6).truncatingRemainder(dividingBy: 1)
          if t < 0.6 { k *= 1 - 0.55 * sin(t / 0.6 * .pi) }
        }
        return (4 * k, i % 3 == 2 ? Ink.pink : Ink.text)
      }
    }
  }
}

/// Three dots, where a button's words were. They take the colour that is set around them.
struct WaitingDots: View {
  @Environment(\.accessibilityReduceMotion) private var still
  private static let sizes = [[12.0, 7, 5], [5, 12, 7], [7, 5, 12]]
  var body: some View {
    TimelineView(.animation(minimumInterval: 1 / 60)) { time in
      let t = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1)
      let k = Int(t * 3) % 3
      let part = t * 3 - Double(Int(t * 3))
      HStack(spacing: 5) {
        ForEach(0..<3, id: \.self) { i in
          let size = still ? 7 : Curve.mix(Self.sizes[k][i], Self.sizes[(k + 1) % 3][i], part)
          Circle().frame(width: size, height: size).frame(width: 12, height: 12)
        }
      }
      .opacity(still ? 0.7 + 0.3 * cos(t * 2 * .pi) : 1)
    }
    .accessibilityLabel("At work")
  }
}

/// The even dots of something that is not there yet; a light runs through them.
struct DotField: View {
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var scale
  @Environment(\.accessibilityReduceMotion) private var still
  init() {}
  var body: some View {
    GeometryReader { box in
      TimelineView(.animation(minimumInterval: 1 / 60, paused: still)) { time in
        let ms = (time.date.timeIntervalSinceReferenceDate * 1000).truncatingRemainder(
          dividingBy: 1_800_000)
        Rectangle().colorEffect(
          ShaderLibrary.evenDots(
            .float2(box.size), .float(still ? 0 : ms), .float(scale),
            .color(Riso.soft.color(scheme == .dark))))
      }
    }
    .clipShape(.rect(cornerRadius: 10))
    .accessibilityHidden(true)
  }
}

/// The last 24 hours, the oldest first: 1 up, 0 down at some moment (a cross), nil where nobody looked.
struct DayDots: View {
  let hours: [Int?]
  @State private var there = false
  @Environment(\.accessibilityReduceMotion) private var still
  init(_ hours: [Int?]) { self.hours = hours }
  var body: some View {
    Hours(hours: hours, part: there || still ? 1 : 0)
      .onAppear { withAnimation(.linear(duration: 0.7).delay(0.16)) { there = true } }
      .aspectRatio(Double(max(1, hours.count)), contentMode: .fit)
      .accessibilityElement()
      .accessibilityLabel(words)
  }
  private var words: String {
    let bad = hours.count { $0 == 0 }
    return bad == 0
      ? "Up in every hour it was watched"
      : "Down in \(bad) \(bad == 1 ? "hour" : "hours") of the last 24"
  }
}

/// The dots of a day fill one after another, `part` of them so far.
private struct Hours: View, Animatable {
  let hours: [Int?]
  var part: Double
  var animatableData: Double {
    get { part }
    set { part = newValue }
  }
  var body: some View {
    Canvas { @Sendable [hours, part] c, size in
      let unit = size.width / (Double(max(1, hours.count)) * 13)
      for (i, hour) in hours.enumerated() {
        let own = Curve.spring(Curve.clamp(part * Double(hours.count + 8) / 8 - Double(i) / 8))
        let x = (Double(i) + 0.5) * 13 * unit
        let y = size.height / 2
        if hour == 0 {
          let k = 4 * unit * own
          var cross = Path()
          cross.move(to: CGPoint(x: x - k, y: y - k))
          cross.addLine(to: CGPoint(x: x + k, y: y + k))
          cross.move(to: CGPoint(x: x + k, y: y - k))
          cross.addLine(to: CGPoint(x: x - k, y: y + k))
          c.stroke(
            cross, with: .color(Ink.bad),
            style: .init(lineWidth: 3.2 * unit * max(0, min(1, own)), lineCap: .round))
        } else {
          let k = max(0, (hour == nil ? 1.3 : 4.9) * unit * own)
          c.fill(
            Path(ellipseIn: CGRect(x: x - k, y: y - k, width: 2 * k, height: 2 * k)),
            with: .color(hour == nil ? Ink.quiet : Ink.up))
        }
      }
    }
  }
}

/// Only the digits that changed roll: up when it grew, down when it fell.
struct DigitRoll: View {
  let text: String
  var value: Double?
  init(_ text: String, value: Double? = nil) { (self.text, self.value) = (text, value) }
  var body: some View {
    Text(text)
      .monospacedDigit()
      .contentTransition(value.map { .numericText(value: $0) } ?? .numericText())
      .animation(.spring(response: 0.36, dampingFraction: 0.8), value: text)
  }
}

/// The server is slow: a drum of prints, turned by hand, one print and one stop.
struct PrintDrum: View {
  @State private var began = Date.now
  @State private var heard = 0
  @Environment(\.accessibilityReduceMotion) private var still
  private static let prints: [Print] = [
    .init(.phone, .a), .init(.envelope, .b), .init(.bulb, .c), .init(.key, .d),
    .init(.computer, .h),
    .init(.bell, .b), .init(.tag, .a), .init(.loupe, .g), .init(.ticket, .d), .init(.door, .c),
  ]
  init() {}
  var body: some View {
    TimelineView(.animation(paused: still)) { time in
      let s = still ? 0 : max(0, time.date.timeIntervalSince(began))
      let n = (s / 1.02).rounded(.down)
      let turned = n + Curve.spring(Curve.clamp((s - n * 1.02) / 0.76), 1.5)
      ZStack {
        ForEach(0..<10, id: \.self) { i in
          let angle = (Double(i) * 36 - turned * 36).remainder(dividingBy: 360)
          if abs(angle) < 90 {
            PrintView(Self.prints[i], height: 174, touch: false, heard: false)
              .frame(width: 174)
              .clipShape(.rect(cornerRadius: 14, style: .continuous))
              .modifier(OnDrum(angle: angle))
              .zIndex(cos(angle * .pi / 180))
          }
        }
      }
      .onChange(of: Int(n)) { _, _ in if !still { Feel.play(.tick, .paper) } }
    }
    .frame(width: 174, height: 560)
    .accessibilityElement()
    .accessibilityLabel("The server is slow. moi waits for it.")
  }

  /// On the outside of a drum with a radius of 268, seen from 900 in front of it.
  private struct OnDrum: GeometryEffect {
    let angle: Double
    nonisolated func effectValue(size: CGSize) -> ProjectionTransform {
      let a = angle * .pi / 180
      var t = CATransform3DMakeTranslation(-size.width / 2, -size.height / 2, 268)
      t = CATransform3DConcat(t, CATransform3DMakeRotation(a, 1, 0, 0))
      t = CATransform3DConcat(t, CATransform3DMakeTranslation(0, 0, -268))
      var eye = CATransform3DIdentity
      eye.m34 = -1 / 900
      t = CATransform3DConcat(t, eye)
      t = CATransform3DConcat(t, CATransform3DMakeTranslation(size.width / 2, size.height / 2, 0))
      return ProjectionTransform(t)
    }
  }
}
