import Foundation
import Observation
import Wire

/// The app's side of one server: how it stands, kept current over one line, and everything that can be asked of it.
/// Each part is its own property and changes only when it differs, so that a page is drawn again for its own part alone.
@MainActor @Observable
public final class Moi {
  /// What the whole app shows.
  public enum Stage: Equatable, Sendable {
    /// No server yet, or none any more.
    case connect
    /// Nothing is kept, and the first answer is on its way: from 320 ms on the drum of prints.
    case reading
    /// Nothing is kept, and there is no signal or no answer: `reach` says which.
    case nothing
    /// moi itself has stopped. Terminal may still work.
    case stopped
    case open
  }
  /// What is worth a word out of the Dynamic Island.
  public enum News: Equatable, Sendable {
    case asks(Need)
    case letIn(Adding)
    case down(ServerApp)
    /// For how many seconds it was down, where that is known.
    case up(ServerApp, after: Int?)
    case noSignal
    case notAnswering
    case back
    /// Everything that was kept is gone, and `stage` is `connect`.
    case closedTheDoor
    case newer(version: String)
  }
  /// How a graph was read.
  public enum Read: Equatable, Sendable {
    case graph(Graph)
    /// What was read before; there is no answer now.
    case kept(Graph)
    /// This server has none: that range is struck through.
    case none
    case failed(Trouble)
  }
  /// How long things take; shorter in a test.
  public struct Pace: Sendable {
    public var old = Duration.seconds(4)
    public var nothing = Duration.seconds(10)
    /// Something is at work and the line does not say how it goes: looked for this often.
    public var chase = Duration.seconds(2)
    public var write = Duration.seconds(5)
    public var live = Live.Rules(lookWithout: .seconds(30))
    public var line = Line.Rules()
    public var limits = Connection.Limits()
    public init() {
      limits.read = .seconds(12)
      limits.act = .seconds(25)
    }
  }

  // MARK: What there is

  public private(set) var stage = Stage.connect
  /// The server's address, for Settings and Safari.
  public private(set) var address: Address?
  public private(set) var about: About?
  /// What is shown is not how it is now: everything in gray, and no button of the server's can be pressed.
  public private(set) var isOld = false
  /// From when it is then, by the server's clock.
  public private(set) var oldSince: Int?
  public private(set) var reach = Reach.State.unknown

  public private(set) var isForSessionsOnly = false
  public private(set) var host = ""
  public private(set) var upSince: Int?
  public private(set) var looked: Int?
  public private(set) var boot: Boot?
  public private(set) var terminalLock = 900
  public private(set) var needs: [Need] = []
  public private(set) var doing: Set<String> = []
  public private(set) var numbers = Numbers()
  public private(set) var apps: [ServerApp] = []
  public private(set) var lately: [Happened] = []
  public private(set) var sessions = Sessions()
  public private(set) var metrics: Metrics?
  public private(set) var backups: Backups?
  public private(set) var adguard: AdGuard?
  public private(set) var secrets: [Secret]?
  public private(set) var logs: Logs?
  public private(set) var devbox: Devbox?
  public private(set) var settings = ServerSettings()
  /// What was read of questions, by id, and of windows, by `SessionWindow.page`.
  public private(set) var approvals: [String: Approval] = [:]
  public private(set) var ran: [String: [Ran]] = [:]

  /// All of it at once, for a widget or a title of several parts. No view is drawn again for it.
  @ObservationIgnored public private(set) var everything: Everything?

  /// What the widgets show is another: they are to be drawn again.
  @ObservationIgnored public var onGlance: (@MainActor () -> Void)?
  @ObservationIgnored public var onNews: (@MainActor (News) -> Void)?
  /// Something this app asked for failed when nobody waited for it any more: what, and why.
  @ObservationIgnored public var onTrouble: (@MainActor (_ key: String, _ words: String) -> Void)?
  /// The token is gone: the app forgets whatever else it kept of this server.
  @ObservationIgnored public var onForget: (@MainActor () -> Void)?

  /// Terminal.
  @ObservationIgnored public private(set) lazy var shell = Shell(
    self, sockets: sockets, rules: pace.line)

  // MARK: Inside

  @ObservationIgnored let transport: any Transport
  @ObservationIgnored private let sockets: any Sockets
  @ObservationIgnored let vault: any Vault
  @ObservationIgnored let pace: Pace
  @ObservationIgnored private let last: LastState
  @ObservationIgnored private let presses = Presses()
  @ObservationIgnored private(set) var connection: Connection?
  @ObservationIgnored private var live: Live?
  @ObservationIgnored private var listening: Task<Void, Never>?
  @ObservationIgnored private var opening: Task<Void, Never>?
  @ObservationIgnored private var reached = Reach()
  @ObservationIgnored private var hasSignal = true
  /// What this app pressed and is not over, by key.
  private var mine: Set<String> = []

  /// Another number once the server is another, or none: whatever was asked before is nobody's.
  @ObservationIgnored private(set) var life = 0
  /// Counts the lines there were: with each the server may count its turns anew.
  @ObservationIgnored private var round = 0
  @ObservationIgnored private var turn = 0
  @ObservationIgnored private var hasLine = false
  /// Counts the states that came over the line.
  @ObservationIgnored private var states = 0
  @ObservationIgnored private var hasAnswered = false
  /// It answered since the line was lost last: then it is there, and only the line is not.
  @ObservationIgnored private var answersWithout = false
  @ObservationIgnored private var offset = 0.0
  @ObservationIgnored private var heardAt: Int?
  @ObservationIgnored private var waiting: [Int: Waiting] = [:]
  @ObservationIgnored private var count = 0
  /// What was sent and is not answered yet, and what was said of it meanwhile.
  @ObservationIgnored private var early: [Int: (key: String, words: String?)] = [:]
  @ObservationIgnored private var glanced: Glance?
  @ObservationIgnored private var readDays: Date?
  @ObservationIgnored private var followed: [Followed: Int] = [:]
  @ObservationIgnored private var reading: [Followed: Bool] = [:]

  /// `folder` is the app's own and in no backup; `vault` is what the app and its widgets share.
  public init(
    transport: any Transport = Network(), sockets: any Sockets = NetworkSockets(), vault: any Vault,
    folder: URL, pace: Pace = Pace()
  ) {
    self.transport = transport
    self.sockets = sockets
    self.vault = vault
    self.pace = pace
    last = LastState(in: folder, every: pace.write)
  }

  // MARK: The server's clock

  /// Seconds since 1970 by the server's clock, at a moment of the phone's.
  public func time(_ date: Date = Date()) -> Int {
    Int((date.timeIntervalSince1970 + offset).rounded(.down))
  }
  public var now: Int { time() }

  // MARK: Begin and end

  /// At the start of the app: with the server that is kept, and how it was when it was last seen.
  public func start() async {
    guard connection == nil, let account = Account.kept(in: vault) else { return }
    await begin(account)
  }

  /// A server that `Door` let the app in to. False when the phone could not keep it.
  public func enter(_ account: Account, _ about: About) async -> Bool {
    guard account.keep(in: vault) else { return false }
    clear()
    await last.forgetAll()
    self.about = about
    await begin(account)
    return true
  }

  private func begin(_ account: Account) async {
    life += 1
    let mine = life
    let one = Connection(
      address: account.address, token: account.token, transport: transport, limits: pace.limits)
    connection = one
    address = account.address
    stage = .reading
    hasAnswered = false
    reached = Reach()
    let known = await last.last("instance")
    if about == nil { about = known.flatMap { JSON(parsing: $0.body) }.flatMap(About.init) }
    if let kept = await last.last("state"), let it = await Self.understood(kept.body), life == mine
    {
      heardAt = Int(kept.at.timeIntervalSince1970)
      show(it)
      // what was at work then says nothing of now
      set(\.doing, [])
      stage = .open
    }
    guard life == mine else { return }
    opening = Task { [weak self, pace] in
      try? await Task.sleep(for: pace.old)
      guard !Task.isCancelled else { return }
      self?.takesLong()
      try? await Task.sleep(for: pace.nothing - pace.old)
      guard !Task.isCancelled else { return }
      self?.says(nothing: true)
    }
    listen(one)
    if !hasSignal { heard(reached.signal(false, now: Date())) }
    Task { await readAbout() }
  }
  private func takesLong() {
    if !hasAnswered, stage == .open { grows(old: true) }
  }
  private func says(nothing: Bool) {
    guard !hasAnswered, stage == .reading else { return }
    stage = .nothing
    if reach == .unknown { reach = .notAnswering }
  }

  /// *Connect to another server*, and what a stopped token does: nothing of this server stays on the phone.
  public func forget() {
    Account.forget(in: vault)
    life += 1
    let line = live
    live = nil
    listening?.cancel()
    opening?.cancel()
    Task { [last] in
      await line?.stop()
      await last.forgetAll()
    }
    connection = nil
    address = nil
    about = nil
    stage = .connect
    clear()
    onForget?()
  }

  private func clear() {
    for it in waiting.values { it.ends.resume(returning: .signedOut) }
    waiting = [:]
    early = [:]
    shell.end()
    show(Everything())
    everything = nil
    approvals = [:]
    ran = [:]
    set(\.isOld, false)
    set(\.oldSince, nil)
    set(\.reach, .unknown)
    hasLine = false
    round += 1
    turn = 0
    offset = 0
    heardAt = nil
    glanced = nil
    readDays = nil
    vault.set(nil, for: Glance.key)
  }

  // MARK: What iOS says

  /// The app is in front, or is not any more. Out of sight the line is let go after 30 seconds.
  public func sight(_ inFront: Bool) {
    Task { [live, last] in
      await live?.sight(inFront)
      if !inFront { await last.write() }
    }
  }
  /// The phone has signal, or has none (`Signal` says it).
  public func signal(_ has: Bool) {
    hasSignal = has
    guard connection != nil else { return }
    heard(reached.signal(has, now: Date()))
    if has {
      tryNow()
      if shell.line?.state != .open { shell.line?.again() }
    }
  }
  /// *Try now*.
  public func tryNow() { Task { [live] in await live?.now() } }

  // MARK: The line

  private func listen(_ one: Connection) {
    let line = Live(one, rules: pace.live)
    live = line
    let mine = life
    listening = Task { [weak self] in
      for await word in await line.words() {
        let said = await Said.of(word)
        guard let self, self.life == mine else { return }
        self.hears(said)
      }
    }
  }

  /// What a word of the line says, read away from the main thread.
  private enum Said: Sendable {
    case line(Live.Word)
    case state(Everything, Data, turn: Int?)
    case numbers(Numbers, now: Int?)
    case more(turn: Int?)
    case trouble(String, of: String)
    case nothing

    @concurrent static func of(_ word: Live.Word) async -> Said {
      guard case .change(let data) = word else { return .line(word) }
      guard let it = JSON(parsing: data) else { return .nothing }
      let turn = it.whole("turn")
      if let words = it.text("trouble") { return .trouble(words, of: it.text("of") ?? "") }
      if let state = it.part("state"), let all = Everything(state) {
        return .state(all, state.data, turn: turn)
      }
      if let new = it.part("numbers") { return .numbers(Numbers(new), now: new.whole("now")) }
      return it["more"] != nil ? .more(turn: turn) : .nothing
    }
  }
  @concurrent private static func understood(_ body: Data) async -> Everything? { Everything(body) }

  private func hears(_ said: Said) {
    switch said {
    case .line(let word): hears(word)
    case .state(let all, let body, let turn):
      states += 1
      if let turn { self.turn = max(self.turn, turn) }
      take(all, body)
      settle(byLine: true)
      readAgain()
    case .numbers(let new, let now):
      clock(now)
      heardAt = now ?? heardAt
      set(\.numbers, new)
      everything?.numbers = new
    case .more(let turn):
      if let turn { self.turn = max(self.turn, turn) }
      settle(byLine: true)
      readAgain()
    case .trouble(let words, let key): failed(key, words)
    case .nothing: break
    }
  }

  private func hears(_ word: Live.Word) {
    switch word {
    case .ready:
      // it was away: the server may have started again, and be another version
      if hasAnswered { Task { await readAbout() } }
      round += 1
      turn = 0
      hasLine = true
      if stage == .stopped { stage = everything == nil ? .reading : .open }
      heard(reached.heard(word, now: Date()))
    case .lost(let why, _):
      hasLine = false
      if stops(why) { return }
      if why == .noSignal {
        heard(reached.heard(word, now: Date()))
      } else {
        if !answersWithout { heard(reached.heard(word, now: Date())) }
        answersWithout = false
        if why == .gate || why == .notUnderstood || hasAnswered { Task { await look() } }
      }
    case .signedOut:
      heard(reached.heard(word, now: Date()))
    case .look: if !hasLine { Task { await look() } }
    case .resting: hasLine = false
    case .connecting, .change, .other: break
    }
  }

  /// 503 `stopped`: what stands in front of moi answers, and moi does not.
  private func stops(_ why: Trouble) -> Bool {
    guard case .wait(_, let no) = why, no.code == "stopped" else { return false }
    opening?.cancel()
    stage = .stopped
    return true
  }

  private func heard(_ news: Reach.News?) {
    if reached.state != .unknown || stage != .nothing { set(\.reach, reached.state) }
    switch news {
    case .noSignal:
      if stage == .reading { stage = .nothing }
      grows(old: true)
      onNews?(.noSignal)
    case .notAnswering:
      grows(old: true)
      onNews?(.notAnswering)
    case .back: onNews?(.back)
    case .signedOut: closed()
    case nil: break
    }
  }

  private func closed() {
    guard connection != nil else { return }
    forget()
    onNews?(.closedTheDoor)
  }

  private func grows(old: Bool) {
    if old {
      guard everything != nil, !isOld else { return }
      oldSince = heardAt
    } else {
      set(\.oldSince, nil)
    }
    set(\.isOld, old)
  }

  private func clock(_ now: Int?) {
    guard let now else { return }
    let new = Double(now) - Date().timeIntervalSince1970
    // (it says whole seconds: less than two of them is no other time)
    if abs(new - offset) >= 2 { offset = new }
  }

  /// Everything as it is now.
  private func take(_ all: Everything, _ body: Data) {
    let before = hasAnswered ? everything : nil
    hasAnswered = true
    opening?.cancel()
    clock(all.now)
    heardAt = all.now ?? now
    show(all)
    stage = .open
    grows(old: false)
    let at = Date(timeIntervalSince1970: Double(heardAt ?? 0))
    Task { [last, life] in if life == self.life { await last.keep(body, for: "state", at: at) } }
    if let before { tell(before, all) }
    glance(all)
  }

  /// For the widgets: at once where something else is to be seen, else each minute, and its graphs each quarter.
  private func glance(_ all: Everything) {
    let date = Date()
    let new = Glance(all, at: date, days: glanced?.days ?? [:])
    if let glanced, new.looksLike(glanced), date.timeIntervalSince(glanced.at) < 60 { return }
    let isAnother = glanced.map { !new.looksLike($0) } ?? true
    glanced = new
    new.keep(in: vault)
    if isAnother { onGlance?() }
    guard readDays.map({ date.timeIntervalSince($0) > 900 }) ?? true, !all.isForSessionsOnly else {
      return
    }
    readDays = date
    Task {
      var days: [String: [Double?]] = [:]
      for metric in Glance.metrics {
        if case .graph(let it) = await graph(metric, .day) {
          days[metric.rawValue] = Glance.share(it)
        }
      }
      guard var it = glanced, !days.isEmpty, connection != nil else { return }
      it.days.merge(days) { $1 }
      glanced = it
      it.keep(in: vault)
      onGlance?()
    }
  }

  private func show(_ all: Everything) {
    everything = all
    set(\.isForSessionsOnly, all.isForSessionsOnly)
    set(\.host, all.host)
    set(\.upSince, all.upSince)
    set(\.looked, all.looked)
    set(\.boot, all.boot)
    set(\.terminalLock, all.terminalLock)
    set(\.needs, all.needs)
    set(\.doing, all.doing)
    set(\.numbers, all.numbers)
    set(\.apps, all.apps)
    set(\.lately, all.lately)
    set(\.sessions, all.sessions)
    set(\.metrics, all.metrics)
    set(\.backups, all.backups)
    set(\.adguard, all.adguard)
    set(\.secrets, all.secrets)
    set(\.logs, all.logs)
    set(\.devbox, all.devbox)
    var its = all.settings
    // an older server does not say which token asks: how each begins tells it, where only one begins so
    if let token = connection?.token, !its.tokens.contains(where: \.isThis) {
      let like = its.tokens.indices.filter {
        !its.tokens[$0].starts.isEmpty && token.hasPrefix(its.tokens[$0].starts)
      }
      if like.count == 1 { its.tokens[like[0]].isThis = true }
    }
    set(\.settings, its)
  }

  private func set<Value: Equatable>(_ key: ReferenceWritableKeyPath<Moi, Value>, _ new: Value) {
    if self[keyPath: key] != new { self[keyPath: key] = new }
  }

  private func tell(_ before: Everything, _ all: Everything) {
    guard let onNews else { return }
    let had = Set(before.needs.map(\.id))
    for need in all.needs where !had.contains(need.id) {
      switch need.kind {
      case .approval: onNews(.asks(need))
      case .down(let id, _, _):
        if let app = all.apps.first(where: { $0.id == id }), app.muted(now: now) == .no {
          onNews(.down(app))
        }
      case .wrong, .asks: break
      }
    }
    let left = Set(all.needs.map(\.id))
    for need in before.needs where !left.contains(need.id) {
      // (what was restarted here is no news)
      guard case .down(let id, let since, _) = need.kind,
        !mine.contains(where: { $0.hasSuffix(":" + id) }),
        let app = all.apps.first(where: { $0.id == id }), app.state == .up
      else { continue }
      onNews(.up(app, after: since.map { max(now - $0, 0) }))
    }
    if let adding = all.sessions.adding, before.sessions.adding != adding { onNews(.letIn(adding)) }
  }

  /// Asks how it stands, where the line doesn't say it. True when it answered.
  @discardableResult
  func look() async -> Bool {
    guard let connection else { return false }
    let (mine, asked, came) = (life, count, states)
    do throws(Trouble) {
      guard let (body, _) = try await connection.read("state", etag: nil) else { return false }
      let all = await Self.understood(body)
      guard life == mine, let all else { return false }
      // What is on its way over the line may be older than this, and would take the app back for a moment. So the line
      // alone is believed while it is there, unless it says nothing of what is waited for.
      let isNeeded =
        !hasLine
        || waiting.contains { id, it in
          id <= asked && (it.wasOver || !it.isSure) && !all.doing.contains(it.deed.key)
        }
      if states == came, isNeeded {
        take(all, body)
        if !hasLine {
          answersWithout = true
          let wasAway = reached.since != nil
          reached = Reach()
          heard(wasAway ? .back : nil)
        }
      }
      settle(byLine: false, asked: asked, in: all)
      readAgain()
      return true
    } catch {
      guard life == mine else { return false }
      if error == .signedOut { closed() } else { _ = stops(error) }
      return false
    }
  }

  private func readAbout() async {
    guard let address else { return }
    let mine = life
    let bare = Connection(address: address, token: nil, transport: transport, limits: pace.limits)
    guard let (body, _) = try? await bare.read("instance", etag: nil), life == mine,
      let new = JSON(parsing: body).flatMap(About.init)
    else { return }
    let was = about?.version ?? ""
    set(\.about, new)
    await last.keep(body, for: "instance")
    if !was.isEmpty, was != new.version { onNews?(.newer(version: new.version)) }
  }

  // MARK: Buttons

  /// It is at work, here or on another device: it takes no second press.
  public func isAtWork(_ deed: Deed) -> Bool {
    if mine.contains(deed.key) || doing.contains(deed.key) { return true }
    guard deed.what == "undo", let code = deed.about["code"]?.text else { return false }
    return logs?.changes.contains { $0.isUndoing && $0.undo == code } == true
  }
  /// The same from 120 ms on, and for 400 ms at least: three dots where its words were.
  public func showsWork(_ deed: Deed) -> Bool {
    presses.shows(deed.key) || !mine.contains(deed.key) && isAtWork(deed)
  }
  /// It can be pressed. What is at work, has something in its way or has no server to go to is gray.
  public func takes(_ deed: Deed) -> Bool {
    canAsk && !isAtWork(deed) && !hasInItsWay(deed)
  }
  /// The server can be asked for something now.
  public var canAsk: Bool { stage == .open && !isOld && reach != .noSignal }

  private func hasInItsWay(_ deed: Deed) -> Bool {
    if doing.union(mine).contains(where: deed.waits) { return true }
    // what moi does by itself at night is in no `doing`
    guard deed.what.hasPrefix("apps ") || deed.what == "updates now",
      let id = deed.about["app"]?.text
    else { return false }
    return apps.first { $0.id == id }?.isAtWork == true
  }

  /// Does it once. `accepted` runs when the server took it (the passcode was right: the keypad goes, the stamp falls);
  /// it comes back when what the app shows has what it did. The passcode is in this one request and nowhere else.
  public func press(
    _ deed: Deed, passcode: String? = nil, accepted: @escaping @MainActor () -> Void = {}
  ) async -> Outcome {
    guard connection != nil else { return .signedOut }
    if reach == .noSignal { return .noSignal }
    if isAtWork(deed) || hasInItsWay(deed) { return .busy }
    if deed.isAboutWhoComesIn, about?.takesPasscode == false { return .older }
    if deed.asksPasscode, passcode == nil { return .needsPasscode }
    var body: [String: JSON] = ["what": .text(deed.what), "about": .object(deed.about)]
    if let passcode { body["proof"] = ["passcode": .text(passcode)] }
    let said = JSON.object(body).data
    // whoever typed a passcode stands before its sheet: it can't wait until the server answers again
    return await once(deed.key) { lost in
      await self.send("act", said, for: deed, lost: passcode == nil ? {} : lost, accepted)
    }
  }

  /// `signout` and `passcode` are at work under these names.
  public func isAtWork(_ key: String) -> Bool { mine.contains(key) }

  /// `work` can say that its request ended without an answer: then it is `unsure` at once, and stays at work, so that it
  /// is not pressed again, until the state says how it stands.
  private func once(
    _ key: String,
    _ work: @escaping @MainActor (_ lost: @escaping @MainActor () -> Void) async -> Outcome
  ) async -> Outcome {
    guard mine.insert(key).inserted else { return .busy }
    // (the sign of the press before it stays for its 400 ms, and that one is over)
    while presses.isBusy(key) { try? await Task.sleep(for: .milliseconds(20)) }
    return await withCheckedContinuation { ends in
      let told = Told(ends)
      presses.press(key) {
        let outcome = await work { told.ends(.unsure) }
        self.mine.remove(key)
        if !told.ends(outcome), case .refused(let words) = outcome { self.onTrouble?(key, words) }
      }
    }
  }

  /// Who pressed hears it once.
  @MainActor private final class Told {
    private var waits: CheckedContinuation<Outcome, Never>?
    init(_ waits: CheckedContinuation<Outcome, Never>) { self.waits = waits }
    @discardableResult func ends(_ outcome: Outcome) -> Bool {
      guard let waits else { return false }
      self.waits = nil
      waits.resume(returning: outcome)
      return true
    }
  }

  private func send(
    _ path: String, _ body: Data, for deed: Deed?, lost: @MainActor () -> Void,
    _ accepted: @MainActor () -> Void
  ) async -> Outcome {
    guard let connection else { return .signedOut }
    let mine = life
    count += 1
    let slot = count
    // a trouble or a state may be quicker than the answer itself
    if let deed { early[slot] = (deed.key, nil) }
    defer { early[slot] = nil }
    do throws(Trouble) {
      let it = JSON(parsing: try await connection.act("POST", path, body: body)) ?? .null
      guard life == mine else { return .signedOut }
      accepted()
      guard let deed else { return .done(Answer(it)) }
      if let words = early[slot]?.words { return .refused(words) }
      // what was asked for is the answer itself
      let answer = Answer(it)
      if answer.isAll { return .done(answer) }
      return await isOver(deed, answer, turn: it.whole("turn"), isSure: true)
    } catch {
      guard life == mine else { return .signedOut }
      if let no = refuses(error) { return no }
      lost()
      // it may be done all the same: what the server says now is shown, and nothing is sent again
      if let deed { return await isOver(deed, Answer(), turn: nil, isSure: false) }
      await look()
      return life == mine ? .unsure : .signedOut
    }
  }

  /// Why it was not done, or nil where nobody knows.
  private func refuses(_ error: Trouble) -> Outcome? {
    switch error {
    case .noSignal: return .noSignal
    case .notAnswering: return .notAnswering
    case .signedOut:
      closed()
      return .signedOut
    case .wait(let seconds, let no):
      if stops(error) { return .refused(Say.capital(no.message)) }
      return no.status == 429 ? .wait(until: Date() + seconds) : nil
    case .refused(let no) where no.status < 500:
      switch no.code {
      case "needs_proof": return .needsPasscode
      case "wrong_passcode": return .wrongPasscode
      case "no_passcode": return .noPasscode
      case "not_for_tokens": return .older
      case "no_such_method": return .refused(Say.doesNotFit)
      default: return .refused(Say.capital(no.message))
      }
    case .unanswered, .refused, .gate, .notUnderstood, .notKept: return nil
    }
  }

  // MARK: Until it is over

  private struct Waiting {
    let deed: Deed
    let answer: Answer
    let turn: Int?
    let round: Int
    /// The server took it; else nobody knows whether it did.
    let isSure: Bool
    /// An answer said already that it is over, and a trouble may still be on its way over the line.
    var wasOver = false
    let ends: CheckedContinuation<Outcome, Never>
  }

  private func isOver(_ deed: Deed, _ answer: Answer, turn: Int?, isSure: Bool) async -> Outcome {
    count += 1
    let mine = count
    // the line says it; where there is none, or it says nothing, the state is asked for
    let chase = Task { [pace] in
      var pause = self.hasLine && isSure ? pace.chase * 2 : Duration.zero
      while true {
        try? await Task.sleep(for: pause)
        guard !Task.isCancelled, self.waiting[mine] != nil else { return }
        await self.look()
        pause = min(max(pause * 2, pace.chase), pace.chase * 5)
      }
    }
    defer { chase.cancel() }
    return await withCheckedContinuation { ends in
      waiting[mine] = Waiting(
        deed: deed, answer: answer, turn: turn, round: round, isSure: isSure, ends: ends)
      // the state that has it may have come before the answer
      if isSure, hasLine, let turn, self.turn >= turn { settle(byLine: true) }
    }
  }

  /// A state came: what it has is over. One that was asked for knows only of what was sent before (`asked`).
  private func settle(byLine: Bool, asked: Int = .max, in all: Everything? = nil) {
    guard let all = all ?? everything else { return }
    for (id, it) in waiting where !all.doing.contains(it.deed.key) {
      let isSameLine = it.round == round && hasLine
      if byLine {
        // where nobody knows whether it was done, the state is asked for
        guard it.isSure else { continue }
        // over the same line it is over at its turn; over a new one the first state says it
        if isSameLine, self.turn < it.turn ?? 0 { continue }
      } else {
        guard id <= asked else { continue }
        if isSameLine, it.isSure, !it.wasOver {
          waiting[id]?.wasOver = true
          continue
        }
      }
      waiting[id] = nil
      // over the one line every failure would have been told; else what is shown has to say it
      let isDone = it.isSure && isSameLine || it.deed.isDone(in: all) == true
      it.ends.resume(returning: isDone ? .done(it.answer) : .unsure)
    }
  }

  private func failed(_ key: String, _ words: String) {
    let words = Say.capital(words)
    var isHeard = false
    for (id, it) in waiting where it.deed.key == key {
      waiting[id] = nil
      it.ends.resume(returning: .refused(words))
      isHeard = true
    }
    for slot in early.keys where early[slot]?.key == key {
      early[slot]?.words = words
      isHeard = true
    }
    if !isHeard { onTrouble?(key, words) }
  }

  // MARK: What is no button of the server's

  /// This app's token is stopped, and everything that is kept is forgotten. Without a signal: `forget()`.
  public func signOutHere(passcode: String) async -> Outcome {
    let it = await directly("signout", ["proof": ["passcode": .text(passcode)]])
    if it.isDone { forget() }
    return it
  }
  /// Every browser. This app, and every other token, goes on.
  public func signOutEverywhere(passcode: String) async -> Outcome {
    await directly("signout", ["everywhere": true, "proof": ["passcode": .text(passcode)]])
  }
  /// Another passcode for the server itself; `now` is the one there is.
  public func choose(passcode new: String, now: String) async -> Outcome {
    await directly("passcode", ["new": .text(new), "proof": ["passcode": .text(now)]])
  }
  private func directly(_ path: String, _ body: JSON) async -> Outcome {
    guard connection != nil else { return .signedOut }
    if reach == .noSignal { return .noSignal }
    if about?.takesPasscode == false { return .older }
    let said = body.data
    return await once(path) { lost in
      await self.send(path, said, for: nil, lost: lost, {})
    }
  }

  /// What the app asks for itself: where it can be rung. No button, so nothing waits for it.
  public func ask(_ method: String, _ path: String, _ body: JSON? = nil) async throws(Trouble)
    -> JSON
  {
    guard let connection else { throw .signedOut }
    let mine = life
    do throws(Trouble) {
      return JSON(parsing: try await connection.act(method, path, body: body?.data)) ?? .null
    } catch {
      if error == .signedOut, life == mine { closed() }
      throw error
    }
  }

  // MARK: What is read where it is shown

  /// A graph, of the server or of one app.
  public func graph(_ metric: Metric, _ past: Past, app: String? = nil) async -> Read {
    guard let connection else { return .failed(.signedOut) }
    let mine = life
    var query = ["metric": metric.rawValue, "range": past.rawValue]
    query["of"] = app
    do throws(Trouble) {
      guard let (body, _) = try await connection.read("graph", query, etag: nil),
        let it = Graph(body, at: now)
      else { throw .notUnderstood }
      if life == mine {
        let at = Date(timeIntervalSince1970: Double(now))
        await last.keep(body, for: Self.place(metric, past, app), at: at)
      }
      return .graph(it)
    } catch {
      if case .refused(let no) = error, no.status == 409 { return .none }
      guard life == mine else { return .failed(.signedOut) }
      if error == .signedOut {
        closed()
        return .failed(error)
      }
      return await keptGraph(metric, past, app: app).map(Read.kept) ?? .failed(error)
    }
  }
  /// What was read of it before, at once.
  public func keptGraph(_ metric: Metric, _ past: Past, app: String? = nil) async -> Graph? {
    guard let it = await last.last(Self.place(metric, past, app)) else { return nil }
    return Graph(it.body, at: Int(it.at.timeIntervalSince1970))
  }
  private static func place(_ metric: Metric, _ past: Past, _ app: String?) -> String {
    "graph \(metric.rawValue) \(past.rawValue) \(app ?? "")"
  }
  /// What a graph steps to, each second: nil where it is not known.
  public func reading(_ metric: Metric, app: String? = nil) -> Double? {
    let one = app.flatMap { id in apps.first { $0.id == id } }
    return switch metric {
    case .mem: numbers.memory
    case .cpu: numbers.cpu
    case .heat: numbers.heat
    case .disk: numbers.disk
    case .dns: adguard?.blockedShare.map { $0 * 100 }
    case .amem: one?.memory
    case .acpu: one?.cpu
    case .ping: nil
    }
  }

  /// What goes on and can stand on the Lock Screen.
  public var goings: [Going] {
    everything.map { Going.all($0, now: now, approvals: approvals, ran: ran) } ?? []
  }

  private enum Followed: Hashable {
    case approval(String)
    case window(grant: String, SessionWindow.Kind)

    var path: String {
      switch self {
      case .approval(let id): "approval/" + Address.part(id)
      case .window(let grant, let kind): "feed/\(Address.part(grant))/\(kind.rawValue)"
      }
    }
  }
  /// While a question is shown (`.task { await moi.follow(approval: id) }`): read now and whenever something changed.
  public func follow(approval id: String) async { await follow(.approval(id)) }
  /// While a window is shown: what went on in it is in `ran`, and nil until it was read.
  public func follow(window kind: SessionWindow.Kind, of grant: String) async {
    await follow(.window(grant: grant, kind))
  }
  private func follow(_ it: Followed) async {
    followed[it, default: 0] += 1
    defer {
      followed[it, default: 1] -= 1
      if followed[it] == 0 { followed[it] = nil }
    }
    let mine = life
    if let kept = await last.last(it.path), life == mine { put(kept.body, it, isKept: true) }
    await read(it)
    while !Task.isCancelled { try? await Task.sleep(for: .seconds(3600)) }
  }
  private func readAgain() {
    for it in followed.keys { Task { await read(it) } }
  }
  /// One at a time; what changed while it was read is read after it.
  private func read(_ it: Followed) async {
    guard reading[it] == nil else {
      reading[it] = true
      return
    }
    let mine = life
    repeat {
      reading[it] = false
      guard let connection, life == mine else { break }
      do throws(Trouble) {
        guard let (body, _) = try await connection.read(it.path, etag: nil), life == mine else {
          break
        }
        if put(body, it) { await last.keep(body, for: it.path) }
      } catch {
        guard life == mine else { break }
        if error == .signedOut { closed() }
        if case .refused(let no) = error, no.status == 404, case .approval(let id) = it {
          approvals[id] = Approval(id: id, state: .missing)
        }
      }
    } while reading[it] == true && followed[it] != nil
    reading[it] = nil
  }
  @discardableResult
  private func put(_ body: Data, _ it: Followed, isKept: Bool = false) -> Bool {
    switch it {
    case .approval(let id):
      guard let new = Approval(body), !isKept || approvals[id] == nil else { return false }
      if approvals[id] != new { approvals[id] = new }
    case .window(let grant, let kind):
      let page = SessionWindow.page(grant, kind)
      guard let new = Ran.all(body), !isKept || ran[page] == nil else { return false }
      if ran[page] != new { ran[page] = new }
    }
    return true
  }
}

extension Deed {
  /// Whether what the server says shows that it was done; nil where it can't be seen there.
  func isDone(in it: Everything) -> Bool? {
    let app = about["app"]?.text.flatMap { id in it.apps.first { $0.id == id } }
    let (id, grant) = (about["id"]?.text, about["grant"]?.text)
    switch what {
    case "apps stop": return app.map { $0.state == .stopped }
    case "apps start": return app.map { $0.state == .up }
    case "monitors pause": return app.map { $0.state == .unwatched }
    case "monitors resume": return app.map { $0.state != .unwatched }
    case "updates now": return app.map { $0.next == nil }
    case "monitors mute":
      guard let app, let now = it.now else { return nil }
      return (app.muted(now: now) == .no) == (about["for"] == "off")
    case "answer", "deny": return !it.needs.contains { $0.id == id }
    case "mcp revoke": return !it.sessions.grants.contains { $0.id == grant }
    case "window end":
      return !it.sessions.windows.contains {
        $0.grant == grant && $0.kind.rawValue == about["kind"]?.text
      }
    case "window root":
      return it.sessions.windows.contains { $0.grant == grant && $0.kind == .root }
    case "undo":
      guard let code = about["code"]?.text else { return nil }
      return it.logs?.changes.first { $0.undo == code }.map { $0.undone != nil }
    case "devbox wake": return it.devbox.map { $0.state == .awake }
    case "devbox sleep": return it.devbox.map { $0.state == .asleep }
    case "devbox update": return it.devbox.map { $0.next == nil }
    case "device out": return !it.settings.devices.contains { $0.id == id }
    case "passkey remove": return !it.settings.passkeys.contains { $0.id == id }
    case "token stop": return !it.settings.tokens.contains { $0.id == id }
    default: return nil  // (a restarted app was up before as well)
    }
  }
}
