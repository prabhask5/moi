import Foundation

/// Where one can be in moi. The same paths are in notifications, widgets and links.
enum Place: Hashable {
  case home, apps, terminal, sessions, server
  case app(String)
  case approval(String)
  case writes(String)
  case root(String)
  case letIn
  case metrics, backups, adguard, secrets, logs, devbox
  case secret(String)
  case settings, connection, lock, notifications, passcode, devices, tokens, links, about
  case ring, offer
  case missing(String)

  /// The five places of the bar, in its order.
  static let tabs: [Place] = [.home, .apps, .terminal, .sessions, .server]

  init(path: String) {
    let parts = path.split(separator: "?").first.map {
      $0.split(separator: "/").map { String($0).removingPercentEncoding ?? String($0) }
    }
    let p = parts ?? []
    switch (p.first, p.count) {
    case (nil, _): self = .home
    case ("apps", 1): self = .apps
    case ("apps", 2): self = .app(p[1])
    case ("terminal", 1): self = .terminal
    case ("mcp-sessions", 1): self = .sessions
    case ("mcp-sessions", 3) where p[2] == "writes": self = .writes(p[1])
    case ("mcp-sessions", 3) where p[2] == "root": self = .root(p[1])
    case ("server", 1): self = .server
    case ("server", 3) where p[1] == "secrets": self = .secret(p[2])
    case ("approve", 2): self = .approval(p[1])
    case ("let-in", _): self = .letIn
    case ("ring", 1): self = .ring
    case ("offer", 1): self = .offer
    default: self = Self.plain[p.joined(separator: "/")] ?? .missing(path)
    }
  }

  private static let plain: [String: Place] = [
    "server/metrics": .metrics, "server/backups": .backups, "server/adguard": .adguard,
    "server/secrets": .secrets, "server/logs": .logs, "server/devbox": .devbox,
    "settings": .settings, "settings/connection": .connection, "settings/lock": .lock,
    "settings/notifications": .notifications, "settings/passcode": .passcode,
    "settings/devices": .devices, "settings/tokens": .tokens, "settings/links": .links,
    "settings/about": .about,
  ]

  /// Which of the bar's places it belongs to; none for Settings.
  var tab: Place? {
    switch self {
    case .home, .approval: .home
    case .apps, .app: .apps
    case .terminal: .terminal
    case .sessions, .writes, .root, .letIn: .sessions
    case .server, .metrics, .backups, .adguard, .secrets, .secret, .logs, .devbox: .server
    default: nil
    }
  }

  /// Where *back* leads when the page was opened from outside.
  var parent: Place {
    switch self {
    case .connection, .lock, .notifications, .passcode, .devices, .tokens, .links, .about: .settings
    case .offer: .lock
    case .secret: .secrets
    default: tab ?? .home
    }
  }

  /// What VoiceOver calls it.
  var name: String {
    switch self {
    case .home: "Home"
    case .apps: "Apps"
    case .terminal: "Terminal"
    case .sessions: "MCP"
    case .server: "Server"
    case .secrets: "Secrets"
    case .settings: "Settings"
    case .lock: "Lock"
    default: "the page before"
    }
  }
}
