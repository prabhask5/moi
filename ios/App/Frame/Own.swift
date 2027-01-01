import Core
import SwiftUI
import UniformTypeIdentifiers
import Wire

// What is done on this iPhone and not by a button of the server's.
extension Desk {
  func goesToTop() { toTop += 1 }

  /// A token: it leaves the clipboard after a minute, and never reaches another device.
  func copySecret(_ text: String) {
    UIPasteboard.general.setItems(
      [[UTType.utf8PlainText.identifier: text]],
      options: [.localOnly: true, .expirationDate: Date.now.addingTimeInterval(60)])
    done("Copied.", "It is gone from the clipboard in a minute.")
  }

  // MARK: Night and day

  /// The other inks come under a squeegee that is pulled down the screen.
  func dusk(to night: Bool) {
    oldPage = Screen.picture()
    choices.night = night
    guard oldPage != nil else { return }
    Feel.play(.rise, .squeegee)
  }

  // MARK: Another server

  func disconnects() {
    asks(
      .sure(
        Question(
          title: "Connect to another server?", line: "What moi keeps on this iPhone is deleted.",
          verb: "Forget it"
        ) { self.moi.forget() }))
    Feel.play(.warning, .paper)
  }

  /// This iPhone's token is stopped with the passcode. Where that can't be, the app forgets it by itself.
  func signsOutHere() {
    guard !away, moi.about?.takesPasscode == true, moi.settings.digits != nil else {
      return disconnects()
    }
    prove("Sign out here?", "This iPhone's token is stopped, and all moi kept here is deleted.") {
      passcode, accepted in
      let how = await self.moi.signOutHere(passcode: passcode)
      switch how {
      case .wrongPasscode, .wait: break
      case .done: accepted()
      default:
        accepted()
        self.says(how)
      }
      return how
    }
  }

  // MARK: Ringing

  var turnsOnRinging: Bool { ringer.isAtWork }
  func letItRing() {
    Task {
      do throws(Ringer.Silent) {
        try await ringer.letItRing()
        Feel.play(.success, .bell)
        done("It rang.")
      } catch {
        refused(error.why)
      }
    }
  }
  /// Turned back where the server did not hear of it.
  func ringsDown(_ on: Bool) {
    choices.ringsDown = on
    Task {
      do throws(Ringer.Silent) { try await ringer.wantsChanged() } catch {
        choices.ringsDown = !on
        refused(error.why)
      }
    }
  }
  func keepsQuiet() {
    Task {
      do throws(Ringer.Silent) { try await ringer.off() } catch { refused(error.why) }
    }
  }
  /// Setting up is over.
  func opensHome() {
    choices.wasAsked = true
    turn(to: .home)
    replaces(.home)
    arrives()
  }

  // MARK: A passcode is chosen

  enum Chooses: Identifiable {
    /// The lock's: switched on, switched off, changed.
    case lock, lockOff, lockAgain
    /// The server's own.
    case server
    var id: Self { self }
  }

  func chooses(_ what: Chooses) {
    Feel.play(.tap, .paper)
    choosing = what
  }

  /// The steps of it, for the page.
  func steps(_ what: Chooses) -> ChoosePage.Steps {
    let new = ("Choose a passcode", "Six digits, or more. It opens moi on this iPhone.")
    let now = ("Your passcode now", "Then you choose another one.")
    let lock = lock
    let knows: (String) async -> Lock.Answer = { await lock.enter($0) }
    switch what {
    case .lock:
      return .init(new: new) { _, code in
        guard await lock.choose(code) else { return .new("The iPhone could not write it down.") }
        if lock.hasFace {
          self.replaces(.offer, all: false)
        } else {
          self.done("Locked with a passcode.", "It asks after five minutes away.")
        }
        return nil
      }
    case .lockOff:
      return .init(
        now: ("Your passcode now", "Then moi opens without it."), nowDigits: lock.digits,
        knows: { code in
          let how = await lock.enter(code)
          if how == .right { lock.switchOff() }
          return how
        }, new: new, isOnlyNow: true, done: { _, _ in nil })
    case .lockAgain:
      return .init(now: now, nowDigits: lock.digits, knows: knows, new: ("The new one", new.1)) {
        _, code in
        guard await lock.choose(code) else { return .new("The iPhone could not write it down.") }
        self.done("Done.", "The passcode before it no longer opens moi here.")
        return nil
      }
    case .server:
      return .init(
        now: now, nowDigits: moi.settings.digits ?? 6,
        new: ("The new one", "Six digits, or more. It opens moi in every browser.")
      ) { was, code in
        let how = await self.moi.choose(passcode: code, now: was ?? "")
        switch how {
        case .done:
          self.done("Done.", "The passcode before it no longer opens moi.")
          return nil
        case .wrongPasscode: return .now("Not that one.")
        case .wait(let until): return .rests(until)
        default:
          self.says(how)
          return .over
        }
      }
    }
  }

  // MARK: What the server tells while moi is open

  func tells(_ news: Moi.News) {
    switch news {
    case .asks(let need):
      guard case .approval(let who, _) = need.kind else { return }
      Feel.play(.warning, .bell)
      guard top.place != .approval(need.id) else { return }
      isle.say(
        Isle.News(
          key: "need \(need.id)", mark: .print(Print(.phone, .b)), title: "\(who) asks",
          words: need.title, button: "See", stays: 8, asks: true
        ) { self.go(.approval(need.id)) })
    case .letIn(let adding):
      Feel.play(.warning, .bell)
      isle.say(
        Isle.News(
          key: "let in", mark: .print(Print(.pencil, .d)), title: "\(adding.app) asks to be let in",
          words: adding.device.map { "On \($0)" }, button: "See", stays: 8, asks: true
        ) { self.go(.letIn) })
    case .down(let app):
      Feel.play(.warning, .down)
      isle.say(
        Isle.News(
          key: "app \(app.id)", mark: .print(Print(.bell, .b)), title: "\(app.name) is down",
          words: app.why ?? "It does not answer.", button: "See", stays: 8, asks: true
        ) { self.go(.app(app.id)) })
    case .up(let app, let after):
      Feel.play(.success, .up)
      let long = after.map { s in
        s < 90 ? "a minute" : Core.Say.roughly(s).replacing(" min", with: " minutes")
      }
      isle.say(
        Isle.News(
          key: "app \(app.id)", mark: .print(Print(.bell, .c)), title: "\(app.name) is up again",
          words: long.map { "It was down for \($0)." }, stays: 3.5))
    case .noSignal:
      guard moi.stage == .open else { return }
      closes()
      Feel.play(.warning, .peel)
      isle.say(
        Isle.News(
          key: "signal", mark: .lamp(false), title: "No signal",
          words: "You see it as it was a minute ago.", stays: 4.5))
    case .notAnswering:
      guard moi.stage == .open else { return }
      closes()
      Feel.play(.warning, .peel)
      isle.say(
        Isle.News(
          key: "signal", mark: .lamp(false), title: "Your server isn't answering",
          words: "Nothing is lost. It keeps trying.", button: "Try now"
        ) { self.moi.tryNow() })
    case .back:
      Feel.play(.success, .register)
      presses += 1
      isle.say(
        Isle.News(
          key: "signal", mark: .lamp(true), title: "Back online", words: "Everything is new again.",
          stays: 3.5))
    case .closedTheDoor:
      Feel.play(.error, .no)
      isle.say(
        Isle.News(
          key: "signal", mark: .lamp(false), title: "Your server closed the door",
          words: "The token was stopped. Another one lets you in.", stays: 12))
    case .newer:
      isle.say(
        Isle.News(
          key: "newer", mark: .print(Print(.tag, .c)), title: "Your server's moi is newer",
          words: "This app can be updated, too.", button: "Look", stays: 8
        ) { self.go(.settings) })
    }
  }

  /// The server is another, or none: nothing of it stays on the screen or on the phone.
  func forgets() {
    drops()
    replaces(.home)
    opened = nil
    lock.switchOff()
    choices.forgets()
    ringer.forgets()
  }
}

enum Screen {
  static var window: UIWindow? {
    UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
  }
  /// Where the field is that is typed into.
  static var field: CGRect? {
    func found(_ view: UIView) -> UIView? {
      if view.isFirstResponder { return view }
      for v in view.subviews { if let it = found(v) { return it } }
      return nil
    }
    guard let window, let it = found(window) else { return nil }
    return it.convert(it.bounds, to: window)
  }
  /// The screen as it is now.
  static func picture() -> UIImage? {
    guard let window, !UIAccessibility.isReduceMotionEnabled else { return nil }
    return UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
      window.drawHierarchy(in: window.bounds, afterScreenUpdates: false)
    }
  }
}
