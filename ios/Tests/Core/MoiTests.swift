import Foundation
import Testing
import Wire

@testable import Core

@MainActor @Suite struct MoiTests {
  // MARK: Opening

  @Test func theWholeStateIsThereAfterTheFirstAnswer() async throws {
    let it = try await Hand.connected()
    let moi = it.moi
    #expect(moi.needs.count == 3)
    #expect(moi.apps.map(\.id).first == "media")
    #expect(moi.apps.count == 6)
    #expect(moi.sessions.grants.map(\.level) == [.write, .exec, .read])
    #expect(moi.metrics?.byMemory.first?.name == "Media")
    #expect(moi.backups?.runs.count == 3)
    #expect(moi.adguard?.most.first?.count == 812)
    #expect(moi.secrets?.count == 6)
    #expect(moi.logs?.hasMore == true)
    #expect(moi.devbox?.state == .asleep)
    #expect(moi.settings.digits == 6)
    #expect(moi.about?.takesPasscode == true)
    #expect(!moi.isOld && moi.canAsk && it.news.isEmpty)
  }

  @Test func everySceneOfTheBoardIsRead() async throws {
    #expect(World.scenes.count > 100)
    for scene in World.scenes {
      let world = World(scene, still: true)
      let all = Everything(await world.all.data)
      #expect(all != nil, "\(scene)")
      // nothing of it is lost on the way
      let apps = await world.all["apps"]?.list?.count
      #expect(all?.apps.count == apps, "\(scene)")
      let needs = await world.all["needs"]?.list?.count
      #expect(all?.needs.count == needs, "\(scene)")
      if let approval = await world.approval {
        let read = Approval(approval.data)
        #expect(read?.state.rawValue == approval["state"]?.text, "\(scene)")
        #expect(read?.changes.count == approval["changes"]?.list?.count, "\(scene)")
      }
    }
  }

  @Test func withoutAServerItShowsConnect() async {
    let it = Hand()
    await it.moi.start()
    #expect(it.moi.stage == .connect)
    #expect(await it.world.asked.isEmpty)
  }

  @Test func whatIsKeptIsShownAtOnceAndGrayOnlyAfterAWhile() async throws {
    let first = try await Hand.connected()
    first.moi.sight(false)
    try await Task.sleep(for: .milliseconds(100))
    let world = World(still: true)
    await world.behave(.silent)
    let it = Hand(world, vault: first.vault, folder: first.folder)
    await it.moi.start()
    #expect(it.moi.stage == .open)
    #expect(it.moi.apps.count == 6)
    #expect(!it.moi.isOld)
    #expect(await eventually { it.moi.isOld })
    #expect(it.moi.oldSince != nil)
    #expect(!it.moi.takes(.restart("media")))
  }

  @Test func withNothingKeptItSaysThatNothingAnswers() async throws {
    let it = Hand()
    await it.world.behave(.silent)
    try Hand.account().keep(in: it.vault)
    await it.moi.start()
    #expect(it.moi.stage == .reading)
    #expect(await eventually { it.moi.stage == .nothing })
    #expect(it.moi.reach == .notAnswering)
    await it.world.behave(.well)
    it.moi.tryNow()
    #expect(await eventually { it.moi.stage == .open })
  }

  @Test func withNothingKeptAndNoSignalItSaysSoAtOnce() async throws {
    let it = Hand()
    await it.world.behave(.noSignal)
    try Hand.account().keep(in: it.vault)
    it.moi.signal(false)
    await it.moi.start()
    #expect(it.moi.stage == .nothing)
    #expect(it.moi.reach == .noSignal)
    await it.world.behave(.well)
    it.moi.signal(true)
    #expect(await eventually { it.moi.stage == .open && it.moi.canAsk })
  }

  @Test func aSlowServerIsWaitedFor() async throws {
    let it = Hand()
    await it.world.behave(.slow(.milliseconds(400)))
    try Hand.account().keep(in: it.vault)
    await it.moi.start()
    #expect(await eventually { it.moi.stage == .open })
  }

  @Test func whatIsNoStateNeverTakesItsPlace() async throws {
    let it = try await Hand.connected()
    await it.world.says("event: change\ndata: {\"names\":[\"state\"],\"state\":{}}\n\n")
    await it.world.says("event: change\ndata: nonsense\n\n")
    await it.world.says("event: change\ndata: {\"names\":[\"state\"],\"state\":null}\n\n")
    await it.world.trouble("marker", of: "x")
    #expect(await eventually { !it.troubles.isEmpty })
    #expect(it.moi.apps.count == 6)
  }

  // MARK: The line

  @Test func aChangeElsewhereArrives() async throws {
    let it = try await Hand.connected()
    await it.world.change { $0.edit("apps", at: 1) { $0[set: "name"] = "Pictures" } }
    #expect(await eventually { it.app("photos")?.name == "Pictures" })
  }

  @Test func theLineComesBackAndOneBreakIsNotToldTheOwner() async throws {
    let it = try await Hand.connected()
    await it.world.cut()
    await it.world.change { $0[set: "host"] = "other.example.com" }
    #expect(await eventually { it.moi.host == "other.example.com" })
    #expect(it.news.isEmpty)
    #expect(!it.moi.isOld)
  }

  @Test func aServerThatIsGoneIsToldOnceAndThatItIsBack() async throws {
    let it = try await Hand.connected()
    await it.world.behave(.gone)
    #expect(await eventually { it.news == [.notAnswering] })
    #expect(it.moi.isOld && it.moi.stage == .open && it.moi.apps.count == 6)
    try await Task.sleep(for: .milliseconds(300))
    #expect(it.news == [.notAnswering])
    await it.world.behave(.well)
    #expect(await eventually { it.news == [.notAnswering, .back] && !it.moi.isOld })
  }

  @Test func noSignalIsToldAtOnceAndNothingIsSent() async throws {
    let it = try await Hand.connected()
    await it.world.behave(.noSignal)
    it.moi.signal(false)
    #expect(it.news == [.noSignal])
    #expect(it.moi.isOld)
    let before = await it.world.asked.count { $0.hasPrefix("POST") }
    #expect(await it.moi.press(.restart("media")) == .noSignal)
    #expect(await it.world.asked.count { $0.hasPrefix("POST") } == before)
    await it.world.behave(.well)
    it.moi.signal(true)
    #expect(await eventually { it.news == [.noSignal, .back] })
  }

  @Test func aStoppedTokenLeavesNothing() async throws {
    let it = try await Hand.connected()
    await it.world.stopToken()
    #expect(await eventually { it.moi.stage == .connect })
    #expect(it.news.last == .closedTheDoor)
    #expect(it.forgotten == 1)
    #expect(Account.kept(in: it.vault) == nil)
    #expect(it.moi.apps.isEmpty && it.moi.everything == nil && it.moi.address == nil)
    #expect(await eventually { !FileManager.default.fileExists(atPath: it.folder.path) })
  }

  @Test func whenMoiHasStoppedItSaysSo() async throws {
    let it = try await Hand.connected()
    await it.world.behave(.stopped)
    #expect(await eventually { it.moi.stage == .stopped })
    #expect(!it.moi.takes(.backUp))
    await it.world.behave(.well)
    #expect(await eventually { it.moi.stage == .open })
  }

  @Test func aSignInInFrontIsNoSignOut() async throws {
    let it = try await Hand.connected()
    await it.world.behave(.gate)
    #expect(await eventually { it.moi.isOld })
    #expect(Account.kept(in: it.vault) != nil)
  }

  @Test func aNewerMoiIsToldOnce() async throws {
    let it = try await Hand.connected()
    await it.world.restart("2.9.0")
    #expect(await eventually { it.news == [.newer(version: "2.9.0")] })
    await it.world.restart()
    try await Task.sleep(for: .milliseconds(200))
    #expect(it.news.count == 1)
  }

  // MARK: What is new

  @Test func whatComesIsNewsAndWhatWasThereIsNone() async throws {
    let it = try await Hand.connected("home/nothing-needs-you")
    await it.world.change {
      $0[set: "needs"] = [
        [
          "id": "a1", "kind": "approval", "title": "Remove x", "who": "Claude, checks",
          "until": 1_798_108_770,
        ]
      ]
    }
    #expect(await eventually { it.news.count == 1 })
    guard case .asks(let need) = it.news.first else { return #expect(Bool(false)) }
    #expect(need.title == "Remove x")
  }

  @Test func downAndUpAgainAreTold() async throws {
    let it = try await Hand.connected("home/nothing-needs-you")
    await it.world.change {
      $0.edit("apps", at: 2) { $0[set: "state"] = "down" }
      $0[set: "needs"] = [["id": "down-notes", "kind": "down", "app": "notes", "title": "Notes"]]
    }
    #expect(await eventually { it.news.count == 1 })
    await it.world.change {
      $0.edit("apps", where: { $0["id"] == "notes" }) { $0[set: "state"] = "up" }
      $0[set: "needs"] = []
    }
    #expect(await eventually { it.news.count == 2 })
    guard case .down(let down) = it.news[0], case .up(let up, _) = it.news[1] else {
      return #expect(Bool(false))
    }
    #expect(down.name == "Notes" && up.name == "Notes")
  }

  // MARK: Buttons

  @Test func aRestartIsOverWhenTheStateHasIt() async throws {
    let it = try await Hand.connected()
    async let over = it.moi.press(.restart("media")) { it.accepted += 1 }
    #expect(await eventually { it.moi.isAtWork(.restart("media")) })
    #expect(!it.moi.takes(.stop("media")))
    #expect(!it.moi.takes(.update("media")))
    #expect(it.moi.takes(.restart("notes")))
    #expect(it.moi.takes(.mute("media", .hour)))
    #expect(await it.moi.press(.restart("media")) == .busy)
    #expect(await it.moi.press(.stop("media")) == .busy)
    #expect(await over == .done(Answer()))
    #expect(it.accepted == 1)
    // it came back with what it did: nothing is shown twice
    #expect(it.app("media")?.state == .up)
    #expect(!it.moi.needs.contains { $0.id == "down-media" })
    #expect(await it.count("POST act apps restart") == 1)
    // and what was done here is no news
    #expect(it.news.isEmpty)
  }

  @Test func twoPressesAtOnceAreOne() async throws {
    let it = try await Hand.connected()
    async let one = it.moi.press(.stop("radio"))
    async let two = it.moi.press(.stop("radio"))
    let both = await [one, two]
    #expect(both.count { $0.isDone } == 1)
    #expect(both.count { $0 == .busy } == 1)
    #expect(await it.count("POST act apps stop") == 1)
  }

  @Test func whatAnotherDevicePressedIsAtWorkHereToo() async throws {
    let it = try await Hand.connected()
    await it.world.elsewhere("apps stop:radio", true)
    #expect(await eventually { it.moi.showsWork(.stop("radio")) })
    #expect(!it.moi.takes(.restart("radio")))
    #expect(await it.moi.press(.stop("radio")) == .busy)
    await it.world.elsewhere("apps stop:radio", false)
    #expect(await eventually { it.moi.takes(.stop("radio")) })
  }

  @Test func anUpdateOfAllIsInTheWayOfEachApp() async throws {
    let it = try await Hand.connected()
    await it.world.elsewhere("updates now", true)
    #expect(await eventually { it.moi.isAtWork(.updateAll) })
    #expect(!it.moi.takes(.restart("notes")))
    #expect(!it.moi.takes(.update("photos")))
    #expect(it.moi.takes(.backUp))
  }

  @Test func whatFailsAfterItsAnswerIsRefused() async throws {
    let it = try await Hand.connected(pace: 20)  // it is long at work
    async let over = it.moi.press(.stop("radio"))
    #expect(await eventually { it.moi.doing.contains("apps stop:radio") })
    try await Task.sleep(for: .milliseconds(1200))
    await it.world.trouble("docker did not answer.", of: "apps stop:radio")
    #expect(await over == .refused("Docker did not answer."))
    #expect(it.troubles.isEmpty)
  }

  @Test func aTroubleNobodyWaitsForIsTold() async throws {
    let it = try await Hand.connected()
    await it.world.trouble("docker did not answer.", of: "apps stop:radio")
    #expect(await eventually { it.troubles == ["apps stop:radio: Docker did not answer."] })
  }

  @Test func itIsOverAlsoWhenTheLineBreaksMeanwhile() async throws {
    let it = try await Hand.connected(pace: 0.5)
    async let over = it.moi.press(.stop("radio"))
    #expect(await eventually { it.moi.doing.contains("apps stop:radio") })
    await it.world.cut()
    #expect(await over == .done(Answer()))
    #expect(it.app("radio")?.state == .stopped)
  }

  @Test func aServerThatStartsAgainInAnActionDoesNotSayThatItWasDone() async throws {
    // before its answer, and after it
    for isAnswered in [false, true] {
      let it = try await Hand.connected(pace: 20)
      async let over = it.moi.press(.stop("radio")) { it.accepted += 1 }
      #expect(
        await eventually {
          it.moi.doing.contains("apps stop:radio") && (it.accepted == 1) == isAnswered
        })
      await it.world.restart()
      #expect(await over == .unsure)
      #expect(it.app("radio")?.state == .up)
      #expect(await eventually { it.moi.takes(.stop("radio")) })
    }
  }

  @Test func withNoAnswerItIsNotSentAgain() async throws {
    let it = try await Hand.connected()
    await it.world.behave(.silent)
    async let over = it.moi.press(.hourMore("laptop"), passcode: World.passcode)
    try await Task.sleep(for: .milliseconds(2200))
    await it.world.behave(.well)
    #expect(await over == .unsure)
    #expect(await it.count("POST act window more") == 1)
  }

  // MARK: The passcode

  @Test func whatIsRiskyAsksForThePasscodeBeforeAnythingIsSent() async throws {
    let it = try await Hand.connected()
    #expect(await it.moi.press(.show(secret: "github")) == .needsPasscode)
    #expect(await it.count("POST act secret show") == 0)
  }

  @Test func aWrongPasscodeAFewTimesMeansWaiting() async throws {
    let it = try await Hand.connected()
    for _ in 0..<5 {
      #expect(await it.moi.press(.show(secret: "github"), passcode: "000000") == .wrongPasscode)
      #expect(await eventually { !it.moi.isAtWork(.show(secret: "github")) })
      try await Task.sleep(for: .milliseconds(20))
    }
    guard
      case .wait(let until) = await it.moi.press(
        .show(secret: "github"), passcode: World.passcode)
    else { return #expect(Bool(false)) }
    #expect((26...29).contains(until.timeIntervalSinceNow))
  }

  @Test func theRightOneGetsTheSecretAndNothingKeepsEither() async throws {
    let it = try await Hand.connected()
    let over = await it.moi.press(.show(secret: "github"), passcode: World.passcode)
    guard case .done(let answer) = over else { return #expect(Bool(false)) }
    #expect(answer.value == "FAKE-example-value")
    #expect(!"\(over)".contains("FAKE"))
    #expect(!String(reflecting: answer).contains("FAKE"))
    #expect(!"\(Deed.set(secret: "github", to: "FAKE-new"))".contains("FAKE"))
    var dumped = ""
    dump(Deed.set(secret: "github", to: "FAKE-new"), to: &dumped)
    dump(over, to: &dumped)
    #expect(!dumped.contains("FAKE"))
    it.moi.sight(false)
    try await Task.sleep(for: .milliseconds(200))
    let files = try FileManager.default.contentsOfDirectory(
      at: it.folder, includingPropertiesForKeys: nil)
    #expect(!files.isEmpty)
    for file in files {
      let text = String(decoding: try Data(contentsOf: file), as: UTF8.self)
      #expect(!text.contains("FAKE-example-value") && !text.contains(World.token))
      #expect(!text.contains("\"" + World.passcode + "\""))
    }
  }

  @Test func anOlderServerIsNotAskedForWhatItRefuses() async throws {
    let it = Hand()
    await it.world.changeAbout { $0[set: "proof"] = .null }
    try await it.connect()
    #expect(await it.moi.press(.stop(token: "t1"), passcode: World.passcode) == .older)
    #expect(await it.moi.signOutEverywhere(passcode: World.passcode) == .older)
    #expect(await it.count("POST act token stop") == 0)
  }

  @Test func aTokenIsMadeOnceAndShownOnce() async throws {
    let it = try await Hand.connected()
    let over = await it.moi.press(.makeToken("iPad"), passcode: World.passcode)
    guard case .done(let answer) = over else { return #expect(Bool(false)) }
    #expect(answer.token?.hasPrefix("moi_") == true)
    #expect(await eventually { it.moi.settings.tokens.contains { $0.name == "iPad" } })
  }

  @Test func signingOutHereForgetsEverythingAndOnlyWhenItWasDone() async throws {
    let it = try await Hand.connected()
    #expect(await it.moi.signOutHere(passcode: "000000") == .wrongPasscode)
    #expect(it.moi.stage == .open)
    try await Task.sleep(for: .milliseconds(450))
    #expect(await it.moi.signOutHere(passcode: World.passcode).isDone)
    #expect(it.moi.stage == .connect)
    #expect(Account.kept(in: it.vault) == nil)
  }

  // MARK: Questions

  @Test func aQuestionIsFollowedToItsEnd() async throws {
    let it = try await Hand.connected("questions/the-question")
    let page = Task { await it.moi.follow(approval: "photos") }
    #expect(await eventually { it.moi.approvals["photos"]?.state == .waits })
    let asked = try #require(it.moi.approvals["photos"])
    #expect(asked.canWrite && asked.canUndo && asked.changes.count == 3)
    let over = await it.moi.press(.approve(asked, hours: 4), passcode: World.passcode)
    #expect(over.isDone)
    #expect(await eventually { it.moi.approvals["photos"]?.state == .done })
    #expect(it.moi.approvals["photos"]?.changes.allSatisfy(\.isMade) == true)
    #expect(await eventually { it.moi.sessions.windows.contains { $0.grant == "checks" } })
    page.cancel()
  }

  @Test func oneThatIsNotThereIsMissing() async throws {
    let it = try await Hand.connected("home/nothing-needs-you")
    let page = Task { await it.moi.follow(approval: "older") }
    #expect(await eventually { it.moi.approvals["older"]?.state == .missing })
    page.cancel()
  }

  @Test func whatRanInAWindowIsRead() async throws {
    let it = try await Hand.connected("mcp/it-has-root")
    let page = SessionWindow.page("checks", .root)
    let shown = Task { await it.moi.follow(window: .root, of: "checks") }
    #expect(await eventually { it.moi.ran[page]?.count == 5 })
    #expect(it.moi.ran[page]?.first?.isRunning == true)
    shown.cancel()
  }

  // MARK: Graphs

  @Test func aGraphIsReadKeptAndStruckThrough() async throws {
    let it = try await Hand.connected()
    guard case .graph(let graph) = await it.moi.graph(.mem, .day) else {
      return #expect(Bool(false))
    }
    #expect(graph.values.count == 97 && graph.max == 16)
    await it.world.behave(.gone)
    #expect(await it.moi.graph(.mem, .day) == .kept(graph))
    guard case .failed = await it.moi.graph(.cpu, .day) else { return #expect(Bool(false)) }
    let bare = try await Hand.connected("server/without-beszel")
    #expect(await bare.moi.graph(.mem, .week) == .none)
  }

  @Test func aGraphStepsWithItsTime() {
    let graph = Graph(values: (0..<97).map { Double($0) }, max: 100, at: 1000)
    let same = graph.stepped(to: 50, now: 1020, over: .hour)
    #expect(same.values.first == 0 && same.values.last == 50 && same.at == 1000)
    let next = graph.stepped(to: 50, now: 1038, over: .hour)
    #expect(next.values.first == 1 && next.values.last == 50 && next.values.count == 97)
    #expect(next.values[95] == 96)
    let long = graph.stepped(to: nil, now: 1_000_000, over: .hour)
    #expect(long.values.allSatisfy { $0 == nil } && long.values.count == 97)
    #expect(graph.stepped(to: 300, now: 1001, over: .hour).max > 300)
  }

  // MARK: Another server

  @Test func anotherServerHasNothingOfTheOneBefore() async throws {
    let it = try await Hand.connected()
    async let over = it.moi.press(.restart("media"))
    #expect(await eventually { it.moi.isAtWork(.restart("media")) })
    it.moi.forget()
    #expect(await over == .signedOut)
    let found = About(JSON.object(["name": "moi"]))
    #expect(await it.moi.enter(try Hand.account(), try #require(found)))
    #expect(await eventually { it.moi.stage == .open })
  }

  @Test func aPhoneThatKeepsNothingIsNotConnected() async throws {
    let it = Hand(vault: Pocket(isFull: true))
    #expect(await it.moi.enter(try Hand.account(), About()) == false)
    #expect(it.moi.stage == .connect)
  }
}
