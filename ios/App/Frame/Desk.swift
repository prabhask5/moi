import Core
import Foundation
import Observation
import SwiftUI
import Wire

/// What is on the screen and over it: where one is, what is asked, what is said. Every page has it from the environment.
@MainActor @Observable
final class Desk {
  let moi: Moi
  let lock: Lock
  let choices: Choices
  let ringer: Ringer
  init(_ moi: Moi, lock: Lock, choices: Choices, ringer: Ringer) {
    (self.moi, self.lock, self.choices, self.ringer) = (moi, lock, choices, ringer)
  }

  // MARK: The server

  /// How the server stands, as far as it is known. Each of its parts is watched for itself.
  var all: Moi { moi }
  /// Now, by the server's clock: it goes on each second while the app is looked at.
  private(set) var now = 0
  /// The signal or the server is gone: everything is gray, and stays to be read.
  var away: Bool { !moi.canAsk }
  /// The button of it shows that it is at work.
  func shows(_ deed: Deed) -> Bool { moi.showsWork(deed) }
  /// It can be pressed: there is a signal, and nothing is in its way.
  func takes(_ deed: Deed) -> Bool { moi.canAsk && (moi.isAtWork(deed) || moi.takes(deed)) }
  /// `No signal · 4 min`, while it is so.
  var awayWords: String? {
    guard moi.isOld else { return nil }
    let since = moi.oldSince.map { " · " + Core.Say.roughly(max(60, now - $0)) } ?? ""
    return (moi.reach == .noSignal ? "No signal" : "Not answering") + since
  }

  func ticks() async {
    while !Task.isCancelled {
      let new = moi.now
      if new != now { now = new }
      try? await Task.sleep(for: .seconds(1))
    }
  }

  // MARK: Where one is

  struct Leaf: Identifiable, Equatable {
    let id: Int
    let place: Place
  }
  private(set) var leaves: [Leaf] = [Leaf(id: 0, place: .home)]
  var top: Leaf { leaves[leaves.count - 1] }
  /// The place of the bar one is at.
  private(set) var tab = Place.home
  /// Where the next page comes from: 1 from the right, -1 from the left.
  private(set) var side = 1.0
  /// Whether the last change was from one place of the bar to another; then both pages move by a whole screen.
  private(set) var isTurn = false
  /// How long after a page begins to come its prints are laid.
  private(set) var firstDelay = 0.12
  /// Counts the taps on the place one is at: the page goes to its top.
  private(set) var toTop = 0
  private var next = 1
  private var justCame: (at: ContinuousClock.Instant, words: String)?

  func go(_ place: Place) {
    guard place != top.place else { return toTop += 1 }
    if place == .terminal { return terminal() }
    show(place)
  }

  private func show(_ place: Place) {
    if Place.tabs.contains(place) { return turn(to: place) }
    Feel.play(.tap, .squeegee)
    closes()
    isTurn = false
    side = 1
    firstDelay = 0.12
    if let tab = place.tab { self.tab = tab }
    withAnimation(Move.page) { leaves.append(Leaf(id: number(), place: place)) }
  }

  /// A place of the bar.
  func turn(to place: Place) {
    if place == .terminal, !isOpen { return terminal() }
    if tab == place, leaves.first?.place == place {
      guard leaves.count > 1 else {
        Feel.play(.tick, .paper)
        return toTop += 1
      }
      Feel.play(.tick, .paper)
      isTurn = false
      return withAnimation(Move.back) { leaves.removeLast(leaves.count - 1) }
    }
    Feel.play(.tick, .squeegee)
    closes()
    let from = Place.tabs.firstIndex(of: leaves.first?.place ?? .home) ?? 0
    let to = Place.tabs.firstIndex(of: place) ?? 0
    isTurn = true
    side = to >= from ? 1 : -1
    firstDelay = 0.06
    tab = place
    withAnimation(Move.turn) { leaves = [Leaf(id: number(), place: place)] }
    isSmall = false
  }

  /// The way one came; a page that does it otherwise has its own.
  func back() {
    if let own = backs[top.id] { return own() }
    pop()
  }

  func pop() {
    Feel.play(.tap, .paper)
    isTurn = false
    guard leaves.count > 1 else {
      // it was opened from outside: to where it belongs
      let parent = top.place.parent
      tab = parent.tab ?? .home
      side = -1
      return withAnimation(Move.back) { leaves = [Leaf(id: number(), place: parent)] }
    }
    withAnimation(Move.back) { _ = leaves.removeLast() }
    if let tab = top.place.tab { self.tab = tab }
    isSmall = false
  }

  /// A page in the place of the one that is there, without a movement: the steps of setting up.
  func replaces(_ place: Place, all: Bool = true) {
    let leaf = Leaf(id: number(), place: place)
    leaves = all ? [leaf] : leaves.dropLast() + [leaf]
    tab = place.tab ?? .home
  }

  /// From a notification, a widget, a link, or the icon.
  func open(path: String) {
    let place = Place(path: path)
    over = nil
    if Place.tabs.contains(place) { return place == top.place ? () : turn(to: place) }
    guard place != top.place else { return }
    let root = place.tab ?? .home
    if leaves.first?.place != root {
      leaves = [Leaf(id: number(), place: root)]
      tab = root
    }
    show(place)
  }

  private func number() -> Int {
    next += 1
    return next
  }

  /// The second half of a double tap is for what was there, not for what came into its place.
  func takesTap(_ words: String) -> Bool {
    let now = ContinuousClock.now
    defer { justCame = (now, words) }
    guard let last = justCame, last.words != words else { return true }
    return now - last.at > .milliseconds(250)
  }

  /// Counts the times the page that is there arrives anew: out of the opening, the lock, Connect, or when the server
  /// answers again.
  private(set) var arrivals = 0
  func arrives() {
    firstDelay = 0.06
    side = 1
    arrivals += 1
  }
  /// The stamp of an approval hangs over everything, the keypad's sheet, too.
  let stamp = StampTool()
  /// A metric, opened as a week.
  var opened: Metric?

  /// Counts the sheets of acetate that are lifted off the page, for the context link.
  var lifts = 0

  // MARK: What a page asks of the frame

  private(set) var looks: [Int: Look] = [:]
  @ObservationIgnored private var backs: [Int: () -> Void] = [:]
  /// How high the keys of a page's dock are.
  var docks: [Int: Double] = [:]
  func dock(_ leaf: Int) -> Double { docks[leaf] ?? 0 }
  func looks(_ leaf: Int, _ look: Look, back: (() -> Void)?) {
    if looks[leaf] != look { looks[leaf] = look }
    backs[leaf] = back
  }
  /// The keyboard of Terminal is up: the bar goes.
  var types = false
  private(set) var isSmall = false
  /// The page's words are under the clock: the paper fades in behind it.
  private(set) var isUnder = false

  func scrolled(_ leaf: Int, from: Double, to: Double) {
    guard leaf == top.id else { return }
    let under = to > 8
    if under != isUnder { isUnder = under }
    guard abs(to - from) > 0.5 else { return }
    let small = to > from && to > 90
    if small != isSmall, abs(to - from) > 2 || to < 90 {
      withAnimation(Move.bar) { isSmall = small }
    }
  }

  var hasBar: Bool {
    !all.isForSessionsOnly && !(looks[top.id]?.bare ?? false) && dock(top.id) == 0 && !types
  }

  // MARK: What is asked over a page

  enum Over: Identifiable {
    case sure(Question)
    case keypad(Ask)
    case mute(ServerApp)
    var id: String {
      switch self {
      case .sure(let it): it.id.uuidString
      case .keypad(let it): it.id.uuidString
      case .mute(let it): "mute \(it.id)"
      }
    }
  }
  /// What is done only after a yes.
  struct Question: Identifiable {
    let id = UUID()
    let title: String
    let line: String
    let verb: String
    let yes: () -> Void
  }
  /// The server's passcode, typed for one thing.
  @MainActor final class Ask: Identifiable {
    let id = UUID()
    let title: String
    let line: String
    let stay: String
    let typing: Typing
    let look: (String) async -> Void
    let digits: (Int) -> Void
    let off: () -> Void
    fileprivate(set) var isOver = false
    init(
      _ title: String, _ line: String, stay: String, length: Int,
      look: @escaping (String) async -> Void, digits: @escaping (Int) -> Void,
      off: @escaping () -> Void
    ) {
      (self.title, self.line, self.stay) = (title, line, stay)
      typing = Typing(digits: length)
      (self.look, self.digits, self.off) = (look, digits, off)
    }
  }
  private(set) var over: Over?

  func asks(_ it: Over) {
    closes()
    withAnimation(Move.sheet) { over = it }
  }
  /// *Stay*, a tap beside it, or pulled down.
  func closes() {
    guard let it = over else { return }
    withAnimation(Move.leave) { over = nil }
    if case .keypad(let ask) = it, !ask.isOver {
      ask.isOver = true
      ask.off()
    }
  }
  /// The passcode was right: the sheet goes, and nothing is called off.
  func accepted(_ ask: Ask) {
    ask.isOver = true
    if case .keypad(let it) = over, it.id == ask.id {
      withAnimation(Move.leave) { over = nil }
    }
  }

  // MARK: What is said

  /// What you did, over the bar.
  let said = Messages()
  /// What arrives, out of the Dynamic Island.
  let isle = Isle()

  func done(_ title: String, _ line: String? = nil) {
    said.say(line.map { .says(title, about: $0, key: UUID().uuidString) } ?? .done(title))
  }
  func undo(_ title: String, label: String = "Undo", run: @escaping @MainActor @Sendable () async -> Void)
  {
    said.say(.undo(title, label: label, run: run))
  }
  /// *That was not done.*, with the server's sentence, and the same again.
  func refused(_ sentence: String, again: (@MainActor @Sendable () async -> Void)? = nil) {
    Feel.play(.error, .no)
    let key = "bad " + UUID().uuidString
    said.say(
      .stays(
        "That was not done.", about: sentence, key: key,
        button: again.map { Messages.Button("Try again", run: $0) }))
    Task {
      try? await Task.sleep(for: .seconds(12))
      said.take(back: key)
    }
  }
  func copy(_ text: String, says: String = "Copied.", _ line: String? = nil) {
    UIPasteboard.general.string = text
    done(says, line)
  }

  // MARK: Terminal

  /// The server's shell while it is open.
  private(set) var shell: Shell?
  /// What Terminal shall have typed already, not sent. Taken once.
  var typedBefore: String?
  @ObservationIgnored private var left: Date?
  /// A pass is there, and Terminal was not left for longer than the server allows.
  var isOpen: Bool {
    guard shell != nil else { return false }
    return left.map { Date.now.timeIntervalSince($0) < Double(moi.terminalLock) } ?? true
  }

  func terminal(_ command: String? = nil) {
    typedBefore = command
    if isOpen { return turn(to: .terminal) }
    let was = shell != nil
    forgetsShell()
    prove(
      "Open Terminal?",
      was ? "You were away for more than 15 minutes." : "It is the server's own shell.",
      stay: "Not now", off: { self.typedBefore = nil }
    ) { passcode, accepted in
      let (shell, how) = await self.moi.openShell(passcode: passcode)
      if let shell {
        self.shell = shell
        self.left = nil
        accepted()
        self.turn(to: .terminal)
      }
      return how
    }
  }
  func forgetsShell() {
    shell?.close()
    shell = nil
  }
  /// Called when the page that is there changes, and when the app leaves the screen.
  func isAtTerminal(_ there: Bool) {
    if there {
      if left != nil, !isOpen { forgetsShell() }
      left = nil
    } else if shell != nil, left == nil {
      left = .now
      types = false
    }
  }
}

extension Move {
  /// 1 − (1 − t)⁴
  static let turn = Animation.timingCurve(0.165, 0.84, 0.44, 1, duration: 0.46)
  static let page = Animation.timingCurve(0.165, 0.84, 0.44, 1, duration: 0.48)
  static let back = Animation.timingCurve(0.165, 0.84, 0.44, 1, duration: 0.38)
  static let bar = Animation.spring(response: 0.38, dampingFraction: 0.9)
  static let leave = Animation.timingCurve(0.5, 0, 0.8, 0.5, duration: 0.26)
}
