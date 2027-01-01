# The API

Everything moi's app shows and does goes through this API, so a script or an app of your own can do the same. It needs the server's address and an API token, and nothing else. Everything below is under `https://<your moi>/api/v1`; the machine-readable description is at `/api/v1/openapi.json`, for anybody. What is in `v1` only grows.

## 1. Connect

1. `GET /instance` needs no token. It says that this is moi (`"name": "moi"`), which version, and whether somebody can come in yet (`configured`). `pages: "mcp"` means that only the sessions of Claude and ChatGPT are here, and there is nothing for you here. Anything else than JSON means that something in front of moi covers `/api`.
2. The token is made in Settings, under *API tokens*, where it is shown once beside the address, each with a button that copies it. Send it with everything: `Authorization: Bearer moi_…`. It doesn't run out, and is stopped in the same place. On a phone, keep it in the Keychain.
3. `GET /state` tells whether it is good: `200`, or `401` when it isn't known or was stopped.

## 2. Show what there is

`GET /state` is everything the app shows, as one JSON object: `needs` (what needs you), `apps`, `metrics`, `backups`, `adguard`, `devbox`, `secrets`, `logs`, `mcp` and `settings`. What this server doesn't have is null, and so is what isn't known: show that it isn't known, never a zero. Times are seconds since 1970, by the server's clock; `now` is that clock, so "4 minutes ago" is right on a phone whose own is wrong. A secret's value is never in it.

`GET /graph?metric=mem&range=24h` gives a graph's 97 readings, the last one now, a moment nobody measured as null. `GET /approval/<id>` is what a session asks for, change by change.

Keep the last state on the phone, to open with. It is about your server: put it where a backup and another app can't read it, and delete it when the token is no good any more.

## 3. Hear of changes in real time

`GET /live` stays open and answers with [server-sent events](https://html.spec.whatwg.org/multipage/server-sent-events.html):

```
event: ready
data: {}

event: change
data: {"names": ["state"], "state": {…}}

event: change
data: {"names": ["numbers"], "numbers": {"mem": 9.4, "cpu": 12, …}}

: beat
```

- `ready` comes at once, and right after it the state whole. From then on the state comes whenever it differs, usually within a second or two of what happened, and `numbers` every second.
- `more` among the names means that something changed that the state doesn't hold: ask again for an approval or a feed that is on the screen.
- `trouble` is a sentence: something this app asked for failed after its answer; `of` beside it says which button.
- `: beat` comes every 20 seconds. After 45 seconds of nothing at all, take the connection for dead.
- When it ends, connect again after 1 second, then 2, 4 and so on up to 30; at once when the signal is back or the app is opened. If it can't be had, ask for `/state` every 30 seconds while the app is open.
- Hang up when the app has been in the background for 30 seconds.
- A stream whose token is stopped ends at once. Connecting again then answers `401`: delete what is on the phone, and ask for another token.

`URLSession.bytes(for:)` reads it line by line. Give the request a `timeoutInterval` of 45 seconds: it counts from the last byte.

## 4. Press a button

`POST /act` with what to do and what it is about:

```json
{"what": "apps restart", "about": {"app": "photos"}}
```

Each is a command of moi, with the same name, and `/openapi.json` has every one with what it needs. The answer comes after a second at most. What takes longer goes on by itself: the state shows how far it is (`work` of an app, `running` of the backups), and `trouble` says if it fails.

**No button waits in silence.** From the tap on it shows that it is at work, until the app has a state that holds what it did: one that came with the answer's `turn` or a later one, and has the button no longer in `doing` (`apps restart:photos`). What another device pressed is in `doing` too, and shows on this one the same way. A button that is at work can't be pressed again; where the same is asked for once more all the same, from this device or another, it is done once and both wait for its end. The server counts its turns anew when it starts: after a new `ready`, `doing` alone says it.

**What is risky needs a proof each time**, in the same request, also with a token: `"proof": {"passcode": "…"}`. Without one the answer is `403` with `needs_proof`, so ask for the passcode then. It is never kept on the phone. `/openapi.json` marks these: `approve`, `secret show`, `secret set` and `terminal` among them.

**What a token can't do alone** is let others in or out: `token make`, `token stop`, `device out`, `passkey remove`, `POST /passcode` with `new`, and `POST /signout`. With the passcode in the same request it can:

```json
{"what": "token make", "about": {"name": "Watch"}, "proof": {"passcode": "…"}}
```

The passcode goes only into the body, never into an address or a header. Wrong ones are counted together with everybody's. Signing out stops the token that asks; with `everywhere` every browser is signed out, and tokens go on. The token that asks is the one with `this` in `settings.tokens`. `proof` of `GET /instance` says that this server takes it. Never send such a request a second time by yourself: a second one makes a second token.

**What stays a browser's** (`not_for_tokens`, with the passcode too): signing in, making a passkey, and whether that browser rings.

**With no signal nothing can be done, and nothing is kept for later.** A restart that comes an hour late would be wrong. Show the last state in gray with how old it is, and the buttons gray too.

## 5. Terminal

The act `terminal`, with its proof, answers with a `pass`. Open a WebSocket to `/terminal/live` and send as its first message `{"pass": "…", "size": [columns, rows]}`. After it, binary messages carry what is typed one way and what the terminal prints the other. `{"size": […]}` changes the size. `{"ended": true}` from moi means that the shell was left with `exit`, and `{"new": true}` opens another. Closed with 4001, the pass is worth nothing any more: ask for the passcode again.

## 6. When something goes wrong

Every failure is `{"error": {"code": "…", "message": "…"}}`: a word to act on, and a sentence that can be shown as it is.

| Code | Status | What to do |
|---|---|---|
| `signed_out` | 401 | The token isn't known or was stopped: ask for another |
| `needs_proof` | 403 | Ask for the passcode, and send the same again with it |
| `wrong_passcode` | 403 | It wasn't that one |
| `wait` | 429 | Too many wrong ones, everybody's together. `Retry-After` and `until` say how long. All that needs no passcode goes on |
| `not_for_tokens` | 403 | It is done in moi itself |
| `not_understood` | 400 | What was sent is no JSON object |
| `no_such_method` | 405 | The address takes another method |
| `not_done` | 409 | It wasn't done and nothing was changed. The sentence says why |
| `not_found` | 404 | There is no such address or button |
| `not_ready` | 503 | moi could not do it just now, and the sentence says why. Send the same again after `Retry-After` |
| `stopped` | 503 | moi has stopped or is starting; the server and its apps may run. Ask again after `Retry-After` |

No answer at all, while the phone has signal: the server isn't reached. Nothing is lost, keep trying as in part 3.

## 7. Ringing

moi rings browsers and Home Screen apps through Web Push. iOS gives that to no other app, so an iPhone app of its own rings through the standards dashboard it was installed from: that one has the key from Apple, and gives the app an address of its own. For moi it is one more Web Push subscription. What rings is sealed for the phone, and neither the dashboard nor Apple can read it. There is nothing to set up in moi.

**Register**, on every launch and whenever the address changes. `push_key` of `GET /instance` is what the app names to its dashboard as who may ring it:

```json
POST /push/app
{"endpoint": "https://ci.example.com/hooks/apps/push/…", "keys": {"p256dh": "…", "auth": "…"}, "wants": ["asks", "window", "who", "down"]}
```

The answer is `{"ok": true}`. The last one counts, whole. It belongs to the API token it came with, and is gone with it. `DELETE /push/app` with `{"endpoint": "…"}` forgets it. Either can answer 503 `not_ready`: then send the same again until it is done, or a phone that was switched off rings on. `POST /push/app/test` sends the test and says what became of it, once in five seconds. A token keeps the last 4 phones and 16 activities it registered.

| `wants` | What rings |
|---|---|
| `asks` | A session waits for your yes |
| `window` | A write or root window ends in 10 minutes, or has ended |
| `who` | A new sign-in, five wrong passcodes |
| `down` | Something is down, is up again, or did not come back after a reboot |

**What is sealed** has the words of what a browser gets:

```json
{"title": "Claude, checks asks", "body": "Remove photos.example.com: 3 changes. Tap to see it.", "url": "/approve/…", "kind": "asks", "about": "approval …", "thread": "asks", "category": "asks", "level": "time-sensitive", "badge": 1}
```

`url` is the page it leads to, `kind` the word of `wants`, and `about` what it is about: a later one about the same takes its place. What is lost when it is read late is `time-sensitive`. `badge` is only there when something waits for you.

**Live Activities.** What goes on can stand on the lock screen: `approval`, `window`, `update`, `backup` and `boot`. iOS draws these without asking the app, so they can't be sealed: the dashboard and Apple could read their words, which are those of your lock screen. The attributes are the Swift type `MoiActivityAttributes`:

```json
{"what": "backup", "about": "backup", "url": "/server/backups"}
```

and the content state, whole each time:

```json
{"state": "running", "title": "Backing up", "text": "To Cloudflare", "done": 0.62, "started_at": 1798700400, "ends_at": 1798700700, "version": 1798700460000}
```

- `about` is `approval:<id>`, `window:<id>`, `update:<app>`, `backup` or `boot`; `state` is `waits`, `open`, `running`, `done`, `failed` or `ended`; `done` and the two times are null where nobody knows. Read the times as `Int`, not as `Date`.
- An activity that the app starts is registered with `"kind": "activity"`, its address and its `about`. From then on moi sends what changes, and its end.
- With `"kind": "activity_start"`, and in `wants` what may start, moi starts one when it begins. The app then registers its address as above.
- `version` grows. One that isn't higher than what is shown is old.
