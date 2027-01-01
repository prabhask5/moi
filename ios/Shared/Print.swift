import Foundation

/// The pictures there are. Their names are the server's.
nonisolated enum Picture: String, CaseIterable, Sendable {
  case phone, key, lock, pencil, match, loupe, scissors, envelope, plug, bell, computer, sign
  case tunnel, tag, door, bricks, box, bulb, safe, ticket

  /// The inks it has where nothing else says so.
  var inks: Inks {
    switch self {
    case .phone, .lock, .sign, .tag, .bricks: .a
    case .key: .b
    case .pencil, .computer, .ticket: .d
    case .match, .door: .g
    case .loupe, .envelope, .safe: .h
    case .scissors, .plug, .tunnel, .box, .bulb: .c
    case .bell: .e
    }
  }
  /// The lower edge of what stands out of it and moves by itself: the handset of the telephone.
  var hand: Double? { self == .phone ? 0.46 : nil }
}

/// A set of inks: the ground, the main colour, the second, the light one. `pa` to `pd` are planned and not printed
/// yet; `ghost` has no colour.
nonisolated enum Inks: String, CaseIterable, Sendable {
  case a, b, c, d, e, f, g, h, pa, pb, pc, pd, ghost
}

/// What a print shows.
nonisolated struct Print: Hashable, Sendable {
  var picture: Picture
  var inks: Inks
  /// How far apart its dots stand, in points. Nil: by its height.
  var cell: Double?
  /// How much of its place the picture takes.
  var fit: Double
  /// It has fallen over: what it stands for is down.
  var fell: Bool
  /// Only dots stand there, and swell.
  var waits: Bool
  /// How much of its dots is gone, 0 to 1.
  var thin: Double

  init(
    _ picture: Picture, _ inks: Inks? = nil, cell: Double? = nil, fit: Double = 0.96,
    fell: Bool = false, waits: Bool = false, thin: Double = 0
  ) {
    self.picture = picture
    self.inks = inks ?? picture.inks
    self.cell = cell
    self.fit = fit
    self.fell = fell
    self.waits = waits
    self.thin = thin
  }

  /// From the server's words. A picture it learned later is a tag here.
  init(
    _ picture: String, _ inks: String? = nil, cell: Double? = nil, fit: Double = 0.96,
    fell: Bool = false, waits: Bool = false, thin: Double = 0
  ) {
    self.init(
      Picture(rawValue: picture) ?? .tag, inks.flatMap(Inks.init), cell: cell, fit: fit, fell: fell,
      waits: waits, thin: thin)
  }
}

/// What a print does once. Another `id` plays it again.
nonisolated struct PrintCue: Hashable, Sendable {
  nonisolated enum Move: Hashable, Sendable {
    /// The plates come from three sides and snap into register. `side` is 1 from the right, -1 from the left.
    case lays(side: Double = 1)
    /// A telephone hops and its handset jumps; anything else swings.
    case rings
    /// Pushed together by a finger, and apart again.
    case pressed
    /// The plates come apart and leave.
    case leaves(side: Double = 1)
    /// The plates look for each other and never quite meet, on and on.
    case seeks
    /// A swell goes through its dots: Home and MCP have one every ten seconds while nothing else happens.
    case swells
  }
  var move: Move
  var id: Int
  /// Seconds before it begins.
  var delay: Double
  init(_ move: Move, id: Int = 0, delay: Double = 0) {
    self.move = move
    self.id = id
    self.delay = delay
  }

  /// The same for one further on in a row: they go one after another, and a crowd as one.
  func at(_ i: Int, of count: Int) -> PrintCue {
    var cue = self
    if count <= 12 { cue.delay += Double(min(i, 6)) * 0.06 }
    return cue
  }
  /// When so many prints lie, in seconds after they began to be laid.
  func lie(_ count: Int) -> Double { at(max(0, count - 1), of: count).delay + 0.78 }
}
