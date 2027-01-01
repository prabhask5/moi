import ActivityKit
import Foundation

/// What goes on after moi is left: a question that waits, a window that is open, an update, a backup, a start. The server
/// writes the same words; its name must match to the letter.
nonisolated struct MoiActivityAttributes: ActivityAttributes, Sendable {
  struct ContentState: Codable, Hashable, Sendable {
    var state: String
    var title: String
    var text: String
    /// 0 to 1, or nil where nobody knows.
    var done: Double?
    /// Seconds since 1970.
    var startedAt: Int?
    var endsAt: Int?
    /// Grows with each that is sent.
    var version: Int?

    enum CodingKeys: String, CodingKey {
      case state, title, text, done, version
      case startedAt = "started_at"
      case endsAt = "ends_at"
    }
    var isOver: Bool { ["ended", "done", "failed"].contains(state) }
  }
  /// `approval`, `window`, `update`, `backup`, `boot`.
  var what: String
  /// `approval:<id>`
  var about: String
  /// The page of it.
  var url: String
}
