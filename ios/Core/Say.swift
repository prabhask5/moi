import Foundation

/// Times, sizes, shares and the titles that are put together, in the words of the web app. Each is a function of what
/// it is given, for pages, widgets and tests alike. Times are seconds since 1970, said in the phone's own time zone.
public enum Say {
  private static let days = [
    "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
  ]
  private static let months = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
  ]
  /// For what is not known.
  public static let dash = "–"

  // MARK: Times

  private static func parts(_ at: Int, _ zone: TimeZone) -> (Calendar, DateComponents, Date) {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = zone
    let date = Date(timeIntervalSince1970: Double(at))
    let wanted: Set<Calendar.Component> = [.year, .month, .day, .hour, .minute, .weekday]
    return (calendar, calendar.dateComponents(wanted, from: date), date)
  }
  /// How many midnights lie between.
  private static func days(from a: Int, to b: Int, _ zone: TimeZone) -> Int {
    let (calendar, _, from) = parts(a, zone)
    let to = Date(timeIntervalSince1970: Double(b))
    return calendar.dateComponents(
      [.day], from: calendar.startOfDay(for: from), to: calendar.startOfDay(for: to)
    ).day ?? 0
  }

  /// `09:41`
  public static func clock(_ at: Int, zone: TimeZone = .current) -> String {
    let (_, its, _) = parts(at, zone)
    return two(its.hour ?? 0) + ":" + two(its.minute ?? 0)
  }
  /// The day seen from `now`: nothing for today, else `yesterday`, `Tuesday`, `3 Dec`, `3 Dec 2025`.
  public static func dayOf(_ at: Int, _ now: Int, zone: TimeZone = .current) -> String {
    let ago = days(from: at, to: now, zone)
    let (_, its, _) = parts(at, zone)
    switch ago {
    case 0: return ""
    case 1: return "yesterday"
    case -1: return "tomorrow"
    case 2...6: return days[((its.weekday ?? 1) - 1) % 7]
    default:
      let date = "\(its.day ?? 1) \(months[((its.month ?? 1) - 1) % 12])"
      return ago > 300 ? "\(date) \(its.year ?? 0)" : date
    }
  }
  /// `09:41` today, else its day.
  public static func when(_ at: Int, _ now: Int, zone: TimeZone = .current) -> String {
    let it = dayOf(at, now, zone: zone)
    return it.isEmpty ? clock(at, zone: zone) : it
  }
  /// `today, 03:30`
  public static func dayAndClock(_ at: Int, _ now: Int, zone: TimeZone = .current) -> String {
    let it = dayOf(at, now, zone: zone)
    return (it.isEmpty ? "today" : it) + ", " + clock(at, zone: zone)
  }
  /// What is to come: `today, 05:30`, `on Sunday, 05:30`.
  public static func soon(_ at: Int, _ now: Int, zone: TimeZone = .current) -> String {
    let ahead = days(from: now, to: at, zone)
    if ahead < 2 { return dayAndClock(at, now, zone: zone) }
    let (_, its, _) = parts(at, zone)
    let name = ahead < 7 ? days[((its.weekday ?? 1) - 1) % 7] : dayOf(at, now, zone: zone)
    return "on \(name), \(clock(at, zone: zone))"
  }
  /// `24 DEC · 09:41`, as a stamp has it.
  public static func stamped(_ at: Int, zone: TimeZone = .current) -> String {
    let (_, its, _) = parts(at, zone)
    let month = months[((its.month ?? 1) - 1) % 12].uppercased()
    return "\(its.day ?? 1) \(month) · \(clock(at, zone: zone))"
  }
  /// How long, in full: `58 min`, `3 h 12 min`, `6 days`.
  public static func span(_ seconds: Int) -> String {
    (3600..<86_400).contains(seconds) && seconds % 3600 >= 60
      ? "\(seconds / 3600) h \(seconds % 3600 / 60) min" : roughly(seconds)
  }
  /// The same in one unit: `3 h`.
  public static func roughly(_ seconds: Int) -> String {
    let s = max(seconds, 0)
    if s < 60 { return "\(s) s" }
    if s < 3600 { return "\(s / 60) min" }
    if s < 86_400 { return "\(s / 3600) h" }
    return plural(s / 86_400, "day", "days")
  }
  /// `just now`, `4 minutes ago`, else when.
  public static func ago(_ at: Int, _ now: Int, zone: TimeZone = .current) -> String {
    let s = now - at
    if s < 90 { return "just now" }
    if s < 3600 { return plural(s / 60, "minute", "minutes") + " ago" }
    return when(at, now, zone: zone)
  }

  // MARK: Numbers

  /// `1,210`
  public static func count(_ n: Int?) -> String {
    guard let n else { return dash }
    let digits = String(n.magnitude)
    var out = n < 0 ? "-" : ""
    for (i, digit) in digits.enumerated() {
      if i > 0, (digits.count - i) % 3 == 0 { out.append(",") }
      out.append(digit)
    }
    return out
  }
  /// `1 change`, `2 changes`
  public static func plural(_ n: Int, _ one: String, _ many: String) -> String {
    "\(count(n)) \(n == 1 ? one : many)"
  }
  /// `7.9`, `12.0`
  public static func fixed(_ n: Double?, _ digits: Int = 1) -> String {
    guard let n, n.isFinite else { return dash }
    return String(format: "%.\(digits)f", n)
  }
  /// `210 MB`, `1.2 GB`
  public static func size(_ bytes: Double?) -> String {
    guard let bytes, bytes.isFinite else { return dash }
    let units = ["B", "KB", "MB", "GB", "TB"]
    var (n, i) = (max(bytes, 0), 0)
    while n >= 999.5, i < 4 {
      n /= 1000
      i += 1
    }
    if n >= 10 || i < 2 { return "\(fixed(n, 0)) \(units[i])" }
    let text = fixed(n)
    return "\(text.hasSuffix(".0") ? String(text.dropLast(2)) : text) \(units[i])"
  }
  /// `31 of 84 MB`, `500 MB of 4 TB`
  public static func sizes(_ a: Double?, _ b: Double?) -> String {
    let (one, all) = (size(a), size(b))
    let parts = one.split(separator: " ")
    let same = parts.count == 2 && (a == 0 || all.hasSuffix(" " + parts[1]))
    return (same ? String(parts[0]) : one) + " of " + all
  }
  /// `99.8 %`; what was not all of the time is never 100 %.
  public static func share(_ part: Double?, _ digits: Int = 1) -> String {
    guard let part, part.isFinite else { return dash }
    var text = fixed(part * 100, digits)
    if part < 1, Double(text) == 100 { text = fixed(100 - pow(10, -Double(digits)), digits) }
    let zeros = "." + String(repeating: "0", count: digits)
    return (digits > 0 && text.hasSuffix(zeros) ? String(text.dropLast(zeros.count)) : text) + " %"
  }
  public static func capital(_ text: String) -> String {
    text.prefix(1).uppercased() + text.dropFirst()
  }
  private static func two(_ n: Int) -> String { n < 10 ? "0\(n)" : "\(n)" }

  // MARK: Titles

  /// `3 things need you`
  public static func needs(_ n: Int) -> String {
    n == 0 ? "Nothing needs you" : n == 1 ? "1 thing needs you" : "\(count(n)) things need you"
  }
  /// Down, or on its way back from it.
  private static func wasDown(_ app: ServerApp) -> Bool {
    app.state == .down || (app.work != nil && app.since != nil)
  }
  /// Nobody can open it, or nobody looks, or it starts for the first time.
  private static func isOff(_ app: ServerApp) -> Bool {
    app.state == .stopped || app.state == .unwatched || (app.state == .starting && !wasDown(app))
  }
  /// Under it: `One app is down. The rest is well.`
  public static func well(_ apps: [ServerApp]) -> String {
    let down = apps.count(where: wasDown)
    if down == 0 { return "The server is well." }
    return (down == 1 ? "One app is" : "\(down) apps are") + " down. The rest is well."
  }
  public static func appsTitle(_ apps: [ServerApp]) -> String {
    let all = apps.count
    let down = apps.count(where: wasDown)
    let off = apps.count { isOff($0) }
    if all == 0 { return "No app has a name yet" }
    if all == 1, off == 0 { return down == 1 ? "It is down" : "It is up" }
    if down > 0 { return "\(down) of \(all) \(down == 1 ? "is" : "are") down" }
    if off > 0 { return "\(all - off) of \(all) \(all - off == 1 ? "is" : "are") up" }
    return "All \(all) are up"
  }
  /// Under it: `Radio is stopped. 2 updates are ready`.
  public static func appsNote(_ apps: [ServerApp]) -> String {
    if apps.isEmpty { return "Give one a name, and it is here." }
    var out = ""
    if !apps.contains(where: wasDown) {
      let off = apps.filter { isOff($0) }
      let words = { (state: ServerApp.State) in
        state == .stopped ? "stopped" : state == .starting ? "starting" : "not watched"
      }
      if off.count == 1 {
        out = "\(off[0].name) is \(words(off[0].state)). "
      } else if off.count > 1 {
        let parts = [ServerApp.State.stopped, .starting, .unwatched].map { state in
          (off.count { $0.state == state }, words(state))
        }
        out =
          parts.filter { $0.0 > 0 }.map { "\($0.0) \($0.0 == 1 ? "is" : "are") \($0.1)" }
          .joined(separator: ", ") + ". "
      }
    }
    let new = apps.count { $0.hasUpdate }
    if new == 0 { return out + "Everything is up to date" }
    return out + (new == 1 ? "1 update is ready" : "\(new) updates are ready")
  }
  /// `Muted for 1 hour.`, or nil while it rings.
  public static func muted(_ app: ServerApp, _ now: Int) -> String? {
    switch app.muted(now: now) {
    case .no: nil
    case .untilItIsUp: "Muted until it is up."
    // (the hour that was just asked for is an hour, and not 59 minutes)
    case .until(let at) where (3540..<7200).contains(at - now): "Muted for 1 hour."
    case .until(let at): "Muted for \(roughly(at - now))."
    }
  }
  /// What stands under an app's name; nil where its memory and processor do.
  public static func line(_ app: ServerApp, zone: TimeZone = .current) -> String? {
    switch app.state {
    case .down:
      var why = app.why ?? "It does not answer"
      while why.hasSuffix(".") { why.removeLast() }
      return why + (app.since.map { " since \(clock($0, zone: zone))." } ?? ".")
    case .stopped: return "You stopped it. Nobody can open it."
    default:
      guard app.hasUpdate, let next = app.next else { return nil }
      return "\(next) is ready" + (app.version.map { ", you have \($0)." } ?? ".")
    }
  }
  /// What is wrong with the server, each in a few words.
  public static func wrongs(_ it: Everything) -> [String] {
    var out: [String] = []
    // a check of what has its own words already says nothing more
    var said: Set<String> = []
    if it.backups?.failed != nil { said.insert("Backup") }
    if it.adguard?.wrong != nil { said.insert("AdGuard DNS") }
    if it.devbox?.state == .down { said.insert("Devbox") }
    let pages = [it.metrics?.checks, it.backups?.checks, it.adguard?.checks, it.devbox?.checks]
    for check in pages.compactMap({ $0 }).joined()
    where check.state == .down && !said.contains(check.name) {
      out.append("A check fails")
    }
    if it.backups?.failed != nil { out.append("The last backup failed") }
    let refused = it.secrets?.count { $0.isRefused && !$0.isMissing } ?? 0
    if refused > 0 { out.append(refused == 1 ? "One secret is refused" : "Secrets are refused") }
    if it.secrets?.contains(where: \.isMissing) == true { out.append("A secret is missing") }
    if it.adguard?.wrong != nil { out.append("AdGuard is set up wrong") }
    if it.devbox?.state == .down { out.append("devbox doesn't answer") }
    return out
  }
  public static func serverTitle(_ it: Everything) -> String {
    let all = wrongs(it)
    if all.isEmpty { return "The server is well" }
    return all.count == 1 ? all[0] : "\(all.count) things are wrong"
  }
  /// `Up 41 days. moi looked 20 s ago.`
  public static func serverNote(_ it: Everything, _ now: Int) -> String {
    let up = it.upSince.map { "Up \(roughly(now - $0))." }
    let looked = it.looked.map { "moi looked \(roughly(now - $0)) ago." }
    return [up, looked].compactMap { $0 }.joined(separator: " ")
  }
  public static func title(_ it: SessionWindow) -> String {
    it.name + (it.kind == .root ? " has root" : " writes without asking")
  }
  /// At the top of every page: `root is on`, `writes · 3 h`.
  public static func chip(_ windows: [SessionWindow], _ now: Int) -> String? {
    let open = windows.filter { $0.until > now }
    if open.contains(where: { $0.kind == .root }) { return "root is on" }
    return open.map(\.until).max().map { "writes · \(roughly($0 - now))" }
  }

  // MARK: What can go wrong

  public static let older = "This moi is older. Update it, or do this in its web app."
  public static let doesNotFit = "This app and your moi don't fit. Update both."
  /// `Too many tries. Again in 28 seconds.`
  public static func tooMany(_ seconds: Int) -> String {
    let s = max(seconds, 1)
    let left: String
    if s < 60 {
      left = plural(s, "second", "seconds")
    } else if s < 3600 {
      left = plural((s + 59) / 60, "minute", "minutes")
    } else {
      left = plural((s + 3599) / 3600, "hour", "hours")
    }
    return "Too many tries. Again in \(left)."
  }
}
