import Core
import Standards
import SwiftUI

/// Settings: what is this iPhone's, what is the server's, and a page for each that has more to it.
struct SettingsPage: View {
  @Environment(Desk.self) private var desk
  @Environment(\.colorScheme) private var scheme

  var body: some View {
    let s = desk.all.settings
    let link = s.link.flatMap { $0.isOpen(now: desk.now) ? $0 : nil }
    let choices = desk.choices
    Page("Settings", art: .row([Print(.bell, .b), Print(.key, .c), Print(.lock, .a)], height: 110))
    {
      Newer()
      Lead(
        "Connection", "\(desk.all.address?.name ?? ""), \(desk.away ? "not answering" : "live")"
      ) { desk.go(.connection) }
      Lead("Lock", LockSettings.words(desk.lock)) { desk.go(.lock) }
      Row(
        "Night", "Follows your iPhone unless you change it.",
        end: { Toggle2("Night", on: scheme == .dark) { desk.dusk(to: $0) } })
      Row(
        "Sound", "Short, and never over your music.",
        end: { Toggle2("Sound", on: choices.sound) { choices.sound = $0 } })
      Row(
        "Haptics", "What lands, you feel.",
        end: { Toggle2("Haptics", on: choices.haptics) { choices.haptics = $0 } })
      Lead(
        "Notifications",
        choices.ringsDown ? "Something is down, a session asks you" : "A session asks you"
      ) { desk.go(.notifications) }
      Lead(
        "Passcode",
        s.digits == nil ? "Your server has none yet" : "Your server's: change it, passkeys"
      ) { desk.go(.passcode) }
      Lead(
        "Devices",
        s.devices.isEmpty
          ? "Only this iPhone"
          : "This iPhone and \(Core.Say.plural(s.devices.count, "browser", "browsers"))"
      ) { desk.go(.devices) }
      Lead("API tokens", s.tokens.isEmpty ? "None yet" : "\(s.tokens.count) in use") {
        desk.go(.tokens)
      }
      Lead("Apps you let in", whom) { desk.go(.sessions) }
      Lead(
        "Context link",
        link.flatMap(\.until).map { "Open, ends in \(Core.Say.roughly($0 - desk.now))" } ?? "Closed"
      ) { desk.go(.links) }
      Lead("About", "moi \(s.version)") { desk.go(.about) }
    }
  }

  private var whom: String {
    var all: [String] = []
    for grant in desk.all.sessions.grants {
      let name = grant.name.split(separator: ",").first.map(String.init) ?? grant.name
      if !all.contains(name) { all.append(name) }
    }
    guard let last = all.popLast() else { return "Claude and ChatGPT, when you add them" }
    return all.isEmpty ? last : all.joined(separator: ", ") + " and " + last
  }
}

/// A newer version of the app, and the end of this one's signature.
struct Newer: View {
  var body: some View {
    let updates = Updates.shared
    if let newer = updates.newer {
      Says("moi \(newer.version) is ready", newer.notes.joined(separator: "\n")) {
        Two {
          Key("Later", .plain, .wide) { updates.shown() }
          Key("Install", .main, .wide, waits: updates.installing) { updates.install() }
        }
      }
    }
    if let end = updates.runsOut {
      Says(
        "This app runs out on \(end.formatted(.dateTime.day().month(.wide)))",
        "Apple signs it for a while. Renew it, and everything stays."
      ) { Key("Renew", .main, .wide, waits: updates.installing) { updates.install() } }
    }
  }
}

struct ConnectionSettings: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    let moi = desk.all
    Page(
      "Connection",
      sub: desk.away
        ? "Your server isn't answering. It keeps trying."
        : "Live. What changes there shows here within a second or two.",
      art: .one(Print(.tunnel, desk.away ? .ghost : .c, cell: 4.2, fit: 1.05))
    ) {
      Facts([
        ("Address", moi.address?.name),
        ("Token", moi.settings.tokens.first(where: \.isThis).map { $0.starts + "…" } ?? "moi_…"),
        (
          "Last heard",
          moi.oldSince.map { Core.Say.roughly(max(60, desk.now - $0)) + " ago" } ?? "now"
        ),
        ("moi there", moi.settings.version),
      ])
      if desk.away { Key("Try now", .main, .wide) { moi.tryNow() } }
      Key("Connect to another server", .plain, .wide) { desk.disconnects() }
      Foot("Then this iPhone forgets this one: its token, and all it kept.")
    }
  }
}

struct LockSettings: View {
  @Environment(Desk.self) private var desk
  @State private var asksFace = false

  static func words(_ lock: Lock) -> String {
    guard lock.isOn else { return "Off" }
    let when =
      switch lock.after {
      case .atOnce: "at once"
      case .minute: "after a minute"
      case .fiveMinutes: "after five minutes"
      case .hour: "after an hour"
      case .never: "when moi starts"
      }
    return "Asks \(when)" + (lock.usesFace ? ", Face ID first" : "")
  }

  var body: some View {
    let lock = desk.lock
    Page(
      "Lock",
      sub:
        "A passcode of this iPhone's own, chosen here and kept here. It opens with no signal, too."
    ) {
      Row(
        "Lock moi", lock.isOn ? "On" : "Off",
        end: { Toggle2("Lock moi", on: lock.isOn) { desk.chooses($0 ? .lock : .lockOff) } })
      if lock.isOn {
        Card {
          Text("Ask for it").face(15, .semibold)
          Text("When you come back after").face(12.5).foregroundStyle(Ink.quiet)
            .padding(.top, 2).padding(.bottom, 12)
          Choice(
            [
              (Lock.After.atOnce, "At once"), (.minute, "1 min"), (.fiveMinutes, "5 min"),
              (.hour, "1 h"),
            ], Binding(get: { lock.after }, set: { lock.ask($0) }))
        }
        if lock.hasFace {
          Row(
            "Face ID",
            lock.usesFace
              ? "It looks first. The passcode always works."
              : "Then it looks first. The passcode always works.",
            end: { Toggle2("Face ID", on: lock.usesFace) { face($0) } })
        }
        Lead("Change the passcode", "6 to 12 digits") { desk.chooses(.lockAgain) }
      }
      Foot("What is risky asks for your server's passcode each time, whatever stands here.")
    }
  }
  private func face(_ on: Bool) {
    guard !asksFace else { return }
    asksFace = true
    Task {
      _ = await desk.lock.useFace(on, why: "Then moi opens when it sees you.")
      asksFace = false
    }
  }
}

struct PasscodeSettings: View {
  @Environment(Desk.self) private var desk
  @Environment(\.openURL) private var openURL

  var body: some View {
    let s = desk.all.settings
    let has = s.digits != nil
    Page(
      "Passcode",
      sub: has
        ? "Your server's. It opens moi in every browser, and says yes to what is risky here."
        : "Your server has none yet: in a browser a passkey lets you in. What is risky here needs one."
    ) {
      if has {
        Lead("Change it", "6 to 12 digits. It asks for the one you have first.") {
          desk.chooses(.server)
        }
      } else {
        Lead("Choose one in Safari", "6 to 12 digits. Then moi opens on every device.", sign: .out)
        {
          web()
        }
      }
      Heading("Passkeys")
      if s.passkeys.isEmpty { Card { Text("None yet.").face(13.5).foregroundStyle(Ink.quiet) } }
      ForEach(s.passkeys) { key in
        Row(
          key.name, line(key), gone: desk.shows(.remove(passkey: key.id)),
          lead: { SmallPrint(Print(.key, .c)) },
          end: {
            if has || s.passkeys.count > 1 {
              Key("Remove", of: .remove(passkey: key.id)) { desk.remove(key) }
            }
          })
      }
      Key("Add one in Safari", .plain, .wide) { web() }
      Foot(
        "A passkey belongs to your moi's address, so it is made on its page, and opens moi in a browser."
          + (has ? " It is optional: the passcode always works too." : ""))
      Foot(
        (has ? "Forgotten your passcode?" : "No way in any more?")
          + " Run moi app passcode on the server for a new link.")
    }
  }
  private func line(_ key: ServerSettings.Passkey) -> String {
    let used = key.used.map { "used \(Core.Say.ago($0, desk.now))" } ?? "not used yet"
    return key.made.map { "Added \(Core.Say.ago($0, desk.now)), \(used)" } ?? Core.Say.capital(used)
  }
  private func web() {
    if let at = desk.all.address?.origin.appending(path: "settings/passcode") { openURL(at) }
  }
}

struct DevicesSettings: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    let s = desk.all.settings
    Page("Devices") {
      Row(
        "moi on this iPhone", "Here now", lead: { SmallPrint(Print(.phone, .a)) },
        end: { Text("This one").face(13, .semibold).foregroundStyle(Ink.up) })
      ForEach(s.devices) { device in
        Row(
          device.name,
          device.last.map { "Last seen \(Core.Say.ago($0, desk.now))" } ?? "Not seen yet",
          gone: desk.shows(.signOut(device: device.id)),
          lead: { SmallPrint(Print(.computer, .e)) },
          end: { Key("Sign out", of: .signOut(device: device.id)) { desk.signOut(device) } })
      }
      Two {
        Key("Sign out here", .plain, .wide) { desk.signsOutHere() }
        Key("Sign out everywhere", .plain, .wide, off: desk.away) { desk.signOutEverywhere() }
      }
      Foot("Tokens go on working, this iPhone's too. Stop them under API tokens.")
    }
  }
}

struct TokensSettings: View {
  @Environment(Desk.self) private var desk
  @State private var name = ""
  @State private var made: Made?
  private struct Made {
    let name: String
    let address: String
    let token: String
  }

  var body: some View {
    let s = desk.all.settings
    Page(
      "API tokens",
      sub:
        "For another iPhone or a script. Whoever has one can do what you can do in the app. Risky actions still ask for your passcode."
    ) {
      if let made { card(made) }
      if s.tokens.isEmpty { Card { Text("None yet.").face(13.5).foregroundStyle(Ink.quiet) } }
      ForEach(s.tokens) { token in
        Row(
          token.name, line(token), gone: desk.shows(.stop(token: token.id)),
          end: {
            if token.isThis {
              Text("This one").face(13, .semibold).foregroundStyle(Ink.up)
            } else {
              Key("Stop it", of: .stop(token: token.id)) { desk.stop(token) }
            }
          })
      }
      Text("What is the new one for?").face(14, .semibold).padding(.top, 8)
      Field("iPhone app", text: $name, name: "What is the new one for?")
      Key("Make a token", .main, .wide, of: .makeToken(wanted)) { make(wanted) }
    }
    .onChange(of: made != nil) { desk.isSecret = made != nil }
    .onDisappear {
      made = nil
      desk.isSecret = false
    }
  }

  private func card(_ made: Made) -> some View {
    Card {
      Text("For “\(made.name)”").face(15, .semibold)
      Text("Type both into the app once. The token is shown only now.")
        .face(12.5).foregroundStyle(Ink.quiet).padding(.top, 2)
      Text("Address").face(12.5, .semibold).padding(.top, 14).padding(.bottom, 6)
      Held(made.address) { desk.copy(made.address) }
      Text("Token").face(12.5, .semibold).padding(.top, 14).padding(.bottom, 6)
      Held(made.token) { desk.copySecret(made.token) }
    }
    .transition(.scale(scale: 0.9).combined(with: .opacity))
  }
  private func make(_ name: String) {
    Task {
      guard let it = await desk.makeToken(name), let token = it.token else { return }
      let address = it.address ?? desk.all.address?.origin.absoluteString ?? ""
      withAnimation(Move.spring) { made = Made(name: name, address: address, token: token) }
      self.name = ""
      desk.goesToTop()
    }
  }
  private var wanted: String {
    let text = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(60))
    return text.isEmpty ? "iPhone app" : text
  }
  private func line(_ token: ServerSettings.Token) -> String {
    let used = token.last.map { "used \(Core.Say.ago($0, desk.now))" } ?? "never used"
    return token.starts.isEmpty ? Core.Say.capital(used) : "\(token.starts)…, \(used)"
  }
}

struct NotificationsSettings: View {
  @Environment(Desk.self) private var desk
  @Environment(\.openURL) private var openURL
  @State private var silent = ""

  var body: some View {
    let ringer = desk.ringer
    let moi = desk.all
    let rings = ringer.stand == .on
    Page("Notifications") {
      if ringer.stand == .denied {
        Says("Notifications are off for moi", "They are switched on in iOS Settings.") {
          Key("Open iOS Settings", .main, .wide) {
            if let at = URL(string: UIApplication.openNotificationSettingsURLString) { openURL(at) }
          }
        }
      }
      if !silent.isEmpty { Says("It didn't ring", silent) }
      kinds
      if rings || !moi.settings.ringing.isEmpty { Heading("Devices that ring") }
      if rings {
        Row(
          "This iPhone", "through your dashboard", lead: { Lamp(.up) },
          end: { Key("Test", waits: ringer.isTesting, off: desk.away) { test() } })
      }
      ForEach(moi.settings.ringing) { device in
        Row(
          device.name,
          device.last.map { "last push \(Core.Say.when($0, desk.now))" } ?? "no push yet",
          lead: { Lamp(device.rings ? .up : .off) },
          end: {
            Key("Test", of: .test(device: device.id)) {
              desk.test(device: device.id, name: device.name)
            }
          })
      }
      if rings {
        Key("Keep this iPhone quiet", .plain, .wide) { desk.keepsQuiet() }
      } else if ringer.stand == .off {
        Key(
          "Let this iPhone ring", moi.settings.ringing.isEmpty ? .main : .plain, .wide,
          waits: ringer.isAtWork, off: desk.away
        ) { ring() }
      }
      Heading("In the Dynamic Island")
      Row(
        "Live Activities", "A question that waits, a window that is open, an update, a backup",
        end: {
          Toggle2("Live Activities", on: desk.choices.activities) {
            desk.choices.activities = $0
            ringer.activitiesChanged()
          }
        })
    }
    .task { await ringer.looks() }
  }

  @ViewBuilder private var kinds: some View {
    if !desk.all.isForSessionsOnly {
      Row(
        "Something is down",
        desk.ringer.stand == .on
          ? "and when it is up again" : "and when it is up again, once this iPhone rings",
        end: {
          Toggle2("Something is down", on: desk.choices.ringsDown) {
            desk.choices.ringsDown = $0
            Task { await desk.ringer.wantsChanged() }
          }
        })
    }
    Row("A session asks you", "always rings")
    Row("Who gets in", "a new sign-in, five wrong passcodes")
    Row("A window ends", "ten minutes before, and with what was done")
  }
  private func test() {
    Task {
      do throws(Ringer.Silent) {
        try await desk.ringer.test()
        silent = ""
        desk.done("The test is on its way.", "This iPhone rings in a moment.")
      } catch { silent = error.why }
    }
  }
  private func ring() {
    Task {
      do throws(Ringer.Silent) {
        try await desk.ringer.letItRing()
        silent = ""
        Feel.play(.success, .bell)
      } catch { silent = desk.ringer.stand == .denied ? "" : error.why }
    }
  }
}

struct LinkSettings: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    let link = desk.all.settings.link
    let open = link.flatMap { $0.isOpen(now: desk.now) ? $0 : nil }
    Page(
      "Context link",
      sub:
        "Shows a chat what this server is, for an hour, and nothing secret. The address stays the same, and its ending is new each time, so that a chat opens it anew."
    ) {
      if let open, let until = open.until {
        Row(
          "Open for \(left(until - desk.now))", told(open), gone: desk.shows(.end(link: open.id)),
          lead: { SmallPrint(Print(.tunnel, .c)) },
          end: { Key("End it", of: .end(link: open.id)) { desk.endLink(open.id) } })
      } else {
        Row(
          "Closed",
          link?.until.map { "last open until \(Core.Say.when($0, desk.now))" } ?? "not copied yet",
          lead: { SmallPrint(Print(.tunnel, .ghost)) })
      }
      if let link { Held(Broken.at(link.address)).struck(desk.shows(.newAddress)) }
      Key(open == nil ? "Open it and copy" : "Copy it again", .main, .wide, of: .link, sign: .link)
      {
        Task { await desk.link() }
      }
      Foot("Copying it puts today's description there, and starts the hour anew.")
      if link != nil {
        Heading("Given it to somebody by mistake?")
        Says(
          "Make a new address", "The one above never shows anything again, wherever it was pasted."
        ) { Key("New address", .red, of: .newAddress) { desk.newAddress() } }
      }
    }
  }
  private func left(_ s: Int) -> String {
    s < 5400
      ? Core.Say.plural(max(1, (s + 30) / 60), "more minute", "more minutes")
      : Core.Say.roughly(s) + " more"
  }
  private func told(_ link: ServerSettings.ContextLink) -> String {
    let n = link.read
    let read =
      n == 0
      ? "not opened yet" : n == 1 ? "opened once" : n == 2 ? "opened twice" : "opened \(n) times"
    return (link.made.map { "copied at \(Core.Say.clock($0)) · " } ?? "") + read
  }
}

struct AboutSettings: View {
  @Environment(Desk.self) private var desk
  @Environment(\.openURL) private var openURL
  var body: some View {
    let moi = desk.all
    Page(
      "moi",
      sub:
        "Version \(Standards.version) on your iPhone, and \(moi.settings.version) on \(moi.host).",
      art: .one(Print(.tag, .c, cell: 4.4, fit: 1.02))
    ) {
      Lead("The API", "For a script or an app of your own", sign: .out) {
        if let at = moi.address?.url("openapi.json") { openURL(at) }
      }
      Lead("The source", "It opens in Safari", sign: .out) {
        if let at = URL(string: "https://github.com/prabhask5/moi") { openURL(at) }
      }
      Key("Play the opening again", .plain, .wide) { desk.film += 1 }
    }
  }
}

// MARK: Setting up

/// Right after the first connection: whether this iPhone may ring, and the test.
struct RingPage: View {
  @Environment(Desk.self) private var desk
  @State var rang: Bool?
  @State var why: String?
  @State private var rings = 0

  var body: some View {
    if let rang { after(rang) } else { before }
  }

  private func after(_ rang: Bool) -> some View {
    Page(
      rang ? "It rang" : "You are in",
      sub: rang
        ? "This iPhone is set up. E-mails go on as before."
        : "This iPhone is set up, and stays quiet.",
      art: .row([Print(.phone, .a), Print(.key, .b), Print(.bell, .c)], height: 170), bare: true
    ) {
      Row("Connected", desk.all.address?.name ?? "", lead: { Step(.done) })
      Row("Notifications", rang ? "on" : "off on this iPhone", lead: { Step(rang ? .done : .not) })
      Key("Open moi", .main, .wide) { desk.opensHome() }
    }
  }
  private var before: some View {
    Page(
      "Let it ring",
      sub:
        "When something goes down, and when Claude or ChatGPT needs your yes. moi sends one now to try it.",
      art: .one(
        Print(.bell, .a, cell: 5.4, fit: 1), height: 300,
        cue: rings > 0 ? PrintCue(.rings, id: rings) : nil), bare: true
    ) {
      if let why { Says("It didn't ring", why) }
    }
    .dock {
      Key("Allow, and send a test", .main, .wide, waits: desk.ringer.isAtWork) { ring() }
      Key("Not on this iPhone", .plain, .wide, off: desk.ringer.isAtWork) {
        withAnimation(Move.spring) { rang = false }
      }
    }
  }
  private func ring() {
    rings += 1
    Task {
      do throws(Ringer.Silent) {
        try await desk.ringer.letItRing()
        Feel.play(.success, .bell)
        withAnimation(Move.spring) { rang = true }
      } catch {
        let words = error.why
        withAnimation(Move.spring) { why = words }
      }
    }
  }
}

/// Once, after a passcode for the lock was chosen.
struct OfferPage: View {
  @Environment(Desk.self) private var desk
  @State private var asks = false

  var body: some View {
    Page(
      "Open with Face ID?", sub: "Then moi opens when it sees you. Your passcode goes on working.",
      art: .row([Inks.a, .b, .c, .d].map { Print(.key, $0) }, height: 110), bare: true
    ) {
      Drawn(.face).frame(width: 96, height: 96).foregroundStyle(Ink.text)
        .frame(maxWidth: .infinity).padding(.top, 50)
    }
    .dock {
      Two {
        Key("Not now", .plain, .wide, off: asks) { leaves(false) }
        Key("Use Face ID", .main, .wide, waits: asks) {
          asks = true
          Task {
            let went = await desk.lock.useFace(true, why: "Then moi opens when it sees you.")
            asks = false
            leaves(went)
          }
        }
      }
      Text("You can change it in Settings, under Lock.").face(12.5).foregroundStyle(Ink.quiet)
    }
  }
  private func leaves(_ face: Bool) {
    desk.replaces(.lock, all: false)
    if face {
      Feel.play(.success, .open)
      desk.done("moi opens with Face ID.", "Your passcode goes on working.")
    } else {
      desk.done("Locked with a passcode.", "It asks after five minutes away.")
    }
  }
}
