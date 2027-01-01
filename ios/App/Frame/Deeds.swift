import Core
import SwiftUI

// Every button of the server's, with what is asked first, the passcode where it takes one, and what is said afterwards.
extension Desk {
  /// Does it, and says what went wrong. Nil where nothing came of it.
  @discardableResult
  func does(_ deed: Deed, passcode: String? = nil) async -> Answer? {
    guard moi.takes(deed), !moi.isAtWork(deed) else { return nil }
    return says(await moi.press(deed, passcode: passcode)) { await self.does(deed) }
  }

  /// What came of it, in words; nothing where it is done.
  @discardableResult
  func says(_ outcome: Outcome, again: (@MainActor @Sendable () async -> Void)? = nil) -> Answer? {
    switch outcome {
    case .done(let answer): return answer
    case .refused(let sentence): refused(sentence, again: again)
    case .older: refused(Core.Say.older)
    case .noPasscode:
      refused("Your server has none yet. Choose one first.") { self.go(.passcode) }
    case .noSignal: refused("No signal.", again: again)
    case .notAnswering: refused("Your server isn't answering.", again: again)
    case .wrongPasscode: refused("Not that one.")
    case .wait(let until):
      refused(Core.Say.tooMany(Int(until.timeIntervalSinceNow)))
    case .unsure: notKnown()
    case .needsPasscode, .busy, .signedOut: break
    }
    return nil
  }
  /// The same for where no page is: a notification, a shortcut. Nil where it is done.
  static func words(_ outcome: Outcome) -> String? {
    switch outcome {
    case .done: nil
    case .unsure: "No answer came. Open moi to see how it stands."
    case .busy: "It is at work already."
    case .refused(let sentence): sentence
    case .noSignal: "No signal."
    case .signedOut: "moi isn't connected."
    case .older: Core.Say.older
    case .wait(let until): Core.Say.tooMany(Int(until.timeIntervalSinceNow))
    default: "Your server isn't answering."
    }
  }

  private func sure(_ title: String, _ line: String, _ verb: String, yes: @escaping () -> Void) {
    Feel.play(.warning, .paper)
    asks(.sure(Question(title: title, line: line, verb: verb, yes: yes)))
  }

  /// The passcode is asked for, and `work` is done with it. Wrong: the same keypad stays. `work` calls `accepted` as
  /// soon as the server took it.
  func prove(
    _ title: String, _ line: String, stay: String = "Stay",
    digits: @escaping (Int) -> Void = { _ in },
    wrong: @escaping () -> Void = {}, off: @escaping () -> Void = {},
    _ work: @escaping (String, @escaping @MainActor () -> Void) async -> Outcome
  ) {
    guard let length = all.settings.digits else {
      says(.noPasscode)
      return off()
    }
    Feel.play(.tap)
    var ask: Ask!
    ask = Ask(
      title, line, stay: stay, length: length,
      look: { [weak self] typed in
        guard let self, let ask else { return }
        let how = await self.tries(ask) { await work(typed) { self.accepted(ask) } }
        guard let how else { return }
        switch how {
        case .wrongPasscode:
          wrong()
          ask.typing.fail()
        case .wait(let until):
          wrong()
          ask.typing.fail("")
          ask.typing.rests = until
        default:
          self.accepted(ask)
        }
      }, digits: digits, off: off)
    asks(.keypad(ask))
  }

  /// The same for one deed: nil when it was called off. What went wrong afterwards is the caller's to say.
  func prove(
    _ title: String, _ line: String, stay: String = "Stay",
    digits: @escaping (Int) -> Void = { _ in },
    wrong: @escaping () -> Void = {}, accepted: @escaping @MainActor () -> Void = {}, _ deed: Deed
  ) async -> Outcome? {
    await withCheckedContinuation { (then: CheckedContinuation<Outcome?, Never>) in
      prove(
        title, line, stay: stay, digits: digits, wrong: wrong, off: { then.resume(returning: nil) }
      ) { passcode, went in
        let how = await self.moi.press(deed, passcode: passcode) {
          accepted()
          went()
        }
        switch how {
        case .wrongPasscode, .wait: break
        default:
          went()
          then.resume(returning: how)
        }
        return how
      }
    }
  }

  /// With the passcode, and what went wrong in words.
  private func proven(_ title: String, _ line: String, stay: String = "Stay", _ deed: Deed) async
    -> Answer?
  {
    guard let how = await prove(title, line, stay: stay, deed) else { return nil }
    return says(how)
  }

  // MARK: Apps

  func restart(_ app: ServerApp) {
    let who = app.state == .up ? app.busyWords.map { " " + $0 } ?? "" : ""
    sure("Restart \(app.name)?", "It is away for about 20 seconds.\(who)", "Restart it") {
      Task { await self.does(.restart(app.id)) }
    }
  }
  func stop(_ app: ServerApp) {
    sure("Stop \(app.name)?", "It stays off, after a restart of the server too.", "Stop it") {
      Task {
        guard await self.does(.stop(app.id)) != nil else { return }
        self.undo("\(app.name) is off.") { await self.does(.start(app.id)) }
      }
    }
  }
  func start(_ app: ServerApp) { Task { await does(.start(app.id)) } }
  func update(_ app: ServerApp) { Task { await does(.update(app.id)) } }
  func updateAll() { Task { await does(.updateAll) } }
  func watch(_ app: ServerApp) { Task { await does(.watch(app.id)) } }
  func unwatch(_ app: ServerApp) {
    Task {
      guard await does(.unwatch(app.id)) != nil else { return }
      undo("Nobody watches \(app.name).") { await self.does(.watch(app.id)) }
    }
  }
  /// For how long is asked first.
  func mute(_ app: ServerApp) {
    Feel.play(.tap)
    asks(.mute(app))
  }
  func muted(_ app: ServerApp, _ how: Deed.Mute) {
    Task {
      guard await does(.mute(app.id, how)) != nil else { return }
      undo("\(app.name) doesn't ring for now.") { await self.does(.mute(app.id, .off)) }
    }
  }
  func ring(_ app: ServerApp) { Task { await does(.mute(app.id, .off)) } }

  // MARK: Questions

  func answer(_ need: Need, yes: Bool) {
    Task {
      guard yes else {
        await does(.answer(need.id, yes: false))
        return
      }
      let title = (need.question ?? need.title).trimmingCharacters(in: ["?", "."]) + "?"
      if await proven(
        title, "moi keeps a copy, and Logs can undo it. Your passcode is the yes.",
        .answer(need.id, yes: true)) != nil
      {
        Feel.play(.success, .up)
        done("Removed.", "Logs can undo it.")
      }
    }
  }
  /// True when it is denied.
  func deny(_ it: Approval, reason: String) async -> Bool {
    await does(.deny(it.id, reason: reason)) != nil
  }

  // MARK: Sessions

  func end(session: Grant) {
    Task { if await does(.endSession(session.id)) != nil { Feel.play(.thud, .peel) } }
  }
  /// True when it ended.
  @discardableResult
  func end(window: SessionWindow) async -> Bool {
    guard await does(.end(window.kind, of: window.grant)) != nil else { return false }
    Feel.play(.thud, .peel)
    return true
  }
  func more(_ window: SessionWindow) {
    Task {
      if await proven(
        "One hour more?", "It writes without asking until then.", stay: "Not now",
        .hourMore(window.grant)) != nil
      {
        Feel.play(.success, .register)
      }
    }
  }
  func root(_ grant: Grant, hours: Int) {
    Task {
      guard
        await proven(
          "Root for \(hours == 1 ? "1 hour" : "\(hours) hours")?",
          "\(grant.name) runs commands as root on this server, without asking.", stay: "Not now",
          .root(grant.id, hours: hours)) != nil
      else { return }
      go(.root(grant.id))
    }
  }

  // MARK: The server

  func backUp() { Task { await does(.backUp) } }

  /// Its value, for half a minute on the screen.
  func show(_ secret: Secret) async -> String? {
    await proven(
      "Show \(secret.name)'s secret?", "For half a minute, on this screen.", stay: "Not now",
      .show(secret: secret.id))?.value
  }
  enum Tried: Equatable {
    case works, calledOff
    /// To stand under the field: the old one stays.
    case not(String)
  }
  func set(_ secret: Secret, to value: String) async -> Tried {
    guard
      let how = await prove(
        "Replace \(secret.name)'s secret?",
        "moi tries the new one first. The old one stays until it works.", stay: "Not yet",
        .set(secret: secret.id, to: value))
    else { return .calledOff }
    if how.isDone { return .works }
    if case .refused(let sentence) = how {
      Feel.play(.error, .no)
      return .not(sentence)
    }
    says(how)
    return .calledOff
  }
  func undo(_ change: Change) { if let code = change.undo { undo(code: code) } }
  func undo(code: String) {
    Task {
      if await proven("Take it back?", "It will be as it was before.", .undo(code)) != nil {
        Feel.play(.success, .up)
      }
    }
  }
  func earlier() { Task { await does(.earlier) } }
  func wake() { Task { await does(.wake) } }
  func sleep() { Task { await does(.sleep) } }
  func updateDevbox() { Task { await does(.updateDevbox) } }

  // MARK: The context link

  /// It goes to the clipboard. True when it is there.
  @discardableResult
  func link() async -> Bool {
    guard let answer = await does(.link), let address = answer.link else { return false }
    keepsForAnHour(address)
    Feel.play(.success, .register)
    undo("Copied: the context link, open for an hour.", label: "End it") {
      guard let id = answer.id ?? self.all.settings.link?.id else { return }
      if await self.does(.end(link: id)) != nil {
        self.done("Ended.", "The link shows nothing until you copy it again.")
      }
    }
    return true
  }
  /// On the clipboard, for as long as the link is open.
  func keepsForAnHour(_ link: String) {
    UIPasteboard.general.setItems(
      [["public.utf8-plain-text": link]],
      options: [.expirationDate: Date.now.addingTimeInterval(3600)])
  }
  /// Whether the lock is open, or was opened in that time.
  func isOpened(within time: Duration) async -> Bool {
    let end = ContinuousClock.now + time
    while lock.isDue {
      guard ContinuousClock.now < end else { return false }
      try? await Task.sleep(for: .milliseconds(200))
    }
    return true
  }
  func endLink(_ id: String) { Task { await does(.end(link: id)) } }
  func newAddress() {
    sure(
      "Make a new address?", "The one you have never shows anything again, wherever it was pasted.",
      "New address"
    ) {
      Task {
        if await self.does(.newAddress) != nil {
          self.done("A new address.", "It is closed until you copy it.")
        }
      }
    }
  }

  // MARK: Who comes in

  func test(device id: String, name: String) {
    Task {
      if await does(.test(device: id)) != nil {
        done("The test is on its way.", "\(name) rings in a moment.")
      }
    }
  }
  /// What an older server refuses to every token is not asked a passcode for.
  private func allowed() -> Bool {
    guard moi.about?.takesPasscode == true else {
      refused(Core.Say.older)
      return false
    }
    return true
  }
  func signOut(_ device: ServerSettings.Device) {
    guard allowed() else { return }
    Task {
      if await proven(
        "Sign out \(device.name)?", "It asks for the passcode again, and rings no more.",
        .signOut(device: device.id)) != nil
      {
        Feel.play(.thud, .peel)
        done("\(device.name) is signed out.")
      }
    }
  }
  func signOutEverywhere() {
    guard allowed() else { return }
    prove(
      "Sign out everywhere?",
      "Every browser asks for the passcode again. Tokens go on working, this iPhone's too."
    ) { passcode, accepted in
      let how = await self.moi.signOutEverywhere(passcode: passcode)
      if how.isDone {
        accepted()
        Feel.play(.thud, .peel)
        self.done("Every browser is signed out.")
      } else if how != .wrongPasscode {
        if case .wait = how { return how }
        accepted()
        self.says(how)
      }
      return how
    }
  }
  func remove(_ passkey: ServerSettings.Passkey) {
    guard allowed() else { return }
    Task {
      if await proven(
        "Remove “\(passkey.name)”?", "Whoever came in with it is signed out.",
        .remove(passkey: passkey.id)) != nil
      {
        Feel.play(.thud, .peel)
      }
    }
  }
  /// The new token, this once.
  func makeToken(_ name: String) async -> Answer? {
    guard allowed() else { return nil }
    return await proven(
      "A token for “\(name)”?", "Whoever has it can do what you can do in the app.",
      .makeToken(name))
  }
  func stop(_ token: ServerSettings.Token) {
    guard allowed() else { return }
    Task {
      if await proven(
        "Stop “\(token.name)”?",
        "Whatever uses it is shut out at once. This can't be undone.", .stop(token: token.id))
        != nil
      {
        Feel.play(.thud, .peel)
      }
    }
  }
}

extension Outcome {
  /// The passcode was not taken, and another can be typed.
  var isAnotherTry: Bool {
    switch self {
    case .wrongPasscode, .wait: true
    default: false
    }
  }
}
