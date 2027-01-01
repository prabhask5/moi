import UIKit

/// What was drawn lately.
final class PlateStore {
  static let shared = PlateStore()
  private final class Kept {
    let images: PlateImages
    init(_ images: PlateImages) { self.images = images }
  }
  nonisolated private final class Key: NSObject {
    let print: Print, framing: Framing
    init(_ print: Print, _ framing: Framing) { (self.print, self.framing) = (print, framing) }
    override var hash: Int {
      var h = Hasher()
      h.combine(print)
      h.combine(framing)
      return h.finalize()
    }
    override func isEqual(_ other: Any?) -> Bool {
      (other as? Key).map { $0.print == print && $0.framing == framing } ?? false
    }
  }
  private let kept = NSCache<Key, Kept>()
  private init() { kept.totalCostLimit = 64_000_000 }

  /// At once where it is small or was drawn before; else drawn beside the main thread.
  func plates(_ print: Print, _ f: Framing, then: @escaping (PlateImages) -> Void) -> PlateImages? {
    var print = print
    (print.waits, print.fell) = (false, false)
    let key = Key(print, f)
    if let it = kept.object(forKey: key) { return it.images }
    let cost = Int(f.width * f.full * f.scale * f.scale * 12)
    if f.width * f.full < 4000 {
      let made = PlateImages.draw(print, f)
      kept.setObject(Kept(made), forKey: key, cost: cost)
      return made
    }
    Task {
      let made = await Task.detached(priority: .userInitiated) { [print] in
        PlateImages.draw(print, f)
      }.value
      kept.setObject(Kept(made), forKey: key, cost: cost)
      then(made)
    }
    return nil
  }
}
