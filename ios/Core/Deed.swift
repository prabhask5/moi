import Foundation
import Wire

/// A button of the server's: what to do, and what it is about. By its `key` the server says that it is at work, on
/// every device. Never printed whole: a new secret may be in it.
public struct Deed: Hashable, Sendable {
  public let what: String
  public let about: [String: JSON]

  public init(_ what: String, _ about: [String: String] = [:]) {
    self.init(what, all: about.mapValues(JSON.text))
  }
  public init(_ what: String, all about: [String: JSON]) {
    self.what = what
    self.about = about
  }

  /// As the server names it in `doing`: `apps restart:photos`.
  public var key: String {
    for name in ["id", "app", "grant", "code", "device"] {
      if let it = about[name]?.text { return what + ":" + it }
    }
    return what
  }

  // MARK: All there are

  public static func restart(_ app: String) -> Deed { Deed("apps restart", ["app": app]) }
  public static func stop(_ app: String) -> Deed { Deed("apps stop", ["app": app]) }
  public static func start(_ app: String) -> Deed { Deed("apps start", ["app": app]) }
  public static func update(_ app: String) -> Deed { Deed("updates now", ["app": app]) }
  public static let updateAll = Deed("updates now")
  public static func unwatch(_ app: String) -> Deed { Deed("monitors pause", ["app": app]) }
  public static func watch(_ app: String) -> Deed { Deed("monitors resume", ["app": app]) }
  public enum Mute: String, Sendable {
    case hour = "1h"
    case morning, off
    case untilUp = "up"
  }
  public static func mute(_ app: String, _ how: Mute) -> Deed {
    Deed("monitors mute", ["app": app, "for": how.rawValue])
  }
  /// `hours`: and then let it write without asking. `secrets`: what it asked for, by name.
  public static func approve(_ it: Approval, hours: Int? = nil, secrets: [String: String] = [:])
    -> Deed
  {
    var about: [String: JSON] = ["id": .text(it.id), "shown": .text(it.shown)]
    if let hours, hours > 0 { about["hours"] = .int(Int64(hours)) }
    if !secrets.isEmpty { about["secrets"] = .object(secrets.mapValues(JSON.text)) }
    return Deed("approve", all: about)
  }
  public static func deny(_ approval: String, reason: String = "") -> Deed {
    let words = reason.trimmingCharacters(in: .whitespacesAndNewlines)
    return Deed("deny", words.isEmpty ? ["id": approval] : ["id": approval, "reason": words])
  }
  public static func answer(_ need: String, yes: Bool) -> Deed {
    Deed("answer", all: ["id": .text(need), "yes": .bool(yes)])
  }
  public static func endSession(_ grant: String) -> Deed { Deed("mcp revoke", ["grant": grant]) }
  public static func end(_ kind: SessionWindow.Kind, of grant: String) -> Deed {
    Deed("window end", ["grant": grant, "kind": kind.rawValue])
  }
  public static func hourMore(_ grant: String) -> Deed { Deed("window more", ["grant": grant]) }
  public static func root(_ grant: String, hours: Int) -> Deed {
    Deed("window root", all: ["grant": .text(grant), "hours": .int(Int64(hours))])
  }
  public static let backUp = Deed("backup")
  /// Its answer has the `value`.
  public static func show(secret id: String) -> Deed { Deed("secret show", ["id": id]) }
  public static func set(secret id: String, to value: String) -> Deed {
    Deed("secret set", ["id": id, "value": value])
  }
  public static func undo(_ code: String) -> Deed { Deed("undo", ["code": code]) }
  public static let earlier = Deed("log earlier")
  public static let wake = Deed("devbox wake")
  public static let sleep = Deed("devbox sleep")
  public static let updateDevbox = Deed("devbox update")
  /// Its answer has the `link`, and the `id` to end it by.
  public static let link = Deed("context share")
  public static func end(link id: String) -> Deed { Deed("context share revoke", ["id": id]) }
  public static let newAddress = Deed("context share new-address")
  public static func test(device id: String) -> Deed { Deed("app devices test", ["device": id]) }
  public static func signOut(device id: String) -> Deed { Deed("device out", ["id": id]) }
  public static func remove(passkey id: String) -> Deed { Deed("passkey remove", ["id": id]) }
  /// Its answer has the `token` and the `address`, this once.
  public static func makeToken(_ name: String) -> Deed { Deed("token make", ["name": name]) }
  public static func stop(token id: String) -> Deed { Deed("token stop", ["id": id]) }
  /// Its answer has the `pass`. `Shell.open` does it.
  public static let terminal = Deed("terminal")

  // MARK: What it takes

  /// The server's passcode goes with it, typed for this alone.
  public var asksPasscode: Bool {
    switch what {
    case "answer": about["yes"] == .bool(true)
    case "approve", "window more", "window root", "secret show", "secret set", "undo", "terminal":
      true
    default: isAboutWhoComesIn
    }
  }
  /// An older server refuses these to every token, also with the passcode.
  public var isAboutWhoComesIn: Bool {
    ["device out", "passkey remove", "token make", "token stop"].contains(what)
  }

  /// It cannot be pressed while that is at work: what is done to one app is done one after another, and so is what is
  /// done to devbox.
  public func waits(for other: String) -> Bool {
    guard let mine = Self.room(key), let its = Self.room(other) else { return false }
    // an update of all may be at any app
    return mine == its
      || (key == "updates now" && other.hasPrefix("updates now:"))
      || (other == "updates now" && mine.hasPrefix("app "))
  }
  private static func room(_ key: String) -> String? {
    if key.hasPrefix("devbox ") { return "devbox" }
    if key == "updates now" { return "updates" }
    for what in ["apps restart:", "apps stop:", "apps start:", "updates now:"]
    where key.hasPrefix(what) {
      return "app " + key.dropFirst(what.count)
    }
    return nil
  }
}

extension Deed: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
  public var description: String { "Deed(\(key))" }
  public var debugDescription: String { description }
  public var customMirror: Mirror { Mirror(self, children: ["key": key]) }
}

/// What an act was answered with. What is in it is shown this once, and is never kept or printed.
public struct Answer: Sendable, Equatable {
  /// The value of a secret.
  public var value: String?
  /// The context link, and the id to end it by.
  public var link: String?
  public var id: String?
  public var token: String?
  public var address: String?
  public var pass: String?
  public init() {}
  /// It has what was asked for, and there is nothing more to wait for.
  var isAll: Bool { value != nil || link != nil || token != nil || pass != nil }
}

extension Answer: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
  public var description: String { "Answer" }
  public var debugDescription: String { description }
  public var customMirror: Mirror { Mirror(self, children: []) }
}

/// How something that was pressed ended.
public enum Outcome: Sendable, Equatable {
  /// It is done, and what the app shows has it.
  case done(Answer)
  /// The server took it, or may have, and how it ended is not known: it started again meanwhile, or no answer came. The
  /// state was read again: say nothing but what it shows, and do not send it again.
  case unsure
  /// The server said no, in a sentence to show: *That was not done.*
  case refused(String)
  /// *Not that one.*
  case wrongPasscode
  /// Too many tries, everybody's together. Until then, by the phone's clock, the keys rest: `Say.tooMany`.
  case wait(until: Date)
  /// It goes with the passcode alone: ask for it, and press again with it.
  case needsPasscode
  /// The server has none yet.
  case noPasscode
  /// The server is too old for it: `Say.older`.
  case older
  /// Nothing was sent.
  case noSignal
  /// The server was not reached. Nothing was done.
  case notAnswering
  /// The same is at work already, or something in its way is. Nothing was sent.
  case busy
  /// The token is no good any more, or was forgotten meanwhile.
  case signedOut

  public var isDone: Bool { if case .done = self { true } else { false } }
}
