//! The house (ARCHITECTURE.md § The house): what moi keeps so that the people at home reach the
//! server's names — AdGuard Home's answers, the certificate for the names it answers with the
//! server's own address, the server's own DNS servers, and the look the daemon takes at all of it.
//!
//! AdGuard Home has no field for a mark on a rewrite, so the list of moi's own is kept here, in
//! `moi.db`, name and address; nothing that is not in that list is ever changed without a yes.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::adguard::{self, Added, Client, Found, Login, State};
use crate::certificate;
use crate::config::Loaded;
use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::proxy::{Paths as RoutePaths, Route, Scheme, To};
use crate::routes::{Book, Cx};
use crate::state::db::Db;
use crate::talk::{Change, Place};

const SETTING: &str = "house";
/// The secret AdGuard Home's password is kept as.
pub const SECRET: &str = "adguard_password";
/// Where moi's own AdGuard Home lives.
pub const DIR: &str = "/opt/services/adguard";
/// The owner of the ports moi opens for it, in the firewall's record.
pub const FIREWALL_OWNER: &str = "adguard";
/// How often the daemon looks.
pub const EVERY: Duration = Duration::from_secs(300);
/// The name the daemon asks AdGuard Home for, to see that it answers what it has to look up.
const PROBE: &str = "example.com";
/// moi's file for systemd-resolved, and the DNS servers the server itself asks.
pub const RESOLVED_FILE: &str = "/etc/systemd/resolved.conf.d/moi.conf";
pub const OWN_DNS: [&str; 2] = ["9.9.9.9", "1.1.1.1"];
const RESOLV_CONF: &str = "/etc/resolv.conf";
const RESOLVED_UPSTREAM: &str = "/run/systemd/resolve/resolv.conf";
/// The two names of devbox's gateway in the house: DevRex and the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gateway {
    /// `dev.<ending>`.
    Dev,
    /// `code.<ending>`.
    Code,
}

impl Gateway {
    pub const BOTH: [Gateway; 2] = [Gateway::Dev, Gateway::Code];

    /// The first part of its name.
    pub fn first(self) -> &'static str {
        match self {
            Gateway::Dev => "dev",
            Gateway::Code => "code",
        }
    }

    /// What answers there, for a person.
    pub fn what(self) -> &'static str {
        match self {
            Gateway::Dev => "DevRex",
            Gateway::Code => "the devbox's editor",
        }
    }

    /// The owner key of the route that leads from its name in the house to its public one.
    fn key(self) -> &'static str {
        match self {
            Gateway::Dev => "home:dev",
            Gateway::Code => "home:code",
        }
    }
}

/// What moi wrote down about the house.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The user said that moi uses the AdGuard Home that runs here (or moi installed it).
    pub in_use: bool,
    /// The user said no to installing one: not asked again until the group is named.
    pub declined: bool,
    /// AdGuard Home refused the login moi has: it is not tried again, because wrong logins lock the
    /// server's address out. `moi init` asks for the new one.
    pub login_refused: bool,
    /// The rewrites moi made: name and address.
    pub rewrites: Vec<(String, String)>,
    /// Names with a rewrite of somebody else's that the user keeps.
    pub theirs: Vec<String>,
    /// Names with a rewrite moi did not make that answers with this server already (a catch-all of
    /// the user's, `*.home`): it does the job, and nobody has said yet whether it is moi's to keep.
    pub alike: Vec<String>,
    /// How devices come to use AdGuard Home: `router`, `dhcp` or `none`.
    pub devices: Option<String>,
    /// What moi changed of systemd-resolved, for `moi uninstall`.
    pub resolved: Option<Resolved>,
    /// The name in the house that leads to DevRex.
    pub dev: Option<String>,
    /// The name in the house that leads to the editor.
    pub code: Option<String>,
    /// When the rewrites were last looked at in AdGuard Home (unix seconds; 0: not known).
    #[serde(default)]
    pub synced: i64,
    /// How AdGuard Home's DNS stood at the last look.
    pub dns: Option<Dns>,
    /// With AdGuard Home handing out the addresses, this server took its own as a lease from it at
    /// the last look: the address and since when.
    pub lease: Option<(String, i64)>,
    /// What `moi.db` held when this was loaded (`state::record`): no part of the record.
    #[serde(skip)]
    pub base: crate::state::record::Base,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resolved {
    /// moi switched the listener on port 53 off.
    pub stub_off: bool,
    /// Where `/etc/resolv.conf` led before moi pointed it elsewhere.
    pub link: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dns {
    pub ok: bool,
    pub said: String,
    /// Since when it stands so, and when it was last looked at (seconds since 1970).
    pub since: i64,
    pub looked: i64,
}

pub fn kept(db: &Db) -> Kept {
    crate::state::record::load(db, SETTING, |kept: &Kept| &kept.base)
}

/// The daemon's look at the house and the user's commands both keep it: what another kept since
/// this one was read stays (`state::record::save`).
pub fn keep(db: &Db, kept: &Kept) {
    crate::state::record::save(db, SETTING, kept, &kept.base);
}

// ------------------------------------------------------------------------------------- AdGuard Home

/// Whether the people at home are sent to this server for `name` (a name that ends in `ending`): yes
/// where moi does not use an AdGuard Home (nothing of it to wait for), else when a rewrite for the
/// name, or the ending's catch-all, answers with this server (moi's, or one alike of the user's).
pub fn answers_at_home(db: &Db, ending: &str, name: &str) -> bool {
    let kept = kept(db);
    if !kept.in_use {
        return true;
    }
    let catch_all = format!("*.{ending}");
    let wanted = |rewrite: &str| rewrite == name || rewrite == catch_all;
    kept.rewrites.iter().any(|(rewrite, _)| wanted(rewrite)) || kept.alike.iter().any(|rewrite| wanted(rewrite))
}

/// The AdGuard Home of this server: moi's own when there is one, else the first that runs.
pub fn adguard(host: &Arc<dyn Host>, docker: &Docker) -> Option<Found> {
    let mut found = adguard::find(host, docker).ok()?;
    found.sort_by_key(|f| !f.mine);
    found.into_iter().next()
}

/// The login moi has: `[adguard] username` and its password.
pub fn login(host: &dyn Host, loaded: &Loaded) -> Option<Login> {
    let config = &loaded.config.adguard;
    let password = config.password.clone().or_else(|| crate::config::secret_named(host, &loaded.paths, SECRET))?;
    Some(Login { username: config.username.clone()?, password: password.expose().to_string() })
}

/// Whether AdGuard Home takes this password for moi's login. Nothing is written down of a refusal.
///
/// # Errors
/// What it said.
pub fn takes(host: &Arc<dyn Host>, loaded: &Loaded, password: &str) -> Result<(), String> {
    let docker = Docker::new(Arc::clone(host));
    let found = adguard(host, &docker).ok_or("no AdGuard Home runs here")?;
    let login = login(host.as_ref(), loaded).map(|l| Login { password: password.to_string(), ..l });
    Client::sign_in(host, &found, login.as_ref()).map(|_| ()).map_err(|e| e.to_string())
}

/// A session with the AdGuard Home moi uses. The login is sent once; one that is refused is written
/// down and not sent again by anything but `moi init`.
///
/// # Errors
/// Why there is no session, in words for the user.
pub fn session(cx: &Cx<'_>, docker: &Docker) -> Result<(Found, Client), String> {
    let mut record = kept(cx.db);
    let Some(found) = adguard(cx.host, docker) else {
        return Err("no AdGuard Home runs here".to_string());
    };
    let login = login(cx.host.as_ref(), cx.loaded);
    match &found.state {
        State::NotSetUp => return Err("AdGuard Home is not set up yet: `moi init` does it".to_string()),
        State::NotAnswering(why) => return Err(format!("AdGuard Home does not answer ({why})")),
        State::NeedsLogin if login.is_none() => {
            return Err("moi has no login for AdGuard Home: `moi init` asks for it".to_string());
        }
        State::NeedsLogin if record.login_refused => {
            return Err(
                "AdGuard Home refused the login moi has, and it is not tried again: `moi init adguard` on this server asks for the new one".to_string(),
            );
        }
        State::NeedsLogin | State::Open => {}
    }
    match Client::sign_in(cx.host, &found, login.as_ref()) {
        Ok(client) => Ok((found, client)),
        Err(e) => {
            if matches!(e, adguard::Error::WrongLogin { .. }) {
                record.login_refused = true;
                keep(cx.db, &record);
            }
            Err(e.to_string())
        }
    }
}

/// The public names AdGuard Home answers with the server's own address: those the user said stay
/// in the house on the way (`moi route … --at-home direct`; DevRex's and the editor's, made by `moi devbox up`).
pub fn home_names(db: &Db) -> Vec<String> {
    let mut names: Vec<String> =
        Book::load(db).names.iter().filter(|e| e.public && e.home == Some(true)).map(|e| e.name.clone()).collect();
    names.sort();
    names
}

/// What a look at the house did and found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    /// What was done, for a person to read.
    pub lines: Vec<String>,
    /// What does not work, with what to do.
    pub problems: Vec<String>,
    /// Names whose rewrite in AdGuard Home is somebody else's, and nobody was there to ask.
    pub open: Vec<String>,
}

/// Asks the user about a rewrite that is not moi's: `Some(true)` replace it, `Some(false)` keep
/// it, `None` nobody answered. Where it answers with this server already (`to` is `address` alone),
/// `Some(true)` is moi keeping it as its own, as it is.
pub type AskRewrite<'a> = &'a mut dyn FnMut(&str, &[String], &str) -> Option<bool>;

/// Put the house right: the certificate for the names answered at home, then AdGuard Home's
/// rewrites — the two for the ending, and one for each such name the certificate covers. What moi
/// made and is no longer wanted goes; what is somebody else's is asked about through `ask`.
pub fn sync(cx: &Cx<'_>, docker: &Docker, ask: Option<AskRewrite<'_>>) -> Synced {
    sync_with(cx, docker, None, ask)
}

/// [`sync`] with a session that is open already (`moi init` has just signed in): AdGuard Home is
/// sent a login once a run.
pub fn sync_with(cx: &Cx<'_>, docker: &Docker, open: Option<&Client>, mut ask: Option<AskRewrite<'_>>) -> Synced {
    let mut done = Synced::default();
    let mut record = kept(cx.db);
    let names = home_names(cx.db);
    // the certificate first: AdGuard Home answers a public name with this server only once the
    // proxy can show a certificate browsers trust for it
    match certificate::ensure(cx, docker, &names, false) {
        Ok(certificate::Outcome::Made(lines) | certificate::Outcome::Removed(lines)) => done.lines.extend(lines),
        Ok(_) => {}
        Err(why) => done.problems.push(why),
    }
    let covered = certificate::kept(cx.db).names;
    if !record.in_use {
        if !names.is_empty() {
            done.problems.push(format!(
                "{} cannot be reached at home without leaving the home network: that takes AdGuard Home, which `moi init` sets up",
                names.join(", ")
            ));
        }
        return done;
    }
    let Some(lan) = crate::lan::look(cx.host.as_ref()) else {
        done.problems.push("this server's address on the home network could not be read (`ip route`)".to_string());
        return done;
    };
    let own;
    let client = match open {
        Some(client) => client,
        None => match session(cx, docker) {
            Ok((_, client)) => {
                own = client;
                &own
            }
            Err(why) => {
                done.problems.push(why);
                return done;
            }
        },
    };
    let address = IpAddr::V4(lan.address);
    // AdGuard Home hands out the addresses from inside this server: the server's own must not be one
    let lease = (record.devices.as_deref() == Some("dhcp") && crate::lan::fixed(cx.host.as_ref(), &lan) == Some(false))
        .then(|| {
            (
                lan.address.to_string(),
                record.lease.as_ref().map_or(crate::routes::unix(cx.host.as_ref()), |(_, since)| *since),
            )
        });
    let ending = crate::routes::ending(&cx.loaded.config).to_string();
    let mut wanted = vec![format!("*.{ending}"), ending.clone()];
    wanted.extend(names.iter().filter(|name| covered.contains(name)).cloned());
    // moi's own that are no longer wanted, or lead to an address this server no longer has
    let mut still = Vec::new();
    // taken out only to be made again at the new address: put back if that cannot be done
    let mut moved: Vec<(String, String)> = Vec::new();
    for (name, to) in std::mem::take(&mut record.rewrites) {
        if wanted.contains(&name) && to == address.to_string() {
            still.push((name, to));
            continue;
        }
        match to.parse().map(|to| client.remove_rewrite(&name, to)) {
            // one that was gone already is no change
            Ok(Ok(false)) if wanted.contains(&name) => moved.push((name.clone(), to.clone())),
            Ok(Ok(false)) => {}
            Ok(Ok(true)) if wanted.contains(&name) => {
                moved.push((name.clone(), to.clone()));
                crate::talk::changed(
                    cx.host.as_ref(),
                    Change::new(
                        Place::AdGuard,
                        format!("DNS rewrite {name}"),
                        format!("this server's address on the home network is no longer {to}"),
                    )
                    .before(format!("devices at home that ask for {name} get {to}"))
                    .undo("none needed: moi makes it again when a name needs it"),
                );
            }
            Ok(Ok(true)) => crate::talk::changed(
                cx.host.as_ref(),
                Change::new(
                    Place::AdGuard,
                    format!("DNS rewrite {name}"),
                    format!("nothing of moi's is called {name} any more"),
                )
                .before(format!("devices at home that ask for {name} get {to}"))
                .undo("none needed: moi makes it again when a name needs it"),
            ),
            Ok(Err(e)) => {
                done.problems.push(format!("{name} → {to} could not be taken out of AdGuard Home: {e}"));
                still.push((name, to));
            }
            Err(_) => {}
        }
    }
    record.rewrites = still;
    for name in &wanted {
        let recorded = record.rewrites.iter().any(|(n, _)| n == name);
        match client.add_rewrite(name, address) {
            Ok(Added::Added) => {
                if !recorded {
                    record.rewrites.push((name.clone(), address.to_string()));
                }
                record.theirs.retain(|n| n != name);
                record.alike.retain(|n| n != name);
                crate::talk::changed(cx.host.as_ref(), rewrite_made(name, address, &ending));
            }
            Ok(Added::Already) if recorded || record.theirs.contains(name) => {}
            // somebody else's that sends the name here already: it works, and is never a to-do
            Ok(Added::Already) => {
                let here = [address.to_string()];
                match ask.as_mut().and_then(|ask| ask(name, &here, &address.to_string())) {
                    Some(true) => {
                        record.rewrites.push((name.clone(), address.to_string()));
                        record.alike.retain(|n| n != name);
                        crate::talk::changed(
                            cx.host.as_ref(),
                            Change::new(
                                Place::AdGuard,
                                format!("DNS rewrite {name}"),
                                "you said moi keeps the rewrite you made, which sends the names here already",
                            )
                            .before(format!("{name} → {address}, yours"))
                            .after(format!("{name} → {address}, moi's: kept at this server's address, removed by `moi uninstall`"))
                            .undo("`moi init adguard` and answer no makes it yours again"),
                        );
                    }
                    Some(false) => {
                        record.theirs.push(name.clone());
                        record.alike.retain(|n| n != name);
                        done.lines.push(format!("kept as yours: AdGuard Home answers {name} with {address}, this server"));
                    }
                    None => {
                        if !record.alike.contains(name) {
                            record.alike.push(name.clone());
                        }
                    }
                }
            }
            Ok(Added::SwitchedOff) => done.problems.push(format!(
                "the rewrite {name} → {address} is switched off in AdGuard Home, and moi leaves it so: switch it on there (Filters → DNS rewrites)"
            )),
            Ok(Added::Elsewhere(_)) if record.theirs.contains(name) => {}
            Ok(Added::Elsewhere(to)) => {
                let answer = ask.as_mut().and_then(|ask| ask(name, &to, &address.to_string()));
                match answer {
                    Some(true) => match replace(cx, client, name, &to, address) {
                        Ok(copy) => {
                            record.rewrites.push((name.clone(), address.to_string()));
                            crate::talk::changed(
                                cx.host.as_ref(),
                                Change::new(
                                    Place::AdGuard,
                                    format!("DNS rewrite {name}"),
                                    "you said yes to moi's rewrite taking the place of the one that was there",
                                )
                                .before(format!("devices at home that ask for {name} get {}", to.join(", ")))
                                .after(format!("they get {address}, this server"))
                                .copy(copy.display().to_string())
                                .undo(crate::undo::command(crate::undo::Action::AdGuardRewrite {
                                    name: name.clone(),
                                    made: Some(address.to_string()),
                                    before: to.first().cloned(),
                                })),
                            );
                        }
                        Err(why) => done.problems.push(why),
                    },
                    Some(false) => {
                        record.theirs.push(name.clone());
                        done.lines.push(format!("kept: AdGuard Home answers {name} with {}", to.join(", ")));
                    }
                    None => done.open.push(format!(
                        "AdGuard Home answers {name} with {}, which moi did not make: `moi init adguard` on this server, at a terminal, asks whether {address} takes its place",
                        to.join(", ")
                    )),
                }
            }
            Err(e) => {
                // a rewrite that worked is never given up for one that cannot be made
                let back = moved.iter().find(|(n, _)| n == name).and_then(|(_, old)| {
                    let old: IpAddr = old.parse().ok()?;
                    client.add_rewrite(name, old).ok().map(|_| old)
                });
                match back {
                    Some(old) => {
                        record.rewrites.push((name.clone(), old.to_string()));
                        done.problems.push(format!(
                            "{name} → {address} could not be put into AdGuard Home ({e}), so {name} → {old} was put back"
                        ));
                    }
                    None => done.problems.push(format!("{name} → {address} could not be put into AdGuard Home: {e}")),
                }
            }
        }
    }
    let at = crate::routes::unix(cx.host.as_ref());
    keep_with(cx.db, |now| {
        now.rewrites.clone_from(&record.rewrites);
        now.theirs.clone_from(&record.theirs);
        now.alike.clone_from(&record.alike);
        now.lease = lease;
        now.synced = at;
    });
    done
}

/// Change the record as it is now: a session may have written to it meanwhile.
fn keep_with(db: &Db, change: impl FnOnce(&mut Kept)) {
    let mut now = kept(db);
    change(&mut now);
    keep(db, &now);
}

/// A rewrite moi made, as a change.
fn rewrite_made(name: &str, address: IpAddr, ending: &str) -> Change {
    let why = if name == ending || name == format!("*.{ending}") {
        format!("names at home end in .{ending}, and every one of them is answered with this server")
    } else {
        format!(
            "{name} stays at home on the way to this server: devices at home reach it without leaving the home network"
        )
    };
    Change::new(Place::AdGuard, format!("DNS rewrite {name}"), why)
        .before(format!("none: AdGuard Home had no rewrite for {name}"))
        .after(format!("devices at home that ask for {name} get {address}, this server"))
        .undo("none needed while moi wants it; `moi uninstall` asks about it")
}

/// Somebody else's rewrite goes, after a yes: a copy into the archive, then moi's in its place. The
/// path of the copy.
fn replace(cx: &Cx<'_>, client: &Client, name: &str, to: &[String], address: IpAddr) -> Result<PathBuf, String> {
    let now = crate::routes::unix(cx.host.as_ref());
    let dir = cx.state.archive().join("house");
    let file = dir.join(format!("{}-rewrite-{}.json", crate::archive::stamp_at(now), name.replace('*', "any")));
    let copy = serde_json::json!({ "name": name, "answers": to });
    cx.host
        .create_dir_all(&dir, 0o700)
        .and_then(|()| cx.host.write(&file, copy.to_string().as_bytes(), 0o600))
        .map_err(|e| format!("cannot keep a copy of the rewrite in {}: {e}; nothing was changed", file.display()))?;
    for answer in to {
        client.remove_rewrite_to(name, answer).map_err(|e| e.to_string())?;
    }
    match client.add_rewrite(name, address) {
        Ok(Added::Added | Added::Already) => Ok(file),
        Ok(other) => Err(format!("AdGuard Home did not take {name} → {address}: {other:?}")),
        Err(e) => Err(e.to_string()),
    }
}

// ------------------------------------------------------------------------------- the daemon's look

/// What the daemon's look found, for its log line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Looked {
    pub said: Vec<String>,
    pub problems: Vec<String>,
}

/// The daemon's job `house`: AdGuard Home answers (written down for the screen), the rewrites and
/// the certificate are as they should be, and the router's port for devbox is open.
pub fn look(cx: &Cx<'_>, docker: &Docker) -> Looked {
    let now = crate::routes::unix(cx.host.as_ref());
    let mut looked = Looked::default();
    let record = kept(cx.db);
    if record.in_use || !home_names(cx.db).is_empty() || certificate::kept(cx.db) != certificate::Kept::default() {
        let synced = sync(cx, docker, None);
        looked.said.extend(synced.lines);
        looked.problems.extend(synced.problems);
    }
    if record.in_use {
        let dns = answers(cx.host.as_ref());
        keep_with(cx.db, |kept| {
            let since = kept.dns.as_ref().filter(|was| was.ok == dns.0).map_or(now, |was| was.since);
            kept.dns = Some(Dns { ok: dns.0, said: dns.1.clone(), since, looked: now });
        });
        if dns.0 {
            looked.said.push(dns.1);
        } else {
            looked.problems.push(dns.1);
        }
    }
    match crate::devbox::router::keep_open(cx.host, cx.db, now) {
        Ok(Some(said)) => looked.said.push(said),
        Ok(None) => {}
        Err(why) => looked.problems.push(why),
    }
    // once a day the port is tried from outside the home
    use crate::devbox::router::{Proved, prove_daily};
    match prove_daily(cx.host, &cx.loaded.config, &cx.loaded.paths, cx.db, now) {
        Some(proved @ (Proved::Removed { .. } | Proved::Unreached(_))) => looked.problems.push(proved.line()),
        Some(proved) => looked.said.push(proved.line()),
        None => {}
    }
    looked
}

/// Ask AdGuard Home one question where the house asks it: on this server's LAN address, port 53.
fn answers(host: &dyn Host) -> (bool, String) {
    let Some(lan) = crate::lan::look(host) else {
        return (false, "this server's address on the home network could not be read".to_string());
    };
    let server = lan.address.to_string();
    match adguard::query_at(host, &server, 53, PROBE, Duration::from_secs(5)) {
        Ok(answer) if answer.code == "NOERROR" && !answer.addresses.is_empty() => {
            (true, format!("AdGuard Home answers on {server}"))
        }
        Ok(answer) => (
            false,
            format!(
                "AdGuard Home on {server} answers {} for {PROBE}: it does not reach its own DNS servers, and nobody at home resolves a name",
                answer.code
            ),
        ),
        Err(e) => (false, format!("AdGuard Home does not answer on {server}:53 ({e}): nobody at home resolves a name")),
    }
}

// --------------------------------------------------------------------- DevRex and the editor at home

impl Kept {
    /// The name in the house that leads to `which`, while there is one.
    pub fn gateway(&self, which: Gateway) -> Option<&String> {
        match which {
            Gateway::Dev => self.dev.as_ref(),
            Gateway::Code => self.code.as_ref(),
        }
    }

    fn set_gateway(&mut self, which: Gateway, name: Option<String>) {
        match which {
            Gateway::Dev => self.dev = name,
            Gateway::Code => self.code = name,
        }
    }
}

/// A name of devbox's gateway in the house (`dev.<ending>`, `code.<ending>`), which sends the browser
/// on to its public name. Made by `moi devbox up`; the route is moi's by its record in the proxy. What
/// it changed is recorded (`crate::talk`).
///
/// # Errors
/// The proxy cannot be written to, or somebody else answers for the name.
pub fn gateway_put(cx: &Cx<'_>, docker: &Docker, which: Gateway, public: &str) -> Result<(), String> {
    let name = format!("{}.{}", which.first(), crate::routes::ending(&cx.loaded.config));
    let opened = crate::routes::open(cx, docker, false)?;
    let route = Route {
        host: name.clone(),
        to: To::Redirect(format!("https://{public}")),
        scheme: Scheme::Http,
        paths: RoutePaths::All,
        key: which.key().to_string(),
    };
    let was = crate::proxy::before(opened.proxy.as_ref(), &name);
    let applied = opened.proxy.put(&route).map_err(|e| e.to_string())?;
    keep_with(cx.db, |kept| kept.set_gateway(which, Some(name.clone())));
    if applied.changed {
        crate::talk::changed(
            cx.host.as_ref(),
            Change::new(
                Place::Proxy,
                format!("route {name}"),
                format!("{} is at https://{public}, and {name} is the short way to it at home", which.what()),
            )
            .before(was)
            .after(format!("a browser at home that opens {name} is sent on to https://{public}"))
            .undo("`moi devbox down` removes it"),
        );
    }
    Ok(())
}

/// `moi uninstall`: the rewrites moi made go from the AdGuard Home that runs, and nothing else of it.
///
/// # Errors
/// AdGuard Home could not be signed in to; nothing was changed then.
pub fn rewrites_remove(cx: &Cx<'_>, docker: &Docker) -> Result<Vec<String>, String> {
    let (_, client) = session(cx, docker)?;
    let mut record = kept(cx.db);
    let mut done = Vec::new();
    for (name, address) in std::mem::take(&mut record.rewrites) {
        let removed = address
            .parse()
            .map_err(|_| "not an address".to_string())
            .and_then(|address| client.remove_rewrite(&name, address).map_err(|e| e.to_string()));
        match removed {
            Ok(_) => done.push(format!("{name} taken out of AdGuard Home")),
            Err(why) => {
                record.rewrites.push((name.clone(), address.clone()));
                done.push(format!("{name}: NOT taken out of AdGuard Home ({why})"));
            }
        }
    }
    keep(cx.db, &record);
    Ok(done)
}

/// `moi devbox down`: one of the names of devbox's gateway in the house goes.
pub fn gateway_remove(cx: &Cx<'_>, docker: &Docker, which: Gateway) -> Vec<String> {
    let Some(name) = kept(cx.db).gateway(which).cloned() else { return Vec::new() };
    let removed =
        crate::routes::open(cx, docker, false).and_then(|opened| opened.proxy.remove(&name).map_err(|e| e.to_string()));
    match removed {
        Ok(_) => {
            keep_with(cx.db, |kept| kept.set_gateway(which, None));
            vec![format!("{name} taken out of the proxy")]
        }
        Err(why) => vec![format!("NOT removed: {name} ({why})")],
    }
}

// ----------------------------------------------------------------------------- the server's own DNS

/// Whether systemd-resolved runs here.
pub fn resolved_runs(host: &dyn Host) -> bool {
    host.run(&Cmd::new("systemctl").args(["is-active", "systemd-resolved"]).timeout(Duration::from_secs(10)))
        .is_ok_and(|out| out.stdout_str().trim() == "active")
}

fn restart_resolved(host: &dyn Host) -> Result<(), String> {
    let out = host
        .run(&Cmd::new("systemctl").args(["restart", "systemd-resolved"]).timeout(Duration::from_secs(60)))
        .map_err(|e| format!("cannot run systemctl: {e}"))?;
    if out.success() { Ok(()) } else { Err(format!("systemd-resolved did not restart: {}", out.stderr_str().trim())) }
}

/// The server itself asks public DNS servers and not AdGuard Home, so that it starts, pulls images
/// and reaches Cloudflare while AdGuard Home is down: a file of moi's own for systemd-resolved.
/// With `stub_off` its listener on port 53 goes too, and `/etc/resolv.conf`, where it led to that
/// listener, leads to the servers systemd-resolved itself asks. What was there is written down.
///
/// What it changed is recorded (`crate::talk`); the lines it returns are what is left to say, which
/// is nothing since every change is in the record.
///
/// # Errors
/// The file could not be written or systemd-resolved did not restart; what was changed is put back.
pub fn own_dns(host: &dyn Host, db: &Db, stub_off: bool) -> Result<Vec<String>, String> {
    let mut record = kept(db);
    let mut resolved = record.resolved.clone().unwrap_or_default();
    let stub_off = stub_off || resolved.stub_off;
    let mut text = format!(
        "# Written by moi: this server asks public DNS servers itself, not AdGuard Home, so that it\n# starts and reaches the internet while AdGuard Home is down. `moi uninstall` removes the file.\n[Resolve]\nDNS={}\nDomains=~.\n",
        OWN_DNS.join(" ")
    );
    if stub_off {
        text.push_str("DNSStubListener=no\n");
    }
    let file = Path::new(RESOLVED_FILE);
    let before = host.read_to_string(file).ok();
    if before.as_deref() == Some(text.as_str()) {
        return Ok(Vec::new());
    }
    let mut linked = None;
    let parent = file.parent().unwrap_or(Path::new("/"));
    host.create_dir_all(parent, 0o755)
        .and_then(|()| host.write(file, text.as_bytes(), 0o644))
        .map_err(|e| format!("cannot write {RESOLVED_FILE}: {e}"))?;
    let resolv = Path::new(RESOLV_CONF);
    let link = host.read_link(resolv).ok();
    let leads_to_stub = link.as_ref().is_some_and(|to| to.ends_with("stub-resolv.conf"));
    if stub_off && leads_to_stub && resolved.link.is_none() {
        let old = link.map(|to| to.to_string_lossy().into_owned()).unwrap_or_default();
        let moved = host.remove_file(resolv).and_then(|()| host.symlink(Path::new(RESOLVED_UPSTREAM), resolv));
        if let Err(e) = moved {
            let _ = host.symlink(Path::new(&old), resolv);
            let _ = match &before {
                Some(text) => host.write(file, text.as_bytes(), 0o644),
                None => host.remove_file(file),
            };
            return Err(format!("cannot point {RESOLV_CONF} at {RESOLVED_UPSTREAM}: {e}"));
        }
        linked = Some(
            Change::new(
                Place::Server,
                format!("the link {RESOLV_CONF}"),
                "systemd-resolved's listener on port 53 is off, and programs on this server asked it",
            )
            .before(format!("leads to {old}"))
            .after(format!("leads to {RESOLVED_UPSTREAM}: the DNS servers systemd-resolved asks itself"))
            .undo(format!("`moi uninstall` points it at {old} again")),
        );
        resolved.link = Some(old);
    }
    resolved.stub_off = stub_off;
    record.resolved = Some(resolved);
    keep(db, &record);
    restart_resolved(host)?;
    let mut why = String::from(
        "this server starts, pulls images and reaches Cloudflare while AdGuard Home is down only if it does not ask AdGuard Home itself",
    );
    if stub_off {
        why.push_str("; and AdGuard Home needs port 53, where systemd-resolved listened");
    }
    let mut file = Change::new(Place::Server, RESOLVED_FILE, why)
        .after(format!(
            "this server asks {} itself{}",
            OWN_DNS.join(" and "),
            if stub_off { ", and systemd-resolved no longer listens on port 53" } else { "" }
        ))
        .undo("`moi uninstall` removes the file and restarts systemd-resolved");
    if let Some(before) = &before {
        file = file.before(if before.contains("DNSStubListener=no") {
            "moi's, with systemd-resolved's listener off"
        } else {
            "moi's, with systemd-resolved's listener on"
        });
    }
    crate::talk::changed(host, file);
    if let Some(linked) = linked {
        crate::talk::changed(host, linked);
    }
    Ok(Vec::new())
}

/// `moi uninstall`: systemd-resolved is as it was before moi.
pub fn resolved_back(host: &dyn Host, db: &Db) -> Vec<String> {
    let mut record = kept(db);
    let Some(resolved) = record.resolved.take() else { return Vec::new() };
    let mut lines = Vec::new();
    let file = PathBuf::from(RESOLVED_FILE);
    if host.read_to_string(&file).is_ok_and(|text| text.starts_with("# Written by moi")) {
        let _ = host.remove_file(&file);
        lines.push(format!("removed {RESOLVED_FILE}"));
    }
    if let Some(old) = resolved.link.filter(|old| !old.is_empty()) {
        let resolv = Path::new(RESOLV_CONF);
        // only where it still leads where moi pointed it
        if host.read_link(resolv).is_ok_and(|to| to == Path::new(RESOLVED_UPSTREAM)) {
            let back = host.remove_file(resolv).and_then(|()| host.symlink(Path::new(&old), resolv));
            lines.push(match back {
                Ok(()) => format!("{RESOLV_CONF} leads to {old} again"),
                Err(e) => format!("NOT put back: {RESOLV_CONF} → {old} ({e})"),
            });
        }
    }
    if !lines.is_empty()
        && let Err(why) = restart_resolved(host)
    {
        lines.push(why);
    }
    keep(db, &record);
    lines
}
