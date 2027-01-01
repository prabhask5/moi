import Foundation
import Testing
import Wire

@testable import Core

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// Answers everything the same way.
private struct Always: Transport {
  let reply: Reply
  func answer(_ request: URLRequest) async throws -> Reply { reply }
  func pour(_ request: URLRequest) async throws -> Pouring { throw URLError(.badServerResponse) }
}

@Suite struct WayInTests {
  private func limits() -> Connection.Limits {
    var it = Connection.Limits()
    it.read = .milliseconds(200)
    return it
  }
  private func words(_ transport: any Transport, _ typed: String = World.address) async -> String? {
    do throws(Door.No) {
      _ = try await Door(transport: transport, limits: limits()).look(at: typed)
      return nil
    } catch { return error.words }
  }
  private func says(_ status: Int, _ body: String, _ type: String = "application/json") -> Always {
    Always(reply: Reply(status: status, headers: ["Content-Type": type], body: Data(body.utf8)))
  }

  @Test func aMoiIsFoundHoweverItsAddressIsTyped() async throws {
    let world = World(still: true)
    for typed in [
      "moi.example.com", " https://moi.example.com/settings ", "HTTPS://Moi.Example.com",
    ] {
      let found = try await Door(transport: world).look(at: typed)
      #expect(found.address.name == "moi.example.com")
      #expect(found.about.digits == 6)
    }
  }

  @Test func whatIsWrongWithAnAddressIsSaid() async {
    let world = World(still: true)
    #expect(await words(world, "") == "That is no address.")
    #expect(await words(world, "moi") == "That is no address.")
    #expect(await words(world, "https://alex@moi.example.com") == "That is no address.")
    #expect(await words(world, "http://moi.example.com") == "It has to begin with https.")
    #expect(await world.asked.isEmpty)
    await world.behave(.gone)
    #expect(await words(world) == "Nothing answers there.")
    await world.behave(.silent)
    #expect(await words(world) == "Nothing answers there.")
    await world.behave(.noSignal)
    #expect(await words(world) == "No signal.")
    await world.behave(.gate)
    let gate = "Something in front of moi answers instead. Leave /api open there."
    #expect(await words(world) == gate)
    #expect(await words(says(200, "<html>", "text/html")) == gate)
    #expect(await words(says(403, "no", "text/plain")) == gate)
    #expect(await words(says(404, "<html>", "text/html")) == "There is no moi at this address.")
    #expect(await words(says(502, "", "text/html")) == "Nothing answers there.")
    #expect(await words(says(200, "{\"name\":\"Feed\"}")) == "There is no moi at this address.")
    #expect(
      await words(says(200, "{\"name\":\"moi\",\"configured\":false}"))
        == "This moi has no passcode yet. Run moi init app on the server.")
    #expect(await words(says(200, "{\"name\":\"moi\",\"api_version\":2}")) == Say.doesNotFit)
  }

  @Test func theTokenIsLookedAtAsItIsTyped() {
    for fine in ["", "m", "moi", "moi_", "moi_abc", " moi_abc\n", "Bearer moi_abc"] {
      #expect(Door.wrong(token: fine) == nil, "\(fine)")
    }
    for not in ["stl_4Yh2", "moi-abc", "moi_a b", "x"] {
      #expect(Door.wrong(token: not) == "A token of moi's begins with moi_.", "\(not)")
    }
  }

  @Test func aTokenThatIsNotKnownIsSaidUnderItsField() async throws {
    let world = World(still: true)
    let door = Door(transport: world, limits: limits())
    let found = try await door.look(at: World.address)
    #expect(try await door.ask(found, token: World.token).token == World.token)
    await #expect(throws: Door.No(words: "moi doesn't know this token.", isToken: true)) {
      try await door.ask(found, token: "moi_other")
    }
    await world.behave(.gone)
    await #expect(throws: Door.No(words: "Nothing answers there.")) {
      try await door.ask(found, token: World.token)
    }
  }
}

@MainActor @Suite struct ShellTests {
  /// A terminal that keeps what was printed.
  @MainActor final class Screen {
    var text = ""
    var times = 0
    var ended = 0
    func shows(_ line: Line) {
      line.prints = { [weak self] bytes, anew in
        if anew { self?.text = "" }
        self?.text += String(decoding: bytes, as: UTF8.self)
        self?.times += 1
      }
      line.ended = { [weak self] in self?.ended += 1 }
      line.resize(Line.Size(columns: 80, rows: 24))
    }
  }

  private func opened() async throws -> (Hand, Screen, Line) {
    let it = try await Hand.connected()
    #expect(await it.moi.shell.open(passcode: World.passcode).isDone)
    let (screen, line) = (Screen(), try #require(it.moi.shell.line))
    screen.shows(line)
    #expect(await eventually { line.state == .open })
    return (it, screen, line)
  }

  @Test func itAsksForThePasscodeAndThenForNoneWhileItIsGood() async throws {
    let it = try await Hand.connected()
    #expect(it.moi.shell.needsPasscode)
    #expect(await it.moi.shell.open() == .needsPasscode)
    #expect(await it.moi.shell.open(passcode: "000000") == .wrongPasscode)
    #expect(it.moi.shell.line == nil)
    try await Task.sleep(for: .milliseconds(20))
    #expect(await it.moi.shell.open(passcode: World.passcode).isDone)
    it.moi.shell.leave()
    #expect(!it.moi.shell.needsPasscode)
    #expect(await it.moi.shell.open().isDone)
    #expect(await it.count("POST act terminal") == 2)
  }

  @Test func afterItsTimeItAsksAgain() async throws {
    let (it, _, _) = try await opened()
    it.moi.shell.leave()
    await it.world.change { $0[set: "terminal_lock"] = 0 }
    #expect(await eventually { it.moi.shell.needsPasscode })
  }

  @Test func whatIsTypedGoesOutInItsOrder() async throws {
    let (_, screen, line) = try await opened()
    let typed = (0..<200).map { String($0 % 10) }.joined()
    for letter in typed { #expect(line.type(Data(String(letter).utf8))) }
    #expect(await eventually { screen.text.hasSuffix(typed) })
  }

  @Test func exitEndsItAndAnotherOpens() async throws {
    let (_, screen, line) = try await opened()
    line.type(Data("exit\r".utf8))
    #expect(await eventually { screen.ended == 1 })
    #expect(screen.text.contains("logout"))
    line.another()
    #expect(await eventually { screen.text.hasSuffix(":~$ ") })
  }

  @Test func aCommandStandsThereAndIsNotSent() async throws {
    let it = try await Hand.connected()
    it.moi.shell.command = "moi init\nadguard\r"
    #expect(await it.moi.shell.open(passcode: World.passcode).isDone)
    let screen = Screen()
    screen.shows(try #require(it.moi.shell.line))
    #expect(await eventually { screen.text.hasSuffix(":~$ moi init adguard") })
    it.moi.shell.command = " --yes"
    #expect(await eventually { screen.text.hasSuffix("adguard --yes") })
  }

  @Test func theLineComesBackAndIsDrawnAnew() async throws {
    let (it, screen, line) = try await opened()
    line.type(Data("ls\r".utf8))
    #expect(await eventually { screen.text.contains("notes.txt") })
    await it.world.behave(.gone)
    line.type(Data("x".utf8))
    #expect(await eventually { line.state == .lost })
    #expect(!line.type(Data("rm -rf .\r".utf8)))  // and is not typed later
    try await Task.sleep(for: .milliseconds(100))
    await it.world.behave(.well)
    #expect(await eventually { line.state == .open })
    #expect(!screen.text.contains("notes.txt") && !screen.text.contains("rm"))
  }

  @Test func aPassThatIsOverAsksAgain() async throws {
    let (it, _, line) = try await opened()
    await it.world.forgetPasses()
    line.again()
    #expect(await eventually { line.state == .locked })
    #expect(it.moi.shell.needsPasscode)
    #expect(await it.moi.shell.open(passcode: World.passcode).isDone)
    #expect(it.moi.shell.line !== line)
    #expect(!it.moi.shell.needsPasscode)
  }

  @Test func aPhoneThatWasAwayConnectsAnew() async throws {
    let (_, screen, line) = try await opened()
    line.type(Data("ls\r".utf8))
    #expect(await eventually { screen.text.contains("notes.txt") })
    line.seen(false)
    line.seen(true)
    try await Task.sleep(for: .milliseconds(50))
    #expect(screen.text.contains("notes.txt"))
    line.seen(false)
    try await Task.sleep(for: .milliseconds(80))
    line.seen(true)
    #expect(await eventually { !screen.text.contains("notes.txt") })
  }

  @Test func withTheServerThePassGoes() async throws {
    let (it, _, line) = try await opened()
    it.moi.forget()
    #expect(line.state == .closed)
    #expect(it.moi.shell.needsPasscode && it.moi.shell.line == nil)
    #expect(await it.moi.shell.open() == .signedOut)
  }
}

@MainActor @Suite struct GlanceTests {
  @Test func widgetsHaveWhatTheAppSaw() async throws {
    let it = try await Hand.connected()
    #expect(await eventually { Glance.kept(in: it.vault)?.days.count == 3 })
    let glance = try #require(Glance.kept(in: it.vault))
    #expect(
      glance.needs == [
        "Remove photos.example.com", "Media is down", "An old nightly job still runs",
      ])
    #expect(glance.up == 5 && glance.apps.count == 6)
    #expect(glance.day(.mem).count == 97)
    #expect(glance.day(.mem).allSatisfy { ($0 ?? 0) >= 0 && ($0 ?? 0) <= 1 })
    #expect(!glance.isOld() && glance.isOld(Date() + 1900))
    let size = try #require(it.vault.data(for: Glance.key)).count
    #expect(size < 40_000)
    it.moi.forget()
    #expect(Glance.kept(in: it.vault) == nil)
  }

  @Test func aWidgetAsksForItself() async throws {
    let (vault, world) = (Pocket(), World(still: true))
    #expect(await Glance.read(in: vault, transport: world) == nil)
    try Hand.account().keep(in: vault)
    let read = try #require(await Glance.read(in: vault, transport: world))
    #expect(read.days.count == 3)
    await world.behave(.gone)
    #expect(await Glance.read(in: vault, transport: world) == read)
    await world.behave(.well)
    await world.stopToken()
    #expect(await Glance.read(in: vault, transport: world) == read)
    #expect(Account.kept(in: vault) != nil)
  }
}
