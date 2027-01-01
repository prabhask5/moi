#if STEPS
  import Core
  import Standards
  import SwiftUI
  import Wire

  /// Every screen and state on an invented server. Demo/steps.json is the list: the tests, the pictures and the previews
  /// go through it, so a new screen or state gets a line there and a case here.
  struct Demo: View {
    let step: String
    let show: (String?) -> Void

    var body: some View {
      Scene2(step: step)
        .id(step)
        .overlay(alignment: .topTrailing) {
          if !Standards.still { menu }
        }
        .transaction { if Standards.still { $0.animation = nil } }
    }

    /// Those of the list that lead nowhere.
    static func missing(_ ids: [String]) -> [String] { ids.filter { Steps.all[$0] == nil } }

    private var menu: some View {
      Menu {
        ForEach(Standards.steps) { one in Button(one.name) { show(one.id) } }
        Divider()
        Button("Leave the demo") {
          Standards.leaveDemo()
          show(nil)
        }
      } label: {
        Color.clear.frame(width: 34, height: 44).contentShape(.rect)
      }
      .accessibilityLabel("Show…")
      .ignoresSafeArea()
    }
  }

  /// What is kept of a step: nothing, once it is left.
  nonisolated private final class Pocket: Vault, @unchecked Sendable {
    private let lock = NSLock()
    private var all: [String: Data] = [:]
    func data(for key: String) -> Data? { lock.withLock { all[key] } }
    func set(_ data: Data?, for key: String) -> Bool {
      lock.withLock { all[key] = data }
      return true
    }
  }

  private struct Scene2: View {
    let step: String
    @State private var desk: Desk?
    @State private var opens = false

    var body: some View {
      ZStack {
        Paper()
        if let desk { Root(desk: desk, opens: step == "opening") }
      }
      .task { await begins() }
    }

    private func begins() async {
      let how = Steps.all[step] ?? Steps.Step()
      let world = World(how.scene, still: Standards.still)
      let pocket = Pocket()
      let folder = URL.temporaryDirectory.appending(path: "step-\(UUID().uuidString)")
      let moi = Moi(
        transport: world, sockets: world, vault: pocket, folder: folder, pace: how.pace)
      let choices = Choices(in: nil)
      let ringer = Ringer(choices)
      let lock = Lock(in: pocket, rounds: 1000, biometry: Faces(knows: how.face))
      let desk = Desk(moi, lock: lock, choices: choices, ringer: ringer)
      ringer.begins(with: moi)
      if let locks = how.lock {
        _ = await lock.choose("123456")
        if locks { _ = await lock.useFace(true, why: "") }
      }
      if how.connected, let address = try? Address(typed: World.address) {
        Account(address: address, token: World.token).keep(in: pocket)
        if how.manner != .well { await world.behave(how.manner) }
        await moi.start()
        for _ in 0..<200 where moi.stage != .open && how.waits {
          try? await Task.sleep(for: .milliseconds(10))
        }
      }
      if how.lock != nil { lock.close() }
      if let path = how.path { desk.replaces(Place(path: path)) }
      if how.news { moi.onNews = { [weak desk] in desk?.tells($0) } }
      moi.onForget = { [weak desk] in desk?.forgets() }
      self.desk = desk
      if let then = how.then {
        try? await Task.sleep(for: .milliseconds(60))
        await then(desk, world)
      }
    }
  }

  private struct Faces: Biometry {
    let knows: Bool?
    var isThere: Bool { knows != nil }
    func knows(_ why: String) async -> Bool {
      if why.isEmpty { return true }
      // (still: it looks for as long as the picture takes)
      try? await Task.sleep(
        for: Standards.still && knows == true ? .seconds(60) : .milliseconds(1100))
      return knows ?? false
    }
  }

  @MainActor private enum Steps {
    struct Step {
      var scene: String?
      var path: String?
      var connected = true
      var waits = true
      /// How the server behaves from the start.
      var manner = World.Manner.well
      var news = false
      /// How soon it says that nothing answers.
      var pace = Moi.Pace()
      /// Locked: with Face ID, or without.
      var lock: Bool?
      var face: Bool?
      var then: (@MainActor (Desk, World) async -> Void)?
    }

    private static func at(
      _ scene: String?, _ path: String, then: (@MainActor (Desk, World) async -> Void)? = nil
    ) -> Step { Step(scene: scene, path: path, then: then) }

    static let all = made()
    private static var quick: Moi.Pace {
      var it = Moi.Pace()
      (it.old, it.nothing) = (.milliseconds(100), .milliseconds(200))
      return it
    }
    private static func made() -> [String: Step] {
      var all: [String: Step] = [
        "home": at(nil, "/"),
        "opening": at(nil, "/"),
        "connect": Step(connected: false),
        "ring": at(nil, "/ring"),
        "offer": Step(path: "/offer", face: true),
        "lock-face": Step(path: "/", lock: true, face: true),
        "lock-not-recognised": Step(path: "/", lock: true, face: false),
        "lock-keys": Step(path: "/", lock: false),
        "choose-passcode": at(nil, "/settings/lock") { desk, _ in desk.choosing = .lock },
        "slow": Step(waits: false, manner: .silent),
        "nothing-answers": Step(waits: false, manner: .gone, pace: quick),
        "no-signal": Step(path: "/") { desk, _ in desk.moi.signal(false) },
        "stopped": Step(waits: false, manner: .stopped),
        "mute": at(nil, "/apps") { desk, _ in
          if let app = desk.moi.apps.first { desk.mute(app) }
        },
        "restart": at(nil, "/apps") { desk, _ in
          if let app = desk.moi.apps.first { desk.restart(app) }
        },
        "passcode-sheet": at(nil, "/terminal-asked") { desk, _ in
          desk.replaces(.home)
          desk.terminal()
        },
        "stamp": at("questions/the-question", "/approve/photos") { desk, _ in
          desk.stamp.hangs()
          desk.prove(
            "Approve it?", "Claude, checks asked: 3 changes.", stay: "Not yet",
            digits: { desk.stamp.digits = $0 }, off: { desk.stamp.goes() }
          ) { _, _ in .wrongPasscode }
        },
        "terminal": at(nil, "/") { desk, _ in
          if await desk.shell.open(passcode: World.passcode).isDone { desk.replaces(.terminal) }
        },
        "week": at(nil, "/server/metrics") { desk, _ in desk.opened = .mem },
        "island-asks": Step(scene: "home/nothing-needs-you", path: "/apps") { desk, _ in
          desk.isle.say(
            Isle.News(
              key: "need photos", mark: .print(Print(.phone, .b)), title: "Claude, checks asks",
              words: "Remove photos.example.com", button: "See", asks: true
            ) {})
        },
        "let-in": at(nil, "/let-in") { _, world in
          await world.change {
            $0.edit("mcp") {
              $0[set: "adding"] = ["app": "Claude", "name": "Claude", "device": "On a tablet"]
            }
          }
        },
        "done": at(nil, "/apps") { desk, _ in
          desk.undo("Radio is off.") {}
        },
        "not-done": at(nil, "/apps") { desk, _ in
          desk.refused("The server could not reach the registry.") {}
        },
      ]
      for (scene, path) in scenes {
        all[scene.replacing("/", with: "-")] = at(scene, path)
      }
      return all
    }

    /// The board's scenes, and the page each of them is.
    private static let scenes: [(String, String)] = [
      ("home/nothing-needs-you", "/"), ("home/something-is-wrong", "/"), ("home/much-at-once", "/"),
      ("home/the-server-is-starting", "/"), ("home/everything-is-up", "/"),
      ("home/one-did-not-come-back", "/"), ("home/no-phone-can-ring", "/"),
      ("apps/all-are-up", "/apps"), ("apps/at-work", "/apps"),
      ("apps/stopped-not-watched", "/apps"),
      ("apps/muted", "/apps"), ("apps/in-devbox", "/apps"), ("apps/one-app-only", "/apps"),
      ("apps/twenty-apps", "/apps"), ("apps/no-app-has-a-name", "/apps"),
      ("apps/an-app", "/apps/notes"), ("apps/a-new-version", "/apps/photos"),
      ("apps/being-updated", "/apps/photos"), ("apps/stopped", "/apps/radio"),
      ("apps/very-long-names", "/apps"), ("apps/no-such-app", "/apps/none"),
      ("questions/the-question", "/approve/photos"), ("questions/applying", "/approve/photos"),
      ("questions/done", "/approve/photos"), ("questions/denied", "/approve/photos"),
      ("questions/as-root", "/approve/photos"), ("questions/it-needs-a-secret", "/approve/photos"),
      ("questions/the-server-moved-on", "/approve/photos"),
      ("questions/what-it-answered-for-you", "/approve/photos"),
      ("questions/it-stopped-half-way", "/approve/photos"),
      ("questions/it-ran-out", "/approve/photos"),
      ("questions/the-session-has-ended", "/approve/photos"),
      ("questions/more-than-four-changes", "/approve/photos"),
      ("questions/no-such-question", "/approve/none"), ("mcp/one-is-being-ended", "/mcp-sessions"),
      ("mcp/nobody-can-use-moi", "/mcp-sessions"), ("mcp/it-has-root", "/mcp-sessions/checks/root"),
      ("mcp/nothing-in-it-yet", "/mcp-sessions/checks/root"),
      ("mcp/this-window-has-ended", "/mcp-sessions/none/writes"), ("server/server", "/server"),
      ("server/several-things-are-wrong", "/server"), ("server/it-has-less", "/server"),
      ("server/metrics", "/server/metrics"), ("server/a-check-fails", "/server/metrics"),
      ("server/without-beszel", "/server/metrics"), ("server/what-cant-be-read", "/server/metrics"),
      ("server/backed-up", "/server/backups"), ("server/backing-up", "/server/backups"),
      ("server/not-off-this-server", "/server/backups"),
      ("server/no-backup-yet", "/server/backups"),
      ("server/adguard", "/server/adguard"), ("server/adguard-long-addresses", "/server/adguard"),
      ("server/set-up-wrong", "/server/adguard"), ("server/secrets", "/server/secrets"),
      ("server/two-are-not-right", "/server/secrets"),
      ("server/a-new-one", "/server/secrets/github"),
      ("server/no-such-secret", "/server/secrets/none"),
      ("server/logs", "/server/logs"), ("server/nothing-yet", "/server/logs"),
      ("server/devbox-is-asleep", "/server/devbox"), ("server/waking-up", "/server/devbox"),
      ("server/awake", "/server/devbox"), ("server/being-updated", "/server/devbox"),
      ("server/it-doesnt-answer", "/server/devbox"), ("settings/settings", "/settings"),
      ("settings/connection", "/settings/connection"), ("settings/lock-off", "/settings/lock"),
      ("settings/passcode", "/settings/passcode"),
      ("settings/passcode-none-yet", "/settings/passcode"),
      ("settings/devices", "/settings/devices"),
      ("settings/only-this-one", "/settings/devices"), ("settings/api-tokens", "/settings/tokens"),
      ("settings/notifications", "/settings/notifications"),
      ("settings/context-link-open", "/settings/links"),
      ("settings/context-link-closed", "/settings/links"), ("settings/about", "/settings/about"),
      ("says/no-such-page", "/none"), ("mcp/what-they-did", "/mcp-sessions"),
      ("mcp/no-call-yet", "/mcp-sessions"), ("server/jobs", "/server/logs"),
      ("server/a-change-opened-one-undone", "/server/logs"),
      ("server/shown-for-half-a-minute", "/server/secrets"),
      ("questions/say-why-if-you-like", "/approve/photos"),
    ]
  }
#endif
