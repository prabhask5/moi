import Foundation
import Wire

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// *Connect*: whether an address is a moi's, and whether it knows the token. What is wrong is said in a sentence for
/// under the field. Nothing is kept until `Moi.enter`.
public struct Door: Sendable {
  /// A moi that answered.
  public struct Found: Sendable, Equatable {
    public let address: Address
    public let about: About
  }
  /// Why it does not go on, as it is shown.
  public struct No: Error, Equatable, Sendable {
    public let words: String
    /// It is the token's field that it stands under.
    public var isToken = false
  }

  private let transport: any Transport
  private let limits: Connection.Limits

  public init(
    transport: any Transport = Network(), limits: Connection.Limits = Moi.Pace().limits
  ) {
    self.transport = transport
    self.limits = limits
  }

  /// As the address' field is left. The token is not asked for yet, so a wrong address never sees it.
  public func look(at typed: String) async throws(No) -> Found {
    let address: Address
    do throws(Address.Wrong) { address = try Address(typed: typed) } catch {
      throw No(
        words: error == .notSafe ? "It has to begin with https." : "That is no address.")
    }
    // (whether a page, a redirect or another app answers is told apart, which no `Trouble` does)
    var request = URLRequest(url: address.url("instance"))
    request.setValue("application/json", forHTTPHeaderField: "Accept")
    let reply: Reply
    do {
      reply = try await first(within: limits.read) { [request] in
        try await transport.answer(request)
      }
    } catch {
      throw Self.gone(error)
    }
    let it = JSON(parsing: reply.body)
    if let it, it.object != nil {
      if it["error"]?.text("code") == "stopped" {
        throw No(words: "moi has stopped on this server. Start it, then try again.")
      }
      guard reply.status == 200, let about = About(it) else {
        throw No(words: "There is no moi at this address.")
      }
      guard (it.whole("api_version") ?? 1) <= 1 else { throw No(words: Say.doesNotFit) }
      guard about.isConfigured else {
        throw No(words: "This moi has no passcode yet. Run moi init app on the server.")
      }
      return Found(address: address, about: about)
    }
    switch reply.status {
    case 200, 300..<400, 401, 403:
      throw No(words: "Something in front of moi answers instead. Leave /api open there.")
    case 500...: throw No(words: "Nothing answers there.")
    default: throw No(words: "There is no moi at this address.")
    }
  }

  /// As the token is typed or pasted: what is wrong with it already, or nil.
  public static func wrong(token typed: String) -> String? {
    let text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    if text.isEmpty || "moi_".hasPrefix(text) || "bearer ".hasPrefix(text.lowercased()) {
      return nil
    }
    return Account.token(typed: text, begins: "moi_") == nil ? beginning : nil
  }
  private static let beginning = "A token of moi's begins with moi_."

  /// *Connect*. What comes back goes to `Moi.enter`.
  public func ask(_ found: Found, token typed: String) async throws(No) -> Account {
    guard let token = Account.token(typed: typed, begins: "moi_") else {
      throw No(words: Self.beginning, isToken: true)
    }
    let one = Connection(
      address: found.address, token: token, transport: transport, limits: limits)
    do throws(Trouble) {
      let body = try await one.read("state", etag: nil)?.body
      guard body.flatMap({ Everything($0) }) != nil else { throw .notUnderstood }
      return Account(address: found.address, token: token)
    } catch {
      switch error {
      case .signedOut: throw No(words: "moi doesn't know this token.", isToken: true)
      case .noSignal: throw No(words: "No signal.")
      case .gate:
        throw No(words: "Something in front of moi answers instead. Leave /api open there.")
      case .wait(_, let no), .refused(let no):
        throw No(words: no.message.isEmpty ? "Nothing answers there." : Say.capital(no.message))
      case .notUnderstood: throw No(words: Say.doesNotFit)
      case .notAnswering, .unanswered, .notKept: throw No(words: "Nothing answers there.")
      }
    }
  }

  private static func gone(_ error: any Error) -> No {
    let codes: [URLError.Code] = [
      .notConnectedToInternet, .dataNotAllowed, .internationalRoamingOff,
    ]
    let isHere = (error as? URLError).map { codes.contains($0.code) } == true
    return No(words: isHere ? "No signal." : "Nothing answers there.")
  }
}

struct TooLong: Error {}

/// What comes first, or `TooLong` once the time is over.
func first<Value: Sendable>(
  within limit: Duration, _ work: @escaping @Sendable () async throws -> Value
) async throws -> Value {
  try await withThrowingTaskGroup(of: Value.self) { group in
    defer { group.cancelAll() }
    group.addTask { try await work() }
    group.addTask {
      try await Task.sleep(for: limit)
      throw TooLong()
    }
    guard let it = try await group.next() else { throw TooLong() }
    return it
  }
}
