import Core
import SwiftUI

/// What arrives while moi is open: it grows out of the Dynamic Island, black, and turns to glass.
@MainActor @Observable
final class Isle {
  struct News: Identifiable {
    enum Mark: Equatable {
      case print(Print)
      case lamp(Bool)
      case face
    }
    /// Another one with the same key takes its place.
    let key: String
    let mark: Mark
    let title: String
    var words: String?
    var button: String?
    /// Seconds. Nil: until it is taken back.
    var stays: Double?
    /// What asks goes before what tells.
    var asks = false
    var act: (() -> Void)?
    var id: String { key }
  }
  private(set) var shown: News?
  private var line: [News] = []
  @ObservationIgnored private var timer: Task<Void, Never>?

  func say(_ news: News) {
    if let now = shown, now.key != news.key, now.asks, !news.asks {
      line.removeAll { $0.key == news.key }
      line.append(news)
      return
    }
    show(news)
  }
  func take(back key: String) {
    line.removeAll { $0.key == key }
    if shown?.key == key { goOn() }
  }
  func goes() { goOn() }

  private func show(_ news: News) {
    timer?.cancel()
    withAnimation(Self.move) { shown = news }
    let words = [news.title, news.words].compactMap { $0 }.joined(separator: ". ")
    if news.mark != .face { AccessibilityNotification.Announcement(words).post() }
    guard let stays = news.stays else { return }
    timer = Task {
      try? await Task.sleep(for: .seconds(stays))
      if !Task.isCancelled { goOn() }
    }
  }
  private func goOn() {
    timer?.cancel()
    withAnimation(Self.move) { shown = nil }
    guard !line.isEmpty else { return }
    timer = Task {
      try? await Task.sleep(for: .milliseconds(420))
      if !Task.isCancelled, !line.isEmpty { show(line.removeFirst()) }
    }
  }
  static let move = Animation.spring(response: 0.42, dampingFraction: 0.76)
}

struct IsleView: View {
  let isle: Isle
  @Environment(\.screen) private var screen
  @Environment(\.accessibilityReduceMotion) private var calm
  @Environment(\.accessibilityReduceTransparency) private var solid
  @State private var wasLast: Isle.News?

  var body: some View {
    let news = isle.shown
    let small = news?.mark == .face
    let open = news != nil
    let wide = min(screen.width - 24, 420)
    let size =
      !open
      ? CGSize(width: 126, height: 37)
      : small ? CGSize(width: 236, height: 37) : CGSize(width: wide, height: 84)
    let corner = open && !small ? 42.0 : 18.5
    let shape = RoundedRectangle(cornerRadius: corner, style: .continuous)
    ZStack {
      if let news {
        words(news, small: small)
          .id(news.key)
          .transition(
            calm
              ? .opacity
              : .asymmetric(
                insertion: .modifier(active: Blurred(on: true), identity: Blurred(on: false))
                  .animation(.easeOut(duration: 0.3).delay(0.13)),
                removal: .opacity.animation(.easeOut(duration: 0.12))))
      }
    }
    .frame(width: size.width, height: size.height)
    .background {
      shape.fill(
        LinearGradient(
          stops: [
            .init(color: .black, location: 0), .init(color: .black, location: 0.38),
            .init(color: .black.opacity(open && !small && !solid ? 0.5 : 1), location: 1),
          ], startPoint: .top, endPoint: .bottom))
    }
    .modifier(Glassy(on: open && !small && !solid, shape: shape))
    .clipShape(shape)
    .contentShape(shape)
    .onTapGesture { if let news, !small { act(news) } }
    .gesture(
      DragGesture(minimumDistance: 8).onEnded {
        if $0.translation.height < -12, news?.stays != nil { isle.goes() }
      }
    )
    .environment(\.colorScheme, .dark)
    .opacity(open || calm ? (open ? 1 : 0) : 0.001)
    .padding(.top, max((screen.top - 37) / 2, 6))
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    .ignoresSafeArea()
    .allowsHitTesting(open)
    .onChange(of: isle.shown?.key) { if let news = isle.shown { wasLast = news } }
  }

  private func act(_ news: Isle.News) {
    Feel.play(.tap, .paper)
    isle.goes()
    news.act?()
  }

  @ViewBuilder private func words(_ news: Isle.News, small: Bool) -> some View {
    if small {
      HStack {
        Drawn(.face, line: 1.8).frame(width: 22, height: 22).foregroundStyle(.green)
        Spacer()
      }
      .padding(.horizontal, 12)
      .accessibilityLabel("Face ID looks")
    } else {
      HStack(spacing: 12) {
        mark(news.mark)
        VStack(alignment: .leading, spacing: 1) {
          Text(news.title).font(.system(size: 15, weight: .semibold)).lineLimit(1)
          if let words = news.words {
            Text(words).font(.system(size: 12.5)).opacity(0.72).lineLimit(1)
          }
        }
        .foregroundStyle(Color(white: 0.96))
        .frame(maxWidth: .infinity, alignment: .leading)
        if let button = news.button {
          Button(button) { act(news) }
            .font(.system(size: 13.5, weight: .bold))
            .foregroundStyle(Color(uiColor: .of(0x1B1C26)))
            .padding(.horizontal, 15).frame(height: 36)
            .background(Color(uiColor: .of(0xFF8CC0)), in: .capsule)
            .buttonStyle(Pops())
        }
      }
      .padding(.leading, 14).padding(.trailing, 16).padding(.top, 26)
      .accessibilityElement(children: .combine)
    }
  }

  @ViewBuilder private func mark(_ mark: Isle.News.Mark) -> some View {
    switch mark {
    case .print(let print): SmallPrint(print)
    case .lamp(let good):
      Circle().fill(good ? Color(uiColor: .of(0x7FD3A4)) : .clear)
        .overlay { if !good { Circle().strokeBorder(Color(uiColor: .of(0xA8A6C2)), lineWidth: 2) } }
        .frame(width: 12, height: 12).padding(.leading, 8).padding(.trailing, 2)
    case .face: EmptyView()
    }
  }

  private struct Glassy<S: Shape>: ViewModifier {
    let on: Bool
    let shape: S
    func body(content: Content) -> some View {
      content.glassEffect(on ? .regular : .identity, in: shape)
    }
  }
}

/// Words come out of a blur.
struct Blurred: ViewModifier {
  let on: Bool
  func body(content: Content) -> some View {
    content.blur(radius: on ? 8 : 0).scaleEffect(on ? 0.8 : 1).opacity(on ? 0 : 1)
  }
}
