import Foundation
import Wire

// From the server's JSON to what the app shows. Nothing here fails: a field that is missing, is null or is another
// kind of thing than it should be is not known, and a row without what it is known by is left out.

extension JSON {
  func text(_ key: String) -> String? { self[key]?.text }
  func words(_ key: String) -> String? { text(key).flatMap { $0.isEmpty ? nil : $0 } }
  func number(_ key: String) -> Double? { self[key]?.number }
  func whole(_ key: String) -> Int? { self[key]?.whole }
  func flag(_ key: String) -> Bool { self[key]?.bool ?? false }
  func rows<Row>(_ key: String, _ make: (JSON) -> Row?) -> [Row] {
    (self[key]?.list ?? []).compactMap(make)
  }
  func strings(_ key: String) -> [String] { rows(key) { $0.text } }
  /// Nothing where it is missing or null.
  func part(_ key: String) -> JSON? { self[key].flatMap { $0.object == nil ? nil : $0 } }
  var whole: Int? { number.flatMap { Int(exactly: $0.rounded()) } }
}

extension Sign {
  init(_ it: JSON) { self.init(it.text("icon") ?? "", it.text("inks") ?? "") }
}

extension Everything {
  public init?(_ body: Data) {
    guard let it = JSON(parsing: body) else { return nil }
    self.init(it)
  }

  init?(_ it: JSON) {
    // an answer that is no state, whatever it is, never takes the place of one
    guard it.object != nil, it["pages"] != nil || it["apps"] != nil else { return nil }
    isForSessionsOnly = it.text("pages") == "mcp"
    host = it.text("host") ?? ""
    upSince = it.whole("up_since")
    looked = it.whole("looked")
    boot = it.part("boot").flatMap(Boot.init)
    terminalLock = it.whole("terminal_lock") ?? 900
    needs = it.rows("needs", Need.init)
    doing = Set(it.strings("doing"))
    numbers = Numbers(it["numbers"] ?? .null)
    // those that are down stand first
    let all = it.rows("apps", ServerApp.init)
    apps = all.filter { $0.state == .down } + all.filter { $0.state != .down }
    lately = it.rows("lately", Happened.init)
    sessions = Sessions(it["mcp"] ?? .null)
    metrics = it.part("metrics").map(Metrics.init)
    backups = it.part("backups").map(Backups.init)
    adguard = it.part("adguard").map(AdGuard.init)
    secrets = it.part("secrets").map { $0.rows("list", Secret.init) }
    logs = it.part("logs").map(Logs.init)
    devbox = it.part("devbox").map(Devbox.init)
    settings = ServerSettings(it["settings"] ?? .null)
    now = it.whole("now") ?? it["numbers"]?.whole("now")
  }
}

extension Boot {
  init?(_ it: JSON) {
    guard let at = it.whole("at") else { return nil }
    self.init(at: at, quietUntil: it.whole("quiet_until") ?? at, done: it.whole("done"))
  }
}

extension Need {
  init?(_ it: JSON) {
    guard let id = it.text("id") else { return nil }
    let note = it.text("note") ?? ""
    let kind: Kind
    switch it.text("kind") {
    case "approval": kind = .approval(who: it.text("who") ?? "", until: it.whole("until"))
    case "down":
      guard let app = it.text("app") else { return nil }
      kind = .down(app: app, since: it.whole("since"), why: it.words("why"))
    case "asks":
      kind = .asks(
        note: note, yes: it.words("yes") ?? "Remove it", no: it.words("no") ?? "Keep it")
    default: kind = .wrong(note: note, command: it.words("command"), page: it.words("go"))
    }
    self.init(
      id: id, title: it.text("title") ?? "", icon: it.words("icon"), question: it.words("asks"),
      kind: kind)
  }
}

extension ServerApp {
  init?(_ it: JSON) {
    guard let id = it.text("id") else { return nil }
    let who = it.text("who")
    self.init(
      id: id, name: it.words("name") ?? id, inks: it.text("inks") ?? "",
      address: it.text("address") ?? "", home: it.words("home"),
      who: who == "you" ? .you : who == "home" ? .home : .anyone,
      state: State(rawValue: it.text("state") ?? "") ?? .unwatched, since: it.whole("since"),
      why: it.words("why"), downNote: it.words("down_note"), busyWords: it.words("busy_words"),
      version: it.words("version"), next: it.words("next"), canUpdate: it.flag("updates"),
      by: it.words("by"), containers: it.whole("containers") ?? 0,
      day: it["day"]?.list?.map { $0.number.map { $0 > 0 } } ?? [], up24: it.number("up24"),
      up30: it.number("up30"), upSince: it.whole("up_since"), hasMonitor: it.flag("monitor"),
      mutedUntil: it.whole("muted_until"), memory: it.number("memory"), cpu: it.number("cpu"),
      backedUp: it.whole("backed_up"),
      without: Set(it.strings("no").compactMap(Metric.init(rawValue:))),
      work: it.part("work").map {
        Work(step: $0.text("step") ?? "", done: min(max($0.number("done") ?? 0, 0), 1))
      })
  }
}

extension Happened {
  init?(_ it: JSON) {
    guard let what = it.text("what"), let at = it.whole("at") else { return nil }
    self.init(sign: Sign(it), what: what, at: at, note: it.words("note"))
  }
}

extension Numbers {
  init(_ it: JSON) {
    self.init(
      memory: it.number("mem"), memoryMax: it.number("mem_max"), cpu: it.number("cpu"),
      cores: it.whole("cores"), heat: it.number("heat"), disk: it.number("disk"),
      swap: it.number("swap"), swapMax: it.number("swap_max"))
  }
}

extension Sessions {
  init(_ it: JSON) {
    self.init(
      address: it.words("address"),
      grants: it.rows("grants") {
        guard let id = $0.text("id") else { return nil }
        // one that may more than this app knows is not said to be harmless
        return Grant(
          id: id, name: $0.text("name") ?? "",
          level: Level(rawValue: $0.text("level") ?? "") ?? .exec,
          until: $0.whole("until") ?? 0)
      },
      windows: it.rows("windows") {
        guard let grant = $0.text("grant"), let until = $0.whole("until") else { return nil }
        let kind: SessionWindow.Kind = $0.text("kind") == "root" ? .root : .write
        return SessionWindow(
          id: $0.words("id") ?? "\(grant) \(kind.rawValue)", grant: grant, kind: kind,
          name: $0.text("name") ?? "", from: $0.whole("from"), until: until,
          changes: $0.whole("changes") ?? 0, why: $0.words("why"))
      },
      calls: it.rows("calls") {
        guard let id = $0.text("id"), let at = $0.whole("at") else { return nil }
        return Call(
          id: id, sign: Sign($0), command: $0.text("command") ?? "", at: at,
          who: $0.text("who") ?? "", note: $0.words("note"))
      },
      adding: it.part("adding").flatMap {
        guard let app = $0.words("app") else { return nil }
        return Adding(app: app, name: $0.words("name") ?? app, device: $0.words("device"))
      })
  }
}

extension Ran {
  init?(_ it: JSON) {
    guard let id = it.text("id"), let at = it.whole("at") else { return nil }
    self.init(
      id: id, sign: Sign(it), command: it.text("command") ?? "", at: at,
      exit: it.whole("exit") ?? 0,
      isRunning: it.flag("running"), note: it.words("note"), undo: it.words("undo"))
  }
  static func all(_ body: Data) -> [Ran]? { JSON(parsing: body)?.list?.compactMap(Ran.init) }
}

extension Check {
  init?(_ it: JSON) {
    guard let name = it.text("name") else { return nil }
    self.init(
      name: name, says: it.text("says") ?? "",
      state: State(rawValue: it.text("state") ?? "") ?? .off,
      up: it.number("up"), why: it.words("why"), isSeldom: it.flag("seldom"),
      last: it.whole("last"),
      next: it.whole("next"))
  }
}

extension Metrics {
  init(_ it: JSON) {
    let use = { (key: String) in
      it.rows(key) { row -> Use? in
        guard let pair = row.list, pair.count == 2, let name = pair[0].text,
          let value = pair[1].number
        else { return nil }
        return Use(name: name, value: value)
      }
    }
    self.init(
      hasBeszel: it.text("source") == "beszel", warm: it.number("warm") ?? 75,
      disks: it.rows("disks") {
        guard let name = $0.text("name"), let used = $0.number("used"), let size = $0.number("size")
        else { return nil }
        return Disk(name: name, used: used, size: size)
      }, byMemory: use("by_memory"), byCPU: use("by_cpu"), checks: it.rows("checks", Check.init))
  }
}

extension Backups {
  init(_ it: JSON) {
    let steps = { (of: JSON) in
      of.rows("steps") { Step(name: $0.text("name") ?? "", note: $0.text("note") ?? "") }
    }
    self.init(
      last: it.whole("last"), size: it.number("size"), databases: it.whole("databases"),
      isAway: it.flag("away"), kept: it.words("kept"), next: it.whole("next"),
      running: it.part("running").map {
        let bytes = $0["bytes"]?.list ?? []
        return Running(
          steps: steps($0), done: $0.whole("done") ?? 0, share: $0.number("share"),
          left: $0.whole("left"), bytes: bytes.first?.number,
          bytesAll: bytes.count > 1 ? bytes[1].number : nil)
      },
      failed: it.part("failed").map {
        Failed(
          title: $0.words("title") ?? "The last backup failed", says: $0.text("says") ?? "",
          steps: steps($0), done: $0.whole("done") ?? 0)
      },
      runs: it.rows("runs") {
        guard let at = $0.whole("at") else { return nil }
        return Run(
          at: at, size: $0.number("size"), took: $0.whole("took"), isGood: $0["ok"] != .bool(false))
      }, checks: it.rows("checks", Check.init))
  }
}

extension AdGuard {
  init(_ it: JSON) {
    self.init(
      wrong: it.text("state") == "works"
        ? nil
        : Wrong(
          title: it["wrong"]?.words("title") ?? "AdGuard is set up wrong",
          says: it["wrong"]?.text("says") ?? "", note: it["wrong"]?.text("note") ?? "",
          command: it["wrong"]?.words("command") ?? "moi init adguard"),
      blockedShare: it.number("blocked_share"), blocked: it.whole("blocked"),
      questions: it.whole("questions"), answers: it.number("answers"), devices: it.whole("devices"),
      most: it.rows("most") {
        guard let pair = $0.list, pair.count == 2, let name = pair[0].text, let n = pair[1].whole
        else { return nil }
        return Most(name: name, count: n)
      }, checks: it.rows("checks", Check.init))
  }
}

extension Secret {
  init?(_ it: JSON) {
    guard let id = it.text("id") else { return nil }
    self.init(
      id: id, name: it.words("name") ?? id, usedBy: it.text("used_by") ?? "",
      isRefused: it.text("state") == "refused", since: it.whole("since"),
      isMissing: it.flag("never"),
      replace: it.part("replace").map {
        Replace(
          title: $0.text("title") ?? "", why: $0.text("why") ?? "", label: $0.text("label") ?? "",
          permissions: $0.text("permissions") ?? "", link: $0.words("link"))
      })
  }
}

extension Logs {
  init(_ it: JSON) {
    self.init(
      today: it.whole("today") ?? 0, hasMore: it.flag("more"),
      changes: it.rows("changes") {
        guard let id = $0.text("id"), let at = $0.whole("at") else { return nil }
        return Change(
          id: id, sign: Sign($0), what: $0.text("what") ?? "", why: $0.words("why"),
          before: $0.words("before"), after: $0.words("after"), at: at, who: $0.text("who") ?? "",
          undo: $0.words("undo"), isUndoing: $0.flag("undoing"), undone: $0.whole("undone"))
      },
      jobs: it.rows("jobs") {
        guard let name = $0.text("name"), let at = $0.whole("at") else { return nil }
        return Job(
          name: name, at: at, note: $0.text("note") ?? "", isGood: $0["ok"] != .bool(false))
      })
  }
}

extension Devbox {
  init(_ it: JSON) {
    let amount = { (key: String) -> Amount? in
      guard let pair = it[key]?.list, pair.count == 2, let used = pair[0].number,
        let all = pair[1].number
      else { return nil }
      return Amount(used: used, all: all)
    }
    self.init(
      state: State(rawValue: it.text("state") ?? "") ?? .down, since: it.whole("since"),
      isUpdating: it.flag("updating"), wasUpdated: it.flag("updated"), version: it.words("version"),
      next: it.words("next"), nextSince: it.whole("next_since"), memory: amount("memory"),
      disk: amount("disk"), names: it.strings("names"), home: it.strings("home"),
      checks: it.rows("checks", Check.init))
  }
}

extension ServerSettings {
  init(_ it: JSON) {
    self.init(
      version: it.text("version") ?? "", digits: it["passcode"]?.whole("digits"),
      noneRings: it.flag("none_rings"),
      ringing: it.rows("ringing") {
        guard let id = $0.text("id") else { return nil }
        return Ringing(
          id: id, name: $0.text("name") ?? "", last: $0.whole("last"), rings: $0.flag("rings"))
      },
      devices: it.rows("devices") {
        guard let id = $0.text("id") else { return nil }
        return Device(id: id, name: $0.text("name") ?? "", last: $0.whole("last"))
      },
      tokens: it.rows("tokens") {
        guard let id = $0.text("id") else { return nil }
        return Token(
          id: id, name: $0.text("name") ?? "", starts: $0.text("starts") ?? "",
          last: $0.whole("last"), isThis: $0.flag("this"))
      },
      passkeys: it.rows("passkeys") {
        guard let id = $0.text("id") else { return nil }
        return Passkey(
          id: id, name: $0.text("name") ?? "", made: $0.whole("made"), used: $0.whole("used"))
      },
      link: it.part("link").flatMap {
        guard let id = $0.text("id"), let address = $0.text("address") else { return nil }
        return ContextLink(
          id: id, address: address, made: $0.whole("made"), until: $0.whole("until"),
          read: $0.whole("read") ?? 0)
      })
  }
}

extension Approval {
  init?(_ body: Data) {
    guard let it = JSON(parsing: body), let id = it.text("id") else { return nil }
    self.init(id: id, state: State(rawValue: it.text("state") ?? "") ?? .missing)
    asks = it.text("asks") ?? ""
    who = it.text("who") ?? ""
    at = it.whole("at")
    until = it.whole("until")
    lasts = it.whole("lasts")
    shown = it.text("shown") ?? ""
    command = it.text("command") ?? ""
    isRoot = it.flag("root")
    limit = it.words("limit")
    place = it.words("where")
    canWrite = it.flag("window")
    why = it.words("why")
    // (the invented server says nothing of it where it can)
    canUndo = it["undoable"]?.bool ?? !isRoot
    did = it.words("did")
    changes = it.rows("changes") {
      guard let id = $0.text("id") else { return nil }
      return Change(
        id: id, icon: $0.text("icon") ?? "", what: $0.text("what") ?? "",
        note: $0.text("note") ?? "",
        undo: $0.words("undo"), isMade: $0.flag("made"), hasFailed: $0.flag("failed"),
        isDropped: $0.flag("dropped"))
    }
    secrets = it.rows("secrets") {
      guard let name = $0.text("name") else { return nil }
      return Wanted(
        name: name, title: $0.text("title") ?? "", label: $0.text("label") ?? "",
        permissions: $0.text("permissions") ?? "", link: $0.words("link"))
    }
    answers = it.rows("answers") {
      guard let question = $0.text("question") else { return nil }
      return Answered(
        question: question, answer: $0.text("answer") ?? "", wasGiven: $0.flag("given"))
    }
    underneath = it.strings("underneath")
    reason = it.words("reason")
    answeredAt = it.whole("answered")
    took = it.whole("took")
    whyFailed = it.words("why_failed")
    moved = it.words("moved")
  }
}

extension Graph {
  init?(_ body: Data, at: Int) {
    guard let it = JSON(parsing: body), let values = it["values"]?.list, !values.isEmpty else {
      return nil
    }
    let top = it.number("max") ?? 0
    self.init(values: values.map(\.number), max: top > 0 ? top : 1, at: at)
  }
}

extension About {
  init?(_ it: JSON) {
    guard it.text("name") == "moi" else { return nil }
    self.init(
      version: it.text("version") ?? "", isConfigured: it["configured"] != .bool(false),
      isForSessionsOnly: it.text("pages") == "mcp", digits: it["passcode"]?.whole("digits"),
      takesPasscode: it.strings("proof").contains("passcode"), pushKey: it.words("push_key"))
  }
}

extension Answer {
  init(_ it: JSON) {
    self.init()
    value = it.text("value")
    link = it.text("link")
    id = it.text("id")
    token = it.text("token")
    address = it.text("address")
    pass = it.text("pass")
  }
}
