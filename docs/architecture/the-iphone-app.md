# The iPhone app

`ios/`, built, tested, signed and installed by standards ([its guide](https://github.com/prabhask5/standards/blob/main/docs/iphone.md)): no Xcode project, signing or key is in this repository. It shows and does what the web app does on a phone, over one connection to the server's public address with one API token (`docs/api.md`), and works with any address that runs moi.

| Folder | What |
|---|---|
| `ios/Core` | Everything without a screen, built and tested on Linux too: the state as it is read (`Model`, `Reading`), the one store (`Moi`), what every button does (`Deed`), Connect (`Door`), Terminal (`Shell`, `Line`), the words (`Say`), what widgets show (`Glance`), what goes on (`Going`) |
| `ios/App/Frame` | What pages are made of and what floats over them: places, sheets, messages, the island, the lock, Connect, Settings, notifications |
| `ios/App/Screens` | The pages |
| `ios/App/Motion`, `Opening` | The prints, the stamp, the padlock and the television in dots, sounds and haptics, the opening |
| `ios/Shared`, `Widgets`, `Notifications` | Inks, widgets, controls, the Live Activity, and the service that opens a sealed notification |
| `ios/App/Demo` | The steps: every screen on an invented server. None of it is in the app that is installed |

**One store, one line.** `Moi` holds `GET /api/v1/live` open while the app is in front and gives each part of the state its own property, so a page is drawn again only for its own part. The last state is kept in the app's own folder, in no backup, and is what the app opens with; it turns gray when there is no answer for 4 seconds. A stopped token (`401`) deletes it with everything else of that server.

**Nothing is shown as done before the server says so.** A button is at work from the press until a state with its `turn` came and `doing` no longer has it, and shows that from 120 ms on. What another device pressed moves here too. What is in its way is gray, and without a signal every button is, and nothing is kept for later.

**The server's passcode is typed each time**, goes with one request in its body, and is never kept, repeated or logged. A request with it is sent once: with no answer the state is read again. The lock of the app is another thing: a passcode of the phone's own, kept as a slow salted hash in its Keychain, with Face ID before it. It opens without a signal and touches no connection.

**Three pictures for a print.** Ground, colours and dots are drawn once, away from the main thread, and every movement of a print is a movement of these three pictures, handed to iOS whole. What moves in space (the stamp, the padlock, the television, a week of readings) is one Metal view at a time, which rests when nothing moves. Every movement is a function of the time alone, so each can be broken off, tested at any moment, and leaves pictures out on a slow phone instead of falling behind.

**Notifications come sealed.** The app asks the dashboard it was installed from for an address, and gives that address with keys of its own to moi (`POST /api/v1/push/app`). moi encrypts for the app as for a browser, the dashboard hands it on to Apple, and the notification service opens it on the phone. What can't be opened says only that there is something new. A Live Activity can't be sealed, since iOS draws it; the app starts it with the words moi would send.

**What asks for no passcode can be done from outside**: *Deny* and *End it now* on the Lock Screen, *Back up*, *Restart* and *Update* in Shortcuts. iOS asks for the phone to be unlocked first. There is no *Approve* there.

SwiftTerm draws Terminal: an emulator is large, and that one is used by many, has the MIT license and reaches no network itself.

`ios/App/Demo/World.swift` is made of the tests' invented server (`ios/Tests/Core/World.swift`, `Scenes.swift`), and a test holds them together.
