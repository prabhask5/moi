# The frame: what the pages are made of

Everything here is in `App/Frame` and `Shared/Theme.swift`. Screens write only what stands on a page.

**A page**

    Page("Backed up", sub: "To Cloudflare, every night.", art: .series([.init("safe", "h"), …], height: 110)) {
      Row("Files", "212 files") { Picture("safe") } end: { Key("Undo", …) }
      Heading("The last ones")
      …
    }

It scrolls, puts the prints behind the clock, has the tools and the way back, and leaves room for the bar.
`.dock { … }` puts keys on glass at the bottom, and the bar goes. `Page(… end:)` is what stands right of the title.

**Parts** (`Parts.swift`): `Key` (button), `Row`, `Card`, `Says`, `Facts`, `Heading`, `Choice`, `Toggle2` (a switch on
acetate), `Lamp`, `StateWords`, `Step`, `Hours` (24 h), `Meter`, `TimeLeft`, `Coming`, `Share`, `Mono`, `Field`, `Lead`
(a row that leads on), `Shape` (what a page that is read looks like).

**What is pressed** goes through `desk` (`@Environment(Desk.self)`), by the name the server has for it:

    Key("Restart", .plain, of: Deed("apps restart", ["app": app.id])) { desk.restart(app.id) }

`of:` is what makes it wait: three dots from 120 ms on, no second press, gray while something is in its way or there is
no signal, here and when another device pressed it. The deeds with their questions, passcodes and messages are in
`Deeds.swift`.

**Where one goes**: `desk.go(.app("photos"))`, `desk.back()`. Places are in `Places.swift`.

**What is said**: `desk.done("Copied.")`, `desk.undo("Radio is off.") { … }`, `desk.refused("…")`, and `desk.arrives(…)`
out of the Dynamic Island.

**Felt and heard**: `Feel.play(.tap, .paper)`; keys, choices and switches do it themselves.

Prints come from `App/Motion`.
