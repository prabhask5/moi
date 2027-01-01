import SwiftUI
import UIKit

/// One print. It moves by itself to whatever it shall show; a `cue` is what it does once.
struct PrintView: View {
  let print: Print
  let height: Double
  var rises = 0.0
  /// How it is laid, as its page comes. `cue` is for what happens later, and waits until it lies.
  var lays: PrintCue?
  var cue: PrintCue?
  /// How far what it waits for is, where that is known: the picture comes out of the dots.
  var done: Double?
  /// Whether a finger presses it. One on a card that leads somewhere leaves the finger to the card.
  var touch = true
  /// Whether it is felt and heard when it lands. In a row one is enough.
  var heard = true

  @State private var pressed = 0
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var still

  init(
    _ print: Print, height: Double, rises: Double = 0, lays: PrintCue? = nil,
    cue: PrintCue? = nil, done: Double? = nil, touch: Bool = true, heard: Bool = true
  ) {
    (self.print, self.height, self.rises, self.lays, self.cue) = (print, height, rises, lays, cue)
    (self.done, self.touch, self.heard) = (done, touch, heard)
  }

  var body: some View {
    let plates = Plates(
      print: print, height: height, rises: rises, lays: lays, cue: cue, pressed: pressed,
      night: scheme == .dark, still: still, heard: heard)
    plates
      .overlay {
        if print.waits {
          WaitingPrint(print: print, height: height, rises: rises, done: done, still: still)
            .transition(.opacity.animation(.easeOut(duration: 0.25)))
        } else if let cue, cue.move == .swells, !still, print.inks != .ghost {
          Swell(print: print, height: height, rises: rises, delay: cue.delay).id(cue.id)
        }
      }
      .frame(height: height + rises)
      .contentShape(Rectangle())
      .modifier(
        Touched(on: touch) {
          pressed += 1
          Feel.play(.tap, .paper)
        }
      )
      .accessibilityHidden(true)
  }
}

private struct Touched: ViewModifier {
  let on: Bool
  let act: () -> Void
  func body(content: Content) -> some View {
    if on { content.onTapGesture(perform: act) } else { content }
  }
}

/// A small print in a row: 44 by 44, or 52 on an app's card.
struct SmallPrint: View {
  let print: Print
  var size = 44.0
  var done: Double?
  init(_ print: Print, size: Double = 44, done: Double? = nil) {
    var print = print
    print.cell = print.cell ?? (size > 48 ? 1.9 : 1.75)
    print.fit = 0.98
    (self.print, self.size, self.done) = (print, size, done)
  }
  var body: some View {
    PrintView(print, height: size, done: done, touch: false, heard: false)
      .frame(width: size)
      .clipShape(.rect(cornerRadius: size / 4, style: .continuous))
  }
}

/// Prints edge to edge. `rises` is how far they go up behind the clock. A cue goes through them one after another.
struct PrintRow: View {
  let prints: [Print]
  let height: Double
  var rises = 0.0
  /// How it is laid, as its page comes. `cue` is for what happens later, and waits until it lies.
  var lays: PrintCue?
  var cue: PrintCue?
  @Environment(\.colorScheme) private var scheme

  init(
    _ prints: [Print], height: Double, rises: Double = 0, lays: PrintCue? = nil,
    cue: PrintCue? = nil
  ) {
    (self.prints, self.height, self.rises, self.lays, self.cue) = (prints, height, rises, lays, cue)
  }

  var body: some View {
    HStack(spacing: 0) {
      ForEach(Array(prints.enumerated()), id: \.offset) { i, print in
        PrintView(
          shown(print, i), height: height, rises: rises, lays: lays?.at(i, of: prints.count),
          cue: cue?.at(i, of: prints.count), heard: i == 0
        )
        .frame(maxWidth: .infinity)
        .zIndex(print.fell ? 1 : 0)
      }
    }
  }

  /// By day the clock has the ink of the darkest ground: such a print never stands under it.
  private func shown(_ print: Print, _ i: Int) -> Print {
    guard rises > 0, scheme == .light, print.inks == .g, prints.count > 1 else { return print }
    let left = Double(i) / Double(prints.count)
    let right = Double(i + 1) / Double(prints.count)
    guard left < 0.25 || right > 0.79 else { return print }
    var other = print
    other.inks = .e
    return other
  }
}

/// As many prints as there are things, in as many rows as they need. Only the first row goes up behind the clock.
struct PrintCrowd: View {
  let prints: [Print]
  var rises = 0.0
  /// How it is laid, as its page comes. `cue` is for what happens later, and waits until it lies.
  var lays: PrintCue?
  var cue: PrintCue?
  init(_ prints: [Print], rises: Double = 0, lays: PrintCue? = nil, cue: PrintCue? = nil) {
    (self.prints, self.rises, self.lays, self.cue) = (prints, rises, lays, cue)
  }
  var body: some View {
    let n = prints.count
    let lines = n <= 6 ? 1 : n <= 14 ? 2 : 3
    let across = max(1, (n + lines - 1) / lines)
    let height = lines == 1 ? 104.0 : lines == 2 ? 62 : 46
    let cell = lines == 1 ? 2.3 : lines == 2 ? 2 : 1.6
    VStack(spacing: 0) {
      ForEach(0..<lines, id: \.self) { line in
        HStack(spacing: 0) {
          ForEach(0..<across, id: \.self) { i in
            let at = line * across + i
            if at < n {
              PrintView(
                sized(prints[at], cell), height: height, rises: line == 0 ? rises : 0,
                lays: lays?.at(at, of: n), cue: cue?.at(at, of: n), heard: at == 0
              )
              .zIndex(prints[at].fell ? 1 : 0)
            } else {
              Color.clear.frame(height: height)
            }
          }
        }
      }
    }
  }
  private func sized(_ print: Print, _ cell: Double) -> Print {
    var print = print
    (print.cell, print.fit) = (print.cell ?? cell, 1)
    return print
  }
}

/// Only dots, which swell; drawn by the graphics chip from the time alone.
private struct WaitingPrint: View {
  let print: Print
  let height: Double, rises: Double
  let done: Double?
  let still: Bool
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var scale

  var body: some View {
    GeometryReader { box in
      let night = scheme == .dark
      let f = Framing(
        width: box.size.width, height: height, rises: rises, scale: scale, night: night)
      if let picture = Pictures.all.image[print.picture], f.width > 0 {
        TimelineView(.animation(minimumInterval: 1 / 60, paused: still)) { time in
          let ms =
            still
            ? 900
            : (time.date.timeIntervalSinceReferenceDate * 1000).truncatingRemainder(
              dividingBy: 1_633_628)
          Rectangle().colorEffect(
            ShaderLibrary.printDots(
              .float2(f.width, f.full), .float2(f.middle.x, f.middle.y), .float(f.side(print)),
              .float(f.pitch(print)), .float(ms), .float(done.map { 0.15 + 0.85 * $0 } ?? 0),
              .float(-1),
              .float(scale), .color(Riso.soft.color(night)),
              .image(Image(decorative: picture, scale: 1))))
        }
      }
    }
    .allowsHitTesting(false)
  }
}

/// The dots of a print once more over themselves, larger where a wave is that goes through them, for a second.
private struct Swell: View {
  let print: Print
  let height: Double, rises: Double, delay: Double
  @State private var from = Date.now
  @State private var over = false
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var scale

  var body: some View {
    GeometryReader { box in
      let night = scheme == .dark
      let f = Framing(
        width: box.size.width, height: height, rises: rises, scale: scale, night: night)
      if !over, print.fell == false, let picture = Pictures.all.image[print.picture], f.width > 0 {
        TimelineView(.animation) { time in
          let t = time.date.timeIntervalSince(from) - delay
          Rectangle().colorEffect(
            ShaderLibrary.printDots(
              .float2(f.width, f.full), .float2(f.middle.x, f.middle.y), .float(f.side(print)),
              .float(f.pitch(print)), .float(0), .float(1), .float(max(0, t)), .float(scale),
              .color(Riso.blue.color(night)), .image(Image(decorative: picture, scale: 1))))
        }
      }
    }
    .allowsHitTesting(false)
    .task {
      try? await Task.sleep(for: .seconds(1.1 + delay))
      over = true
    }
  }
}

// MARK: - the plates

private struct Plates: UIViewRepresentable {
  let print: Print
  let height: Double, rises: Double
  let lays: PrintCue?, cue: PrintCue?
  let pressed: Int
  let night: Bool, still: Bool, heard: Bool

  func makeUIView(context: Context) -> PlatesView { PlatesView() }
  func updateUIView(_ view: PlatesView, context: Context) {
    view.heard = heard
    view.still = still
    view.shows(print, height: height, rises: rises, night: night)
    view.comes(lays)
    view.cue(cue)
    view.pressed(pressed)
  }
}

final class PlatesView: UIView {
  var still = false, heard = true
  private var print: Print?
  private var framing: Framing?
  private var height = 0.0, rises = 0.0, night = true
  private var laid: PrintCue?, cued: PrintCue?, presses = 0
  /// What it does as soon as it lies.
  private var after: PrintMove?

  /// Each plate lies in a pane of its own, so that one that comes near never cuts through another.
  private final class Pane {
    let pane = CALayer(), plate = CALayer()
    init(in view: CALayer) {
      pane.addSublayer(plate)
      view.addSublayer(pane)
      plate.contentsGravity = .resize
      plate.allowsEdgeAntialiasing = true
      for l in [pane, plate] {
        l.actions = [
          "position": NSNull(), "bounds": NSNull(), "contents": NSNull(), "transform": NSNull(),
          "opacity": NSNull(), "hidden": NSNull(), "mask": NSNull(),
        ]
      }
    }
  }
  private lazy var oldGround = Pane(in: layer)
  private lazy var ground = Pane(in: layer)
  private lazy var oldColours = Pane(in: layer)
  private lazy var colours = Pane(in: layer)
  private lazy var handColours = Pane(in: layer)
  private lazy var oldDots = Pane(in: layer)
  private lazy var dots = Pane(in: layer)
  private lazy var handDots = Pane(in: layer)
  private var panes: [Pane] {
    [oldGround, ground, oldColours, colours, handColours, oldDots, dots, handDots]
  }

  /// What goes on: from when, and what was not over yet when it began.
  private struct Going {
    var move: PrintMove
    var from: CFTimeInterval
    var stood: Poses?
    func at(_ now: CFTimeInterval) -> Poses {
      let t = (now - from) / move.length
      var p = move.poses(
        t < 0 ? 0 : move == .seeks ? t.truncatingRemainder(dividingBy: 1) : min(1, t))
      if let stood { p = p.off(stood, move.poses(0), 1 - Curve.out(max(0, now - from) / 0.2)) }
      return p
    }
    var ends: CFTimeInterval { from + move.length }
  }
  private var going: Going?
  private var turn = 0

  override init(frame: CGRect) {
    super.init(frame: frame)
    isUserInteractionEnabled = false
    _ = panes
  }
  required init?(coder: NSCoder) { nil }

  /// What the print looks like where nothing moves.
  private var rest: Poses {
    var p = Poses()
    if let print, print.fell, !print.waits { p.all = Pose(y: height * 0.03, rz: -13) }
    return p
  }
  private var now: CFTimeInterval { CACurrentMediaTime() }
  private var stands: Poses {
    going.map { $0.ends > now || $0.move == .seeks ? $0.at(now) : rest } ?? rest
  }

  // MARK: what it shows

  func shows(_ next: Print, height: Double, rises: Double, night: Bool) {
    let was = print
    guard next != was || height != self.height || rises != self.rises || night != self.night else {
      return
    }
    let moves = was != nil && window != nil && !still && bounds.width > 0 && night == self.night
    (print, self.height, self.rises, self.night) = (next, height, rises, night)
    guard let was, moves else {
      going = nil
      return lays(out: true)
    }
    let bare = next.inks == .ghost || next.waits
    let wasBare = was.inks == .ghost || was.waits
    let same = was.picture == next.picture && was.inks == next.inks && was.waits == next.waits
    if next.fell && !was.fell && !wasBare {
      turns(into: next, by: .drops(height: height))
    } else if bare && !wasBare {
      turns(into: next, by: .lifts)
    } else if !same {
      turns(into: next, by: .inks(same: was.picture == next.picture && !was.waits))
    } else {
      lays(out: true)
    }
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    lays(out: false)
  }

  private func lays(out again: Bool) {
    guard let print, bounds.width > 0 else { return }
    let scale = min(3, window?.screen.scale ?? traitCollection.displayScale)
    let f = Framing(
      width: bounds.width, height: height, rises: rises, scale: max(1, scale), night: night)
    guard again || f != framing else { return }
    framing = f
    for p in panes {
      p.pane.frame = CGRect(x: 0, y: 0, width: f.width, height: f.full)
      // seen from a little above the middle, as all of them are
      p.plate.bounds = CGRect(x: 0, y: 0, width: f.width, height: f.full)
      p.plate.position = CGPoint(x: f.width / 2, y: f.full / 2)
    }
    draws(print, f)
    if going == nil { stand(rest) }
  }

  private func draws(_ print: Print, _ f: Framing) {
    let images = PlateStore.shared.plates(print, f) { [weak self] made in
      guard let self, self.print == print, self.framing == f else { return }
      self.puts(made)
    }
    if let images { puts(images) }
  }
  private func puts(_ i: PlateImages) {
    let waits = print?.waits == true
    ground.plate.contents = i.ground
    for p in [colours, handColours] { p.plate.contents = waits ? nil : i.colours }
    for p in [dots, handDots] { p.plate.contents = waits ? nil : i.dots }
    if waits { ground.plate.contents = nil }
  }

  /// The plates there are become the old ones, and the new ones come.
  private func turns(into next: Print, by move: PrintMove) {
    for (old, new) in [(oldGround, ground), (oldColours, colours), (oldDots, dots)] {
      old.plate.contents = new.plate.contents
    }
    if let framing { draws(next, framing) }
    plays(move, turned: true)
  }

  // MARK: what it does

  /// How it is laid, or comes apart with its page.
  func comes(_ cue: PrintCue?) {
    guard let cue, cue != laid else { return }
    laid = cue
    does(cue)
  }
  func cue(_ cue: PrintCue?) {
    guard let cue, cue != cued else { return }
    cued = cue
    does(cue)
  }
  private func does(_ cue: PrintCue) {
    guard !still else { return stand(rest) }
    let move: PrintMove
    switch cue.move {
    case .lays(let side): move = .lays(side: side)
    case .rings: move = .rings
    case .pressed: move = .pressed
    case .leaves(let side): move = .leaves(side: side)
    case .seeks: move = .seeks
    // the graphics chip lays it over the print: nothing of the plates moves
    case .swells: return
    }
    if print?.waits == true {
      guard case .lays = move else { return }
    }
    // nothing rings in the air: it lies first
    if case .lays? = going?.move, (going?.ends ?? 0) > now, move.needsToLie {
      after = move
    } else {
      plays(move, after: cue.delay)
    }
  }
  func pressed(_ n: Int) {
    guard n != presses else { return }
    presses = n
    if !still, print?.waits != true { plays(.pressed) }
  }

  private func plays(_ move: PrintMove, after delay: Double = 0, turned: Bool = false) {
    let now = self.now
    let standing = going != nil && (going?.ends ?? 0) > now
    var next = Going(move: move, from: now + delay, stood: nil)
    if standing { next.stood = turned ? stands.turned(onto: move.poses(0)) : stands }
    // what has fallen lies crooked whatever else it does
    going = next
    turn += 1
    after = nil
    let mine = turn
    let tail = next.stood == nil ? 0 : 0.2
    let length = max(move.length, tail)
    let frames = Int((length * 60).rounded(.up))
    let fallen = rest.all
    let falls = if case .drops = move { true } else { false }
    let all = (0...frames).map { i -> Poses in
      var p = next.at(next.from + Double(i) / Double(frames) * length)
      if !falls { p.all = p.all.with(fallen) }
      return p
    }
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    let apart = move == .rings && print?.picture.hand != nil
    splits(apart)
    for (pane, pose) in parts {
      let t = CAKeyframeAnimation(keyPath: "transform")
      let o = CAKeyframeAnimation(keyPath: "opacity")
      t.values = all.map { NSValue(caTransform3D: pose($0).transform) }
      o.values = all.map { pose($0).opacity }
      let both = CAAnimationGroup()
      both.animations = [t, o]
      both.duration = length
      both.beginTime = pane.plate.convertTime(now, from: nil) + delay
      both.fillMode = .both
      both.isRemovedOnCompletion = false
      if move == .seeks { both.repeatCount = .infinity }
      for a in [t, o] { a.duration = length }
      pane.plate.add(both, forKey: "move")
    }
    CATransaction.commit()
    if let lands = move.lands, heard, window != nil {
      Task { [weak self] in
        try? await Task.sleep(for: .seconds(lands.at + delay))
        if self?.turn == mine { Feel.play(lands.haptic, lands.sound) }
      }
    }
    guard move != .seeks else { return }
    Task { [weak self] in
      try? await Task.sleep(for: .seconds(length + delay + 0.02))
      guard let self, self.turn == mine else { return }
      self.going = nil
      var end = self.rest
      if case .leaves = move { end = move.poses(1) }
      self.stand(end)
      if let after = self.after { self.plays(after) }
    }
  }

  private var parts: [(Pane, (Poses) -> Pose)] {
    [
      (oldGround, \.oldGround), (ground, \.ground),
      (oldColours, { [self] in moved($0.oldColours.with($0.all)) }),
      (colours, { [self] in moved($0.colours.with($0.all)) }),
      (handColours, { [self] in moved($0.colours.with($0.all).with($0.hand)) }),
      (oldDots, { $0.oldDots.with($0.all) }), (dots, { $0.dots.with($0.all) }),
      (handDots, { $0.dots.with($0.all).with($0.hand) }),
    ]
  }
  /// The colours lie a little out of register, always.
  private func moved(_ p: Pose) -> Pose {
    var p = p
    p.x += Double(framing?.register.width ?? 1.6)
    p.y += Double(framing?.register.height ?? 1.2)
    return p
  }

  private func stand(_ p: Poses) {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    splits(false)
    for (pane, pose) in parts {
      let at = pose(p)
      pane.plate.transform = at.transform
      pane.plate.opacity = Float(at.opacity)
      pane.plate.removeAnimation(forKey: "move")
    }
    for old in [oldGround, oldColours, oldDots] { old.plate.contents = nil }
    CATransaction.commit()
  }

  /// The handset by itself while it rings; whole while it rests, so that no seam shows. The rest goes on a little under
  /// it: no gap opens where it is lifted.
  private func splits(_ apart: Bool) {
    for hand in [handColours, handDots] { hand.pane.isHidden = !apart }
    guard apart, let print, let f = framing, let hand = print.picture.hand else {
      for p in [colours, dots, handColours, handDots] { p.plate.mask = nil }
      return
    }
    let side = f.side(print)
    let y = f.middle.y - side / 2 + hand * side
    for (p, upper) in [(colours, false), (dots, false), (handColours, true), (handDots, true)] {
      let mask = CALayer()
      mask.backgroundColor = UIColor.black.cgColor
      mask.frame =
        upper
        ? CGRect(x: -40, y: -40, width: f.width + 80, height: y + 40)
        : CGRect(
          x: -40, y: y - 0.06 * side, width: f.width + 80, height: f.full - y + 40 + 0.06 * side)
      p.plate.mask = mask
    }
  }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    guard window != nil else { return }
    // animations end when a view leaves the screen: what goes on for ever begins again, and the rest stands at its end
    if going?.move == .seeks { plays(.seeks) } else if going == nil { lays(out: false) }
  }
}
