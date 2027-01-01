import AppIntents
import Foundation

/// What a control, a widget, an activity or a shortcut asks of the app. The app says here what each of them does; what is
/// not the app never does any of it.
@MainActor enum Ways {
  static var opens: (@MainActor (String) -> Void)?
  /// Does it, and says what came of it: nil when it is done.
  static var does: (@MainActor (Ask) async -> String?)?

  nonisolated enum Ask: Sendable, Equatable {
    case deny(String)
    case ends(grant: String, kind: String)
    case backUp
    case restart(String), update(String)
    case link
  }

  nonisolated static func url(_ path: String) -> URL? { URL(string: "moi://open" + path) }
}

/// Opens moi at a page.
struct OpenPage: AppIntent {
  static let title: LocalizedStringResource = "Open a page of moi"
  static let isDiscoverable = false
  static let openAppWhenRun = true
  @Parameter(title: "Page") var path: String

  init() { path = "/" }
  init(_ path: String) { self.path = path }
  @MainActor func perform() async throws -> some IntentResult {
    Ways.opens?(path)
    return .result()
  }
}

struct WontDo: Error, CustomLocalizedStringResourceConvertible {
  let words: String
  var localizedStringResource: LocalizedStringResource { "\(words)" }
}

/// A backup, now. iOS asks for the phone to be unlocked first.
struct BackUpNow: AppIntent {
  static let title: LocalizedStringResource = "Back up now"
  static let description = IntentDescription("Your server makes a backup.")
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication
  static let openAppWhenRun = true
  init() {}
  @MainActor func perform() async throws -> some IntentResult {
    Ways.opens?("/server/backups")
    if let wrong = await Ways.does?(.backUp) { throw WontDo(words: wrong) }
    return .result()
  }
}

/// *Deny* on the Lock Screen: at once, without a reason.
struct DenyIt: LiveActivityIntent {
  static let title: LocalizedStringResource = "Deny"
  static let isDiscoverable = false
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication
  @Parameter(title: "Question") var id: String
  init() { id = "" }
  init(_ id: String) { self.id = id }
  @MainActor func perform() async throws -> some IntentResult {
    if let wrong = await Ways.does?(.deny(id)) { throw WontDo(words: wrong) }
    return .result()
  }
}

/// *End it now* on the Lock Screen.
struct EndIt: LiveActivityIntent {
  static let title: LocalizedStringResource = "End it now"
  static let isDiscoverable = false
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication
  @Parameter(title: "Session") var grant: String
  @Parameter(title: "Kind") var kind: String
  init() {
    grant = ""
    kind = ""
  }
  init(_ grant: String, _ kind: String) {
    self.grant = grant
    self.kind = kind
  }
  @MainActor func perform() async throws -> some IntentResult {
    if let wrong = await Ways.does?(.ends(grant: grant, kind: kind)) { throw WontDo(words: wrong) }
    return .result()
  }
}
