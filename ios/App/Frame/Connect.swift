import Core
import SwiftUI

/// The first screen: where, and with what. The television's static thins as each field is right, and moi is behind its
/// glass.
struct ConnectPage: View {
  /// It is connected, and the page behind may come.
  let opens: () -> Void
  @Environment(Desk.self) private var desk
  @Environment(\.accessibilityReduceMotion) private var calm
  @State private var set = TelevisionMotion()
  @State private var address = ""
  @State private var token = ""
  @State private var saysAddress = ""
  @State private var saysToken = ""
  @State private var goodAddress = false
  @State private var asks = false
  @State private var away = false
  @FocusState private var at: Field?
  private enum Field { case address, token }

  private var goodToken: Bool { Connecting.isToken(token) }
  private var ready: Bool { Connecting.isAddress(address) && goodToken }

  var body: some View {
    ZStack(alignment: .bottom) {
      Television3D(set).ignoresSafeArea()
      card
        .offset(y: away ? 520 : 0)
    }
    .background { Paper().opacity(away ? 0 : 1) }
    .onTapGesture { at = nil }
    .onChange(of: address) {
      goodAddress = Connecting.isAddress(address)
      saysAddress = ""
      tunes()
    }
    .onChange(of: token) {
      saysToken = ""
      tunes()
    }
    .onChange(of: at) { was, _ in
      if was == .address { Task { await looksAtAddress() } }
      if was == .token, !token.isEmpty, !goodToken {
        saysToken = "A token of moi's begins with moi_."
      }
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
          guard let found = UIPasteboard.general.string?.trimmingCharacters(in: .whitespacesAndNewlines)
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
  private func looksAtAddress() async {
    let typed = address
    guard !typed.isEmpty else { return }
    let wrong = await desk.moi.looks(at: typed)
    guard typed == address else { return }
    saysAddress = wrong ?? ""
    goodAddress = wrong == nil
    tunes()
  }

  private func connects() async {
    guard ready, !asks else { return }
    at = nil
    asks = true
    defer { asks = false }
    switch await desk.moi.connect(address: address, token: token) {
    case nil: break
    case .address(let words):
      saysAddress = words
      goodAddress = false
      return refused()
    case .token(let words):
      saysToken = words
      return refused()
    }
    token = ""
    withAnimation(.timingCurve(0.5, 0, 0.8, 0.4, duration: calm ? 0.16 : 0.38)) { away = true }
    Feel.play(.success, .open)
    set.signal = 1
    await set.dives()
    opens()
  }
  private func refused() {
    Feel.play(.error, .no)
    tunes()
    AccessibilityNotification.Announcement(saysAddress + saysToken).post()
  }
}
