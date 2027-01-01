import Foundation
import Wire

// The server as it says it is (`GET /state`), as the app shows it. Times are seconds since 1970 by the server's own
// clock: count with `Moi.now`. What a server has not and what is not known is nil, and is shown as a dash, never as a
// zero. A word this version does not know is no reason to show nothing: it becomes the plainest there is.

/// A picture and its inks, by the names they have on the server.
public struct Sign: Hashable, Sendable, Codable {
  public let picture: String
  public let inks: String
  public init(_ picture: String, _ inks: String) {
    self.picture = picture
    self.inks = inks
  }
}

/// Something that needs the owner.
public struct Need: Identifiable, Hashable, Sendable {
  public enum Kind: Hashable, Sendable {
    /// A session asks. Opens `/approve/<id>`.
    case approval(who: String, until: Int?)
    case down(app: String, since: Int?, why: String?)
    /// A note, and the command that helps (typed in Terminal, not sent) or the page that says more.
    case wrong(note: String, command: String?, page: String?)
    /// moi's own question, with the words of its two buttons.
    case asks(note: String, yes: String, no: String)
  }
  public let id: String
  public let title: String
  /// The picture's name, where the server names one.
  public let icon: String?
  /// What stands over the passcode: "Remove the old job".
  public let question: String?
  public let kind: Kind
}

public struct ServerApp: Identifiable, Hashable, Sendable {
  public enum State: String, Sendable, Codable {
    case up, down, starting, updating, stopped, unwatched
  }
  public enum Who: String, Sendable { case you, anyone, home }
  public enum Muted: Hashable, Sendable {
    case no, untilItIsUp
    case until(Int)
  }
  public struct Work: Hashable, Sendable {
    public let step: String
    /// 0 to 1.
    public let done: Double
  }
  public let id: String
  public var name: String
  public var inks: String
  public var address: String
  public var home: String?
  public var who: Who
  public var state: State
  public var since: Int?
  public var why: String?
  /// What became of its container; a server of today rarely says it.
  public var downNote: String?
  /// Who is cut off by a restart, where the server knows.
  public var busyWords: String?
  public var version: String?
  /// What can be had instead of `version`.
  public var next: String?
  public var canUpdate: Bool
  /// Who gave it its name.
  public var by: String?
  /// 0: it runs in devbox or on the server itself, and there is no Restart, Stop or Start.
  public var containers: Int
  /// 24 hours, the oldest first: up, down at some moment, or nil where nobody looked.
  public var day: [Bool?]
  public var up24: Double?
  public var up30: Double?
  public var upSince: Int?
  public var hasMonitor: Bool
  public var mutedUntil: Int?
  /// Gigabytes.
  public var memory: Double?
  /// Percent of all cores.
  public var cpu: Double?
  public var backedUp: Int?
  /// The graphs that it has none of.
  public var without: Set<Metric>
  public var work: Work?

  public func muted(now: Int) -> Muted {
    guard let mutedUntil else { return .no }
    if mutedUntil == 0 { return .untilItIsUp }
    return mutedUntil > now ? .until(mutedUntil) : .no
  }
  public var isAtWork: Bool { work != nil || state == .starting || state == .updating }
  public var hasUpdate: Bool { next != nil && canUpdate }
}

/// Something that happened.
public struct Happened: Identifiable, Hashable, Sendable {
  public let sign: Sign
  public let what: String
  public let at: Int
  public let note: String?
  public var id: String { "\(at) \(what)" }
}

public struct Boot: Hashable, Sendable {
  public let at: Int
  /// Nothing rings before.
  public let quietUntil: Int
  /// When all were back.
  public let done: Int?
}

/// What the machine does now, each second.
public struct Numbers: Hashable, Sendable {
  /// Gigabytes.
  public var memory: Double?
  public var memoryMax: Double?
  /// Percent of all cores.
  public var cpu: Double?
  public var cores: Int?
  /// °C.
  public var heat: Double?
  /// Megabytes a second.
  public var disk: Double?
  public var swap: Double?
  public var swapMax: Double?
}

// MARK: Sessions

/// What a session may do. Each may what those before it may.
public enum Level: String, Sendable, CaseIterable, Comparable {
  case read, plan, write, exec
  private var rank: Int {
    switch self {
    case .read: 0
    case .plan: 1
    case .write: 2
    case .exec: 3
    }
  }
  public static func < (a: Level, b: Level) -> Bool { a.rank < b.rank }
}

public struct Grant: Identifiable, Hashable, Sendable {
  public let id: String
  public let name: String
  public let level: Level
  public let until: Int
}

/// A while in which a session asks nobody.
public struct SessionWindow: Identifiable, Hashable, Sendable {
  public enum Kind: String, Sendable { case write, root }
  /// The server's own id of it, where it says one.
  public let id: String
  public let grant: String
  public let kind: Kind
  public let name: String
  public let from: Int?
  public let until: Int
  public let changes: Int
  public let why: String?
  /// `/mcp-sessions/<grant>/writes` or `/root`.
  public var page: String { Self.page(grant, kind) }
  public static func page(_ grant: String, _ kind: Kind) -> String {
    "/mcp-sessions/\(grant)/\(kind == .root ? "root" : "writes")"
  }
}

public struct Call: Identifiable, Hashable, Sendable {
  public let id: String
  public let sign: Sign
  public let command: String
  public let at: Int
  public let who: String
  public let note: String?
}

/// A chat that asks to be let in. No server of today says so: then there is none, and the browser's page answers it.
public struct Adding: Hashable, Sendable {
  public let app: String
  public let name: String
  public let device: String?
}

public struct Sessions: Hashable, Sendable {
  public var address: String?
  public var grants: [Grant] = []
  public var windows: [SessionWindow] = []
  public var calls: [Call] = []
  public var adding: Adding?
}

/// One line of what went on in a window.
public struct Ran: Identifiable, Hashable, Sendable {
  public let id: String
  public let sign: Sign
  public let command: String
  public let at: Int
  public let exit: Int
  public let isRunning: Bool
  public let note: String?
  /// The code that takes it back.
  public let undo: String?
}

// MARK: The server's pages

public struct Check: Identifiable, Hashable, Sendable {
  public enum State: String, Sendable { case up, down, off }
  public let name: String
  public let says: String
  public let state: State
  /// The share of the last day, 0 to 1.
  public let up: Double?
  public let why: String?
  /// It runs once a night or a week: then `last` and `next` count, and no share.
  public let isSeldom: Bool
  public let last: Int?
  public let next: Int?
  public var id: String { name }
}

public struct Metrics: Hashable, Sendable {
  public struct Disk: Identifiable, Hashable, Sendable {
    public let name: String
    /// Bytes.
    public let used: Double
    public let size: Double
    public var id: String { name }
    public var share: Double { size > 0 ? min(max(used / size, 0), 1) : 0 }
  }
  public struct Use: Identifiable, Hashable, Sendable {
    public let name: String
    public let value: Double
    public var id: String { name }
  }
  /// Without Beszel there are no 7 and 30 days.
  public var hasBeszel: Bool
  /// From this heat on it is warm, °C.
  public var warm: Double
  public var disks: [Disk]
  /// Gigabytes.
  public var byMemory: [Use]
  /// Percent.
  public var byCPU: [Use]
  public var checks: [Check]
}

public struct Backups: Hashable, Sendable {
  public struct Step: Hashable, Sendable {
    public let name: String
    public let note: String
  }
  public struct Running: Hashable, Sendable {
    public let steps: [Step]
    /// How many of them are done.
    public let done: Int
    /// 0 to 1.
    public let share: Double?
    /// Seconds.
    public let left: Int?
    public let bytes: Double?
    public let bytesAll: Double?
  }
  public struct Failed: Hashable, Sendable {
    public let title: String
    public let says: String
    public let steps: [Step]
    public let done: Int
  }
  public struct Run: Identifiable, Hashable, Sendable {
    public let at: Int
    public let size: Double?
    public let took: Int?
    public let isGood: Bool
    public var id: Int { at }
  }
  public var last: Int?
  public var size: Double?
  public var databases: Int?
  /// They are copied off this server, too.
  public var isAway: Bool
  public var kept: String?
  public var next: Int?
  public var running: Running?
  public var failed: Failed?
  public var runs: [Run]
  public var checks: [Check]
}

public struct AdGuard: Hashable, Sendable {
  public struct Wrong: Hashable, Sendable {
    public let title: String
    public let says: String
    public let note: String
    public let command: String
  }
  public struct Most: Identifiable, Hashable, Sendable {
    public let name: String
    public let count: Int
    public var id: String { name }
  }
  /// It is set up wrong; then there are no numbers.
  public var wrong: Wrong?
  public var blockedShare: Double?
  public var blocked: Int?
  public var questions: Int?
  /// Milliseconds.
  public var answers: Double?
  public var devices: Int?
  public var most: [Most]
  public var checks: [Check]
}

public struct Secret: Identifiable, Hashable, Sendable {
  public struct Replace: Hashable, Sendable {
    public let title: String
    public let why: String
    public let label: String
    public let permissions: String
    public let link: String?
  }
  public let id: String
  public let name: String
  public let usedBy: String
  /// Also where it was never set.
  public let isRefused: Bool
  public let since: Int?
  /// It was never set.
  public let isMissing: Bool
  public let replace: Replace?
}

public struct Change: Identifiable, Hashable, Sendable {
  public let id: String
  public let sign: Sign
  public let what: String
  public let why: String?
  public let before: String?
  public let after: String?
  public let at: Int
  public let who: String
  public let undo: String?
  public let isUndoing: Bool
  public let undone: Int?
}

public struct Job: Identifiable, Hashable, Sendable {
  public let name: String
  public let at: Int
  public let note: String
  public let isGood: Bool
  public var id: String { name }
}

public struct Logs: Hashable, Sendable {
  public var today: Int
  /// There are earlier ones.
  public var hasMore: Bool
  public var changes: [Change]
  public var jobs: [Job]
}

public struct Devbox: Hashable, Sendable {
  public enum State: String, Sendable { case awake, asleep, waking, down }
  public struct Amount: Hashable, Sendable {
    public let used: Double
    public let all: Double
  }
  public var state: State
  public var since: Int?
  public var isUpdating: Bool
  /// It was just updated.
  public var wasUpdated: Bool
  public var version: String?
  public var next: String?
  public var nextSince: Int?
  /// Bytes.
  public var memory: Amount?
  public var disk: Amount?
  public var names: [String]
  public var home: [String]
  public var checks: [Check]
}

// MARK: Settings, as the server has them

public struct ServerSettings: Hashable, Sendable {
  /// A browser that rings. This iPhone is never among them: `Moi.ringing` has it.
  public struct Ringing: Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let last: Int?
    public let rings: Bool
  }
  public struct Device: Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let last: Int?
  }
  public struct Token: Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let starts: String
    public let last: Int?
    /// The one that this app has.
    public var isThis: Bool
  }
  public struct Passkey: Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let made: Int?
    public let used: Int?
  }
  /// The context link.
  public struct ContextLink: Hashable, Sendable {
    public let id: String
    public let address: String
    public let made: Int?
    public let until: Int?
    public let read: Int
    public func isOpen(now: Int) -> Bool { (until ?? 0) > now }
  }
  public var version = ""
  /// How many digits the server's passcode has; nil while it has none.
  public var digits: Int?
  /// Nothing rings any more that once did.
  public var noneRings = false
  public var ringing: [Ringing] = []
  public var devices: [Device] = []
  public var tokens: [Token] = []
  public var passkeys: [Passkey] = []
  public var link: ContextLink?
}

// MARK: What a session asks

public struct Approval: Identifiable, Hashable, Sendable {
  public enum State: String, Sendable {
    case waits, applying, done, denied, failed, expired, ended, missing
  }
  public struct Change: Identifiable, Hashable, Sendable {
    public let id: String
    public let icon: String
    public let what: String
    public let note: String
    public let undo: String?
    public let isMade: Bool
    public let hasFailed: Bool
    /// The server moved on, and it is not needed any more.
    public let isDropped: Bool
  }
  public struct Wanted: Identifiable, Hashable, Sendable {
    /// By this it is sent.
    public let name: String
    public let title: String
    public let label: String
    public let permissions: String
    public let link: String?
    public var id: String { name }
  }
  /// What the session answered in the owner's place.
  public struct Answered: Hashable, Sendable {
    public let question: String
    public let answer: String
    public let wasGiven: Bool
  }
  public let id: String
  public var state: State
  public var asks = ""
  public var who = ""
  public var at: Int?
  public var until: Int?
  public var lasts: Int?
  /// Which plan this is: goes back with the yes, so that no other one is approved.
  public var shown = ""
  public var command = ""
  public var isRoot = false
  public var limit: String?
  public var place: String?
  /// It can be given hours.
  public var canWrite = false
  public var why: String?
  public var canUndo = false
  public var did: String?
  public var changes: [Change] = []
  public var secrets: [Wanted] = []
  public var answers: [Answered] = []
  public var underneath: [String] = []
  public var reason: String?
  public var answeredAt: Int?
  /// Whole seconds.
  public var took: Int?
  public var whyFailed: String?
  /// Why this is another plan than before.
  public var moved: String?
}

// MARK: Graphs

public enum Metric: String, Sendable, CaseIterable, Codable {
  case mem, cpu, heat, disk, dns
  /// Of one app.
  case ping, amem, acpu
}

/// How far back a graph goes.
public enum Past: String, Sendable, CaseIterable, Codable {
  case hour = "1h"
  case day = "24h"
  case week = "7d"
  case month = "30d"
  public var seconds: Int {
    switch self {
    case .hour: 3600
    case .day: 86_400
    case .week: 7 * 86_400
    case .month: 30 * 86_400
    }
  }
}

/// 97 readings, the last one now; nil where nobody measured.
public struct Graph: Hashable, Sendable {
  public var values: [Double?]
  /// The top: a height is value / max.
  public var max: Double
  /// When its last reading was taken.
  public var at: Int

  public init(values: [Double?], max: Double, at: Int) {
    self.values = values
    self.max = max
    self.at = at
  }

  /// A reading of now: the last one becomes it, and once its time is over all move by one.
  public func stepped(to value: Double?, now: Int, over past: Past) -> Graph {
    guard values.count > 1 else { return self }
    var new = self
    let each = Double(past.seconds) / Double(values.count - 1)
    let steps = Int(Double(Swift.max(now - at, 0)) / each)
    if steps > 0 {
      let gone = Swift.min(steps, values.count)
      new.values.removeFirst(gone)
      // what nobody saw in between is a gap
      new.values += [Double?](repeating: nil, count: gone)
      new.at = at + Int((Double(steps) * each).rounded())
    }
    new.values[new.values.count - 1] = value
    if let value, value > max { new.max = value * 1.1 }
    return new
  }
}

// MARK: What a server says to anybody

public struct About: Hashable, Sendable {
  public var version = ""
  public var isConfigured = true
  /// Only its sessions are here.
  public var isForSessionsOnly = false
  public var digits: Int?
  /// It lets a token do what needs the passcode, when that comes with it.
  public var takesPasscode = false
  /// Its key for notifications; nil: it can't ring an iPhone.
  public var pushKey: String?
}

/// The whole state.
public struct Everything: Hashable, Sendable {
  public var isForSessionsOnly = false
  public var host = ""
  public var upSince: Int?
  public var looked: Int?
  public var boot: Boot?
  /// For how many seconds after Terminal was left it opens without the passcode.
  public var terminalLock = 900
  public var needs: [Need] = []
  /// What is at work, whoever pressed: `apps stop:radio`.
  public var doing: Set<String> = []
  public var numbers = Numbers()
  public var apps: [ServerApp] = []
  public var lately: [Happened] = []
  public var sessions = Sessions()
  public var metrics: Metrics?
  public var backups: Backups?
  public var adguard: AdGuard?
  public var secrets: [Secret]?
  public var logs: Logs?
  public var devbox: Devbox?
  public var settings = ServerSettings()
  public var now: Int?
  public init() {}
}
