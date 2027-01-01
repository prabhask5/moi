//! What the app's buttons do: each is a moi command, run as at the terminal, or an answer only the user
//! gives (an approval, a window, who may come in).
//!
//! Spec: ARCHITECTURE.md § The app (The buttons). What is risky needs the passcode with it, or a passkey
//! that was asked for this one thing: the challenge is made for the act and what it is about, so an
//! answer to one cannot be used for another. moi refuses it otherwise, whatever the page shows. What takes longer than a
//! moment goes on by itself: the page sees how far it is, and is told if it fails.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use super::api::Who;
use super::live::Doing;
use super::state::fresh;
use super::{apps, devices};
use crate::docker::Docker;
use crate::mcp::app::{Cx, Here};
use crate::mcp::approvals;

/// How long a page waits for something to end: what takes longer goes on without it.
const SOON: Duration = Duration::from_millis(900);

/// The changes being undone now, by their codes.
static UNDOING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What is being undone now.
#[must_use]
pub fn undoing() -> Vec<String> {
    UNDOING.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Every button there is, with what it is about; the API's description holds each.
pub const ALL: &[&str] = &[
    "answer",
    "approve",
    "app devices test",
    "apps restart",
    "apps start",
    "apps stop",
    "backup",
    "context share",
    "context share revoke",
    "context share new-address",
    "deny",
    "device out",
    "devbox sleep",
    "devbox update",
    "devbox wake",
    "log earlier",
    "mcp revoke",
    "monitors mute",
    "monitors pause",
    "monitors resume",
    "passkey remove",
    "push down",
    "secret set",
    "secret show",
    "terminal",
    "token make",
    "token stop",
    "undo",
    "updates now",
    "window end",
    "window more",
    "window root",
];

/// The buttons that let others in or out: a token alone doesn't press them, only with the passcode in the
/// same request. A passkey's answer is none here: an app has no page to ask for one.
pub const OWNER: &[&str] = &["device out", "passkey remove", "token make", "token stop"];

/// The buttons about the browser that presses them, which no token has.
pub const BROWSER: &[&str] = &["push down"];

/// What is not done a second time while the very same is at work, whoever pressed again and on whichever device: a
/// command that takes a while, and answers with nothing that a second one would need.
const ONCE: &[&str] = &[
    "answer",
    "apps restart",
    "apps start",
    "apps stop",
    "backup",
    "devbox sleep",
    "devbox update",
    "devbox wake",
    "monitors mute",
    "monitors pause",
    "monitors resume",
    "updates now",
];

/// What an act needs to be proven for: `None` where it needs no proof. What it is about is part of it,
/// so that a passkey asked for one is worth nothing for another.
#[must_use]
pub fn risky(what: &str, about: &Value) -> Option<String> {
    let of = |key: &str| about[key].as_str().unwrap_or_default().to_string();
    let about = match what {
        "answer" if about["yes"] == true => of("id"),
        "window more" => of("grant"),
        "window root" => format!("{}:{}", of("grant"), about["hours"].as_u64().unwrap_or(0)),
        "secret show" | "secret set" | "passkey remove" | "approve" => of("id"),
        "undo" => of("code"),
        "token make" | "terminal" => String::new(),
        _ => return None,
    };
    Some(if about.is_empty() { what.to_string() } else { format!("{what}:{about}") })
}

/// A button and what it is about, as the state names what is at work: `apps stop:jellyfin`.
#[must_use]
pub fn named(what: &str, about: &Value) -> String {
    let of = ["id", "app", "grant", "code", "device"].iter().find_map(|key| about[key].as_str());
    of.map_or_else(|| what.to_string(), |of| format!("{what}:{of}"))
}

/// Do what a button asks. What was proven was checked before. Until it is done, and in the state, the state
/// says that it is at work, on every page that is open; the answer has the turn from which on it does not.
///
/// # Errors
/// What went wrong, in words the page shows.
pub fn act(here: &Here<'_>, who: &Who, what: &str, about: &Value) -> Result<Value, String> {
    let mut answer = match here.cx.live.does(named(what, about), about.to_string(), ONCE.contains(&what)) {
        Some(doing) => done(here, who, what, about, doing)?,
        // it is at work already: whoever pressed again waits for the same end
        None => json!({}),
    };
    answer["turn"] = json!(here.cx.live.turns());
    Ok(answer)
}

fn done(here: &Here<'_>, who: &Who, what: &str, about: &Value, doing: Doing) -> Result<Value, String> {
    let text = |key: &str| -> Result<&str, String> {
        about[key].as_str().filter(|t| !t.is_empty()).ok_or_else(|| format!("moi was not told which {key}"))
    };
    let live = &here.cx.live;
    let ok = Ok(json!({}));
    match what {
        "apps restart" | "apps start" | "apps stop" => {
            let app = text("app")?;
            let mut words = what.split(' ').map(str::to_string).collect::<Vec<_>>();
            words.push(app.to_string());
            run(here, who, doing, vec![words], &["apps", "logs"])
        }
        "updates now" => updates(here, who, doing, about),
        "monitors pause" | "monitors resume" => {
            let verb = what.trim_start_matches("monitors ");
            run(here, who, doing, vec![words(&["monitors", verb, text("app")?])], &["apps", "checks", "logs"])
        }
        "monitors mute" => {
            let app = text("app")?;
            let line = match about["for"].as_str() {
                Some("off") => words(&["monitors", "unmute", app]),
                Some(how @ ("1h" | "morning" | "up")) => words(&["monitors", "mute", app, "--for", how]),
                _ => return Err("moi mutes for an hour, until the morning, or until it is up".into()),
            };
            run(here, who, doing, vec![line], &["apps", "logs"])
        }
        "answer" => {
            let id = text("id")?;
            let name = id.split_once(':').map_or(id, |(_, name)| name);
            let line = if about["yes"] == true { words(&["clean", "--only", id]) } else { words(&["keep", name]) };
            run(here, who, doing, vec![line], &["server", "logs"])
        }
        "backup" => run(here, who, doing, vec![words(&["backup"])], &["backups", "logs", "server"]),
        "undo" => undo(here, who, doing, text("code")?),
        "log earlier" => {
            live.show_earlier();
            fresh(here.cx, &["logs"]);
            ok
        }
        "devbox wake" => run(here, who, doing, vec![words(&["devbox", "wake"])], &["devbox", "logs"]),
        "devbox sleep" => run(here, who, doing, vec![words(&["devbox", "sleep", "--yes"])], &["devbox", "logs"]),
        "devbox update" => {
            crate::devbox::updating(Some(true));
            run(here, who, doing, vec![words(&["devbox", "update", "--yes"])], &["devbox", "logs"])
        }
        "secret show" => show(here, who, text("id")?),
        "secret set" => set(here, who, text("id")?, about["value"].as_str().unwrap_or_default()),
        "context share" => share(here, who),
        "context share revoke" => {
            let id = text("id")?;
            let links = crate::context::link::all_open(&here.db, here.now);
            let link =
                links.iter().find(|l| crate::mcp::store::hash(&l.key)[..12] == *id).ok_or("that link is over")?;
            let ended = if crate::context::link::now(&here.db).is_some_and(|l| l.id() == link.key) {
                crate::context::link::close(&here.db, here.now).map(|_| ())
            } else {
                crate::context::share::revoke_one(&here.cx.host, &here.loaded.config, &here.db, &link.key)
            };
            ended.map_err(|e| here.loaded.masker.mask(&e.to_string()))?;
            fresh(here.cx, &["links"]);
            ok
        }
        "context share new-address" => {
            whole(here.cx, &who.words(), &words(&["context", "share", "--new-address", "--json"]))?;
            fresh(here.cx, &["links", "logs"]);
            ok
        }
        // what only the user answers
        "deny" => {
            let reason = about["reason"].as_str().map(|r| r.trim().chars().take(500).collect::<String>());
            approvals::deny(here, text("id")?, reason.as_deref().filter(|r| !r.is_empty()), "by you")?;
            live.stir();
            ok
        }
        "approve" => {
            let mut form = BTreeMap::new();
            form.insert("shown".to_string(), text("shown")?.to_string());
            if let Some(hours) = about["hours"].as_u64().filter(|h| *h > 0) {
                form.insert("window".to_string(), hours.to_string());
            }
            for (name, value) in about["secrets"].as_object().into_iter().flatten() {
                form.insert(format!("secret:{name}"), value.as_str().unwrap_or_default().to_string());
            }
            let job = approvals::approve(here, text("id")?, &form)?;
            live.stir();
            Ok(json!({ "job": job }))
        }
        "mcp revoke" => {
            approvals::end_grant(here, text("grant")?)?;
            live.stir();
            ok
        }
        "window end" => {
            let kind = if about["kind"] == "root" { "root" } else { "writes" };
            let window =
                here.store().window(text("grant")?, kind, here.now).ok().flatten().ok_or("that window is closed")?;
            approvals::end_window(here, &window.id);
            live.stir();
            ok
        }
        "window more" => {
            let window = here
                .store()
                .window(text("grant")?, "writes", here.now)
                .ok()
                .flatten()
                .ok_or("that window is closed")?;
            approvals::more(here, &window.id)?;
            live.stir();
            ok
        }
        "window root" => {
            approvals::open_root(here, text("grant")?, about["hours"].as_u64().unwrap_or(0))?;
            live.stir();
            ok
        }
        // this device, and who else may come in
        "push down" => {
            let session = who.session().ok_or("only a browser that is signed in rings")?;
            let on = about["on"] == true;
            let set = here.db.conn().execute("UPDATE app_devices SET down = ?2 WHERE session = ?1", (session, on));
            if set.map_err(|e| format!("it was not kept: {e}"))? == 0 {
                return Err("this device doesn't ring yet: let it ring first".into());
            }
            live.stir();
            ok
        }
        "app devices test" => {
            super::push::test(&here.cx.host, &here.db, &here.party.origin, text("device")?)?;
            live.stir();
            ok
        }
        "passkey remove" => {
            let (s, id) = (here.store(), text("id")?);
            let keys = s.passkeys().map_err(|e| e.to_string())?;
            if keys.len() <= 1 && super::passcode::shape(&here.db, here.now).is_none() {
                return Err("this is the only way in: choose a passcode before you remove it".into());
            }
            if !s.remove_passkey(id).map_err(|e| e.to_string())? {
                return Err("moi has no such passkey".into());
            }
            devices::passkey_gone(&here.db, id);
            let _ = s.call(here.now, "", "passkey", None, "you removed a passkey", None);
            here.keys_changed();
            live.stir();
            ok
        }
        // whoever proved it with the passcode: moi checked it, and moi-terminal takes its word
        "terminal" => Ok(json!({ "pass": super::terminal::pass_for_passcode(here.host())? })),
        "device out" => {
            let id = text("id")?;
            let all = devices::sessions(&here.db);
            let one = all.iter().find(|s| s.id() == id).ok_or("no device with this id is signed in")?;
            devices::sign_out(&here.db, &one.hash)?;
            super::terminal::close_all(here);
            live.stir();
            ok
        }
        "token make" => {
            let name = about["name"].as_str().unwrap_or_default();
            let (made, token) = devices::make_token(here.host(), &here.db, name, here.now)?;
            live.stir();
            Ok(json!({ "id": made.id, "name": made.name, "token": token, "address": here.party.origin }))
        }
        "token stop" => {
            if !devices::remove_token(&here.db, text("id")?)? {
                return Err("moi has no such token".into());
            }
            super::terminal::close_all(here);
            live.stir();
            ok
        }
        _ => Err("moi knows no such button".into()),
    }
}

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|w| (*w).to_string()).collect()
}

/// Run commands of moi's one after another, named `you, iPhone` in the log. Waits a moment: what is
/// over by then answers with how it went, what is not goes on, and the device is told if it fails.
fn run(
    here: &Here<'_>,
    who: &Who,
    doing: Doing,
    lines: Vec<Vec<String>>,
    touches: &'static [&'static str],
) -> Result<Value, String> {
    let (cx, by, device) = (here.cx.clone(), who.words(), who.key().to_string());
    let (tell, told) = mpsc::channel();
    std::thread::Builder::new()
        .name("moi-app-act".into())
        .spawn(move || {
            let mut ended = Ok(());
            for line in &lines {
                if let Err(e) = command(&cx, &by, line) {
                    ended = Err(e);
                }
                fresh(&cx, touches);
                cx.live.stir();
            }
            if lines.iter().any(|l| l.starts_with(&words(&["devbox", "update"]))) {
                crate::devbox::updating(Some(false));
            }
            // whoever still waits hears how it went; whoever does not is told, before it is no longer at work
            if let Err(e) = &ended
                && tell.send(ended.clone()).is_err()
            {
                cx.live.trouble(&device, doing.what(), e);
            }
            drop(doing);
            let _ = tell.send(ended);
        })
        .map_err(|e| e.to_string())?;
    match told.recv_timeout(SOON) {
        Ok(Ok(())) | Err(mpsc::RecvTimeoutError::Timeout) => Ok(json!({})),
        Ok(Err(e)) => Err(e),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("it stopped on an error inside moi".into()),
    }
}

/// One command, as at the terminal but asking nothing. The error is what the page shows.
fn command(cx: &Cx, by: &str, line: &[String]) -> Result<String, String> {
    whole(cx, by, line).map(|said| crate::redact::text(&said))
}

/// The same with its answer as it is, for the one whose answer is a key itself: a context link is signed, and
/// masked it opens nothing. What went wrong is masked here too.
fn whole(cx: &Cx, by: &str, line: &[String]) -> Result<String, String> {
    let mut args = vec![
        "--config".to_string(),
        cx.paths.config.display().to_string(),
        "--secrets".to_string(),
        cx.paths.secrets.display().to_string(),
    ];
    args.extend(line.iter().cloned());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let cli = crate::cli::parse(&args)?;
    let mut out = Vec::new();
    let label = format!("{by}: {}", cli.command.label());
    let (result, _) = crate::cli::execute_by(&cli, Arc::clone(&cx.host), &mut out, &label);
    let said = String::from_utf8_lossy(&out).into_owned();
    match result {
        Ok(()) => Ok(said),
        // a command that worked and found problems said them itself
        Err(crate::error::Error::ProblemsFound) => {
            let said = crate::redact::text(&said);
            Err(said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("it did not work").to_string())
        }
        Err(e) => Err(crate::redact::text(&e.to_string())),
    }
}

/// Update an app, or every app that has something newer, one after another.
fn updates(here: &Here<'_>, who: &Who, doing: Doing, about: &Value) -> Result<Value, String> {
    let list = apps::list(&here.cx.host, &here.loaded, &here.db)?;
    let wanted: Vec<&apps::App> = match about["app"].as_str() {
        Some(id) => vec![list.iter().find(|a| a.id == id).ok_or("no app has this name")?],
        None => list.iter().filter(|a| a.next.is_some() && a.updates && a.state != apps::State::Stopped).collect(),
    };
    let kept = crate::updates::Kept::load(&here.db);
    let docker = Docker::new(Arc::clone(&here.cx.host));
    let ones = crate::updates::list(&here.cx.host, &docker, &here.loaded.config)?;
    let mut lines = Vec::new();
    for app in wanted {
        let container = app.parts.first().cloned().unwrap_or_default();
        let one = crate::updates::named(&ones, &container).ok_or("moi does not update it")?;
        // a new release of a tag the compose file pins is written into it: that is another command
        let bumps = kept.apps.get(&one.key).is_some_and(|k| k.newer.as_ref().is_none_or(|n| n.waits.is_some()));
        lines.push(if bumps {
            words(&["updates", "bump", &one.container, "--yes"])
        } else {
            words(&["updates", "now", &one.container])
        });
    }
    if lines.is_empty() {
        return Err("everything is up to date".into());
    }
    run(here, who, doing, lines, &["apps", "logs"])
}

fn undo(here: &Here<'_>, who: &Who, doing: Doing, code: &str) -> Result<Value, String> {
    let state = crate::state::StateDir::new(std::path::PathBuf::from(&here.loaded.config.state.dir));
    let db = state.open_db(here.host()).map_err(|e| e.to_string())?;
    {
        let mut all = UNDOING.lock().unwrap_or_else(PoisonError::into_inner);
        // pressed twice, it is undone once
        if all.iter().any(|c| c == code) {
            return Ok(json!({}));
        }
        crate::undo::ready(here.host(), &db, code)?;
        all.push(code.to_string());
    }
    here.cx.live.stir();
    let (cx, by, device, code) = (here.cx.clone(), who.words(), who.key().to_string(), code.to_string());
    std::thread::spawn(move || {
        let done = command(&cx, &by, &words(&["undo", &code, "--yes"]));
        UNDOING.lock().unwrap_or_else(PoisonError::into_inner).retain(|c| *c != code);
        if let Err(e) = done {
            cx.live.trouble(&device, doing.what(), &e);
        }
        fresh(&cx, &[]);
        drop(doing);
    });
    Ok(json!({}))
}

/// A secret's value, for the one who proved who they are. That it was shown is written down.
fn show(here: &Here<'_>, who: &Who, id: &str) -> Result<Value, String> {
    let entries = crate::secret::list(here.host(), &here.loaded.paths).map_err(|e| e.to_string())?;
    let entry = entries.iter().find(|e| e.name == id).ok_or("moi has no such secret")?;
    if entry.used_by.iter().any(|k| k.starts_with("backup.offsite.") || k.starts_with("bundle.")) {
        return Err("the keys to your backups are shown by `moi recovery-card`, at the terminal".into());
    }
    let value = crate::config::secret_named(here.host(), &here.loaded.paths, id).ok_or("moi can't read it")?;
    record(
        here,
        who,
        &format!("the secret {id}"),
        "kept in moi's secrets",
        "shown on this device",
        "none: it was only looked at",
        "moi secret show",
    )?;
    fresh(here.cx, &["logs"]);
    Ok(json!({ "value": value.expose() }))
}

/// Write down something the app did itself, as a command does.
fn record(
    here: &Here<'_>,
    who: &Who,
    what: &str,
    before: &str,
    after: &str,
    undo: &str,
    command: &str,
) -> Result<(), String> {
    let mut change = crate::talk::Change::new(crate::talk::Place::Server, what, "you asked for it in the app")
        .before(before)
        .after(after)
        .undo(undo);
    change.by = format!("{}: {command}", who.words());
    crate::talk::store(&here.db, here.host().now(), &[change]).map_err(|e| e.to_string())
}

/// A new value for a secret: tried first where the service can be asked; the old one stays until the
/// new one works.
fn set(here: &Here<'_>, who: &Who, id: &str, value: &str) -> Result<Value, String> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err("Type it first.".into());
    }
    let (host, paths) = (&here.cx.host, &here.loaded.paths);
    let entries = crate::secret::list(here.host(), paths).map_err(|e| e.to_string())?;
    let entry = entries.iter().find(|e| e.name == id).ok_or("moi has no such secret")?;
    crate::secret::trial(host, &here.loaded, &entry.used_by, value).map_err(|e| {
        format!("It was refused: {}. The old one stays.", here.loaded.masker.mask(&e).replace(value, "…"))
    })?;
    let by = format!("{}: moi secret set", who.words());
    let _by = crate::talk::by(by.clone());
    crate::secret::set(here.host(), paths, id, value, "you typed it in the app").map_err(|e| e.to_string())?;
    let changes = crate::undo::taken(here.host(), &by);
    crate::talk::store(&here.db, here.host().now(), &changes).map_err(|e| e.to_string())?;
    // what the services said of the old one says nothing of this one
    crate::secret::looked_again(host, &here.loaded, &here.db, &entry.used_by);
    fresh(here.cx, &["secrets", "logs", "server", "adguard"]);
    Ok(json!({}))
}

/// The context link, open for an hour from now, for a chat.
fn share(here: &Here<'_>, who: &Who) -> Result<Value, String> {
    let out = whole(here.cx, &who.words(), &words(&["context", "share", "--ttl", "1h", "--json"]))?;
    let answer: Value = serde_json::from_str(&out).map_err(|_| "the link was not made".to_string())?;
    fresh(here.cx, &["links", "logs"]);
    let made = |field: &str| answer["share"][field].as_str().ok_or("the link was not made");
    // the id is the one the state names the link by: what "Revoke" sends back
    Ok(json!({ "link": made("url")?, "id": &crate::mcp::store::hash(made("key")?)[..12] }))
}
