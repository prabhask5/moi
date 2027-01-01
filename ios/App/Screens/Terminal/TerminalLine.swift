import Foundation
import Network
import Observation

/// What the two ends of a terminal's line say to each other in words, beside the bytes. Each server has its own.
struct TerminalTalk {
  /// The first message: who it is, and how large the screen is.
  var hello: (TerminalSize) -> String
  /// The screen has another size.
  var resized: (TerminalSize) -> String
  /// After the shell ended: open another.
  var another: String?
  /// What a message in words means.
  var hears: (String) -> TerminalHeard
  /// The server closes with this number where the pass is worth nothing any more.
  var locked = 4001
}

struct TerminalSize: Equatable, Sendable {
  var columns: Int
  var rows: Int
}

enum TerminalHeard: Equatable {
  case nothing
  /// The shell was left with `exit`.
  case ended
  case failed(String)
}

/// The line to a shell: one WebSocket, which comes back by itself. What is in the shell goes on meanwhile.
@Observable
final class TerminalLine {
  enum State: Equatable {
    case opening, open
    /// It was there, and comes back by itself.
    case lost
    /// It never opened; the sentence says why, where the server gave one.
    case failed(String?)
    /// The pass is worth nothing any more.
    case locked
    case closed
  }

  private(set) var state = State.opening
  /// What the shell prints. `whole`: the session is drawn anew, and what stood there goes.
  @ObservationIgnored var prints: (Data, _ whole: Bool) -> Void = { _, _ in }
  @ObservationIgnored var ended: () -> Void = {}

  private let request: URLRequest
  private let talk: TerminalTalk
  private let session: URLSession
  @ObservationIgnored private var socket: URLSessionWebSocketTask?
  @ObservationIgnored private var size: TerminalSize?
  @ObservationIgnored private var work: [Task<Void, Never>] = []
  @ObservationIgnored private var retry: Task<Void, Never>?
  @ObservationIgnored private var resizing: Task<Void, Never>?
  @ObservationIgnored private var resting: Task<Void, Never>?
  @ObservationIgnored private var tries = 0
  @ObservationIgnored private var was = false
  @ObservationIgnored private var fresh = false
  @ObservationIgnored private var reason: String?
  @ObservationIgnored private var away: Date?
  @ObservationIgnored private var heard = ContinuousClock.now
  @ObservationIgnored private var toType: String?
  @ObservationIgnored private var hadSignal = true
  private let path = NWPathMonitor()
  /// What is typed goes out in the order it was typed.
  private let out: AsyncStream<(URLSessionWebSocketTask, URLSessionWebSocketTask.Message)>.Continuation

  init(_ request: URLRequest, talk: TerminalTalk) {
    self.request = request
    self.talk = talk
    let how = URLSessionConfiguration.ephemeral
    how.urlCache = nil
    how.httpCookieStorage = nil
    how.timeoutIntervalForRequest = 90
    session = URLSession(configuration: how)
    let (stream, feed) = AsyncStream.makeStream(
      of: (URLSessionWebSocketTask, URLSessionWebSocketTask.Message).self)
    out = feed
    Task.detached {
      for await (socket, message) in stream { try? await socket.send(message) }
    }
    path.pathUpdateHandler = { [weak self] now in
      let there = now.status == .satisfied
      Task { @MainActor in self?.signal(there) }
    }
    path.start(queue: .main)
  }

  /// It says who it is once its size is known, so that the session is drawn once.
  func resize(_ new: TerminalSize) {
    guard state != .closed, new.columns > 1, new.rows > 1, new != size else { return }
    let first = size == nil
    size = new
    guard !first else { return open() }
    // a keyboard on its way up, and two fingers, change it many times: the shell hears of the last
    resizing?.cancel()
    resizing = Task { [weak self] in
      try? await Task.sleep(for: .milliseconds(90))
      guard !Task.isCancelled, let self, let size = self.size else { return }
      self.says(self.talk.resized(size))
    }
  }

  /// What is typed goes out at once, and is not kept where there is no line: false then.
  @discardableResult
  func send(_ bytes: Data) -> Bool {
    guard state == .open, let socket else { return false }
    out.yield((socket, .data(bytes)))
    return true
  }

  /// A command another page asked for stands there once the prompt does. The return is the owner's to press.
  func types(_ command: String) { toType = command }

  /// Connects anew, at once.
  func again() {
    guard state != .closed, size != nil else { return }
    tries = 0
    open()
  }

  /// The app was put away, or is back.
  func seen(_ now: Bool) {
    guard state != .closed else { return }
    if !now {
      away = away ?? .now
    } else if let since = away {
      away = nil
      // a phone that was put away comes back to a line that is dead, and hears of it only after minutes
      if Date.now.timeIntervalSince(since) > 3 { again() }
    }
  }

  func close() {
    guard state != .closed else { return }
    state = .closed
    path.cancel()
    retry?.cancel()
    resizing?.cancel()
    resting?.cancel()
    drop()
    out.finish()
    session.invalidateAndCancel()
  }

  /// The shell ended, and what was there has been put away: open another.
  func another() {
    if let words = talk.another { says(words) }
  }

  // MARK: -

  private func signal(_ there: Bool) {
    defer { hadSignal = there }
    if there, !hadSignal, state != .open, state != .locked { again() }
  }

  private func drop() {
    work.forEach { $0.cancel() }
    work = []
    let old = socket
    socket = nil
    old?.cancel(with: .goingAway, reason: nil)
  }

  private func open() {
    guard let size, state != .closed else { return }
    retry?.cancel()
    drop()
    if !was { state = .opening }
    let mine = session.webSocketTask(with: request)
    mine.maximumMessageSize = 32 << 20  // the whole history comes as one
    socket = mine
    fresh = true
    heard = .now
    mine.resume()
    let hello = talk.hello(size)
    work = [
      Task { [weak self] in
        do {
          try await mine.send(.string(hello))
          while !Task.isCancelled {
            let message = try await mine.receive()
            guard let self, self.socket === mine else { return }
            self.takes(message)
          }
        } catch {
          guard let self, self.socket === mine else { return }
          self.broke(mine.closeCode.rawValue)
        }
      },
      Task { [weak self] in
        while !Task.isCancelled {
          try? await Task.sleep(for: .seconds(15))
          guard !Task.isCancelled, let self, self.socket === mine else { return }
          // no answer to the last ones: the way is broken, whatever the phone thinks
          if self.heard.duration(to: .now) > .seconds(40) { return self.broke(0) }
          mine.sendPing { [weak self] error in
            guard error == nil else { return }
            Task { @MainActor in self?.heard = .now }
          }
        }
      },
    ]
  }

  private func takes(_ message: URLSessionWebSocketTask.Message) {
    heard = .now
    switch message {
    case .data(let bytes):
      here()
      prints(bytes, fresh && was)
      fresh = false
      was = true
      typesSoon()
    case .string(let words):
      switch talk.hears(words) {
      case .nothing: break
      case .ended: ended()
      case .failed(let why): reason = why
      }
    @unknown default: break
    }
  }

  private func here() {
    tries = 0
    if state != .open { state = .open }
  }

  private func typesSoon() {
    guard toType != nil else { return }
    resting?.cancel()
    resting = Task { [weak self] in
      // a shell that still starts would show it twice: once its prompt stands there, nothing comes any more
      try? await Task.sleep(for: .milliseconds(220))
      guard !Task.isCancelled, let self, let words = self.toType else { return }
      if self.send(Data(words.utf8)) { self.toType = nil }
    }
  }

  private func says(_ words: String) {
    guard let socket else { return }
    out.yield((socket, .string(words)))
  }

  private func broke(_ code: Int) {
    drop()
    guard state != .closed else { return }
    guard code != talk.locked else {
      state = .locked
      return
    }
    state = was ? .lost : .failed(reason)
    reason = nil
    let wait = min(30, 1 << min(tries, 5))
    tries += 1
    retry = Task { [weak self] in
      try? await Task.sleep(for: .seconds(wait))
      guard !Task.isCancelled else { return }
      self?.open()
    }
  }
}
