import Foundation

/// What goes on and can stand on the Lock Screen, in the words of the server's own pushes: one that the app begins and
/// the server goes on with does not change its words on the way.
public struct Going: Identifiable, Hashable, Sendable {
  public enum What: String, Sendable { case approval, window, update, backup, boot }
  public let what: What
  /// Which one: `approval:<id>`. By this it is registered for pushes.
  public let about: String
  /// The page it opens.
  public let url: String
  public let state: String
  public let title: String
  public let text: String
  /// 0 to 1, or nil where nobody knows.
  public let done: Double?
  public let startedAt: Int?
  public let endsAt: Int?
  public var id: String { about }

  /// All there are now. `approvals` and `ran` are what the app has read of them.
  public static func all(
    _ it: Everything, now: Int, approvals: [String: Approval] = [:], ran: [String: [Ran]] = [:]
  ) -> [Going] {
    var out: [Going] = []
    for need in it.needs {
      guard case .approval(let who, let until) = need.kind, until ?? .max > now else { continue }
      let known = approvals[need.id]
      let changes = known?.changes.count { !$0.isDropped } ?? 0
      out.append(
        Going(
          what: .approval, about: "approval:\(need.id)", url: "/approve/\(need.id)", state: "waits",
          title: known.map(\.asks) ?? need.title,
          text: changes == 0 ? who : "\(who): \(Say.plural(changes, "change", "changes"))",
          done: nil, startedAt: known?.at, endsAt: until))
    }
    for window in it.sessions.windows where window.until > now {
      let isRoot = window.kind == .root
      let what =
        isRoot
        ? Say.plural(window.changes, "command", "commands")
        : Say.plural(window.changes, "change", "changes")
      let newest = isRoot ? ran[window.page]?.first?.command : nil
      out.append(
        Going(
          what: .window, about: "window:\(window.id)", url: window.page, state: "open",
          title: Say.title(window), text: newest ?? what + " so far", done: nil,
          startedAt: window.from, endsAt: window.until))
    }
    for app in it.apps where app.state == .updating {
      guard let work = app.work else { continue }
      let versions = app.version.flatMap { old in app.next.map { " \(old) → \($0)" } } ?? ""
      out.append(
        Going(
          what: .update, about: "update:\(app.id)", url: "/apps/\(app.id)", state: "running",
          title: app.name + versions, text: work.step, done: work.done, startedAt: nil, endsAt: nil)
      )
    }
    if let running = it.backups?.running {
      let step =
        running.steps.indices.contains(running.done) ? running.steps[running.done].name : ""
      let sent = running.bytes.flatMap { $0 > 0 ? ", " + Say.sizes($0, running.bytesAll) : nil }
      out.append(
        Going(
          what: .backup, about: "backup", url: "/server/backups", state: "running",
          title: "Backing up", text: step + (step.hasPrefix("To ") ? sent ?? "" : ""),
          done: running.share, startedAt: nil, endsAt: running.left.map { now + $0 }))
    }
    if let boot = it.boot {
      let watched = it.apps.filter { $0.state != .stopped && $0.state != .unwatched }
      let away = watched.filter { $0.state != .up }.map(\.name)
      let text =
        switch away.count {
        case 0: ""
        case 1: "\(away[0]) is still away"
        case 2: "\(away[0]) and \(away[1]) are still away"
        default: "\(away.count) of \(watched.count) are still away"
        }
      let back = Double(watched.count - away.count) / Double(max(watched.count, 1))
      out.append(
        Going(
          what: .boot, about: "boot", url: "/", state: away.isEmpty ? "done" : "running",
          title: away.isEmpty ? "Everything is up" : "The server is starting", text: text,
          done: watched.isEmpty ? 1 : back, startedAt: boot.at, endsAt: nil))
    }
    return out
  }
}
