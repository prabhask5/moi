import Foundation
import Wire

/// How the server stands, small enough for the keychain that the app and its widgets share. Kept there by `Moi`, and
/// by a widget that asked for itself; gone with the token.
public struct Glance: Codable, Equatable, Sendable {
  public static let key = "glance"
  /// Older than this it is gray, with its age.
  public static let old: TimeInterval = 30 * 60

  public struct One: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var name: String
    public var inks: String
    public var state: ServerApp.State
    public var day: [Bool?]
  }
  /// By the phone's clock.
  public var at: Date
  public var needs: [String]
  public var apps: [One]
  public var memory: Double?
  public var memoryMax: Double?
  public var cpu: Double?
  public var heat: Double?
  /// The last 24 hours, 97 readings from 0 to 1 each, where they were read.
  public var days: [String: [Double?]] = [:]

  public var up: Int { apps.count { $0.state == .up } }
  public func isOld(_ now: Date = Date()) -> Bool { now.timeIntervalSince(at) > Self.old }
  public func day(_ metric: Metric) -> [Double?] { days[metric.rawValue] ?? [] }

  public init(_ it: Everything, at: Date = Date(), days: [String: [Double?]] = [:]) {
    self.at = at
    needs = it.needs.map {
      if case .down = $0.kind { $0.title + " is down" } else { $0.title }
    }
    apps = it.apps.map {
      One(id: $0.id, name: $0.name, inks: $0.inks, state: $0.state, day: $0.day)
    }
    memory = it.numbers.memory
    memoryMax = it.numbers.memoryMax
    cpu = it.numbers.cpu
    heat = it.numbers.heat
    self.days = days
  }

  /// Nothing of it that a person would call another: numbers alone are no reason to draw a widget again.
  func looksLike(_ other: Glance) -> Bool {
    needs == other.needs && apps == other.apps && days.keys == other.days.keys
  }

  public static func kept(in vault: some Vault) -> Glance? {
    vault.data(for: key).flatMap { try? JSONDecoder().decode(Glance.self, from: $0) }
  }
  public func keep(in vault: some Vault) {
    if let data = try? JSONEncoder().encode(self) { vault.set(data, for: Self.key) }
  }

  static let metrics = [Metric.mem, .cpu, .heat]
  static func share(_ graph: Graph) -> [Double?] {
    graph.values.map { $0.map { (min(max($0 / graph.max, 0), 1) * 1000).rounded() / 1000 } }
  }

  /// For a widget whose time has come: how it stands now, or what is kept where no answer comes. It never forgets the
  /// server: that is the app's to do.
  public static func read(in vault: some Vault, transport: any Transport = Network()) async
    -> Glance?
  {
    let before = kept(in: vault)
    guard let account = Account.kept(in: vault) else { return nil }
    var limits = Connection.Limits()
    limits.read = .seconds(8)
    let one = Connection(
      address: account.address, token: account.token, transport: transport, limits: limits)
    guard let (body, _) = try? await one.read("state", etag: nil), let all = Everything(body) else {
      return before
    }
    var days = before?.days ?? [:]
    await withTaskGroup(of: (Metric, [Double?]?).self) { group in
      for metric in metrics {
        group.addTask {
          let query = ["metric": metric.rawValue, "range": Past.day.rawValue]
          let it = try? await one.read("graph", query, etag: nil)
          return (metric, it.flatMap { Graph($0.body, at: 0) }.map(share))
        }
      }
      for await (metric, day) in group { days[metric.rawValue] = day ?? days[metric.rawValue] }
    }
    let now = Glance(all, days: days)
    // (the app may have been told meanwhile that its token is stopped)
    guard Account.kept(in: vault) == account else { return nil }
    now.keep(in: vault)
    return now
  }
}
