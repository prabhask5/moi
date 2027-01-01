import QuartzCore
import SwiftUI
import UIKit

/// The rubber stamp of an approval. The page holds one; `.stampOver` draws it over the whole screen, and a `StampMark`
/// that has the same one is where it falls.
@Observable
final class StampTool {
  fileprivate enum Does {
    case hangs
    case leaves(from: Double)
    /// `from`: how high it hung, where it did.
    case falls(at: CGRect, dry: Bool, from: Double?)
  }
  fileprivate struct Act {
    var does: Does
    var from: Double
    /// The height it goes to, and from where and when.
    var to = 0.8, was = 1.5, turned = 0.0
    var wrong = -1.0
  }
  fileprivate var act: Act?
  /// Where the mark is on the screen.
  @ObservationIgnored fileprivate var place: CGRect?
  /// When it touched the paper. Nil: it has not.
  fileprivate(set) var hit: Date?
  /// Grows with each time it lands: a cue for the prints of the page.
  private(set) var landed = 0
  /// Whether the mark shall not be there yet.
  private(set) var waits = false
  @ObservationIgnored private let model = StampModel()

  init() {}

  /// How many digits are there: each brings it lower.
  var digits = 0 {
    didSet {
      guard digits != oldValue, case .hangs = act?.does else { return }
      goes(to: 0.8 - 0.07 * Double(digits))
      if digits > oldValue { Feel.play(.rise) }
    }
  }
  fileprivate var still: Bool { UIAccessibility.isReduceMotionEnabled }

  /// It comes, and hangs over the page while the passcode is typed.
  func hangs() {
    guard !still, Press.shared != nil else { return }
    (digits, hit) = (0, nil)
    let now = CACurrentMediaTime()
    act = Act(does: .hangs, from: now, turned: now)
  }
  func wrong() {
    digits = 0
    act?.wrong = CACurrentMediaTime()
  }
  /// Called off: it leaves, and nothing was done.
  func goes() {
    guard let now = act, case .hangs = now.does else { return }
    act = Act(does: .leaves(from: height(now, CACurrentMediaTime())), from: CACurrentMediaTime())
    ends(after: 0.28)
  }
  /// It falls on the mark of the page that is there. Returns when it has touched the paper, or when the page is gone.
  func falls(dry: Bool = false) async {
    (waits, hit) = (true, nil)
    defer { waits = false }
    guard !still, Press.shared != nil else { return lands(dry) }
    // the mark's page may be on its way
    for _ in 0..<40 where place == nil { try? await Task.sleep(for: .milliseconds(16)) }
    guard let place else {
      act = nil
      return lands(dry)
    }
    let now = CACurrentMediaTime()
    var hung: Double?
    if let act, case .hangs = act.does { hung = height(act, now) }
    act = Act(does: .falls(at: place, dry: dry, from: hung), from: now)
    try? await Task.sleep(for: .milliseconds(330))
    // somebody went on meanwhile: it is not for the page that is there now
    guard self.place != nil, act != nil else {
      act = nil
      return
    }
    lands(dry)
    ends(after: 0.87)
  }
  /// The page is left: the stamp goes with it, in the same moment.
  func gone() { (act, place, waits) = (nil, nil, false) }

  private func lands(_ dry: Bool) {
    hit = .now
    landed += 1
    dry ? Feel.play(.thud, .dry) : Feel.play(.stamp, .stamp)
  }
  private func ends(after seconds: Double) {
    let mine = act?.from
    Task {
      try? await Task.sleep(for: .seconds(seconds))
      if act?.from == mine { act = nil }
    }
  }
  private func goes(to: Double) {
    guard var now = act else { return }
    let t = CACurrentMediaTime()
    (now.was, now.turned, now.to) = (height(now, t), t, to)
    act = now
  }
  private func height(_ a: Act, _ now: Double) -> Double {
    a.to + (a.was - a.to) * exp(-10.46 * (now - a.turned))
  }

  fileprivate func picture(_ screen: CGSize, night: Bool) -> Pressing? {
    guard let act else { return nil }
    let now = CACurrentMediaTime()
    let ms = (now - act.from) * 1000
    switch act.does {
    case .hangs:
      let shaken = now - act.wrong
      return model.print(
        height: height(act, now), x: screen.width / 2, y: screen.height * 0.286, width: 200,
        screen: screen,
        turned: [
          0.03 * sin(now / 0.9), 0,
          act.wrong > 0 ? 0.5 * sin(shaken / 0.06) * exp(-6.3 * shaken) : 0,
        ], night: night)
    case .leaves(let from):
      let t = ms / 260
      return model.print(
        height: from + 2.4 * t, x: screen.width / 2, y: screen.height * 0.286 - 300 * t, width: 200,
        screen: screen,
        night: night)
    case .falls(let first, let dry, let hung):
      // (the page may still be on its way to its top)
      let place = self.place ?? first
      let (x, y, wide) = (place.midX, place.midY, dry ? 238.0 : 292)
      func at(
        _ h: Double, _ x: Double, _ y: Double, width: Double? = nil, roll: Double = 0,
        squash: Double = 1
      ) -> Pressing {
        let width = width ?? wide
        return model.print(
          height: h, x: x, y: y, width: width, screen: screen, turned: [0, 0, roll], squash: squash,
          dry: dry, night: night)
      }
      if ms < 170 {
        // from where it hung, as large as it was there, and never from one place to another at once
        let h = 0.5 + 0.16 * sin(ms / 170 * .pi / 2)
        let k = Curve.out(ms / 170)
        guard let hung else { return at(Curve.mix(1.5, h, k), x, y) }
        return at(
          Curve.mix(hung, h, k), Curve.mix(screen.width / 2, x, k),
          Curve.mix(screen.height * 0.286, y, k), width: Curve.mix(200, wide, k))
      }
      if ms < 330 { return at(0.66 * (1 - pow((ms - 170) / 160, 2.4)), x, y) }
      if ms < 500 { return at(0, x, y, squash: 1 - 0.16 * sin((ms - 330) / 170 * .pi)) }
      let u = pow(min(1, (ms - 500) / 680), 1.7)
      return at(1.25 * u, x + 40 * u, y + 560 * u, roll: 0.5 * u)
    }
  }
}

extension View {
  /// Over everything else of the app: the tool itself. It takes no touch.
  func stampOver(_ stamp: StampTool) -> some View { overlay { StampStage(stamp: stamp) } }
  /// The page gives way when the stamp lands on it.
  func givesWay(to stamp: StampTool) -> some View { modifier(GivesWay(landed: stamp.landed)) }
}

private struct StampStage: View {
  let stamp: StampTool
  @Environment(\.colorScheme) private var scheme
  var body: some View {
    GeometryReader { box in
      if stamp.act != nil {
        let night = scheme == .dark
        let size = box.size
        PressView { _ in stamp.picture(size, night: night) }
      }
    }
    .ignoresSafeArea()
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }
}

private struct GivesWay: ViewModifier {
  let landed: Int
  @State private var t = 1.0
  @Environment(\.accessibilityReduceMotion) private var still
  func body(content: Content) -> some View {
    content
      .modifier(Blow(t: t))
      .onChange(of: landed) { _, _ in
        guard !still else { return }
        t = 0
        withAnimation(.linear(duration: 0.52)) { t = 1 }
      }
  }
  private struct Blow: GeometryEffect {
    var t: Double
    var animatableData: Double {
      get { t }
      set { t = newValue }
    }
    nonisolated func effectValue(size: CGSize) -> ProjectionTransform {
      let z = Curve.settle(t, turns: 2.6, damp: 6.5)
      let k = 1 - 0.012 * z
      return ProjectionTransform(
        CGAffineTransform(translationX: size.width / 2, y: size.height / 2 + 9 * z).scaledBy(
          x: k, y: k
        )
        .translatedBy(x: -size.width / 2, y: -size.height / 2))
    }
  }
}

/// The mark the stamp leaves. With a `StampTool` it is where that one falls, and is not there before.
struct StampMark: View {
  typealias Kind = Word
  enum Word: String {
    case approved = "APPROVED"
    case denied = "DENIED"
  }
  let word: Word
  let line: String
  var stamp: StampTool?
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var scale
  @State private var drying = false

  init(_ word: Word, line: String, stamp: StampTool? = nil) {
    (self.word, self.line, self.stamp) = (word, line, stamp)
  }

  private var size: CGSize { CGSize(width: word == .approved ? 292 : 238, height: 106) }

  var body: some View {
    let night = scheme == .dark
    TimelineView(.animation(paused: !drying)) { time in
      let wet = stamp?.hit.map { 1 - Curve.out(time.date.timeIntervalSince($0) / 1.1) } ?? 0
      Rectangle().colorEffect(
        ShaderLibrary.stampInk(
          .float2(size), .float(drying ? wet : 0), .float(word == .denied ? 1 : 0), .float(scale),
          .color(Riso.pink.color(night)), .color((night ? Riso.white : .blue).color(night)),
          .image(Self.plate(word, size))))
    }
    .frame(width: size.width, height: size.height)
    .overlay(alignment: .top) {
      Text(line).font(.system(size: 12, weight: .bold)).tracking(1.7).foregroundStyle(
        (night ? Riso.white : .blue).color(night)
      )
      .fixedSize().padding(.top, 73)
    }
    .rotationEffect(.degrees(-7))
    .opacity(stamp?.waits == true && stamp?.hit == nil ? 0 : 1)
    .onGeometryChange(for: CGRect.self) {
      $0.frame(in: .global)
    } action: {
      stamp?.place = $0
    }
    .onChange(of: stamp?.landed) { _, _ in
      drying = true
      Task {
        try? await Task.sleep(for: .seconds(1.15))
        drying = false
      }
    }
    .onDisappear { stamp?.gone() }
    .accessibilityElement()
    .accessibilityLabel("\(word == .approved ? "Approved" : "Denied"), \(line)")
  }

  private static var plates: [Word: Image] = [:]
  /// What of the stamp takes ink: the frame and the word.
  private static func plate(_ word: Word, _ size: CGSize) -> Image {
    if let it = plates[word] { return it }
    let how = UIGraphicsImageRendererFormat()
    (how.scale, how.opaque) = (3, true)
    let made = UIGraphicsImageRenderer(size: size, format: how).image { c in
      UIColor.black.setFill()
      c.fill(CGRect(origin: .zero, size: size))
      UIColor.white.setStroke()
      let frame = UIBezierPath(
        roundedRect: CGRect(x: 7, y: 7, width: size.width - 14, height: size.height - 14),
        cornerRadius: 9)
      frame.lineWidth = 6.5
      frame.stroke()
      let base = UIFont.systemFont(ofSize: 37, weight: .heavy)
      let font =
        base.fontDescriptor.withDesign(.serif).map { UIFont(descriptor: $0, size: 37) } ?? base
      let text = NSAttributedString(
        string: word.rawValue,
        attributes: [
          .font: font, .kern: 3.4, .foregroundColor: UIColor.white, .strokeColor: UIColor.white,
          .strokeWidth: -2.7,
        ])
      let wide = text.size().width - 3.4
      text.draw(at: CGPoint(x: (size.width - wide) / 2, y: size.height * 0.585 - font.ascender))
    }
    let image = Image(uiImage: made)
    plates[word] = image
    return image
  }
}
