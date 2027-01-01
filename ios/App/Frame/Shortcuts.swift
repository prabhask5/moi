import AppIntents
import Core
import Standards

/// An app of the server's, for Shortcuts and Siri.
struct AppOfYours: AppEntity {
  static let typeDisplayRepresentation: TypeDisplayRepresentation = "App"
  static let defaultQuery = AppsOfYours()
  let id: String
  let name: String
  var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(name)") }
}
struct AppsOfYours: EnumerableEntityQuery {
  func allEntities() async throws -> [AppOfYours] {
    (Glance.kept(in: Standards.shared)?.apps ?? []).map { AppOfYours(id: $0.id, name: $0.name) }
  }
  func entities(for ids: [String]) async throws -> [AppOfYours] {
    try await allEntities().filter { ids.contains($0.id) }
  }
  func suggestedEntities() async throws -> [AppOfYours] { try await allEntities() }
}

struct WhatNeedsMe: AppIntent {
  static let title: LocalizedStringResource = "What needs me"
  static let description = IntentDescription("What waits for you on your server.")
  func perform() async throws -> some IntentResult & ReturnsValue<[String]> & ProvidesDialog {
    let needs = await Glance.read(in: Standards.shared)?.needs ?? []
    let words = needs.isEmpty ? "Nothing needs you." : needs.joined(separator: ". ") + "."
    return .result(value: needs, dialog: "\(words)")
  }
}

struct RestartAnApp: AppIntent {
  static let title: LocalizedStringResource = "Restart an app"
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication
  static let openAppWhenRun = true
  @Parameter(title: "App") var app: AppOfYours
  func perform() async throws -> some IntentResult {
    try await requestConfirmation(dialog: "Restart \(app.name)? It is away for about 20 seconds.")
    await Ways.opens?("/apps/\(app.id)")
    if let wrong = await Ways.does?(.restart(app.id)) { throw WontDo(words: wrong) }
    return .result()
  }
}

struct UpdateAnApp: AppIntent {
  static let title: LocalizedStringResource = "Update an app"
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication
  static let openAppWhenRun = true
  @Parameter(title: "App") var app: AppOfYours
  func perform() async throws -> some IntentResult {
    await Ways.opens?("/apps/\(app.id)")
    if let wrong = await Ways.does?(.update(app.id)) { throw WontDo(words: wrong) }
    return .result()
  }
}

struct CopyTheLink: AppIntent {
  static let title: LocalizedStringResource = "Copy the context link"
  static let description = IntentDescription("It is open for an hour.")
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication
  static let openAppWhenRun = true
  func perform() async throws -> some IntentResult {
    if let wrong = await Ways.does?(.link) { throw WontDo(words: wrong) }
    return .result()
  }
}

struct MoiShortcuts: AppShortcutsProvider {
  static var appShortcuts: [AppShortcut] {
    AppShortcut(
      intent: WhatNeedsMe(), phrases: ["What needs me in \(.applicationName)"],
      shortTitle: "What needs me", systemImageName: "phone.fill")
    AppShortcut(
      intent: BackUpNow(), phrases: ["Back up with \(.applicationName)"], shortTitle: "Back up now",
      systemImageName: "externaldrive.fill")
    AppShortcut(
      intent: RestartAnApp(), phrases: ["Restart an app in \(.applicationName)"],
      shortTitle: "Restart an app", systemImageName: "arrow.clockwise")
    AppShortcut(
      intent: UpdateAnApp(), phrases: ["Update an app in \(.applicationName)"],
      shortTitle: "Update an app", systemImageName: "shippingbox.fill")
    AppShortcut(
      intent: CopyTheLink(), phrases: ["Copy the context link of \(.applicationName)"],
      shortTitle: "Copy the context link", systemImageName: "link")
  }
}
