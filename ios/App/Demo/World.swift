// Made of Tests/Core/World.swift and Scenes.swift: the invented server of the tests is that of the steps.
#if STEPS
  import Core
  import Foundation
  import Wire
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

    nonisolated func answer(_ request: URLRequest) async throws -> Reply {
      try await reply(request)
    }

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
          $0.edit("ringing", where: { $0["id"]?.text == of("device") }) {
            $0[set: "last"] = .int(at)
          }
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
    private func works(
      _ id: String?, _ kind: String, _ steps: [(String, Double)], _ seconds: Double
    )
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
        id, "starting",
        isStart ? [("Starting it", 0)] : [("Stopping it", 0), ("Starting it", 0.4)],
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
        ["name": "To Cloudflare", "note": "84 MB"],
        ["name": "Check it", "note": "a part read back"],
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
          "docker compose -f /opt/apps/photos/compose.yml logs --tail 50",
          "systemctl restart photos",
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

  // Made from the board's own scenes (design/moi: world.js and screens.js). Everything in it is invented.

  /// What an invented server begins with, and how each scene of the board differs from it.
  nonisolated enum Scenes {
    static let base = #"""
      {"pages":"all","host":"moi.example.com","test":null,"up_since":1794562860,"looked":1798105240,
      "boot":null,"terminal_lock":900,"needs":[{"id":"photos","kind":"approval","title":"Remove photos.example.com",
      "who":"Claude, checks","until":1798108770},{"id":"down-media","kind":"down","app":"media","title":"Media",
      "since":1798105080,"why":"Connection refused."},{"id":"old-report","kind":"asks","icon":"scissors",
      "title":"An old nightly job still runs","note":"report-old: no app of yours needs it","yes":"Remove it",
      "no":"Keep it","asks":"Remove the old job"}],"doing":[],"numbers":{"mem":8.165952605051011,
      "mem_max":16,"cpu":10.358072177965369,"cores":4,"heat":48,"disk":17.935144294895437,"swap":0.4,
      "swap_max":4},"apps":[{"id":"media","name":"Media","order":0,"inks":"b","address":"media.example.com",
      "who":"anyone","memory":2.4,"cpu":7,"version":"10.8","day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,0],"up24":0.998,"up30":0.9996,"containers":2,"backed_up":1798083000,"up_since":1797846060,
      "state":"down","updates":true,"muted_until":1,"by":"moi","home":null,"next":null,"since":1798105080,
      "why":"Connection refused.","down_note":"Its container stopped by itself at 09:38.","busy_words":"Whoever is watching is cut off.",
      "monitor":true,"no":[]},{"id":"photos","name":"Photos","order":1,"inks":"a","address":"photos.example.com",
      "who":"you","memory":1.6,"cpu":3,"version":"2.3","day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1],"up24":1,"up30":0.9999,"containers":2,"backed_up":1798083000,"up_since":1797846060,
      "state":"up","updates":true,"muted_until":1,"by":"moi","home":"photos.home","next":"2.4","since":null,
      "why":null,"down_note":null,"busy_words":null,"monitor":true,"no":[]},{"id":"notes","name":"Notes",
      "order":2,"inks":"c","address":"notes.example.com","who":"you","memory":0.9,"cpu":1,"version":"1.9",
      "day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0,1],"up24":0.998,"up30":0.9998,"containers":2,
      "backed_up":1798083000,"up_since":1798099440,"state":"up","updates":true,"muted_until":1,"by":"moi",
      "home":null,"next":null,"since":null,"why":null,"down_note":null,"busy_words":null,"monitor":true,
      "no":[]},{"id":"recipes","name":"Recipes","order":3,"inks":"h","address":"recipes.home","who":"home",
      "memory":0.5,"cpu":1,"version":"1.8","day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],
      "up24":1,"up30":0.9998,"containers":2,"backed_up":1798083000,"up_since":1797948300,"state":"up",
      "updates":true,"muted_until":1,"by":"moi","home":null,"next":"1.9","since":null,"why":null,
      "down_note":null,"busy_words":null,"monitor":true,"no":[]},{"id":"radio","name":"Radio","order":4,
      "inks":"d","address":"radio.home","who":"home","memory":0.2,"cpu":1,"version":"4.2","day":[1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"up24":1,"up30":1,"containers":2,"backed_up":1798083000,
      "up_since":1797846060,"state":"up","updates":true,"muted_until":1,"by":"moi","home":null,"next":null,
      "since":null,"why":null,"down_note":null,"busy_words":null,"monitor":true,"no":[]},{"id":"code",
      "name":"Code","order":5,"inks":"e","address":"code.example.com","who":"you","memory":0.7,"cpu":2,
      "version":"4.9","day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"up24":1,"up30":1,"containers":2,
      "backed_up":1798083000,"up_since":1797846060,"state":"up","updates":true,"muted_until":1,"by":"moi",
      "home":null,"next":null,"since":null,"why":null,"down_note":null,"busy_words":null,"monitor":true,
      "no":[]}],"lately":[{"icon":"safe","inks":"h","what":"Backup made","at":1798083000,"note":"4 databases, 1.2 GB"},
      {"icon":"ticket","inks":"d","what":"Notes 1.8 → 1.9","at":1798081920,"note":"by moi, at night"},
      {"icon":"plug","inks":"c","what":"Recipes started again","at":1797948300,"note":"it had stopped"}],
      "mcp":{"address":"https://moi.example.com/mcp","grants":[{"id":"laptop","name":"Claude, laptop",
      "level":"write","until":1798630860},{"id":"checks","name":"Claude, checks","level":"exec","until":1798285260},
      {"id":"phone","name":"ChatGPT, phone","level":"read","until":1800531660}],"windows":[{"grant":"laptop",
      "kind":"write","name":"Claude, laptop","from":1798102380,"until":1798116780,"changes":2,"why":"when you approved the removal of albums"}],
      "calls":[{"id":"c0","icon":"bell","inks":"e","command":"monitors sync","at":1798104360,"who":"Claude, laptop",
      "note":"1 change"},{"id":"c1","icon":"tag","inks":"a","command":"route add photos","at":1798104120,
      "who":"Claude, laptop","note":"1 change"},{"id":"c2","icon":"loupe","inks":"h","command":"status",
      "at":1798102500,"who":"ChatGPT, phone","note":"read"},{"id":"c3","icon":"tag","inks":"c","command":"route remove albums",
      "at":1798102320,"who":"Claude, laptop","note":"you said yes"},{"id":"c4","icon":"match","inks":"g",
      "command":"incus list","at":1798101060,"who":"Claude, checks","note":"root"},{"id":"c5","icon":"computer",
      "inks":"d","command":"clean","at":1798101000,"who":"Claude, checks","note":"read"},{"id":"c6",
      "icon":"safe","inks":"a","command":"backup --dry-run","at":1798099320,"who":"Claude, laptop",
      "note":"read"},{"id":"c7","icon":"door","inks":"g","command":"firewall status","at":1798099080,
      "who":"Claude, laptop","note":"read"},{"id":"c8","icon":"loupe","inks":"f","command":"audit",
      "at":1798098000,"who":"ChatGPT, phone","note":"read"},{"id":"c9","icon":"box","inks":"c","command":"updates",
      "at":1798097460,"who":"Claude, laptop","note":"read"}]},"metrics":{"source":"beszel","warm":75,
      "disks":[{"name":"System","used":118000000000,"size":480000000000},{"name":"Media","used":2900000000000,
      "size":4000000000000}],"by_memory":[["Media",2.4],["Photos",1.6],["Notes",0.9],["Code",0.7],
      ["Recipes",0.5],["Radio",0.2]],"by_cpu":[["Media",7],["Photos",3],["Code",2],["Notes",1]],"checks":[{"name":"Resources",
      "says":"memory, processor, heat","state":"up","up":1},{"name":"Storage","says":"every disk, room and health",
      "state":"up","up":1},{"name":"Services","says":"34 of 34 run","state":"up","up":0.998},{"name":"Tunnel",
      "says":"names from outside","state":"up","up":1}]},"backups":{"last":1798083000,"size":1200000000,
      "databases":4,"away":true,"kept":"7 days, 4 weeks, 12 months","next":1798169400,"running":null,
      "failed":null,"runs":[{"at":1798083000,"size":1200000000,"took":48},{"at":1797996600,"size":1200000000,
      "took":51},{"at":1797910200,"size":1100000000,"took":47}],"checks":[{"name":"Backup","says":"made every night",
      "state":"up","up":1,"seldom":true,"last":1798083000,"next":1798169400},{"name":"Restore test",
      "says":"a part is brought back, every week","state":"up","up":1,"seldom":true,"last":1797744600,
      "next":1798349400}]},"adguard":{"state":"works","blocked_share":0.17562693643517235,"blocked":4197,
      "questions":23900,"answers":12,"devices":14,"most":[["ads.example.com",812],["track.example.net",
      640],["pixel.example.org",388],["stats.example.com",201]],"checks":[{"name":"AdGuard DNS","says":"asked every minute",
      "state":"up","up":1}]},"secrets":{"list":[{"id":"github","name":"GitHub","used_by":"devbox",
      "state":"works","since":null,"never":false,"replace":{"title":"A new GitHub token","why":"Used for devbox.",
      "label":"GitHub token","permissions":"Contents and pull requests, read and write","link":"https://github.com/settings/personal-access-tokens/new"}},
      {"id":"cloudflare","name":"Cloudflare","used_by":"names, tunnel, backups","state":"works","since":null,
      "never":false,"replace":{"title":"A new Cloudflare token","why":"Used for names, tunnel, backups.",
      "label":"Cloudflare token","permissions":"Zone read, DNS edit, Tunnel edit","link":null}},{"id":"adguard",
      "name":"AdGuard","used_by":"names at home","state":"works","since":null,"never":false,"replace":{"title":"A new AdGuard password",
      "why":"Used for names at home.","label":"AdGuard password","permissions":"","link":null}},{"id":"kuma",
      "name":"Uptime Kuma","used_by":"monitors","state":"works","since":null,"never":false,"replace":{"title":"A new Uptime Kuma password",
      "why":"Used for monitors.","label":"Uptime Kuma password","permissions":"","link":null}},{"id":"beszel",
      "name":"Beszel","used_by":"metrics","state":"works","since":null,"never":false,"replace":{"title":"A new Beszel password",
      "why":"Used for metrics.","label":"Beszel password","permissions":"","link":null}},{"id":"email",
      "name":"E-mail","used_by":"alerts","state":"works","since":null,"never":false,"replace":{"title":"A new E-mail password",
      "why":"Used for alerts.","label":"E-mail password","permissions":"","link":null}}]},"logs":{"today":5,
      "more":true,"changes":[{"id":"c0","icon":"bell","inks":"e","what":"The monitor of Albums removed",
      "why":"Albums has no name any more.","before":"It was asked every minute","after":null,"at":1798104360,
      "who":"Claude, laptop","undo":"c2d0"},{"id":"c1","icon":"sign","inks":"a","what":"photos.example.com added",
      "why":"It may write without asking.","before":null,"after":"photos.example.com → the container photos, port 2342, behind a sign-in",
      "at":1798104120,"who":"Claude, laptop","undo":"c41d"},{"id":"c2","icon":"sign","inks":"c","what":"albums.example.com removed",
      "why":"You said yes to it.","before":"albums.example.com → the container albums","after":null,
      "at":1798102320,"who":"Claude, laptop, you said yes","undo":"d10e"},{"id":"c3","icon":"ticket",
      "inks":"d","what":"Notes: 1.8 → 1.9","why":"A new version was there, and Notes updates by itself.",
      "before":"notes:latest, 1.8","after":"notes:latest, 1.9","at":1798081920,"who":"moi, by itself",
      "undo":"8e02"},{"id":"c4","icon":"scissors","inks":"c","what":"212 MB of old images removed",
      "why":"Nothing uses them any more.","before":"Three images of old versions","after":null,"at":1798081500,
      "who":"moi, by itself","undo":null},{"id":"c5","icon":"computer","inks":"e","what":"Devbox in Beszel: paused",
      "why":"The devbox sleeps (since 22:40), and the hub would call it down while it does.","before":"Up: the hub asks it every minute",
      "after":"Paused: the hub does not ask it","at":1798065660,"who":"moi, by itself","undo":null},
      {"id":"c6","icon":"bell","inks":"b","what":"Media: muted for 1 hour","why":"You asked for it in the app.",
      "before":"It rings when it is down","after":"Muted for 1 hour","at":1798056840,"who":"you, iPhone",
      "undo":null},{"id":"c7","icon":"envelope","inks":"h","what":"AdGuard's secret shown","why":"You asked for it in the app.",
      "before":"Kept in moi's secrets","after":"Shown on this device","at":1798051200,"who":"you, iPhone",
      "undo":null}],"jobs":[{"name":"Backup","at":1798083000,"note":"48 s","ok":true},{"name":"Updates",
      "at":1798081920,"note":"1 taken, 2 wait for you","ok":true},{"name":"Cleanup","at":1798081500,
      "note":"212 MB","ok":true},{"name":"Context","at":1798104600,"note":"nothing new","ok":true},
      {"name":"Certificate","at":1797825600,"note":"61 days left","ok":true},{"name":"Snapshot","at":1797739800,
      "note":"no answer, worked at the 2nd try","ok":false}]},"devbox":{"state":"asleep","since":1798065600,
      "version":"1.15.0","next":"1.16.0","next_since":1798092000,"memory":[3328599654.4,8589934592],
      "disk":[65498251264,128849018880],"names":["dev.example.com"],"home":["dev.home"],"checks":[{"name":"Devbox",
      "says":"answers when it is asked","state":"up","up":1},{"name":"Devbox Updates","says":"looked for every day",
      "state":"up","up":1}]},"settings":{"version":"2","rings_down":true,"here_rings":true,"none_rings":false,
      "demo":true,"passcode":{"digits":6,"mark":"demo"},"ringing":[{"id":"iphone","name":"iPhone",
      "here":true,"last":1798105080,"rings":true},{"id":"mac","name":"MacBook","last":1798060200,
      "rings":true}],"devices":[{"id":"d1","name":"Safari on iPhone","here":true,"last":1798105260},
      {"id":"d2","name":"moi on iPhone","last":1798105020},{"id":"d3","name":"Chrome on Mac","last":1798048800}],
      "tokens":[{"id":"t1","name":"Morning script","starts":"moi_x2Af","last":1798092000}],"link":{"id":"l1",
      "address":"https://server.example.com/context/q7Rk2vXw9TfLm4ZpB8sHcA?v=1798104000","made":1798104000,
      "until":1798107620,"read":2},"passkeys":[{"id":"k1","name":"iPhone","made":1796299200,"used":1798105200},
      {"id":"k2","name":"MacBook","made":1796299200,"used":1798048800}]}}
      """#

    /// By the place on the board and its name: the parts that are others, by their names in `values`.
    static let all: [String: String] = [
      "home/nothing-needs-you": "needs0 apps0 mcp0 metrics0",
      "home/something-is-wrong": "needs1 apps0 mcp0 metrics0",
      "home/much-at-once": "needs2 apps1 mcp0 metrics0",
      "home/the-server-is-starting": "up_since0 boot0 needs0 apps2 mcp0 metrics0",
      "home/everything-is-up": "up_since0 boot1 needs0 apps3 mcp0 metrics0",
      "home/one-did-not-come-back": "up_since0 boot2 needs0 apps4 mcp0 metrics0",
      "home/no-phone-can-ring": "needs0 apps0 mcp0 metrics0 settings0",
      "apps/all-are-up": "needs0 apps5 mcp0 metrics0",
      "apps/held": "needs0 apps0 mcp0 metrics0",
      "apps/at-work": "needs0 apps6 mcp0 metrics0",
      "apps/pressed-on-another-device": "needs0 doing0 apps0 mcp0 metrics0",
      "apps/stopped-not-watched": "needs0 apps7 mcp0 metrics0",
      "apps/muted": "needs3 apps8 mcp0 metrics0",
      "apps/in-devbox": "needs0 apps9 mcp0 metrics0 devbox0",
      "apps/one-app-only": "needs0 apps10 mcp0 metrics0",
      "apps/twenty-apps": "needs0 apps11 mcp0 metrics0",
      "apps/no-app-has-a-name":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "apps/an-app": "needs0 apps0 mcp0 metrics0",
      "apps/an-app-further-down": "needs0 apps0 mcp0 metrics0",
      "apps/a-new-version": "needs0 apps0 mcp0 metrics0",
      "apps/being-updated": "needs0 apps12 mcp0 metrics0",
      "apps/stopped": "needs0 apps3 mcp0 metrics0",
      "apps/very-long-names": "needs0 apps13 mcp0 metrics0",
      "apps/no-such-app": "needs0 apps0 mcp0 metrics0",
      "questions/the-question": "needs4 apps0 mcp0 metrics0 approval0",
      "questions/the-stamp-hangs-over-it": "needs4 apps0 mcp0 metrics0 approval0",
      "questions/applying": "needs4 apps0 mcp0 metrics0 approval1",
      "questions/done": "needs0 apps0 mcp0 metrics0 approval2",
      "questions/say-why-if-you-like": "needs4 apps0 mcp0 metrics0 approval0",
      "questions/denied": "needs0 apps0 mcp0 metrics0 approval3",
      "questions/as-root": "needs4 apps0 mcp0 metrics0 approval4",
      "questions/it-needs-a-secret": "needs4 apps0 mcp0 metrics0 approval5",
      "questions/the-server-moved-on": "needs4 apps0 mcp0 metrics0 approval6",
      "questions/what-it-answered-for-you": "needs4 apps0 mcp0 metrics0 approval7",
      "questions/it-stopped-half-way": "needs0 apps0 mcp0 metrics0 approval8",
      "questions/it-ran-out": "needs0 apps0 mcp0 metrics0 approval9",
      "questions/the-session-has-ended": "needs0 apps0 mcp0 metrics0 approval10",
      "questions/more-than-four-changes": "needs4 apps0 mcp0 metrics0 approval11",
      "questions/no-such-question": "needs0 apps0 mcp0 metrics0",
      "mcp/one-is-being-ended": "doing1",
      "mcp/nobody-can-use-moi":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "mcp/no-call-yet":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "mcp/it-has-root": "needs0 apps0 mcp2 metrics0",
      "mcp/nothing-in-it-yet": "needs0 apps0 mcp3 metrics0",
      "mcp/reading-what-ran": "needs0 apps0 mcp2 metrics0",
      "mcp/this-window-has-ended": "needs0 apps0 mcp0 metrics0",
      "server/server": "needs0 apps0 mcp0 metrics0",
      "server/several-things-are-wrong": "needs0 apps0 mcp0 metrics0 backups1 secrets0",
      "server/it-has-less":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "server/metrics": "needs0 apps0 mcp0 metrics0",
      "server/a-finger-on-it": "needs0 apps0 mcp0 metrics0",
      "server/a-week-opened": "needs0 apps0 mcp0 metrics0",
      "server/disks-by-app-checks": "needs0 apps0 mcp0 metrics0",
      "server/a-check-fails": "needs0 apps0 mcp0 metrics2",
      "server/without-beszel":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "server/what-cant-be-read": "needs0 numbers0 apps0 mcp0 metrics0",
      "server/backed-up": "needs0 apps0 mcp0 metrics0",
      "server/backing-up": "needs0 apps0 mcp0 metrics0 backups2",
      "server/not-off-this-server": "needs0 apps0 mcp0 metrics0 backups3",
      "server/no-backup-yet":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "server/adguard": "needs0 apps0 mcp0 metrics0",
      "server/adguard-long-addresses": "needs0 apps0 mcp0 metrics0 adguard1",
      "server/set-up-wrong": "needs0 apps0 mcp0 metrics0 adguard2",
      "server/secrets": "needs0 apps0 mcp0 metrics0",
      "server/two-are-not-right": "needs0 apps0 mcp0 metrics0 secrets1",
      "server/shown-for-half-a-minute": "needs0 apps0 mcp0 metrics0",
      "server/a-new-one": "needs0 apps0 mcp0 metrics0 secrets2",
      "server/refused": "needs0 apps0 mcp0 metrics0 secrets3",
      "server/it-works": "needs0 apps0 mcp0 metrics0",
      "server/no-such-secret": "needs0 apps0 mcp0 metrics0",
      "server/logs": "needs0 apps0 mcp0 metrics0",
      "server/a-change-opened-one-undone": "needs0 apps0 mcp0 metrics0 logs1",
      "server/jobs": "needs0 apps0 mcp0 metrics0",
      "server/earlier-ones": "needs0 apps0 mcp0 metrics0",
      "server/nothing-yet":
        "needs0 apps90 lately90 mcp1 metrics1 backups0 adguard0 logs0 devbox90 settings1",
      "server/devbox-is-asleep": "needs0 apps0 mcp0 metrics0",
      "server/waking-up": "needs0 apps0 mcp0 metrics0 devbox1",
      "server/awake": "needs0 apps0 mcp0 metrics0 devbox2",
      "server/being-updated": "needs0 apps0 mcp0 metrics0 devbox3",
      "server/being-put-to-sleep-elsewhere": "needs0 doing2 apps0 mcp0 metrics0 devbox2",
      "server/it-doesnt-answer": "needs0 apps0 mcp0 metrics0 devbox4",
      "terminal/away-for-a-quarter-of-an-hour": "needs0 apps0 mcp0 metrics0",
      "terminal/open-terminal": "needs0 apps0 mcp0 metrics0",
      "settings/settings": "needs0 apps0 mcp0 metrics0",
      "settings/settings-further-down": "needs0 apps0 mcp0 metrics0",
      "settings/connection": "needs0 apps0 mcp0 metrics0",
      "settings/lock": "needs0 apps0 mcp0 metrics0",
      "settings/lock-off": "needs0 apps0 mcp0 metrics0",
      "settings/passcode": "needs0 apps0 mcp0 metrics0",
      "settings/passcode-none-yet": "needs0 apps0 mcp0 metrics0 settings2",
      "settings/another-passcode": "needs0 apps0 mcp0 metrics0",
      "settings/remove-a-passkey": "needs0 apps0 mcp0 metrics0",
      "settings/devices": "needs0 apps0 mcp0 metrics0",
      "settings/only-this-one": "needs0 apps0 mcp0 metrics0 settings3",
      "settings/sign-one-out": "needs0 apps0 mcp0 metrics0",
      "settings/sign-out-everywhere": "needs0 apps0 mcp0 metrics0",
      "settings/api-tokens": "needs0 apps0 mcp0 metrics0",
      "settings/a-new-token": "needs0 apps0 mcp0 metrics0 settings4",
      "settings/make-a-token": "needs0 apps0 mcp0 metrics0",
      "settings/stop-a-token": "needs0 apps0 mcp0 metrics0",
      "settings/notifications": "needs0 apps0 mcp0 metrics0",
      "settings/this-iphone-doesnt-ring-yet": "needs0 apps0 mcp0 metrics0",
      "settings/notifications-are-off": "needs0 apps0 mcp0 metrics0",
      "settings/context-link-open": "needs0 apps0 mcp0 metrics0",
      "settings/context-link-closed": "needs0 apps0 mcp0 metrics0 settings1",
      "settings/about": "needs0 apps0 mcp0 metrics0",
      "asking/stop": "needs0 apps0 mcp0 metrics0",
      "asking/show-a-secret": "needs0 apps0 mcp0 metrics0",
      "asking/take-it-back": "needs0 apps0 mcp0 metrics0",
      "asking/a-new-address": "needs0 apps0 mcp0 metrics0",
      "asking/another-server": "needs0 apps0 mcp0 metrics0",
      "says/done-with-a-way-back": "needs0 apps3 mcp0 metrics0",
      "says/being-taken-back": "needs0 doing3 apps3 mcp0 metrics0",
      "says/a-device-is-being-signed-out": "needs0 doing4 apps0 mcp0 metrics0",
      "says/a-switch-at-work": "needs0 doing5 apps0 mcp0 metrics0",
      "says/not-done": "needs0 apps0 mcp0 metrics0",
      "says/the-context-link": "needs0 apps0 mcp0 metrics0",
      "says/back-online": "needs0 apps0 mcp0 metrics0",
      "says/another-device-changed-it": "needs0 apps0 mcp0 metrics0",
      "says/your-server-has-a-newer-moi": "needs0 apps0 mcp0 metrics0",
      "says/moi-has-stopped": "needs0 apps0 mcp0 metrics0",
      "says/this-page-went-dark": "needs0 apps0 mcp0 metrics0",
      "says/no-such-page": "needs0 apps0 mcp0 metrics0",
      "day/a-question-by-day": "needs4 apps0 mcp0 metrics0 approval0",
      "day/done-by-day": "needs0 apps0 mcp0 metrics0 approval2",
      "day/metrics-by-day": "needs0 apps0 mcp0 metrics0",
      "day/large-text-a-question": "needs4 apps0 mcp0 metrics0 approval0",
    ]

    static let values: [String: String] = [
      "apps90": "[]",
      "devbox90": "null",
      "lately90": "[]",
      "needs0": #"""
      []
      """#,
      "apps0": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4","no":[],
      "order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "mcp0": #"""
      {"address":"https://moi.example.com/mcp","calls":[{"at":1798104360,"command":"monitors sync",
      "icon":"bell","id":"c0","inks":"e","note":"1 change","who":"Claude, laptop"},{"at":1798104120,
      "command":"route add photos","icon":"tag","id":"c1","inks":"a","note":"1 change","who":"Claude, laptop"},
      {"at":1798102500,"command":"status","icon":"loupe","id":"c2","inks":"h","note":"read","who":"ChatGPT, phone"},
      {"at":1798102320,"command":"route remove albums","icon":"tag","id":"c3","inks":"c","note":"you said yes",
      "who":"Claude, laptop"},{"at":1798101060,"command":"incus list","icon":"match","id":"c4","inks":"g",
      "note":"root","who":"Claude, checks"},{"at":1798101000,"command":"clean","icon":"computer",
      "id":"c5","inks":"d","note":"read","who":"Claude, checks"},{"at":1798099320,"command":"backup --dry-run",
      "icon":"safe","id":"c6","inks":"a","note":"read","who":"Claude, laptop"},{"at":1798099080,"command":"firewall status",
      "icon":"door","id":"c7","inks":"g","note":"read","who":"Claude, laptop"},{"at":1798098000,"command":"audit",
      "icon":"loupe","id":"c8","inks":"f","note":"read","who":"ChatGPT, phone"},{"at":1798097460,
      "command":"updates","icon":"box","id":"c9","inks":"c","note":"read","who":"Claude, laptop"}],
      "grants":[{"id":"laptop","level":"write","name":"Claude, laptop","until":1798630860},{"id":"checks",
      "level":"exec","name":"Claude, checks","until":1798285260},{"id":"phone","level":"read","name":"ChatGPT, phone",
      "until":1800531660}],"windows":[]}
      """#,
      "metrics0": #"""
      {"by_cpu":[["Media",7],["Photos",3],["Code",2],["Notes",1]],"by_memory":[["Media",2.4],["Photos",
      1.6],["Notes",0.9],["Code",0.7],["Recipes",0.5],["Radio",0.2]],"checks":[{"name":"Resources",
      "says":"memory, processor, heat","state":"up","up":1},{"name":"Storage","says":"every disk, room and health",
      "state":"up","up":1},{"name":"Services","says":"34 of 34 run","state":"up","up":1},{"name":"Tunnel",
      "says":"names from outside","state":"up","up":1}],"disks":[{"name":"System","size":480000000000,
      "used":118000000000},{"name":"Media","size":4000000000000,"used":2900000000000}],"source":"beszel",
      "warm":75}
      """#,
      "needs1": #"""
      [{"go":"/server/secrets","icon":"envelope","id":"secret-github","kind":"wrong","note":"devbox can't open pull requests",
      "title":"GitHub refuses its secret"},{"command":"moi check","icon":"tunnel","id":"cf","inks":"c",
      "kind":"wrong","note":"nobody outside can open your apps","title":"The tunnel isn't connected"}]
      """#,
      "needs2": #"""
      [{"app":"code","id":"down-code","kind":"down","since":1798105080,"title":"Code","why":"It answers 502."},
      {"app":"media","id":"down-media","kind":"down","since":1798105080,"title":"Media","why":"Connection refused."},
      {"id":"photos","kind":"approval","title":"Remove photos.example.com","until":1798108770,"who":"Claude, checks"},
      {"asks":"Remove the old job","icon":"scissors","id":"old-report","kind":"asks","no":"Keep it",
      "note":"report-old: no app of yours needs it","title":"An old nightly job still runs","yes":"Remove it"},
      {"go":"/server/secrets","icon":"envelope","id":"secret-github","kind":"wrong","note":"devbox can't open pull requests",
      "title":"GitHub refuses its secret"},{"command":"moi check","icon":"tunnel","id":"cf","inks":"c",
      "kind":"wrong","note":"nobody outside can open your apps","title":"The tunnel isn't connected"}]
      """#,
      "apps1": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":1798105080,"state":"down","up24":0.998,"up30":0.9996,
      "up_since":1797846060,"updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},
      {"address":"photos.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":3,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home",
      "id":"photos","inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4",
      "no":[],"order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,0],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":1798105080,"state":"down",
      "up24":0.998,"up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":"It answers 502."}]
      """#,
      "up_since0": #"""
      1798105140
      """#,
      "boot0": #"""
      {"at":1798105140,"quiet_until":1798105740}
      """#,
      "apps2": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4","no":[],
      "order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"starting","up24":1,"up30":0.9998,"up_since":1797948300,
      "updates":true,"version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,
      "muted_until":1,"name":"Radio","next":null,"no":[],"order":4,"since":null,"state":"stopped",
      "up24":1,"up30":1,"up_since":1797846060,"updates":true,"version":"4.2","who":"home","why":null},
      {"address":"code.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"code","inks":"e","memory":0.7,"monitor":true,"muted_until":1,"name":"Code","next":null,
      "no":[],"order":5,"since":null,"state":"starting","up24":1,"up30":1,"up_since":1797846060,"updates":true,
      "version":"4.9","who":"you","why":null}]
      """#,
      "boot1": #"""
      {"at":1798105140,"done":1798105220,"quiet_until":1798105740}
      """#,
      "apps3": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4","no":[],
      "order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"stopped","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "boot2": #"""
      {"at":1798104540,"quiet_until":1798105140}
      """#,
      "apps4": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"down","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":null},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4","no":[],
      "order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"stopped","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "settings0": #"""
      {"demo":true,"devices":[{"here":true,"id":"d1","last":1798105260,"name":"Safari on iPhone"},
      {"id":"d2","last":1798105020,"name":"moi on iPhone"},{"id":"d3","last":1798048800,"name":"Chrome on Mac"}],
      "here_rings":true,"link":{"address":"https://server.example.com/context/q7Rk2vXw9TfLm4ZpB8sHcA?v=1798104000",
      "id":"l1","made":1798104000,"read":2,"until":1798107620},"none_rings":true,"passcode":{"digits":6,
      "mark":"demo"},"passkeys":[{"id":"k1","made":1796299200,"name":"iPhone","used":1798105200},
      {"id":"k2","made":1796299200,"name":"MacBook","used":1798048800}],"ringing":[{"here":true,"id":"iphone",
      "last":1798105080,"name":"iPhone","rings":true},{"id":"mac","last":1798060200,"name":"MacBook",
      "rings":true}],"rings_down":true,"tokens":[{"id":"t1","last":1798092000,"name":"Morning script",
      "starts":"moi_x2Af"}],"version":"2"}
      """#,
      "apps5": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":null,"no":[],
      "order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":null,
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "apps6": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"starting","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused.","work":{"done":0.55,
      "step":"Starting it"}},{"address":"photos.example.com","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":"photos.home","id":"photos","inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos",
      "next":"2.4","no":[],"order":1,"since":null,"state":"updating","up24":1,"up30":0.9999,"up_since":1797846060,
      "updates":true,"version":"2.3","who":"you","why":null,"work":{"done":0.42,"step":"Copying its data"}},
      {"address":"notes.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0,1],"down_note":null,"home":null,
      "id":"notes","inks":"c","memory":0.9,"monitor":true,"muted_until":1,"name":"Notes","next":null,
      "no":[],"order":2,"since":null,"state":"up","up24":0.998,"up30":0.9998,"up_since":1798099440,
      "updates":true,"version":"1.9","who":"you","why":null},{"address":"recipes.home","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"recipes","inks":"h","memory":0.5,"monitor":true,
      "muted_until":1,"name":"Recipes","next":"1.9","no":[],"order":3,"since":null,"state":"up","up24":1,
      "up30":0.9998,"up_since":1797948300,"updates":true,"version":"1.8","who":"home","why":null},
      {"address":"radio.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio","next":null,
      "no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,"updates":true,
      "version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "doing0": #"""
      ["updates now:photos"]
      """#,
      "apps7": #"""
      [{"address":"radio.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio","next":null,
      "no":[],"order":4,"since":null,"state":"stopped","up24":1,"up30":1,"up_since":1797846060,"updates":true,
      "version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"unwatched",
      "up24":1,"up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null},
      {"address":"notes.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0,1],"down_note":null,"home":null,
      "id":"notes","inks":"c","memory":0.9,"monitor":true,"muted_until":1,"name":"Notes","next":null,
      "no":[],"order":2,"since":null,"state":"up","up24":0.998,"up30":0.9998,"up_since":1798099440,
      "updates":true,"version":"1.9","who":"you","why":null}]
      """#,
      "needs3": #"""
      [{"app":"media","id":"down-media","kind":"down","since":1798105080,"title":"Media","why":"Connection refused."}]
      """#,
      "apps8": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1798108860,"name":"Media",
      "next":null,"no":[],"order":0,"since":1798105080,"state":"down","up24":0.998,"up30":0.9996,
      "up_since":1797846060,"updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},
      {"address":"photos.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":3,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home",
      "id":"photos","inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4",
      "no":[],"order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "apps9": #"""
      [{"address":"code.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":0,
      "cpu":null,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"code","inks":"e","memory":null,"monitor":true,"muted_until":1,"name":"Code","next":null,
      "no":[],"order":5,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,"updates":true,
      "version":"4.9","who":"you","why":null},{"address":"recipes.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":0,"cpu":null,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],
      "down_note":null,"home":null,"id":"recipes","inks":"h","memory":null,"monitor":true,"muted_until":1,
      "name":"Recipes","next":null,"no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,
      "up_since":1797948300,"updates":true,"version":"1.8","who":"home","why":null}]
      """#,
      "devbox0": #"""
      {"checks":[{"name":"Devbox","says":"answers when it is asked","state":"up","up":1},{"name":"Devbox Updates",
      "says":"looked for every day","state":"up","up":1}],"disk":[65498251264,128849018880],"home":["dev.home"],
      "memory":[3328599654.4,8589934592],"names":["code.example.com","dev.example.com"],"next":"1.16.0",
      "next_since":1798092000,"since":1798065600,"state":"asleep","version":"1.15.0"}
      """#,
      "apps10": #"""
      [{"address":"notes.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0,1],"down_note":null,"home":null,
      "id":"notes","inks":"c","memory":0.9,"monitor":true,"muted_until":1,"name":"Notes","next":null,
      "no":[],"order":2,"since":null,"state":"up","up24":0.998,"up30":0.9998,"up_since":1798099440,
      "updates":true,"version":"1.9","who":"you","why":null}]
      """#,
      "apps11": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4","no":[],
      "order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null},{"address":"albums.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"albums",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Albums","next":null,"no":[],
      "order":6,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null},{"address":"bakery.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"bakery","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Bakery","next":null,"no":[],"order":7,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"chess.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"chess","inks":"d","memory":0.5,"monitor":true,"muted_until":1,"name":"Chess","next":null,
      "no":[],"order":8,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"diary.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"diary","inks":"e","memory":0.2,"monitor":true,
      "muted_until":1,"name":"Diary","next":null,"no":[],"order":9,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.2","who":"home","why":null},{"address":"events.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"events","inks":"f",
      "memory":0.7,"monitor":true,"muted_until":1,"name":"Events","next":null,"no":[],"order":10,
      "since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,"updates":true,"version":"4.9",
      "who":"you","why":null},{"address":"films.example.com","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":"photos.home","id":"films","inks":"h","memory":1.6,"monitor":true,"muted_until":1,"name":"Films",
      "next":null,"no":[],"order":11,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,
      "updates":true,"version":"2.3","who":"you","why":null},{"address":"garden.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"garden","inks":"b","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Garden","next":null,"no":[],"order":12,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"house.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"house","inks":"a","memory":0.5,"monitor":true,"muted_until":1,"name":"House","next":null,
      "no":[],"order":13,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"ideas.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"ideas","inks":"c","memory":0.2,"monitor":true,
      "muted_until":1,"name":"Ideas","next":null,"no":[],"order":14,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.2","who":"home","why":null},{"address":"jobs.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"jobs","inks":"d",
      "memory":0.7,"monitor":true,"muted_until":1,"name":"Jobs","next":null,"no":[],"order":15,"since":null,
      "state":"up","up24":1,"up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you",
      "why":null},{"address":"kitchen.example.com","backed_up":1798083000,"busy_words":null,"by":"moi",
      "containers":2,"cpu":3,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":"photos.home","id":"kitchen","inks":"e","memory":1.6,"monitor":true,"muted_until":1,
      "name":"Kitchen","next":null,"no":[],"order":16,"since":null,"state":"up","up24":1,"up30":0.9999,
      "up_since":1797846060,"updates":true,"version":"2.3","who":"you","why":null},{"address":"letters.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"letters","inks":"f",
      "memory":0.9,"monitor":true,"muted_until":1,"name":"Letters","next":null,"no":[],"order":17,
      "since":null,"state":"stopped","up24":0.998,"up30":0.9998,"up_since":1798099440,"updates":true,
      "version":"1.9","who":"you","why":null},{"address":"maps.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"maps","inks":"h","memory":0.5,"monitor":true,
      "muted_until":1,"name":"Maps","next":null,"no":[],"order":18,"since":null,"state":"unwatched",
      "up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,"version":"1.8","who":"home","why":null},
      {"address":"news.example.com","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"news","inks":"b","memory":0.2,"monitor":true,"muted_until":1,"name":"News","next":null,
      "no":[],"order":19,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,"updates":true,
      "version":"4.2","who":"home","why":null}]
      """#,
      "mcp1": #"""
      {"address":"https://moi.example.com/mcp","calls":[],"grants":[],"windows":[]}
      """#,
      "metrics1": #"""
      {"by_cpu":[],"by_memory":[],"checks":[{"name":"Resources","says":"memory, processor, heat",
      "state":"up","up":1},{"name":"Storage","says":"every disk, room and health","state":"up","up":1},
      {"name":"Services","says":"34 of 34 run","state":"up","up":1},{"name":"Tunnel","says":"names from outside",
      "state":"up","up":1}],"disks":[{"name":"System","size":480000000000,"used":118000000000},{"name":"Media",
      "size":4000000000000,"used":2900000000000}],"source":"moi","warm":75}
      """#,
      "backups0": #"""
      {"away":true,"checks":[{"last":null,"name":"Backup","next":1798169400,"says":"made every night",
      "seldom":true,"state":"up","up":1},{"last":null,"name":"Restore test","next":1798349400,"says":"a part is brought back, every week",
      "seldom":true,"state":"up","up":1}],"databases":4,"failed":null,"kept":"7 days, 4 weeks, 12 months",
      "last":null,"next":1798169400,"running":null,"runs":[],"size":1200000000}
      """#,
      "adguard0": #"""
      null
      """#,
      "logs0": #"""
      {"changes":[],"jobs":[{"at":1798083000,"name":"Backup","note":"48 s","ok":true},{"at":1798081920,
      "name":"Updates","note":"1 taken, 2 wait for you","ok":true},{"at":1798081500,"name":"Cleanup",
      "note":"212 MB","ok":true},{"at":1798104600,"name":"Context","note":"nothing new","ok":true},
      {"at":1797825600,"name":"Certificate","note":"61 days left","ok":true},{"at":1797739800,"name":"Snapshot",
      "note":"no answer, worked at the 2nd try","ok":false}],"more":false,"today":0}
      """#,
      "settings1": #"""
      {"demo":true,"devices":[{"here":true,"id":"d1","last":1798105260,"name":"Safari on iPhone"},
      {"id":"d2","last":1798105020,"name":"moi on iPhone"},{"id":"d3","last":1798048800,"name":"Chrome on Mac"}],
      "here_rings":true,"link":null,"none_rings":false,"passcode":{"digits":6,"mark":"demo"},"passkeys":[{"id":"k1",
      "made":1796299200,"name":"iPhone","used":1798105200},{"id":"k2","made":1796299200,"name":"MacBook",
      "used":1798048800}],"ringing":[{"here":true,"id":"iphone","last":1798105080,"name":"iPhone",
      "rings":true},{"id":"mac","last":1798060200,"name":"MacBook","rings":true}],"rings_down":true,
      "tokens":[{"id":"t1","last":1798092000,"name":"Morning script","starts":"moi_x2Af"}],"version":"2"}
      """#,
      "apps12": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photos.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photos.home","id":"photos",
      "inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photos","next":"2.4","no":[],
      "order":1,"since":null,"state":"updating","up24":1,"up30":0.9999,"up_since":1797846060,"updates":true,
      "version":"2.3","who":"you","why":null,"work":{"done":0.42,"step":"Copying its data"}},{"address":"notes.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c",
      "memory":0.9,"monitor":true,"muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,
      "state":"up","up24":0.998,"up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9",
      "who":"you","why":null},{"address":"recipes.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes",
      "next":"1.9","no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,
      "updates":true,"version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,
      "muted_until":1,"name":"Radio","next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e",
      "memory":0.7,"monitor":true,"muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,
      "state":"up","up24":1,"up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you",
      "why":null}]
      """#,
      "apps13": #"""
      [{"address":"media.example.com","backed_up":1798083000,"busy_words":"Whoever is watching is cut off.",
      "by":"moi","containers":2,"cpu":7,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":"Its container stopped by itself at 09:38.",
      "home":null,"id":"media","inks":"b","memory":2.4,"monitor":true,"muted_until":1,"name":"Media",
      "next":null,"no":[],"order":0,"since":null,"state":"up","up24":1,"up30":0.9996,"up_since":1797846060,
      "updates":true,"version":"10.8","who":"anyone","why":"Connection refused."},{"address":"photographs-of-the-whole-family.media.example.com",
      "backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,"cpu":3,"day":[1,1,1,1,1,
      1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":"photographs-of-the-whole-family.home",
      "id":"photos","inks":"a","memory":1.6,"monitor":true,"muted_until":1,"name":"Photographs of the whole family since 1962",
      "next":null,"no":[],"order":1,"since":null,"state":"up","up24":1,"up30":0.9999,"up_since":1797846060,
      "updates":true,"version":"2.3","who":"you","why":null},{"address":"notes.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,0,1],"down_note":null,"home":null,"id":"notes","inks":"c","memory":0.9,"monitor":true,
      "muted_until":1,"name":"Notes","next":null,"no":[],"order":2,"since":null,"state":"up","up24":0.998,
      "up30":0.9998,"up_since":1798099440,"updates":true,"version":"1.9","who":"you","why":null},
      {"address":"recipes.home","backed_up":1798083000,"busy_words":null,"by":"moi","containers":2,
      "cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,"home":null,
      "id":"recipes","inks":"h","memory":0.5,"monitor":true,"muted_until":1,"name":"Recipes","next":"1.9",
      "no":[],"order":3,"since":null,"state":"up","up24":1,"up30":0.9998,"up_since":1797948300,"updates":true,
      "version":"1.8","who":"home","why":null},{"address":"radio.home","backed_up":1798083000,"busy_words":null,
      "by":"moi","containers":2,"cpu":1,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"down_note":null,
      "home":null,"id":"radio","inks":"d","memory":0.2,"monitor":true,"muted_until":1,"name":"Radio",
      "next":null,"no":[],"order":4,"since":null,"state":"up","up24":1,"up30":1,"up_since":1797846060,
      "updates":true,"version":"4.2","who":"home","why":null},{"address":"code.example.com","backed_up":1798083000,
      "busy_words":null,"by":"moi","containers":2,"cpu":2,"day":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
      1,1,1,1,1,1,1,1],"down_note":null,"home":null,"id":"code","inks":"e","memory":0.7,"monitor":true,
      "muted_until":1,"name":"Code","next":null,"no":[],"order":5,"since":null,"state":"up","up24":1,
      "up30":1,"up_since":1797846060,"updates":true,"version":"4.9","who":"you","why":null}]
      """#,
      "needs4": #"""
      [{"id":"photos","kind":"approval","title":"Remove photos.example.com","until":1798108770,"who":"Claude, checks"}]
      """#,
      "approval0": #"""
      {"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"icon":"tunnel","id":"tunnel",
      "note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"icon":"sign","id":"dns","note":"photos.example.com → none",
      "undo":"91c2","what":"DNS record"},{"icon":"bell","id":"kuma","note":"Photos monitor → paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"shown":"demo","state":"waits","until":1798108770,"who":"Claude, checks",
      "why":"it removes something","window":true}
      """#,
      "approval1": #"""
      {"answered":1798105260,"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"failed":false,
      "icon":"tunnel","id":"tunnel","made":true,"note":"photos → none","undo":"7f3a","what":"Tunnel rule"},
      {"failed":false,"icon":"sign","id":"dns","made":false,"note":"photos.example.com → none","undo":"91c2",
      "what":"DNS record"},{"failed":false,"icon":"bell","id":"kuma","made":false,"note":"Photos monitor → paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"shown":"demo","state":"applying","until":1798108770,"who":"Claude, checks",
      "why":"it removes something","window":true}
      """#,
      "approval2": #"""
      {"answered":1798105260,"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"failed":false,
      "icon":"tunnel","id":"tunnel","made":true,"note":"photos → none","undo":"7f3a","what":"Tunnel rule"},
      {"failed":false,"icon":"sign","id":"dns","made":true,"note":"photos.example.com → none","undo":"91c2",
      "what":"DNS record"},{"failed":false,"icon":"bell","id":"kuma","made":true,"note":"Photos monitor → paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"shown":"demo","state":"done","took":1.8,"until":1798108770,"who":"Claude, checks",
      "why":"it removes something","window":true}
      """#,
      "approval3": #"""
      {"answered":1798105260,"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"icon":"tunnel",
      "id":"tunnel","note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"icon":"sign","id":"dns",
      "note":"photos.example.com → none","undo":"91c2","what":"DNS record"},{"icon":"bell","id":"kuma",
      "note":"Photos monitor → paused","undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos",
      "did":"photos.example.com is gone","id":"photos","lasts":3600,"reason":"Keep photos, I still share albums from it.",
      "shown":"demo","state":"denied","until":1798108770,"who":"Claude, checks","why":"it removes something",
      "window":true}
      """#,
      "approval4": #"""
      {"asks":"Run a command as root","at":1798105170,"changes":[],"command":"docker exec photos sh -c 'cd /data && find . -name \"*.tmp\" -mtime +7 -print0 | xargs -0 rm -f && du -sh .'",
      "did":"The command ran","id":"photos","lasts":3600,"limit":"10 min","root":true,"shown":"demo",
      "state":"waits","undoable":false,"until":1798108770,"where":"the real server","who":"Claude, checks",
      "why":"it runs as root on the real server, outside a root window","window":false}
      """#,
      "approval5": #"""
      {"asks":"Run moi init domain?","at":1798105170,"changes":[{"icon":"tunnel","id":"tunnel","note":"none → moi, at Cloudflare",
      "what":"Tunnel"},{"icon":"sign","id":"dns","note":"*.example.com → the tunnel","what":"DNS record"}],
      "command":"init domain","did":"photos.example.com is gone","id":"photos","lasts":3600,"secrets":[{"label":"Cloudflare API token",
      "link":"https://example.com/tokens","name":"cloudflare","permissions":"Zone read, DNS edit, Tunnel edit",
      "title":"A new Cloudflare token"}],"shown":"demo","state":"waits","until":1798108770,"where":"at Cloudflare and here",
      "who":"Claude, checks","why":"it needs a secret from you","window":false}
      """#,
      "approval6": #"""
      {"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"icon":"tunnel","id":"tunnel",
      "note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"icon":"sign","id":"dns","note":"photos.example.com → none",
      "undo":"91c2","what":"DNS record"},{"dropped":true,"icon":"bell","id":"kuma","note":"already paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"moved":"Someone paused the Photos monitor at 09:40. It's one change fewer.",
      "shown":"demo","state":"waits","until":1798108770,"who":"Claude, checks","why":"it removes something",
      "window":true}
      """#,
      "approval7": #"""
      {"answers":[{"answer":"yes","given":true,"question":"The public name photos.example.com: Take it away?"},
      {"answer":"yes","given":true,"question":"Its monitor in Uptime Kuma: Delete it with its history?"}],
      "asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"icon":"tunnel","id":"tunnel",
      "note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"icon":"sign","id":"dns","note":"photos.example.com → none",
      "undo":"91c2","what":"DNS record"},{"icon":"bell","id":"kuma","note":"Photos monitor → paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"shown":"demo","state":"waits","until":1798108770,"who":"Claude, checks",
      "why":"it removes something","window":true}
      """#,
      "approval8": #"""
      {"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"failed":false,"icon":"tunnel",
      "id":"tunnel","made":true,"note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"failed":false,
      "icon":"sign","id":"dns","made":true,"note":"photos.example.com → none","undo":"91c2","what":"DNS record"},
      {"failed":true,"icon":"bell","id":"kuma","made":false,"note":"Photos monitor → paused","undo":"0b44",
      "what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone","id":"photos",
      "lasts":3600,"shown":"demo","state":"failed","until":1798108770,"who":"Claude, checks","why":"it removes something",
      "why_failed":"Uptime Kuma did not answer, so the last change was not made.","window":true}
      """#,
      "approval9": #"""
      {"asks":"Remove the name photos.example.com?","at":1798101600,"changes":[{"icon":"tunnel","id":"tunnel",
      "note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"icon":"sign","id":"dns","note":"photos.example.com → none",
      "undo":"91c2","what":"DNS record"},{"icon":"bell","id":"kuma","note":"Photos monitor → paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"shown":"demo","state":"expired","until":1798105200,"who":"Claude, checks",
      "why":"it removes something","window":true}
      """#,
      "approval10": #"""
      {"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"icon":"tunnel","id":"tunnel",
      "note":"photos → none","undo":"7f3a","what":"Tunnel rule"},{"icon":"sign","id":"dns","note":"photos.example.com → none",
      "undo":"91c2","what":"DNS record"},{"icon":"bell","id":"kuma","note":"Photos monitor → paused",
      "undo":"0b44","what":"Uptime Kuma"}],"command":"route remove photos","did":"photos.example.com is gone",
      "id":"photos","lasts":3600,"shown":"demo","state":"ended","until":1798108770,"who":"Claude, checks",
      "why":"it removes something","window":true}
      """#,
      "approval11": #"""
      {"asks":"Remove the name photos.example.com?","at":1798105170,"changes":[{"icon":"tunnel","id":"tunnel",
      "note":"photos → none","what":"Tunnel rule"},{"icon":"sign","id":"sign","note":"photos.example.com → none",
      "what":"DNS record"},{"icon":"bell","id":"bell","note":"Photos monitor → paused","what":"Uptime Kuma"},
      {"icon":"door","id":"door","note":"open → closed","what":"Port 2342"},{"icon":"safe","id":"safe",
      "note":"nightly → none","what":"Its backup"},{"icon":"plug","id":"plug","note":"running → stopped",
      "what":"Container"}],"command":"route remove photos","did":"photos.example.com is gone","id":"photos",
      "lasts":3600,"shown":"demo","state":"waits","until":1798108770,"who":"Claude, checks","why":"it removes something",
      "window":true}
      """#,
      "doing1": #"""
      ["mcp revoke:checks"]
      """#,
      "mcp2": #"""
      {"address":"https://moi.example.com/mcp","calls":[{"at":1798104360,"command":"monitors sync",
      "icon":"bell","id":"c0","inks":"e","note":"1 change","who":"Claude, laptop"},{"at":1798104120,
      "command":"route add photos","icon":"tag","id":"c1","inks":"a","note":"1 change","who":"Claude, laptop"},
      {"at":1798102500,"command":"status","icon":"loupe","id":"c2","inks":"h","note":"read","who":"ChatGPT, phone"},
      {"at":1798102320,"command":"route remove albums","icon":"tag","id":"c3","inks":"c","note":"you said yes",
      "who":"Claude, laptop"},{"at":1798101060,"command":"incus list","icon":"match","id":"c4","inks":"g",
      "note":"root","who":"Claude, checks"},{"at":1798101000,"command":"clean","icon":"computer",
      "id":"c5","inks":"d","note":"read","who":"Claude, checks"},{"at":1798099320,"command":"backup --dry-run",
      "icon":"safe","id":"c6","inks":"a","note":"read","who":"Claude, laptop"},{"at":1798099080,"command":"firewall status",
      "icon":"door","id":"c7","inks":"g","note":"read","who":"Claude, laptop"},{"at":1798098000,"command":"audit",
      "icon":"loupe","id":"c8","inks":"f","note":"read","who":"ChatGPT, phone"},{"at":1798097460,
      "command":"updates","icon":"box","id":"c9","inks":"c","note":"read","who":"Claude, laptop"}],
      "grants":[{"id":"laptop","level":"write","name":"Claude, laptop","until":1798630860},{"id":"checks",
      "level":"exec","name":"Claude, checks","until":1798285260},{"id":"phone","level":"read","name":"ChatGPT, phone",
      "until":1800531660}],"windows":[{"changes":5,"from":1798104660,"grant":"checks","kind":"root",
      "name":"Claude, checks","until":1798119060}]}
      """#,
      "mcp3": #"""
      {"address":"https://moi.example.com/mcp","calls":[{"at":1798104360,"command":"monitors sync",
      "icon":"bell","id":"c0","inks":"e","note":"1 change","who":"Claude, laptop"},{"at":1798104120,
      "command":"route add photos","icon":"tag","id":"c1","inks":"a","note":"1 change","who":"Claude, laptop"},
      {"at":1798102500,"command":"status","icon":"loupe","id":"c2","inks":"h","note":"read","who":"ChatGPT, phone"},
      {"at":1798102320,"command":"route remove albums","icon":"tag","id":"c3","inks":"c","note":"you said yes",
      "who":"Claude, laptop"},{"at":1798101060,"command":"incus list","icon":"match","id":"c4","inks":"g",
      "note":"root","who":"Claude, checks"},{"at":1798101000,"command":"clean","icon":"computer",
      "id":"c5","inks":"d","note":"read","who":"Claude, checks"},{"at":1798099320,"command":"backup --dry-run",
      "icon":"safe","id":"c6","inks":"a","note":"read","who":"Claude, laptop"},{"at":1798099080,"command":"firewall status",
      "icon":"door","id":"c7","inks":"g","note":"read","who":"Claude, laptop"},{"at":1798098000,"command":"audit",
      "icon":"loupe","id":"c8","inks":"f","note":"read","who":"ChatGPT, phone"},{"at":1798097460,
      "command":"updates","icon":"box","id":"c9","inks":"c","note":"read","who":"Claude, laptop"}],
      "grants":[{"id":"laptop","level":"write","name":"Claude, laptop","until":1798630860},{"id":"checks",
      "level":"exec","name":"Claude, checks","until":1798285260},{"id":"phone","level":"read","name":"ChatGPT, phone",
      "until":1800531660}],"windows":[{"changes":0,"from":1798105260,"grant":"checks","kind":"root",
      "name":"Claude, checks","until":1798119660}]}
      """#,
      "backups1": #"""
      {"away":true,"checks":[{"last":1798083000,"name":"Backup","next":1798169400,"says":"made every night",
      "seldom":true,"state":"up","up":1},{"last":1797744600,"name":"Restore test","next":1798349400,
      "says":"a part is brought back, every week","seldom":true,"state":"up","up":1}],"databases":4,
      "failed":{"done":2,"says":"Last night's copy stayed at home.","steps":[{"name":"Databases",
      "note":"4 dumped, 210 MB"},{"name":"Files","note":"212 files, 1.2 GB"},{"name":"To Cloudflare",
      "note":"no answer for 10 min, at 03:41"},{"name":"Check it","note":"not reached"}],"title":"Not off this server"},
      "kept":"7 days, 4 weeks, 12 months","last":1798083000,"next":1798169400,"running":null,"runs":[{"at":1798083000,
      "size":1200000000,"took":48},{"at":1797996600,"size":1200000000,"took":51},{"at":1797910200,
      "size":1100000000,"took":47}],"size":1200000000}
      """#,
      "secrets0": #"""
      {"list":[{"id":"github","name":"GitHub","never":false,"replace":{"label":"GitHub token","link":"https://github.com/settings/personal-access-tokens/new",
      "permissions":"Contents and pull requests, read and write","title":"A new GitHub token","why":"Used for devbox."},
      "since":1797846060,"state":"refused","used_by":"devbox"},{"id":"cloudflare","name":"Cloudflare",
      "never":false,"replace":{"label":"Cloudflare token","link":null,"permissions":"Zone read, DNS edit, Tunnel edit",
      "title":"A new Cloudflare token","why":"Used for names, tunnel, backups."},"since":null,"state":"works",
      "used_by":"names, tunnel, backups"},{"id":"adguard","name":"AdGuard","never":false,"replace":{"label":"AdGuard password",
      "link":null,"permissions":"","title":"A new AdGuard password","why":"Used for names at home."},
      "since":null,"state":"works","used_by":"names at home"},{"id":"kuma","name":"Uptime Kuma","never":true,
      "replace":{"label":"Uptime Kuma password","link":null,"permissions":"","title":"A new Uptime Kuma password",
      "why":"Used for monitors."},"since":null,"state":"refused","used_by":"monitors"},{"id":"beszel",
      "name":"Beszel","never":false,"replace":{"label":"Beszel password","link":null,"permissions":"",
      "title":"A new Beszel password","why":"Used for metrics."},"since":null,"state":"works","used_by":"metrics"},
      {"id":"email","name":"E-mail","never":false,"replace":{"label":"E-mail password","link":null,
      "permissions":"","title":"A new E-mail password","why":"Used for alerts."},"since":null,"state":"works",
      "used_by":"alerts"}]}
      """#,
      "metrics2": #"""
      {"by_cpu":[["Media",7],["Photos",3],["Code",2],["Notes",1]],"by_memory":[["Media",2.4],["Photos",
      1.6],["Notes",0.9],["Code",0.7],["Recipes",0.5],["Radio",0.2]],"checks":[{"name":"Resources",
      "says":"memory, processor, heat","state":"up","up":1},{"name":"Storage","says":"every disk, room and health",
      "state":"down","up":0.94,"why":"the media disk is 93 % full"},{"name":"Services","says":"34 of 34 run",
      "state":"up","up":1},{"name":"Tunnel","says":"names from outside","state":"up","up":1}],"disks":[{"name":"System",
      "size":480000000000,"used":118000000000},{"name":"Media","size":4000000000000,"used":3720000000000}],
      "source":"beszel","warm":75}
      """#,
      "numbers0": #"""
      {"cores":null,"cpu":null,"disk":17.935144294895437,"heat":null,"mem":8.165952605051011,"mem_max":null,
      "swap":0.4,"swap_max":4}
      """#,
      "backups2": #"""
      {"away":true,"checks":[{"last":1798083000,"name":"Backup","next":1798169400,"says":"made every night",
      "seldom":true,"state":"up","up":1},{"last":1797744600,"name":"Restore test","next":1798349400,
      "says":"a part is brought back, every week","seldom":true,"state":"up","up":1}],"databases":4,
      "failed":null,"kept":"7 days, 4 weeks, 12 months","last":1798083000,"next":1798169400,"running":{"bytes":[31000000,
      84000000],"done":2,"left":16,"share":0.62,"steps":[{"name":"Databases","note":"4 dumped, 210 MB"},
      {"name":"Files","note":"212 files, 1.2 GB, 8 changed"},{"name":"To Cloudflare","note":"84 MB"},
      {"name":"Check it","note":"a part read back"}]},"runs":[{"at":1798083000,"size":1200000000,
      "took":48},{"at":1797996600,"size":1200000000,"took":51},{"at":1797910200,"size":1100000000,
      "took":47}],"size":1200000000}
      """#,
      "backups3": #"""
      {"away":true,"checks":[{"last":1798083000,"name":"Backup","next":1798169400,"says":"made every night",
      "seldom":true,"state":"up","up":1},{"last":1797744600,"name":"Restore test","next":1798349400,
      "says":"a part is brought back, every week","seldom":true,"state":"up","up":1}],"databases":4,
      "failed":{"done":2,"says":"Last night's copy stayed at home.","steps":[{"name":"Databases",
      "note":"4 dumped, 210 MB"},{"name":"Files","note":"212 files, 1.2 GB"},{"name":"To Cloudflare",
      "note":"no answer for 10 min, at 03:41"},{"name":"Check it","note":"not reached"}],"title":"Not off this server"},
      "kept":"7 days, 4 weeks, 12 months","last":1798083000,"next":1798169400,"running":null,"runs":[{"at":1798083000,
      "ok":false,"size":1200000000,"took":48},{"at":1797996600,"size":1200000000,"took":51},{"at":1797910200,
      "size":1100000000,"took":47}],"size":1200000000}
      """#,
      "adguard1": #"""
      {"answers":12,"blocked":4197,"blocked_share":0.17562693643517235,"checks":[{"name":"AdGuard DNS",
      "says":"asked every minute","state":"up","up":1}],"devices":14,"most":[["d188b13e703dfc5932d61bf1c4e7a2.eu-1.service.devices.example.org",
      1210],["logs.eu-central-1.metrics.television.example.com",744],["app-measurement.example.net",
      391],["v10.events.data.example.co.uk",204],["ads.example.com",77]],"questions":23900,"state":"works"}
      """#,
      "adguard2": #"""
      {"answers":12,"blocked":4197,"blocked_share":0.17562693643517235,"checks":[{"name":"AdGuard DNS",
      "says":"asked every minute","state":"up","up":1}],"devices":14,"most":[["ads.example.com",812],
      ["track.example.net",640],["pixel.example.org",388],["stats.example.com",201]],"questions":23900,
      "state":"wrong","wrong":{"command":"moi init adguard","note":"This says where, step by step.",
      "says":"Your router still sends everyone to another DNS server, so nothing is blocked.","title":"One change in your router"}}
      """#,
      "secrets1": #"""
      {"list":[{"id":"github","name":"GitHub","never":false,"replace":{"label":"GitHub token","link":"https://github.com/settings/personal-access-tokens/new",
      "permissions":"Contents and pull requests, read and write","title":"A new GitHub token","why":"Used for devbox."},
      "since":1797846060,"state":"refused","used_by":"devbox"},{"id":"cloudflare","name":"Cloudflare",
      "never":false,"replace":{"label":"Cloudflare token","link":null,"permissions":"Zone read, DNS edit, Tunnel edit",
      "title":"A new Cloudflare token","why":"Used for names, tunnel, backups."},"since":null,"state":"works",
      "used_by":"names, tunnel, backups"},{"id":"adguard","name":"AdGuard","never":false,"replace":{"label":"AdGuard password",
      "link":null,"permissions":"","title":"A new AdGuard password","why":"Used for names at home."},
      "since":null,"state":"works","used_by":"names at home"},{"id":"kuma","name":"Uptime Kuma","never":false,
      "replace":{"label":"Uptime Kuma password","link":null,"permissions":"","title":"A new Uptime Kuma password",
      "why":"Used for monitors."},"since":null,"state":"works","used_by":"monitors"},{"id":"beszel",
      "name":"Beszel","never":false,"replace":{"label":"Beszel password","link":null,"permissions":"",
      "title":"A new Beszel password","why":"Used for metrics."},"since":null,"state":"works","used_by":"metrics"},
      {"id":"email","name":"E-mail","never":true,"replace":{"label":"E-mail password","link":null,
      "permissions":"","title":"A new E-mail password","why":"Used for alerts."},"since":null,"state":"refused",
      "used_by":"alerts"}]}
      """#,
      "secrets2": #"""
      {"list":[{"id":"github","name":"GitHub","never":false,"replace":{"label":"GitHub token","link":"https://github.com/settings/personal-access-tokens/new",
      "permissions":"Contents and pull requests, read and write","title":"A new GitHub token","why":"devbox uses it to open pull requests. The one you have was refused on Monday."},
      "since":1797846060,"state":"refused","used_by":"devbox"},{"id":"cloudflare","name":"Cloudflare",
      "never":false,"replace":{"label":"Cloudflare token","link":null,"permissions":"Zone read, DNS edit, Tunnel edit",
      "title":"A new Cloudflare token","why":"Used for names, tunnel, backups."},"since":null,"state":"works",
      "used_by":"names, tunnel, backups"},{"id":"adguard","name":"AdGuard","never":false,"replace":{"label":"AdGuard password",
      "link":null,"permissions":"","title":"A new AdGuard password","why":"Used for names at home."},
      "since":null,"state":"works","used_by":"names at home"},{"id":"kuma","name":"Uptime Kuma","never":false,
      "replace":{"label":"Uptime Kuma password","link":null,"permissions":"","title":"A new Uptime Kuma password",
      "why":"Used for monitors."},"since":null,"state":"works","used_by":"monitors"},{"id":"beszel",
      "name":"Beszel","never":false,"replace":{"label":"Beszel password","link":null,"permissions":"",
      "title":"A new Beszel password","why":"Used for metrics."},"since":null,"state":"works","used_by":"metrics"},
      {"id":"email","name":"E-mail","never":false,"replace":{"label":"E-mail password","link":null,
      "permissions":"","title":"A new E-mail password","why":"Used for alerts."},"since":null,"state":"works",
      "used_by":"alerts"}]}
      """#,
      "secrets3": #"""
      {"list":[{"id":"github","name":"GitHub","never":false,"replace":{"label":"GitHub token","link":"https://github.com/settings/personal-access-tokens/new",
      "permissions":"Contents and pull requests, read and write","title":"A new GitHub token","why":"Used for devbox."},
      "since":1797846060,"state":"refused","used_by":"devbox"},{"id":"cloudflare","name":"Cloudflare",
      "never":false,"replace":{"label":"Cloudflare token","link":null,"permissions":"Zone read, DNS edit, Tunnel edit",
      "title":"A new Cloudflare token","why":"Used for names, tunnel, backups."},"since":null,"state":"works",
      "used_by":"names, tunnel, backups"},{"id":"adguard","name":"AdGuard","never":false,"replace":{"label":"AdGuard password",
      "link":null,"permissions":"","title":"A new AdGuard password","why":"Used for names at home."},
      "since":null,"state":"works","used_by":"names at home"},{"id":"kuma","name":"Uptime Kuma","never":false,
      "replace":{"label":"Uptime Kuma password","link":null,"permissions":"","title":"A new Uptime Kuma password",
      "why":"Used for monitors."},"since":null,"state":"works","used_by":"monitors"},{"id":"beszel",
      "name":"Beszel","never":false,"replace":{"label":"Beszel password","link":null,"permissions":"",
      "title":"A new Beszel password","why":"Used for metrics."},"since":null,"state":"works","used_by":"metrics"},
      {"id":"email","name":"E-mail","never":false,"replace":{"label":"E-mail password","link":null,
      "permissions":"","title":"A new E-mail password","why":"Used for alerts."},"since":null,"state":"works",
      "used_by":"alerts"}]}
      """#,
      "logs1": #"""
      {"changes":[{"after":null,"at":1798104360,"before":"It was asked every minute","icon":"bell",
      "id":"c0","inks":"e","undo":"c2d0","undone":1798105230,"what":"The monitor of Albums removed",
      "who":"Claude, laptop","why":"Albums has no name any more."},{"after":"photos.example.com → the container photos, port 2342, behind a sign-in",
      "at":1798104120,"before":null,"icon":"sign","id":"c1","inks":"a","undo":"c41d","what":"photos.example.com added",
      "who":"Claude, laptop","why":"It may write without asking."},{"after":null,"at":1798102320,
      "before":"albums.example.com → the container albums","icon":"sign","id":"c2","inks":"c","undo":"d10e",
      "what":"albums.example.com removed","who":"Claude, laptop, you said yes","why":"You said yes to it."},
      {"after":"notes:latest, 1.9","at":1798081920,"before":"notes:latest, 1.8","icon":"ticket","id":"c3",
      "inks":"d","undo":"8e02","what":"Notes: 1.8 → 1.9","who":"moi, by itself","why":"A new version was there, and Notes updates by itself."},
      {"after":null,"at":1798081500,"before":"Three images of old versions","icon":"scissors","id":"c4",
      "inks":"c","undo":null,"what":"212 MB of old images removed","who":"moi, by itself","why":"Nothing uses them any more."},
      {"after":"Paused: the hub does not ask it","at":1798065660,"before":"Up: the hub asks it every minute",
      "icon":"computer","id":"c5","inks":"e","undo":null,"what":"Devbox in Beszel: paused","who":"moi, by itself",
      "why":"The devbox sleeps (since 22:40), and the hub would call it down while it does."},{"after":"Muted for 1 hour",
      "at":1798056840,"before":"It rings when it is down","icon":"bell","id":"c6","inks":"b","undo":null,
      "what":"Media: muted for 1 hour","who":"you, iPhone","why":"You asked for it in the app."},
      {"after":"Shown on this device","at":1798051200,"before":"Kept in moi's secrets","icon":"envelope",
      "id":"c7","inks":"h","undo":null,"what":"AdGuard's secret shown","who":"you, iPhone","why":"You asked for it in the app."}],
      "jobs":[{"at":1798083000,"name":"Backup","note":"48 s","ok":true},{"at":1798081920,"name":"Updates",
      "note":"1 taken, 2 wait for you","ok":true},{"at":1798081500,"name":"Cleanup","note":"212 MB",
      "ok":true},{"at":1798104600,"name":"Context","note":"nothing new","ok":true},{"at":1797825600,
      "name":"Certificate","note":"61 days left","ok":true},{"at":1797739800,"name":"Snapshot","note":"no answer, worked at the 2nd try",
      "ok":false}],"more":true,"today":5}
      """#,
      "devbox1": #"""
      {"checks":[{"name":"Devbox","says":"answers when it is asked","state":"up","up":1},{"name":"Devbox Updates",
      "says":"looked for every day","state":"up","up":1}],"disk":[65498251264,128849018880],"home":["dev.home"],
      "memory":[3328599654.4,8589934592],"names":["dev.example.com"],"next":"1.16.0","next_since":1798092000,
      "since":1798065600,"state":"waking","version":"1.15.0"}
      """#,
      "devbox2": #"""
      {"checks":[{"name":"Devbox","says":"answers when it is asked","state":"up","up":1},{"name":"Devbox Updates",
      "says":"looked for every day","state":"up","up":1}],"disk":[65498251264,128849018880],"home":["dev.home"],
      "memory":[3328599654.4,8589934592],"names":["dev.example.com"],"next":"1.16.0","next_since":1798092000,
      "since":1798104060,"state":"awake","version":"1.15.0"}
      """#,
      "devbox3": #"""
      {"checks":[{"name":"Devbox","says":"answers when it is asked","state":"up","up":1},{"name":"Devbox Updates",
      "says":"looked for every day","state":"up","up":1}],"disk":[65498251264,128849018880],"home":["dev.home"],
      "memory":[3328599654.4,8589934592],"names":["dev.example.com"],"next":"1.16.0","next_since":1798092000,
      "since":1798065600,"state":"awake","updating":true,"version":"1.15.0"}
      """#,
      "doing2": #"""
      ["devbox sleep"]
      """#,
      "devbox4": #"""
      {"checks":[{"name":"Devbox","says":"answers when it is asked","state":"up","up":1},{"name":"Devbox Updates",
      "says":"looked for every day","state":"up","up":1}],"disk":[65498251264,128849018880],"home":["dev.home"],
      "memory":[3328599654.4,8589934592],"names":["dev.example.com"],"next":"1.16.0","next_since":1798092000,
      "since":1798065600,"state":"down","version":"1.15.0","why":"Its machine runs, but nothing in it answers."}
      """#,
      "settings2": #"""
      {"demo":true,"devices":[{"here":true,"id":"d1","last":1798105260,"name":"Safari on iPhone"},
      {"id":"d2","last":1798105020,"name":"moi on iPhone"},{"id":"d3","last":1798048800,"name":"Chrome on Mac"}],
      "here_rings":true,"link":{"address":"https://server.example.com/context/q7Rk2vXw9TfLm4ZpB8sHcA?v=1798104000",
      "id":"l1","made":1798104000,"read":2,"until":1798107620},"none_rings":false,"passcode":null,
      "passkeys":[{"id":"k1","made":1796299200,"name":"iPhone","used":1798105200}],"ringing":[{"here":true,
      "id":"iphone","last":1798105080,"name":"iPhone","rings":true},{"id":"mac","last":1798060200,
      "name":"MacBook","rings":true}],"rings_down":true,"tokens":[{"id":"t1","last":1798092000,"name":"Morning script",
      "starts":"moi_x2Af"}],"version":"2"}
      """#,
      "settings3": #"""
      {"demo":true,"devices":[],"here_rings":true,"link":{"address":"https://server.example.com/context/q7Rk2vXw9TfLm4ZpB8sHcA?v=1798104000",
      "id":"l1","made":1798104000,"read":2,"until":1798107620},"none_rings":false,"passcode":{"digits":6,
      "mark":"demo"},"passkeys":[{"id":"k1","made":1796299200,"name":"iPhone","used":1798105200},
      {"id":"k2","made":1796299200,"name":"MacBook","used":1798048800}],"ringing":[{"here":true,"id":"iphone",
      "last":1798105080,"name":"iPhone","rings":true},{"id":"mac","last":1798060200,"name":"MacBook",
      "rings":true}],"rings_down":true,"tokens":[{"id":"t1","last":1798092000,"name":"Morning script",
      "starts":"moi_x2Af"}],"version":"2"}
      """#,
      "settings4": #"""
      {"demo":true,"devices":[{"here":true,"id":"d1","last":1798105260,"name":"Safari on iPhone"},
      {"id":"d2","last":1798105020,"name":"moi on iPhone"},{"id":"d3","last":1798048800,"name":"Chrome on Mac"}],
      "here_rings":true,"link":{"address":"https://server.example.com/context/q7Rk2vXw9TfLm4ZpB8sHcA?v=1798104000",
      "id":"l1","made":1798104000,"read":2,"until":1798107620},"none_rings":false,"passcode":{"digits":6,
      "mark":"demo"},"passkeys":[{"id":"k1","made":1796299200,"name":"iPhone","used":1798105200},
      {"id":"k2","made":1796299200,"name":"MacBook","used":1798048800}],"ringing":[{"here":true,"id":"iphone",
      "last":1798105080,"name":"iPhone","rings":true},{"id":"mac","last":1798060200,"name":"MacBook",
      "rings":true}],"rings_down":true,"tokens":[{"id":"t1","last":1798092000,"name":"Morning script",
      "starts":"moi_x2Af"},{"id":"n","last":null,"name":"iPad","starts":"moi_FAKE"}],"version":"2"}
      """#,
      "doing3": #"""
      ["apps start:radio"]
      """#,
      "doing4": #"""
      ["device out:d3"]
      """#,
      "doing5": #"""
      ["push down"]
      """#,
    ]
  }
#endif
