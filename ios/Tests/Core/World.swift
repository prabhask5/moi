import Core
import Foundation
import Wire

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// An invented server that does what is asked of it, in the place of the network: the board's own (world.js), at 09:41
/// on Thursday 24 December. It answers as moi does, so every page, state and movement is here with nothing real behind
/// it. Its passcode is 123456.
///
/// The same file is the server of the tests and, in App/Demo inside `#if STEPS`, that of the steps.
actor World: Transport, Sockets {
  static let passcode = "123456"
  static let token = "moi_FAKEvTn6Yw3bLx9RdE5mHs7J"
  static let address = "moi.example.com"
  /// The names of the scenes: `apps/at-work`.
  static var scenes: [String] { Scenes.all.keys.sorted() }

  /// How it behaves as a server.
  enum Manner: Equatable, Sendable {
    case well
    /// The phone has no signal.
    case noSignal
    /// Nothing is there.
    case gone
    /// It takes what comes and never answers.
    case silent
    /// Each answer takes this long.
    case slow(Duration)
    /// moi has stopped, and what is in front of it says so.
    case stopped
    /// Something in front of it asks who it is.
    case gate
  }

  // MARK: What it has

  private(set) var all: JSON
  private(set) var approval: JSON?
  var about: JSON = [
    "name": "moi", "version": "2.8.0", "api_version": 1, "configured": true,
    "passcode": ["digits": 6], "passkeys": true, "pages": "all", "proof": ["passcode"],
    "push_key": "FAKE",
  ]
  private(set) var manner = Manner.well
  /// Every request, without what was in it.
  private(set) var asked: [String] = []
  private(set) var wrongs = 0
  /// At which change what is approved fails.
  private var failsAt: Int?

  private var passes: Set<String> = []
  private var turn = 1
  private var taps: [Int: AsyncThrowingStream<Data, any Error>.Continuation] = [:]
  private var nextTap = 0
  private var knows = true

  private let began = ContinuousClock.now
  private let start: Int
  private let stands: Bool
  /// How much quicker than the clock everything goes that takes a while.
  private let pace: Double

  /// `still`: its clock stands, and no number moves. `pace` 0.1: everything takes a tenth of its time.
  init(_ scene: String? = nil, still: Bool = false, pace: Double = 1) {
    stands = still
    self.pace = pace
    let its = 1_798_105_260  // 09:41 in the board's own time zone
    var day = DateComponents()
    (day.year, day.month, day.day, day.hour, day.minute) = (2026, 12, 24, 9, 41)
    let here = Calendar(identifier: .gregorian).date(from: day)?.timeIntervalSince1970
    let start = here.map { Int($0) } ?? its
    self.start = start
    let read = { (text: String) in
      (JSON(parsing: Data(text.utf8)) ?? .null).moved(by: Int64(start - its))
    }
    var all = read(Scenes.base)
    for name in scene.flatMap({ Scenes.all[$0] })?.split(separator: " ") ?? [] {
      let key = String(name.prefix { !$0.isNumber })
      let value = read(Scenes.values[String(name)] ?? "null")
      if key == "approval" { approval = value } else { all[set: key] = value }
    }
    self.all = all
  }

  var now: Int {
    guard !stands else { return start }
    return start + Int((ContinuousClock.now - began) / .seconds(1))
  }

  // MARK: What a test or a step does to it

  func behave(_ manner: Manner) {
    self.manner = manner
    if manner != .well { cut() }
  }
  /// The line breaks; what is at work goes on.
  func cut() {
    for tap in taps.values { tap.finish(throwing: URLError(.networkConnectionLost)) }
    taps = [:]
  }
  /// moi starts again: whatever was at work is over, and its turns begin anew.
  func restart(_ version: String? = nil) {
    life += 1
    all[set: "doing"] = []
    turn = 1
    if let version { about[set: "version"] = .text(version) }
    cut()
  }
  private var life = 0
  /// The token is stopped somewhere else.
  func stopToken() {
    knows = false
    for tap in taps.values { tap.finish() }
    taps = [:]
  }
  /// Something changes by itself.
  func change(_ how: @Sendable (inout JSON) -> Void) {
    how(&all)
    stir()
  }
  func changeAbout(_ how: @Sendable (inout JSON) -> Void) { how(&about) }
  func fails(at change: Int?) { failsAt = change }
  /// What was asked for goes wrong after its answer.
  func trouble(_ words: String, of key: String) {
    pour(["names": ["trouble"], "trouble": .text(words), "of": .text(key)])
  }
  /// An event as it stands.
  func says(_ text: String) { for tap in taps.values { tap.yield(Data(text.utf8)) } }
  /// Another device pressed something, or is done with it.
  func elsewhere(_ key: String, _ isAtWork: Bool) {
    all.edit("doing") { it in
      var keys = (it.list ?? []).filter { $0 != .text(key) }
      if isAtWork { keys.append(.text(key)) }
      it = .list(keys)
    }
    stir()
  }

  // MARK: As the network

  nonisolated func answer(_ request: URLRequest) async throws -> Reply { try await reply(request) }

  nonisolated func pour(_ request: URLRequest) async throws -> Pouring {
    guard request.url?.path == "/api/v1/live" else {
      let reply = try await reply(request)
      let (pieces, tap) = AsyncThrowingStream<Data, any Error>.makeStream()
      tap.yield(reply.body)
      tap.finish()
      return Pouring(head: Reply(status: reply.status, headers: reply.headers), pieces: pieces)
    }
    return try await line(request)
  }

  private func line(_ request: URLRequest) async throws -> Pouring {
    let (pieces, tap) = AsyncThrowingStream<Data, any Error>.makeStream()
    asked.append("GET live")
    if let no = try await behaves(request) {
      tap.yield(no.body)
      tap.finish()
      return Pouring(head: Reply(status: no.status, headers: no.headers), pieces: pieces)
    }
    nextTap += 1
    let mine = nextTap
    taps[mine] = tap
    tap.onTermination = { [weak self] _ in Task { await self?.leaves(mine) } }
    tap.yield(Data("event: ready\ndata: {}\n\n".utf8))
    tap.yield(Self.event(["names": ["state"], "state": state, "turn": .int(Int64(turn))]))
    if !stands { Task { await numbers(to: mine) } }
    return Pouring(
      head: Reply(status: 200, headers: ["Content-Type": "text/event-stream"]), pieces: pieces)
  }
  private func leaves(_ tap: Int) { taps[tap] = nil }

  private static func event(_ it: JSON) -> Data {
    Data("event: change\ndata: ".utf8) + it.data + Data("\n\n".utf8)
  }
  private func pour(_ it: JSON) {
    let data = Self.event(it)
    for tap in taps.values { tap.yield(data) }
  }
  private func numbers(to tap: Int) async {
    while taps[tap] != nil {
      try? await Task.sleep(for: .seconds(1))
      guard let to = taps[tap] else { return }
      for (key, metric) in [("mem", Metric.mem), ("cpu", .cpu), ("disk", .disk)] {
        let value = Self.readings(metric, .hour, scale: nil, at: Double(now - start)).last ?? 0
        all.edit("numbers") { $0[set: key] = .double(value) }
      }
      var its = all["numbers"] ?? .null
      its[set: "now"] = .int(Int64(now))
      to.yield(Self.event(["names": ["numbers"], "numbers": its]))
    }
  }

  private var state: JSON {
    var it = all
    it[set: "now"] = .int(Int64(now))
    return it
  }
  /// Everybody who looks is told.
  private func stir() {
    turn += 1
    pour(["names": ["state"], "state": state, "turn": .int(Int64(turn))])
    pour(["names": ["more"], "more": true, "turn": .int(Int64(turn))])
  }

  /// What comes instead of an answer, or nothing where it answers.
  private func behaves(_ request: URLRequest) async throws -> Reply? {
    switch manner {
    case .well: break
    case .noSignal: throw URLError(.notConnectedToInternet)
    case .gone: throw URLError(.cannotConnectToHost)
    case .silent:
      try await Task.sleep(for: .seconds(3600))
      throw URLError(.timedOut)
    case .slow(let time): try await Task.sleep(for: time)
    case .stopped:
      return Self.no(503, "stopped", "moi has stopped on this server", ["Retry-After": "1"])
    case .gate:
      return Reply(
        status: 302,
        headers: ["Content-Type": "text/html", "Location": "https://login.example.com"])
    }
    if request.url?.path == "/api/v1/instance" { return nil }
    let given = request.value(forHTTPHeaderField: "Authorization")
    guard knows, given == "Bearer " + Self.token else {
      return Self.no(401, "signed_out", "this token is not known, or was stopped")
    }
    return nil
  }

  private static func no(
    _ status: Int, _ code: String, _ message: String, _ headers: [String: String] = [:]
  ) -> Reply {
    let body: JSON = ["error": ["code": .text(code), "message": .text(message)]]
    return Reply(
      status: status, headers: ["Content-Type": "application/json"].merging(headers) { $1 },
      body: body.data)
  }
  private static func yes(_ it: JSON) -> Reply {
    Reply(status: 200, headers: ["Content-Type": "application/json"], body: it.data)
  }

  private func reply(_ request: URLRequest) async throws -> Reply {
    let path = String((request.url?.path ?? "").dropFirst("/api/v1/".count))
    let parts = path.split(separator: "/").map(String.init)
    let body = request.httpBody.flatMap { JSON(parsing: $0) } ?? .null
    let what = body["what"]?.text
    asked.append("\(request.httpMethod ?? "GET") \(path)" + (what.map { " " + $0 } ?? ""))
    if let no = try await behaves(request) { return no }
    switch (request.httpMethod, parts.first) {
    case (_, "instance"): return Self.yes(about)
    case (_, "state"): return Self.yes(state)
    case (_, "graph"): return graph(request)
    case (_, "approval"):
      guard parts.count == 2, let approval, approval["id"]?.text == parts[1] else {
        // (the board has the question on its page, and not in every scene)
        return parts.last == "photos" && needs("photos")
          ? Self.yes(question()) : Self.yes(["id": .text(parts.last ?? ""), "state": "missing"])
      }
      return Self.yes(approval)
    case (_, "feed"): return Self.yes(feed(parts.count > 2 ? parts[2] : ""))
    case ("POST", "act"): return try await act(what ?? "", body["about"] ?? .null, body["proof"])
    case ("POST", "signout"):
      if let no = proves(body["proof"]) { return no }
      if body["everywhere"] == true {
        all.edit("settings") { $0[set: "devices"] = [] }
        stir()
      } else {
        knows = false
      }
      return Self.yes(["ok": true])
    case ("POST", "passcode"):
      if let no = proves(body["proof"]) { return no }
      return Self.yes(["ok": true])
    case (_, "push"):
      return Self.yes(
        parts.last == "test"
          ? ["sent": 1, "failed": 0, "removed": 0, "error": .null] : ["ok": true])
    default: return Self.no(404, "not_found", "moi's API has no such address")
    }
  }

  private func proves(_ proof: JSON?) -> Reply? {
    guard let typed = proof?["passcode"]?.text else {
      return Self.no(403, "needs_proof", "this needs your passcode with it")
    }
    if wrongs >= 5 {
      return Self.no(429, "wait", "too many wrong passcodes", ["Retry-After": "28"])
    }
    if typed == Self.passcode {
      wrongs = 0
      return nil
    }
    wrongs += 1
    return Self.no(403, "wrong_passcode", "it wasn't that one")
  }

  // MARK: The buttons

  private func act(_ what: String, _ about: JSON, _ proof: JSON?) async throws -> Reply {
    let deed = Deed(what, all: about.object ?? [:])
    if deed.asksPasscode, let no = proves(proof) { return no }
    let of = { (key: String) in about[key]?.text ?? "" }
    let key = deed.key
    let isOnAlready = all["doing"]?.list?.contains(.text(key)) == true
    if !isOnAlready {
      let mine = life
      elsewhere(key, true)
      let ends = { (done: @escaping @Sendable (isolated World) async -> Void) in
        Task {
          await done(self)
          if self.life == mine { self.elsewhere(key, false) }
        }
      }
      switch what {
      case "apps restart", "apps start", "apps stop", "updates now":
        let id = about["app"]?.text
        _ = ends { world in
          switch what {
          case "apps stop":
            await world.rest(0.5)
            guard world.life == mine else { return }
            world.app(id) { $0[set: "state"] = "stopped" }
            world.drops("down-\(id ?? "")")
            world.logs("plug", "b", "\(world.name(id)) stopped", true)
          case "updates now":
            for id in id.map({ [$0] }) ?? world.newer { await world.update(id) }
          default: await world.restarts(id, what == "apps start")
          }
        }
      case "backup": _ = ends { await $0.backs() }
      case "devbox wake":
        _ = ends { world in
          world.devbox { $0[set: "state"] = "waking" }
          await world.rest(1.8)
          guard world.life == mine else { return }
          world.devbox {
            $0[set: "state"] = "awake"
            $0[set: "since"] = .null
          }
        }
      case "devbox sleep":
        let at = now
        _ = ends { world in
          await world.rest(0.8)
          guard world.life == mine else { return }
          world.devbox {
            $0[set: "state"] = "asleep"
            $0[set: "since"] = .int(Int64(at))
          }
        }
      case "devbox update":
        _ = ends { world in
          world.devbox { $0[set: "updating"] = true }
          await world.rest(2.2)
          guard world.life == mine else { return }
          world.devbox {
            $0[set: "version"] = $0["next"] ?? .null
            $0[set: "next"] = .null
            $0[set: "updating"] = false
            $0[set: "updated"] = true
          }
        }
      case "undo":
        let code = of("code")
        _ = ends { world in
          world.change(of: code) { $0[set: "undoing"] = true }
          await world.rest(0.85)
          guard world.life == mine else { return }
          let at = world.now
          world.change(of: code) {
            $0[set: "undoing"] = false
            $0[set: "undone"] = .int(Int64(at))
          }
        }
      case "approve":
        guard approval?["state"] != "done" else { break }
        if approval == nil { approval = question() }
        approval?[set: "state"] = "applying"
        drops("photos")
        elsewhere(key, false)
        Task { await applies(about["hours"]?.int ?? 0) }
      default:
        let words = quick(what, about)
        elsewhere(key, false)
        switch words {
        case .no(let why): return Self.no(409, "not_done", why)
        case .yes(var it):
          it[set: "ok"] = true
          it[set: "turn"] = .int(Int64(turn))
          return Self.yes(it)
        case .unknown: return Self.no(404, "not_found", "moi knows no such button")
        }
      }
    }
    // as the server: an answer after a moment, whether it is over or not
    let mine = life
    for _ in 0..<18 where all["doing"]?.list?.contains(.text(key)) == true {
      try? await Task.sleep(for: .seconds(min(pace, 1) * 0.05))
    }
    // (a server that stops takes its answers with it)
    if life != mine { throw URLError(.networkConnectionLost) }
    return Self.yes(["ok": true, "turn": .int(Int64(turn))])
  }

  private enum Quick {
    case yes(JSON)
    case no(String)
    case unknown
  }
  /// What is over at once.
  private func quick(_ what: String, _ about: JSON) -> Quick {
    let of = { (key: String) in about[key]?.text ?? "" }
    let (id, at) = (of("id"), Int64(now))
    switch what {
    case "monitors pause": app(of("app")) { $0[set: "state"] = "unwatched" }
    case "monitors resume": app(of("app")) { $0[set: "state"] = "up" }
    case "monitors mute":
      let until: [String: Int64] = ["1h": at + 3600, "morning": at + 80_340, "up": 0, "off": 1]
      app(of("app")) { $0[set: "muted_until"] = .int(until[of("for")] ?? 1) }
    case "answer":
      drops(id)
      if about["yes"] == true { logs("scissors", "c", "report-old removed", true) }
    case "deny":
      if approval == nil { approval = question() }
      approval?[set: "state"] = "denied"
      approval?[set: "reason"] = about["reason"] ?? .null
      approval?[set: "answered"] = .int(at)
      drops(id)
    case "mcp revoke":
      all.edit("mcp") {
        $0.without("grants") { $0["id"]?.text == of("grant") }
        $0.without("windows") { $0["grant"]?.text == of("grant") }
      }
    case "window end":
      all.edit("mcp") {
        $0.without("windows") {
          $0["grant"]?.text == of("grant") && $0["kind"]?.text == of("kind")
        }
      }
    case "window more":
      all.edit("mcp") { mcp in
        mcp.edit("windows", where: { $0["grant"]?.text == of("grant") }) {
          $0[set: "until"] = .int(($0["until"]?.int ?? at) + 3600)
        }
      }
    case "window root": opens("root", of("grant"), about["hours"]?.int ?? 1)
    case "secret show": return .yes(["value": "FAKE-example-value"])
    case "secret set":
      if of("value").lowercased().hasPrefix("no") || of("value").lowercased().hasPrefix("wrong") {
        return .no("It was refused: the old one stays.")
      }
      all.edit("secrets") {
        $0.edit("list", where: { $0["id"]?.text == id }) {
          $0[set: "state"] = "works"
          $0[set: "never"] = false
        }
      }
      drops("secret-\(id)")
    case "log earlier": all.edit("logs") { $0[set: "more"] = false }
    case "context share":
      let address = "https://server.example.com/context/FAKEq7Rk2vXw9TfLm4Zp?v=\(at)"
      all.edit("settings") {
        $0[set: "link"] = [
          "id": "l1", "address": .text(address), "made": .int(at), "until": .int(at + 3600),
          "read": 0,
        ]
      }
      return .yes(["id": "l1", "link": .text(address)])
    case "context share revoke":
      all.edit("settings") { $0.edit("link") { $0[set: "until"] = .int(at) } }
    case "context share new-address":
      all.edit("settings") {
        $0[set: "link"] = [
          "id": "l2", "address": "https://server.example.com/context/FAKEYb3nWd8KxT5gVu1R",
          "made": .null, "until": .null, "read": 0,
        ]
      }
    case "app devices test":
      all.edit("settings") {
        $0.edit("ringing", where: { $0["id"]?.text == of("device") }) { $0[set: "last"] = .int(at) }
      }
    case "device out":
      all.edit("settings") { $0.without("devices") { $0["id"]?.text == id } }
    case "passkey remove":
      all.edit("settings") { $0.without("passkeys") { $0["id"]?.text == id } }
    case "token stop":
      all.edit("settings") { $0.without("tokens") { $0["id"]?.text == id } }
    case "token make":
      let row: JSON = [
        "id": .text("t\(at)"), "name": .text(of("name")), "starts": "moi_FAKE", "last": .null,
      ]
      all.edit("settings") { $0[set: "tokens"] = .list([row] + ($0["tokens"]?.list ?? [])) }
      return .yes(["token": "moi_FAKEnew7Yw3bLx9RdE5m", "address": "https://moi.example.com"])
    case "terminal":
      let pass = "FAKE-pass-\(passes.count)"
      passes.insert(pass)
      return .yes(["pass": .text(pass)])
    default: return .unknown
    }
    return .yes([:])
  }

  private func rest(_ seconds: Double) async {
    try? await Task.sleep(for: .seconds(seconds * pace))
  }
  private func needs(_ id: String) -> Bool {
    all["needs"]?.list?.contains { $0["id"]?.text == id } == true
  }
  private func drops(_ id: String) { all.without("needs") { $0["id"]?.text == id } }
  private func app(_ id: String?, _ how: (inout JSON) -> Void) {
    all.edit("apps", where: { $0["id"]?.text == id }, how)
  }
  private func devbox(_ how: (inout JSON) -> Void) {
    all.edit("devbox", how)
    stir()
  }
  private func name(_ id: String?) -> String {
    all["apps"]?.list?.first { $0["id"]?.text == id }?["name"]?.text ?? ""
  }
  private var newer: [String] {
    (all["apps"]?.list ?? []).filter { $0["next"]?.text != nil && $0["state"] == "up" }
      .compactMap { $0["id"]?.text }
  }
  private func change(of code: String, _ how: (inout JSON) -> Void) {
    all.edit("logs") { $0.edit("changes", where: { $0["undo"]?.text == code }, how) }
    stir()
  }
  private func logs(_ icon: String, _ inks: String, _ what: String, _ canUndo: Bool = false) {
    let (at, n) = (Int64(now), (all["logs"]?["today"]?.int ?? 0) + 1)
    let base: [String: JSON] = [
      "icon": .text(icon), "inks": .text(inks), "what": .text(what), "at": .int(at),
    ]
    let row = base.merging([
      "id": .text("n\(n)"), "why": "You asked for it in the app.", "who": "you, iPhone",
      "undo": canUndo ? .text("u\(n)") : .null,
    ]) { $1 }
    all.edit("logs") {
      $0[set: "today"] = .int(n)
      $0[set: "changes"] = .list([.object(row)] + ($0["changes"]?.list ?? []))
    }
    let before = (all["lately"]?.list ?? []).prefix(2)
    all[set: "lately"] = .list([.object(base.merging(["note": "by you"]) { $1 })] + before)
  }

  /// An app goes away and comes back: each step on its card, a line of dots for how far.
  private func works(_ id: String?, _ kind: String, _ steps: [(String, Double)], _ seconds: Double)
    async
  {
    let mine = life
    for n in 0...20 {
      let done = Double(n) / 20
      let step = steps.last { $0.1 <= done }?.0 ?? ""
      app(id) {
        $0[set: "state"] = .text(kind)
        $0[set: "work"] = ["step": .text(step), "done": .double(done)]
      }
      stir()
      await rest(seconds / 20)
      guard life == mine else { return }
    }
  }
  private func restarts(_ id: String?, _ isStart: Bool) async {
    let mine = life
    await works(
      id, "starting", isStart ? [("Starting it", 0)] : [("Stopping it", 0), ("Starting it", 0.4)],
      isStart ? 1.5 : 2.2)
    guard life == mine else { return }
    comes(back: id)
    logs("plug", isStart ? "a" : "c", "\(name(id)) \(isStart ? "started" : "restarted")")
  }
  private func comes(back id: String?) {
    let at = Int64(now)
    app(id) {
      $0[set: "state"] = "up"
      $0[set: "work"] = .null
      $0[set: "since"] = .null
      $0[set: "up_since"] = .int(at)
      $0[set: "muted_until"] = 1
    }
    drops("down-\(id ?? "")")
    stir()
  }
  private func update(_ id: String) async {
    let mine = life
    let steps = [("Loading it", 0), ("Copying its data", 0.35), ("Starting it", 0.7)]
    await works(id, "updating", steps, 3.4)
    guard life == mine else { return }
    app(id) {
      $0[set: "version"] = $0["next"] ?? .null
      $0[set: "next"] = .null
    }
    comes(back: id)
    logs("ticket", "d", "\(name(id)) updated", true)
  }

  private func backs() async {
    let mine = life
    let steps: JSON = [
      ["name": "Databases", "note": "4 dumped, 210 MB"],
      ["name": "Files", "note": "212 files, 1.2 GB, 8 changed"],
      ["name": "To Cloudflare", "note": "84 MB"], ["name": "Check it", "note": "a part read back"],
    ]
    all.edit("backups") { $0[set: "failed"] = .null }
    for n in 0..<40 {
      let share = Double(n) / 40
      let sent = min(max(share * 4 - 2, 0), 1) * 84e6
      all.edit("backups") {
        $0[set: "running"] = [
          "steps": steps, "done": .int(Int64(share * 4)), "share": .double(share),
          "left": .int(Int64(40 - n)), "bytes": [.double(sent), 84_000_000],
        ]
      }
      stir()
      await rest(0.17)
      guard life == mine else { return }
    }
    let at = Int64(now)
    all.edit("backups") {
      $0[set: "running"] = .null
      $0[set: "last"] = .int(at)
      $0[set: "away"] = true
      let row: JSON = ["at": .int(at), "size": 1_200_000_000, "took": 48]
      $0[set: "runs"] = .list([row] + ($0["runs"]?.list ?? []).prefix(3))
    }
    logs("safe", "a", "Backup made")
  }

  // MARK: What a session asks

  private func question() -> JSON {
    [
      "id": "photos", "state": "waits", "asks": "Remove the name photos.example.com?",
      "who": "Claude, checks", "at": .int(Int64(start - 90)), "until": .int(Int64(start + 3510)),
      "lasts": 3600, "shown": "demo", "command": "route remove photos", "window": true,
      "why": "it removes something", "did": "photos.example.com is gone",
      "changes": [
        [
          "id": "tunnel", "icon": "tunnel", "what": "Tunnel rule", "note": "photos → none",
          "undo": "7f3a",
        ],
        [
          "id": "dns", "icon": "sign", "what": "DNS record", "note": "photos.example.com → none",
          "undo": "91c2",
        ],
        [
          "id": "kuma", "icon": "bell", "what": "Uptime Kuma", "note": "Photos monitor → paused",
          "undo": "0b44",
        ],
      ],
    ]
  }
  private func applies(_ hours: Int64) async {
    let mine = life
    let at = Int64(now)
    approval?[set: "answered"] = .int(at)
    approval?[set: "moved"] = .null
    approval?.without("changes") { $0["dropped"] == true }
    stir()
    await rest(0.7)
    let count = approval?["changes"]?.list?.count ?? 0
    for n in 0..<count {
      guard life == mine else { return }
      if failsAt == n {
        approval?[set: "state"] = "failed"
        approval?[set: "why_failed"] =
          "Uptime Kuma did not answer, so the last change was not made."
        approval?.edit("changes", at: n) { $0[set: "failed"] = true }
        return stir()
      }
      approval?.edit("changes", at: n) { $0[set: "made"] = true }
      if n == count - 1 { break }
      stir()
      await rest(0.85)
    }
    approval?[set: "state"] = "done"
    approval?[set: "took"] = 2
    app("photos") {
      $0[set: "address"] = "photos.home"
      $0[set: "who"] = "home"
      $0[set: "home"] = .null
    }
    if hours > 0 { opens("write", "checks", hours) }
    stir()
  }
  private func opens(_ kind: String, _ grant: String, _ hours: Int64) {
    let at = Int64(now)
    all.edit("mcp") { mcp in
      let name = mcp["grants"]?.list?.first { $0["id"]?.text == grant }?["name"] ?? .null
      mcp.without("windows") { $0["grant"]?.text == grant && $0["kind"]?.text == kind }
      let row: JSON = [
        "grant": .text(grant), "kind": .text(kind), "name": name, "from": .int(at),
        "until": .int(at + hours * 3600), "changes": 0,
      ]
      mcp[set: "windows"] = .list((mcp["windows"]?.list ?? []) + [row])
    }
  }
  private func feed(_ kind: String) -> JSON {
    let count = all["mcp"]?["windows"]?.list?.first { $0["kind"]?.text == kind }?["changes"]?.int
    guard let count, count > 0 else { return [] }
    if kind == "root" {
      let lines = [
        "docker compose -f /opt/apps/photos/compose.yml logs --tail 50", "systemctl restart photos",
        "curl -sI localhost:2342", "journalctl -u moi --since -10m",
        "du -sh /opt/apps/photos/cache",
      ]
      return .list(
        lines.enumerated().map { n, line in
          [
            "id": .text("r\(n)"), "icon": "match", "inks": "g", "command": .text(line),
            "at": .int(Int64(start - 300 + n * 60)), "exit": n == 1 ? 1 : 0,
            "running": .bool(n == 4),
            "note": "", "undo": .null,
          ]
        }.reversed())
    }
    return [
      [
        "id": "w2", "icon": "bell", "inks": "e", "command": "monitors sync",
        "at": .int(Int64(start - 900)), "exit": 0, "running": false, "note": "1 change",
        "undo": "c2d0",
      ],
      [
        "id": "w1", "icon": "tag", "inks": "a", "command": "route add photos",
        "at": .int(Int64(start - 1140)), "exit": 0, "running": false, "note": "1 change",
        "undo": "c41d",
      ],
    ]
  }

  // MARK: Readings

  private func graph(_ request: URLRequest) -> Reply {
    let items =
      request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false) }?.queryItems
      ?? []
    let of = { (name: String) in items.first { $0.name == name }?.value }
    guard let metric = of("metric").flatMap(Metric.init(rawValue:)),
      let past = of("range").flatMap(Past.init(rawValue:))
    else { return Self.no(409, "not_done", "moi has no such graph") }
    if all["metrics"]?["source"] == "moi", past == .week || past == .month {
      return Self.no(409, "not_done", "7 and 30 days need Beszel")
    }
    let one = all["apps"]?.list?.first { $0["id"]?.text == of("of") }
    let scale =
      metric == .amem ? one?["memory"]?.number : metric == .acpu ? one?["cpu"]?.number : nil
    let values = Self.readings(metric, past, scale: scale, at: Double(now - start))
    let top =
      scale.map { max($0 * 2.4, metric == .acpu ? 8 : 0.4) } ?? Self.shapes[metric]?.max ?? 1
    return Self.yes(["values": .list(values.map(JSON.double)), "max": .double(top)])
  }
  private struct Shape {
    let max: Double
    let base: Double
    let amp: Double
    let seed: Double
  }
  private static let shapes: [Metric: Shape] = [
    .mem: Shape(max: 16, base: 9.6, amp: 1.5, seed: 1.3),
    .cpu: Shape(max: 100, base: 17, amp: 13, seed: 4.1),
    .heat: Shape(max: 100, base: 49, amp: 5, seed: 2.9),
    .disk: Shape(max: 200, base: 38, amp: 26, seed: 7.7),
    .dns: Shape(max: 40, base: 25, amp: 7, seed: 9.4),
    .ping: Shape(max: 300, base: 84, amp: 26, seed: 5.5),
    .amem: Shape(max: 4, base: 1.6, amp: 0.3, seed: 3.3),
    .acpu: Shape(max: 40, base: 5, amp: 4, seed: 6.1),
  ]
  /// The 97 readings of a metric; each range ends where the last hour does.
  private static func readings(_ metric: Metric, _ past: Past, scale: Double?, at time: Double)
    -> [Double]
  {
    guard var d = shapes[metric] else { return [] }
    if let scale { d = Shape(max: d.max, base: scale, amp: scale * 0.16, seed: d.seed) }
    let index = Double(Past.allCases.firstIndex(of: past) ?? 0)
    let rate = [7.0, 15, 11, 9][Int(index)]
    let noise = { (x: Double) in
      (sin(x) + sin(x * 2.13 + 1.7) * 0.6 + sin(x * 4.7 + 0.4) * 0.34) / 1.94
    }
    let value = { (rate: Double, index: Double, x: Double, t: Double) in
      d.base + d.amp * noise(x * rate + t + d.seed * (index + 1) * 3.1)
    }
    let last = value(7, 0, 1, time * 0.075)
    return (0..<97).map { n in
      let x = Double(n) / 96
      let t = past == .hour ? time * 0.075 : 0
      let off = last - value(rate, index, 1, t)
      let it = value(rate, index, x, t) + off * exp(-(1 - x) * 14)
      return max(d.base * 0.05, scale == nil ? min(it, d.max * 0.97) : it)
    }
  }

  // MARK: Terminal

  nonisolated func open(_ request: URLRequest) -> any Socket { WorldShell(self) }
  fileprivate func takes(_ pass: String) -> Bool { passes.contains(pass) }
  fileprivate var isReached: Bool { manner == .well }
  /// The quarter of an hour is over.
  func forgetPasses() { passes = [] }
}

/// An invented shell: it says a little, and repeats what is typed.
nonisolated private final class WorldShell: Socket {
  private let world: World
  private let frames: AsyncThrowingStream<Frame, any Error>
  private let tap: AsyncThrowingStream<Frame, any Error>.Continuation
  private let state = State()
  private actor State {
    var line = ""
    var isIn = false
    var closed: Int?
    func lets(_ isIn: Bool) { self.isIn = isIn }
    func close(_ code: Int) { closed = code }
    func put(_ text: String) -> String {
      line += text
      return line
    }
    func clear() { line = "" }
    func back() { line = String(line.dropLast()) }
  }
  private static let prompt = "\u{1B}[1malex@home\u{1B}[0m:~$ "

  init(_ world: World) {
    self.world = world
    (frames, tap) = AsyncThrowingStream<Frame, any Error>.makeStream()
  }

  // (read after the end alone)
  var closedWith: Int? { code.value }
  private let code = Code()

  private static let clear = "\u{1B}[H\u{1B}[J\u{1B}[3J"  // words-ok: a terminal's "clear"
  private func print(_ text: String) { tap.yield(.data(Data(text.utf8))) }

  func send(_ frame: Frame) async throws {
    guard await world.isReached else {
      tap.finish(throwing: URLError(.networkConnectionLost))
      throw URLError(.networkConnectionLost)
    }
    switch frame {
    case .text(let words):
      let it = JSON(parsing: Data(words.utf8)) ?? .null
      if let pass = it["pass"]?.text {
        guard await world.takes(pass) else {
          code.value = 4001
          tap.finish(throwing: URLError(.badServerResponse))
          return
        }
        await state.lets(true)
        print(Self.clear + Self.prompt)
      } else if it["new"] == true {
        print(Self.clear + Self.prompt)
      }
    case .data(let bytes):
      for letter in String(decoding: bytes, as: UTF8.self) {
        switch letter {
        case "\r", "\n", "\r\n":
          let line = await state.line.trimmingCharacters(in: .whitespaces)
          await state.clear()
          if line == "exit" {
            print("\r\nlogout\r\n")
            tap.yield(.text("{\"ended\":true}"))
          } else {
            print("\r\n" + Self.says(line) + Self.prompt)
          }
        case "\u{7F}":
          if await !state.line.isEmpty { print("\u{8} \u{8}") }
          await state.back()
        default:
          _ = await state.put(String(letter))
          print(String(letter))
        }
      }
    }
  }
  private static func says(_ line: String) -> String {
    switch line {
    case "": ""
    case "moi status":
      "moi 2.8.0, up 41 days\r\n  apps      5 of 6 up\r\n  backup    today, 03:30\r\n"
        + "  devbox    asleep\r\n"
    case "uptime": " 09:41:12 up 41 days,  load average: 0.42, 0.38, 0.35\r\n"
    case "ls": "apps  backups  notes.txt\r\n"
    default: "\(line.split(separator: " ").first ?? ""): command not found\r\n"
    }
  }

  func next() async throws -> Frame {
    for try await frame in frames { return frame }
    throw URLError(.networkConnectionLost)
  }
  func ping(_ back: @escaping @Sendable () -> Void) { back() }
  func close() { tap.finish() }
}

nonisolated private final class Code: @unchecked Sendable {
  private let lock = NSLock()
  private var it: Int?
  var value: Int? {
    get { lock.withLock { it } }
    set { lock.withLock { it = newValue } }
  }
}

// MARK: JSON that changes

nonisolated extension JSON {
  /// Every time in it moved: a whole number of these years is one.
  func moved(by seconds: Int64) -> JSON {
    switch self {
    case .int(let it) where (1_700_000_000..<1_900_000_000).contains(it): .int(it + seconds)
    case .list(let all): .list(all.map { $0.moved(by: seconds) })
    case .object(let all): .object(all.mapValues { $0.moved(by: seconds) })
    default: self
    }
  }
  subscript(set key: String) -> JSON {
    get { self[key] ?? .null }
    set {
      var all = object ?? [:]
      all[key] = newValue
      self = .object(all)
    }
  }
  mutating func edit(_ key: String, _ how: (inout JSON) -> Void) {
    var it = self[key] ?? .null
    how(&it)
    self[set: key] = it
  }
  mutating func edit(_ key: String, where its: (JSON) -> Bool, _ how: (inout JSON) -> Void) {
    self[set: key] = .list(
      (self[key]?.list ?? []).map { row in
        guard its(row) else { return row }
        var row = row
        how(&row)
        return row
      })
  }
  mutating func edit(_ key: String, at n: Int, _ how: (inout JSON) -> Void) {
    var all = self[key]?.list ?? []
    guard all.indices.contains(n) else { return }
    how(&all[n])
    self[set: key] = .list(all)
  }
  mutating func without(_ key: String, _ its: (JSON) -> Bool) {
    self[set: key] = .list((self[key]?.list ?? []).filter { !its($0) })
  }
}
