//! § 7 secrets written into scripts, § 8 programs listening outside Docker, § 9 monitoring integrity.

use std::collections::BTreeSet;

use serde_json::Value;

use super::Level;
use super::Section;
use crate::config::Config;
use crate::redact::mask_token;
use crate::snapshot::View;

/// `[export ]NAME=value` at the start of a line, NAME containing KEY/TOKEN/PASS/SECRET, value a literal
/// of 16+ token characters.
pub(crate) fn hardcoded_secret(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let line = line.strip_prefix("export").map_or(line, str::trim_start);
    let (name, value) = line.split_once('=')?;
    let named = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && ["KEY", "TOKEN", "PASS", "SECRET"].iter().any(|k| name.contains(k));
    let literal = value.trim_start_matches(['"', '\'']);
    let length = literal.chars().take_while(|c| c.is_ascii_alphanumeric() || "+/_-".contains(*c)).count();
    (named && length >= 16).then_some(name)
}

pub(super) fn secrets(view: &View<'_>) -> Section {
    let mut s = Section::new("secrets", "Secrets written into scripts");
    let mut found = BTreeSet::new();
    for script in view.lines("scripts/index.txt") {
        for line in view.file(&script).unwrap_or_default().lines() {
            if let Some(name) = hardcoded_secret(line) {
                found.insert(format!("`{script}`: {name}"));
            }
        }
    }
    for item in found {
        s.info(format!("{item} — captured and restored as it is; move it to `secrets.toml` (moi's checks read `secret:` references)"));
    }
    s.or_nothing("none found")
}

/// What moi cannot do on this system (ARCHITECTURE.md § The system): the same facts as `moi doctor`.
/// Nothing to say is no section.
pub(super) fn system(host: &dyn crate::host::Host, config: &Config) -> Option<Section> {
    let system = crate::system::detect(host);
    let mut s = Section::new("system", "This system");
    for sentence in [system.untested(), system.advice()].into_iter().flatten() {
        s.info(sentence);
    }
    for finding in crate::system::parts::survey(host, &system, Some(config)).iter().filter(|f| f.broken()) {
        s.gap(finding.line());
    }
    (!s.blocks.is_empty()).then_some(s)
}

/// devbox (ARCHITECTURE.md § devbox): its configuration and the gateway's history are identity; the VM's disk is not.
pub(super) fn devbox(
    view: &View<'_>,
    identity: &crate::backup::Identity,
    kept_dns: Option<&crate::devbox::dns::Kept>,
) -> Option<Section> {
    use crate::backup::Coverage;
    view.json("devbox/status.json")["instance"].as_str()?;
    let mut s = Section::new("devbox", "devbox");
    for path in crate::devbox::records::IDENTITY {
        match identity.coverage(path) {
            Coverage::Covered(why) => s.ok(format!("`{path}` is in the backup ({why})")),
            _ => s.gap(format!("`{path}` is not in the backup: it is what a rebuilt devbox is made from — `moi data keep {path}` keeps it in the backup")),
        }
    }
    match identity.coverage("/var/lib/incus") {
        Coverage::Fungible(reason) => s.finding(Level::Fungible, format!("`/var/lib/incus` (the disk and saved memory of the devbox's VM){}", if reason.is_empty() { String::new() } else { format!(" — {reason}") })),
        Coverage::Covered(_) => s.gap("`/var/lib/incus` is in the backup: the disk of the devbox's VM is large and `moi devbox up` rebuilds it — `moi data fungible /var/lib/incus` takes it out".to_string()),
        _ => s.gap("`/var/lib/incus` (the disk of the devbox's VM) is neither backed up nor declared data that can be had again: `moi data fungible /var/lib/incus --why \"the devbox's VM, rebuilt by moi devbox up\"` says that it is rebuilt".to_string()),
    }
    // moi keeps the SSH host's record (ARCHITECTURE.md § devbox (DNS)): a DDNS tool writing it too fights moi
    if let Some(kept) = kept_dns {
        let containers = view.json("docker/containers.json");
        let writers = crate::devbox::dns::other_writers(
            containers.as_array().into_iter().flatten().map(|c| {
                let env = c["env"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                (c["name"].as_str().unwrap_or_default(), c["image"].as_str().unwrap_or_default(), env)
            }),
            &kept.host,
        );
        for container in writers {
            s.info(format!("the DDNS container `{container}` also writes `{}`, whose record moi keeps (`[devbox] dns`): two writers fight over it — take the name out of the container's settings, or set `[devbox] dns = \"off\"`", kept.host));
        }
    }
    Some(s)
}

/// sshd behind a public name (ARCHITECTURE.md § SSH): passwords and root logins are worth an entry of their own.
pub(super) fn ssh_access(view: &View<'_>) -> Option<Section> {
    let access = view.json("ssh/access.json");
    let hostname = access["hostname"].as_str()?;
    let mut s = Section::new("ssh", "SSH from outside");
    let sshd = &access["sshd"];
    if !sshd.is_object() {
        s.info(format!("`sshd -T` could not be asked: check by hand that passwords and root logins are off — sshd answers at the public name {hostname}"));
        return Some(s);
    }
    if sshd["passwordauthentication"] != "no" || sshd["kbdinteractiveauthentication"] == "yes" {
        s.gap(format!("sshd accepts passwords, and it answers at the public name {hostname}: `moi ssh up` turns that off, or says why it cannot"));
    }
    if sshd["permitrootlogin"] == "yes" {
        s.gap(format!("sshd lets root log in with a password, and it answers at the public name {hostname}: set `PermitRootLogin prohibit-password` or `no`"));
    }
    let keys = access["authorized_keys"].as_array().map_or(0, Vec::len);
    if keys == 0 {
        s.gap(format!(
            "no key may log in as {} yet: `moi ssh connect` prints the lines for your computer; run them there, then run their last line, a `moi ssh authorize '…'`, on this server",
            access["user"].as_str().unwrap_or("the ssh user")
        ));
    }
    Some(s.or_nothing(&format!("sshd at {hostname} takes public keys only; {keys} keys may log in")))
}

/// The incus bridge a dnsmasq listens on (`0.0.0.0%incusbr0:67`): incus starts one for each of its
/// networks, with its DHCP and DNS.
fn incus_bridge<'a>(program: &str, address: &'a str) -> Option<&'a str> {
    if program != "dnsmasq" {
        return None;
    }
    let (_, interface) = address.split_once('%')?;
    let bridge = interface.rsplit_once(':').map_or(interface, |(name, _)| name).trim_end_matches(']');
    bridge.starts_with("incusbr").then_some(bridge)
}

pub(super) fn listeners(view: &View<'_>) -> Section {
    let mut s = Section::new("listeners", "Programs listening on the server outside Docker");
    const EXPECTED: [&str; 7] =
        ["docker-proxy", "systemd-resolve", "sshd", "systemd", "chronyd", "dockerd", "containerd"];
    let containers = view.containers();
    // a drop-in changes a unit, and is none: it can name any other unit it starts after
    let units: Vec<String> = view.custom_units().into_iter().filter(|u| !u.contains(".d/")).collect();
    let mut seen = BTreeSet::new();
    for line in view.volatile_lines("listening.txt") {
        let mut fields = line.splitn(3, ' ');
        let (Some(proto), Some(address), Some(users)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let programs: BTreeSet<&str> = users.split('"').skip(1).step_by(2).collect();
        if programs.is_empty() || programs.iter().all(|p| EXPECTED.contains(p)) {
            continue;
        }
        for program in programs.into_iter().filter(|p| !EXPECTED.contains(p)) {
            let lower = program.to_lowercase();
            // a host-network container is "outside Docker" to the kernel, but Docker brings it back
            let container = containers.iter().find(|c| {
                c["host_config"]["NetworkMode"] == "host"
                    && [c["name"].as_str(), c["image"].as_str()].iter().flatten().any(|v| {
                        let v = v.to_lowercase();
                        v.contains(&lower)
                            || lower.contains(v.rsplit('/').next().unwrap_or(&v).split(':').next().unwrap_or(&v))
                    })
            });
            let unit = units.iter().find(|u| view.file(u).is_some_and(|t| t.to_lowercase().contains(&lower)));
            let provider = match (container, unit) {
                (Some(c), _) => format!("container {} (host network)", c["name"].as_str().unwrap_or_default()),
                (None, Some(unit)) => format!("unit {}", unit.rsplit('/').next().unwrap_or(unit)),
                (None, None) => String::new(),
            };
            if !seen.insert(format!("{proto} {address} {program}")) {
                continue;
            }
            // incus's own dnsmasq, serving the VMs of one of its bridges
            if let Some(bridge) = incus_bridge(program, address) {
                s.ok(format!(
                    "{proto} {address} — {program}: incus's, for the network {bridge}, which incus makes with it again (for the devbox's VM, `moi devbox up`)"
                ));
                continue;
            }
            if provider.is_empty() {
                s.info(format!("{proto} {address} — {program}: make sure a package, unit or script the rebuild recreates provides it"));
            } else {
                s.ok(format!("{proto} {address} — {program}: provided by {provider}"));
            }
        }
    }
    s.or_nothing("only the usual (sshd, docker-proxy, systemd)")
}

pub(super) fn monitoring(view: &View<'_>, config: &Config, told: Option<&crate::monitors::Told>) -> Section {
    let mut s = Section::new("monitoring", "Monitoring integrity");
    // not a gap in what is kept, and still the first thing to know: a check that fails in silence
    if let Some(nobody) = told.and_then(crate::monitors::Told::nobody) {
        // the screen has this as a line of its own, with the same command: no gap here, or it counts twice
        s.info(format!("{nobody}: `moi init monitors` asks how this server should tell you"));
    }
    let kuma = view.json("monitoring/kuma-monitors.json");
    let monitors: Vec<&Value> = kuma["monitors"].as_array().into_iter().flatten().collect();
    let integrations = view.list("monitoring/integrations.json");
    let last = view.volatile("kuma-last.json");
    let last: Value = serde_json::from_str(&last).unwrap_or(Value::Null);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();

    let pushes: Vec<&Value> = integrations.iter().filter(|i| i["kind"] == "uptime-kuma-push").collect();
    let tokens: BTreeSet<String> = monitors.iter().map(|m| text(&m["push_token"])).filter(|t| !t.is_empty()).collect();
    let feeder_name = |i: &Value| {
        if i["file"].is_string() { text(&i["file"]) } else { format!("container {}", text(&i["container"])) }
    };

    if !monitors.is_empty() {
        // moi's own monitors are fed by moi's daemon (and devbox's by devbox), which no captured file shows
        let own = |m: &Value| crate::monitors::owner_in_snapshot(m).is_some();
        for m in monitors.iter().filter(|m| m["type"] == "push" && !own(m)) {
            let token = text(&m["push_token"]);
            if !pushes.iter().any(|i| i["stale_copy"] != true && text(&i["token"]) == token) {
                s.info(format!(
                    "push monitor **{}** ({}): nothing captured on this server pushes to it",
                    text(&m["name"]),
                    mask_token(&token)
                ));
            }
        }
        for i in &pushes {
            let token = text(&i["token"]);
            if i["stale_copy"] == true {
                let known = if tokens.contains(&token) { "a live monitor's token" } else { "a token no monitor has" };
                s.info(format!(
                    "`{}` is a stale copy holding {known} ({}): delete it",
                    text(&i["file"]),
                    mask_token(&token)
                ));
            } else if !tokens.contains(&token) {
                s.info(format!(
                    "{} pushes to {} with a token no monitor has ({}): its reports go nowhere",
                    feeder_name(i),
                    text(&i["base"]),
                    mask_token(&token)
                ));
            }
        }
        for m in &monitors {
            let name = text(&m["name"]);
            let message = last[&name]["msg"].as_str().unwrap_or_default();
            if message.contains("[object Object]") || message.contains("undefined") {
                s.info(format!("monitor **{name}** last received a malformed message (`{message}`): whatever feeds it sends an object, not text"));
            }
        }
    } else if !pushes.is_empty() {
        s.info(format!(
            "{} push integration(s) found, but Uptime Kuma's monitor list is not readable from this server",
            pushes.len()
        ));
    }

    // moi's own checks and where their results go
    let custom = |check: &str| config.checks.custom.iter().any(|c| c.name == check);
    let mut unmade = Vec::new();
    for (check, monitor) in crate::monitors::check_monitors(config) {
        match monitor {
            // a built-in check has its monitor whenever Uptime Kuma is configured
            None if !custom(&check) => {}
            None => s.info(format!("check **{check}** has no `monitor`: its result is only visible in `moi check`")),
            Some(name)
                if !monitors.is_empty()
                    && !monitors
                        .iter()
                        .any(|m| crate::monitors::owner_in_snapshot(m) == Some(&format!("check:{check}"))) =>
            {
                unmade.push(format!("**{check}** (\"{name}\")"));
            }
            Some(_) => {}
        }
    }
    // one line, for one command makes them all
    if !unmade.is_empty() {
        s.gap(format!(
            "{} of moi's checks {} to a monitor moi has not made in Uptime Kuma yet: {}. `moi monitors sync` makes {}",
            unmade.len(),
            if unmade.len() == 1 { "reports" } else { "report" },
            unmade.join(", "),
            if unmade.len() == 1 { "it" } else { "them" },
        ));
    }
    s.or_nothing("nothing found")
}

/// What moi made on this server (ARCHITECTURE.md § The whole (Verify and audit)): for each
/// piece that is here, whether a rebuild has it back, and what a reboot or the router loses. Nothing
/// made is no section.
pub(super) fn pieces(
    host: &dyn crate::host::Host,
    config: &Config,
    identity: &crate::backup::Identity,
    db: Option<&crate::state::db::Db>,
) -> Option<Section> {
    use crate::backup::Coverage;
    let mut s = Section::new("pieces", "What moi made");
    let apps: [(&str, &str, bool); 5] = [
        ("Uptime Kuma", crate::monitors::install::DIR, crate::monitors::install::installed(host)),
        ("AdGuard Home", crate::house::DIR, crate::init::adguard::installed(host)),
        ("Homepage", crate::homepage::first::DIR, crate::homepage::install::installed(host)),
        ("Beszel's hub", crate::beszel::install::DIR, crate::beszel::install::installed(host)),
        ("Traefik", crate::proxy::own::DIR, crate::proxy::own::installed(host)),
    ];
    for (name, dir, _) in apps.iter().filter(|(_, _, ours)| *ours) {
        match identity.coverage(dir) {
            Coverage::Covered(why) => {
                s.ok(format!("{name}: `{dir}` is in the backup ({why}); a rebuild starts it again"))
            }
            Coverage::Fungible(why) => {
                s.info(format!("{name}: `{dir}` is declared data that can be had again ({why}): a rebuild starts it empty"))
            }
            _ => s.gap(format!(
                "{name}: `{dir}` is not in the backup, and a rebuild starts it empty — `moi data keep {dir}` keeps it in the backup"
            )),
        }
    }
    let Some(db) = db else { return (!s.blocks.is_empty()).then_some(s) };
    let pieces = crate::cloudflare::pieces::Pieces::load(db);
    let book = crate::routes::Book::load(db);
    if pieces.tunnel.is_some() || book.names.iter().any(|e| e.public) {
        s.info("Cloudflare (the tunnel, Access, the records): recorded in moi's database, which is in the state bundle; after a rebuild the daemon finds each by its id and makes none a second time");
    }
    if !book.names.is_empty() {
        s.info(format!("{} names in the proxy: the proxy's own configuration is backed up with it; the daemon puts moi's back within 5 minutes", book.names.len()));
    }
    if !crate::certificate::kept(db).names.is_empty() {
        s.info("the certificate for the names at home: not restored; the daemon asks Let's Encrypt for a new one after a rebuild");
    }
    if !crate::house::kept(db).rewrites.is_empty() {
        s.info("AdGuard Home's rewrites: the daemon gives them this server's address within 5 minutes");
    }
    if crate::devbox::router::kept(db).made.is_some() {
        s.info("the router's port for devbox (UPnP): lost when the router restarts or the lease runs out; the daemon maps it again within 10 minutes");
    }
    if !crate::homepage::cards::written(db).is_empty() {
        s.info("Homepage's cards: written again by the daemon from moi's names");
    }
    if config.beszel.enabled {
        s.info(
            "Beszel's agent and relay: services of the server made again by `moi restore` (phase `metrics`) with the hub's key",
        );
    }
    if crate::screen::login::installed(host) {
        s.info("the screen at login: set up again by `moi restore` for the new server's own text");
    }
    (!s.blocks.is_empty()).then_some(s)
}
