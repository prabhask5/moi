//! The certificate for the names that are answered inside the house
//! (ARCHITECTURE.md § The house (The certificate)): one certificate from Let's Encrypt for all of them, proven through a DNS record at
//! Cloudflare, made by a pinned `lego` on the host and given to the proxy.
//!
//! The Cloudflare token never reaches `lego`: for the proof `lego` calls a small script that runs
//! `moi certificate dns …`, and moi makes and removes the record itself.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cloudflare::Api;
use crate::config::Loaded;
use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::pinned::Pinned;
use crate::routes::Cx;
use crate::state::db::Db;

/// The ACME client, as published on GitHub with its checksums (`lego_<version>_checksums.txt`).
pub const LEGO: Pinned = Pinned {
    name: "lego",
    version: "5.9.0",
    url: "https://github.com/go-acme/lego/releases/download/v{version}/lego_v{version}_linux_{cpu}.tar.gz",
    builds: &[
        ("x86_64", "amd64", "996d191bd3684e812df703d8dd72cf4f8afe8965f41c5bf49da1f2df9904a793"),
        ("aarch64", "arm64", "3bce4a80ae89416ce3f31dc661e2a6e3c1e98e2c96217091f20bee46a9647dcc"),
    ],
    member: Some("lego"),
};

/// Let's Encrypt. `MOI_ACME_SERVER` names another directory (its staging server; the tests' Pebble).
const SERVER: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// Who must be allowed in the domain's CAA records.
const ISSUER: &str = "letsencrypt.org";
const SETTING: &str = "certificate";
const DAY: i64 = 86_400;
/// From how many days before it runs out a certificate that was not renewed waits for the user,
/// and from how many it is a problem.
pub const WAITING_DAYS: i64 = 20;
pub const PROBLEM_DAYS: i64 = 7;
/// After a try that failed, the next one is this much later: Let's Encrypt counts failures.
const TRY_AGAIN: i64 = 12 * 3600;
/// How long `lego` may take: the proof waits for the record to reach Cloudflare's name servers.
const LEGO_TIMEOUT: Duration = Duration::from_secs(600);
/// The comment on the proof's DNS record: how the cleanup knows its own.
const COMMENT: &str = "moi: proof for a certificate, removed in a minute";

/// What moi wrote down about its certificate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The names the certificate in place is for; empty: there is none.
    pub names: Vec<String>,
    /// When it was made and when it runs out (seconds since 1970).
    pub not_before: i64,
    pub not_after: i64,
    /// Where the proxy has it: Traefik's file, or the certificate's number in Nginx Proxy Manager.
    pub place: Option<String>,
    /// The names it should be for, as last asked.
    pub wanted: Vec<String>,
    /// When it was last tried, and why that failed.
    pub tried: i64,
    pub problem: Option<String>,
}

impl Kept {
    /// Days until it runs out; `None` when there is none.
    pub fn days_left(&self, now: i64) -> Option<i64> {
        (!self.names.is_empty()).then(|| (self.not_after - now).div_euclid(DAY))
    }

    /// When a new one is due: with a third of its life left, and never later than three weeks before
    /// its end (a certificate of 90 days at 30, one of 45 days at 21).
    fn renew_at(&self) -> i64 {
        self.not_after - ((self.not_after - self.not_before) / 3).max(21 * DAY)
    }

    fn covers(&self, wanted: &[String]) -> bool {
        !self.names.is_empty() && wanted.iter().all(|name| self.names.contains(name))
    }
}

pub fn kept(db: &Db) -> Kept {
    db.setting(SETTING).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn keep(db: &Db, kept: &Kept) {
    if *kept == Kept::default() {
        db.unset_setting(SETTING);
    } else {
        db.set_setting(SETTING, &serde_json::to_string(kept).unwrap_or_default());
    }
}

/// A certificate and its key, as text, for a proxy.
#[derive(Clone)]
pub struct Certificate {
    pub names: Vec<String>,
    /// The certificate first, then those that vouch for it.
    pub chain: String,
    pub key: String,
    pub not_after: i64,
}

impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Certificate({}, key ***)", self.names.join(" "))
    }
}

fn dir(loaded: &Loaded) -> PathBuf {
    Path::new(&loaded.config.state.dir).join("certificate")
}

// ------------------------------------------------------------------------------------------ reading

/// One element of DER: its tag, its content, and what follows it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 || rest.len() < count {
            return None;
        }
        (rest[..count].iter().fold(0_usize, |n, b| n << 8 | usize::from(*b)), &rest[count..])
    };
    (rest.len() >= len).then(|| (tag, &rest[..len], &rest[len..]))
}

/// `YYMMDDHHMMSSZ` or `YYYYMMDDHHMMSSZ` as seconds since 1970.
fn time(tag: u8, text: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(text).ok()?;
    let (year, rest) = match tag {
        0x17 => {
            let year: i64 = text.get(..2)?.parse().ok()?;
            (if year < 50 { 2000 + year } else { 1900 + year }, text.get(2..)?)
        }
        0x18 => (text.get(..4)?.parse().ok()?, text.get(4..)?),
        _ => return None,
    };
    let part = |at: usize| rest.get(at..at + 2)?.parse::<i64>().ok();
    let (month, day, hour, minute, second) = (part(0)?, part(2)?, part(4)?, part(6)?, part(8)?);
    Some(crate::host::days_from_civil(year, month, day) * DAY + hour * 3600 + minute * 60 + second)
}

/// A day as `2027-03-09`.
pub fn date(unix: i64) -> String {
    let (year, month, day) = crate::host::civil_from_days(unix.div_euclid(DAY));
    format!("{year:04}-{month:02}-{day:02}")
}

/// What a certificate says about itself: from when to when it holds, and the names it is for.
pub fn read(pem: &str) -> Option<(i64, i64, Vec<String>)> {
    use rustls::pki_types::pem::PemObject;
    let der = rustls::pki_types::CertificateDer::pem_slice_iter(pem.as_bytes()).next()?.ok()?;
    let (_, certificate, _) = element(&der)?;
    let (_, mut tbs, _) = element(certificate)?;
    // [0] version, when it is there
    if tbs.first() == Some(&0xa0) {
        tbs = element(tbs)?.2;
    }
    let (_, _, rest) = element(tbs)?; // serial number
    let (_, _, rest) = element(rest)?; // signature algorithm
    let (_, _, rest) = element(rest)?; // issuer
    let (_, validity, rest) = element(rest)?;
    let (tag, from, until) = element(validity)?;
    let not_before = time(tag, from)?;
    let (tag, until, _) = element(until)?;
    let not_after = time(tag, until)?;
    let (_, _, rest) = element(rest)?; // subject
    let (_, _, mut rest) = element(rest)?; // public key
    let mut names = Vec::new();
    while let Some((tag, content, after)) = element(rest) {
        rest = after;
        if tag != 0xa3 {
            continue;
        }
        let (_, mut extensions, _) = element(content)?;
        while let Some((_, extension, after)) = element(extensions) {
            extensions = after;
            let (_, oid, mut value) = element(extension)?;
            // 2.5.29.17: the names
            if oid != [0x55, 0x1d, 0x11] {
                continue;
            }
            if value.first() == Some(&0x01) {
                value = element(value)?.2;
            }
            let (_, octets, _) = element(value)?;
            let (_, mut list, _) = element(octets)?;
            while let Some((tag, name, after)) = element(list) {
                list = after;
                if tag == 0x82 {
                    names.push(String::from_utf8_lossy(name).to_lowercase());
                }
            }
        }
    }
    Some((not_before, not_after, names))
}

// ---------------------------------------------------------------------------------------------- CAA

/// The CAA records of one name, as `(tag, value)`, asked of Cloudflare's public resolver over HTTPS.
fn caa_of(host: &Arc<dyn Host>, name: &str) -> Result<Vec<(String, String)>, String> {
    let url = format!("https://cloudflare-dns.com/dns-query?name={}&type=CAA", crate::net::encode(name));
    let headers = [("Accept".to_string(), "application/dns-json".to_string())];
    let response = crate::net::Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(10))
        .send("GET", &url, &headers, None)
        .map_err(|e| e.to_string())?;
    if !response.is_success() {
        return Err(format!("HTTP {}", response.status));
    }
    let answer: Value = serde_json::from_slice(&response.body).map_err(|e| e.to_string())?;
    let records = answer["Answer"].as_array().into_iter().flatten().filter(|r| r["type"] == 257);
    Ok(records.filter_map(|r| caa_record(r["data"].as_str()?)).collect())
}

/// `0 issue "letsencrypt.org"`, or the same as bytes (`\# 22 00 05 69 …`).
fn caa_record(data: &str) -> Option<(String, String)> {
    if let Some(hex) = data.strip_prefix("\\#") {
        let digits: String = hex.split_whitespace().skip(1).collect();
        let bytes: Vec<u8> =
            (0..digits.len() / 2).filter_map(|i| u8::from_str_radix(digits.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
        let len = usize::from(*bytes.get(1)?);
        let tag = String::from_utf8_lossy(bytes.get(2..2 + len)?).to_lowercase();
        return Some((tag, String::from_utf8_lossy(bytes.get(2 + len..)?).into_owned()));
    }
    let mut words = data.splitn(3, ' ');
    let (_, tag, value) = (words.next()?, words.next()?, words.next()?);
    Some((tag.to_lowercase(), value.trim().trim_matches('"').to_string()))
}

/// Whether the domain's CAA records let Let's Encrypt make a certificate for `name`: the records of
/// the name itself, else of the nearest name above it that has any. `Err` says what to change.
/// A resolver that cannot be asked stops nothing: Let's Encrypt looks itself, and refuses.
pub fn caa(host: &Arc<dyn Host>, name: &str) -> Result<(), String> {
    let labels: Vec<&str> = name.split('.').collect();
    for at in 0..labels.len().saturating_sub(1) {
        let asked = labels[at..].join(".");
        let Ok(records) = caa_of(host, &asked) else { return Ok(()) };
        if records.is_empty() {
            continue;
        }
        let issuers: Vec<&str> = records
            .iter()
            .filter(|(tag, _)| tag == "issue")
            .map(|(_, value)| value.split(';').next().unwrap_or_default().trim())
            .collect();
        if issuers.is_empty() || issuers.contains(&ISSUER) {
            return Ok(());
        }
        let allowed: Vec<&str> = issuers.into_iter().filter(|i| !i.is_empty()).collect();
        return Err(format!(
            "{asked}'s CAA records (which say who may make certificates for it) let {} make them, and not Let's Encrypt. In a browser: https://dash.cloudflare.com → the domain → DNS → Records → Add record, with Type CAA, Name {asked}, Flags 0, Tag \"Only allow specific hostnames\", CA domain name {ISSUER}, then Save. The daemon tries again within a day; on this server, moi certificate renew tries at once",
            if allowed.is_empty() { "nobody".to_string() } else { format!("only {}", allowed.join(", ")) }
        ));
    }
    Ok(())
}

// ------------------------------------------------------------------------------------- the DNS proof

/// `moi certificate dns present|cleanup <name> <value>`: what `lego` calls for the proof. The TXT
/// record is made, or the ones moi made for the name are removed, with the token moi keeps.
///
/// # Errors
/// No token, no zone for the name, or Cloudflare refused: `lego` stops on it.
pub fn dns_proof(host: &Arc<dyn Host>, loaded: &Loaded, action: &str, name: &str, value: &str) -> Result<(), String> {
    let name = name.trim_end_matches('.').to_lowercase();
    if !name.starts_with("_acme-challenge.") {
        return Err(format!("{name} is not the name of a certificate's proof"));
    }
    let token = crate::cloudflare::token::stored(host.as_ref(), loaded)
        .ok_or_else(|| "there is no Cloudflare API token among moi's secrets".to_string())?;
    let api = Api::new(host, token);
    let zone = api
        .zone(&name)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the Cloudflare API token sees no zone for {name}"))?;
    let mine = |record: &Value| record["type"] == "TXT" && record["comment"] == COMMENT;
    let there = api.dns_records(&zone.id, &name).map_err(|e| e.to_string())?;
    match action {
        "present" => {
            let quoted = format!("\"{value}\"");
            if there.iter().any(|r| mine(r) && (r["content"] == value || r["content"] == quoted.as_str())) {
                return Ok(());
            }
            let record = json!({ "type": "TXT", "name": name, "content": quoted, "ttl": 60, "comment": COMMENT });
            api.create_record(&zone.id, &record).map(|_| ()).map_err(|e| e.to_string())
        }
        "cleanup" => {
            for record in there.iter().filter(|r| mine(r)) {
                if let Some(id) = record["id"].as_str() {
                    api.delete_record(&zone.id, id).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }
        other => Err(format!("`{other}` is not something the proof does (present, cleanup)")),
    }
}

// ------------------------------------------------------------------------------------------- making

fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// moi's own binary, for the script `lego` calls.
fn exe(host: &dyn Host) -> PathBuf {
    host.env("MOI_EXE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("/usr/local/bin/moi"))
}

/// Have `lego` make or renew the certificate for `names` and read what it wrote. `fresh`: nothing
/// it made before is kept. `renew_days`: how long before its end the one there is due; `None`: now.
///
/// # Errors
/// `lego` could not be installed or run, or Let's Encrypt gave nothing: in its last words.
pub fn obtain(cx: &Cx<'_>, names: &[String], fresh: bool, renew_days: Option<i64>) -> Result<Certificate, String> {
    let host = cx.host;
    let dir = dir(cx.loaded);
    let lego = dir.join("lego");
    let made = lego.join("certificates");
    host.create_dir_all(&lego, 0o700).map_err(|e| format!("cannot create {}: {e}", lego.display()))?;
    if fresh {
        // other names than before: the old files would be taken for the certificate asked for
        for file in host.read_dir(&made).unwrap_or_default() {
            let _ = host.remove_file(&made.join(file));
        }
    }
    // the tests' own copy of the same release; a server has the pinned one
    let program = match host.env("MOI_LEGO") {
        Some(program) => PathBuf::from(program),
        None => {
            LEGO.install(host)?;
            LEGO.path()
        }
    };
    let hook = dir.join("dns-proof");
    // what moi said when the proof failed: lego itself only gives its exit code
    let said_by_moi = dir.join("dns-proof.said");
    let _ = host.remove_file(&said_by_moi);
    let paths = &cx.loaded.paths;
    let script = format!(
        "#!/bin/sh\n# Written by moi: lego calls this for a certificate's proof. The Cloudflare token stays with moi.\n{} --config {} --secrets {} certificate dns \"$@\" 2>{said} && exit\ncode=$?\ncat {said} >&2\nexit $code\n",
        sh_quote(&exe(host.as_ref()).to_string_lossy()),
        sh_quote(&paths.config.to_string_lossy()),
        sh_quote(&paths.secrets.to_string_lossy()),
        said = sh_quote(&said_by_moi.to_string_lossy()),
    );
    host.write(&hook, script.as_bytes(), 0o700).map_err(|e| format!("cannot write {}: {e}", hook.display()))?;
    let server = host.env("MOI_ACME_SERVER").unwrap_or_else(|| SERVER.to_string());
    let mut run = Cmd::new(program.to_string_lossy())
        .args(["run", "--accept-tos", "--no-random-sleep", "--key-type", "EC256", "--dns", "exec"])
        .args(["--server", &server, "--path", &lego.to_string_lossy()])
        .env("EXEC_PATH", hook.to_string_lossy())
        .env("EXEC_PROPAGATION_TIMEOUT", "300")
        .env("EXEC_POLLING_INTERVAL", "5")
        .env("MOI_NO_SUDO", "1")
        .timeout(LEGO_TIMEOUT);
    run = match renew_days {
        Some(days) => run.args(["--renew-days", &days.to_string()]),
        None => run.arg("--renew-force"),
    };
    if let Some(email) = account_email(cx) {
        run = run.args(["--email", &email]);
    }
    // the tests' ACME server: its own root, and a wait in place of asking name servers it has none of
    if let Some(root) = host.env("MOI_ACME_CA") {
        run = run.env("LEGO_CA_CERTIFICATES", root);
    }
    if let Some(wait) = host.env("MOI_ACME_WAIT") {
        run = run.args(["--dns.propagation.wait", &wait]);
    }
    if let Some(resolver) = host.env("MOI_ACME_RESOLVERS") {
        run = run.args(["--dns.resolvers", &resolver]);
    }
    for name in names {
        run = run.args(["--domains", name]);
    }
    let out = host.run(&run).map_err(|e| format!("cannot run {}: {e}", program.display()))?;
    let file = |ending: &str| made.join(format!("{}.{ending}", names[0]));
    let chain = host.read_to_string(&file("crt"));
    let key = host.read_to_string(&file("key"));
    let refused = || {
        let said = out.stderr_str().trim().to_string();
        let said = if said.is_empty() { out.stdout_str().trim().to_string() } else { said };
        let proof = host.read_to_string(&said_by_moi).unwrap_or_default();
        let last: Vec<&str> = said.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
        let why = match proof.lines().map(str::trim).find(|line| !line.is_empty()) {
            Some(line) => format!("its proof could not be made: {line}"),
            None => last.join(" | "),
        };
        format!("Let's Encrypt gave no certificate for {}: {why}", names.join(", "))
    };
    // a run that failed gave nothing, whatever an earlier one left in its place
    if out.status != 0 {
        return Err(refused());
    }
    let (Ok(chain), Ok(key)) = (chain, key) else { return Err(refused()) };
    let (_, not_after, covered) =
        read(&chain).ok_or_else(|| format!("{} is not a certificate moi can read", file("crt").display()))?;
    if let Some(missing) = names.iter().find(|name| !covered.contains(name)) {
        return Err(format!("the certificate lego made does not name {missing}"));
    }
    let _ = host.set_mode(&file("key"), 0o600);
    Ok(Certificate { names: covered, chain, key, not_after })
}

/// The address Let's Encrypt knows the account by: the user's, as "Only me" at Cloudflare has it.
fn account_email(cx: &Cx<'_>) -> Option<String> {
    crate::cloudflare::pieces::Pieces::load(cx.db).email.filter(|email| email.contains('@'))
}

/// How a look at the certificate ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing is wanted and nothing is there.
    Nothing,
    /// The one in place is right.
    Stands,
    /// A new one is in place: what was done.
    Made(Vec<String>),
    /// The last name is gone, and the certificate with it.
    Removed(Vec<String>),
}

/// The certificate for `wanted` is in place: made when there is none or the names changed, renewed
/// when it is due, removed with the last name. `force`: now, whatever the dates say.
///
/// # Errors
/// What stands in the way, in words for the user; written down for the screen. A certificate that
/// is in place stays in place.
pub fn ensure(cx: &Cx<'_>, docker: &Docker, wanted: &[String], force: bool) -> Result<Outcome, String> {
    let now = crate::routes::unix(cx.host.as_ref());
    let mut record = kept(cx.db);
    let mut wanted: Vec<String> = wanted.to_vec();
    wanted.sort();
    wanted.dedup();
    if wanted.is_empty() {
        if record.names.is_empty() && record.place.is_none() {
            keep(cx.db, &Kept::default());
            return Ok(Outcome::Nothing);
        }
        return Ok(Outcome::Removed(remove(cx, docker)));
    }
    let fresh = !record.covers(&wanted);
    let due = fresh || now >= record.renew_at();
    // after a try, the next one is half a day later: one that failed (Let's Encrypt counts those),
    // and one that was due and left the certificate as it is (Let's Encrypt may say "not yet")
    let tried_lately =
        record.wanted == wanted && now - record.tried < TRY_AGAIN && (record.problem.is_some() || !fresh);
    if !force && (!due || tried_lately) {
        return match (&record.problem, fresh) {
            (Some(why), true) => Err(why.clone()),
            _ => Ok(Outcome::Stands),
        };
    }
    record.wanted.clone_from(&wanted);
    record.tried = now;
    let made = make(cx, docker, &wanted, (fresh, force), &record);
    match made {
        Ok((certificate, place, lines)) => {
            let (not_before, not_after, _) =
                read(&certificate.chain).unwrap_or((now, certificate.not_after, Vec::new()));
            let unchanged = !fresh && not_after == record.not_after;
            record = Kept {
                names: certificate.names,
                not_before,
                not_after,
                place: Some(place),
                wanted,
                tried: now,
                problem: None,
            };
            keep(cx.db, &record);
            Ok(if unchanged { Outcome::Stands } else { Outcome::Made(lines) })
        }
        Err(why) => {
            record.problem = Some(why.clone());
            keep(cx.db, &record);
            Err(why)
        }
    }
}

fn make(
    cx: &Cx<'_>,
    docker: &Docker,
    wanted: &[String],
    (fresh, force): (bool, bool),
    record: &Kept,
) -> Result<(Certificate, String, Vec<String>), String> {
    let host = cx.host;
    let Some(token) = crate::cloudflare::token::stored(host.as_ref(), cx.loaded) else {
        return Err(format!(
            "a certificate for {} is proved with a record at Cloudflare, made with moi's API token, which is not there: `moi init domain` on this server, at a terminal, asks for it, shows how to make it, and tries it",
            wanted.join(", ")
        ));
    };
    let api = Api::new(host, token);
    for name in wanted {
        if let Ok(Some(why)) = api.lacks_dns(name) {
            return Err(format!(
                "the Cloudflare API token cannot make the record that proves {name} is yours: {why}. `moi init domain` at a terminal shows how to give the token what it lacks"
            ));
        }
        caa(host, name)?;
    }
    // the proxy is opened before Let's Encrypt is asked: a certificate nobody can show is not made
    let opened = crate::routes::open(cx, docker, false)?;
    let task = crate::ui::current()
        .task("getting the certificate from Let's Encrypt")
        .explain("a record at Cloudflare proves the names are yours; Let's Encrypt waits until its servers see it")
        .expect(Duration::from_secs(60));
    let renew_days = (!force).then(|| ((record.not_after - record.renew_at()) / DAY).max(1));
    let obtained = obtain(cx, wanted, fresh, renew_days);
    task.end(obtained.is_ok(), obtained.as_ref().err().map(String::as_str).unwrap_or_default());
    let certificate = obtained?;
    let place = opened.proxy.certificate_put(&certificate).map_err(|e| e.to_string())?;
    if let Some(old) = record.place.as_ref().filter(|old| **old != place) {
        // the routes move to the new one first (Nginx Proxy Manager reads it into nginx then)
        let book = crate::routes::Book::load(cx.db);
        let moved = book
            .names
            .iter()
            .filter(|e| certificate.names.contains(&e.name))
            .map(|entry| opened.proxy.put(&entry.route()).is_ok())
            // every route is put, also after one that could not be: counted, not short-circuited
            .filter(|put| !put)
            .count()
            == 0;
        // a route that could not be moved still uses the old one: it stays, for the next try
        if moved {
            let _ = opened.proxy.certificate_remove(old);
        }
    }
    let why = if fresh {
        format!("the names answered at home with this server changed: {}", wanted.join(", "))
    } else if force {
        "you asked for a new one (`moi certificate renew`)".to_string()
    } else {
        format!("it was due: the one there ends on {}", date(record.not_after))
    };
    let mut change = crate::talk::Change::new(
        crate::talk::Place::Proxy,
        format!("certificate in {} ({})", crate::routes::kind_name(opened.found.kind), opened.found.container),
        why,
    )
    .after(format!(
        "from Let's Encrypt for {}, until {} (proved with a TXT record _acme-challenge at Cloudflare, removed again)",
        certificate.names.join(", "),
        date(certificate.not_after)
    ))
    .undo("none needed: the daemon renews it, and it goes by itself with the last name that needs it");
    if !record.names.is_empty() {
        change = change.before(format!("for {}, until {}", record.names.join(", "), date(record.not_after)));
    }
    crate::talk::changed(host.as_ref(), change);
    Ok((certificate, place, Vec::new()))
}

/// The certificate goes: out of the proxy, then its files. Only what moi made.
pub fn remove(cx: &Cx<'_>, docker: &Docker) -> Vec<String> {
    let record = kept(cx.db);
    let mut lines = Vec::new();
    if record.place.is_some() {
        let place = record.place.clone().unwrap_or_default();
        match crate::routes::open(cx, docker, false)
            .and_then(|opened| opened.proxy.certificate_remove(&place).map_err(|e| e.to_string()))
        {
            Ok(()) => crate::talk::changed(
                cx.host.as_ref(),
                crate::talk::Change::new(
                    crate::talk::Place::Proxy,
                    "certificate from Let's Encrypt",
                    "no name is answered at home with this server any more",
                )
                .before(format!("for {}, until {}", record.names.join(", "), date(record.not_after)))
                .undo("none needed: the daemon asks Let's Encrypt for a new one as soon as a name at home needs it"),
            ),
            Err(why) => {
                lines.push(format!("NOT removed from the proxy: {why}"));
                return lines;
            }
        }
    }
    let made = dir(cx.loaded).join("lego").join("certificates");
    for file in cx.host.read_dir(&made).unwrap_or_default() {
        let _ = cx.host.remove_file(&made.join(file));
    }
    keep(cx.db, &Kept::default());
    lines
}

/// `moi certificate`: what there is, as lines.
pub fn status(db: &Db, now: i64) -> Vec<String> {
    let record = kept(db);
    let mut lines = Vec::new();
    match record.days_left(now) {
        // a public name of this server's, written out: never one to fill in
        None => lines.push(match crate::routes::Book::load(db).names.iter().find(|e| e.public) {
            Some(entry) => format!(
                "no certificate: no name is answered at home with this server's own address (`moi route edit {} --at-home direct` makes {} one that is)",
                entry.name, entry.name
            ),
            None => "no certificate: no name is answered at home with this server's own address, and there is no public name yet (`moi route add` makes one)".to_string(),
        }),
        Some(days) => lines.push(format!(
            "certificate for {}: until {} ({days} days), from Let's Encrypt; the daemon renews it before it ends",
            record.names.join(", "),
            date(record.not_after)
        )),
    }
    let missing: Vec<&String> = record.wanted.iter().filter(|name| !record.names.contains(name)).collect();
    if !missing.is_empty() {
        lines.push(format!(
            "not in it yet (the daemon tries again; `moi certificate renew` tries now): {}",
            missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(why) = &record.problem {
        lines.push(format!("the last try failed, and the certificate there stays: {why}"));
    }
    lines
}
