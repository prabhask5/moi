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
use crate::talk::{Change, Place, Question, Steps};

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
    /// Install moi's own AdGuard Home in place of one of yours (asked at a terminal where yours does not fit moi)
    #[arg(long, conflicts_with = "no_adguard")]
    pub adguard_own: bool,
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

/// Why something was done, for the record of the change: the flag, `--yes`, or the answer.
fn because(s: &Session<'_>, flag: Option<&str>) -> String {
    match flag {
        Some(flag) => format!("you said so on the command line ({flag})"),
        None if s.flags.yes => "`--yes` takes what moi proposes".to_string(),
        None => "you said so in `moi init`".to_string(),
    }
}

/// The ending of names at home, as the configuration has it now.
fn ending(s: &Session<'_>) -> String {
    s.loaded().map(|loaded| crate::routes::ending(&loaded.config).to_string()).unwrap_or_else(|_| "home".to_string())
}

/// The options of how the devices come to use AdGuard Home, in the order of `--adguard-devices`.
const HOW: [&str; 3] = ["router", "dhcp", "none"];

fn devices_words(how: &str, address: &str) -> String {
    match how {
        "router" => {
            format!("your router hands out {address} as the DNS server, so every device at home uses AdGuard Home")
        }
        "dhcp" => format!("AdGuard Home hands out the addresses at home, and itself ({address}) as the DNS server"),
        _ => format!("only devices whose DNS server you set to {address} by hand use AdGuard Home, as you chose"),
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
                "AdGuard Home runs here (the container {}), and moi has not put your apps' names into it yet",
                found.container
            )),
            (None, true) => standing.set.push("no AdGuard Home, as you chose".to_string()),
            (None, false) => {
                standing
                    .missing
                    .push(format!("no AdGuard Home: names like jellyfin.{ending} lead nowhere on the devices at home"));
            }
        }
        return standing;
    }
    let Some(found) = found else {
        standing.missing.push(format!(
            "AdGuard Home does not run: devices at home that use it get no names, not even jellyfin.{ending}"
        ));
        return standing;
    };
    standing.set.push(format!("AdGuard Home in the container {}", found.container));
    let no_login = found.state == State::NeedsLogin && house::login(s.host.as_ref(), &loaded).is_none();
    if no_login || record.login_refused {
        standing
            .missing
            .push("no login to AdGuard Home that works: moi cannot keep your apps' names in it".to_string());
    }
    let has = |name: &str| {
        record.rewrites.iter().any(|(n, _)| n == name)
            || record.theirs.iter().any(|n| n == name)
            || record.alike.iter().any(|n| n == name)
    };
    let address = crate::lan::look(s.host.as_ref()).map(|lan| lan.address.to_string()).unwrap_or_default();
    for name in &record.alike {
        standing.set.push(format!(
            "a rewrite of yours, {name} → {address}, already sends {} here: `moi init adguard` asks whether moi keeps it",
            if name.starts_with("*.") { "every name" } else { name.as_str() }
        ));
    }
    // the record is the daemon's last look: an old one says how old it is
    let now = crate::routes::unix(s.host.as_ref());
    let age = if record.synced > 0 && now - record.synced > 900 {
        format!(" (as moi saw it {} ago)", crate::screen::draw::uptime(u64::try_from(now - record.synced).unwrap_or(0)))
    } else {
        String::new()
    };
    if has(&format!("*.{ending}")) && has(ending) {
        standing.set.push(format!("names that end in .{ending} lead to this server{age}"));
    } else {
        standing.missing.push(format!(
            "AdGuard Home does not send names that end in .{ending} to this server (its DNS rewrites){age}"
        ));
    }
    match &record.devices {
        Some(how) => standing.set.push(devices_words(how, &address)),
        None => standing.missing.push("how the devices at home come to use AdGuard Home".to_string()),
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
        s.leave_open("AdGuard Home: moi could not read this server's address on the home network (`ip route` shows no default route, the way out to the router): `moi init adguard` once the network is up");
        return Ok(());
    };
    let Some(mut client) = place(s, &docker, &lan)? else { return Ok(()) };
    // one session for everything: AdGuard Home is sent the login once
    rewrites(s, &docker, &client, &lan)?;
    devices(s, &mut client, &lan)
}

/// An AdGuard Home to use, signed in: the one that runs, or moi's own, installed after a yes.
fn place(s: &mut Session<'_>, docker: &Docker, lan: &Lan) -> Result<Option<Client>, Error> {
    let (_, _, db) = s.state()?;
    let mut record = house::kept(&db);
    let ending = ending(s);
    let address = lan.address;
    // one of the owner's that does not fit, or the flag: the one question; after a yes the old one
    // goes first, for moi's own answers on the same port 53
    let mut replaced = false;
    // the owner's container that went for moi's own, with the undo that brings it back
    let mut went: Option<(crate::fit::Offer, String)> = None;
    let there = house::adguard(s.host, docker).filter(|f| f.state != State::NotSetUp || !f.mine);
    if let Some(found) = there.as_ref().filter(|f| !f.mine)
        && (s.flags.adguard.adguard_own || !adguard::misfits(docker, found).is_empty())
    {
        let offer = offer(docker, found, &ending);
        match crate::fit::ask(s, &db, &offer, s.flags.adguard.adguard_own) {
            crate::fit::Said::Replace { remove: true } => {
                went = crate::fit::retire(s, docker, &offer, true).map(|back| (offer.clone(), back));
                // what moi knew of the old one is not true of the new
                record.in_use = false;
                record.login_refused = false;
                record.rewrites.clear();
                record.theirs.clear();
                record.alike.clear();
                record.devices = None;
                house::keep(&db, &record);
                replaced = true;
            }
            crate::fit::Said::Replace { remove: false } => {
                s.leave_open(format!(
                    "moi's own AdGuard Home answers on port 53 of this server, which the container {} has, and moi removes nothing it did not make without a question: `moi init adguard` at a terminal asks",
                    found.container
                ));
                return Ok(None);
            }
            crate::fit::Said::Keep | crate::fit::Said::Nobody => {}
        }
    }
    if let Some(found) = there.filter(|_| !replaced) {
        if !record.in_use {
            let question = Question::yes_no(
                format!("AdGuard Home in the container {}", found.container),
                "Use it?",
                format!("moi leaves it exactly as it is, and names like jellyfin.{ending} lead nowhere on the devices at home. `moi init adguard` asks again."),
            )
            .now(format!(
                "AdGuard Home runs here, in the container {}. It has none of moi's DNS rewrites: a device that asks it for jellyfin.{ending} gets no answer.",
                found.container
            ))
            .yes(format!(
                "moi signs in to it (asking for its login if it has one) and adds two DNS rewrites, which you see in its page under Filters → DNS rewrites: *.{ending} and {ending} answer with {address}, this server, where your proxy sends each name to its app. Its block lists, its settings and the rewrites that are there stay as they are."
            ))
            .undo("`moi uninstall` asks whether the rewrites go; or delete them in AdGuard Home's page, Filters → DNS rewrites.");
            match s.confirm(&question, true) {
                Some(true) => {}
                Some(false) => return Ok(None),
                None => {
                    s.leave_open(format!(
                        "AdGuard Home runs here (the container {}) and moi has not put your apps' names into it: `moi init adguard` at a terminal asks",
                        found.container
                    ));
                    return Ok(None);
                }
            }
            record.in_use = true;
            house::keep(&db, &record);
        }
        return sign_in(s, &found);
    }
    let nothing = format!("no AdGuard Home: names like jellyfin.{ending} lead nowhere on the devices at home");
    if !replaced && (s.flags.adguard.no_adguard || (record.declined && !s.change)) {
        record.declined = true;
        house::keep(&db, &record);
        if s.flags.adguard.no_adguard {
            s.leave_open(format!("{nothing}: `moi init adguard` installs it"));
        }
        return Ok(None);
    }
    let question = Question::yes_no(
        "AdGuard Home, the DNS server for your home",
        "Install it?",
        format!("nothing is installed. Names like jellyfin.{ending} work only on a device where you add them by hand. `moi init adguard` asks again."),
    )
    .now(format!(
        "no AdGuard Home runs on this server. Devices at home ask your router (or your internet provider) for names, and none of them knows jellyfin.{ending}."
    ))
    .yes(format!(
        "moi installs AdGuard Home {} ({}) as a Docker Compose project in {DIR}, makes its first user with a password moi makes, and has it answer DNS on {address}, port 53, with its page at http://{address}:{}. It gives each of your apps its name at home and blocks ads and trackers (the AdGuard DNS filter). Your devices do not use it yet: moi asks next how they come to.",
        adguard::VERSION,
        adguard::IMAGE,
        adguard::WEB_PORT
    ))
    .undo("`moi uninstall` asks whether it goes, with its data, and nothing else of moi's goes without its own yes");
    // the yes to replacing the owner's was the yes to this one
    match if replaced { Some(true) } else { s.confirm(&question, true) } {
        Some(true) => {}
        Some(false) => {
            record.declined = true;
            house::keep(&db, &record);
            return Ok(None);
        }
        None => {
            s.leave_open(format!("{nothing}: `moi init adguard` at a terminal installs it"));
            return Ok(None);
        }
    }
    let task = crate::ui::current()
        .task("installing AdGuard Home")
        .explain("its image is downloaded and its container started")
        .expect(Duration::from_secs(60));
    let had_adguard = {
        let file = std::path::Path::new(DIR).join("compose.yaml");
        if s.host.exists(&file) {
            format!("{} there, its containers not running", file.display())
        } else {
            format!("none: {} had no compose.yaml", DIR)
        }
    };
    let started = start(s, docker);
    task.end(started.is_ok(), started.as_ref().err().map(String::as_str).unwrap_or_default());
    let found = match started {
        Ok(found) => found,
        Err(why) => {
            s.tell(&why);
            s.leave_open(format!("{nothing}: {why}"));
            if let Some((offer, back)) = &went {
                crate::fit::follow(s, docker, &offer.container, None, None);
                crate::fit::not_installed(s, offer, back);
            }
            return Ok(None);
        }
    };
    // what led to the old container leads to moi's own
    if let Some((offer, _)) = &went {
        // moi's own is on the host's network: its page is a port of the server itself
        let at = crate::proxy::To::Host { port: adguard::WEB_PORT };
        crate::fit::follow(s, docker, &offer.container, Some(&found.container), Some(at));
    }
    s.changed(
        Change::new(Place::Server, format!("AdGuard Home in {DIR}"), because(s, None))
            .before(had_adguard)
            .after(format!(
                "the container {} runs {}:{}, from {DIR}/compose.yaml; its data is in {DIR}/conf and {DIR}/work",
                found.container,
                adguard::IMAGE,
                adguard::VERSION
            ))
            .undo("`moi uninstall` asks whether it goes, with its data, and nothing else of moi's goes without its own yes"),
    );
    let user = match &s.flags.adguard.adguard_user {
        Some(user) => user.clone(),
        None => {
            let question = Question::text("The first user of the new AdGuard Home", "User name [admin]:", "the user is admin")
                .now("AdGuard Home is new and has no user yet: until it has one, anybody at home who opens its page could set it up.")
                .yes(format!(
                    "the name you sign in to its page with, at http://{address}:{}. moi makes the password and shows it once, after this.",
                    adguard::WEB_PORT
                ));
            match s.answer(&question) {
                Reply::Said(answer) if !answer.is_empty() => answer,
                Reply::Said(_) | Reply::Default => "admin".to_string(),
                Reply::Nobody => {
                    s.leave_open("AdGuard Home is installed and has no user yet, so anybody at home who opens its page could set it up: `moi init adguard` at a terminal makes one (or `--adguard-user`)");
                    return Ok(None);
                }
            }
        }
    };
    let password = crate::monitors::alerts::password(s.host.as_ref()).map_err(Error::Usage)?;
    let login = Login { username: user.clone(), password: password.clone() };
    let setup = Setup { login: login.clone(), dns_address: IpAddr::V4(address) };
    let client = match adguard::setup(s.host, &found, &setup) {
        Ok(client) => client,
        Err(adguard::Error::PortTaken { port: 53, said, holders }) => {
            let by: Vec<String> = holders.iter().map(ToString::to_string).collect();
            let resolved =
                holders.iter().any(|h| h.process.as_deref().is_some_and(|p| p.starts_with("systemd-resolve")));
            if !resolved {
                let why = format!(
                    "port 53 on {address} is taken{}, and AdGuard Home answers DNS only on port 53 (it said \"{said}\"). Stop what holds it, then `moi init adguard` goes on from here",
                    if by.is_empty() { String::new() } else { format!(" by {}", by.join(", ")) }
                );
                s.tell(&why);
                s.leave_open(format!("AdGuard Home is installed and answers no DNS yet: {why}"));
                return Ok(None);
            }
            let own = house::OWN_DNS.join(" and ");
            let question = Question::yes_no(
                "Port 53 on this server, which AdGuard Home needs",
                "Switch systemd-resolved's listener off?",
                "AdGuard Home stays installed and answers no DNS. `moi init adguard --free-port-53` switches the listener off later.",
            )
            .now(format!(
                "systemd-resolved, this system's own service for names, listens on port 53 ({}). Programs on this server ask it for names, through /etc/resolv.conf. AdGuard Home is installed and cannot answer DNS while the port is taken.",
                by.join(", ")
            ))
            .yes(format!(
                "moi writes {} (DNSStubListener=no, DNS={}) and restarts systemd-resolved: its listener on port 53 goes, and /etc/resolv.conf leads to the servers it asks ({own}), so this server asks {own} itself, also while AdGuard Home is down. Then AdGuard Home takes port 53.",
                house::RESOLVED_FILE,
                house::OWN_DNS.join(" ")
            ))
            .undo(crate::undo::LISTED);
            let agreed = if s.flags.adguard.free_port_53 { Some(true) } else { s.remove(&question, true) };
            if agreed != Some(true) {
                s.leave_open("AdGuard Home is installed and answers no DNS: systemd-resolved holds port 53. `moi init adguard --free-port-53` (or `moi init adguard` at a terminal) switches its listener off");
                return Ok(None);
            }
            for line in house::own_dns(s.host.as_ref(), &db, true).map_err(Error::Usage)? {
                s.tell(&line);
            }
            adguard::setup(s.host, &found, &setup).map_err(|e| Error::Usage(e.to_string()))?
        }
        Err(e) => {
            let why = e.to_string();
            s.tell(&why);
            s.leave_open(format!(
                "AdGuard Home is installed and not set up yet ({why}): `moi init adguard` goes on from here"
            ));
            return Ok(None);
        }
    };
    s.changed(
        Change::new(Place::AdGuard, "AdGuard Home's first-time setup", "moi installed it just now")
            .before("its first-time setup page, open to anybody at home")
            .after(format!(
                "the user {user}; DNS answered on {address}, port 53; its page on port {}",
                adguard::WEB_PORT
            ))
            .undo("`moi uninstall` asks whether AdGuard Home goes, with its user and settings"),
    );
    s.changed(
        Change::new(Place::AdGuard, "AdGuard Home's settings", "moi installed it just now, and these are what moi sets in a new one")
            .before("AdGuard Home's own defaults")
            .after("it asks Quad9 (over HTTPS) and 1.1.1.1 for names, checks DNSSEC, blocks with the AdGuard DNS filter, updated every day, keeps statistics for a day and the query log for 90 days")
            .undo("`moi uninstall` asks whether AdGuard Home goes, with its settings; the settings themselves are yours to change on its page"),
    );
    keep_login(s, &login, "moi made this user when it set AdGuard Home up")?;
    s.tell(&format!(
        "AdGuard Home's page is http://{address}:{}. Sign in as {user} with this password, shown this once (moi keeps it in {} as {SECRET}):\n  {password}",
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

/// What replacing an AdGuard Home of the owner's with moi's own would be (ARCHITECTURE.md § An app that was there).
fn offer(docker: &Docker, found: &Found, ending: &str) -> crate::fit::Offer {
    crate::fit::Offer {
        group: "adguard",
        app: "AdGuard Home",
        container: found.container.clone(),
        misfits: adguard::misfits(docker, found),
        own: format!(
            "its own AdGuard Home {} in {DIR}, with a first user of its own and a password moi makes, answering DNS on port 53 of this server",
            adguard::VERSION
        ),
        moved: format!("the names for the house, *.{ending} and {ending}, and the names of your apps kept at home"),
        data: crate::fit::DATA_STAYS.to_string(),
        left: "its block lists, clients, settings and query log, the rewrites you made yourself, and the addresses it handed out where it did (DHCP): moi asks next how your devices come to use the new one. Until the new one answers, nothing at home that asks this server resolves a name"
            .to_string(),
        no: "it stays as it is, and moi works with what it has.".to_string(),
        off: "--no-adguard",
        flag: "--adguard-own",
        also: &[],
    }
}

/// The AdGuard Home in use, where it is the owner's and does not fit.
pub fn unfit(
    host: &Arc<dyn crate::host::Host>,
    config: &crate::config::Config,
    db: &crate::state::db::Db,
    docker: &Docker,
) -> Option<crate::fit::Offer> {
    if !house::kept(db).in_use {
        return None;
    }
    let found = house::adguard(host, docker).filter(|found| !found.mine)?;
    let ending = crate::routes::ending(config).to_string();
    (!adguard::misfits(docker, &found).is_empty()).then(|| offer(docker, &found, &ending))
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
            "{DIR} is there and holds files moi did not write, so moi installs nothing over them. Start the AdGuard Home they belong to, or move the directory away; then `moi init adguard`"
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
        return Err(format!("`docker compose up` in {DIR} failed: {}", out.stderr_str().trim()));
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
    Err(format!(
        "AdGuard Home was started and does not answer yet ({last}): `moi init adguard` goes on from here once it does"
    ))
}

/// The username in `moi.toml`, the password among the secrets; recorded, because `why`.
fn keep_login(s: &mut Session<'_>, login: &Login, why: &str) -> Result<(), Error> {
    let name = crate::secret::name_for(s.host.as_ref(), s.paths, "adguard.password", SECRET);
    // the password is a change of its own, its value before kept in the archive (5N of QA pass 5)
    crate::secret::set(s.host.as_ref(), s.paths, &name, &login.password, why)?;
    let was = crate::config::load(s.host.as_ref(), s.paths).ok().and_then(|l| l.config.adguard.username);
    if was.as_deref() == Some(login.username.as_str()) {
        return Ok(());
    }
    let back =
        crate::undo::keep_copy(s.host.as_ref(), &crate::undo::archive(s.host.as_ref(), s.paths), &s.paths.config);
    s.set("adguard", "username", &quoted(&login.username))?;
    s.set("adguard", "password", &quoted(&format!("secret:{name}")))?;
    s.changed(
        Change::new(
            Place::Server,
            format!("moi's login to AdGuard Home (adguard.username in {})", s.paths.config.display()),
            why,
        )
        .before(was.map_or_else(|| "none".to_string(), |user| format!("the user {user}")))
        .after(format!("the user {}, its password as {name}", login.username))
        .undo(back),
    );
    Ok(())
}

/// Sign in to an AdGuard Home that is set up. The login moi has is used; one that is missing or was
/// refused is asked for, and tried exactly once: AdGuard Home locks an address out after five.
fn sign_in(s: &mut Session<'_>, found: &Found) -> Result<Option<Client>, Error> {
    let (loaded, _, db) = s.state()?;
    let mut record = house::kept(&db);
    match &found.state {
        State::NotAnswering(why) => {
            s.leave_open(format!(
                "AdGuard Home (the container {}) does not answer ({why}): `moi init adguard` once it does",
                found.container
            ));
            return Ok(None);
        }
        State::NotSetUp => {
            s.leave_open(format!(
                "the AdGuard Home in the container {} still shows its first-time setup: finish it on its page (it asks for a user and the ports), then `moi init adguard`",
                found.container
            ));
            return Ok(None);
        }
        State::Open | State::NeedsLogin => {}
    }
    let stored = house::login(s.host.as_ref(), &loaded).filter(|_| !record.login_refused);
    let needs = found.state == State::NeedsLogin;
    let page = found.web.clone().unwrap_or_else(|| format!("the container {}", found.container));
    let (login, fresh) = match (needs, stored) {
        (false, _) => (None, false),
        (true, Some(login)) => (Some(login), false),
        (true, None) => {
            let now = if record.login_refused {
                format!("AdGuard Home at {page} refused the login moi has, so moi cannot keep your apps' names in it.")
            } else {
                format!("AdGuard Home at {page} wants a login, and moi has none for it.")
            };
            let file = s.flags.adguard.adguard_password_file.clone();
            let user = match (&s.flags.adguard.adguard_user, file.is_some() || typing(s)) {
                (Some(user), _) => Some(user.clone()),
                (None, true) if typing(s) => {
                    let question = Question::text(
                        format!("Your login to AdGuard Home (the container {})", found.container),
                        "User name [admin]:",
                        "the user is admin",
                    )
                    .now(now)
                    .yes("the user you sign in to its page with; its password is asked next. moi tries the login once (AdGuard Home locks this server out after five wrong ones) and keeps it: the user in moi.toml, the password in secrets.toml, which only root can read. moi uses it to add and remove its DNS rewrites, nothing else.")
                    .undo("`moi init adguard` asks for another.");
                    match s.answer(&question) {
                        Reply::Said(answer) if !answer.is_empty() => Some(answer),
                        Reply::Said(_) => Some("admin".to_string()),
                        _ => None,
                    }
                }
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
                (Some(user), None) => {
                    let question = Question::secret(
                        format!("The password of {user} in AdGuard Home"),
                        "Password:",
                        "no login is kept, and moi does not keep your apps' names in AdGuard Home. `moi init adguard` asks again.",
                    )
                    .yes("moi signs in with it once, and keeps it in secrets.toml if AdGuard Home takes it.");
                    match s.answer(&question) {
                        Reply::Said(answer) => Some(answer).filter(|a| !a.is_empty()),
                        _ => None,
                    }
                }
            };
            let (Some(username), Some(password)) = (user, password) else {
                s.leave_open("no login to AdGuard Home, so moi cannot keep your apps' names in it: `moi init adguard` at a terminal asks (or `--adguard-user` with `--adguard-password-file`)");
                return Ok(None);
            };
            (Some(Login { username, password }), true)
        }
    };
    match Client::sign_in(s.host, found, login.as_ref()) {
        Ok(client) => {
            if let (Some(login), true) = (&login, fresh) {
                keep_login(s, login, "you typed it, and AdGuard Home took it")?;
            }
            record.login_refused = false;
            house::keep(&db, &record);
            Ok(Some(client))
        }
        Err(e) => {
            if matches!(e, adguard::Error::WrongLogin { .. }) {
                record.login_refused = true;
                house::keep(&db, &record);
            }
            s.tell(&format!("{e}. Nothing was kept."));
            s.leave_open(format!("AdGuard Home: {e}. `moi init adguard` asks again"));
            Ok(None)
        }
    }
}

/// The server asks public DNS servers itself: moi's file for systemd-resolved, or what to check.
fn own_resolver(s: &mut Session<'_>, lan: &Lan) -> Result<(), Error> {
    let (_, _, db) = s.state()?;
    if house::resolved_runs(s.host.as_ref()) {
        match house::own_dns(s.host.as_ref(), &db, false) {
            Ok(lines) => lines.iter().for_each(|line| s.tell(line)),
            Err(why) => s.leave_open(format!(
                "this server may ask AdGuard Home for its own names, and then cannot start or pull images while AdGuard Home is down: {why}"
            )),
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
        s.tell(&format!(
            "This server asks itself for names (/etc/resolv.conf lists {}), so while AdGuard Home is down it cannot start its apps, pull images or reach Cloudflare. Give it public DNS servers ({}) where its network is set up (netplan, NetworkManager or /etc/network/interfaces); moi does not change those files.",
            lan.address,
            house::OWN_DNS.join(", ")
        ));
        s.leave_open(format!(
            "this server asks AdGuard Home for its own names: give it the DNS servers {} in its network settings",
            house::OWN_DNS.join(" and ")
        ));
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
    let what = if dhcp { "DNS (port 53) and DHCP (UDP port 67)" } else { "DNS (port 53)" };
    match firewall.set(house::FIREWALL_OWNER, &wanted, true) {
        Ok(change) if change.changed => s.changed(
            Change::new(
                Place::Server,
                format!("the firewall ({})", firewall.name()),
                "AdGuard Home answers the devices at home, and the firewall let nothing in on those ports",
            )
            .before(format!("{what} closed to the home network"))
            .after(format!("{what} open to {network}, for AdGuard Home"))
            .undo(format!("`moi firewall close 53 --from {network}` and `moi firewall close 53/udp --from {network}`")),
        ),
        Ok(_) => {}
        Err(e) => s.leave_open(format!(
            "the firewall ({}) does not let DNS in from {network} yet, so devices at home cannot reach AdGuard Home ({e}): `moi firewall open 53 --from {network}` and `moi firewall open 53/udp --from {network}`",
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
        s.changed(
            Change::new(
                Place::Server,
                format!("backup.paths in {}", s.paths.config.display()),
                "AdGuard Home's settings, lists and rewrites are part of this server, and a rebuild needs them",
            )
            .before(format!("backup.paths without {DIR}"))
            .after(format!("{DIR} is backed up with the rest every night"))
            .undo(crate::undo::command(crate::undo::Action::ConfigRemove {
                section: "backup".into(),
                key: "paths".into(),
                item: quoted(DIR),
            })),
        );
    }
    Ok(())
}

/// The two rewrites for the ending, and what else the house needs of AdGuard Home.
fn rewrites(s: &mut Session<'_>, docker: &Docker, client: &Client, lan: &Lan) -> Result<(), Error> {
    let (loaded, state, db) = s.state()?;
    let cx = Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let person = typing(s);
    let host = Arc::clone(s.host);
    let ending = crate::routes::ending(&loaded.config).to_string();
    let archive = state.archive().join("house");
    let lan_address = lan.address;
    let mut ask = |name: &str, to: &[String], address: &str| -> Option<bool> {
        if !person {
            return None;
        }
        let to = to.join(", ");
        // one of the owner's that sends the name here already: it works, so the question is only
        // whose it is, and Enter leaves it the owner's
        if to == address {
            let every =
                if name.starts_with("*.") { format!("every name that ends in .{ending}") } else { name.to_string() };
            let question = Question::yes_no(
                format!("The DNS rewrite {name} in AdGuard Home"),
                "Let moi keep it as its own?",
                format!("it stays yours, exactly as it is, and moi leaves it alone: {every} keeps reaching this server."),
            )
            .now(format!("a rewrite of yours, {name} → {address}, already sends {every} here. moi did not make it."))
            .yes(format!(
                "nothing changes in AdGuard Home now; moi keeps {name} as its own: it moves it if this server's address changes, and `moi uninstall` asks about it with moi's other rewrites."
            ))
            .undo("`moi init adguard` asks again; answer no and it is yours again.");
            return crate::talk::ask_yes_no(host.as_ref(), &question, false);
        }
        let question = Question::yes_no(
            format!("The DNS rewrite {name} in AdGuard Home"),
            "Put this server in its place?",
            format!("it stays as it is: devices at home that ask for {name} keep getting {to}, so names that end in .{ending} do not reach your apps through this server. `moi init adguard` asks again."),
        )
        .now(format!("AdGuard Home answers {name} with {to}. moi did not make that rewrite."))
        .yes(format!(
            "moi keeps a copy of it in {}, deletes it, and adds {name} → {address} in its place: every device at home that asks for {name} then reaches this server ({lan_address}), where your proxy sends each name to its app.",
            archive.display()
        ))
        .undo(format!("{} (it puts {name} → {to} back)", crate::undo::LISTED));
        crate::talk::ask_yes_no(host.as_ref(), &question, false)
    };
    let synced = house::sync_with(&cx, docker, Some(client), Some(&mut ask));
    for line in &synced.lines {
        s.tell(line);
    }
    for problem in synced.problems.into_iter().chain(synced.open) {
        s.leave_open(problem);
    }
    Ok(())
}

/// The steps on the router that hand out AdGuard Home as the DNS server.
fn router_steps(lan: &Lan, ending: &str) -> Steps {
    let address = lan.address;
    let steps = Steps::new(
        "On your router: hand out AdGuard Home as the DNS server",
        format!(
            "moi waits up to a minute for a device at home to ask AdGuard Home. Switch the Wi-Fi of a phone off and on again, so that it takes the new DNS server. AdGuard Home's page lists every device that asks: Dashboard, Top clients, at http://{address}:{}.",
            adguard::WEB_PORT
        ),
        "a device takes the new DNS server only when it joins the network again or its lease runs out (often after a day): switch its Wi-Fi off and on, or restart it. If no device asks even then, look at step 3 again: a second DNS server there, or a router that hands out itself whatever you typed (some do), keeps devices away from AdGuard Home. Then let AdGuard Home hand out the addresses instead: `moi init adguard --adguard-devices dhcp`.",
    )
    .why(format!(
        "devices at home ask for names wherever the router tells them to. Only once it tells them {address} do names like jellyfin.{ending} work on them."
    ));
    let steps = match lan.gateway {
        Some(gateway) => steps.at(
            "On a computer or phone at home, open your router's page in a browser and sign in (the address and the login are often on a sticker on the router):",
            format!("http://{gateway}"),
        ),
        None => steps.step("On a computer or phone at home, open your router's page in a browser and sign in: its address and the login are often on a sticker on the router."),
    };
    steps
        .step("Find the settings of the home network's DHCP server: often under LAN, Local network, Network or DHCP (on some routers under Advanced). Look for a field called DNS server, Primary DNS or DNS 1, near the range of addresses it hands out.")
        .careful(
            format!("Type {address} as the DNS server, and leave the second one (Secondary DNS, DNS 2) empty; where it cannot be empty, type {address} there too."),
            "change the DNS server the router hands out to devices (LAN or DHCP), not the one it uses itself (WAN or Internet): set there, every question comes from the router, and a public second server beside it makes names at home fail at random",
        )
        .step("Save (or Apply). Some routers restart, and the internet is gone for a minute.")
        .step("Come back here and press Enter.")
}

/// The steps on the router that switch its DHCP server off, before AdGuard Home's goes on.
fn router_dhcp_off(lan: &Lan) -> Steps {
    let interface = &lan.interface;
    let steps = Steps::new(
        "On your router: switch its DHCP server off",
        format!("moi asks the network whether another DHCP server still answers on {interface}, and switches AdGuard Home's on only when none does."),
        "if one still answers, AdGuard Home's is not switched on and nothing changes. Look for a second DHCP setting (some routers have one per network: Wi-Fi, guest; a mesh system has its own app), switch it off too, then `moi init adguard --adguard-devices dhcp`. To go back, switch the router's DHCP server on again.",
    )
    .why("two DHCP servers in one network hand out addresses that clash, and devices drop off the network at random");
    let steps = match lan.gateway {
        Some(gateway) => steps.at(
            "On a computer or phone at home, open your router's page in a browser and sign in (the address and the login are often on a sticker on the router):",
            format!("http://{gateway}"),
        ),
        None => steps.step("On a computer or phone at home, open your router's page in a browser and sign in: its address and the login are often on a sticker on the router."),
    };
    steps
        .step("Find the settings of the home network's DHCP server: often under LAN, Local network, Network or DHCP (on some routers under Advanced).")
        .careful(
            "Switch the DHCP server off (Disable, or untick Enable DHCP server), and Save.",
            "do it only now, right before AdGuard Home's goes on: in between, a device that joins gets no address",
        )
        .step("Come back here and press Enter.")
}

/// Wait for the owner to finish `steps`: `true` for Enter, `false` for `later` or nobody.
fn done_with(s: &mut Session<'_>, steps: &Steps, later: &str) -> bool {
    s.tell(&steps.render(crate::talk::width()));
    let question = Question::text("Once it is saved", "Enter when it is done, or type later:", later);
    matches!(s.answer(&question), Reply::Said(answer) if answer.trim().is_empty())
}

/// How the devices in the house come to use AdGuard Home.
fn devices(s: &mut Session<'_>, client: &mut Client, lan: &Lan) -> Result<(), Error> {
    let (_, _, db) = s.state()?;
    let record = house::kept(&db);
    // AdGuard Home hands out the addresses from this server: whether the server keeps its own is
    // checked on every run that comes here, set up or not
    if record.in_use
        && record.devices.as_deref() == Some("dhcp")
        && !s.change
        && s.flags.adguard.adguard_devices.is_none()
    {
        own_address_with_dhcp_here(s, lan);
        return Ok(());
    }
    if !record.in_use || (record.devices.is_some() && !s.change && s.flags.adguard.adguard_devices.is_none()) {
        return Ok(());
    }
    let address = lan.address;
    let ending = ending(s);
    let decide = |how: &str| {
        let mut record = house::kept(&db);
        record.devices = Some(how.to_string());
        house::keep(&db, &record);
    };
    // one that hands out addresses already is left as it is
    if client.dhcp().is_ok_and(|dhcp| dhcp.on) {
        s.tell(
            "AdGuard Home hands out the addresses at home already, and itself as the DNS server: nothing to change there.",
        );
        decide("dhcp");
        own_address_with_dhcp_here(s, lan);
        return Ok(());
    }
    // the router set up before is what is there: said, and nothing asked (only a flag changes it)
    if record.devices.as_deref() == Some("router") && s.flags.adguard.adguard_devices.is_none() {
        s.say(&format!(
            "The devices at home use AdGuard Home through your router, which hands out {address} as the DNS server. `moi init adguard --adguard-devices dhcp` or `none` changes that."
        ));
        return Ok(());
    }
    let how = match &s.flags.adguard.adguard_devices {
        Some(how) => how.clone(),
        // nobody stands at the router in a run that asks nothing
        None if s.flags.yes => "none".to_string(),
        None => {
            let range = lan.dhcp_range().map(|(first, last)| format!(" ({first} to {last})")).unwrap_or_default();
            let question = Question::yes_no(
                "How the devices at home come to use AdGuard Home",
                "Which way?",
                format!("(Not now) nothing changes on your router or your devices: only a device whose DNS server you set to {address} by hand uses AdGuard Home. `moi init adguard` asks again."),
            )
            .now(format!(
                "AdGuard Home answers on {address}, port 53. Your devices still ask the DNS server your router hands out, so names like jellyfin.{ending} do not work on them yet. Once they use AdGuard Home they depend on this server for every name: while it or AdGuard Home is down, they reach no site. Give them no second, public DNS server beside it: they ask whichever answers first, and names that end in .{ending} then fail at random."
            ))
            .yes(format!(
                "Router: you type {address} as the DNS server in your router's settings (moi shows the steps, then checks that a device asks AdGuard Home). Best where the router can do it: devices still get an address while this server is down. AdGuard Home hands out the addresses: it becomes the DHCP server at home{range}, for a router that cannot set the DNS server; the router's own DHCP server is switched off first."
            ))
            .undo("none from moi for the router: its DNS server is your router's setting, which moi only shows the steps for. For AdGuard Home's addresses, `moi undo` lists the change with the code that switches its DHCP server off again (then switch the router's on)");
            let options = [
                format!("The router hands out {address} (best)"),
                "AdGuard Home hands out the addresses".to_string(),
                "Not now".to_string(),
            ];
            let options: Vec<&str> = options.iter().map(String::as_str).collect();
            if !typing(s) {
                s.leave_open("how the devices at home come to use AdGuard Home: `moi init adguard` at a terminal asks (or `--adguard-devices router|dhcp|none`)");
                return Ok(());
            }
            match crate::talk::ask_choice(s.host.as_ref(), &question, &options, 0) {
                Some(n) => HOW[n].to_string(),
                None => {
                    s.leave_open("how the devices at home come to use AdGuard Home: `moi init adguard` at a terminal asks (or `--adguard-devices router|dhcp|none`)");
                    return Ok(());
                }
            }
        }
    };
    match how.as_str() {
        "router" => {
            decide("router");
            if typing(s) {
                let steps = router_steps(lan, &ending);
                if done_with(
                    s,
                    &steps,
                    "moi does not check now; AdGuard Home's page lists the devices that ask (Dashboard, Top clients)",
                ) {
                    router_test(s, client, lan, &steps);
                }
            } else {
                s.tell(&router_steps(lan, &ending).render(crate::talk::width()));
            }
        }
        "dhcp" => {
            if hand_out(s, client, lan)? {
                decide("dhcp");
                firewall(s, lan, true);
            }
        }
        _ => {
            s.tell(&format!(
                "Only devices whose DNS server you set to {address} by hand use AdGuard Home. `moi init adguard` asks again."
            ));
            decide("none");
        }
    }
    Ok(())
}

/// Whether a device of the house has asked AdGuard Home: the one proof this server can see that the
/// router hands it out.
fn router_test(s: &mut Session<'_>, client: &Client, lan: &Lan, steps: &Steps) {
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
        Some(device) => s.tell(&format!("It works: {device} asks AdGuard Home.")),
        None => {
            s.tell(&format!("No device has asked AdGuard Home yet. That is no fault by itself: {}", steps.fails));
            s.leave_open(format!(
                "no device at home has asked AdGuard Home yet: switch a phone's Wi-Fi off and on, then look at AdGuard Home's Dashboard (http://{own}:{}), Top clients",
                adguard::WEB_PORT
            ));
        }
    }
}

/// With AdGuard Home handing out the addresses from inside this server, the server must not take its
/// own address from it: after a restart where AdGuard Home comes up late it would have none, and
/// neither would anything at home. Said where it is set on the server; a lease is a problem, with
/// the steps at a terminal.
fn own_address_with_dhcp_here(s: &mut Session<'_>, lan: &Lan) {
    if crate::lan::fixed(s.host.as_ref(), lan) == Some(false) && !typing(s) {
        s.leave_open(format!(
            "this server's address {} is a lease from AdGuard Home's DHCP server, which runs on this server: after a restart where AdGuard Home comes up late, this server and every device at home are left without an address. `moi init adguard` at a terminal shows how to set it on the server",
            lan.address
        ));
        return;
    }
    if !keeps_its_address(s, lan, "nothing changes now: this server goes on taking its address from AdGuard Home") {
        s.leave_open(format!(
            "this server's address {} is still a lease from AdGuard Home's DHCP server, which runs on this server: `moi init adguard` shows the steps again",
            lan.address
        ));
    }
}

/// Whether this server keeps its address when the router's DHCP server is off: said where it does;
/// where it is a lease, the steps that set it on the server, and `ip` asked again after them.
fn keeps_its_address(s: &mut Session<'_>, lan: &Lan, no: &str) -> bool {
    match crate::lan::fixed(s.host.as_ref(), lan) {
        Some(true) => {
            s.tell(&format!(
                "This server keeps its address {}: it is set on the server itself, not a lease from a DHCP server.",
                lan.address
            ));
            true
        }
        None => {
            s.tell(&format!(
                "moi could not read whether this server's address {} is set on it or a lease from the router (`ip -j addr` did not say). If it is a lease, set it on the server first: the router hands out none once its DHCP server is off.",
                lan.address
            ));
            true
        }
        Some(false) => {
            let steps = crate::lan::fix_address_steps(s.host.as_ref(), lan);
            if !done_with(s, &steps, no) {
                return false;
            }
            if crate::lan::fixed(s.host.as_ref(), lan) == Some(false) {
                s.tell(&format!("{}: {}", lan.address, steps.fails));
                return false;
            }
            true
        }
    }
}

/// AdGuard Home as the DHCP server: only when no other answers, and after the range was shown.
fn hand_out(s: &mut Session<'_>, client: &Client, lan: &Lan) -> Result<bool, Error> {
    let (Some(gateway), Some(mask), Some((first, last))) = (lan.gateway, lan.mask(), lan.dhcp_range()) else {
        s.tell(&format!(
            "moi cannot propose a range of addresses for this network (its router or its size could not be read). Switch DHCP on in AdGuard Home's page yourself: http://{}:{}, Settings → DHCP settings.",
            lan.address,
            adguard::WEB_PORT
        ));
        s.leave_open("AdGuard Home hands out no addresses yet: in its page, Settings → DHCP settings");
        return Ok(false);
    };
    let interface = lan.interface.clone();
    for attempt in 0..2 {
        match client.other_dhcp(&interface) {
            OtherDhcp::None => break,
            OtherDhcp::Answers if attempt == 0 && typing(s) => {
                s.tell(&format!(
                    "Another DHCP server answers on {interface}: the router's, usually. It has to go first."
                ));
                // this server must keep its address once the router hands out none
                if !keeps_its_address(s, lan, "nothing changes: the router keeps handing out the addresses") {
                    s.leave_open(format!(
                        "AdGuard Home hands out no addresses: this server's address {} is a lease from the router, which it would lose. `moi init adguard --adguard-devices dhcp` once it is set on the server",
                        lan.address
                    ));
                    return Ok(false);
                }
                let steps = router_dhcp_off(lan);
                if !done_with(s, &steps, "nothing changes: the router keeps handing out the addresses") {
                    s.leave_open("AdGuard Home hands out no addresses: the router's DHCP server is still on. `moi init adguard --adguard-devices dhcp` once it is off");
                    return Ok(false);
                }
            }
            OtherDhcp::Answers => {
                s.tell(&format!(
                    "Another DHCP server still answers on {interface}, so AdGuard Home's was not switched on: two of them hand out addresses that clash. Switch the router's DHCP server off first ({}).",
                    crate::lan::router_page(s.host.as_ref())
                ));
                s.leave_open("AdGuard Home hands out no addresses: another DHCP server answers. `moi init adguard --adguard-devices dhcp` once the router's is off");
                return Ok(false);
            }
            OtherDhcp::Unknown(why) => {
                s.tell(&format!(
                    "moi could not find out whether another DHCP server answers on {interface} ({why}), so AdGuard Home's was not switched on."
                ));
                s.leave_open(
                    "AdGuard Home hands out no addresses: `moi init adguard --adguard-devices dhcp` asks again",
                );
                return Ok(false);
            }
        }
    }
    let address = lan.address;
    let question = Question::yes_no(
        "AdGuard Home as the DHCP server at home",
        "Switch it on?",
        "AdGuard Home hands out no addresses. If you switched the router's DHCP server off, switch it on again, or devices that join get no address. `moi init adguard --adguard-devices dhcp` asks again.",
    )
    .now(format!("no DHCP server answers on {interface}, and AdGuard Home's is off."))
    .yes(format!(
        "AdGuard Home hands out {first} to {last} on {interface}, each for a day, with {gateway} as the router, mask {mask}, and itself ({address}) as the DNS server. Devices take it when they next join the network. The firewall lets DHCP (UDP port 67) in."
    ))
    .undo(format!("{}; then switch the router's DHCP server on again", crate::undo::LISTED));
    match s.confirm(&question, true) {
        Some(true) => {}
        _ => {
            s.leave_open("AdGuard Home hands out no addresses: `moi init adguard --adguard-devices dhcp`");
            return Ok(false);
        }
    }
    let range = DhcpRange { interface: interface.clone(), gateway, subnet_mask: mask, first, last, lease: DAY };
    match client.dhcp_on(&range) {
        Ok(()) => {
            s.changed(
                Change::new(
                    Place::AdGuard,
                    format!("AdGuard Home's DHCP server on {interface}"),
                    "you chose that AdGuard Home hands out the addresses at home",
                )
                .before("off")
                .after(format!(
                    "on: it hands out {first} to {last}, each for a day, with {gateway} as the router and itself ({address}) as the DNS server"
                ))
                .undo(format!(
                    "{}; then switch the router's DHCP server on again",
                    crate::undo::command(crate::undo::Action::AdGuardDhcpOff)
                )),
            );
            Ok(true)
        }
        Err(e) => {
            s.tell(&format!("{e}."));
            s.leave_open(format!("AdGuard Home hands out no addresses: {e}"));
            Ok(false)
        }
    }
}
