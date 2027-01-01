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
    /// How its prints are laid. It is its own: where another page comes from changes nothing of it.
    var lays = PrintCue(.lays(), delay: 0.12)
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
  var toTop = 0
  private var next = 1
  private var justCame: (at: ContinuousClock.Instant, words: String)?

  /// The picture of a card that grows into the one of the page that comes.
  private(set) var grows: Growing?
  /// From a card: its picture, where it stands, becomes the page's own, which is so high.
  func go(_ place: Place, out of: CGRect, _ print: Print, height: Double) {
    guard !UIAccessibility.isReduceMotionEnabled, of.width > 0, place != top.place else {
      return go(place)
    }
    go(place)
    // it is there already when the page is: it gives a little as it lies
    leaves[leaves.count - 1].lays = PrintCue(.pressed, id: top.id, delay: 0.44)
    let it = Growing(leaf: top.id, from: of, print: print, height: height)
    grows = it
    Task {
      try? await Task.sleep(for: .milliseconds(500))
      if grows == it { grows = nil }
    }
  }

  func go(_ place: Place) {
    guard place != top.place else {
      toTop += 1
      return
    }
    if place == .terminal { return terminal() }
    show(place)
  }

  private func show(_ place: Place) {
    if Place.tabs.contains(place) { return turn(to: place) }
    Feel.play(.tap, .squeegee)
    closes()
    leavesTerminal()
    isTurn = false
    side = 1
    firstDelay = 0.12
    if let tab = place.tab { self.tab = tab }
    withAnimation(Move.page) { leaves.append(made(place)) }
  }

  /// A place of the bar.
  func turn(to place: Place) {
    if place == .terminal, top.place != .terminal { return terminal() }
    turns(to: place)
  }
  private func turns(to place: Place) {
    if place != .terminal { leavesTerminal() }
    if tab == place, leaves.first?.place == place {
      guard leaves.count > 1 else {
        Feel.play(.tick, .paper)
        toTop += 1
        return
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
    withAnimation(Move.turn) { leaves = [made(place)] }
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
      return withAnimation(Move.back) { leaves = [made(parent)] }
    }
    withAnimation(Move.back) { _ = leaves.removeLast() }
    if let tab = top.place.tab { self.tab = tab }
    isSmall = false
    comesToTerminal()
  }

  /// A page in the place of the one that is there, without a movement: the steps of setting up.
  func replaces(_ place: Place, all: Bool = true) {
    let leaf = made(place)
    leaves = all ? [leaf] : leaves.dropLast() + [leaf]
    tab = place.tab ?? .home
  }

  /// From a notification, a widget, a link, or the icon.
  func open(path: String) {
    let place = Place(path: path)
    closes()
    if Place.tabs.contains(place) { return place == top.place ? () : turn(to: place) }
    guard place != top.place else { return }
    let root = place.tab ?? .home
    if leaves.first?.place != root {
      leaves = [made(root)]
      tab = root
    }
    show(place)
  }

  private func made(_ place: Place) -> Leaf {
    next += 1
    return Leaf(
      id: next, place: place, lays: PrintCue(.lays(side: side), id: arrivals, delay: firstDelay))
  }
  /// What the prints of a page do by themselves: they are laid as it comes, and come apart where another place takes its
  /// place.
  func prints(_ leaf: Int) -> PrintCue? {
    if let it = leaves.first(where: { $0.id == leaf }) { return it.lays }
    return isTurn ? PrintCue(.leaves(side: -side), id: leaf) : nil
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
    leaves[leaves.count - 1].lays = PrintCue(.lays(), id: arrivals, delay: firstDelay)
  }
  /// The stamp of an approval hangs over everything, the keypad's sheet, too.
  let stamp = StampTool()
  /// A metric, opened as a week.
  var opened: Metric?

  /// *Play the opening again* was pressed so many times.
  var film = 0

  /// The page under its other inks, while the squeegee is pulled over it.
  var oldPage: UIImage?
  /// A passcode is being chosen, over everything.
  var choosing: Chooses?
  /// The signal is back so many times: the prints are pressed.
  var presses = 0

  /// Counts the sheets of acetate that are lifted off the page, for the context link.
  var lifts = 0

  // MARK: What a page asks of the frame

  private(set) var styles: [Int: Look] = [:]
  @ObservationIgnored private var backs: [Int: () -> Void] = [:]
  /// How high the keys of a page's dock are.
  var docks: [Int: Double] = [:]
  func dock(_ leaf: Int) -> Double { docks[leaf] ?? 0 }
  func looks(_ leaf: Int, _ look: Look, back: (() -> Void)?) {
    if styles[leaf] != look { styles[leaf] = look }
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
    !all.isForSessionsOnly && !(styles[top.id]?.bare ?? false) && dock(top.id) == 0 && !types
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
    /// A request with the passcode is under way: what it does can't be called off any more.
    fileprivate(set) var isOut = false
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
    guard closes() else {
      if case .keypad(let ask) = it {
        ask.isOver = true
        ask.off()
      }
      return
    }
    withAnimation(Move.sheet) { over = it }
  }
  /// *Stay*, a tap beside it, or pulled down. False while the server has the passcode: the sheet stays until it answered.
  @discardableResult func closes() -> Bool {
    guard let it = over else { return true }
    if case .keypad(let ask) = it, ask.isOut { return false }
    withAnimation(Move.leave) { over = nil }
    if case .keypad(let ask) = it, !ask.isOver {
      ask.isOver = true
      ask.off()
    }
    return true
  }
  /// The server is none of ours any more: the sheet goes in any case, and whoever waits hears it from the request.
  func drops() {
    guard !closes(), case .keypad(let ask) = over else { return }
    ask.isOver = true
    over = nil
  }
  /// All digits are typed. What was called off before is not sent any more.
  func tries(_ ask: Ask, _ work: () async -> Outcome) async -> Outcome? {
    guard !ask.isOver, !ask.isOut else { return nil }
    ask.isOut = true
    let how = await work()
    ask.isOut = false
    guard ask.isOver else { return how }
    // (it was dropped meanwhile, and nobody will type again)
    if how.isAnotherTry { ask.off() }
    return nil
  }
  /// The passcode was right: the sheet goes, and nothing is called off.
  func accepted(_ ask: Ask) {
    ask.isOver = true
    if case .keypad(let it) = over, it.id == ask.id {
      withAnimation(Move.leave) { over = nil }
    }
  }

  /// A passcode or a token stands on the page: the switcher gets no picture of it.
  var isSecret = false
  /// The lock is there: nothing takes keys any more, and no question waits under it.
  func locks() {
    closes()
    Screen.window?.endEditing(true)
  }

  // MARK: What is said

  /// What you did, over the bar.
  let said = Messages()
  /// What arrives, out of the Dynamic Island.
  let isle = Isle()

  func done(_ title: String, _ line: String? = nil) {
    said.say(line.map { .says(title, about: $0, key: UUID().uuidString) } ?? .done(title))
  }
  func undo(
    _ title: String, label: String = "Undo", run: @escaping @MainActor @Sendable () async -> Void
  ) {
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
  /// The server took it, or may have, and its answer was lost.
  func notKnown() {
    Feel.play(.warning, .paper)
    let key = "bad " + UUID().uuidString
    said.say(
      .stays(
        "Nobody knows whether that was done.",
        about: "No answer came. What you see is how it stands now.", key: key, button: nil))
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

  /// The server's shell. Its pass is good while Terminal is shown and for a quarter of an hour after it.
  var shell: Shell { moi.shell }

  /// Terminal, with a command typed already and not sent. The passcode is asked for where the pass is no good any more.
  func terminal(_ command: String? = nil) {
    let isShut = shell.line == nil || shell.line?.state == .locked
    guard top.place != .terminal || isShut else {
      if let command { shell.command = command }
      return
    }
    guard shell.needsPasscode else {
      shell.command = command
      Task { says(await shell.open()) }
      return turns(to: .terminal)
    }
    prove(
      "Open Terminal?",
      wasAtTerminal
        ? "You were away for more than 15 minutes." : "It is the server's own shell.",
      stay: "Not now"
    ) { passcode, accepted in
      let how = await self.shell.open(passcode: passcode)
      switch how {
      case .wrongPasscode, .wait: break
      case .done:
        self.shell.command = command
        self.wasAtTerminal = true
        accepted()
        self.turns(to: .terminal)
      default:
        accepted()
        self.says(how)
      }
      return how
    }
  }
  /// Another page is shown, also one over it: the pass runs out from now on.
  private func leavesTerminal() {
    guard top.place == .terminal else { return }
    shell.leave()
    types = false
  }
  /// Back at it from a page that was over it.
  private func comesToTerminal() {
    guard top.place == .terminal, shell.line == nil else { return }
    if shell.needsPasscode { terminal() } else { Task { says(await shell.open()) } }
  }
  @ObservationIgnored private var wasAtTerminal = false
}

extension Move {
  /// 1 − (1 − t)⁴
  static let turn = Animation.timingCurve(0.165, 0.84, 0.44, 1, duration: 0.46)
  static let page = Animation.timingCurve(0.165, 0.84, 0.44, 1, duration: 0.48)
  static let back = Animation.timingCurve(0.165, 0.84, 0.44, 1, duration: 0.38)
  static let bar = Animation.spring(response: 0.38, dampingFraction: 0.9)
  static let leave = Animation.timingCurve(0.5, 0, 0.8, 0.5, duration: 0.26)
}
