import Foundation
import Observation
import Synchronization
import Wire

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

// The line to a shell on a server: bytes both ways over one WebSocket, which comes back by itself. What runs in the
// shell goes on meanwhile. Nothing here knows which server it is: `Talk` has what the two say to each other in words.

/// What goes over a WebSocket.
public enum Frame: Equatable, Sendable {
  case data(Data)
  case text(String)
}

/// One WebSocket, as the line needs it: a test stands in for it.
public protocol Socket: Sendable {
  func send(_ frame: Frame) async throws
  func next() async throws -> Frame
  /// `back` is called once the other side answered.
  func ping(_ back: @escaping @Sendable () -> Void)
  func close()
  /// What the other side closed it with, once it did.
  var closedWith: Int? { get }
}
public protocol Sockets: Sendable {
  func open(_ request: URLRequest) -> any Socket
}

@MainActor @Observable
public final class Line {
  public struct Size: Equatable, Sendable {
    public var columns: Int
    public var rows: Int
    public init(columns: Int, rows: Int) {
      self.columns = columns
      self.rows = rows
    }
  }

  /// What is said in words, beside the bytes.
  public struct Talk: Sendable {
    public enum Heard: Equatable, Sendable {
      case nothing
      /// The shell was left with `exit`.
      case ended
      /// The sentence for when the line closes now.
      case failed(String)
    }
    /// The first message: who it is, and how large its screen is.
    public var hello: @Sendable (Size) -> JSON
    public var resized: @Sendable (Size) -> JSON
    /// Opens another shell after one ended.
    public var another: JSON?
    public var hears: @Sendable (JSON) -> Heard
    /// Closed with this, whoever asks is not let in any more.
    public var locked: Int

    public init(
      hello: @escaping @Sendable (Size) -> JSON, resized: @escaping @Sendable (Size) -> JSON,
      another: JSON? = nil, locked: Int = 4001, hears: @escaping @Sendable (JSON) -> Heard
    ) {
      self.hello = hello
      self.resized = resized
      self.another = another
      self.locked = locked
      self.hears = hears
    }
  }

  public enum State: Equatable, Sendable {
    case opening, open
    /// It was there, and comes back by itself.
    case lost
    /// It did not open; why, where the server said it. It is tried again all the same.
    case failed(String?)
    /// It asks to be let in once more. Nothing is tried again.
    case locked
    case closed
  }

  public struct Rules: Sendable {
    public var first = Duration.seconds(1)
    public var longest = Duration.seconds(30)
    public var ping = Duration.seconds(15)
    /// Nothing came for this long, no answer to a ping either: it is dead, whatever the phone thinks.
    public var silence = Duration.seconds(40)
    /// A phone that was put away for longer comes back to a line that is dead, and would hear of it minutes later.
    public var away = Duration.seconds(3)
    /// Fingers and keyboards change the size many times: the shell hears of the last.
    public var size = Duration.milliseconds(90)
    /// Once nothing was printed for this long the prompt stands there.
    public var rest = Duration.milliseconds(200)
    public init() {}
  }

  public private(set) var state = State.opening
  /// What the shell prints. `anew`: the session is drawn whole with it, and what stood there goes in the same turn.
  @ObservationIgnored public var prints: (@MainActor (_ bytes: Data, _ anew: Bool) -> Void)?
  /// The shell ended. Once that was shown, `another()`.
  @ObservationIgnored public var ended: (@MainActor () -> Void)?

  @ObservationIgnored private let request: URLRequest
  @ObservationIgnored private let talk: Talk
  @ObservationIgnored private let rules: Rules
  @ObservationIgnored private let sockets: any Sockets
  @ObservationIgnored private var now: One?
  @ObservationIgnored private var size: Size?
  @ObservationIgnored private var told: Size?
  @ObservationIgnored private var tries = 0
  @ObservationIgnored private var wasThere = false
  @ObservationIgnored private var why: String?
  @ObservationIgnored private var away: ContinuousClock.Instant?
  @ObservationIgnored private var toType: String?
  @ObservationIgnored private var retry: Task<Void, Never>?
  @ObservationIgnored private var resizing: Task<Void, Never>?
  @ObservationIgnored private var resting: Task<Void, Never>?

  public init(
    _ request: URLRequest, talk: Talk, rules: Rules = Rules(),
    sockets: any Sockets = NetworkSockets()
  ) {
    self.request = request
    self.talk = talk
    self.rules = rules
    self.sockets = sockets
  }

  /// One connection, from its opening to its end.
  private final class One {
    let socket: any Socket
    /// What goes out, in the order it was typed.
    let out: AsyncStream<Frame>.Continuation
    let came: Came
    /// Nothing was printed yet; what is typed meanwhile goes out right after it.
    var isFresh = true
    var held: [Data] = []
    var work: [Task<Void, Never>] = []

    init(_ socket: any Socket, _ out: AsyncStream<Frame>.Continuation) {
      self.socket = socket
      self.out = out
      came = Came()
    }
  }
  /// What came and was not looked at yet: a flood of text is then printed in one go and not in a thousand.
  private final class Came: Sendable {
    let frames = Mutex<[Frame]>([])
    let last = Mutex(ContinuousClock.now)
    /// True when nobody is on the way to take it.
    func put(_ frame: Frame) -> Bool {
      heard()
      return frames.withLock {
        $0.append(frame)
        return $0.count == 1
      }
    }
    func heard() { last.withLock { $0 = .now } }
    func take() -> [Frame] {
      frames.withLock {
        defer { $0 = [] }
        return $0
      }
    }
  }

  // MARK: What the page does

  /// The first size opens the line: the server draws the session for it, once.
  public func resize(_ new: Size) {
    guard state != .closed, new.columns > 1, new.rows > 1, new != size else { return }
    let isFirst = size == nil
    size = new
    if isFirst { return open() }
    resizing?.cancel()
    resizing = Task { [weak self, rules] in
      try? await Task.sleep(for: rules.size)
      if !Task.isCancelled { self?.tellSize() }
    }
  }

  /// It goes out at once. False where there is no line: it is not kept, since it would be typed into who knows what.
  @discardableResult
  public func type(_ bytes: Data) -> Bool {
    guard state == .open, let now else { return false }
    // (a server takes a message of a megabyte at the most, and what is pasted may be more)
    var rest = bytes[...]
    while !rest.isEmpty {
      let part = Data(rest.prefix(65_536))
      // (coming back, a server that is not there yet with its shell would lose it)
      if now.isFresh { now.held.append(part) } else { now.out.yield(.data(part)) }
      rest = rest.dropFirst(65_536)
    }
    return true
  }

  /// A command another page asked for: it is typed once the prompt stands there. The return is the owner's to press.
  public func types(_ command: String) {
    // (a line break in it would be that return)
    toType = command.split(whereSeparator: \.isNewline).joined(separator: " ")
    if state == .open { typesSoon() }
  }

  /// The shell ended, and what was there was put away.
  public func another() { if let it = talk.another { say(it) } }

  /// Connects anew, at once: the signal is back, or somebody pressed *Try again*.
  public func again() {
    guard state != .closed, state != .locked, size != nil else { return }
    tries = 0
    open()
  }

  /// The app was put away, or is back.
  public func seen(_ inFront: Bool) {
    if !inFront {
      away = away ?? .now
    } else if let since = away {
      away = nil
      if .now - since > rules.away { again() }
    }
  }

  public func close() {
    guard state != .closed else { return }
    for it in [retry, resizing, resting] { it?.cancel() }
    drop()
    state = .closed
  }

  // MARK: How it goes

  private func drop() {
    guard let it = now else { return }
    now = nil
    it.out.finish()
    for task in it.work { task.cancel() }
    it.socket.close()
  }

  private func open() {
    guard let size, state != .closed else { return }
    retry?.cancel()
    drop()
    if !wasThere { state = .opening }
    let socket = sockets.open(request)
    let (frames, out) = AsyncStream<Frame>.makeStream()
    let one = One(socket, out)
    now = one
    told = size
    out.yield(.text(Self.words(talk.hello(size))))
    one.work = [
      Task.detached {
        for await frame in frames {
          // (the end is heard where it is listened)
          do { try await socket.send(frame) } catch { return }
        }
      },
      Task.detached { [weak self, came = one.came] in
        do {
          while !Task.isCancelled {
            if came.put(try await socket.next()) { await self?.look(one: came) }
          }
        } catch {
          // (what it was closed with may come a moment after its end)
          if socket.closedWith == nil { try? await Task.sleep(for: .milliseconds(50)) }
          await self?.broke(came, socket.closedWith)
        }
      },
      Task.detached { [weak self, rules, came = one.came] in
        while !Task.isCancelled {
          try? await Task.sleep(for: rules.ping)
          guard !Task.isCancelled else { return }
          if .now - came.last.withLock({ $0 }) > rules.silence { await self?.broke(came, nil) }
          socket.ping { came.heard() }
        }
      },
    ]
  }

  private func look(one came: Came) {
    guard let now, now.came === came else { return }
    var bytes = Data()
    for frame in came.take() {
      switch frame {
      case .data(let more): bytes.append(more)
      case .text(let words):
        // in the order it came: what was printed before the shell ended is printed first
        print(bytes, now)
        bytes = Data()
        switch JSON(parsing: Data(words.utf8)).map(talk.hears) ?? .nothing {
        case .nothing: break
        case .ended: ended?()
        case .failed(let words): why = words
        }
      }
    }
    print(bytes, now)
  }

  private func print(_ bytes: Data, _ one: One) {
    guard !bytes.isEmpty else { return }
    tries = 0
    if state != .open { state = .open }
    prints?(bytes, one.isFresh)
    one.isFresh = false
    wasThere = true
    for part in one.held { one.out.yield(.data(part)) }
    one.held = []
    tellSize()
    typesSoon()
  }

  private func tellSize() {
    guard let size, size != told, now != nil else { return }
    told = size
    say(talk.resized(size))
  }

  private func typesSoon() {
    guard toType != nil else { return }
    resting?.cancel()
    resting = Task { [weak self, rules] in
      try? await Task.sleep(for: rules.rest)
      guard !Task.isCancelled, let self, let words = self.toType else { return }
      if self.type(Data(words.utf8)) { self.toType = nil }
    }
  }

  private func say(_ it: JSON) { now?.out.yield(.text(Self.words(it))) }
  private static func words(_ it: JSON) -> String { String(decoding: it.data, as: UTF8.self) }

  private func broke(_ came: Came, _ code: Int?) {
    guard let now, now.came === came else { return }
    look(one: came)  // what came last is printed
    drop()
    resting?.cancel()
    if code == talk.locked {
      state = .locked
      return
    }
    state = why != nil || !wasThere ? .failed(why) : .lost
    why = nil
    let pause = min(rules.first * (1 << min(tries, 8)), rules.longest)
    tries += 1
    retry = Task { [weak self] in
      try? await Task.sleep(for: pause)
      if !Task.isCancelled { self?.open() }
    }
  }
}

/// URLSession's, without cookies and a cache, and following no redirect.
public final class NetworkSockets: NSObject, Sockets, URLSessionTaskDelegate {
  private let session = Mutex<URLSession?>(nil)

  public func open(_ request: URLRequest) -> any Socket {
    let one = session.withLock { had in
      if let had { return had }
      let how = URLSessionConfiguration.ephemeral
      how.urlCache = nil
      how.httpCookieStorage = nil
      how.urlCredentialStorage = nil
      how.timeoutIntervalForRequest = 20
      let made = URLSession(configuration: how, delegate: self, delegateQueue: nil)
      had = made
      return made
    }
    var to = request
    if let url = to.url, var parts = URLComponents(url: url, resolvingAgainstBaseURL: false) {
      parts.scheme = parts.scheme == "http" ? "ws" : "wss"
      to.url = parts.url ?? url
    }
    let task = one.webSocketTask(with: to)
    task.maximumMessageSize = 32 << 20  // a whole history comes as one
    task.resume()
    return NetworkSocket(task)
  }

  public func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping @Sendable (URLRequest?) -> Void
  ) { completionHandler(nil) }
}

private final class NetworkSocket: Socket {
  private let task: URLSessionWebSocketTask

  init(_ task: URLSessionWebSocketTask) { self.task = task }

  var closedWith: Int? { task.closeCode == .invalid ? nil : task.closeCode.rawValue }

  func send(_ frame: Frame) async throws {
    switch frame {
    case .data(let it): try await task.send(.data(it))
    case .text(let it): try await task.send(.string(it))
    }
  }
  func next() async throws -> Frame {
    switch try await task.receive() {
    case .data(let it): return .data(it)
    case .string(let it): return .text(it)
    @unknown default: return .text("{}")
    }
  }
  func ping(_ back: @escaping @Sendable () -> Void) {
    task.sendPing { error in if error == nil { back() } }
  }
  func close() { task.cancel(with: .goingAway, reason: nil) }
}
