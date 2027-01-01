import Foundation
import simd

/// The surface of a thing: triangles, each corner with where it is, where it faces and its place in a picture.
nonisolated struct Solid: Sendable {
  private(set) var numbers: [Float] = []
  var corners: Int { numbers.count / 8 }

  typealias P2 = SIMD2<Double>
  typealias P3 = SIMD3<Double>

  private mutating func corner(_ p: P3, _ n: P3, _ u: P2 = .zero) {
    numbers.append(contentsOf: [
      Float(p.x), Float(p.y), Float(p.z), Float(n.x), Float(n.y), Float(n.z), Float(u.x),
      Float(u.y),
    ])
  }
  /// A triangle that is flat.
  private mutating func flat(_ a: P3, _ b: P3, _ c: P3) {
    let n = cross(b - a, c - a)
    let l = length(n)
    guard l > 1e-12 else { return }
    for p in [a, b, c] { corner(p, n / l) }
  }
  private mutating func quad(_ a: P3, _ b: P3, _ c: P3, _ d: P3) {
    flat(a, b, c)
    flat(a, c, d)
  }

  // MARK: cut from a sheet

  /// A rectangle with round corners, counter-clockwise. Two of them have the same number of points.
  static func rounded(_ w: Double, _ h: Double, _ r: Double, x: Double = 0, steps: Int = 10) -> [P2]
  {
    var all: [P2] = []
    let r = max(0.0001, r)
    let middles = [(1.0, -1.0), (1, 1), (-1, 1), (-1, -1)]
    for (sx, sy) in middles {
      let corner = P2(sx * w / 2 + x, sy * h / 2)
      // where the round begins and ends, with the corner itself as what it bends to
      let along = sx * sy < 0
      let a = along ? P2(0, -sy * r) : P2(-sx * r, 0)
      let b = along ? P2(-sx * r, 0) : P2(0, -sy * r)
      for i in 0...steps {
        let t = Double(i) / Double(steps)
        let u = 1 - t
        all.append(corner + b * (u * u) + a * (t * t))
      }
    }
    return all
  }

  /// Something cut out of a board of this depth, with round edges, and a hole where there is one.
  static func board(
    _ w: Double, _ h: Double, _ r: Double, depth: Double, edge: Double, edges: Int = 4,
    hole: (w: Double, h: Double, r: Double, x: Double)? = nil
  ) -> Solid {
    var s = Solid()
    // from the back to the front: how far out it stands, and where
    var rings: [(Double, Double)] = []
    for i in 0...edges {
      let a = Double(i) / Double(edges) * .pi / 2
      rings.append((edge * sin(a), -depth / 2 - edge * cos(a)))
    }
    rings += rings.reversed().map { ($0.0, -$0.1) }
    func outer(_ o: Double) -> [P2] { rounded(w + 2 * o, h + 2 * o, r + o) }
    func inner(_ o: Double) -> [P2] {
      guard let hole else { return [] }
      return rounded(hole.w - 2 * o, hole.h - 2 * o, hole.r - o, x: hole.x)
    }
    for (one, two) in zip(rings, rings.dropFirst()) where one != two {
      for (a, b) in [(outer(one.0), outer(two.0)), (inner(one.0), inner(two.0))] {
        for i in a.indices {
          let j = (i + 1) % a.count
          s.quad(P3(a[i], one.1), P3(a[j], one.1), P3(b[j], two.1), P3(b[i], two.1))
        }
      }
    }
    for z in [rings.first?.1 ?? 0, rings.last?.1 ?? 0] {
      let a = outer(0)
      let b = inner(0)
      for i in a.indices {
        let j = (i + 1) % a.count
        if b.isEmpty {
          s.flat(P3(0, 0, z), P3(a[i], z), P3(a[j], z))
        } else {
          s.quad(P3(a[i], z), P3(a[j], z), P3(b[j], z), P3(b[i], z))
        }
      }
    }
    return s
  }

  /// A slab of this size in all, its edges rounded by `edge`.
  static func slab(_ w: Double, _ h: Double, _ d: Double, _ r: Double, edge: Double = 0.08) -> Solid
  {
    board(w - 2 * edge, h - 2 * edge, r, depth: d - 2 * edge, edge: edge)
  }

  /// A flat pane, with its picture over all of it.
  static func pane(_ w: Double, _ h: Double, _ r: Double) -> Solid {
    var s = Solid()
    let a = rounded(w, h, r)
    for i in a.indices {
      for p in [P2.zero, a[i], a[(i + 1) % a.count]] {
        s.corner(P3(p, 0), P3(0, 0, 1), P2(p.x / w + 0.5, p.y / h + 0.5))
      }
    }
    return s
  }

  // MARK: turned on a lathe

  /// Turned about y: a line of (how far out, how high), smooth or with an edge at each of its points.
  static func turned(_ line: [P2], around: Int, smooth: Bool) -> Solid {
    var s = Solid()
    let faces = zip(line, line.dropFirst()).map { a, b -> P2 in
      let d = b - a
      let n = P2(d.y, -d.x)
      let l = length(n)
      return l > 0 ? n / l : P2(0, 1)
    }
    guard let first = faces.first, let last = faces.last else { return s }
    for (i, face) in faces.enumerated() {
      let a = line[i]
      let b = line[i + 1]
      var na = face
      var nb = face
      if smooth {
        na = i == 0 ? first : normalize(faces[i - 1] + face)
        nb = i == faces.count - 1 ? last : normalize(face + faces[i + 1])
      }
      for k in 0..<around {
        let one = Double(k) / Double(around) * 2 * .pi
        let two = Double(k + 1) / Double(around) * 2 * .pi
        func at(_ p: P2, _ t: Double) -> P3 { P3(p.x * cos(t), p.y, p.x * sin(t)) }
        s.corner(at(a, one), at(na, one))
        s.corner(at(b, one), at(nb, one))
        s.corner(at(b, two), at(nb, two))
        s.corner(at(a, one), at(na, one))
        s.corner(at(b, two), at(nb, two))
        s.corner(at(a, two), at(na, two))
      }
    }
    return s
  }
  static func cylinder(top: Double, bottom: Double, height: Double, around: Int) -> Solid {
    let h = height / 2
    return turned([P2(0, -h), P2(bottom, -h), P2(top, h), P2(0, h)], around: around, smooth: false)
  }
  static func ball(_ r: Double, around: Int, rows: Int, from: Double = -.pi / 2) -> Solid {
    turned(
      (0...rows).map { i in
        let a = Curve.mix(from, .pi / 2, Double(i) / Double(rows))
        return P2(r * cos(a), r * sin(a))
      }, around: around, smooth: true)
  }
  /// A flat ring that faces z.
  static func ring(_ inner: Double, _ outer: Double, around: Int) -> Solid {
    var s = Solid()
    for k in 0..<around {
      let a = Double(k) / Double(around) * 2 * .pi
      let b = Double(k + 1) / Double(around) * 2 * .pi
      func at(_ r: Double, _ t: Double) -> P3 { P3(r * cos(t), r * sin(t), 0) }
      s.quad(at(inner, a), at(outer, a), at(outer, b), at(inner, b))
    }
    return s
  }
  /// A round one that faces z, one across.
  static func disc(around: Int) -> Solid {
    var s = Solid()
    for k in 0..<around {
      let a = Double(k) / Double(around) * 2 * .pi
      let b = Double(k + 1) / Double(around) * 2 * .pi
      s.flat(.zero, P3(cos(a), sin(a), 0), P3(cos(b), sin(b), 0))
    }
    return s
  }

  /// A tube along a line that lies in the plane of x and y.
  static func tube(_ line: [P2], _ r: Double, around: Int = 14) -> Solid {
    var s = Solid()
    let sides = line.indices.map { i -> P2 in
      let d = normalize(line[min(i + 1, line.count - 1)] - line[max(i - 1, 0)])
      return P2(-d.y, d.x)
    }
    func normal(_ i: Int, _ k: Int) -> P3 {
      let a = Double(k) / Double(around) * 2 * .pi
      return P3(sides[i] * cos(a), sin(a))
    }
    for i in 0..<line.count - 1 {
      for k in 0..<around {
        for (p, q) in [(i, k), (i + 1, k), (i + 1, k + 1), (i, k), (i + 1, k + 1), (i, k + 1)] {
          s.corner(P3(line[p], 0) + normal(p, q) * r, normal(p, q))
        }
      }
    }
    return s
  }
  static func box(_ w: Double, _ h: Double, _ d: Double) -> Solid {
    board(w, h, 0.001, depth: d, edge: 0)
  }
}
