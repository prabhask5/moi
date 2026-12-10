//! The group "AdGuard Home" of `moi init` (ARCHITECTURE.md § The house (What init asks)): the DNS
//! server of the house. One that runs is used where it is; where none runs, moi's own is installed.
//! Then the two rewrites for the names in the house, and how the house's devices come to use it.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::groups::{Reply, Session, Standing};
use crate::adguard::{self, Client, DhcpRange, Found, Login, OtherDhcp, Setup, State};
use crate::docker::Docker;
use crate::error::Error;
use crate::firewall::ports::{self, Port};
use crate::host::Cmd;
use crate::house::{self, DIR, SECRET};
use crate::lan::Lan;
use crate::routes::Cx;

/// The answers of this group, as flags.
#[derive(Debug, Clone, Default, clap::Args)]
#[group(id = "adguard_answers")]
pub struct Answers {
    /// Do not install AdGuard Home where none runs
    #[arg(long)]
    pub no_adguard: bool,
    /// The user moi makes in a new AdGuard Home, or signs in as at one that is there [default: admin]
    #[arg(long, value_name = "NAME")]
    pub adguard_user: Option<String>,
    /// A file that holds the password of an AdGuard Home that is there and nothing else
    #[arg(long, value_name = "FILE")]
    pub adguard_password_file: Option<PathBuf>,
    /// How the devices in the house come to use AdGuard Home: the router hands out this server as
    /// DNS server, AdGuard Home hands out addresses itself (dhcp), or not now (none)
    #[arg(long, value_name = "HOW", value_parser = ["router", "dhcp", "none"])]
    pub adguard_devices: Option<String>,
    /// Let moi switch off systemd-resolved's listener on port 53 when AdGuard Home cannot have the port
    #[arg(long)]
    pub free_port_53: bool,
}

/// The first line of moi's compose file: how a file that is there is known as moi's.
const BY_MOI: &str = "# AdGuard Home, made by moi.";

/// Whether the compose project in [`DIR`] is the one moi wrote: by its first line.
pub fn installed(host: &dyn crate::host::Host) -> bool {
    host.read_to_string(&Path::new(DIR).join("compose.yaml")).is_ok_and(|text| text.starts_with(BY_MOI))
}
const UP_TIMEOUT: Duration = Duration::from_secs(900);
const READY: Duration = Duration::from_secs(120);
const DAY: Duration = Duration::from_secs(86_400);

fn quoted(text: &str) -> String {
    crate::secret::quote(text)
}

fn typing(s: &Session<'_>) -> bool {
    !s.flags.yes && !s.flags.json && s.host.at_terminal()
}

fn devices_words(how: &str, address: &str) -> String {
    match how {
        "router" => format!("the router hands out {address} as the DNS server"),
        "dhcp" => "AdGuard Home hands out the addresses, and itself as the DNS server".to_string(),
        _ => "only devices set by hand use it, as you chose".to_string(),
    }
}

pub fn look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    if !s.found.docker {
        return standing;
    }
    let Ok((loaded, _, db)) = s.state() else { return standing };
    let record = house::kept(&db);
    let docker = Docker::new(Arc::clone(s.host));
    let found = house::adguard(s.host, &docker);
    let ending = crate::routes::ending(&loaded.config);
    if !record.in_use {
        match (&found, record.declined) {
            (Some(found), _) => standing.missing.push(format!(
                "AdGuard Home runs here (the container {}) and moi does not use it yet",
                found.container
            )),
            (None, true) => standing.set.push("no AdGuard Home, as you chose".to_string()),
            (None, false) => {
                standing
                    .missing
                    .push(format!("no AdGuard Home: names like jellyfin.{ending} lead nowhere in the house"));
            }
        }
        return standing;
    }
    let Some(found) = found else {
        standing.missing.push("AdGuard Home does not run: the house has no DNS server".to_string());
        return standing;
    };
    standing.set.push(format!("AdGuard Home in the container {}", found.container));
    let no_login = found.state == State::NeedsLogin && house::login(s.host.as_ref(), &loaded).is_none();
    if no_login || record.login_refused {
        standing.missing.push("no login for AdGuard Home that works: moi cannot keep its names there".to_string());
    }
    let has = |name: &str| record.rewrites.iter().any(|(n, _)| n == name) || record.theirs.iter().any(|n| n == name);
    if has(&format!("*.{ending}")) && has(ending) {
        standing.set.push(format!("names that end in .{ending} lead to this server"));
    } else {
        standing.missing.push(format!("AdGuard Home does not send names that end in .{ending} to this server"));
    }
    let address = crate::lan::look(s.host.as_ref()).map(|lan| lan.address.to_string()).unwrap_or_default();
    match &record.devices {
        Some(how) => standing.set.push(devices_words(how, &address)),
        None => standing.missing.push("how the devices in the house come to use AdGuard Home".to_string()),
    }
    standing
}

pub fn ask(s: &mut Session<'_>) -> Result<(), Error> {
    if !s.found.docker {
        return Ok(());
    }
    let docker = Docker::new(Arc::clone(s.host));
    if !docker.ping() {
        return Ok(());
    }
    let Some(lan) = crate::lan::look(s.host.as_ref()) else {
        s.leave_open("AdGuard Home: this server's address on the home network could not be read (`ip route` shows no default route)");
        return Ok(());
    };
    let Some(mut client) = place(s, &docker, &lan)? else { return Ok(()) };
    // one session for everything: AdGuard Home is sent the login once
    rewrites(s, &docker, &client)?;
    devices(s, &mut client, &lan)
}

/// An AdGuard Home to use, signed in: the one that runs, or moi's own, installed after a yes.
fn place(s: &mut Session<'_>, docker: &Docker, lan: &Lan) -> Result<Option<Client>, Error> {
    let (_, _, db) = s.state()?;
    let mut record = house::kept(&db);
    if let Some(found) = house::adguard(s.host, docker).filter(|f| f.state != State::NotSetUp || !f.mine) {
        if !record.in_use {
            let question = format!(
                "AdGuard Home runs here (the container {}). May moi put the names of this server into it (two rewrites, so that names ending in .{} lead here)? Nothing else of it is changed.",
                found.container,
                crate::routes::ending(&s.loaded()?.config)
            );
            match s.yes_no(&question, true) {
                Some(true) => {}
                Some(false) => return Ok(None),
                None => {
                    s.leave_open("AdGuard Home runs here and moi does not use it yet: `moi init` at a terminal asks");
                    return Ok(None);
                }
            }
            record.in_use = true;
            house::keep(&db, &record);
        }
        return sign_in(s, &found);
    }
    let nothing = "no AdGuard Home: names in the house lead nowhere";
    if s.flags.adguard.no_adguard || (record.declined && !s.change) {
        record.declined = true;
        house::keep(&db, &record);
        if s.flags.adguard.no_adguard {
            s.leave_open(format!("{nothing}: `moi init` installs it"));
        }
        return Ok(None);
    }
    let question = format!(
        "No AdGuard Home runs here. It is the DNS server for your house: it gives every app its name (like jellyfin.{}) and keeps advertising and trackers out.\nInstall it ({}:{}, in {DIR})?",
        crate::routes::ending(&s.loaded()?.config),
        adguard::IMAGE,
        adguard::VERSION
    );
    match s.yes_no(&question, true) {
        Some(true) => {}
        Some(false) => {
            record.declined = true;
            house::keep(&db, &record);
            return Ok(None);
        }
        None => {
            s.leave_open(format!("{nothing}: `moi init` at a terminal installs it"));
            return Ok(None);
        }
    }
    let task = crate::ui::current()
        .task("installing AdGuard Home")
        .explain("its image is downloaded and its container started")
        .expect(Duration::from_secs(60));
    let started = start(s, docker);
    task.end(started.is_ok(), started.as_ref().err().map(String::as_str).unwrap_or_default());
    let found = match started {
        Ok(found) => found,
        Err(why) => {
            s.say(&why);
            s.leave_open(format!("{nothing}: {why}"));
            return Ok(None);
        }
    };
    let user = match &s.flags.adguard.adguard_user {
        Some(user) => user.clone(),
        None => match s
            .ask("AdGuard Home is new and needs its first user. moi makes the password. The user's name [admin]: ")
        {
            Reply::Said(answer) if !answer.is_empty() => answer,
            Reply::Said(_) | Reply::Default => "admin".to_string(),
            Reply::Nobody => {
                s.leave_open("AdGuard Home has no user yet: `moi init` at a terminal makes one");
                return Ok(None);
            }
        },
    };
    let password = crate::monitors::alerts::password(s.host.as_ref()).map_err(Error::Usage)?;
    let login = Login { username: user.clone(), password: password.clone() };
    let setup = Setup { login: login.clone(), dns_address: IpAddr::V4(lan.address) };
    let client = match adguard::setup(s.host, &found, &setup) {
        Ok(client) => client,
        Err(adguard::Error::PortTaken { port: 53, said, holders }) => {
            let by: Vec<String> = holders.iter().map(ToString::to_string).collect();
            let resolved =
                holders.iter().any(|h| h.process.as_deref().is_some_and(|p| p.starts_with("systemd-resolve")));
            if !resolved {
                let why = format!(
                    "port 53 on {} is taken{}: AdGuard Home said \"{said}\". Free it, then `moi init` goes on from here",
                    lan.address,
                    if by.is_empty() { String::new() } else { format!(" by {}", by.join(", ")) }
                );
                s.say(&why);
                s.leave_open(format!("AdGuard Home is installed and not set up: {why}"));
                return Ok(None);
            }
            let question = format!(
                "systemd-resolved holds port 53 ({}), which AdGuard Home needs. Shall moi switch its listener off? The server then asks {} itself; `moi uninstall` puts it back.",
                by.join(", "),
                house::OWN_DNS.join(" and ")
            );
            let agreed = if s.flags.adguard.free_port_53 { Some(true) } else { s.removal(&question, true) };
            if agreed != Some(true) {
                s.leave_open("AdGuard Home is installed and not set up: systemd-resolved holds port 53 (`moi init --free-port-53`, or `moi init` at a terminal, switches its listener off)");
                return Ok(None);
            }
            for line in house::own_dns(s.host.as_ref(), &db, true).map_err(Error::Usage)? {
                s.say(&line);
            }
            adguard::setup(s.host, &found, &setup).map_err(|e| Error::Usage(e.to_string()))?
        }
        Err(e) => {
            let why = e.to_string();
            s.say(&why);
            s.leave_open(format!("AdGuard Home is installed and not set up: {why}"));
            return Ok(None);
        }
    };
    keep_login(s, &login)?;
    s.say(&format!(
        "installed AdGuard Home {} in {DIR}; its page is http://{}:{}\nIts user is {user}. Its password, shown this once (it is kept in {} as {SECRET}):\n  {password}",
        adguard::VERSION,
        lan.address,
        adguard::WEB_PORT,
        s.paths.secrets.display()
    ));
    let mut record = house::kept(&db);
    record.in_use = true;
    record.declined = false;
    record.login_refused = false;
    house::keep(&db, &record);
    own_resolver(s, lan)?;
    firewall(s, lan, false);
    backed_up(s)?;
    Ok(Some(client))
}

/// Write moi's compose project and start it; wait until the first-time setup answers.
fn start(s: &Session<'_>, docker: &Docker) -> Result<Found, String> {
    let host = s.host;
    let dir = Path::new(DIR);
    let file = dir.join("compose.yaml");
    let theirs = match host.read_to_string(&file) {
        Ok(text) => !text.starts_with(BY_MOI),
        Err(_) => !host.read_dir(dir).unwrap_or_default().is_empty(),
    };
    if theirs {
        return Err(format!(
            "{DIR} is there and holds something moi did not write: moi installs nothing over it. Start the AdGuard Home that belongs to it, or move the directory away, and run `moi init` again"
        ));
    }
    host.create_dir_all(dir, 0o755).map_err(|e| format!("cannot create {DIR}: {e}"))?;
    host.write(&file, adguard::compose().as_bytes(), 0o644)
        .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    // its volumes made here, not by Docker, and labelled for containers where SELinux is on: without
    // the label AdGuard Home may not write its configuration and restarts for ever
    for volume in ["conf", "work"] {
        host.create_dir_all(&dir.join(volume), 0o700).map_err(|e| format!("cannot create {DIR}/{volume}: {e}"))?;
    }
    crate::selinux::label_volume(host.as_ref(), dir, &[dir.to_path_buf()])
        .map_err(|e| format!("cannot label {DIR} for containers: {e}"))?;
    let up = Cmd::new("docker")
        .args(["compose", "--project-directory", DIR, "up", "-d", "--quiet-pull"])
        .timeout(UP_TIMEOUT);
    let out = host.run(&up).map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status != 0 {
        return Err(format!("docker compose up in {DIR} failed: {}", out.stderr_str().trim()));
    }
    let began = host.monotonic();
    let mut last = "its container is not there yet".to_string();
    while host.monotonic().saturating_sub(began) < READY {
        match house::adguard(host, docker).filter(|f| f.mine) {
            Some(found) if matches!(found.state, State::NotSetUp | State::NeedsLogin | State::Open) => {
                return Ok(found);
            }
            Some(Found { state: State::NotAnswering(why), .. }) => last = why,
            _ => {}
        }
        host.sleep(Duration::from_secs(2));
    }
    Err(format!("AdGuard Home was started and does not answer yet ({last}): `moi init` goes on from here once it does"))
}

/// The username in `moi.toml`, the password among the secrets.
fn keep_login(s: &mut Session<'_>, login: &Login) -> Result<(), Error> {
    let name = crate::secret::name_for(s.host.as_ref(), s.paths, "adguard.password", SECRET);
    crate::secret::set(s.host.as_ref(), s.paths, &name, &login.password)?;
    s.set("adguard", "username", &quoted(&login.username))?;
    s.set("adguard", "password", &quoted(&format!("secret:{name}")))
}

/// Sign in to an AdGuard Home that is set up. The login moi has is used; one that is missing or was
/// refused is asked for, and tried exactly once: AdGuard Home locks an address out after five.
fn sign_in(s: &mut Session<'_>, found: &Found) -> Result<Option<Client>, Error> {
    let (loaded, state, db) = s.state()?;
    let mut record = house::kept(&db);
    match &found.state {
        State::NotAnswering(why) => {
            s.leave_open(format!("AdGuard Home does not answer ({why}): `moi init` once it does"));
            return Ok(None);
        }
        State::NotSetUp => {
            s.leave_open(format!(
                "the AdGuard Home in the container {} still shows its first-time setup: finish it on its page, then `moi init`",
                found.container
            ));
            return Ok(None);
        }
        State::Open | State::NeedsLogin => {}
    }
    let stored = house::login(s.host.as_ref(), &loaded).filter(|_| !record.login_refused);
    let needs = found.state == State::NeedsLogin;
    let (login, fresh) = match (needs, stored) {
        (false, _) => (None, false),
        (true, Some(login)) => (Some(login), false),
        (true, None) => {
            if record.login_refused {
                s.say("AdGuard Home refused the login moi has.");
            }
            let file = s.flags.adguard.adguard_password_file.clone();
            let user = match (&s.flags.adguard.adguard_user, file.is_some() || typing(s)) {
                (Some(user), _) => Some(user.clone()),
                (None, true) if typing(s) => match s.ask(&format!(
                    "moi signs in to AdGuard Home (the container {}) to keep this server's names there. It asks once and keeps the login as a secret.\nThe user's name [admin]: ",
                    found.container
                )) {
                    Reply::Said(answer) if !answer.is_empty() => Some(answer),
                    Reply::Said(_) => Some("admin".to_string()),
                    _ => None,
                },
                (None, true) => Some("admin".to_string()),
                (None, false) => None,
            };
            let password = match (&user, file) {
                (None, _) => None,
                (Some(_), Some(file)) => {
                    let text = s
                        .host
                        .read_to_string(&file)
                        .map_err(|e| Error::host(format!("cannot read {}", file.display()), e))?;
                    Some(text.trim().to_string()).filter(|t| !t.is_empty())
                }
                (Some(_), None) => crate::secret::ask(s.host.as_ref(), "Its password (not shown as you type): "),
            };
            let (Some(username), Some(password)) = (user, password) else {
                s.leave_open("no login for AdGuard Home: `moi init` at a terminal asks for it (or `--adguard-user` and `--adguard-password-file`)");
                return Ok(None);
            };
            (Some(Login { username, password }), true)
        }
    };
    match Client::sign_in(s.host, found, login.as_ref()) {
        Ok(client) => {
            if let (Some(login), true) = (&login, fresh) {
                keep_login(s, login)?;
                s.say("AdGuard Home login kept: the username in moi.toml, the password in secrets.toml");
            }
            record.login_refused = false;
            house::keep(&db, &record);
            let _ = state;
            Ok(Some(client))
        }
        Err(e) => {
            if matches!(e, adguard::Error::WrongLogin { .. }) {
                record.login_refused = true;
                house::keep(&db, &record);
            }
            s.say(&e.to_string());
            s.leave_open(format!("AdGuard Home: {e}. `moi init` asks again"));
            Ok(None)
        }
    }
}

/// The server asks public DNS servers itself: moi's file for systemd-resolved, or what to check.
fn own_resolver(s: &mut Session<'_>, lan: &Lan) -> Result<(), Error> {
    let (_, _, db) = s.state()?;
    if house::resolved_runs(s.host.as_ref()) {
        match house::own_dns(s.host.as_ref(), &db, false) {
            Ok(lines) => lines.iter().for_each(|line| s.say(line)),
            Err(why) => s.leave_open(format!("the server's own DNS servers: {why}")),
        }
        return Ok(());
    }
    let own = [lan.address.to_string(), "127.0.0.1".to_string()];
    let text = s.host.read_to_string(Path::new("/etc/resolv.conf")).unwrap_or_default();
    let itself = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .any(|server| own.iter().any(|own| own == server.trim()));
    if itself {
        s.say(&format!(
            "This server asks itself for names (/etc/resolv.conf). Give it public DNS servers ({}) where its network is set up: it must start, pull images and reach Cloudflare while AdGuard Home is down.",
            house::OWN_DNS.join(", ")
        ));
        s.leave_open(
            "this server asks AdGuard Home for its own names: give it public DNS servers in its network settings",
        );
    }
    Ok(())
}

/// Port 53 from the home network, in whichever firewall is in charge; with `dhcp`, UDP 67 too.
fn firewall(s: &mut Session<'_>, lan: &Lan, dhcp: bool) {
    let Ok((loaded, state, _)) = s.state() else { return };
    let Some(network) = lan.cidr() else { return };
    let Ok(firewall) = ports::ports(s.host, &loaded.config, &state, true) else {
        // no firewall is in charge: nothing stands between the house and port 53
        return;
    };
    let mut wanted = vec![Port::tcp(53).from(network.clone()), Port::udp(53).from(network.clone())];
    if dhcp {
        // a device that asks for an address has none yet: the question comes from anywhere
        wanted.push(Port::udp(67));
    }
    match firewall.set(house::FIREWALL_OWNER, &wanted, true) {
        Ok(change) if change.changed => s.say(&format!(
            "the firewall ({}) lets {} in from {network}",
            firewall.name(),
            if dhcp { "DNS (port 53) and DHCP (UDP 67)" } else { "DNS (port 53)" }
        )),
        Ok(_) => {}
        Err(e) => s.leave_open(format!(
            "the firewall ({}) does not let port 53 in from {network} yet: {e}. `moi firewall open 53 --from {network}` and `moi firewall open 53/udp --from {network}`",
            firewall.name()
        )),
    }
}

/// AdGuard Home's settings and lists are part of what makes this server this server.
fn backed_up(s: &mut Session<'_>) -> Result<(), Error> {
    let loaded = s.loaded()?;
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| super::edit::append(text, "backup", "paths", &quoted(DIR)))?;
        s.say(&format!("{DIR} is backed up with the rest every night"));
    }
    Ok(())
}

/// The two rewrites for the ending, and what else the house needs of AdGuard Home.
fn rewrites(s: &mut Session<'_>, docker: &Docker, client: &Client) -> Result<(), Error> {
    let (loaded, state, db) = s.state()?;
    let cx = Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let person = typing(s);
    let host = Arc::clone(s.host);
    let mut ask = |name: &str, to: &[String], address: &str| -> Option<bool> {
        if !person {
            return None;
        }
        let question = format!(
            "AdGuard Home answers {name} with {}, and moi did not make that rewrite. Shall {address} (this server) take its place? A copy is kept in the archive. [y/N] ",
            to.join(", ")
        );
        let answer = host.ask(&question, Duration::from_secs(300)).ok().flatten()?;
        Some(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
    };
    let synced = house::sync_with(&cx, docker, Some(client), Some(&mut ask));
    for line in &synced.lines {
        s.say(line);
    }
    for problem in synced.problems.into_iter().chain(synced.open) {
        s.leave_open(problem);
    }
    Ok(())
}

/// How the devices in the house come to use AdGuard Home.
fn devices(s: &mut Session<'_>, client: &mut Client, lan: &Lan) -> Result<(), Error> {
    let (_, _, db) = s.state()?;
    let record = house::kept(&db);
    if !record.in_use || (record.devices.is_some() && !s.change && s.flags.adguard.adguard_devices.is_none()) {
        return Ok(());
    }
    let address = lan.address;
    let decide = |how: &str| {
        let mut record = house::kept(&db);
        record.devices = Some(how.to_string());
        house::keep(&db, &record);
    };
    // one that hands out addresses already is left as it is
    if client.dhcp().is_ok_and(|dhcp| dhcp.on) {
        s.say("AdGuard Home hands out the addresses in the house already: left as it is.");
        decide("dhcp");
        return Ok(());
    }
    s.say(&format!(
        "From now on the house depends on this server for DNS: while it or AdGuard Home is down, devices that use it reach no site.\nGive devices no second, public DNS server beside it (on the router or by hand): they ask whichever answers first, and names that end in .{} then fail at random.",
        crate::routes::ending(&s.loaded()?.config)
    ));
    let how = match &s.flags.adguard.adguard_devices {
        Some(how) => how.clone(),
        None => match s.ask(&format!(
            "How shall the devices in the house come to use it?\n  1  The router hands out {address} as the DNS server (recommended where the router can: devices still get an address while this server is down)\n  2  AdGuard Home hands out the addresses, and itself as the DNS server (for a router that cannot do 1; the router's own DHCP must be off)\n  3  Not now: only devices you set by hand use it\n[1/2/3] (1): "
        )) {
            Reply::Said(answer) => match answer.trim() {
                "" | "1" => "router".to_string(),
                "2" => "dhcp".to_string(),
                _ => "none".to_string(),
            },
            // nobody stands at the router in a run that asks nothing
            Reply::Default => "none".to_string(),
            Reply::Nobody => {
                s.leave_open("how the devices in the house come to use AdGuard Home: `moi init` at a terminal asks (or `--adguard-devices router|dhcp|none`)");
                return Ok(());
            }
        },
    };
    match how.as_str() {
        "router" => {
            s.say(&format!(
                "{}.\nThere, in the DHCP settings of the home network (often under LAN or Network), set the DNS server to\n    {address}\nand no second one, and save. Devices take it when they next join the network.",
                crate::lan::capital(&crate::lan::router_page(s.host.as_ref()))
            ));
            decide("router");
            if typing(s) {
                let done = s.host.ask("Press Enter when it is set (or type `later`): ", Duration::from_secs(1800));
                if done.ok().flatten().is_some_and(|answer| answer.trim().is_empty()) {
                    router_test(s, client, lan);
                }
            }
        }
        "dhcp" => {
            if hand_out(s, client, lan)? {
                decide("dhcp");
                firewall(s, lan, true);
            }
        }
        _ => {
            s.say(&format!("Only devices whose DNS server you set to {address} by hand use AdGuard Home."));
            decide("none");
        }
    }
    Ok(())
}

/// Whether a device of the house has asked AdGuard Home: the one proof this server can see that the
/// router hands it out.
fn router_test(s: &mut Session<'_>, client: &Client, lan: &Lan) {
    let own = lan.address.to_string();
    let inside = |address: &str| {
        let Ok(ip) = address.parse::<std::net::Ipv4Addr>() else { return false };
        let Some((network, bits)) = lan.network else { return ip.is_private() };
        let mask = u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0);
        u32::from(ip) & mask == u32::from(network) & mask
    };
    let task = crate::ui::current()
        .task("waiting for a device to ask AdGuard Home")
        .explain(
            "a device takes the new DNS server when it joins the network again: switch the Wi-Fi of a phone off and on",
        )
        .expect(Duration::from_secs(60));
    let mut seen = None;
    for _ in 0..12 {
        seen = client.clients().ok().and_then(|clients| clients.into_iter().find(|c| *c != own && inside(c)));
        if seen.is_some() {
            break;
        }
        s.host.sleep(Duration::from_secs(5));
    }
    task.end(seen.is_some(), "no device has asked yet");
    match seen {
        Some(device) => s.say(&format!("It works: {device} asks AdGuard Home.")),
        None => s.say(&format!(
            "No device has asked AdGuard Home yet. That is no fault by itself: each device takes the new DNS server when its lease runs out or it joins again. AdGuard Home's page (http://{own}:{}) lists the devices that ask.",
            adguard::WEB_PORT
        )),
    }
}

/// AdGuard Home as the DHCP server: only when no other answers, and after the range was shown.
fn hand_out(s: &mut Session<'_>, client: &Client, lan: &Lan) -> Result<bool, Error> {
    let (Some(gateway), Some(mask), Some((first, last))) = (lan.gateway, lan.mask(), lan.dhcp_range()) else {
        s.say("moi cannot propose a range of addresses for this network (its router or its size could not be read): switch DHCP on in AdGuard Home's page, under Settings → DHCP settings.");
        s.leave_open("AdGuard Home does not hand out addresses yet: its page, Settings → DHCP settings");
        return Ok(false);
    };
    let interface = lan.interface.clone();
    for attempt in 0..2 {
        match client.other_dhcp(&interface) {
            OtherDhcp::None => break,
            OtherDhcp::Answers if attempt == 0 && typing(s) => {
                let done = s.host.ask(
                    &format!("Another DHCP server answers on {interface}: the router's, usually. Two of them break a network slowly and at random.\nSwitch DHCP off {} (often under LAN or Network: DHCP server, off), save, then press Enter here (or type `later`): ", crate::lan::router_page(s.host.as_ref())),
                    Duration::from_secs(1800),
                );
                if !done.ok().flatten().is_some_and(|answer| answer.trim().is_empty()) {
                    s.leave_open("AdGuard Home does not hand out addresses: the router's DHCP is still on. `moi init --adguard-devices dhcp` once it is off");
                    return Ok(false);
                }
            }
            OtherDhcp::Answers => {
                s.say(&format!("Another DHCP server answers on {interface}, so AdGuard Home's was not switched on. Switch DHCP off first, {}.", crate::lan::router_page(s.host.as_ref())));
                s.leave_open("AdGuard Home does not hand out addresses: another DHCP server answers. `moi init --adguard-devices dhcp` once the router's is off");
                return Ok(false);
            }
            OtherDhcp::Unknown(why) => {
                s.say(&format!("Whether another DHCP server answers on {interface} could not be found out ({why}), so AdGuard Home's was not switched on."));
                s.leave_open("AdGuard Home does not hand out addresses: `moi init --adguard-devices dhcp` asks again");
                return Ok(false);
            }
        }
    }
    let question = format!(
        "AdGuard Home would hand out {first} to {last} on {interface} (router {gateway}, mask {mask}, for a day each), and {} as the DNS server. Switch it on?",
        lan.address
    );
    match s.yes_no(&question, true) {
        Some(true) => {}
        _ => {
            s.leave_open("AdGuard Home does not hand out addresses: `moi init --adguard-devices dhcp`");
            return Ok(false);
        }
    }
    let range = DhcpRange { interface, gateway, subnet_mask: mask, first, last, lease: DAY };
    match client.dhcp_on(&range) {
        Ok(()) => {
            s.say(&format!("AdGuard Home hands out {first} to {last}, and itself as the DNS server."));
            Ok(true)
        }
        Err(e) => {
            s.say(&e.to_string());
            s.leave_open(format!("AdGuard Home does not hand out addresses: {e}"));
            Ok(false)
        }
    }
}
