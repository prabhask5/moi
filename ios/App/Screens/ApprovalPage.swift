import Core
import SwiftUI

/// What a session asks. Every state of it is one page: the same prints stay, and change.
struct ApprovalPage: View {
  let id: String
  @Environment(Desk.self) private var desk
  @State private var hours = 0
  @State private var denies = isStep("questions-say-why-if-you-like")
  @State private var reason = ""
  @State private var typed: [String: String] = [:]
  @State private var misses = false
  /// What was answered here: the page shows it from the moment the server took it, and the stamp falls on it.
  @State private var given: Approval.State?
  /// The mark is not there before the stamp is on its way to it.
  @State private var bare = false
  /// How often the stamp had landed before this was answered: only what came since presses the prints.
  @State private var before = 0

  var body: some View {
    Group {
      if let it {
        page(it)
      } else {
        reading
      }
    }
    .givesWay(to: desk.stamp)
    .onDisappear { desk.stamp.gone() }
    .task(id: id) { await desk.moi.follow(approval: id) }
  }

  private var it: Approval? {
    var it = desk.moi.approvals[id]
    if let given, it?.state == .waits {
      it?.state = given
      if given == .denied { it?.reason = reason.isEmpty ? nil : reason }
    }
    return it
  }

  /// What of it stands there. What changes within one of them moves by itself.
  private enum Part {
    case plan, denying, wanting, applied, denied, failed, expired, ended, missing
  }
  private func part(_ it: Approval) -> Part {
    switch it.state {
    case .waits: denies ? .denying : it.secrets.isEmpty ? .plan : .wanting
    case .applying, .done: .applied
    case .denied: .denied
    case .failed: .failed
    case .expired: .expired
    case .ended: .ended
    case .missing: .missing
    }
  }

  /// One page for all of it: the prints stay where they are, and what is under them gives way to what comes.
  private func page(_ it: Approval) -> some View {
    let part = part(it)
    return Page(
      title(it, part), sub: sub(it, part), art: art(it, part),
      back: part == .denying ? { turns(denies: false) } : nil
    ) {
      VStack(alignment: .leading, spacing: 12) { under(it, part) }
        .id(part)
        .transition(.opacity)
    }
    .dock(it.state == .waits) { keys(it, part) }
    .animation(Move.spring, value: part)
    .onChange(of: it.state) {
      if it.state == .done { Feel.play(.success, .up) }
    }
  }

  private func title(_ it: Approval, _ part: Part) -> String? {
    switch part {
    case .plan: it.moved == nil ? it.asks : "The server changed, so here is the new plan"
    case .denying: it.asks
    case .wanting: it.secrets[0].title
    case .applied, .denied: nil  // the mark stands there
    case .failed: "It stopped half way"
    case .expired: "This one ran out"
    case .ended: "This session has ended"
    case .missing: "moi has no such question"
    }
  }
  private func sub(_ it: Approval, _ part: Part) -> String? {
    switch part {
    case .plan: return it.moved ?? about(it)
    case .denying: return about(it)
    case .wanting:
      return "\(it.who) is running moi \(it.command), which needs one. "
        + "\(Say.whom(it.who)) never sees it."
    case .applied, .denied: return nil
    case .failed: return it.whyFailed
    case .expired:
      let lasts = it.lasts.map { $0 == 3600 ? "an hour" : Say.span($0) } ?? "its time"
      return "Nobody answered within \(lasts), so nothing changed. "
        + "\(it.who) was told, and can ask again."
    case .ended: return "\(it.who) can no longer use moi, so there is nothing to answer."
    case .missing: return "It may be older than what moi keeps."
    }
  }
  private func art(_ it: Approval, _ part: Part) -> Art {
    switch part {
    case .wanting: .one(Print(.envelope, .h, cell: 4.8, fit: 1.05), height: 190)
    case .denied: art(it, ghost: 0.35)
    case .expired, .ended: art(it, ghost: 0.5)
    case .missing: .row((0..<3).map { _ in Print(.sign, .ghost, thin: 0.5) })
    case .plan, .denying, .applied, .failed: art(it)
    }
  }
  @ViewBuilder private func under(_ it: Approval, _ part: Part) -> some View {
    switch part {
    case .plan: plan(it)
    case .denying:
      Heading("Say why, if you like")
      Field("", text: $reason, lines: 3, name: "Your reason")
      Foot("\(Say.whom(it.who)) is told, word for word.")
    case .wanting: wanted(it)
    case .applied: applied(it)
    case .denied: denied(it)
    case .failed: failed(it)
    case .expired: expired(it)
    case .ended, .missing: EmptyView()
    }
  }
  @ViewBuilder private func keys(_ it: Approval, _ part: Part) -> some View {
    switch part {
    case .denying:
      HStack(spacing: 10) {
        Key("Back", .plain, .wide) { turns(denies: false) }.frame(maxWidth: 124)
        Key("Deny it", .main, .wide, of: .deny(id)) { Task { await deny(it) } }
      }
    case .wanting:
      HStack(spacing: 10) {
        Key("Not now", .plain, .wide) { turns(denies: true) }.frame(maxWidth: 124)
        Key("Save and approve", .main, .wide, of: .approve(it)) { Task { await approve(it) } }
      }
    default:
      if canWrite(it) {
        VStack(alignment: .leading, spacing: 9) {
          Text("And then let it write without asking?").face(13.5, .semibold).padding(.leading, 6)
          Choice([(0, "No"), (1, "1 h"), (4, "4 h"), (12, "12 h")], $hours)
        }
      }
      HStack(spacing: 10) {
        Key("Deny", .plain, .wide, of: .deny(id)) { turns(denies: true) }.frame(maxWidth: 124)
        Key(
          it.moved == nil ? "Approve" : "Approve the new plan", .main, .wide, of: .approve(it)
        ) { Task { await approve(it) } }
      }
    }
  }

  private var reading: some View {
    Page("", art: .row((0..<3).map { _ in Print(.sign, .ghost, waits: true) })) {
      Shape2([32, 16, 62, 62, 62])
    }
  }

  // MARK: it waits

  @ViewBuilder private func plan(_ it: Approval) -> some View {
    left(it)
    wants(it)
    answered(it)
    if it.moved == nil { Foot(waits(it)) }
  }

  private func waits(_ it: Approval) -> String {
    (it.isRoot ? it.limit.map { "It is stopped after \($0). " } ?? "" : "")
      + (it.why.map { "It waits because \(Say.inside($0)). " } ?? "")
      + (it.canUndo ? "Each change can be undone." : "It can't be undone.")
  }

  private func turns(denies now: Bool) { withAnimation(Move.spring) { denies = now } }

  @ViewBuilder private func wanted(_ it: Approval) -> some View {
    ForEach(it.secrets) { s in
      Typed(
        label: s.label, permissions: s.permissions, link: s.link,
        text: Binding(get: { typed[s.name] ?? "" }, set: { typed[s.name] = $0 }),
        says: misses && isBare(s.name) ? "Type or paste it first." : nil)
    }
    Foot(
      "It goes straight into moi's secrets. moi tries it, then carries on: "
        + Say.plural(planned(it), "change", "changes") + (it.place.map { ", \($0)" } ?? "") + ".")
  }

  private func isBare(_ name: String) -> Bool {
    (typed[name] ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
  }
  private func planned(_ it: Approval) -> Int { it.changes.filter { !$0.isDropped }.count }

  // MARK: it is answered

  @ViewBuilder private func applied(_ it: Approval) -> some View {
    let n = it.changes.count
    let made = it.changes.filter(\.isMade).count
    let done = it.state == .done
    theMark(.approved, "\(Say.stamped(it.answeredAt ?? desk.now)) · MOI")
    Headline(
      done ? "Done" : made < n ? "Applying \(made + 1) of \(n)" : "Applied",
      done
        ? (it.did ?? "It is made") + (n > 0 ? ": \(Say.plural(n, "change", "changes"))" : "")
          + (it.took.map { ", in \($0) s" } ?? "") + ". \(it.who) was told."
        : "You can close this. The chat is told when it ends.")
    ForEach(Array(it.changes.enumerated()), id: \.element.id) { i, c in
      Row(c.what, c.note) {
        Step(c.isMade || done ? .done : i == made ? .runs : .not)
      } end: {
        if done, let code = c.undo { Mono(code).foregroundStyle(Ink.quiet) }
      }
    }
    if done, it.changes.contains(where: { $0.undo != nil }) {
      Foot("Undo any of them in Logs.")
    }
  }

  @ViewBuilder private func denied(_ it: Approval) -> some View {
    theMark(.denied, Say.stamped(it.answeredAt ?? desk.now))
    Headline(
      "Nothing changed", "\(it.who) was told\(it.reason == nil ? "." : ", with your reason:")")
    if let reason = it.reason {
      Card(inside: 17) { Text(reason).face(19, .medium, .serif).italic() }
    }
  }

  @ViewBuilder private func failed(_ it: Approval) -> some View {
    ForEach(it.changes) { c in
      Row(c.what, c.note) {
        Step(c.isMade ? .done : c.hasFailed ? .failed : .not)
      } end: {
        if c.isMade, let code = c.undo { Mono(code).foregroundStyle(Ink.quiet) }
      }
    }
    Foot("\(it.who) was told. What was made can be undone in Logs.")
  }

  @ViewBuilder private func expired(_ it: Approval) -> some View {
    TimeLeftLine(share: 0, "0 min left", it.until.map { "ended at \(Say.clock($0))" } ?? "")
    Heading("What it wanted")
    VStack(spacing: 12) {
      ForEach(it.changes) { c in Row(c.what, c.note, lead: { Step(.not) }) }
    }
    .opacity(0.6)
  }

  // MARK: parts

  /// White while it is planned, in its inks when it is made, dots when it won't be.
  private func art(_ it: Approval, ghost: Double? = nil) -> Art {
    let all: [Approval.Change?] = it.changes.isEmpty ? [nil] : it.changes
    let proof: [Inks] = [.pa, .pb, .pc]
    let full: [Inks] = [.a, .e, .c]
    let many = all.count > 4
    let prints = all.enumerated().map { i, c -> Print in
      var print = Print(c?.icon ?? "match", cell: many ? 2.3 : nil)
      if let ghost {
        (print.inks, print.thin) = (.ghost, ghost)
      } else if c?.isDropped == true {
        (print.inks, print.thin) = (.ghost, 0.5)
      } else if it.state == .done || c?.isMade == true {
        print.inks = full[i % 3]
      } else {
        print.inks = it.state == .failed ? .ghost : proof[i % 3]
      }
      return print
    }
    let landed = desk.stamp.landed
    let cue = given != nil && landed > before ? PrintCue(.pressed, id: landed) : nil
    let tall = [.applying, .done, .failed, .denied].contains(it.state)
    return many ? .crowd(prints, cue: cue) : .row(prints, height: tall ? 170 : 130, cue: cue)
  }

  private func about(_ it: Approval) -> String {
    "Asked by \(it.who)" + (it.at.map { " at \(Say.clock($0))" } ?? "")
  }

  @ViewBuilder private func left(_ it: Approval) -> some View {
    if let until = it.until {
      let s = until - desk.now
      TimeLeftLine(
        share: Double(s) / Double(max(it.lasts ?? 3600, 1)),
        "\(s >= 3600 ? Say.span(s) : Say.roughly(s)) left to answer", "then nothing happens")
    }
  }

  @ViewBuilder private func wants(_ it: Approval) -> some View {
    if it.isRoot {
      Heading("The command, whole")
      Card { Mono(it.command, size: 13).textSelection(.enabled) }
    } else {
      Heading(it.moved == nil ? "What changes" : "What changes now")
      ForEach(it.changes.filter { !$0.isDropped }) { c in Row(c.what, c.note, lead: { Step(.not) })
      }
      let dropped = it.changes.filter(\.isDropped)
      if !dropped.isEmpty {
        VStack(spacing: 12) {
          ForEach(dropped) { c in Row(c.what, c.note, gone: true, lead: { Step(.done) }) }
        }
        .opacity(0.6)
      }
    }
  }

  @ViewBuilder private func answered(_ it: Approval) -> some View {
    let given = it.answers.filter(\.wasGiven)
    if !given.isEmpty {
      Heading("What \(Say.whom(it.who)) answered")
      ForEach(given, id: \.self) { Row($0.question, "“\($0.answer)”") }
    }
  }

  private func canWrite(_ it: Approval) -> Bool {
    Self.offers(it, writes: desk.all.sessions.windows.filter { $0.kind == .write }.map(\.name))
  }
  /// Whether hours can be given with the yes. `writes`: who writes without asking already, and needs none.
  static func offers(_ it: Approval, writes: [String]) -> Bool {
    it.canWrite && it.moved == nil && it.secrets.isEmpty && !writes.contains(it.who)
  }
  /// Only what can be seen is given: a choice that went away with its question counts for nothing.
  static func hours(_ chosen: Int, for it: Approval, writes: [String]) -> Int {
    offers(it, writes: writes) ? chosen : 0
  }

  private func theMark(_ kind: StampMark.Kind, _ line: String) -> some View {
    StampMark(kind, line: line, stamp: given == nil ? nil : desk.stamp)
      .opacity(bare ? 0 : 1)
      .frame(maxWidth: .infinity)
      .padding(.top, 8).padding(.bottom, 14)
  }

  // MARK: what is answered

  private func approve(_ it: Approval) async {
    misses = true
    guard it.secrets.allSatisfy({ !isBare($0.name) }) else { return Feel.play(.error, .no) }
    let n = planned(it)
    let hours = Self.hours(
      self.hours, for: it,
      writes: desk.all.sessions.windows.filter { $0.kind == .write }.map(\.name))
    let line =
      "\(it.who) asked: \(n > 0 ? Say.plural(n, "change", "changes") : "one command, as root")"
      + (hours > 0
        ? ", then to write without asking for \(Say.plural(hours, "hour", "hours"))" : "")
      + "."
    let stamp = desk.stamp
    before = stamp.landed
    stamp.hangs()
    guard
      let how = await desk.prove(
        "Approve it?", line, stay: "Not yet", digits: { stamp.digits = $0 },
        wrong: { stamp.wrong() },
        accepted: {
          bare = true
          answers(.applying)
          typed = [:]
          Task {
            await falls(dry: false)
            try? await Task.sleep(for: .milliseconds(800))
            if desk.top.place == .approval(id), desk.moi.approvals[id]?.state != .done {
              desk.isle.say(
                Isle.News(
                  key: "applying", mark: .print(Print(.pencil, .d)), title: "Applying",
                  words: "You can close this.", stays: 2.6))
            }
          }
        }, .approve(it, hours: hours, secrets: typed))
    else { return stamp.goes() }
    if case .done = how { return }
    // the server refuses after all: the plan stands there again, and the sentence says why
    given = nil
    bare = false
    stamp.goes()
    desk.says(how)
  }

  private func deny(_ it: Approval) async {
    bare = true
    before = desk.stamp.landed
    guard await desk.deny(it, reason: reason) else {
      bare = false
      return
    }
    answers(.denied)
    await falls(dry: true)
  }

  /// The page is at its top, and has room for the mark.
  private func answers(_ state: Approval.State) {
    desk.toTop += 1
    withAnimation(Move.spring) {
      given = state
      denies = false
    }
  }

  private func falls(dry: Bool) async {
    let stamp = desk.stamp
    let way = Task { await stamp.falls(dry: dry) }
    await Task.yield()
    bare = false
    await way.value
  }
}

/// A page's title and its line, where something stands above them.
private struct Headline: View {
  let title: String, line: String
  init(_ title: String, _ line: String) { (self.title, self.line) = (title, line) }
  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Text(Broken.at(title)).face(31, .semibold, .serif, most: 1.3).tracking(-0.2).slipped()
        .contentTransition(.numericText())
        .accessibilityAddTraits(.isHeader)
      Text(Broken.at(line)).face(13.5).foregroundStyle(Ink.quiet)
    }
    .fixedSize(horizontal: false, vertical: true)
    .padding(.bottom, 4)
  }
}

/// Time left: two words over a line of dots, of which the one that goes is pink.
struct TimeLeftLine: View {
  let share: Double
  let a: String, b: String
  init(share: Double, _ a: String, _ b: String = "") {
    (self.share, self.a, self.b) = (share, a, b)
  }
  var body: some View {
    VStack(spacing: 7) {
      HStack {
        Text(a).fontWeight(.semibold).monospacedDigit()
        Spacer(minLength: 8)
        Text(b).foregroundStyle(Ink.quiet)
      }
      .face(12.5)
      TimeLeftDots(min(1, max(0, share)))
    }
    .padding(.bottom, 4)
    .accessibilityElement(children: .combine)
  }
}

/// A secret that is typed: on its own page, and in a question that needs one.
struct Typed: View {
  let label: String
  let permissions: String
  let link: String?
  @Binding var text: String
  var says: String?
  var done: () -> Void = {}
  @Environment(\.openURL) private var openURL

  var body: some View {
    Card {
      Text(label).face(15, .semibold)
      if !permissions.isEmpty {
        Text(permissions).face(12.5).foregroundStyle(Ink.quiet).padding(.top, 2)
      }
      Field("", text: $text, secret: true, mono: true, says: says, name: label, done: done)
        .padding(.top, 12)
      if let link, let url = URL(string: link), url.scheme == "https" {
        Key("Make one with these filled in", .plain, .wide) { openURL(url) }.padding(.top, 12)
      }
    }
  }
}
