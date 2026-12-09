//! The names the server's apps answer to: `<name>.home` on the LAN for every container with a web
//! page, kept by the daemon ([`lan`]), and public names behind the tunnel and Cloudflare Access, made
//! one at a time by `moi route add` ([`public`]). Both are routes in the reverse proxy that already
//! runs here ([`crate::proxy`]); a public one also has its pieces at Cloudflare
//! ([`crate::cloudflare::pieces`]) and a monitor ([`crate::monitors`]).
//!
//! Spec: ARCHITECTURE.md § Routes.

pub mod lan;
pub mod public;
pub mod test;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{Paths, Secret};
use crate::docker::Docker;
use crate::host::Host;
use crate::proxy::{self, Found, Kind, Login, Paths as RoutePaths, Proxy, Route, Scheme, To, Write};
pub use crate::ssh::Cx;
use crate::state::db::Db;

/// The setting of `moi.db` that holds the [`Book`].
pub const KEY: &str = "routes";
/// The secret the password of Nginx Proxy Manager is kept under, unless `[routes]` names another.
pub const NPM_SECRET: &str = "nginx_proxy_manager_password";
/// How often the daemon looks at the names.
pub const EVERY: Duration = Duration::from_secs(300);
/// How many names that came and went are remembered for the screen.
const LATELY: usize = 20;

/// Who may open a public name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// Only the owner, after the sign-in of Cloudflare Access.
    Me,
    /// Everybody: nothing stands in front of the app but itself.
    Anyone,
}

impl Who {
    pub fn words(self) -> &'static str {
        match self {
            Who::Me => "only me",
            Who::Anyone => "anyone",
        }
    }
}

/// One name of moi's, as `moi.db` remembers it. The proxy's own record of the route and the marks at
/// Cloudflare say what exists; this says what the owner asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The whole host name.
    pub name: String,
    pub public: bool,
    /// The container it is the name of; empty for what runs on the server itself.
    #[serde(default)]
    pub container: String,
    pub to: To,
    /// The app's name for people, for the names of what belongs to the route.
    pub app: String,
    pub who: Who,
    /// The path that says whether the app is well; empty: none.
    #[serde(default)]
    pub health: String,
    /// Paths everybody reaches without the sign-in.
    #[serde(default)]
    pub open: Vec<String>,
    /// Paths nobody reaches through this name.
    #[serde(default)]
    pub blocked: Vec<String>,
    /// When not empty: the only paths reached through this name.
    #[serde(default)]
    pub only: Vec<String>,
    /// What the answer at `health` holds.
    #[serde(default)]
    pub keyword: Option<String>,
    /// It answers in place of somebody else's route in the proxy, after the owner said so.
    #[serde(default)]
    pub over: bool,
    /// Why it does not work, as the last look found it.
    #[serde(default)]
    pub problem: Option<String>,
}

impl Entry {
    /// moi's owner key for the route in the proxy.
    pub fn key(&self) -> String {
        if self.public { format!("public:{}", self.name) } else { format!("lan:{}", self.container) }
    }

    /// The route in the proxy. A public name is behind the tunnel, which speaks HTTPS to the proxy.
    pub fn route(&self) -> Route {
        let paths = if !self.only.is_empty() {
            RoutePaths::Only(self.only.clone())
        } else if !self.blocked.is_empty() {
            RoutePaths::Refuse(self.blocked.clone())
        } else {
            RoutePaths::All
        };
        Route {
            host: self.name.clone(),
            to: self.to.clone(),
            scheme: if self.public { Scheme::Https } else { Scheme::Http },
            paths,
            key: self.key(),
        }
    }

    pub fn port(&self) -> u16 {
        match &self.to {
            To::Container { port, .. } | To::Host { port } => *port,
            To::Redirect(_) => 0,
        }
    }

    /// The owner key of its monitor.
    pub fn monitor(&self) -> String {
        format!("route:{}", self.name)
    }

    /// The paths that are open to everybody although the name is behind the sign-in: the health path
    /// first, where no other open path covers it.
    pub fn bypassed(&self) -> Vec<String> {
        if self.who != Who::Me {
            return Vec::new();
        }
        let mut paths = Vec::new();
        if !self.health.is_empty() && !self.open.iter().any(|open| below(&self.health, open)) {
            paths.push(self.health.clone());
        }
        paths.extend(self.open.iter().cloned());
        paths
    }
}

/// Whether `path` is `under` or below it.
pub fn below(path: &str, under: &str) -> bool {
    let under = under.trim_end_matches('/');
    path == under || path.starts_with(&format!("{under}/"))
}

/// A name that came or went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: i64,
    pub name: String,
    pub came: bool,
}

/// How long a container has been seen missing, counted as the monitors count it (ARCHITECTURE.md
/// § Monitors, What is gone): only the time moi looked and Docker answered, since this boot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing {
    pub boot: String,
    pub seconds: i64,
    pub last: i64,
}

/// What `moi.db` remembers of the names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub names: Vec<Entry>,
    /// Containers whose name on the LAN the owner switched off.
    #[serde(default)]
    pub off: Vec<String>,
    /// Containers that publish nothing, which the owner gave a name all the same.
    #[serde(default)]
    pub on: Vec<String>,
    /// The first part of a container's LAN name, where the owner chose it.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The port of a container's page, where the owner said it.
    #[serde(default)]
    pub ports: BTreeMap<String, u16>,
    /// What a look found on a container's ports, by the container's id and start: asked once.
    #[serde(default)]
    pub pages: BTreeMap<String, Option<u16>>,
    #[serde(default)]
    pub missing: BTreeMap<String, Missing>,
    #[serde(default)]
    pub lately: Vec<Event>,
    /// Why no name can be written at all (no proxy, a proxy moi cannot write to), as last seen.
    #[serde(default)]
    pub stopped: Option<String>,
    /// When the names were last looked at.
    #[serde(default)]
    pub looked: i64,
}

impl Book {
    pub fn load(db: &Db) -> Self {
        db.setting(KEY).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
    }

    pub fn save(&self, db: &Db) {
        if *self == Self::default() {
            db.unset_setting(KEY);
        } else {
            db.set_setting(KEY, &serde_json::to_string(self).unwrap_or_default());
        }
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.names.iter().find(|e| e.name == name)
    }

    /// Put an entry in the place of the one with its name, or at its place in name order.
    pub fn put(&mut self, entry: Entry) {
        self.names.retain(|e| e.name != entry.name);
        self.names.push(entry);
        self.names.sort_by(|a, b| a.name.cmp(&b.name));
    }

    pub fn take(&mut self, name: &str) -> Option<Entry> {
        let at = self.names.iter().position(|e| e.name == name)?;
        Some(self.names.remove(at))
    }

    pub fn note(&mut self, at: i64, name: &str, came: bool) {
        self.lately.push(Event { at, name: name.to_string(), came });
        let surplus = self.lately.len().saturating_sub(LATELY);
        self.lately.drain(..surplus);
    }
}

pub fn unix(host: &dyn Host) -> i64 {
    host.now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The ending of the names on the LAN, as `[routes] ending` has it.
pub fn ending(config: &crate::config::Config) -> &str {
    &config.routes.ending
}

/// A proxy moi writes its routes into.
#[derive(Debug)]
pub struct Opened {
    pub found: Found,
    pub proxy: Box<dyn Proxy>,
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Traefik => "Traefik",
        Kind::NginxProxyManager => "Nginx Proxy Manager",
    }
}

/// The login of Nginx Proxy Manager that is stored: `[routes] npm_user` and its password.
fn stored_login(host: &dyn Host, loaded: &crate::config::Loaded) -> Option<Login> {
    let routes = &loaded.config.routes;
    let password =
        routes.npm_password.clone().or_else(|| crate::config::secret_named(host, &loaded.paths, NPM_SECRET))?;
    Some(Login { email: routes.npm_user.clone()?, password: password.expose().to_string() })
}

/// Ask for the login of Nginx Proxy Manager until it lets moi in, and keep it: the password among the
/// secrets, the user and the reference to the password under `[routes]`.
fn ask_login(cx: &Cx<'_>, docker: &Docker, api: &str, why: &str) -> Result<Option<Login>, crate::error::Error> {
    let host = cx.host;
    let said = format!(
        "{why}\nmoi writes its routes into Nginx Proxy Manager through its API, at {api}, as a user of it.\nGive it a user of its own: in Nginx Proxy Manager, Users → Add User, with the permission \"Proxy Hosts: Manage\" (and \"Redirection Hosts\" and \"404 Hosts\": View, so that moi sees which names are taken). No second factor.\n"
    );
    let Some(email) = host
        .ask(&format!("{said}That user's e-mail address (Enter to stop): "), Duration::from_secs(600))
        .ok()
        .flatten()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
    else {
        return Ok(None);
    };
    let refused = |password: &Secret| {
        let login = Login { email: email.clone(), password: password.expose().to_string() };
        proxy::open(host, docker, Kind::NginxProxyManager, Some(&login)).err().map(|e| e.to_string())
    };
    let name = crate::secret::name_for(host.as_ref(), &cx.loaded.paths, "routes.npm_password", NPM_SECRET);
    let question = "Its password (not shown as you type): ";
    let Some(password) = crate::secret::ask_until_it_works(host.as_ref(), &cx.loaded.paths, &name, question, &refused)?
    else {
        return Ok(None);
    };
    write_section(
        host.as_ref(),
        &cx.loaded.paths,
        &[("npm_user", email.clone()), ("npm_password", format!("secret:{name}"))],
    )
    .map_err(crate::error::Error::Usage)?;
    Ok(Some(Login { email, password: password.expose().to_string() }))
}

/// The proxy moi writes into: the first one found that it can write to. `ask`: a login that is
/// missing or refused is asked for at the terminal. The error says what is missing.
pub fn open(cx: &Cx<'_>, docker: &Docker, ask: bool) -> Result<Opened, String> {
    let host = cx.host;
    let found = proxy::find(host, docker);
    let Some(first) = found.iter().find(|f| !matches!(f.write, Write::No(_))).or(found.first()).cloned() else {
        return Err(
            "no reverse proxy runs on this server (moi writes routes into Traefik or Nginx Proxy Manager)".to_string()
        );
    };
    match &first.write {
        Write::No(why) => Err(format!("{} ({}): {why}", kind_name(first.kind), first.container)),
        Write::Ready => match proxy::open(host, docker, first.kind, None) {
            Ok(proxy) => Ok(Opened { found: first, proxy }),
            Err(e) => Err(e.to_string()),
        },
        Write::WithLogin { api } => {
            let mut why = "Nginx Proxy Manager runs here, and moi has no login for it.".to_string();
            if let Some(login) = stored_login(host.as_ref(), cx.loaded) {
                match proxy::open(host, docker, first.kind, Some(&login)) {
                    Ok(proxy) => return Ok(Opened { found: first, proxy }),
                    Err(proxy::Error::Login(said)) => {
                        why = format!("Nginx Proxy Manager refuses the login moi has ({said}).");
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            let asked = if ask && host.at_terminal() {
                ask_login(cx, docker, api, &why).map_err(|e| e.to_string())?
            } else {
                None
            };
            let Some(login) = asked else {
                return Err(format!("{why} `moi route list` at a terminal asks for it"));
            };
            match proxy::open(host, docker, first.kind, Some(&login)) {
                Ok(proxy) => Ok(Opened { found: first, proxy }),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

/// `[routes]` in `moi.toml` with these keys: the section is added when there is none, and a key
/// that is there keeps its value (it is the owner's).
pub fn write_section(host: &dyn Host, paths: &Paths, keys: &[(&str, String)]) -> Result<(), String> {
    let path = &paths.config;
    let before = host.read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let quote = |s: &str| toml::Value::String(s.to_string()).to_string();
    let mode = host.metadata(path).map_or(0o644, |m| m.mode & 0o777);
    let lines: Vec<&str> = before.lines().collect();
    let text = match lines.iter().position(|l| l.trim() == "[routes]") {
        Some(at) => {
            let end = lines[at + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |n| at + 1 + n);
            let has =
                |key: &str| lines[at + 1..end].iter().any(|l| l.split('=').next().is_some_and(|k| k.trim() == key));
            let new: Vec<String> =
                keys.iter().filter(|(k, _)| !has(k)).map(|(k, v)| format!("{k} = {}", quote(v))).collect();
            if new.is_empty() {
                return Ok(());
            }
            let mut out: Vec<String> = lines[..=at].iter().map(ToString::to_string).collect();
            out.extend(new);
            out.extend(lines[at + 1..].iter().map(ToString::to_string));
            out.join("\n") + "\n"
        }
        None => {
            let gap = if before.is_empty() || before.ends_with("\n\n") {
                ""
            } else if before.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let mut text = format!(
                "{before}{gap}# Written by moi: the names of this server's apps (`moi route list`).\n[routes]\n"
            );
            for (key, value) in keys {
                let _ = writeln!(text, "{key} = {}", quote(value));
            }
            text
        }
    };
    host.write(path, text.as_bytes(), mode).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// One line of `moi route list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// The name, or empty for a container that has none.
    pub name: String,
    /// `home`, `public`, or `none`.
    pub kind: &'static str,
    pub container: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// `only me`, `anyone`, or `lan` for a name at home.
    pub who: &'static str,
    pub health: String,
    /// Paths open to everybody although the name is behind the sign-in: not protected, not logged.
    pub open: Vec<String>,
    pub blocked: Vec<String>,
    pub only: Vec<String>,
    /// Why the container has no name, or why the name does not work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Every name, on the LAN and public, and every container that has none with the reason.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub rows: Vec<Row>,
    /// Why no name can be written at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

/// What `moi route list` shows. `all`: also the containers on whose ports no page was found.
pub fn list(cx: &Cx<'_>, docker: &Docker, all: bool) -> Listing {
    let mut book = Book::load(cx.db);
    let opened = open(cx, docker, true);
    let seen = lan::look(cx, docker, &mut book, opened.as_ref().ok());
    book.save(cx.db);
    let mut listing = Listing { stopped: opened.as_ref().err().cloned(), ..Listing::default() };
    let port = |to: &To| match to {
        To::Container { port, .. } | To::Host { port } => Some(*port),
        To::Redirect(_) => None,
    };
    for entry in book.names.iter().filter(|e| e.public) {
        let container = if entry.container.is_empty() { "(this server)".to_string() } else { entry.container.clone() };
        listing.rows.push(Row {
            name: entry.name.clone(),
            kind: "public",
            container,
            port: port(&entry.to),
            who: entry.who.words(),
            health: entry.health.clone(),
            open: entry.bypassed(),
            blocked: entry.blocked.clone(),
            only: entry.only.clone(),
            why: entry.problem.clone(),
        });
    }
    let seen = match seen {
        Ok(seen) => seen,
        Err(why) => {
            listing.stopped.get_or_insert(why);
            Vec::new()
        }
    };
    for one in seen {
        if one.quiet && !all {
            continue;
        }
        let named = one.why_not.is_none() && one.name.is_some();
        let problem = book.entry(one.name.as_deref().unwrap_or_default()).and_then(|e| e.problem.clone());
        listing.rows.push(Row {
            name: one.name.clone().unwrap_or_default(),
            kind: if named { "home" } else { "none" },
            container: one.container.clone(),
            port: one.to.as_ref().and_then(port),
            who: "lan",
            health: one.health.unwrap_or_default().to_string(),
            open: Vec::new(),
            blocked: Vec::new(),
            only: Vec::new(),
            why: one.why_not.clone().or(problem),
        });
    }
    listing
}

impl Listing {
    pub fn render(&self) -> String {
        let mut out = String::new();
        if let Some(why) = &self.stopped {
            let _ = writeln!(out, "no name can be written: {why}\n");
        }
        let dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
        let paths = |p: &[String]| if p.is_empty() { "-".to_string() } else { p.join(" ") };
        let header = ["NAME", "CONTAINER", "PORT", "WHO", "HEALTH", "OPEN TO ALL", "BLOCKED", "ONLY"];
        let mut table: Vec<[String; 8]> = Vec::new();
        for row in self.rows.iter().filter(|r| r.kind != "none") {
            table.push([
                row.name.clone(),
                dash(&row.container),
                row.port.map_or_else(|| "-".to_string(), |p| p.to_string()),
                row.who.to_string(),
                dash(&row.health),
                paths(&row.open),
                paths(&row.blocked),
                paths(&row.only),
            ]);
        }
        if table.is_empty() {
            out.push_str("no names yet\n");
        } else {
            let widths: Vec<usize> = (0..8)
                .map(|i| table.iter().map(|r| r[i].chars().count()).chain([header[i].len()]).max().unwrap_or(0))
                .collect();
            let mut line = |cells: &[String]| {
                let cells: Vec<String> =
                    cells.iter().enumerate().map(|(i, c)| format!("{c:<width$}", width = widths[i])).collect();
                let _ = writeln!(out, "{}", cells.join("  ").trim_end());
            };
            line(&header.map(str::to_string));
            for row in &table {
                line(row);
            }
        }
        let broken: Vec<&Row> = self.rows.iter().filter(|r| r.kind != "none" && r.why.is_some()).collect();
        if !broken.is_empty() {
            out.push_str("\nnot working:\n");
            for row in broken {
                let _ = writeln!(
                    out,
                    "  {}: {} (`moi route test {}`)",
                    row.name,
                    row.why.as_deref().unwrap_or_default(),
                    row.name
                );
            }
        }
        let open: Vec<&Row> = self.rows.iter().filter(|r| !r.open.is_empty()).collect();
        if !open.is_empty() {
            out.push_str("\nopen to everybody, without Access in front and without a line in its log:\n");
            for row in open {
                for path in &row.open {
                    let _ = writeln!(out, "  https://{}{path}", row.name);
                }
            }
        }
        let without: Vec<&Row> = self.rows.iter().filter(|r| r.kind == "none").collect();
        if !without.is_empty() {
            out.push_str("\nwithout a name:\n");
            for row in without {
                let _ = writeln!(out, "  {}: {}", row.container, row.why.as_deref().unwrap_or("no reason found"));
            }
        }
        out
    }
}

/// Lists of paths as a flag gives them: commas or spaces between, `none` or `-` for none.
pub fn paths_of(text: &str) -> Result<Vec<String>, String> {
    let text = text.trim();
    if text.is_empty() || text == "none" || text == "-" {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for path in text.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        if !path.starts_with('/') || path == "/" {
            return Err(format!("`{path}` is not a path below the name: write it like /api/"));
        }
        if !paths.iter().any(|p| p == path) {
            paths.push(path.to_string());
        }
    }
    Ok(paths)
}

/// What a container is called in host names: lower case letters, digits and hyphens.
pub fn label(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            'A'..='Z' => out.push(c.to_ascii_lowercase()),
            _ if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    out.trim_end_matches('-').to_string()
}

/// `moi init`'s two questions about names, each asked once: what names on the LAN end in, and
/// whether there is a public domain. A flag answers without asking; `ask` is off for `--yes` and
/// without a terminal, and then the ending is `home` and there is no domain. Only what differs from
/// that is written. Returns what was written, for a person.
pub fn init_questions(
    host: &dyn Host,
    paths: &Paths,
    ending: Option<&str>,
    domain: Option<&str>,
    ask: bool,
) -> Result<Vec<String>, String> {
    use crate::config::{HOME, lan_ending};
    let typed = |question: &str| -> Option<String> {
        if !ask || !host.at_terminal() {
            return None;
        }
        let answer = host.ask(question, Duration::from_secs(600)).ok().flatten()?;
        Some(answer.trim().trim_start_matches('.').to_lowercase()).filter(|a| !a.is_empty())
    };
    let mut said = Vec::new();
    let ending = ending.map(|e| e.trim_start_matches('.').to_lowercase()).or_else(|| {
        typed(&format!(
            "Every app with a web page gets a name on your home network, like jellyfin.{HOME}. What should these names end in ({HOME}, lan, internal or a word of yours)? [{HOME}]: "
        ))
    });
    if let Some(ending) = ending.filter(|e| e != HOME) {
        lan_ending(&ending).map_err(|why| format!("the ending `{ending}` {why}"))?;
        write_section(host, paths, &[("ending", ending.clone())])?;
        said.push(format!("names at home end in .{ending}"));
    }
    let domain = domain.map(str::to_lowercase).or_else(|| {
        typed("Is there a domain of yours at Cloudflare for names that are reached from outside? Type it (like example.org), or Enter for none: ")
    });
    if let Some(domain) = domain {
        let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !domain.contains('.') || !domain.split('.').all(label) {
            return Err(format!("`{domain}` is not a domain: write it like example.org"));
        }
        let before =
            host.read_to_string(&paths.config).map_err(|e| format!("cannot read {}: {e}", paths.config.display()))?;
        if !before.lines().any(|l| l.trim() == "[cloudflare]") {
            let gap = if before.ends_with("\n\n") || before.is_empty() {
                ""
            } else if before.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let mode = host.metadata(&paths.config).map_or(0o644, |m| m.mode & 0o777);
            let text = format!(
                "{before}{gap}# Written by moi: the domain public names are made in (`moi route add`).\n[cloudflare]\ndomain = {}\n",
                toml::Value::String(domain.clone())
            );
            host.write(&paths.config, text.as_bytes(), mode)
                .map_err(|e| format!("cannot write {}: {e}", paths.config.display()))?;
        }
        said.push(format!("public names are made in {domain}: `moi route add <container>` gives an app one"));
    }
    Ok(said)
}
