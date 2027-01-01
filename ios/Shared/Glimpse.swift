import Foundation
import Standards

/// What widgets show: a few words and numbers of the last state, in the keychain the app shares with them.
nonisolated struct Glimpse: Codable, Sendable {
  struct App: Codable, Sendable, Identifiable {
    var id: String
    var name: String
    var isUp: Bool
    /// 24 hours: 1 up, 0 down at some moment, -1 nobody looked.
    var day: [Int]
  }
  struct Reading: Codable, Sendable {
    var now: Double?
    var max: Double
    /// The last 24 hours, each 0 to 1; -1 where nobody measured.
    var day: [Double]
  }
  /// When the server said it, seconds since 1970.
  var at: Int
  /// The titles of what waits, the first three.
  var needs: [String] = []
  var count = 0
  var apps: [App] = []
  var memory = Reading(max: 16, day: [])
  var cpu = Reading(max: 100, day: [])
  var heat = Reading(max: 100, day: [])

  var up: Int { apps.count(where: \.isUp) }
  var down: Int { apps.count - up }
  /// Older than half an hour: it stands in gray, with its age.
  func isOld(_ now: Date) -> Bool { now.timeIntervalSince1970 - Double(at) > 1800 }

  static let key = "glimpse"
  static var kept: Glimpse? { Standards.shared.value(Glimpse.self, for: key) }
  @discardableResult func keeps() -> Bool { Standards.shared.set(self, for: Self.key) }
  static func forgets() { _ = Standards.shared.set(Data?.none, for: key) }

  /// Invented, for the gallery of widgets.
  static let sample = Glimpse(
    at: Int(Date.now.timeIntervalSince1970),
    needs: ["Remove photos.example.com", "Media is down", "An old nightly job still runs"], count: 3,
    apps: ["Media", "Photos", "Notes", "Recipes", "Radio", "Code"].enumerated().map { i, name in
      App(id: name, name: name, isUp: i > 0, day: (0..<24).map { i == 0 && $0 == 23 ? 0 : 1 })
    },
    memory: Reading(now: 8.2, max: 16, day: wave(0.52, 0.09)),
    cpu: Reading(now: 10, max: 100, day: wave(0.17, 0.12)),
    heat: Reading(now: 48, max: 100, day: wave(0.49, 0.05)))
  private static func wave(_ base: Double, _ amp: Double) -> [Double] {
    (0..<97).map { base + amp * (sin(Double($0) / 7) + sin(Double($0) / 3.1) * 0.5) / 1.5 }
  }
}
