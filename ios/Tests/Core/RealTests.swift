import Foundation
import Testing
import Wire

@testable import Core

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// Against moi's own program with a server of its fixtures (`moi app serve --here`), never a real one: what it is
/// tried with is in `MOI_AT`, `MOI_TOKEN` and `MOI_PASSCODE`. Without them the invented server alone is tried.
private let asked = ProcessInfo.processInfo.environment
@MainActor @Suite(.enabled(if: asked["MOI_AT"] != nil, "needs a moi of the fixtures"), .serialized)
struct RealTests {
  private func connected() async throws -> (Moi, Pocket) {
    let vault = Pocket()
    let moi = Moi(sockets: Self.sockets, vault: vault, folder: Scratch.folder())
    let door = Door()
    let found = try await door.look(at: asked["MOI_AT"] ?? "")
    let account = try await door.ask(found, token: asked["MOI_TOKEN"] ?? "")
    #expect(await moi.enter(account, found.about))
    try #require(await eventually { moi.stage == .open && moi.numbers.memory != nil })
    return (moi, vault)
  }
  #if os(Linux)
    private static let sockets: any Sockets = PlainSockets()
  #else
    private static let sockets: any Sockets = NetworkSockets()
  #endif
  private var passcode: String { asked["MOI_PASSCODE"] ?? "" }

  @Test func itIsReadAndStaysCurrent() async throws {
    let (moi, _) = try await connected()
    #expect(moi.about?.takesPasscode == true && moi.about?.pushKey != nil)
    #expect(!moi.apps.isEmpty && moi.settings.tokens.contains { $0.isThis })
    var seen: Set<String> = []
    #expect(
      await eventually {
        seen.insert("\(moi.numbers)")
        return moi.reach == .fine && (seen.count > 1 || moi.everything != nil)
      })
    guard case .graph(let graph) = await moi.graph(.mem, .day) else { return #expect(Bool(false)) }
    #expect(graph.values.count == 97)
    #expect(await moi.graph(.ping, .day, app: "no-such-app") == .none)
  }

  @Test func whatNeedsThePasscodeIsDoneWithIt() async throws {
    let (moi, _) = try await connected()
    #expect(await moi.press(.makeToken("Watch"), passcode: "000000") == .wrongPasscode)
    try await Task.sleep(for: .milliseconds(450))
    let over = await moi.press(.makeToken("Watch"), passcode: passcode)
    guard case .done(let answer) = over else { return #expect(Bool(false), "\(over)") }
    #expect(answer.token?.hasPrefix("moi_") == true)
    #expect(await eventually { moi.settings.tokens.contains { $0.name == "Watch" } })
    let made = try #require(moi.settings.tokens.first { $0.name == "Watch" })
    #expect(await moi.press(.stop(token: made.id), passcode: passcode) == .done(Answer()))
    #expect(!moi.settings.tokens.contains { $0.id == made.id })
  }

  @Test func whatIsRefusedSaysWhy() async throws {
    let (moi, _) = try await connected()
    let over = await moi.press(.restart("no-such-app"))
    guard case .refused(let words) = over else { return #expect(Bool(false), "\(over)") }
    #expect(!words.isEmpty)
    #expect(moi.canAsk)
    #expect(await moi.press(.earlier) == .done(Answer()))
    #expect(!moi.isAtWork(.earlier))
  }

  @Test func terminalIsAShell() async throws {
    let (moi, _) = try await connected()
    #expect(await moi.shell.open(passcode: passcode).isDone)
    let line = try #require(moi.shell.line)
    var text = ""
    var ended = 0
    line.prints = { bytes, anew in
      if anew { text = "" }
      text += String(decoding: bytes, as: UTF8.self)
    }
    line.ended = { ended += 1 }
    line.resize(Line.Size(columns: 80, rows: 24))
    try #require(await eventually { line.state == .open })
    #expect(line.type(Data("echo $((6*7))-moi\r".utf8)))
    #expect(await eventually { text.contains("42-moi") })
    // it comes back, and what was printed is drawn anew
    line.again()
    #expect(await eventually { line.state == .open && text.contains("42-moi") })
    // a page of text, and more than goes into one message
    line.type(Data("seq 1 20000\r".utf8))
    #expect(await eventually { text.contains("19999") && text.contains("20000") })
    line.type(Data("exit\r".utf8))
    #expect(await eventually { ended == 1 })
    line.another()
    text = ""
    #expect(await eventually { !text.isEmpty })
    moi.shell.leave()
    // within its quarter of an hour the same pass opens it again
    #expect(await moi.shell.open().isDone)
    let again = try #require(moi.shell.line)
    again.resize(Line.Size(columns: 60, rows: 20))
    #expect(await eventually { again.state == .open })
    moi.shell.leave()
    // and one that is none is not let in
    let other = Line(
      URLRequest(url: try #require(moi.address).url("terminal/live")),
      talk: Line.Talk(
        hello: { _ in ["pass": "FAKE", "size": [80, 24]] }, resized: { _ in [:] },
        hears: { _ in .nothing }), sockets: Self.sockets)
    other.resize(Line.Size(columns: 80, rows: 24))
    #expect(await eventually { other.state == .locked })
  }

  @Test func signingOutStopsTheToken() async throws {
    let (first, _) = try await connected()
    let over = await first.press(.makeToken("Short"), passcode: passcode)
    guard case .done(let answer) = over, let token = answer.token else {
      return #expect(Bool(false), "\(over)")
    }
    let vault = Pocket()
    let second = Moi(vault: vault, folder: Scratch.folder())
    let found = try await Door().look(at: asked["MOI_AT"] ?? "")
    let account = Account(address: found.address, token: token)
    #expect(await second.enter(account, found.about))
    try #require(await eventually { second.stage == .open })
    #expect(await second.signOutHere(passcode: passcode).isDone)
    #expect(second.stage == .connect && Account.kept(in: vault) == nil)
    await #expect(throws: Door.No.self) { try await Door().ask(found, token: token) }
  }
}
