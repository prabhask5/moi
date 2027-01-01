import Foundation
import Standards
import SwiftUI
import Testing
import Wire

@testable import App
@testable import Core

@MainActor @Suite struct FrameTests {
  @Test(arguments: [
    ("/", Place.home), ("/apps/photos", .app("photos")), ("/approve/FAKEid", .approval("FAKEid")),
    ("/mcp-sessions/laptop/writes", .writes("laptop")),
    ("/mcp-sessions/checks/root", .root("checks")),
    ("/server/secrets/github", .secret("github")), ("/server/logs", .logs),
    ("/settings/devices", .devices), ("/let-in", .letIn),
    ("/nowhere/at/all", .missing("/nowhere/at/all")),
  ])
  func aPathOpensItsPage(path: String, place: Place) { #expect(Place(path: path) == place) }

  @Test func aLinkOfAWidgetOpensTheSamePath() throws {
    let url = try #require(Ways.url("/apps/photos"))
    #expect(url.scheme == "moi")
    #expect(Place(path: url.path()) == .app("photos"))
  }

  @Test func everySignIsDrawn() {
    for glyph in Glyph.allCases {
      let box = SVG.path(glyph.rawValue).boundingRect
      #expect(box.width > 4 && box.height > 4, "\(glyph)")
      #expect(CGRect(x: 0, y: 0, width: 24, height: 24).contains(box), "\(glyph) \(box)")
    }
  }

  @Test func anAddressBreaksAfterADotAlone() {
    #expect(
      Broken.at("Remove photos.example.com") == "Remove photos.\u{200B}example.\u{200B}com")
    #expect(Broken.at("It is well.") == "It is well.")
  }

  @Test func aPageGoesOverTheOneBeforeAndBack() {
    let desk = Steps2.desk()
    desk.go(.app("photos"))
    #expect(desk.leaves.map(\.place) == [.home, .app("photos")])
    #expect(desk.top.place.tab == .apps)
    desk.back()
    #expect(desk.leaves.map(\.place) == [.home])
  }

  @Test func anotherPlaceBeginsAnew() {
    let desk = Steps2.desk()
    desk.go(.settings)
    desk.turn(to: .server)
    #expect(desk.leaves.map(\.place) == [.server])
    #expect(desk.side == 1)
    desk.turn(to: .apps)
    #expect(desk.side == -1)
  }

  /// The prints of a page were laid once more as it was left, and were gone for that time.
  @Test func aPageThatIsLeftLaysNothingAnew() throws {
    let desk = Steps2.desk()
    desk.turn(to: .server)
    let server = desk.top.id
    let laid = try #require(desk.prints(server))
    desk.go(.backups)
    #expect(desk.prints(server) == laid)
    desk.back()
    #expect(desk.prints(server) == laid)
    desk.turn(to: .apps)
    #expect(desk.prints(server)?.move == .leaves(side: 1))
    #expect(desk.prints(desk.top.id)?.move == .lays(side: -1))
  }

  /// A field and the keys under it lay under the keyboard.
  @Test func aFieldIsNeverUnderTheKeyboard() {
    func under(_ y: Double, _ height: Double = 48) -> Double {
      Page<EmptyView, EmptyView>.under(
        field: CGRect(x: 20, y: y, width: 300, height: height), top: 120, bottom: 450)
    }
    #expect(under(300) == 0)
    #expect(under(500) == 98)
    #expect(under(40) == -80)
    // one that is higher than the room begins at its top
    #expect(under(200, 600) == 80)
  }

  /// Hours that were chosen and can't be seen any more were given all the same.
  @Test func onlyHoursThatAreSeenAreGiven() {
    var it = Approval(id: "FAKEid", state: .waits)
    it.who = "Claude, laptop"
    it.canWrite = true
    #expect(ApprovalPage.hours(4, for: it, writes: []) == 4)
    #expect(ApprovalPage.hours(4, for: it, writes: ["Claude, laptop"]) == 0)
    it.moved = "An app was added."
    #expect(ApprovalPage.hours(4, for: it, writes: []) == 0)
  }

  /// Twelve minutes after a start it still said that the server is starting, and nothing of what was down.
  @Test func afterTheQuietTimeItSaysWhatIsDown() {
    #expect(StartingPage.title(["Media"], late: false) == "The server is starting")
    #expect(StartingPage.title(["Media"], late: true) == "Media did not come back")
    #expect(StartingPage.title(["Media", "Code"], late: true) == "2 apps did not come back")
    #expect(StartingPage.title([], late: true) == "Everything is up")
  }

  /// A day's name stands at the end of its row, on the screen.
  @Test(arguments: [0.0, 0.24, 0.49]) func aDayStandsAtItsRow(turned: Double) {
    let size = CGSize(width: 376, height: 450)
    let ends = (0..<7).map { Pins3D.end(of: $0, of: 7, turned: turned, in: size) }
    for (a, b) in zip(ends, ends.dropFirst()) { #expect(b.y > a.y + 9) }
    for end in ends { #expect(end.x > 188 && end.x < 370 && end.y > 0 && end.y < 450) }
  }

  @Test func rowsComeOneAfterAnother() {
    let coming = Coming(side: 1)
    let ways = [200.0, 276, 352, 2000, 3000].map { coming.offset(at: $0).width }
    #expect(ways[0] < ways[1] && ways[1] < ways[2] && ways[3] == ways[4])
    #expect(Coming().offset(at: 400) == .zero)
  }

  /// The picture of a card leaves from the card, and ends exactly where the page has its own.
  @Test func aPictureGrowsFromItsCardIntoItsPage() {
    let card = CGRect(x: 34, y: 420, width: 52, height: 52)
    let first = Grown.at(0, from: card, width: 402, height: 170, rises: 98)
    #expect(abs(first.seen.width * first.scale - 52) < 0.01)
    #expect(first.middle == CGPoint(x: card.midX, y: card.midY))
    let last = Grown.at(1, from: card, width: 402, height: 170, rises: 98)
    #expect(last.scale == 1 && last.seen == CGSize(width: 402, height: 268))
    #expect(last.middle == CGPoint(x: 201, y: 183))
  }

  @Test func whatArrivesIsLaidAnew() {
    let desk = Steps2.desk()
    let before = desk.prints(desk.top.id)
    desk.arrives()
    #expect(desk.prints(desk.top.id) != before)
  }

  /// The telephones of Home rang in the air.
  @Test func aRowLiesWhenItsLastPrintDoes() {
    let lays = PrintCue(.lays(), delay: 0.06)
    #expect(abs(lays.lie(4) - (0.06 + 3 * 0.06 + PrintMove.lays(side: 1).length)) < 0.001)
    #expect(abs(lays.lie(8) - (0.06 + 6 * 0.06 + PrintMove.lays(side: 1).length)) < 0.001)
    #expect(PrintMove.rings.needsToLie)
    #expect(!PrintMove.leaves(side: 1).needsToLie)
  }

  /// A movement that is broken off goes on from where the plates stand.
  @Test(arguments: [
    PrintMove.lays(side: 1), .rings, .leaves(side: 1), .drops(height: 130), .lifts,
    .inks(same: true), .inks(same: false),
  ])
  func aBrokenOffMovementGoesOnFromThere(next: PrintMove) {
    let stood = PrintMove.inks(same: false).poses(0.4)
    let first = next.poses(0).off(stood, next.poses(0), 1)
    #expect(abs(first.oldColours.opacity - stood.oldColours.opacity) < 0.001)
    #expect(abs(first.ground.rx - stood.ground.rx) < 0.001)
    // and where other plates come, those that lay there are the old ones
    let turned = stood.turned(onto: next.poses(0))
    #expect(turned.oldGround.opacity == stood.ground.opacity)
    #expect(max(turned.dots.opacity, turned.oldDots.opacity) >= stood.dots.opacity)
  }

  @Test func whatIsOpenedFromOutsideLeadsBackToWhereItBelongs() {
    let desk = Steps2.desk()
    desk.open(path: "/server/backups")
    #expect(desk.leaves.map(\.place) == [.server, .backups])
    desk.back()
    #expect(desk.top.place == .server)
  }

  @Test func everyStepIsThere() {
    let ids = Standards.steps.map(\.id)
    #expect(Set(ids).count == ids.count)
    #expect(Demo.missing(ids).isEmpty)
  }
}

@MainActor enum Steps2 {
  static func desk() -> Desk {
    let choices = Choices(in: nil)
    let moi = Moi(
      transport: World(), vault: Nowhere(),
      folder: URL.temporaryDirectory.appending(path: UUID().uuidString))
    return Desk(
      moi, lock: Lock(in: Nowhere(), rounds: 10), choices: choices, ringer: Ringer(choices))
  }
}
nonisolated struct Nowhere: Vault {
  func data(for key: String) -> Data? { nil }
  func set(_ data: Data?, for key: String) -> Bool { true }
}

/// The example of RFC 8291, section 5.
@Suite struct SealedTests {
  private let key = Data(url64: "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")!
  private let auth = Data(url64: "BTBZMqHH6r4Tts7J_aSIgg")!
  private let sealed = Data(
    url64:
      "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
  )!

  @Test func whatIsSealedForThisPhoneOpens() throws {
    let text = try Sealed.open(sealed, key: key, auth: auth)
    #expect(String(decoding: text, as: UTF8.self) == "When I grow up, I want to be a watermelon")
  }
  @Test func whatIsNotOpensNothing() {
    var other = sealed
    other[other.count - 1] ^= 1
    #expect(throws: (any Error).self) { try Sealed.open(other, key: key, auth: auth) }
    #expect(throws: (any Error).self) { try Sealed.open(Data(), key: key, auth: auth) }
  }
}

/// iOS asks for a colour on whatever thread it draws on. One that only the main thread may answer ends the app.
@Suite struct InkTests {
  @Test func anInkIsReadOnAnyThread() async {
    let seen = await Task.detached {
      [UIUserInterfaceStyle.light, .dark].map { style in
        [Ink.paper, Ink.text, Ink.terminal].map { ink in
          UIColor(ink).resolvedColor(with: UITraitCollection(userInterfaceStyle: style)).cgColor
        }
      }
    }.value
    #expect(seen[0] != seen[1])
  }
}

@MainActor @Suite struct LockTests {
  private final class Pocket: Vault, @unchecked Sendable {
    var all: [String: Data] = [:]
    func data(for key: String) -> Data? { all[key] }
    func set(_ data: Data?, for key: String) -> Bool {
      all[key] = data
      return true
    }
  }

  @Test func theRightOneOpensAndTheFifthWrongOneRests() async {
    let pocket = Pocket()
    let lock = Lock(in: pocket, rounds: 10)
    #expect(!lock.isOn)
    #expect(await lock.choose("123456"))
    lock.close()
    #expect(lock.isLocked)
    for _ in 0..<4 { #expect(await lock.enter("000000") == .wrong) }
    #expect(await lock.enter("000000") == .rests)
    #expect(await lock.enter("123456") == .rests)
    // it is kept through another start of the app
    #expect(Lock(in: pocket, rounds: 10).rests != nil)
  }
  @Test func thePasscodeItselfIsNowhere() async {
    let pocket = Pocket()
    _ = await Lock(in: pocket, rounds: 10).choose("824651")
    #expect(!pocket.all.values.contains { String(decoding: $0, as: UTF8.self).contains("824651") })
  }
}

/// A passcode goes out once, for what is on the sheet, and not after *Not now*.
@MainActor @Suite struct PasscodeTests {
  private let world = World()
  private func connected() async throws -> Desk {
    let (desk, _) = try await Connected.desk(world)
    return desk
  }
  private func ask(_ desk: Desk) throws -> Desk.Ask {
    guard case .keypad(let ask) = desk.over else { throw Connected.NotThere() }
    return ask
  }
  private var deed: Deed { .makeToken("Watch") }

  /// It was done all the same, and the app ended.
  @Test func whatWasCalledOffIsNotDone() async throws {
    let desk = try await connected()
    async let came = desk.prove("A token?", "", deed)
    try #require(await Connected.soon { desk.over != nil })
    let ask = try ask(desk)
    desk.closes()
    await ask.look("123456")
    #expect(await came == nil)
    try await Task.sleep(for: .milliseconds(300))
    #expect(!desk.moi.settings.tokens.contains { $0.name == "Watch" })
  }

  @Test func whatIsUnderWayIsNotCalledOff() async throws {
    let desk = try await connected()
    await world.behave(.slow(.milliseconds(400)))
    async let came = desk.prove("A token?", "", deed)
    try #require(await Connected.soon { desk.over != nil })
    let ask = try ask(desk)
    let looked = Task { await ask.look("123456") }
    try await Task.sleep(for: .milliseconds(100))
    #expect(!desk.closes() && desk.over != nil)
    // another question has to wait, and says so to who asked it
    #expect(await desk.prove("Another?", "", .undo("7f3a")) == nil)
    await looked.value
    #expect(await came?.isDone == true)
    #expect(desk.over == nil)
  }

  /// The signal went while the server had the passcode: the sheet stood there until it came back.
  @Test func aSheetGoesWhenNoAnswerComes() async throws {
    var pace = Moi.Pace()
    pace.limits.act = .milliseconds(300)
    let (desk, _) = try await Connected.desk(world, pace: pace)
    await world.behave(.silent)
    async let came = desk.prove("A token?", "", deed)
    try #require(await Connected.soon { desk.over != nil })
    let ask = try ask(desk)
    await ask.look("123456")
    #expect(desk.over == nil)
    #expect(await came == .unsure)
    // it is not pressed once more before anybody knows
    #expect(desk.moi.isAtWork(deed))
    await world.behave(.well)
    #expect(await Connected.soon { !desk.moi.isAtWork(deed) })
  }

  @Test func anotherTryAfterAWrongOne() async throws {
    let desk = try await connected()
    async let came = desk.prove("A token?", "", deed)
    try #require(await Connected.soon { desk.over != nil })
    let ask = try ask(desk)
    await ask.look("000000")
    #expect(desk.over != nil && !ask.isOver)
    await ask.look("123456")
    #expect(await came?.isDone == true)
  }

  /// The server is forgotten while it has the passcode: who waits is told once.
  @Test func whatIsDroppedEndsOnce() async throws {
    let desk = try await connected()
    await world.behave(.slow(.milliseconds(300)))
    async let came = desk.prove("A token?", "", deed)
    try #require(await Connected.soon { desk.over != nil })
    let ask = try ask(desk)
    let looked = Task { await ask.look("000000") }
    try await Task.sleep(for: .milliseconds(100))
    desk.drops()
    #expect(desk.over == nil)
    await looked.value
    #expect(await came?.isDone != true)
  }

  @Test func terminalStaysShutAfterNotNow() async throws {
    let desk = try await connected()
    desk.terminal()
    let ask = try ask(desk)
    desk.closes()
    await ask.look("123456")
    #expect(desk.top.place == .home && desk.shell.line == nil)
  }
}

/// What is outside the app, and what is under its lock.
@MainActor @Suite(.serialized) struct LockedTests {
  /// A command typed on a keyboard went through the lock to the server.
  @Test func nothingIsTypedThroughTheLock() async throws {
    let (desk, lock) = try await Connected.desk(World())
    #expect(await lock.choose("123456"))
    let scene = try #require(
      UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
    let window = UIWindow(windowScene: scene)
    window.rootViewController = UIHostingController(rootView: Root(desk: desk))
    window.makeKeyAndVisible()
    defer { window.isHidden = true }
    let field = UITextField(frame: CGRect(x: 0, y: 0, width: 100, height: 40))
    window.rootViewController?.view.addSubview(field)
    try #require(field.becomeFirstResponder())
    lock.close()
    #expect(await Connected.soon { !field.isFirstResponder })

    let look = TerminalLook(ground: 0, words: 0xFFFFFF, cursor: 0xFFFFFF, colours: [])
    let screen = TerminalScreen(size: 14, look: look)
    screen.frame = CGRect(x: 0, y: 0, width: 300, height: 300)
    window.rootViewController?.view.addSubview(screen)
    #expect(screen.becomeFirstResponder())
    screen.isShut = true
    #expect(!screen.isFirstResponder && !screen.becomeFirstResponder())
    screen.isShut = false
    #expect(screen.becomeFirstResponder())
    screen.closes()
  }

  @Test func aShortcutWaitsForTheLock() async throws {
    let (desk, lock) = try await Connected.desk(World())
    let outside = Outside(desk)
    #expect(await lock.choose("123456"))
    lock.close()
    let words = await outside.does(.restart("photos"), waits: .milliseconds(100))
    #expect(words == "moi is locked. Open it first.")
    #expect(!desk.moi.isAtWork(.restart("photos")))
    // and it goes on when it was opened meanwhile
    async let later = outside.does(.backUp, waits: .seconds(5))
    try await Task.sleep(for: .milliseconds(100))
    lock.opened()
    #expect(await later == nil)
  }

  @Test func whatCanNotBeKnownIsSaid() {
    #expect(Desk.words(.done(Answer())) == nil)
    for how in [Outcome.unsure, .busy, .noSignal, .signedOut, .older, .notAnswering] {
      #expect(Desk.words(how)?.isEmpty == false)
    }
  }

  /// It said that it was quiet, and went on ringing.
  @Test func itIsNotQuietUntilSomebodyAnswered() async throws {
    let world = World()
    let (desk, _) = try await Connected.desk(world)
    var kept = Kept(key: Data([1]), auth: Data([2]))
    kept.endpoints = ["device": "https://ring.example.com/FAKE"]
    kept.keeps()
    defer { Kept.forgets() }
    desk.choices.rings = true
    await world.behave(.gone)
    await #expect(throws: Ringer.Silent.self) { try await desk.ringer.off() }
    #expect(desk.choices.rings && Kept.all != nil)
  }

  @Test func aNewSignInIsSaidWhileMoiIsOpen() async throws {
    let (desk, _) = try await Connected.desk(World())
    let how = Delegate.comes("who", "A new sign-in", "Safari, a Mac", "/settings/devices", at: desk)
    #expect(how == .list)
    #expect(desk.isle.shown?.title == "A new sign-in")
    desk.isle.shown?.act?()
    #expect(desk.top.place == .devices)
    #expect(Delegate.comes("asks", "Claude asks", "", nil, at: desk) == [])
  }

  @Test func noKeysBeforeFaceIDLooked() async throws {
    struct Face: Biometry {
      var isThere: Bool { true }
      func knows(_ why: String) async -> Bool { true }
    }
    let pocket = Connected.Pocket()
    let lock = Lock(in: pocket, rounds: 10, biometry: Face())
    #expect(await lock.choose("123456"))
    #expect(await lock.useFace(true, why: ""))
    lock.close()
    #expect(lock.waitsForFace)
    lock.useKeys()
    #expect(lock.face == .keys && !lock.waitsForFace)
  }
  /// The keychain could not be read as the app was started in the background.
  @Test func aLockThatCouldNotBeReadIsReadAgain() async throws {
    let pocket = Connected.Pocket()
    #expect(await Lock(in: pocket, rounds: 10).choose("123456"))
    let all = pocket.all
    pocket.all = [:]
    let lock = Lock(in: pocket, rounds: 10)
    #expect(!lock.isLocked)
    pocket.all = all
    lock.comesBack()
    #expect(lock.isLocked)
  }
}

@MainActor enum Connected {
  struct NotThere: Error {}
  final class Pocket: Vault, @unchecked Sendable {
    nonisolated(unsafe) var all: [String: Data] = [:]
    nonisolated func data(for key: String) -> Data? { all[key] }
    nonisolated func set(_ data: Data?, for key: String) -> Bool {
      all[key] = data
      return true
    }
    nonisolated init() {}
  }
  static func desk(_ world: World, pace: Moi.Pace = Moi.Pace()) async throws -> (Desk, Lock) {
    let pocket = Pocket()
    let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
    let moi = Moi(transport: world, sockets: world, vault: pocket, folder: folder, pace: pace)
    let address = try Address(typed: World.address)
    #expect(Account(address: address, token: World.token).keep(in: pocket))
    let (lock, choices) = (Lock(in: pocket, rounds: 10), Choices(in: nil))
    let ringer = Ringer(choices)
    let desk = Desk(moi, lock: lock, choices: choices, ringer: ringer)
    ringer.begins(with: moi)
    await moi.start()
    guard await soon({ moi.canAsk && moi.about != nil && moi.settings.digits != nil }) else {
      throw NotThere()
    }
    return (desk, lock)
  }
  static func soon(_ it: () -> Bool) async -> Bool {
    for _ in 0..<500 {
      if it() { return true }
      try? await Task.sleep(for: .milliseconds(10))
    }
    return it()
  }
}
