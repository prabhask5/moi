import Core
import SwiftUI
import Wire

/// The first screen: where, and with what. The television's static thins as each field is right, and moi is behind its
/// glass.
struct ConnectPage: View {
  /// It is connected, and the page behind may come.
  let opens: (_ ends: @escaping () -> Void) -> Void
  @Environment(Desk.self) private var desk
  @Environment(\.accessibilityReduceMotion) private var calm
  @Environment(\.keyboard) private var keyboard
  @State private var set = TelevisionMotion()
  @State private var address = ""
  @State private var token = ""
  @State private var saysAddress = ""
  @State private var saysToken = ""
  /// The moi that answered at the address.
  @State private var found: Door.Found?
  @State private var asks = false
  @State private var away = false
  @FocusState private var at: Field?
  private enum Field { case address, token }

  private let door = Door()
  private var goodAddress: Bool { found != nil }
  private var goodToken: Bool { Account.token(typed: token, begins: "moi_") != nil }
  private var ready: Bool { (try? Address(typed: address)) != nil && goodToken }

  var body: some View {
    ZStack(alignment: .bottom) {
      Television3D(set).ignoresSafeArea()
      card
        // it stands on the keyboard: what is typed and Connect are never under it
        .offset(y: away ? 520 : -keyboard)
    }
    .background { Paper().opacity(away ? 0 : 1) }
    .onTapGesture { at = nil }
    .onChange(of: address) {
      found = nil
      saysAddress = ""
      tunes()
    }
    .onChange(of: token) {
      saysToken = Door.wrong(token: token) ?? ""
      tunes()
    }
    .onChange(of: at) { was, _ in
      if was == .address { Task { await looksAtAddress() } }
    }
  }

  private var card: some View {
    VStack(alignment: .leading, spacing: 4) {
      field("Address", "moi.example.com", $address, .address, says: saysAddress)
      field("Token", "moi_…", $token, .token, says: saysToken)
      Key("Connect", .main, .wide, waits: asks, off: !ready) { Task { await connects() } }
    }
    .padding(20)
    .glassEffect(.regular, in: .rect(cornerRadius: 40, style: .continuous))
    .padding(.horizontal, 10).padding(.bottom, 10)
    .foregroundStyle(Ink.text)
  }

  private func field(
    _ name: String, _ hint: String, _ text: Binding<String>, _ which: Field, says: String
  ) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(name).face(12.5, .semibold)
      HStack(spacing: 6) {
        Group {
          if which == .token {
            SecureField("", text: text, prompt: Text(hint).foregroundStyle(Ink.quiet))
          } else {
            TextField("", text: text, prompt: Text(hint).foregroundStyle(Ink.quiet))
              .keyboardType(.URL)
          }
        }
        .face(16, .regular, .mono, most: 1.3)
        .textInputAutocapitalization(.never).autocorrectionDisabled()
        .tint(Ink.pink)
        .focused($at, equals: which)
        .submitLabel(which == .address ? .next : .go)
        .onSubmit {
          if which == .address {
            at = .token
          } else {
            Task { await connects() }
          }
        }
        .accessibilityLabel(name)
        Button("Paste") {
          guard
            let found = UIPasteboard.general.string?.trimmingCharacters(in: .whitespacesAndNewlines)
          else { return }
          text.wrappedValue = found
          Feel.play(.tap, .tube)
          if !calm { set.hops() }
          if which == .address { Task { await looksAtAddress() } }
        }
        .face(13, .semibold, most: 1.3)
        .foregroundStyle(Ink.stamp)
        .frame(minWidth: 52, minHeight: 44)
        .buttonStyle(Pops())
        .accessibilityLabel("Paste the \(name.lowercased())")
      }
      .padding(.leading, 18).padding(.trailing, 8)
      .frame(minHeight: 52)
      .ground(26)
      Text(says.isEmpty ? " " : says).face(13, .semibold, most: 1.3).foregroundStyle(Ink.bad)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.leading, 6)
        .accessibilityHidden(says.isEmpty)
    }
  }

  private func tunes() { set.signal = (goodAddress ? 0.5 : 0) + (goodToken ? 0.5 : 0) }

  /// As the field is left: whether a moi answers there. The token is not sent.
  @discardableResult private func looksAtAddress() async -> Door.Found? {
    let typed = address
    guard !typed.isEmpty else { return nil }
    if let found { return found }
    do {
      let it = try await door.look(at: typed)
      guard typed == address else { return nil }
      (found, saysAddress) = (it, "")
      tunes()
      return it
    } catch {
      if typed == address { saysAddress = error.words }
      return nil
    }
  }

  private func connects() async {
    guard ready, !asks else { return }
    at = nil
    asks = true
    defer { asks = false }
    guard let found = await looksAtAddress() else { return refused() }
    do {
      let account = try await door.ask(found, token: token)
      guard await desk.moi.enter(account, found.about) else {
        saysAddress = "The iPhone could not write it down."
        return refused()
      }
    } catch {
      if error.isToken { saysToken = error.words } else { saysAddress = error.words }
      return refused()
    }
    token = ""
    withAnimation(.timingCurve(0.5, 0, 0.8, 0.4, duration: calm ? 0.16 : 0.38)) { away = true }
    Feel.play(.success, .open)
    set.signal = 1
    await set.dives()
    opens {}
  }
  private func refused() {
    Feel.play(.error, .no)
    tunes()
    AccessibilityNotification.Announcement(saysAddress + saysToken).post()
  }
}
