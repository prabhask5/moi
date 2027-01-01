import Foundation
import Observation
import Wire

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// Terminal: the server's own shell. The server's passcode opens it with a pass, which is good while Terminal is shown
/// and for a quarter of an hour after it. The pass is in memory alone.
@MainActor @Observable
public final class Shell {
  /// The line while Terminal is shown.
  public private(set) var line: Line?
  /// The command another page asked for: typed once the shell is there, and not sent.
  @ObservationIgnored public var command: String? {
    didSet {
      guard let command, let line else { return }
      line.types(command)
      self.command = nil
    }
  }

  @ObservationIgnored private weak var moi: Moi?
  @ObservationIgnored private let sockets: any Sockets
  @ObservationIgnored private let rules: Line.Rules
  @ObservationIgnored private var pass: String?
  @ObservationIgnored private var left: ContinuousClock.Instant?

  init(_ moi: Moi, sockets: any Sockets, rules: Line.Rules) {
    self.moi = moi
    self.sockets = sockets
    self.rules = rules
  }

  /// *Open Terminal?* is to be asked first.
  public var needsPasscode: Bool {
    guard pass != nil, line?.state != .locked else { return true }
    guard let left, let moi else { return false }
    return .now - left > .seconds(moi.terminalLock)
  }

  /// With the passcode, or without where the pass is still good. Then `line` is there, and its first size opens it.
  public func open(passcode: String? = nil) async -> Outcome {
    guard let moi, let address = moi.address else { return .signedOut }
    if let passcode {
      let it = await moi.press(.terminal, passcode: passcode)
      guard case .done(let answer) = it else { return it }
      guard let new = answer.pass else { return .refused(Say.doesNotFit) }
      pass = new
    } else if needsPasscode {
      return .needsPasscode
    }
    guard let pass else { return .needsPasscode }
    left = nil
    line?.close()
    // (who it is comes first in the line and is in no address and no header: others write those down)
    let new = Line(
      URLRequest(url: address.url("terminal/live")), talk: Self.talk(pass), rules: rules,
      sockets: sockets)
    if let command { new.types(command) }
    command = nil
    line = new
    return .done(Answer())
  }

  /// Another page is shown.
  public func leave() {
    guard line != nil else { return }
    line?.close()
    line = nil
    left = .now
  }

  /// The server is no more, or the app was locked out: nothing is kept.
  func end() {
    line?.close()
    line = nil
    pass = nil
    left = nil
    command = nil
  }

  private static func talk(_ pass: String) -> Line.Talk {
    let size = { @Sendable (it: Line.Size) -> JSON in
      [.int(Int64(it.columns)), .int(Int64(it.rows))]
    }
    return Line.Talk(
      hello: { ["pass": .text(pass), "size": size($0)] }, resized: { ["size": size($0)] },
      another: ["new": true],
      hears: {
        if $0.flag("ended") { return .ended }
        return $0.words("error").map { .failed(Self.sentence($0)) } ?? .nothing
      })
  }
  private nonisolated static func sentence(_ words: String) -> String {
    let it = Say.capital(words)
    return it.hasSuffix(".") ? it : it + "."
  }
}
