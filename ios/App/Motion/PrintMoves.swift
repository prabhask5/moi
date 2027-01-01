import QuartzCore

/// Where one plate stands.
nonisolated struct Pose: Sendable {
  var x = 0.0, y = 0.0, z = 0.0
  /// Turned, in degrees.
  var rx = 0.0, ry = 0.0, rz = 0.0
  var scale = 1.0, opacity = 1.0

  /// Moved, turned and sized together with another.
  func with(_ o: Pose) -> Pose {
    Pose(
      x: x + o.x, y: y + o.y, z: z + o.z, rx: rx + o.rx, ry: ry + o.ry, rz: rz + o.rz,
      scale: scale * o.scale, opacity: opacity * o.opacity)
  }
  /// This one, and `part` of the way from `b` to `a`.
  func off(_ a: Pose, _ b: Pose, _ part: Double) -> Pose {
    Pose(
      x: x + (a.x - b.x) * part, y: y + (a.y - b.y) * part, z: z + (a.z - b.z) * part,
      rx: rx + (a.rx - b.rx) * part, ry: ry + (a.ry - b.ry) * part, rz: rz + (a.rz - b.rz) * part,
      scale: scale + (a.scale - b.scale) * part,
      opacity: Curve.clamp(opacity + (a.opacity - b.opacity) * part))
  }
  /// As a layer takes it, seen from 900 points.
  var transform: CATransform3D {
    let d = Double.pi / 180
    var t = CATransform3DMakeScale(scale, scale, 1)
    t = CATransform3DConcat(t, CATransform3DMakeRotation(rz * d, 0, 0, 1))
    t = CATransform3DConcat(t, CATransform3DMakeRotation(ry * d, 0, 1, 0))
    t = CATransform3DConcat(t, CATransform3DMakeRotation(rx * d, 1, 0, 0))
    t = CATransform3DConcat(t, CATransform3DMakeTranslation(x, y, z))
    var eye = CATransform3DIdentity
    eye.m34 = -1 / 900
    return CATransform3DConcat(t, eye)
  }
}

/// The plates of a print at one moment: the new ones, those they take the place of, and the handset by itself.
nonisolated struct Poses: Sendable {
  var ground = Pose(), colours = Pose(), dots = Pose(), hand = Pose()
  var oldGround = Pose(opacity: 0), oldColours = Pose(opacity: 0), oldDots = Pose(opacity: 0)
  /// The colours and dots together: the object.
  var all = Pose()

  func off(_ a: Poses, _ b: Poses, _ part: Double) -> Poses {
    var p = Poses()
    p.ground = ground.off(a.ground, b.ground, part)
    p.colours = colours.off(a.colours, b.colours, part)
    p.dots = dots.off(a.dots, b.dots, part)
    p.hand = hand.off(a.hand, b.hand, part)
    p.all = all.off(a.all, b.all, part)
    p.oldGround = oldGround.off(a.oldGround, b.oldGround, part)
    p.oldColours = oldColours.off(a.oldColours, b.oldColours, part)
    p.oldDots = oldDots.off(a.oldDots, b.oldDots, part)
    return p
  }
  /// The same where other plates are laid on these: what lay there are the old ones now, and the new ones begin as
  /// theirs do.
  func turned(onto new: Poses) -> Poses {
    var p = new
    (p.oldGround, p.oldColours, p.all, p.hand) = (ground, colours, all, hand)
    // dots that stay are the new ones from the first moment
    if new.oldDots.opacity > 0 { p.oldDots = dots } else { p.dots = dots }
    return p
  }
}

/// Every movement of a print, as a function of the time alone.
nonisolated enum PrintMove: Equatable, Sendable {
  case lays(side: Double)
  case rings, pressed
  case leaves(side: Double)
  case seeks
  /// It falls over, and the colour runs off. `height` of the print.
  case drops(height: Double)
  /// The colour plate lifts off.
  case lifts
  /// Other inks are laid on the print; `same` when the picture stays.
  case inks(same: Bool)

  /// In seconds.
  var length: Double {
    switch self {
    case .lays: 0.78
    case .rings: 1.5
    case .pressed, .inks: 0.62
    case .leaves: 0.3
    case .seeks: 3.2
    case .drops: 0.98
    case .lifts: 0.56
    }
  }

  /// What a print does only where it lies.
  var needsToLie: Bool {
    switch self {
    case .rings, .pressed, .seeks: true
    default: false
    }
  }

  /// At `t`, 0 to 1 of its length.
  func poses(_ t: Double) -> Poses {
    var p = Poses()
    let part = Curve.part
    let settle = Curve.settle
    switch self {
    case .lays(let side):
      let g = Curve.out(part(t, 0, 0.55))
      let c = Curve.spring(part(t, 0.12, 0.82), 1.5)
      let d = Curve.spring(part(t, 0.26, 1), 2.1)
      p.ground = Pose(y: (1 - g) * -30, rx: (1 - g) * 70, opacity: part(t, 0, 0.25))
      p.colours = Pose(
        x: (1 - c) * 120 * side, z: (1 - c) * 120, rz: (1 - c) * 7 * side,
        opacity: part(t, 0.12, 0.3))
      p.dots = Pose(
        x: (1 - d) * -90 * side, y: (1 - d) * 26, z: (1 - d) * 240, rz: (1 - d) * -9 * side,
        opacity: part(t, 0.26, 0.42))
    case .rings:
      let k = (t * 2).truncatingRemainder(dividingBy: 1)
      let loud = t >= 1 || k >= 0.62 ? 0 : sin(k / 0.62 * .pi)
      p.all = Pose(y: -abs(sin(t * 75)) * 5 * loud, rz: sin(t * 150) * 2.6 * loud)
      p.hand = Pose(y: -abs(sin(t * 150 + 0.6)) * 11 * loud, rz: sin(t * 150 + 1) * 3.4 * loud)
      p.colours.x = sin(t * 90) * 3 * loud
    case .pressed:
      let q = t < 0.18 ? Curve.out(t / 0.18) : settle(part(t, 0.18, 1), 1.8, 4.6)
      p.all.scale = 1 - 0.1 * q
      p.ground.scale = 1 + 0.02 * q
      (p.colours.x, p.colours.y) = (7 * q, 4 * q)
      (p.dots.x, p.dots.y) = (-5 * q, -3 * q)
    case .leaves(let side):
      let e = t * t
      p.ground = Pose(x: 30 * side * e, opacity: 1 - t)
      p.colours = Pose(x: 90 * side * e, opacity: 1 - t)
      p.dots = Pose(x: 170 * side * e, opacity: 1 - t)
    case .seeks:
      let near =
        t < 0.3
        ? Curve.both(t / 0.3)
        : t < 0.44
          ? 1 - 0.25 * abs(sin((t - 0.3) / 0.14 * .pi * 2)) : 1 - Curve.both((t - 0.44) / 0.4)
      let far = 1 - near
      p.colours = Pose(x: 46 * far, y: 16 * far, rz: 5 * far)
      p.dots = Pose(x: -30 * far, y: -8 * far, rz: -3 * far)
    case .drops(let height):
      let up = part(t, 0, 0.2)
      let fall = part(t, 0.2, 0.42)
      let after = part(t, 0.42, 1)
      let lands = after > 0 && after < 1 ? 9 * settle(after, 1.6, 6) : 0
      p.all.y =
        -20 * sin(up * .pi / 2) * (1 - fall * fall) + lands + (fall >= 1 ? height * 0.03 : 0)
      p.all.rz = fall >= 1 ? -13 * Curve.spring(after, 2.4) : 0
      // what hops leans the way it will fall
      if fall < 1 { p.all.rz = -5 * up * (1 - fall) }
      let c = part(after, 0.25, 0.9)
      (p.ground.opacity, p.colours.opacity) = (c, c)
      p.oldColours = Pose(y: 60 * c * c, rx: -40 * c, opacity: 1 - c)
      p.oldGround = Pose(opacity: 1 - c)
    case .lifts:
      let e = Curve.both(t)
      let gone = part(t, 0.45, 1)
      p.oldColours = Pose(y: -70 * e, z: 160 * e, rx: 50 * e, opacity: 1 - gone)
      p.oldGround = Pose(opacity: 1 - part(t, 0.3, 0.9))
      (p.ground.opacity, p.colours.opacity) = (gone, gone)
    case .inks(let same):
      let g = Curve.out(part(t, 0, 0.5))
      let c = part(t, 0.15, 0.62)
      let e = c * c
      p.ground = Pose(rx: (1 - g) * 60, opacity: g)
      p.colours = Pose(
        x: (1 - e) * 26, z: (1 - e) * 300, rz: (1 - e) * 6, opacity: part(t, 0.15, 0.3))
      p.oldGround = Pose(opacity: c >= 1 ? 0 : 1)
      p.oldColours = Pose(opacity: 1 - part(c, 0.6, 1))
      if !same {
        p.dots.opacity = part(c, 0.5, 1)
        p.oldDots = Pose(opacity: 1 - part(c, 0.5, 1))
      }
      let q = c >= 1 && t < 1 ? settle(part(t, 0.62, 1), 1.5, 5) : 0
      p.all = Pose(y: 3 * q, scale: 1 - 0.07 * q)
    }
    return p
  }

  /// When it is felt and heard, in seconds, and what.
  var lands: (at: Double, haptic: Haptic, sound: Sound)? {
    switch self {
    case .drops: (0.412, .warning, .down)
    case .inks: (0.384, .thud, .register)
    default: nil
    }
  }
}
