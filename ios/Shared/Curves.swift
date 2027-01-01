import Foundation

/// The curves every movement is made of. A movement is a function of the time alone.
nonisolated enum Curve {
  static func clamp(_ x: Double) -> Double { min(1, max(0, x)) }
  static func mix(_ a: Double, _ b: Double, _ t: Double) -> Double { a + (b - a) * t }
  /// How far `t` is from `a` to `b`, 0 to 1.
  static func part(_ t: Double, _ a: Double, _ b: Double) -> Double { clamp((t - a) / (b - a)) }
  /// Fast, then slower and slower.
  static func out(_ t: Double) -> Double { 1 - pow(1 - clamp(t), 3) }
  /// Slow at both ends.
  static func both(_ t: Double) -> Double {
    let t = clamp(t)
    return t < 0.5 ? 4 * t * t * t : 1 - pow(2 - 2 * t, 3) / 2
  }
  /// Past the end by a little, and back.
  static func spring(_ t: Double, _ over: Double = 1.7) -> Double {
    t >= 1 ? 1 : 1 + (over + 1) * pow(t - 1, 3) + over * pow(t - 1, 2)
  }
  /// What is left of a blow: 1 at the beginning, swinging to nothing.
  static func settle(_ t: Double, turns: Double = 2.4, damp: Double = 5) -> Double {
    t >= 1 ? 0 : exp(-damp * t) * cos(turns * .pi * 2 * t)
  }
  /// The same number for the same place, always.
  static func chance(_ a: Double, _ b: Double = 0) -> Double {
    let v = sin(a * 127.1 + b * 311.7) * 43758.5453
    return v - v.rounded(.down)
  }
}
