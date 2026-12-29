//! The commands behind the app's buttons and pages: `moi apps`, `moi metrics`, `moi adguard`, `moi app`,
//! and what `moi monitors` and `moi secret` do for one app and one secret.
//!
//! Spec: ARCHITECTURE.md § The app (The buttons). The app does nothing the terminal can't: each button
//! runs one of these, or one there already was.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Subcommand;
use serde_json::json;

use super::{Cli, print_json};
use crate::app::{apps, devices, metrics};
use crate::config::Loaded;
use crate::error::Error;
use crate::host::Host;
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{self, Change, Place};

#[derive(Debug, Subcommand)]
pub enum AppsCommand {
    /// Stop an app's containers and start them again
    Restart {
        /// The app, as `moi apps` lists it
        app: String,
    },
    /// Stop an app: it stays off, also after a reboot, until it is started; nothing rings for it
    Stop {
        /// The app, as `moi apps` lists it
        app: String,
    },
    /// Start an app that was stopped
    Start {
        /// The app, as `moi apps` lists it
        app: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum AdguardCommand {
    /// What AdGuard Home answered and blocked in the last day
    Status,
}

#[derive(Debug, Subcommand)]
pub enum AppCommand {
    /// A link, good once and for ten minutes, that opens the page where you choose a passcode: the first
    /// time, and when you forgot it. Nothing else is lost
    Passcode,
    /// The devices that ring, the browsers signed in, and the API tokens
    Devices {
        #[command(subcommand)]
        action: Option<DevicesCommand>,
    },
    /// The demo: every page, state and movement of the app on an invented server, at `/demo`
    Demo {
        /// on: anybody who has the address may open it; it holds nothing of this server. off: it is gone.
        /// Without it: whether it is on
        #[arg(value_enum)]
        to: Option<Switch>,
    },
    /// moi-app: the app's and the connector's front door, as moi-app.service runs it
    #[command(hide = true)]
    Serve {
        /// Where to listen: only an address of this machine
        #[arg(long, default_value = "127.0.0.1:8471")]
        listen: String,
        /// Answer here rather than through the daemon, served from this origin (a fixture server)
        #[arg(long, value_name = "ORIGIN")]
        here: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Debug, Subcommand)]
pub enum DevicesCommand {
    /// Send a device a test push
    Test {
        /// The device's id, from `moi app devices`
        device: String,
    },
    /// Take away an app you let in, or sign a device out
    Remove {
        /// Its id, from `moi app devices`
        id: String,
    },
}

struct With {
    loaded: Loaded,
    db: Db,
}

fn with(cli: &Cli, host: &dyn Host) -> Result<With, Error> {
    let loaded = crate::config::load(host, &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host)?;
    let db = state.open_db(host)?;
    Ok(With { loaded, db })
}

fn share(up: Option<f64>) -> String {
    up.map_or_else(|| "–".into(), |up| format!("{:.1} %", (up * 1000.0).floor() / 10.0))
}

pub(super) fn apps(
    cli: &Cli,
    action: Option<&AppsCommand>,
    host: &Arc<dyn Host>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    let list = apps::list(host, &w.loaded, &w.db).map_err(Error::Usage)?;
    let Some(action) = action else {
        if cli.json {
            print_json(out, &json!({ "ok": true, "apps": list }));
            return Ok(());
        }
        if list.is_empty() {
            writeln!(out, "No app has a name yet: `moi route add` gives a running app one.")?;
        }
        let wide = |f: fn(&apps::App) -> usize| list.iter().map(f).max().unwrap_or(0);
        let (name, address) = (wide(|a| a.name.chars().count()), wide(|a| a.address.chars().count()));
        for a in &list {
            let state = json!(a.state).as_str().unwrap_or_default().to_string();
            let newer = a.next.as_ref().map(|n| format!(", {n} is ready")).unwrap_or_default();
            let why = a.why.as_ref().map(|w| format!("  {w}")).unwrap_or_default();
            writeln!(
                out,
                "{:name$}  {:address$}  {state:9}  {:>7} of the last day  {}{newer}{why}",
                a.name,
                a.address,
                share(a.up24),
                a.version
            )?;
        }
        return Ok(());
    };
    let (AppsCommand::Restart { app } | AppsCommand::Stop { app } | AppsCommand::Start { app }) = action;
    let app = apps::named(&list, app).map_err(Error::Usage)?;
    if app.parts.is_empty() {
        return Err(Error::Usage(format!("{} runs without a container, so moi can't do that", app.name)));
    }
    let (changed, said) = match action {
        AppsCommand::Restart { .. } => (apps::restart(host, &w.db, &app), "runs again"),
        AppsCommand::Stop { .. } if app.state == apps::State::Stopped => {
            writeln!(out, "{} is stopped already: nothing was changed.", app.name)?;
            return Ok(());
        }
        AppsCommand::Stop { .. } => (apps::stop(host, &w.db, &app), "is stopped"),
        AppsCommand::Start { .. } => (apps::start(host, &w.db, &app), "runs"),
    };
    talk::changed(host.as_ref(), changed.map_err(Error::Usage)?);
    if cli.json {
        print_json(out, &json!({ "ok": true, "app": app.id }));
    } else {
        writeln!(out, "{} {said}.", app.name)?;
    }
    Ok(())
}

pub(super) fn metrics(cli: &Cli, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    let mut before = metrics::Counters::default();
    let _ = metrics::now(host.as_ref(), &mut before);
    host.sleep(std::time::Duration::from_millis(500));
    let now = metrics::now(host.as_ref(), &mut before);
    let graphs: Vec<(&str, metrics::Graph)> = ["mem", "cpu", "heat"]
        .into_iter()
        .filter_map(|m| Some((m, metrics::graph(host, &w.loaded, &w.db, m, "24h", None).ok()?)))
        .collect();
    if cli.json {
        let mut doc = metrics::as_json(&now, &graphs);
        doc["ok"] = json!(true);
        print_json(out, &doc);
        return Ok(());
    }
    let say =
        |n: Option<f64>, unit: &str, digits: usize| n.map_or_else(|| "–".into(), |n| format!("{n:.digits$} {unit}"));
    let day = |metric: &str| {
        let values = graphs.iter().find(|(m, _)| *m == metric).map(|(_, g)| g.values.iter().flatten().copied());
        let all: Vec<f64> = values.into_iter().flatten().collect();
        let (low, high) = (all.iter().copied().reduce(f64::min), all.iter().copied().reduce(f64::max));
        low.zip(high).map_or_else(String::new, |(l, h)| format!("  {l:.0} to {h:.0} in the last day"))
    };
    let of = now.mem_max.map_or_else(String::new, |m| format!(" of {m:.0} GB"));
    writeln!(out, "Memory     {}{of}{}", say(now.mem, "GB", 1), day("mem"))?;
    writeln!(out, "Processor  {}{}", say(now.cpu, "%", 0), day("cpu"))?;
    writeln!(out, "Heat       {}{}", say(now.heat, "°C", 0), day("heat"))?;
    Ok(())
}

pub(super) fn adguard(cli: &Cli, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    let state = StateDir::new(PathBuf::from(&w.loaded.config.state.dir));
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let cx = crate::routes::Cx { host, loaded: &w.loaded, state: &state, db: &w.db };
    let (_, client) = crate::house::session(&cx, &docker).map_err(Error::Usage)?;
    let s = client.stats().map_err(|e| Error::Usage(e.to_string()))?;
    if cli.json {
        print_json(out, &json!({ "ok": true, "last_day": s }));
        return Ok(());
    }
    #[allow(clippy::cast_precision_loss)] // questions of a day
    let part = if s.questions == 0 { 0.0 } else { 100.0 * s.blocked as f64 / s.questions as f64 };
    writeln!(out, "Blocked    {part:.0} %, {} of {} questions in the last day", s.blocked, s.questions)?;
    if let Some(ms) = s.answers_ms {
        writeln!(out, "Answers    in {ms:.0} ms")?;
    }
    writeln!(out, "Devices    {}", s.devices)?;
    for (name, n) in &s.most {
        writeln!(out, "  {n:>6}  {name}")?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, clap::Subcommand)]
pub enum TerminalCommand {
    /// Answer moi-app over the socket systemd hands over (run by systemd)
    Serve,
}

/// `moi terminal serve`: moi-terminal's loop.
pub(super) fn terminal(host: &Arc<dyn Host>) -> Result<(), Error> {
    let listener = host.handed_socket().map_err(|e| Error::host("cannot take moi-terminal's socket", e))?;
    crate::app::terminal::serve(listener.as_ref(), &Arc::new(crate::app::terminal::Shells::new(Arc::clone(host))));
    Ok(())
}

fn passcode(cli: &Cli, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    if !w.loaded.config.app.enabled {
        return Err(Error::Usage("moi's app is off: `moi init app` sets it up".into()));
    }
    let name = crate::mcp::app::hostname(&w.loaded)
        .ok_or_else(|| Error::Usage("moi's app has no name: `moi init app` gives it one".into()))?;
    let link = crate::mcp::auth::link(host.as_ref(), &w.db, &name).map_err(Error::Usage)?;
    if cli.json {
        print_json(out, &json!({ "ok": true, "link": link, "seconds": crate::mcp::auth::SETUP }));
        return Ok(());
    }
    writeln!(out, "Open this and choose your passcode. It works once, for ten minutes:\n\n  {link}\n")?;
    // for a phone's camera, where somebody looks at it
    if host.at_terminal()
        && let Some(code) = crate::qr::encode(&link)
    {
        writeln!(out, "{}", crate::qr::drawn(&code))?;
    }
    writeln!(out, "Your devices, passkeys and tokens stay as they are.")?;
    Ok(())
}

fn demo(cli: &Cli, to: Option<Switch>, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    if !w.loaded.config.app.enabled {
        return Err(Error::Usage("moi's app is off, and its demo with it: `moi init app` sets it up".into()));
    }
    let name = crate::mcp::app::hostname(&w.loaded)
        .ok_or_else(|| Error::Usage("moi's app has no name: `moi init app` gives it one".into()))?;
    let (was, on) = (w.loaded.config.app.demo, to.map_or(w.loaded.config.app.demo, |to| to == Switch::On));
    // said again it is put right again: the path at Cloudflare too
    if to.is_some() {
        crate::init::app::demo(host, &cli.paths(), &w.db, &name, on)?;
    }
    if cli.json {
        print_json(out, &json!({ "ok": true, "demo": on, "changed": was != on }));
    } else if on {
        writeln!(
            out,
            "The demo is on: https://{name}/demo, for anybody who has the address. `moi app demo off` takes it away."
        )?;
    } else {
        writeln!(out, "The demo is off. `moi app demo on` shows every page of the app on an invented server.")?;
    }
    Ok(())
}

pub(super) fn app(cli: &Cli, action: &AppCommand, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let action = match action {
        AppCommand::Serve { listen, here } => {
            return crate::mcp::serve::run(host, &cli.paths(), listen, here.as_deref())
                .map_err(|e| Error::host(format!("cannot serve on {listen}"), e));
        }
        AppCommand::Demo { to } => return demo(cli, *to, host, out),
        AppCommand::Passcode => return passcode(cli, host, out),
        AppCommand::Devices { action } => action,
    };
    let w = with(cli, host.as_ref())?;
    let now = crate::host::unix_seconds(host.now());
    match action {
        None => {
            let (ring, tokens) = (devices::all(&w.db), devices::tokens(&w.db));
            let signed_in = devices::sessions(&w.db);
            if cli.json {
                let ring: Vec<_> = ring
                    .iter()
                    .map(|d| json!({ "id": d.id, "name": d.name, "last_push": d.pushed, "rings": d.failed.is_none(), "down": d.down }))
                    .collect();
                let signed: Vec<_> = signed_in
                    .iter()
                    .map(|s| json!({ "id": &s.hash[..12], "name": s.device, "since": s.made, "browser": s.browser, "used": s.used, "passkey": s.passkey.is_some() }))
                    .collect();
                let tokens: Vec<_> = tokens
                    .iter()
                    .map(|t| json!({ "id": t.id, "name": t.name, "starts": t.starts, "used": t.used }))
                    .collect();
                print_json(out, &json!({ "ok": true, "devices": ring, "signed_in": signed, "tokens": tokens }));
                return Ok(());
            }
            let ago = |at: Option<i64>| {
                at.map_or_else(|| "never".into(), |at| format!("{} ago", crate::mcp::words::left(now - at)))
            };
            if ring.is_empty() {
                writeln!(out, "No device rings: open moi's app on your phone and turn its pushes on in Settings.")?;
            }
            for d in &ring {
                let off = if d.failed.is_some() { ", takes none any more" } else { "" };
                writeln!(out, "{}  {}  rings, last push {}{off}", d.id, d.name, ago(d.pushed))?;
            }
            for s in &signed_in {
                writeln!(out, "{}  {}  signed in, used {}", s.id(), s.name(), ago(Some(s.used)))?;
            }
            for t in &tokens {
                writeln!(out, "{}  {}  token {}…, used {}", t.id, t.name, t.starts, ago(t.used))?;
            }
            Ok(())
        }
        Some(DevicesCommand::Test { device }) => {
            let name = crate::mcp::app::hostname(&w.loaded)
                .ok_or_else(|| Error::Usage("moi's app has no name: `moi init app` gives it one".into()))?;
            crate::app::push::test(host, &w.db, &format!("https://{name}"), device).map_err(Error::Usage)?;
            writeln!(out, "Sent: it rings in a moment.")?;
            Ok(())
        }
        Some(DevicesCommand::Remove { id }) => {
            let session =
                devices::sessions(&w.db).into_iter().find(|s| s.hash.starts_with(id.as_str()) && id.len() >= 12);
            let what = if let Some(s) = session {
                devices::sign_out(&w.db, &s.hash);
                s.name()
            } else {
                let name = devices::tokens(&w.db).into_iter().find(|t| t.id == *id).map(|t| t.name);
                let gone = devices::remove_token(&w.db, id);
                name.filter(|_| gone)
                    .ok_or_else(|| Error::Usage(format!("nobody has the id {id}: `moi app devices` lists them")))?
            };
            talk::changed(
                host.as_ref(),
                Change::new(Place::Server, format!("{what}, in moi's app"), "you asked for it")
                    .before("let in")
                    .after("out: it signs in again to use moi")
                    .undo("none: it signs in again"),
            );
            Ok(())
        }
    }
}

/// `moi monitors pause|resume <app>`: whether Uptime Kuma asks an app.
pub(super) fn watch(cli: &Cli, app: &str, on: bool, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    let list = apps::list(host, &w.loaded, &w.db).map_err(Error::Usage)?;
    let app = apps::named(&list, app).map_err(Error::Usage)?;
    let Some(id) = app.monitor_id else {
        return Err(Error::Usage(format!("Uptime Kuma has no monitor for {}, so nothing was changed", app.name)));
    };
    if (app.state != apps::State::Unwatched) == on {
        let is = if on { "watched" } else { "not watched" };
        writeln!(out, "{} is {is} already: nothing was changed.", app.name)?;
        return Ok(());
    }
    let mut kuma = crate::secret::kuma_login(host, &w.loaded.config, &w.loaded.paths, !cli.json)?;
    let done = if on { kuma.resume(id) } else { kuma.pause(id) };
    done.map_err(Error::Monitors)?;
    let (before, after) = ("paused: nothing rings for it", "watching");
    let (before, after) = if on { (before, after) } else { (after, before) };
    let undo =
        if on { format!("`moi monitors pause {}`", app.id) } else { format!("`moi monitors resume {}`", app.id) };
    talk::changed(
        host.as_ref(),
        Change::new(Place::Kuma, format!("monitor of {}", app.name), "you asked for it")
            .before(before)
            .after(after)
            .undo(undo),
    );
    Ok(())
}

/// How long an app is muted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum MuteFor {
    /// One hour
    #[value(name = "1h")]
    Hour,
    /// Until 08:00 in the morning
    Morning,
    /// Until it is up again
    Up,
}

/// `moi monitors mute|unmute <app>`: whether it rings while it is down.
pub(super) fn mute(
    cli: &Cli,
    app: &str,
    how: Option<MuteFor>,
    host: &Arc<dyn Host>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let w = with(cli, host.as_ref())?;
    let list = apps::list(host, &w.loaded, &w.db).map_err(Error::Usage)?;
    let app = apps::named(&list, app).map_err(Error::Usage)?;
    let now = crate::host::unix_seconds(host.now());
    let zone = crate::daemon::zone::load(host.as_ref());
    let (until, words) = match how {
        None => (None, String::new()),
        Some(MuteFor::Hour) => (Some(now + 3600), "for 1 hour".to_string()),
        Some(MuteFor::Morning) => {
            // the next 08:00 that is a night away
            let local = zone.to_local(now + 4 * 3600);
            let day = local.div_euclid(86_400) + i64::from(local.rem_euclid(86_400) >= 8 * 3600);
            (Some(zone.to_utc(day * 86_400 + 8 * 3600)), "until 08:00".to_string())
        }
        Some(MuteFor::Up) => (Some(0), "until it is up".to_string()),
    };
    if until.is_none() && !apps::is_muted(&w.db, &app.id, now) {
        writeln!(out, "{} rings already: nothing was changed.", app.name)?;
        return Ok(());
    }
    apps::mute(&w.db, &app.id, until);
    let change = Change::new(Place::Server, format!("whether {} rings", app.name), "you asked for it");
    talk::changed(
        host.as_ref(),
        if until.is_some() {
            change
                .before("your phone rings when it is down")
                .after(format!("muted {words}: it still shows as down"))
                .undo(format!("`moi monitors unmute {}`", app.id))
        } else {
            change
                .before("muted")
                .after("your phone rings when it is down")
                .undo(format!("`moi monitors mute {}`", app.id))
        },
    );
    Ok(())
}

/// `moi secret show <name>`: at a terminal, or in the app after the passkey; never to a session.
pub(super) fn show(cli: &Cli, name: &str, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    if host.session() || !host.at_terminal() {
        return Err(Error::Usage(
            "a secret is shown at the server's terminal only, or in moi's app after your passkey".into(),
        ));
    }
    let paths = cli.paths();
    let value = crate::config::secret_named(host.as_ref(), &paths, name)
        .ok_or_else(|| Error::Usage(format!("moi has no secret {name}: `moi secret list` names them")))?;
    if cli.json {
        print_json(out, &json!({ "ok": true, "name": name, "value": value.expose() }));
    } else {
        writeln!(out, "{}", value.expose())?;
    }
    Ok(())
}
