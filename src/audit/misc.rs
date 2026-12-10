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
        s.review(format!("{item} — captured and restored as it is; move it to `secrets.toml` (moi's checks read `secret:` references)"));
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
            _ => s.gap(format!("`{path}` is not in the backup: it is what a rebuilt devbox is made from — add it to `backup.paths` (`moi devbox up` does)")),
        }
    }
    match identity.coverage("/var/lib/incus") {
        Coverage::Fungible(reason) => s.finding(Level::Fungible, format!("`/var/lib/incus` (the VM's disk and saved memory){}", if reason.is_empty() { String::new() } else { format!(" — {reason}") })),
        Coverage::Covered(_) => s.review("`/var/lib/incus` is in the backup: the VM's disk is large and `moi devbox up` rebuilds it — declare it under `[data] fungible`".to_string()),
        _ => s.review("`/var/lib/incus` (the VM's disk) is neither backed up nor declared replaceable: add it to `[data] fungible` with the reason \"devbox VM, rebuilt by `moi devbox up`\"".to_string()),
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
            s.review(format!("the DDNS container `{container}` also writes `{}`, whose record moi keeps (`[devbox] dns`): two writers fight over it — take the name out of the container's settings, or set `[devbox] dns = \"off\"`", kept.host));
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
        s.review(format!("`sshd -T` could not be asked: check by hand that passwords and root logins are off — sshd answers at the public name {hostname}"));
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
        s.review(format!(
            "no key may log in as {} yet: `moi ssh authorize` on the server, with the key a computer's setup prints",
            access["user"].as_str().unwrap_or("the ssh user")
        ));
    }
    Some(s.or_nothing(&format!("sshd at {hostname} takes public keys only; {keys} keys may log in")))
}

pub(super) fn listeners(view: &View<'_>) -> Section {
    let mut s = Section::new("listeners", "Programs listening on the host outside Docker");
    const EXPECTED: [&str; 6] = ["docker-proxy", "systemd-resolve", "sshd", "systemd", "chronyd", "dockerd"];
    let containers = view.containers();
    let units = view.custom_units();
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
            if provider.is_empty() {
                s.review(format!("{proto} {address} — {program}: make sure a package, unit or script the rebuild recreates provides it"));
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
        s.review(format!("{nobody}: `moi init` asks how this server should tell you"));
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
                s.review(format!(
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
                s.review(format!(
                    "`{}` is a stale copy holding {known} ({}): delete it",
                    text(&i["file"]),
                    mask_token(&token)
                ));
            } else if !tokens.contains(&token) {
                s.gap(format!(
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
                s.review(format!("monitor **{name}** last received a malformed message (`{message}`): whatever feeds it sends an object, not text"));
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
    for (check, monitor) in crate::monitors::check_monitors(config) {
        match monitor {
            // a built-in check has its monitor whenever Uptime Kuma is configured
            None if !custom(&check) => {}
            None => s.review(format!("check **{check}** has no `monitor`: its result is only visible in `moi check`")),
            Some(name)
                if !monitors.is_empty()
                    && !monitors
                        .iter()
                        .any(|m| crate::monitors::owner_in_snapshot(m) == Some(&format!("check:{check}"))) =>
            {
                s.review(format!("check **{check}** reports to monitor \"{name}\", which moi has not made in Uptime Kuma yet (`moi monitors sync` makes it)"));
            }
            Some(_) => {}
        }
    }
    s.or_nothing("nothing found")
}
