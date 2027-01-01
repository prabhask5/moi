import Foundation
import Synchronization
import Wire

@testable import Core

final class Pocket: Vault {
  private let all = Mutex<[String: Data]>([:])
  /// The iPhone refuses to keep anything.
  let isFull: Bool
  init(isFull: Bool = false) { self.isFull = isFull }
  func data(for key: String) -> Data? { all.withLock { $0[key] } }
  func set(_ data: Data?, for key: String) -> Bool {
    if isFull, data != nil { return false }
    all.withLock { $0[key] = data }
    return true
  }
}

enum Scratch {
  static let whole = FileManager.default.temporaryDirectory.appendingPathComponent("moi-\(UUID())")
  static func folder() -> URL { whole.appendingPathComponent(UUID().uuidString) }
}

/// Waits for what another task does, and gives up after ten seconds.
@MainActor func eventually(_ holds: @MainActor () async -> Bool) async -> Bool {
  for _ in 0..<1000 {
    if await holds() { return true }
    try? await Task.sleep(for: .milliseconds(10))
  }
  return false
}

/// The app's side of an invented server, with everything quicker.
@MainActor final class Hand {
  let world: World
  let moi: Moi
  let vault: Pocket
  let folder: URL
  var news: [Moi.News] = []
  var troubles: [String] = []
  var forgotten = 0
  var accepted = 0

  static func pace() -> Moi.Pace {
    var it = Moi.Pace()
    it.old = .milliseconds(150)
    it.nothing = .milliseconds(300)
    it.chase = .milliseconds(100)
    it.write = .milliseconds(20)
    it.limits.read = .seconds(2)
    it.limits.act = .seconds(2)
    it.live.first = .milliseconds(20)
    it.live.longest = .milliseconds(100)
    it.live.lookWithout = .milliseconds(100)
    it.line.first = .milliseconds(20)
    it.line.longest = .milliseconds(100)
    it.line.size = .milliseconds(20)
    it.line.rest = .milliseconds(40)
    it.line.away = .milliseconds(50)
    return it
  }

  init(
    _ world: World = World(still: true, pace: 0.05), vault: Pocket = Pocket(),
    folder: URL = Scratch.folder(), pace: Moi.Pace = Hand.pace()
  ) {
    self.world = world
    self.vault = vault
    self.folder = folder
    moi = Moi(transport: world, sockets: world, vault: vault, folder: folder, pace: pace)
    moi.onNews = { [weak self] in self?.news.append($0) }
    moi.onTrouble = { [weak self] in self?.troubles.append("\($0): \($1)") }
    moi.onForget = { [weak self] in self?.forgotten += 1 }
  }

  static func account() throws -> Account {
    Account(address: try Address(typed: World.address), token: World.token)
  }

  /// Connected, and looking at the page.
  static func connected(_ scene: String? = nil, pace: Double = 0.05) async throws -> Hand {
    let it = Hand(World(scene, still: true, pace: pace))
    try await it.connect()
    return it
  }
  func connect() async throws {
    try Self.account().keep(in: vault)
    await moi.start()
    try require2(await eventually { self.moi.stage == .open && self.moi.about != nil })
  }
  func app(_ id: String) -> ServerApp? { moi.apps.first { $0.id == id } }
  func count(_ asked: String) async -> Int { await world.asked.count { $0 == asked } }
}

struct NotSo: Error {}
private func require2(_ holds: Bool) throws { if !holds { throw NotSo() } }
