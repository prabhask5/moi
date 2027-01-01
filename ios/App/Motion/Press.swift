import Metal
import QuartzCore
import SwiftUI
import simd

/// The plates of the press.
nonisolated enum Plate: Sendable {
  case a, b, l, k
  fileprivate var mask: SIMD4<Float> {
    switch self {
    case .a: [1, 0, 0, 0]
    case .b: [0, 1, 0, 0]
    case .l: [0, 0, 1, 0]
    case .k: [0, 0, 0, 1]
    }
  }
}

/// A thing in space: where it stands in what holds it, and what it looks like.
final class Thing {
  enum Kind { case plain, portal, tube, sky }
  var at = SIMD3<Double>.zero
  /// Turned about x, then y, then z, in radians.
  var turned = SIMD3<Double>.zero
  var size = SIMD3<Double>(repeating: 1)
  var hidden = false
  var children: [Thing] = []

  let solid: Solid?
  let plate: Plate
  let bias: Double, k: Double
  let star: Bool, behind: Bool, kind: Kind
  /// Copies of it: where, and how large.
  var spots: [(at: SIMD3<Float>, size: SIMD3<Float>)]?
  fileprivate var buffer: (any MTLBuffer)?
  fileprivate var spotBuffer: (any MTLBuffer)?
  /// Spots that change are written anew for each picture.
  var spotsMove = false

  init(
    _ solid: Solid? = nil, _ plate: Plate = .a, bias: Double = 0, k: Double = 1, star: Bool = false,
    behind: Bool = false, kind: Kind = .plain, _ children: [Thing] = []
  ) {
    (self.solid, self.plate, self.bias, self.k) = (solid, plate, bias, k)
    (self.star, self.behind, self.kind, self.children) = (star, behind, kind, children)
  }
  func placed(
    _ x: Double, _ y: Double, _ z: Double, _ rx: Double = 0, _ ry: Double = 0, _ rz: Double = 0
  ) -> Thing {
    (at, turned) = ([x, y, z], [rx, ry, rz])
    return self
  }
  fileprivate var own: simd_double4x4 { .moved(at) * .turned(turned) * .sized(size) }
}

nonisolated extension simd_double4x4 {
  static func moved(_ p: SIMD3<Double>) -> Self {
    Self(columns: ([1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [p.x, p.y, p.z, 1]))
  }
  static func sized(_ s: SIMD3<Double>) -> Self { Self(diagonal: [s.x, s.y, s.z, 1]) }
  static func turned(_ r: SIMD3<Double>) -> Self {
    let (a, b, c) = (r.x, r.y, r.z)
    let x = Self(
      columns: ([1, 0, 0, 0], [0, cos(a), sin(a), 0], [0, -sin(a), cos(a), 0], [0, 0, 0, 1]))
    let y = Self(
      columns: ([cos(b), 0, -sin(b), 0], [0, 1, 0, 0], [sin(b), 0, cos(b), 0], [0, 0, 0, 1]))
    let z = Self(
      columns: ([cos(c), sin(c), 0, 0], [-sin(c), cos(c), 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]))
    return x * y * z
  }
  /// As an eye sees that is so many degrees high.
  static func seen(_ degrees: Double, _ aspect: Double, near: Double = 0.05, far: Double = 300)
    -> Self
  {
    let f = 1 / tan(degrees * .pi / 360)
    return Self(
      columns: (
        [f / aspect, 0, 0, 0], [0, f, 0, 0], [0, 0, far / (near - far), -1],
        [0, 0, near * far / (near - far), 0]
      ))
  }
  static func looks(from eye: SIMD3<Double>, to: SIMD3<Double>) -> Self {
    let z = simd_normalize(eye - to)
    let x = simd_normalize(simd_cross([0, 1, 0], z))
    let y = simd_cross(z, x)
    return Self(
      columns: (
        [x.x, x.y, x.z, 0], [y.x, y.y, y.z, 0], [z.x, z.y, z.z, 0], [eye.x, eye.y, eye.z, 1]
      ))
  }
}

/// The inks of a model.
nonisolated struct PressInks: Sendable {
  var a: UInt32, b: UInt32, l: UInt32, k: UInt32, dots: UInt32, stars: UInt32
  static func television(_ night: Bool) -> Self {
    let k: UInt32 = night ? 0x4A5DD6 : 0x2B3A8F
    return Self(a: 0xFF7EB6, b: 0x8FA0EA, l: 0xFDC2D9, k: k, dots: k, stars: 0xFBF8F1)
  }
  static func tool(_ night: Bool) -> Self {
    night
      ? Self(a: 0xFF8CC0, b: 0x7E8FE8, l: 0xE6E3F4, k: 0x7E8FE8, dots: 0x17181F, stars: 0xE6E3F4)
      : Self(a: 0xFF7EB6, b: 0x8FA0EA, l: 0xFBF8F1, k: 0x2B3A8F, dots: 0x2B3A8F, stars: 0xFBF8F1)
  }
}

/// One picture of the press: a model, where one looks from, and how it is printed.
struct Pressing {
  var thing: Thing
  /// How high the eye sees, in degrees, and where it stands.
  var degrees = 30.0
  var eye = simd_double4x4.moved([0, 0, 21])
  var light = SIMD3<Double>(0.55, 0.75, 0.8)
  var inks: PressInks
  /// How far each plate is out of register, in points, y down.
  var slipA = CGPoint.zero, slipB = CGPoint.zero, slipL = CGPoint.zero, slipDots = CGPoint.zero
  /// How far apart the dots stand, in points.
  var pitch = 5.0
  /// The paper under it. Nil: nothing.
  var paper: UInt32?
  /// How far it has opened onto what is behind it, 0 to 1.
  var open = 0.0
  /// The picture tube: a point, a line, all of it, its static, and whether the universe shows through.
  var tube = Tube()
  var seconds = 0.0
  /// Whether what is behind the glass is all there is.
  var through = false

  struct Tube {
    var point = 0.0, line = 0.0, all = 1.0, noise = 0.0
    var clear = true
    var shows: Bool { noise > 0.01 || all < 0.95 }
    fileprivate var beam: SIMD4<Float> {
      let x = line > 0 ? max(0.13, 0.5 * line) : 0.06 * point
      let y = all > 0 ? max(0.012, 0.5 * all) : line > 0 ? 0.012 : 0.06 * point
      return [Float(x), Float(y), all < 0.95 ? 1 : 0, 0]
    }
  }
}

/// The one press of the app. Nil where there is no graphics chip: nothing is then drawn, and nothing waits for it.
final class Press {
  static let shared = Press()

  private struct Each {
    var whole, view: simd_float4x4
    var plate, how, light, beam, more: SIMD4<Float>
  }
  private struct Spot { var at, size: SIMD4<Float> }
  private struct Sheet {
    var sa, sb, sd, a, b, l, k, d, s, veil, show: SIMD4<Float>
    var size, at: SIMD2<Float>
    var pitch, grow, open, none: Float
  }

  let device: any MTLDevice
  private let queue: any MTLCommandQueue
  private let plain, portal, clear, sheet: any MTLRenderPipelineState
  private let solid, cut, far, inside, sky, whole: any MTLDepthStencilState
  private let one: any MTLBuffer

  private init?() {
    guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue(),
      let all = device.makeDefaultLibrary()
    else { return nil }
    func pipeline(_ v: String, _ f: String, plates: Bool = true) -> (any MTLRenderPipelineState)? {
      let d = MTLRenderPipelineDescriptor()
      d.vertexFunction = all.makeFunction(name: v)
      d.fragmentFunction = all.makeFunction(name: f)
      if v == "sheetVertex" {
        d.colorAttachments[0].pixelFormat = .bgra8Unorm
      } else {
        d.rasterSampleCount = 4
        d.colorAttachments[0].pixelFormat = .rgba8Unorm
        d.colorAttachments[1].pixelFormat = .rgba8Unorm
        if !plates { d.colorAttachments[0].writeMask = [] }
        d.depthAttachmentPixelFormat = .depth32Float_stencil8
        d.stencilAttachmentPixelFormat = .depth32Float_stencil8
      }
      return try? device.makeRenderPipelineState(descriptor: d)
    }
    func depth(
      _ compare: MTLCompareFunction, writes: Bool, stencil: MTLCompareFunction = .always,
      marks: Bool = false
    ) -> (any MTLDepthStencilState)? {
      let d = MTLDepthStencilDescriptor()
      d.depthCompareFunction = compare
      d.isDepthWriteEnabled = writes
      let s = MTLStencilDescriptor()
      s.stencilCompareFunction = stencil
      s.depthStencilPassOperation = marks ? .replace : .keep
      (d.frontFaceStencil, d.backFaceStencil) = (s, s)
      return device.makeDepthStencilState(descriptor: d)
    }
    var spot = Spot(at: .zero, size: [1, 1, 1, 1])
    guard let plain = pipeline("pressVertex", "pressFragment"),
      let clear = pipeline("pressVertex", "pressFragment", plates: false),
      let portal = pipeline("pressVertex", "pressPortal"),
      let sheet = pipeline("sheetVertex", "sheetFragment"),
      let solid = depth(.lessEqual, writes: true),
      let cut = depth(.lessEqual, writes: false, marks: true),
      let far = depth(.always, writes: true, stencil: .equal),
      let inside = depth(.lessEqual, writes: true, stencil: .equal),
      let sky = depth(.lessEqual, writes: false, stencil: .equal),
      let whole = depth(.lessEqual, writes: false),
      let one = device.makeBuffer(bytes: &spot, length: MemoryLayout<Spot>.stride)
    else { return nil }
    (self.device, self.queue, self.plain, self.clear, self.portal, self.sheet) = (
      device, queue, plain, clear, portal, sheet
    )
    (self.solid, self.cut, self.far, self.inside, self.sky, self.whole, self.one) = (
      solid, cut, far, inside, sky, whole, one
    )
  }

  /// What the first drawing goes into; each view has its own.
  final class Targets {
    fileprivate let width: Int, height: Int
    fileprivate let many: [any MTLTexture], depth: any MTLTexture
    fileprivate let plates: any MTLTexture, shade: any MTLTexture
    init?(_ device: any MTLDevice, _ width: Int, _ height: Int) {
      func texture(_ format: MTLPixelFormat, samples: Int) -> (any MTLTexture)? {
        let d = MTLTextureDescriptor.texture2DDescriptor(
          pixelFormat: format, width: width, height: height, mipmapped: false)
        d.usage = samples > 1 ? .renderTarget : [.renderTarget, .shaderRead]
        d.textureType = samples > 1 ? .type2DMultisample : .type2D
        d.sampleCount = samples
        #if targetEnvironment(simulator)
          d.storageMode = .private
        #else
          d.storageMode = samples > 1 ? .memoryless : .private
        #endif
        return device.makeTexture(descriptor: d)
      }
      guard let a = texture(.rgba8Unorm, samples: 4), let b = texture(.rgba8Unorm, samples: 4),
        let depth = texture(.depth32Float_stencil8, samples: 4),
        let plates = texture(.rgba8Unorm, samples: 1),
        let shade = texture(.rgba8Unorm, samples: 1)
      else { return nil }
      (self.width, self.height, many, self.depth, self.plates, self.shade) = (
        width, height, [a, b], depth, plates, shade
      )
    }
  }

  /// Draws one picture. `scale` is how many points of the chip make one of the screen; `fine` how much of that the
  /// first drawing has.
  func draw(
    _ p: Pressing, into texture: any MTLTexture, points: CGSize, targets: inout Targets?,
    fine: Double,
    then: (any MTLCommandBuffer) -> Void
  ) {
    let w = max(1, Int(Double(texture.width) * fine))
    let h = max(1, Int(Double(texture.height) * fine))
    if targets?.width != w || targets?.height != h { targets = Targets(device, w, h) }
    guard let t = targets, let commands = queue.makeCommandBuffer() else { return }
    let first = MTLRenderPassDescriptor()
    for (i, to) in [t.plates, t.shade].enumerated() {
      first.colorAttachments[i].texture = t.many[i]
      first.colorAttachments[i].resolveTexture = to
      first.colorAttachments[i].loadAction = .clear
      first.colorAttachments[i].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)
      first.colorAttachments[i].storeAction = .multisampleResolve
    }
    first.depthAttachment.texture = t.depth
    first.depthAttachment.clearDepth = 1
    first.depthAttachment.storeAction = .dontCare
    first.stencilAttachment.texture = t.depth
    first.stencilAttachment.storeAction = .dontCare
    guard let e = commands.makeRenderCommandEncoder(descriptor: first) else { return }
    let sees = simd_double4x4.seen(p.degrees, Double(points.width / points.height))
    let view = p.eye.inverse
    // in front of the glass first, then the glass, then what is behind it, then its static
    var front: [(Thing, simd_double4x4)] = []
    var behind: [(Thing, simd_double4x4)] = []
    var glass: [(Thing, simd_double4x4)] = []
    var tube: [(Thing, simd_double4x4)] = []
    func goes(_ thing: Thing, _ m: simd_double4x4) {
      guard !thing.hidden else { return }
      let m = m * thing.own
      if thing.solid != nil {
        switch thing.kind {
        case .portal: if !p.through { glass.append((thing, m)) }
        case .tube: if p.tube.shows, !p.through { tube.append((thing, m)) }
        default:
          if thing.behind {
            behind.append((thing, m))
          } else if !p.through {
            front.append((thing, m))
          }
        }
      }
      for c in thing.children { goes(c, m) }
    }
    goes(p.thing, matrix_identity_double4x4)
    func draws(
      _ all: [(Thing, simd_double4x4)], _ state: any MTLRenderPipelineState,
      _ depth: (Thing) -> any MTLDepthStencilState
    ) {
      for (thing, m) in all {
        guard let solid = thing.solid, solid.corners > 0 else { continue }
        if thing.buffer == nil {
          thing.buffer = device.makeBuffer(bytes: solid.numbers, length: solid.numbers.count * 4)
        }
        let seen = view * m
        let kind: Float = thing.kind == .tube ? 1 : 0
        var each = Each(
          whole: .of(sees * seen), view: .of(seen), plate: thing.plate.mask,
          how: [Float(thing.bias), Float(thing.k), thing.star ? 1 : 0, kind],
          light: [Float(p.light.x), Float(p.light.y), Float(p.light.z), 0], beam: p.tube.beam,
          more: [Float(p.seconds), Float(p.tube.noise), p.tube.clear ? 1 : 0, 0])
        e.setRenderPipelineState(state)
        e.setDepthStencilState(depth(thing))
        e.setStencilReferenceValue(1)
        e.setVertexBuffer(thing.buffer, offset: 0, index: 0)
        e.setVertexBytes(&each, length: MemoryLayout<Each>.stride, index: 1)
        e.setFragmentBytes(&each, length: MemoryLayout<Each>.stride, index: 1)
        var count = 1
        if let spots = thing.spots {
          count = spots.count
          if thing.spotsMove {
            let all = spots.map { Spot(at: SIMD4($0.at, 0), size: SIMD4($0.size, 0)) }
            e.setVertexBytes(all, length: all.count * MemoryLayout<Spot>.stride, index: 2)
          } else {
            if thing.spotBuffer == nil {
              let all = spots.map { Spot(at: SIMD4($0.at, 0), size: SIMD4($0.size, 0)) }
              thing.spotBuffer = device.makeBuffer(
                bytes: all, length: all.count * MemoryLayout<Spot>.stride)
            }
            e.setVertexBuffer(thing.spotBuffer, offset: 0, index: 2)
          }
        } else {
          e.setVertexBuffer(one, offset: 0, index: 2)
        }
        e.drawPrimitives(
          type: .triangle, vertexStart: 0, vertexCount: solid.corners, instanceCount: count)
      }
    }
    draws(front, plain) { _ in solid }
    draws(glass, plain) { _ in cut }
    draws(glass, portal) { _ in far }
    draws(behind, plain) { thing in
      p.through ? (thing.kind == .sky ? whole : solid) : thing.kind == .sky ? sky : inside
    }
    draws(tube, p.tube.clear ? clear : plain) { _ in solid }
    e.endEncoding()

    let last = MTLRenderPassDescriptor()
    last.colorAttachments[0].texture = texture
    last.colorAttachments[0].loadAction = .dontCare
    last.colorAttachments[0].storeAction = .store
    guard let e = commands.makeRenderCommandEncoder(descriptor: last) else { return }
    let q = Double(texture.width) / Double(points.width)
    func slip(_ p: CGPoint) -> SIMD2<Float> { [Float(p.x * q), Float(-p.y * q)] }
    func ink(_ h: UInt32, _ a: Float = 1) -> SIMD4<Float> {
      [Float(h >> 16 & 255) / 255, Float(h >> 8 & 255) / 255, Float(h & 255) / 255, a]
    }
    let size = SIMD2<Float>(Float(texture.width), Float(texture.height))
    var u = Sheet(
      sa: SIMD4(lowHalf: slip(p.slipA), highHalf: slip(p.slipL)),
      sb: SIMD4(lowHalf: slip(p.slipB), highHalf: .zero),
      sd: SIMD4(lowHalf: slip(p.slipDots), highHalf: .zero), a: ink(p.inks.a), b: ink(p.inks.b),
      l: ink(p.inks.l),
      k: ink(p.inks.k), d: ink(p.inks.dots), s: ink(p.inks.stars),
      veil: ink(p.paper ?? 0, p.paper == nil ? 0 : 1),
      show: [1, 1, 1, 1], size: size, at: size / 2, pitch: Float(p.pitch * q), grow: 1,
      open: Float(p.open), none: 0)
    e.setRenderPipelineState(sheet)
    e.setFragmentBytes(&u, length: MemoryLayout<Sheet>.stride, index: 0)
    e.setFragmentTexture(t.plates, index: 0)
    e.setFragmentTexture(t.shade, index: 1)
    e.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
    e.endEncoding()
    then(commands)
    commands.commit()
  }
}

// MARK: - on the page

/// A picture of the press that moves. `picture` gives it for a moment, in seconds since it came; nil draws nothing new.
struct PressView: UIViewRepresentable {
  var runs: Bool
  let picture: (Double) -> Pressing?
  init(runs: Bool = true, _ picture: @escaping (Double) -> Pressing?) {
    (self.runs, self.picture) = (runs, picture)
  }

  func makeUIView(context: Context) -> Pane { Pane() }
  func updateUIView(_ view: Pane, context: Context) {
    view.picture = picture
    view.runs = runs
    view.again()
  }
  static func dismantleUIView(_ view: Pane, coordinator: ()) { view.ends() }

  final class Pane: UIView {
    override class var layerClass: AnyClass { CAMetalLayer.self }
    var picture: ((Double) -> Pressing?)?
    var runs = true { didSet { link?.isPaused = !runs } }
    private var link: CADisplayLink?
    private var began: CFTimeInterval?
    private var targets: Press.Targets?
    /// An old chip draws the first drawing with half the points. The dots stay as fine as the screen.
    private static let fine = (Press.shared?.device.supportsFamily(.apple8) ?? false) ? 0.67 : 0.5

    private final class Turns {
      weak var pane: Pane?
      @objc func turn(_ link: CADisplayLink) {
        guard let pane else { return link.invalidate() }
        pane.draw(link.targetTimestamp)
      }
    }

    override init(frame: CGRect) {
      super.init(frame: frame)
      isUserInteractionEnabled = false
      isOpaque = false
      guard let metal = layer as? CAMetalLayer else { return }
      metal.device = Press.shared?.device
      metal.pixelFormat = .bgra8Unorm
      metal.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
      metal.isOpaque = false
      metal.framebufferOnly = true
      metal.allowsNextDrawableTimeout = true
    }
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
      super.didMoveToWindow()
      guard window != nil else { return ends() }
      guard link == nil else { return }
      let turns = Turns()
      turns.pane = self
      let link = CADisplayLink(target: turns, selector: #selector(Turns.turn))
      let most: Float = ProcessInfo.processInfo.isLowPowerModeEnabled ? 60 : 120
      link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: most, preferred: most)
      link.isPaused = !runs
      link.add(to: .main, forMode: .common)
      self.link = link
    }
    override func layoutSubviews() {
      super.layoutSubviews()
      guard let metal = layer as? CAMetalLayer, let window else { return }
      let scale = window.screen.scale
      metal.contentsScale = scale
      let size = CGSize(width: bounds.width * scale, height: bounds.height * scale)
      if metal.drawableSize != size, size.width > 0, size.height > 0 { metal.drawableSize = size }
      again()
    }
    func ends() {
      link?.invalidate()
      link = nil
      targets = nil
    }
    /// One picture while it stands still.
    func again() { if !runs, window != nil { draw(CACurrentMediaTime()) } }

    private func draw(_ now: CFTimeInterval) {
      let began = self.began ?? now
      self.began = began
      guard let press = Press.shared, let metal = layer as? CAMetalLayer, bounds.width > 0,
        UIApplication.shared.applicationState != .background, let p = picture?(now - began),
        let drawable = metal.nextDrawable()
      else { return }
      press.draw(p, into: drawable.texture, points: bounds.size, targets: &targets, fine: Self.fine)
      {
        $0.present(drawable)
      }
    }
  }
}

nonisolated extension simd_float4x4 {
  /// The same, in the numbers a shader takes.
  fileprivate static func of(_ m: simd_double4x4) -> simd_float4x4 {
    simd_float4x4(
      SIMD4<Float>(m.columns.0), SIMD4<Float>(m.columns.1), SIMD4<Float>(m.columns.2),
      SIMD4<Float>(m.columns.3))
  }
}
