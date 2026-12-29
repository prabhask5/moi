//! Where every key of `moi.toml` comes from (ARCHITECTURE.md § Init (Where each key comes from)).
//!
//! Nobody edits the file: a key is found on the machine by `moi init`, asked for by one of its groups
//! of questions, set by the command that needs it, or has a default that is right on any server.
//! `tests/suite/init_asks.rs` holds this table to the schema (a new key without an entry fails there), and to
//! the table in ARCHITECTURE.md, which is [`markdown`].

use std::fmt::Write as _;

/// Where a key's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `moi init` reads it off the machine and writes it; run again, it shows what the machine has
    /// that the file lacks and asks whether to take it. The group that does so.
    Found(&'static str),
    /// A question of `moi init`, in this group.
    Asked(&'static str),
    /// A command writes it when it is run.
    Command(&'static str),
    /// A default that is right on any server.
    Default,
    /// Nothing by default, which is right on any server: an entry is an idea of the user's own that
    /// moi cannot have, and there is no question for it yet.
    Extra,
}

/// One key that holds a value.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub key: &'static str,
    pub source: Source,
    /// Why, or what it is, where the name does not say.
    pub note: &'static str,
}

const fn key(key: &'static str, source: Source, note: &'static str) -> Key {
    Key { key, source, note }
}

use Source::{Asked, Command, Default, Extra, Found};

const PROBE: &str = "the probes of what runs here";
const RULE: &str = "the rules init writes: a stack in a container's network, a network card that hangs";
const OWN_RULE: &str = "a rule of another kind";
const R2: &str = "the off-site repository";
const OWN_CHECK: &str = "a check of the user's own";
const REACH: &str = "a probe from inside a network";
const KEPT: &str = "asked for, tried and kept as a secret";

/// Every key that holds a value, in the order of `examples/moi.toml`.
pub const KEYS: &[Key] = &[
    key(
        "adguard.password",
        Asked("adguard"),
        "made by moi for one it installs; of one that was there, asked for once, tried and kept as a secret",
    ),
    key("adguard.username", Asked("adguard"), "tried with the password"),
    key("audit.placement.bulk", Default, "names that mean bulk data"),
    key("audit.placement.hot", Default, "names that mean data in constant use"),
    key("updates.moi", Command("moi update --auto"), "on by itself"),
    key("updates.time", Default, ""),
    key("updates.major", Default, ""),
    key("updates.watch", Command("moi updates watch"), ""),
    key("archive.keep", Default, ""),
    key("archive.max_size", Default, ""),
    key("backup.databases", Default, "`auto`: every database container"),
    key("backup.drill", Default, ""),
    key("backup.enabled", Asked("backup"), "on with the section"),
    key("backup.exclude", Default, ""),
    key("backup.keep_local", Default, ""),
    key("backup.local_dir", Asked("backup"), "proposed: a removable disk, else a data disk"),
    key("backup.max_local", Default, ""),
    key("backup.offsite.check_subset", Default, ""),
    key("backup.offsite.enabled", Asked("r2"), R2),
    key("backup.offsite.env", Asked("r2"), R2),
    key("backup.offsite.keep.daily", Default, ""),
    key("backup.offsite.keep.monthly", Default, ""),
    key("backup.offsite.keep.weekly", Default, ""),
    key("backup.offsite.max_repo", Default, ""),
    key("backup.offsite.min_interval", Default, ""),
    key("backup.offsite.pack_size", Default, ""),
    key("backup.offsite.password", Asked("r2"), R2),
    key(
        "backup.offsite.previous",
        Command("moi cloudflare r2"),
        "what the section said while it named a bucket moi did not make, kept until that bucket is decided about",
    ),
    key("backup.offsite.prune_on", Default, ""),
    key("backup.offsite.r2_guard.enabled", Asked("r2"), R2),
    key("backup.offsite.r2_guard.max_class_a", Default, ""),
    key("backup.offsite.r2_guard.max_class_b", Default, ""),
    key("backup.offsite.r2_guard.max_storage", Default, ""),
    key("backup.offsite.repository", Asked("r2"), R2),
    key("backup.offsite.tag", Default, ""),
    key("backup.paths", Asked("backup"), "proposed: the compose projects and what containers keep outside them"),
    key("backup.require_mount", Asked("backup"), "the mount `local_dir` is on, where that is not `/`"),
    key("backup.schedule", Default, ""),
    key("backup.special_users", Extra, "a database image whose dump user moi cannot read off the container"),
    key("backup.volumes", Default, "`auto`: every named volume that is neither a database's nor fungible"),
    key("beszel.container", Asked("beszel"), "the hub's container: one that runs, or the one moi installs"),
    key("beszel.email", Asked("beszel"), "moi's login in the hub"),
    key("beszel.enabled", Asked("beszel"), "would you like Beszel"),
    key("beszel.password", Asked("beszel"), "made by moi for a new hub, else asked for; tried and kept as a secret"),
    key("boot.compose_up", Found("server"), "the compose projects that run"),
    key("boot.leave", Extra, "the stacks you took off what moi brings up (`moi boot remove`)"),
    key("boot.reach[].host", Extra, REACH),
    key("boot.reach[].image", Extra, REACH),
    key("boot.reach[].name", Extra, REACH),
    key("boot.reach[].network", Extra, REACH),
    key("boot.reach[].port", Extra, REACH),
    key("boot.verify_after", Default, ""),
    key("boot.verify_monitor", Extra, "a monitor of the user's own for the check after a boot"),
    key("boot.wait_for_mounts", Found("server"), "the mounts those projects bind from"),
    key("capture.compose_search", Default, ""),
    key("capture.data_roots", Found("server"), ""),
    key("capture.etc_exclude", Default, ""),
    key("capture.extra", Extra, "a file outside `/etc` to keep in the history"),
    key("capture.home_files", Default, ""),
    key("capture.max_file", Default, ""),
    key("capture.prune_dirs", Default, ""),
    key("capture.script_dirs", Default, ""),
    key("capture.tree_depth", Default, ""),
    key("checks.custom[].enabled", Extra, OWN_CHECK),
    key("checks.custom[].interval", Extra, OWN_CHECK),
    key("checks.custom[].monitor", Extra, OWN_CHECK),
    key("checks.custom[].name", Extra, OWN_CHECK),
    key("checks.custom[].run", Extra, OWN_CHECK),
    key("checks.custom[].timeout", Extra, OWN_CHECK),
    key("checks.default_interval", Default, ""),
    key("checks.edge.also", Extra, "a public address no router names"),
    key("checks.edge.enabled", Found("server"), "on where Traefik has public routers"),
    key("checks.edge.entrypoints", Default, ""),
    key("checks.edge.exclude", Extra, "a public name that is not to be asked"),
    key("checks.edge.firewall_required", Extra, "a rule that must be in `DOCKER-USER`"),
    key("checks.edge.lan_hosts", Extra, "a name the proxy answers for on the LAN only"),
    key("checks.edge.monitor", Extra, "a monitor of its own for the sites"),
    key("checks.edge.ok_status", Default, ""),
    key("checks.edge.paths", Extra, "another path than `/` for a site"),
    key("checks.edge.proxy_container", Found("server"), ""),
    key("checks.edge.proxy_error_window", Default, ""),
    key("checks.edge.public_retry_after", Default, ""),
    key("checks.edge.public_urls", Found("server"), "`traefik`: read from its routers"),
    key("checks.resources.cpu_limit", Default, ""),
    key("checks.resources.cpu_sustain_runs", Default, ""),
    key("checks.resources.enabled", Found("server"), "on with the section, always written"),
    key("checks.resources.interval", Default, ""),
    key("checks.resources.mem_limit", Default, ""),
    key("checks.resources.oom_window", Default, ""),
    key("checks.resources.sustain_runs", Default, ""),
    key("checks.resources.swap_limit", Default, ""),
    key("checks.resources.temp_limit", Default, ""),
    key("checks.resources.timeout", Default, ""),
    key("checks.services.enabled", Found("server"), "on where Docker runs"),
    key("checks.services.exec[].cmd", Found("server"), PROBE),
    key("checks.services.exec[].container", Found("server"), PROBE),
    key("checks.services.exec[].expect", Found("server"), PROBE),
    key("checks.services.exec[].name", Found("server"), PROBE),
    key("checks.services.http[].api_key", Extra, "a key an app wants before it says how it is"),
    key("checks.services.http[].host", Found("server"), PROBE),
    key("checks.services.http[].name", Found("server"), PROBE),
    key("checks.services.http[].path", Found("server"), PROBE),
    key("checks.services.http[].target", Found("server"), PROBE),
    key("checks.services.http[].trouble", Extra, "what an app's answer says when it is not well"),
    key("checks.services.ignore", Extra, "a container that may be stopped"),
    key("checks.services.interval", Default, ""),
    key("checks.services.network", Default, "the first network a container shares"),
    key("checks.services.timeout", Default, "4 minutes where a rule waits for a container"),
    key("checks.storage.allowed_bad_sectors", Default, ""),
    key("checks.storage.disk_limit", Default, ""),
    key("checks.storage.disks[].device", Found("server"), ""),
    key("checks.storage.disks[].temp_max", Found("server"), "by the kind of disk"),
    key("checks.storage.disks[].type", Found("server"), ""),
    key("checks.storage.enabled", Found("server"), "on with the section, always written"),
    key("checks.storage.inode_limit", Default, ""),
    key("checks.storage.interval", Default, ""),
    key("checks.storage.kernel_error_window", Default, ""),
    key("checks.storage.mounts", Found("server"), ""),
    key("checks.storage.nvme_wear_limit", Default, ""),
    key("checks.storage.self_test.long", Default, ""),
    key("checks.storage.self_test.short", Default, ""),
    key("checks.storage.smart_max_asleep", Default, ""),
    key("checks.storage.timeout", Default, ""),
    key("checks.storage.writable", Found("server"), "the removable disks"),
    key("cloudflare.api_token", Command("moi ssh up`, `moi devbox up"), KEPT),
    key("cloudflare.domain", Asked("domain"), "the domain public names are made in; `moi ssh up` sets it too"),
    key("context.claude_pointer", Default, ""),
    key("context.copies", Extra, "a copy of CONTEXT.md another user can read"),
    key("context.share.access_key_id", Command("moi context share"), KEPT),
    key("context.share.bucket", Default, ""),
    key("context.share.default_ttl", Default, ""),
    key("context.share.enabled", Command("moi context share"), "on with the section"),
    key("context.share.endpoint", Command("moi context share"), KEPT),
    key("context.share.max_ttl", Default, ""),
    key("context.share.notify", Default, ""),
    key("context.share.region", Default, ""),
    key("context.share.secret_access_key", Command("moi context share"), KEPT),
    key("data.fungible", Found("server"), "what looks like media or downloads"),
    key("data.fungible_reason", Found("server"), "devbox's VM"),
    key("devbox.dns", Default, ""),
    key("devbox.enabled", Found("server"), "`auto`: on where devbox is set up, which `moi devbox up` does"),
    key("firewall.chains", Found("server"), "the chains that hold rules of the user's"),
    key("firewall.manage", Found("server"), "on where they do"),
    key("firewall.rules_v4", Default, ""),
    key("firewall.rules_v6", Default, ""),
    key("heal[].action.compose_up", Extra, OWN_RULE),
    key("heal[].action.network_connect", Extra, OWN_RULE),
    key("heal[].action.reset_network", Found("server"), RULE),
    key("heal[].action.restart", Found("server"), RULE),
    key("heal[].action.run", Extra, OWN_RULE),
    key("heal[].action.then_restart", Found("server"), RULE),
    key("heal[].action.wait_healthy", Found("server"), RULE),
    key("heal[].check", Extra, OWN_RULE),
    key("heal[].cooldown", Found("server"), RULE),
    key("heal[].name", Found("server"), RULE),
    key("heal[].report", Extra, OWN_RULE),
    key("heal[].report_cooldown", Extra, OWN_RULE),
    key("heal[].report_failed", Extra, OWN_RULE),
    key("heal[].report_stdout", Extra, OWN_RULE),
    key("heal[].tell", Extra, "read and without effect: only a repair that does not fix it is an alert"),
    key("heal[].when.docker_event", Extra, OWN_RULE),
    key("heal[].when.failing", Found("server"), RULE),
    key("heal[].when.network_hang", Found("server"), RULE),
    key("heal[].when.path_changed", Extra, OWN_RULE),
    key("homepage.enabled", Asked("homepage"), "whether moi keeps a card in Homepage for every name at home"),
    key("app.enabled", Asked("app"), "the app, at a public name of its own"),
    key("app.hostname", Asked("app"), "its public name: server.<cloudflare.domain>, or what you type"),
    key("app.listen", Default, "it listens on this machine only, behind moi's tunnel"),
    key("app.pages", Asked("app"), "the whole server, or only what the connector needs"),
    key("app.signed_in", Default, "30 days: a device not used for that long signs in again"),
    key("app.terminal_lock", Default, "15 minutes away, and Terminal asks for the passkey again"),
    key("app.demo", Default, "off: every page on an invented server, at `/demo`, for whoever can reach moi's address"),
    key("mcp.approval_ttl", Default, "an hour: then an approval nobody answered runs out"),
    key("mcp.enabled", Asked("mcp"), "the connector for Claude and ChatGPT"),
    key("mcp.grant_days.exec", Default, ""),
    key("mcp.grant_days.plan", Default, ""),
    key("mcp.grant_days.read", Default, ""),
    key("mcp.grant_days.write", Default, ""),
    key("mcp.plan_ttl", Default, "15 minutes: then a plan is made again"),
    key("mcp.windows", Default, "1, 4 and 12 hours"),
    key("monitors.healthchecks.expect_watchdog", Asked("monitors"), "on with a watchdog, moi's or one that is there"),
    key(
        "monitors.healthchecks.ping_url",
        Asked("monitors"),
        "hidden, tried, kept as a secret; asked only when none works; Enter: no watchdog, or the stored one stays",
    ),
    key(
        "monitors.kuma.container",
        Found("monitors"),
        "the Kuma container, asked for its address each time; moi's own when it installed one",
    ),
    key("monitors.kuma.enabled", Found("monitors"), "on where Uptime Kuma runs"),
    key("monitors.kuma.freshness", Default, ""),
    key("monitors.kuma.group", Default, "no group"),
    key(
        "monitors.kuma.notifications",
        Asked("monitors"),
        "email, phone, both or ones Kuma has; not now: nobody is told",
    ),
    key("monitors.kuma.password", Asked("monitors"), "hidden, tried, kept as a secret; `moi monitors sync` asks too"),
    key("monitors.kuma.push_base", Default, "Kuma's own address"),
    key("monitors.kuma.url", Found("monitors"), "a Kuma whose address stays (a published port, another machine)"),
    key("monitors.kuma.username", Asked("monitors"), "tried with the password"),
    key("network.connect", Asked("network"), "the containers with a web page the user said belong on it"),
    key("network.shared", Asked("network"), "proposed: the bridge network the proxy and most web pages share"),
    key("restore.etc_paths", Command("moi audit"), "a file in `/etc` to put back that moi would not"),
    key("restore.restore_modified_conffiles", Default, ""),
    key("routes.ending", Asked("domain"), "what names on the home network end in"),
    key("routes.npm_password", Command("moi route"), KEPT),
    key("routes.npm_user", Command("moi route"), "the user of Nginx Proxy Manager moi logs in as"),
    key("server.name", Found("server"), "the host name"),
    key("server.timezone", Default, "the machine's own"),
    key("ssh.alias", Command("moi ssh up"), ""),
    key("ssh.enabled", Command("moi ssh up"), "on with the section"),
    key("ssh.hostname", Command("moi ssh up"), ""),
    key("ssh.keys_only", Default, ""),
    key("ssh.user", Command("moi ssh up"), ""),
    key("state.dir", Default, ""),
    key("state.history_keep", Default, "everything is kept"),
];

/// Where the key comes from, in words.
fn origin(source: Source) -> String {
    match source {
        Found(group) => format!("found on the machine ({group})"),
        Asked(group) => format!("asked ({group})"),
        Command(command) => format!("`{command}`"),
        Default => "default".to_string(),
        Extra => "nothing by default; no question yet".to_string(),
    }
}

/// The table for ARCHITECTURE.md: the keys of one table that come from the same place share a row.
pub fn markdown() -> String {
    let table_of = |key: &str| key.rsplit_once('.').map_or(String::new(), |(table, _)| table.to_string());
    let mut rows: Vec<(String, Source, &str, Vec<&str>)> = Vec::new();
    for k in KEYS {
        let table = table_of(k.key);
        let name = k.key.rsplit('.').next().unwrap_or(k.key);
        match rows.iter_mut().find(|(t, s, n, _)| *t == table && *s == k.source && *n == k.note) {
            Some(row) => row.3.push(name),
            None => rows.push((table, k.source, k.note, vec![name])),
        }
    }
    let mut out = String::from("| Table | Keys | Where from | |\n|---|---|---|---|\n");
    for (table, source, note, names) in rows {
        let names: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        let _ = writeln!(out, "| `{table}` | {} | {} | {note} |", names.join(", "), origin(source));
    }
    out
}
