//! The `moi.toml` schema: one struct per section, each with a `read` that applies defaults and validates.
//!
//! Spec: ARCHITECTURE.md § Config (Schema). A feature section (`[checks.resources]`, `[backup]`,
//! `[monitors.kuma]`, …) is switched on by being present; its `enabled` key can switch it off again
//! without deleting the settings. The effective config always carries every section, so the defaults of
//! features that are off are still visible in `moi config check` and `examples/moi.toml`.

use std::collections::BTreeMap;
use std::ops::Range;

use serde::Serialize;

use super::reader::{Ctx, NOT_A_REFERENCE, Tbl, absolute};
use super::units::{AutoOr, Dur, Secret, Size};
use crate::host::{self, Host};
use crate::redact;

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

/// Names custom checks may not take.
const BUILTIN_CHECKS: [&str; 6] = ["resources", "storage", "services", "edge", "backup", "ssh"];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Config {
    pub server: Server,
    pub state: State,
    pub capture: Capture,
    pub data: Data,
    pub context: Context,
    pub audit: Audit,
    pub checks: Checks,
    pub heal: Vec<HealRule>,
    pub boot: Boot,
    pub firewall: Firewall,
    pub network: Network,
    pub archive: Archive,
    pub backup: Backup,
    pub updates: Updates,
    pub restore: Restore,
    pub cloudflare: Cloudflare,
    pub routes: Routes,
    pub homepage: Homepage,
    pub adguard: Adguard,
    pub ssh: Ssh,
    pub devbox: Devbox,
    pub beszel: Beszel,
    pub monitors: Monitors,
    pub mcp: Mcp,
    pub app: App,
}

impl Config {
    pub(crate) fn read(root: &mut Tbl<'_, '_>, cx: &mut Ctx<'_>, host: &dyn Host) -> Self {
        let monitors = Monitors::read(root.table(cx, "monitors"), cx);
        let mut used = MonitorNames { kuma: monitors.kuma.enabled, seen: Vec::new() };
        let config = Self {
            server: Server::read(root.table(cx, "server"), cx, host),
            state: State::read(root.table(cx, "state"), cx),
            capture: Capture::read(root.table(cx, "capture"), cx),
            data: Data::read(root.table(cx, "data"), cx),
            context: Context::read(root.table(cx, "context"), cx),
            audit: Audit::read(root.table(cx, "audit"), cx),
            checks: Checks::read(root.table(cx, "checks"), cx, &mut used),
            heal: read_heal(root, cx),
            boot: Boot::read(root.table(cx, "boot"), cx, &mut used),
            firewall: Firewall::read(root.table(cx, "firewall"), cx),
            network: Network::read(root.table(cx, "network"), cx),
            archive: Archive::read(root.table(cx, "archive"), cx),
            backup: Backup::read(root.table(cx, "backup"), cx),
            updates: Updates::read(root.table(cx, "updates"), cx),
            restore: Restore::read(root.table(cx, "restore"), cx),
            cloudflare: Cloudflare::read(root.table(cx, "cloudflare"), cx),
            routes: Routes::read(root.table(cx, "routes"), cx),
            homepage: Homepage::read(root.table(cx, "homepage"), cx),
            adguard: Adguard::read(root.table(cx, "adguard"), cx),
            ssh: Ssh::read(root.table(cx, "ssh"), cx),
            devbox: Devbox::read(root.table(cx, "devbox"), cx),
            beszel: Beszel::read(root.table(cx, "beszel"), cx),
            monitors,
            mcp: Mcp::read(root.table(cx, "mcp"), cx),
            app: App::read(root.table(cx, "app"), cx),
        };
        used.report(cx);
        config
    }
}

/// Monitor names in use, to catch two checks pushing to the same monitor and monitors nobody receives.
struct MonitorNames {
    kuma: bool,
    seen: Vec<(String, String, Range<usize>)>,
}

impl MonitorNames {
    fn read(&mut self, t: &mut Tbl<'_, '_>, cx: &mut Ctx<'_>, key: &'static str) -> Option<String> {
        let name = t.string(cx, key)?;
        self.seen.push((name.value.clone(), t.key(key), name.span));
        Some(name.value)
    }

    fn report(mut self, cx: &mut Ctx<'_>) {
        self.seen.sort_by_key(|(_, _, span)| span.start);
        for (i, (name, key, span)) in self.seen.iter().enumerate() {
            if let Some((_, first, _)) = self.seen[..i].iter().find(|(other, _, _)| other == name) {
                cx.err(span, key, format!("monitor \"{name}\" is already used by {first}"));
            } else if crate::monitors::is_fixed_name(name) {
                cx.err(span, key, format!("\"{name}\" is the name of a monitor moi makes itself: choose another"));
            } else if !self.kuma {
                cx.warn(span, key, "no [monitors.kuma] section, so nothing will be pushed to this monitor");
            }
        }
    }
}

// -------------------------------------------------------------------------------------------- server, state

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Server {
    /// Used in monitor names and bundle tags. Default: the short hostname.
    pub name: String,
    /// Informational. Default: the system timezone.
    pub timezone: Option<String>,
}

impl Server {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, host: &dyn Host) -> Self {
        let name =
            t.checked(cx, "name", |s| if s.trim().is_empty() { Err("must not be empty".to_string()) } else { Ok(()) });
        let this = Self {
            name: name.unwrap_or_else(|| host::short_hostname(host)),
            timezone: t.string_opt(cx, "timezone").or_else(|| host::timezone(host)),
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State {
    /// State root: `state/`, `moi.db`, `archive/`.
    pub dir: String,
    /// Squash git history older than this. Default: keep everything.
    pub history_keep: Option<Dur>,
}

impl State {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self { dir: t.path_or(cx, "dir", "/var/lib/moi"), history_keep: t.dur_opt(cx, "history_keep") };
        t.finish(cx);
        this
    }
}

// -------------------------------------------------------------------------------------------- capture, data, context

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Capture {
    /// Directories whose structure (not contents) is recorded. `"auto"`: discovered (ARCHITECTURE.md § Snapshot).
    pub data_roots: AutoOr<String>,
    pub tree_depth: u32,
    pub compose_search: Vec<String>,
    pub script_dirs: Vec<String>,
    /// Relative to each home directory.
    pub home_files: Vec<String>,
    pub extra: Vec<String>,
    pub etc_exclude: Vec<String>,
    /// Larger files are recorded (path, size, hash) but not copied.
    pub max_file: Size,
    pub prune_dirs: Vec<String>,
}

impl Capture {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            data_roots: t.auto_or_list(cx, "data_roots", absolute),
            tree_depth: u32::try_from(t.int_or(cx, "tree_depth", 4, 1, 32)).unwrap_or(4),
            compose_search: t.paths_or(
                cx,
                "compose_search",
                &["/opt", "/srv", "/home", "/root", "/docker", "/data", "/mnt"],
            ),
            script_dirs: t.paths_or(
                cx,
                "script_dirs",
                &["/usr/local/bin", "/usr/local/sbin", "/opt/scripts", "/root/bin", "/home/*/bin"],
            ),
            home_files: t.checked_list(
                cx,
                "home_files",
                &[".bashrc", ".profile", ".ssh", ".config/rclone", ".config/restic", ".gitconfig"],
                |p| {
                    if p.starts_with('/') || p.split('/').any(|c| c == "..") {
                        Err("must be a path relative to a home directory".to_string())
                    } else {
                        Ok(())
                    }
                },
            ),
            extra: t.paths_or(cx, "extra", &[]),
            etc_exclude: t.paths_or(cx, "etc_exclude", &["/etc/ssl/certs"]),
            max_file: t.size_or(cx, "max_file", Size::from_bytes(MB)),
            prune_dirs: t.strings_or(
                cx,
                "prune_dirs",
                &["node_modules", ".git", "cache", "logs", "data", "db", "postgres", "pgdata", "media"],
            ),
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Data {
    /// Never backed up, never reported as a gap.
    pub fungible: Vec<String>,
    /// Why, per fungible path (shown in CONTEXT.md and the audit).
    pub fungible_reason: BTreeMap<String, String>,
}

impl Data {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let fungible = t.paths_or(cx, "fungible", &[]);
        let mut fungible_reason = BTreeMap::new();
        for (path, reason, _) in t.string_map(cx, "fungible_reason") {
            if !fungible.contains(&path.value) {
                let key = format!("{}.\"{}\"", t.key("fungible_reason"), path.value);
                cx.err(&path.span, &key, "not listed in data.fungible");
            }
            fungible_reason.insert(path.value, reason.value);
        }
        t.finish(cx);
        Self { fungible, fungible_reason }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Context {
    /// Readable copies of CONTEXT.md.
    pub copies: Vec<String>,
    /// Maintain a marked block in `~/.claude/CLAUDE.md` of each copy owner and root.
    pub claude_pointer: bool,
    /// `moi context share`: expiring links from a private bucket (ARCHITECTURE.md § Context (Sharing)).
    pub share: ContextShare,
}

impl Context {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            copies: t.paths_or(cx, "copies", &[]),
            claude_pointer: t.bool_or(cx, "claude_pointer", true),
            share: ContextShare::read(t.table(cx, "share"), cx),
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContextShare {
    pub enabled: bool,
    /// S3 API endpoint of the private bucket. Required when enabled.
    pub endpoint: Option<Secret>,
    /// Private bucket (no public access, no custom domain).
    pub bucket: String,
    /// Signing region: `auto` for Cloudflare R2, the bucket's region elsewhere.
    pub region: String,
    /// API token scoped to this bucket. Required when enabled.
    pub access_key_id: Option<Secret>,
    /// Required when enabled.
    pub secret_access_key: Option<Secret>,
    /// Link lifetime when `--ttl` is not given.
    pub default_ttl: Dur,
    /// Longer links are refused.
    pub max_ttl: Dur,
    /// Push a message to the freshness monitor when a link is created.
    pub notify: bool,
}

impl ContextShare {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", t.present());
        if enabled {
            for key in ["endpoint", "access_key_id", "secret_access_key"] {
                if !t.has(key) {
                    t.missing(cx, key);
                }
            }
        }
        let this = Self {
            enabled,
            endpoint: t.secret(cx, "endpoint", false),
            bucket: t.string_or(cx, "bucket", "moi-share"),
            region: t.string_or(cx, "region", "auto"),
            access_key_id: t.secret(cx, "access_key_id", false),
            secret_access_key: t.secret(cx, "secret_access_key", true),
            default_ttl: t.dur_or(cx, "default_ttl", Dur::from_secs(3600)),
            max_ttl: t.dur_or(cx, "max_ttl", Dur::from_secs(24 * 3600)),
            notify: t.bool_or(cx, "notify", true),
        };
        // The endpoint is masked in output, so say what is wrong without quoting it.
        if this.endpoint.as_ref().is_some_and(|e| http_url(e.expose()).is_err()) {
            cx.err(&t.span_of("endpoint"), &t.key("endpoint"), "must start with http:// or https://");
        }
        if this.default_ttl > this.max_ttl {
            let message = format!("is longer than max_ttl ({})", this.max_ttl);
            cx.err(&t.span_of("default_ttl"), &t.key("default_ttl"), message);
        }
        t.finish(cx);
        this
    }
}

// -------------------------------------------------------------------------------------------- audit

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Audit {
    pub placement: Placement,
}

/// Keywords for the storage placement audit (ARCHITECTURE.md § Audit), matched case-insensitively against a mount's
/// `source destination`. A keyword ending in `$` must be followed by `/` or the end of that text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Placement {
    /// Paths that belong on fast storage: databases, application config.
    pub hot: Vec<String>,
    /// Paths that hold bulk files and belong on the big disk.
    pub bulk: Vec<String>,
}

impl Audit {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let mut p = t.table(cx, "placement");
        let placement = Placement {
            hot: p.strings_or(
                cx,
                "hot",
                &[
                    "postgres",
                    "pgdata",
                    "postgresql",
                    "redis",
                    "/config",
                    "/db$",
                    "database",
                    "sqlite",
                    "/var/lib/glances",
                    "/app/data",
                ],
            ),
            bulk: p.strings_or(
                cx,
                "bulk",
                &[
                    "/data$",
                    "media",
                    "movies",
                    "/tv$",
                    "music",
                    "books",
                    "download",
                    "torrent",
                    "usenet",
                    "complete",
                    "library",
                    "/var/lib/storage",
                    "backup",
                ],
            ),
        };
        p.finish(cx);
        t.finish(cx);
        Self { placement }
    }
}

// -------------------------------------------------------------------------------------------- checks

/// Settings every check accepts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckCommon {
    pub enabled: bool,
    pub interval: Dur,
    pub timeout: Dur,
}

impl CheckCommon {
    fn read(t: &mut Tbl<'_, '_>, cx: &mut Ctx<'_>, interval: Dur) -> Self {
        let interval = t.dur_or(cx, "interval", interval);
        Self {
            enabled: t.bool_or(cx, "enabled", t.present()),
            interval,
            // a check must be done well before its next run
            timeout: t.dur_or(cx, "timeout", Dur::from_secs((interval.as_secs() / 2).clamp(1, 240))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checks {
    /// Interval of every check that does not set its own.
    pub default_interval: Dur,
    pub resources: ResourcesCheck,
    pub storage: StorageCheck,
    pub services: ServicesCheck,
    pub edge: EdgeCheck,
    pub custom: Vec<CustomCheck>,
}

impl Checks {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, used: &mut MonitorNames) -> Self {
        let default_interval = t.dur_or(cx, "default_interval", Dur::from_secs(300));
        let resources = ResourcesCheck::read(t.table(cx, "resources"), cx, default_interval);
        let storage = StorageCheck::read(t.table(cx, "storage"), cx, default_interval);
        let services = ServicesCheck::read(t.table(cx, "services"), cx, default_interval);
        let edge = EdgeCheck::read(t.table(cx, "edge"), cx, used);

        let mut custom: Vec<CustomCheck> = Vec::new();
        let mut names: Vec<(String, String)> = Vec::new();
        for mut c in t.tables(cx, "custom") {
            let name = c.string_req(cx, "name");
            let span = c.span_of("name");
            if BUILTIN_CHECKS.contains(&name.as_str()) {
                cx.err(&span, &c.key("name"), format!("\"{name}\" is the name of a built-in check"));
            } else if let Some((_, first)) = names.iter().find(|(n, _)| !n.is_empty() && *n == name) {
                cx.err(&span, &c.key("name"), format!("duplicate name \"{name}\" (also {first})"));
            }
            names.push((name.clone(), c.path.clone()));
            if !c.has("run") {
                c.missing(cx, "run");
            }
            let run = c.path_opt(cx, "run").unwrap_or_default();
            let common = CheckCommon::read(&mut c, cx, default_interval);
            let monitor = used.read(&mut c, cx, "monitor");
            c.finish(cx);
            custom.push(CustomCheck { name, run, common, monitor });
        }
        t.finish(cx);
        Self { default_interval, resources, storage, services, edge, custom }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResourcesCheck {
    #[serde(flatten)]
    pub common: CheckCommon,
    /// % average since the previous run.
    pub cpu_limit: u32,
    /// % used excluding reclaimable memory.
    pub mem_limit: u32,
    /// % used from which the message says that a swap nobody reads back is idle.
    pub swap_limit: u32,
    /// °C of the hottest CPU sensor.
    pub temp_limit: u32,
    /// cpu/mem/temp alert only after this many consecutive runs over the limit.
    pub sustain_runs: u32,
    pub oom_window: Dur,
}

impl ResourcesCheck {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, interval: Dur) -> Self {
        let this = Self {
            common: CheckCommon::read(&mut t, cx, interval),
            cpu_limit: t.percent_or(cx, "cpu_limit", 90),
            mem_limit: t.percent_or(cx, "mem_limit", 90),
            swap_limit: t.percent_or(cx, "swap_limit", 80),
            temp_limit: t.u32_or(cx, "temp_limit", 85, 1),
            sustain_runs: t.u32_or(cx, "sustain_runs", 2, 1),
            oom_window: t.dur_or(cx, "oom_window", Dur::from_secs(360)),
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StorageCheck {
    #[serde(flatten)]
    pub common: CheckCommon,
    /// Checked for space, inodes and read-only remounts.
    pub mounts: Vec<String>,
    /// Must be mounted and writable.
    pub writable: Vec<String>,
    pub disk_limit: u32,
    pub inode_limit: u32,
    pub kernel_error_window: Dur,
    pub nvme_wear_limit: u32,
    pub allowed_bad_sectors: u64,
    /// `"auto"`: every physical disk, type detected.
    pub disks: AutoOr<Disk>,
    /// A disk in standby is left asleep, but read anyway once it has not been read for this long.
    pub smart_max_asleep: Dur,
    /// When the daemon starts SMART self-tests.
    pub self_test: SelfTests,
}

/// The two self-test jobs' schedules (`OnCalendar` syntax); `None` (`"off"`): that job does not exist.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelfTests {
    #[serde(serialize_with = "off_if_none")]
    pub short: Option<String>,
    #[serde(serialize_with = "off_if_none")]
    pub long: Option<String>,
}

/// A schedule that is turned off is printed as the `"off"` that turns it off.
fn off_if_none<S: serde::Serializer>(when: &Option<String>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(when.as_deref().unwrap_or("off"))
}

/// A schedule, or `"off"`.
fn schedule_or_off(s: &str) -> Result<(), String> {
    if s == "off" { Ok(()) } else { schedule(s).map_err(|e| format!("{e}, or \"off\"")) }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Disk {
    pub device: String,
    /// smartctl device type (`nvme`, `sat`, … or `auto`).
    #[serde(rename = "type")]
    pub kind: String,
    /// °C. Default: by disk type (ARCHITECTURE.md § Checks).
    pub temp_max: Option<u32>,
}

impl StorageCheck {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, interval: Dur) -> Self {
        let common = CheckCommon::read(&mut t, cx, interval);
        let disks = match t.auto_or_tables(cx, "disks") {
            None => AutoOr::Auto,
            Some(tables) => AutoOr::List(
                tables
                    .into_iter()
                    .map(|mut d| {
                        if !d.has("device") {
                            d.missing(cx, "device");
                        }
                        let disk = Disk {
                            device: d.path_opt(cx, "device").unwrap_or_default(),
                            kind: d.string_or(cx, "type", "auto"),
                            temp_max: d.has("temp_max").then(|| d.u32_or(cx, "temp_max", 0, 1)),
                        };
                        d.finish(cx);
                        disk
                    })
                    .collect(),
            ),
        };
        let this = Self {
            common,
            mounts: t.paths_or(cx, "mounts", &["/"]),
            writable: t.paths_or(cx, "writable", &[]),
            disk_limit: t.percent_or(cx, "disk_limit", 85),
            inode_limit: t.percent_or(cx, "inode_limit", 85),
            kernel_error_window: t.dur_or(cx, "kernel_error_window", Dur::from_secs(360)),
            nvme_wear_limit: t.percent_or(cx, "nvme_wear_limit", 90),
            allowed_bad_sectors: t.int_or(cx, "allowed_bad_sectors", 0, 0, u64::from(u32::MAX)),
            disks,
            smart_max_asleep: t.dur_or(cx, "smart_max_asleep", Dur::from_secs(7 * 86_400)),
            self_test: {
                let mut tests = t.table(cx, "self_test");
                let mut when = |kind: &'static str, default: &str| {
                    let when = tests.checked(cx, kind, schedule_or_off).unwrap_or_else(|| default.to_string());
                    (when != "off").then_some(when)
                };
                let (short, long) = (when("short", "*-*-* 02:00"), when("long", "Sun *-*-* 01:00"));
                tests.finish(cx);
                SelfTests { short, long }
            },
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServicesCheck {
    #[serde(flatten)]
    pub common: CheckCommon,
    /// Containers allowed to be stopped.
    pub ignore: Vec<String>,
    /// Docker network used to reach containers. Default: the first shared network.
    pub network: Option<String>,
    pub http: Vec<HttpCheck>,
    pub exec: Vec<ExecCheck>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HttpCheck {
    pub name: String,
    /// Container name, or `localhost`.
    pub target: String,
    /// `port/path`.
    pub path: String,
    /// The `Host` header sent, for an app that answers under certain names only; the address and port
    /// asked when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub api_key: Option<Secret>,
    /// Text in the response body that means trouble.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExecCheck {
    pub name: String,
    pub container: String,
    pub cmd: String,
    /// Text the output must contain.
    pub expect: Option<String>,
}

impl ServicesCheck {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, interval: Dur) -> Self {
        let common = CheckCommon::read(&mut t, cx, interval);
        let mut names: Vec<(String, String)> = Vec::new();
        let mut unique = |cx: &mut Ctx<'_>, item: &Tbl<'_, '_>, name: &str| {
            if let Some((_, first)) = names.iter().find(|(n, _)| !n.is_empty() && n == name) {
                cx.err(&item.span_of("name"), &item.key("name"), format!("duplicate name \"{name}\" (also {first})"));
            }
            names.push((name.to_string(), item.path.clone()));
        };
        let mut http = Vec::new();
        for mut h in t.tables(cx, "http") {
            let check = HttpCheck {
                name: h.string_req(cx, "name"),
                target: h.string_req(cx, "target"),
                path: h.string_req(cx, "path"),
                host: h.string_opt(cx, "host"),
                api_key: h.secret(cx, "api_key", true),
                trouble: h.string_opt(cx, "trouble"),
            };
            unique(cx, &h, &check.name);
            h.finish(cx);
            http.push(check);
        }
        let mut exec = Vec::new();
        for mut e in t.tables(cx, "exec") {
            let check = ExecCheck {
                name: e.string_req(cx, "name"),
                container: e.string_req(cx, "container"),
                cmd: e.string_req(cx, "cmd"),
                expect: e.string_opt(cx, "expect"),
            };
            unique(cx, &e, &check.name);
            e.finish(cx);
            exec.push(check);
        }
        let this =
            Self { common, ignore: t.strings_or(cx, "ignore", &[]), network: t.string_opt(cx, "network"), http, exec };
        t.finish(cx);
        this
    }
}

/// The public URLs the edge check probes: a list, or derived from Traefik's routers on every run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicUrls {
    List(Vec<String>),
    Traefik,
}

impl PublicUrls {
    /// The list as written; empty for `"traefik"`.
    pub fn list(&self) -> &[String] {
        match self {
            PublicUrls::List(urls) => urls,
            PublicUrls::Traefik => &[],
        }
    }

    pub fn is_traefik(&self) -> bool {
        *self == PublicUrls::Traefik
    }
}

impl Serialize for PublicUrls {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PublicUrls::List(urls) => urls.serialize(s),
            PublicUrls::Traefik => s.serialize_str("traefik"),
        }
    }
}

/// Edge probes; part of the services message (same monitor) unless `monitor` is set.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EdgeCheck {
    pub enabled: bool,
    pub monitor: Option<String>,
    pub proxy_container: Option<String>,
    /// `Host:` headers sent to `http://127.0.0.1/`.
    pub lan_hosts: Vec<String>,
    pub public_urls: PublicUrls,
    /// With `public_urls = "traefik"`: the entrypoints whose routers are public.
    pub entrypoints: Vec<String>,
    /// With `public_urls = "traefik"`: the path probed on a host instead of `/`.
    pub paths: BTreeMap<String, String>,
    /// With `public_urls = "traefik"`: hosts left out, public and `.home` ones.
    pub exclude: Vec<String>,
    /// With `public_urls = "traefik"`: URLs probed as well, served outside Traefik (a Cloudflare
    /// page, a tunnel straight to a container, another host).
    pub also: Vec<String>,
    /// `2xx`-style classes or exact codes.
    pub ok_status: Vec<String>,
    pub public_retry_after: Dur,
    pub proxy_error_window: Dur,
    /// Text that must appear in `iptables -S DOCKER-USER`.
    pub firewall_required: Vec<String>,
}

impl EdgeCheck {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, used: &mut MonitorNames) -> Self {
        let this = Self {
            enabled: t.bool_or(cx, "enabled", t.present()),
            monitor: used.read(&mut t, cx, "monitor"),
            proxy_container: t.string_opt(cx, "proxy_container"),
            lan_hosts: t.strings_or(cx, "lan_hosts", &[]),
            public_urls: t
                .word_or_list(cx, "public_urls", "traefik", http_url)
                .map_or(PublicUrls::Traefik, PublicUrls::List),
            entrypoints: t.strings_or(cx, "entrypoints", &["web", "websecure"]),
            paths: t
                .string_map(cx, "paths")
                .into_iter()
                .map(|(host, path, _)| {
                    if !path.value.starts_with('/') {
                        cx.err(&path.span, &format!("checks.edge.paths.{}", host.value), "must start with /");
                    }
                    (host.value.to_ascii_lowercase(), path.value)
                })
                .collect(),
            exclude: t.strings_or(cx, "exclude", &[]).into_iter().map(|h| h.to_ascii_lowercase()).collect(),
            also: t.checked_list(cx, "also", &[], http_url),
            ok_status: t.checked_list(cx, "ok_status", &["2xx", "3xx", "401"], |s| {
                let b = s.as_bytes();
                let class = b.len() == 3 && (b'1'..=b'5').contains(&b[0]) && &s[1..] == "xx";
                let code = b.len() == 3 && s.parse::<u16>().is_ok_and(|c| (100..600).contains(&c));
                if class || code {
                    Ok(())
                } else {
                    Err("must be a status class like \"2xx\" or a code like \"401\"".into())
                }
            }),
            public_retry_after: t.dur_or(cx, "public_retry_after", Dur::from_secs(3)),
            proxy_error_window: t.dur_or(cx, "proxy_error_window", Dur::from_secs(300)),
            firewall_required: t.strings_or(cx, "firewall_required", &[]),
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CustomCheck {
    pub name: String,
    /// Exit 0 = up, anything else = down; the first stdout line is the message.
    pub run: String,
    #[serde(flatten)]
    pub common: CheckCommon,
    /// The Uptime Kuma push monitor it reports to, by the name the user gives it.
    pub monitor: Option<String>,
}

// -------------------------------------------------------------------------------------------- heal

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealRule {
    pub name: String,
    pub when: When,
    /// Only act when this does not hold.
    pub check: Option<HealCheck>,
    pub action: Action,
    pub cooldown: Option<Dur>,
    /// Appended to the check message when the action ran.
    pub report: Option<String>,
    /// Appended instead when the action was skipped because of the cooldown.
    pub report_cooldown: Option<String>,
    /// Appended instead when the action failed.
    pub report_failed: Option<String>,
    /// Use the action's stdout as the report.
    pub report_stdout: bool,
    /// When the user is told of a repair by this rule; `None` until `moi init` asked, which works as
    /// [`Tell::Unfixed`].
    pub tell: Option<Tell>,
}

/// When the user's phone hears of a repair a heal rule made by itself (ARCHITECTURE.md § Daemon
/// (Heal rules)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tell {
    /// Every time: the "down" goes out with the repair, and an "up" that says what fixed it follows.
    Always,
    /// Only when the repair does not fix it: moi repairs first, checks again, and sends the "down"
    /// (with what it tried) only if it still fails. A repair that works is in `moi log`, the screen's
    /// lately list and `moi status`.
    Unfixed,
}

impl Tell {
    /// The word in `moi.toml`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Unfixed => "unfixed",
        }
    }
}

impl HealRule {
    /// When the user is told of this rule's repairs: what they chose, else only when it does not fix it.
    pub fn tells(&self) -> Tell {
        self.tell.unwrap_or(Tell::Unfixed)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    DockerEvent {
        container: String,
        action: String,
    },
    PathChanged(String),
    /// Names from the services results.
    Failing(Vec<String>),
    /// This network interface sends nothing and the kernel says its card hangs.
    NetworkHang(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealCheck {
    ContainerOnNetwork(ContainerNetwork),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContainerNetwork {
    pub container: String,
    pub network: String,
}

/// What a heal rule does. Serialized the way it is written: `{ run = "…" }`, `{ restart = […], … }`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Action {
    NetworkConnect { network_connect: ContainerNetwork },
    Run { run: String },
    ComposeUp { compose_up: String },
    ResetNetwork { reset_network: String },
    Restart { restart: Vec<String>, wait_healthy: Option<WaitHealthy>, then_restart: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WaitHealthy {
    pub container: String,
    pub timeout: Dur,
}

fn container_network(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> ContainerNetwork {
    let this = ContainerNetwork { container: t.string_req(cx, "container"), network: t.string_req(cx, "network") };
    t.finish(cx);
    this
}

fn read_heal(root: &mut Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Vec<HealRule> {
    let mut rules: Vec<HealRule> = Vec::new();
    let mut names: Vec<(String, String)> = Vec::new();
    for mut t in root.tables(cx, "heal") {
        let name = t.string_req(cx, "name");
        if let Some((_, first)) = names.iter().find(|(n, _)| !n.is_empty() && *n == name) {
            cx.err(&t.span_of("name"), &t.key("name"), format!("duplicate name \"{name}\" (also {first})"));
        }
        names.push((name.clone(), t.path.clone()));

        let when = read_when(&mut t, cx);
        let check = t.has("check").then(|| {
            let mut c = t.table(cx, "check");
            if !c.has("container_on_network") {
                c.missing(cx, "container_on_network");
            }
            let check = HealCheck::ContainerOnNetwork(container_network(c.table(cx, "container_on_network"), cx));
            c.finish(cx);
            check
        });
        let action = read_action(&mut t, cx);
        let rule = HealRule {
            name,
            when,
            check,
            action,
            cooldown: t.dur_opt(cx, "cooldown"),
            report: t.string_opt(cx, "report"),
            report_cooldown: t.string_opt(cx, "report_cooldown"),
            report_failed: t.string_opt(cx, "report_failed"),
            report_stdout: t.bool_or(cx, "report_stdout", false),
            tell: match t.string(cx, "tell") {
                None => None,
                Some(s) if s.value == "always" => Some(Tell::Always),
                Some(s) if s.value == "unfixed" => Some(Tell::Unfixed),
                Some(s) => {
                    cx.err(&s.span, &t.key("tell"), "must be \"always\" or \"unfixed\"");
                    None
                }
            },
        };
        t.finish(cx);
        rules.push(rule);
    }
    rules
}

fn read_when(rule: &mut Tbl<'_, '_>, cx: &mut Ctx<'_>) -> When {
    let span = rule.span_of("when");
    let mut w = rule.table(cx, "when");
    let present = [w.has("docker_event"), w.has("path_changed"), w.has("failing"), w.has("network_hang")];
    if present.iter().filter(|p| **p).count() != 1 {
        cx.err(&span, &w.path, "exactly one of docker_event, path_changed, failing, network_hang is required");
    }
    let when = if present[0] {
        let mut e = w.table(cx, "docker_event");
        let when = When::DockerEvent { container: e.string_req(cx, "container"), action: e.string_req(cx, "action") };
        e.finish(cx);
        when
    } else if present[1] {
        When::PathChanged(w.path_opt(cx, "path_changed").unwrap_or_default())
    } else if present[3] {
        When::NetworkHang(w.string_req(cx, "network_hang"))
    } else {
        When::Failing(w.strings_or(cx, "failing", &[]))
    };
    w.finish(cx);
    when
}

fn read_action(rule: &mut Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Action {
    let span = rule.span_of("action");
    let mut a = rule.table(cx, "action");
    let present =
        [a.has("network_connect"), a.has("run"), a.has("compose_up"), a.has("restart"), a.has("reset_network")];
    if present.iter().filter(|p| **p).count() != 1 {
        cx.err(&span, &a.path, "exactly one of network_connect, run, compose_up, restart, reset_network is required");
    }
    let action = if present[0] {
        Action::NetworkConnect { network_connect: container_network(a.table(cx, "network_connect"), cx) }
    } else if present[1] {
        Action::Run { run: a.path_opt(cx, "run").unwrap_or_default() }
    } else if present[2] {
        Action::ComposeUp { compose_up: a.path_opt(cx, "compose_up").unwrap_or_default() }
    } else if present[4] {
        Action::ResetNetwork { reset_network: a.string_req(cx, "reset_network") }
    } else {
        let wait_healthy = a.has("wait_healthy").then(|| {
            let mut w = a.table(cx, "wait_healthy");
            let wait = WaitHealthy {
                container: w.string_req(cx, "container"),
                timeout: w.dur_or(cx, "timeout", Dur::from_secs(120)),
            };
            w.finish(cx);
            wait
        });
        Action::Restart {
            restart: a.strings_or(cx, "restart", &[]),
            wait_healthy,
            then_restart: a.strings_or(cx, "then_restart", &[]),
        }
    };
    // Read in every form so they count as known keys; outside a restart they are a mistake, not a typo.
    let restart_only = [a.has("wait_healthy"), a.has("then_restart")].contains(&true);
    if restart_only && !present[3] && present.iter().filter(|p| **p).count() == 1 {
        cx.err(&span, &a.path, "wait_healthy and then_restart only apply to a restart action");
    }
    a.finish(cx);
    action
}

// -------------------------------------------------------------------------------------------- boot, firewall

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Boot {
    /// Waited for before stacks are started.
    pub wait_for_mounts: Vec<String>,
    /// Stacks to `up -d` at boot, in this order (globs sorted).
    pub compose_up: Vec<String>,
    /// Stacks under a `compose_up` entry that moi never brings up (`moi boot remove`).
    pub leave: Vec<String>,
    /// Run `moi verify` this long after boot.
    pub verify_after: Dur,
    pub verify_monitor: Option<String>,
    /// Container networks that must reach a host and port, probed by `moi verify`.
    pub reach: Vec<Reach>,
}

/// `[[boot.reach]]`: from inside `network`, `host:port` answers (`nc -z` in a throwaway container).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reach {
    pub name: String,
    pub network: String,
    pub host: String,
    pub port: u16,
    /// The image the probe runs in; it needs `nc`.
    pub image: String,
}

impl Boot {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>, used: &mut MonitorNames) -> Self {
        let mut this = Self {
            wait_for_mounts: t.paths_or(cx, "wait_for_mounts", &[]),
            compose_up: t.paths_or(cx, "compose_up", &[]),
            leave: t.paths_or(cx, "leave", &[]),
            verify_after: t.dur_or(cx, "verify_after", Dur::from_secs(240)),
            verify_monitor: used.read(&mut t, cx, "verify_monitor"),
            reach: Vec::new(),
        };
        for mut r in t.tables(cx, "reach") {
            if !r.has("port") {
                r.missing(cx, "port");
            }
            let reach = Reach {
                name: r.string_req(cx, "name"),
                network: r.string_req(cx, "network"),
                host: r.string_req(cx, "host"),
                port: u16::try_from(r.int_or(cx, "port", 0, 1, 65535)).unwrap_or_default(),
                image: r.string_or(cx, "image", "busybox"),
            };
            r.finish(cx);
            this.reach.push(reach);
        }
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Firewall {
    /// moi applies the rules files at boot.
    pub manage: bool,
    /// The only chains moi owns.
    pub chains: Vec<String>,
    pub rules_v4: String,
    pub rules_v6: String,
}

impl Firewall {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            manage: t.bool_or(cx, "manage", false),
            chains: t.checked_list(cx, "chains", &["INPUT", "DOCKER-USER"], |c| {
                if !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
                    Ok(())
                } else {
                    Err("not a chain name".to_string())
                }
            }),
            rules_v4: t.path_or(cx, "rules_v4", "/etc/moi/firewall/rules4.txt"),
            rules_v6: t.path_or(cx, "rules_v6", "/etc/moi/firewall/rules6.txt"),
        };
        t.finish(cx);
        this
    }
}

// -------------------------------------------------------------------------------------------- network

/// The Docker network the proxy and the containers with a web page share
/// (ARCHITECTURE.md § The shared network).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Network {
    /// Its name; `moi init` asks. Without one moi connects nothing.
    pub shared: Option<String>,
    /// The containers the user said belong on it: connected again after they are recreated.
    pub connect: Vec<String>,
}

impl Network {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        // what Docker takes as a name: letters, digits, `_`, `.`, `-`, not starting with a sign
        let name = |s: &str| {
            let first = s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
            if first && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) {
                Ok(())
            } else {
                Err("not a name Docker takes (letters, digits, `_`, `.`, `-`)".to_string())
            }
        };
        let this = Self { shared: t.checked(cx, "shared", name), connect: t.checked_list(cx, "connect", &[], name) };
        t.finish(cx);
        this
    }
}

// -------------------------------------------------------------------------------------------- archive

/// How long moi's archive keeps what it holds (ARCHITECTURE.md § The archive, It cleans itself).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Archive {
    /// What was kept longer ago than this goes at the daily job.
    pub keep: Dur,
    /// Past this, the oldest goes first until the archive is under it.
    pub max_size: Size,
}

impl Archive {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            keep: t.dur_or(cx, "keep", Dur::from_secs(14 * 86_400)),
            max_size: t.size_or(cx, "max_size", Size::from_bytes(5 * GB)),
        };
        t.finish(cx);
        this
    }
}

// -------------------------------------------------------------------------------------------- backup

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Backup {
    pub enabled: bool,
    /// Daily, systemd `OnCalendar` syntax; missed runs happen 5 min after boot.
    pub schedule: String,
    /// Required when backups are enabled.
    pub local_dir: Option<String>,
    /// Never write backups elsewhere if this is not mounted.
    pub require_mount: Option<String>,
    pub keep_local: Dur,
    /// Total local backups above this = failed run.
    pub max_local: Size,
    /// Identity data beyond auto-discovery.
    pub paths: Vec<String>,
    pub exclude: Vec<String>,
    /// `"auto"`: every running Postgres/MySQL/MariaDB container; or container names.
    pub databases: AutoOr<String>,
    /// `"auto"`: every named volume that is neither a DB data dir nor fungible; or volume names.
    pub volumes: AutoOr<String>,
    /// Image substring → dump user.
    pub special_users: BTreeMap<String, String>,
    /// When the restore drill runs (`OnCalendar` syntax); `"off"` in the file is `None`: only by hand.
    pub drill: Option<String>,
    pub offsite: Offsite,
}

/// The restore drill runs weekly unless the user says otherwise.
pub const BACKUP_DRILL: &str = "Sun 05:30";

impl Backup {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", t.present());
        if enabled && !t.has("local_dir") {
            t.missing(cx, "local_dir");
        }
        let this = Self {
            enabled,
            schedule: t.checked(cx, "schedule", schedule).unwrap_or_else(|| "03:30".to_string()),
            local_dir: t.path_opt(cx, "local_dir"),
            require_mount: t.path_opt(cx, "require_mount"),
            keep_local: t.dur_or(cx, "keep_local", Dur::from_secs(7 * 86_400)),
            max_local: t.size_or(cx, "max_local", Size::from_bytes(20 * GB)),
            paths: t.paths_or(cx, "paths", &[]),
            exclude: t.strings_or(cx, "exclude", &["*/cache", "*/Cache", "*/transcodes", "*/logs", "*/log"]),
            databases: t.auto_or_list(cx, "databases", |_| Ok(())),
            volumes: t.auto_or_list(cx, "volumes", |_| Ok(())),
            special_users: t.string_map(cx, "special_users").into_iter().map(|(k, v, _)| (k.value, v.value)).collect(),
            drill: Some(t.checked(cx, "drill", schedule_or_off).unwrap_or_else(|| BACKUP_DRILL.to_string()))
                .filter(|when| when != "off"),
            offsite: Offsite::read(t.table(cx, "offsite"), cx),
        };
        t.finish(cx);
        this
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Offsite {
    pub enabled: bool,
    /// restic repository URL. Required when enabled.
    pub repository: Option<Secret>,
    /// Required when enabled.
    pub password: Option<Secret>,
    /// Environment for restic (cloud credentials).
    pub env: BTreeMap<String, Secret>,
    pub tag: String,
    /// Skip the upload if the last one is more recent.
    pub min_interval: Dur,
    pub pack_size: Size,
    pub keep: Keep,
    /// Weekday of the weekly prune.
    pub prune_on: String,
    /// Share of the repository `restic check` reads each run.
    pub check_subset: String,
    /// Repository size above this = failed run.
    pub max_repo: Size,
    pub r2_guard: R2Guard,
    /// Where the backups went before moi's own bucket, while that bucket is still there.
    pub previous: Option<Previous>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Keep {
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

impl Offsite {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", t.present());
        if enabled {
            for key in ["repository", "password"] {
                if !t.has(key) {
                    t.missing(cx, key);
                }
            }
        }
        let mut env = BTreeMap::new();
        for (name, value, was_ref) in t.string_map(cx, "env") {
            if !was_ref && redact::is_sensitive_key(&name.value) {
                cx.err(&value.span, &format!("{}.{}", t.key("env"), name.value), NOT_A_REFERENCE);
            }
            env.insert(name.value, Secret::new(value.value));
        }
        let mut keep = t.table(cx, "keep");
        let keep_counts = Keep {
            daily: keep.u32_or(cx, "daily", 7, 0),
            weekly: keep.u32_or(cx, "weekly", 4, 0),
            monthly: keep.u32_or(cx, "monthly", 6, 0),
        };
        keep.finish(cx);
        let this = Self {
            enabled,
            repository: t.secret(cx, "repository", false),
            password: t.secret(cx, "password", true),
            env,
            tag: t.string_or(cx, "tag", "nightly"),
            min_interval: t.dur_or(cx, "min_interval", Dur::from_secs(20 * 3600)),
            pack_size: t.size_or(cx, "pack_size", Size::from_bytes(64 * MB)),
            keep: keep_counts,
            prune_on: t.checked(cx, "prune_on", weekday).unwrap_or_else(|| "Sun".to_string()),
            check_subset: t.checked(cx, "check_subset", subset).unwrap_or_else(|| "2%".to_string()),
            max_repo: t.size_or(cx, "max_repo", Size::from_bytes(8 * GB)),
            r2_guard: R2Guard::read(t.table(cx, "r2_guard"), cx),
            previous: Previous::read(t.table(cx, "previous"), cx),
        };
        t.finish(cx);
        this
    }
}

/// Refuses to upload near the Cloudflare R2 free limits; fails closed. It asks with the one
/// Cloudflare token (`[cloudflare] api_token`): the section holds only its limits.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct R2Guard {
    pub enabled: bool,
    pub max_class_a: u64,
    pub max_class_b: u64,
    pub max_storage: Size,
}

impl R2Guard {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", t.present());
        let this = Self {
            enabled,
            max_class_a: t.int_or(cx, "max_class_a", 500_000, 0, u64::MAX),
            max_class_b: t.int_or(cx, "max_class_b", 5_000_000, 0, u64::MAX),
            max_storage: t.size_or(cx, "max_storage", Size::from_bytes(8 * GB)),
        };
        t.finish(cx);
        this
    }
}

/// The repository this server backed up to before moi made its own bucket: read by `moi restore`
/// for the history in it, never written to (ARCHITECTURE.md § Buckets).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Previous {
    pub repository: Option<Secret>,
    pub password: Option<Secret>,
    pub env: BTreeMap<String, Secret>,
}

impl Previous {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Option<Self> {
        if !t.present() {
            return None;
        }
        for key in ["repository", "password"] {
            if !t.has(key) {
                t.missing(cx, key);
            }
        }
        let env = t.string_map(cx, "env").into_iter().map(|(name, value, _)| (name.value, Secret::new(value.value)));
        let this = Self {
            env: env.collect(),
            repository: t.secret(cx, "repository", false),
            password: t.secret(cx, "password", true),
        };
        t.finish(cx);
        Some(this)
    }
}

// -------------------------------------------------------------------------------------------- restore, monitors

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Restore {
    /// Added to the built-in list of `/etc` paths put back on a rebuild.
    pub etc_paths: Vec<String>,
    /// Put back package config files the user changed (diff shown).
    pub restore_modified_conffiles: bool,
}

impl Restore {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            etc_paths: t.paths_or(cx, "etc_paths", &[]),
            restore_modified_conffiles: t.bool_or(cx, "restore_modified_conffiles", true),
        };
        t.finish(cx);
        this
    }
}

/// The devbox integration (ARCHITECTURE.md § devbox): on by itself where devbox is set up.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Devbox {
    /// `None`: auto — on when `/etc/devbox/devbox.toml` exists.
    pub enabled: Option<bool>,
    /// Who keeps the DNS record of devbox's SSH host (ARCHITECTURE.md § devbox (DNS)).
    pub dns: DevboxDns,
}

/// Who keeps the DNS record of devbox's SSH host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DevboxDns {
    /// moi, through Cloudflare, when there is an API token whose account has the host's zone; else nobody.
    Auto,
    /// moi, through Cloudflare: without a token or the zone, `moi devbox up` stops.
    Cloudflare,
    /// The user (or their DDNS tool), as devbox leaves it.
    Off,
}

impl Devbox {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            enabled: t.auto_or_bool(cx, "enabled"),
            dns: match t.string(cx, "dns") {
                None => DevboxDns::Auto,
                Some(s) if s.value == "auto" => DevboxDns::Auto,
                Some(s) if s.value == "cloudflare" => DevboxDns::Cloudflare,
                Some(s) if s.value == "off" => DevboxDns::Off,
                Some(s) => {
                    cx.err(&s.span, &t.key("dns"), "must be \"auto\", \"cloudflare\" or \"off\"");
                    DevboxDns::Auto
                }
            },
        };
        t.finish(cx);
        this
    }
}

/// Beszel (ARCHITECTURE.md § Beszel): the hub moi keeps this server and the devbox in. Written by
/// `moi init`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Beszel {
    pub enabled: bool,
    /// The hub's container: moi asks Docker for its address each time, and for the folder it shares
    /// with this server.
    pub container: Option<String>,
    /// The login moi works through the hub's API with. Not a secret: it is the user's address.
    pub email: Option<String>,
    pub password: Option<Secret>,
}

impl Beszel {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", false);
        if enabled && !t.has("container") {
            t.missing(cx, "container");
        }
        let this = Self {
            enabled,
            container: t.string_opt(cx, "container"),
            email: t.string_opt(cx, "email"),
            password: t.secret(cx, "password", true),
        };
        t.finish(cx);
        this
    }
}

/// The Cloudflare account this server uses (ARCHITECTURE.md § Cloudflare): written by the first
/// command that needs the token.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cloudflare {
    /// The zone moi's names are in: `ssh.<domain>` is where `moi ssh up` goes without a name.
    pub domain: Option<String>,
    pub api_token: Option<Secret>,
}

fn host_name(s: &str) -> Result<(), String> {
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if s.contains('.') && s.split('.').all(label) {
        Ok(())
    } else {
        Err("must be a name like example.com (no scheme, no path)".to_string())
    }
}

impl Cloudflare {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self { domain: t.checked(cx, "domain", host_name), api_token: t.secret(cx, "api_token", true) };
        t.finish(cx);
        this
    }
}

/// The login moi has at AdGuard Home (ARCHITECTURE.md § The house): written by `moi init`, which
/// asks for it once. Everything else about it is read off the running one each time.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Adguard {
    pub username: Option<String>,
    pub password: Option<Secret>,
}

impl Adguard {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self { username: t.string_opt(cx, "username"), password: t.secret(cx, "password", true) };
        t.finish(cx);
        this
    }
}

/// The names of the server's apps (ARCHITECTURE.md § Routes): written by `moi init` and by the first
/// command that needs the login of Nginx Proxy Manager.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Routes {
    /// What names on the LAN end in: `home` gives `photos.home`.
    pub ending: String,
    /// The user of Nginx Proxy Manager moi writes its routes as, where that is the proxy.
    pub npm_user: Option<String>,
    pub npm_password: Option<Secret>,
}

/// The ending of LAN names unless `[routes] ending` says another.
pub const HOME: &str = "home";

/// Whether a text can be the last part of the names on the LAN: one label, not a public ending moi
/// knows to be somebody's.
pub fn lan_ending(s: &str) -> Result<(), String> {
    let label =
        !s.is_empty() && s.len() <= 63 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !label || s.starts_with('-') || s.ends_with('-') {
        return Err(
            "must be one word of lower case letters, digits and hyphens, like home, lan or internal".to_string()
        );
    }
    if matches!(s, "com" | "net" | "org" | "io" | "dev" | "app" | "local") {
        return Err(format!(
            "`{s}` is not for names at home: {}",
            if s == "local" {
                "it belongs to mDNS, which answers before a DNS server is asked"
            } else {
                "it is an ending of the public internet"
            }
        ));
    }
    Ok(())
}

impl Routes {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self {
            ending: t.checked(cx, "ending", lan_ending).unwrap_or_else(|| HOME.to_string()),
            npm_user: t.string_opt(cx, "npm_user"),
            npm_password: t.secret(cx, "npm_password", true),
        };
        t.finish(cx);
        this
    }
}

/// The images of containers, kept up to date (ARCHITECTURE.md § Updates).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Updates {
    /// When, as the backup's `schedule`; empty: right after the nightly backup, at 03:30 where there
    /// is none.
    pub time: String,
    /// What happens with a new major version: `"ask"`, or `"take"` it like any other. A database's
    /// is never taken.
    pub major: String,
    /// The apps moi keeps up to date: `project/service` for one of Compose, else the container's
    /// name. Kept by `moi updates watch` and `unwatch`.
    pub watch: Vec<String>,
}

impl Updates {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let time = |time: &str| if time.is_empty() { Ok(()) } else { schedule(time) };
        let major = |word: &str| match word {
            "ask" | "take" => Ok(()),
            _ => Err("must be \"ask\" or \"take\"".to_string()),
        };
        let this = Self {
            time: t.checked(cx, "time", time).unwrap_or_default(),
            major: t.checked(cx, "major", major).unwrap_or_else(|| "ask".to_string()),
            watch: t.strings_or(cx, "watch", &[]),
        };
        t.finish(cx);
        this
    }
}

/// Homepage, the page that shows the apps (ARCHITECTURE.md § Homepage cards): `moi init` asks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Homepage {
    /// The user's answer: `true`, moi keeps a card for every name on the LAN in the Homepage that
    /// runs here; `false` (also before the question was asked), moi reads and touches none.
    pub enabled: bool,
}

impl Homepage {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let this = Self { enabled: t.bool_or(cx, "enabled", false) };
        t.finish(cx);
        this
    }

    /// Whether moi keeps cards.
    pub fn on(&self) -> bool {
        self.enabled
    }
}

/// SSH from anywhere (ARCHITECTURE.md § SSH): on when the section is present; written by `moi ssh up`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ssh {
    pub enabled: bool,
    /// The public name the tunnel answers SSH on.
    pub hostname: Option<String>,
    /// What `ssh <alias>` is on a computer; default `server.name`.
    pub alias: Option<String>,
    /// The login the printed command uses.
    pub user: Option<String>,
    /// `moi ssh up` turns sshd's password logins off once a key may log in.
    pub keys_only: bool,
    /// The Access application in front of the name opens a terminal in the browser.
    pub browser: bool,
    /// That terminal comes back to its session: a refresh or a closed tab ends nothing.
    pub lasting_session: bool,
}

impl Ssh {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", t.present());
        let hostname = t.checked(cx, "hostname", host_name);
        let this = Self {
            enabled,
            hostname,
            alias: t.string_opt(cx, "alias"),
            user: t.string_opt(cx, "user"),
            keys_only: t.bool_or(cx, "keys_only", true),
            browser: t.bool_or(cx, "browser", true),
            lasting_session: t.bool_or(cx, "lasting_session", true),
        };
        t.finish(cx);
        this
    }
}

/// The connector for Claude and ChatGPT (ARCHITECTURE.md § The connector): off until `moi init mcp`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mcp {
    pub enabled: bool,
    /// The lengths a write or root window may be opened for: `1h` to `12h`.
    pub windows: Vec<String>,
    /// How long a plan may be applied, in minutes.
    pub plan_ttl: u64,
    /// How long an approval waits for an answer, in minutes.
    pub approval_ttl: u64,
    /// How long a grant lasts unless the user says otherwise, in days, by its level.
    pub grant_days: GrantDays,
}

/// Which pages moi's app has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pages {
    /// The whole server.
    All,
    /// What the connector needs: the sessions, their approvals and Settings.
    Mcp,
}

/// moi's app, at `moi.<domain>`: the server on a phone and in a browser.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct App {
    pub enabled: bool,
    /// The public name of the app and of the connector; default `moi.<cloudflare.domain>`.
    pub hostname: Option<String>,
    /// Where moi-app listens, behind moi's tunnel: only this machine.
    pub listen: String,
    pub pages: Pages,
    /// After how many days without use a device signs in again.
    pub signed_in: u64,
    /// After how many minutes away Terminal asks for the passkey again.
    pub terminal_lock: u64,
    /// Whether `/demo` can be opened, by anyone who can reach moi's address: every page on an invented
    /// server, with nothing of this one in it.
    pub demo: bool,
}

impl App {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", false);
        let hostname = t.checked(cx, "hostname", host_name);
        let listen = t.string_opt(cx, "listen").unwrap_or_else(|| "127.0.0.1:8471".into());
        let pages = t.checked(cx, "pages", which_pages);
        let signed_in = t.int_or(cx, "signed_in", 30, 1, 365);
        let terminal_lock = t.int_or(cx, "terminal_lock", 15, 1, 24 * 60);
        let demo = t.bool_or(cx, "demo", false);
        t.finish(cx);
        let pages = if pages.as_deref() == Some("mcp") { Pages::Mcp } else { Pages::All };
        Self { enabled, hostname, listen, pages, signed_in, terminal_lock, demo }
    }
}

fn which_pages(text: &str) -> Result<(), String> {
    if matches!(text, "all" | "mcp") { Ok(()) } else { Err("must be all or mcp".into()) }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GrantDays {
    pub read: u64,
    pub plan: u64,
    pub write: u64,
    pub exec: u64,
}

fn window_length(s: &str) -> Result<(), String> {
    match s.strip_suffix('h').and_then(|n| n.parse::<u64>().ok()) {
        Some(1..=12) => Ok(()),
        _ => Err("must be hours from 1h to 12h".into()),
    }
}

impl Mcp {
    /// The lengths a window may be opened for, in hours.
    pub fn hours(&self) -> Vec<u64> {
        self.windows.iter().filter_map(|w| w.trim_end_matches('h').parse().ok()).collect()
    }

    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", false);
        let windows = t.checked_list(cx, "windows", &["1h", "4h", "12h"], window_length);
        let plan_ttl = t.int_or(cx, "plan_ttl", 15, 1, 60);
        let approval_ttl = t.int_or(cx, "approval_ttl", 60, 5, 24 * 60);
        let mut days = t.table(cx, "grant_days");
        let grant_days = GrantDays {
            read: days.int_or(cx, "read", 30, 1, 365),
            plan: days.int_or(cx, "plan", 30, 1, 365),
            write: days.int_or(cx, "write", 7, 1, 90),
            exec: days.int_or(cx, "exec", 7, 1, 30),
        };
        days.finish(cx);
        t.finish(cx);
        Self { enabled, windows, plan_ttl, approval_ttl, grant_days }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Monitors {
    pub kuma: Kuma,
    pub healthchecks: Healthchecks,
}

impl Monitors {
    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let kuma = Kuma::read(t.table(cx, "kuma"), cx);
        let mut hc = t.table(cx, "healthchecks");
        let healthchecks = Healthchecks {
            expect_watchdog: hc.bool_or(cx, "expect_watchdog", false),
            ping_url: hc.secret(cx, "ping_url", true),
        };
        hc.finish(cx);
        t.finish(cx);
        Self { kuma, healthchecks }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kuma {
    pub enabled: bool,
    /// Where Kuma answers. Required when enabled, unless `container` says where to look.
    pub url: Option<String>,
    /// The Kuma container: moi asks Docker for its address on the shared network each time, because
    /// Docker may give it another one whenever the container is made again.
    pub container: Option<String>,
    /// Not a secret: it is often the user's name, which is in paths and domains too.
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// The notifications on every monitor of moi's, by name; empty: as they are in Kuma.
    pub notifications: Vec<String>,
    /// Group monitor a monitor goes into when moi creates it; empty = none.
    pub group: String,
    /// The push monitor that says the daily snapshot ran.
    pub freshness: bool,
    /// Base URL for pushes; empty = `url`.
    pub push_base: String,
}

impl Kuma {
    /// Where Kuma is, in words: its address, or the container it is asked in.
    pub fn place(&self) -> String {
        match (&self.url, &self.container) {
            (Some(url), _) => url.clone(),
            (None, Some(container)) => format!("the container {container}"),
            (None, None) => String::new(),
        }
    }

    fn read(mut t: Tbl<'_, '_>, cx: &mut Ctx<'_>) -> Self {
        let enabled = t.bool_or(cx, "enabled", t.present());
        if enabled && !t.has("url") && !t.has("container") {
            t.missing(cx, "url");
        }
        let this = Self {
            enabled,
            url: t.checked(cx, "url", http_url),
            container: t.string_opt(cx, "container"),
            username: t.string_opt(cx, "username"),
            password: t.secret(cx, "password", true),
            notifications: t.strings_or(cx, "notifications", &[]),
            group: t.string_or(cx, "group", ""),
            freshness: t.bool_or(cx, "freshness", true),
            push_base: t
                .checked(cx, "push_base", |s| if s.is_empty() { Ok(()) } else { http_url(s) })
                .unwrap_or_default(),
        };
        t.finish(cx);
        this
    }
}

/// The watchdog: a Kuma monitor that pings healthchecks.io, which alerts when the pings stop. One
/// that is there is detected and never edited; with `ping_url` moi makes its own.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Healthchecks {
    pub expect_watchdog: bool,
    /// The address Kuma pings every minute. Whoever has it can keep the watchdog quiet: a secret.
    pub ping_url: Option<Secret>,
}

// -------------------------------------------------------------------------------------------- value checks

fn http_url(s: &str) -> Result<(), String> {
    let rest = s.strip_prefix("http://").or_else(|| s.strip_prefix("https://"));
    match rest {
        Some(r) if !r.is_empty() && !r.starts_with('/') => Ok(()),
        _ => Err("must start with http:// or https://".to_string()),
    }
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn is_weekday(s: &str) -> bool {
    WEEKDAYS.iter().any(|d| s.len() >= 3 && s.is_char_boundary(3) && d.eq_ignore_ascii_case(&s[..3]))
        && ["", "day", "sday", "nesday", "rsday", "urday"].iter().any(|rest| s[3..].eq_ignore_ascii_case(rest))
}

fn weekday(s: &str) -> Result<(), String> {
    if is_weekday(s) { Ok(()) } else { Err("must be a weekday (Mon, Tue, Wed, Thu, Fri, Sat, Sun)".to_string()) }
}

/// A percentage (`"2%"`) or a size (`"500MB"`) of the repository.
fn subset(s: &str) -> Result<(), String> {
    let percent = s.strip_suffix('%').is_some_and(|n| n.parse::<f64>().is_ok_and(|p| p > 0.0 && p <= 100.0));
    if percent || s.parse::<Size>().is_ok() {
        Ok(())
    } else {
        Err("must be a percentage like \"2%\" or a size like \"500MB\"".to_string())
    }
}

/// The subset of systemd `OnCalendar` syntax moi schedules with: `[weekdays] [date] time` or a
/// shorthand. The scheduler (ARCHITECTURE.md § Daemon) is the authority; this catches typos at config time.
fn schedule(s: &str) -> Result<(), String> {
    let err = || {
        "not a valid schedule: use systemd OnCalendar syntax (e.g. \"03:30\", \"Sun 04:00\", \"*-*-* 03:30:00\")"
            .to_string()
    };
    if ["minutely", "hourly", "daily", "weekly", "monthly", "quarterly", "yearly", "annually"].contains(&s) {
        return Ok(());
    }
    let mut parts: Vec<&str> = s.split_whitespace().collect();
    let field = |f: &str, sep: char, min: usize, max: usize| {
        let items: Vec<&str> = f.split(sep).collect();
        (min..=max).contains(&items.len())
            && items.iter().all(|item| {
                !item.is_empty()
                    && item.split(',').all(|alt| {
                        let (range, step) = alt.split_once('/').unwrap_or((alt, "1"));
                        let ends: Vec<&str> = range.split("..").collect();
                        step.parse::<u32>().is_ok()
                            && ends.len() <= 2
                            && ends
                                .iter()
                                .all(|e| *e == "*" || (!e.is_empty() && e.bytes().all(|b| b.is_ascii_digit())))
                    })
            })
    };
    let Some(time) = parts.pop() else { return Err(err()) };
    if !field(time, ':', 2, 3) {
        return Err(err());
    }
    let has_date = parts.last().is_some_and(|p| p.contains('-') && !p.chars().any(|c| c.is_ascii_alphabetic()));
    if has_date && !parts.pop().is_some_and(|date| field(date, '-', 2, 3)) {
        return Err(err());
    }
    match parts.as_slice() {
        [] => Ok(()),
        [days] if days.split(',').all(|d| d.split("..").all(is_weekday)) => Ok(()),
        _ => Err(err()),
    }
}
