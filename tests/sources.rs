//! One source for every fact moi reads, and one function that reads it (docs/sources.md): a direct
//! read of a field or a file that has its own reader fails here, and the reader's own fallbacks hold.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};

use cestmoi::config::{self, Paths};
use cestmoi::host::Host;

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// Every file of `src/`, as (its path from the crate, its text).
fn source_files() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    sources(&root.join("src"), &mut found);
    found
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            (path.strip_prefix(root).unwrap().display().to_string(), text)
        })
        .collect()
}

/// A fact with its one reader: `pattern` (in code, not in comments or text) may appear only in `allowed`.
struct Fact {
    what: &'static str,
    pattern: &'static str,
    allowed: &'static [&'static str],
}

/// A line as code: what is between double quotes, and a comment, taken out (a setting's name in a
/// message or a table of keys is not a read of it).
fn code(line: &str) -> String {
    let mut out = String::new();
    let (mut quoted, mut escaped) = (false, false);
    for c in line.chars() {
        if quoted {
            match (escaped, c) {
                (false, '\\') => escaped = true,
                (false, '"') => {
                    quoted = false;
                    out.push('"');
                }
                _ => escaped = false,
            }
        } else {
            if c == '"' {
                quoted = true;
            }
            out.push(c);
        }
    }
    out.split("//").next().unwrap_or_default().to_string()
}

/// Where `fact.pattern` is read outside the files allowed to.
fn strays(files: &[(String, String)], fact: &Fact) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in files {
        if fact.allowed.contains(&path.as_str()) {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            // a pattern with a string in it (a command's words, a path) is looked for as written
            let seen = if fact.pattern.contains('"') {
                !line.trim_start().starts_with("//") && line.contains(fact.pattern)
            } else {
                code(line).contains(fact.pattern)
            };
            if seen {
                found.push(format!("{path}:{}: {} is read without its reader: {}", n + 1, fact.what, line.trim()));
            }
        }
    }
    found
}

/// Each fact a grep can tell: the field (or the command, or the file) only its reader may touch.
const FACTS: &[Fact] = &[
    Fact {
        what: "the Cloudflare API token (cloudflare::token::stored / of)",
        pattern: ".cloudflare.api_token",
        allowed: &["src/cloudflare/token.rs"],
    },
    Fact { what: "moi's login to Beszel (beszel::login)", pattern: ".beszel.password", allowed: &["src/beszel.rs"] },
    Fact { what: "moi's login to Beszel (beszel::login)", pattern: ".beszel.email", allowed: &["src/beszel.rs"] },
    Fact {
        what: "the login to Nginx Proxy Manager (routes::stored_login)",
        pattern: ".npm_password",
        allowed: &["src/routes.rs"],
    },
    Fact { what: "the login to AdGuard Home (house::login)", pattern: ".adguard.password", allowed: &["src/house.rs"] },
    Fact {
        what: "where Uptime Kuma answers (monitors::url)",
        pattern: ".kuma.url",
        // config.rs: the text of the generated example, not a read
        allowed: &["src/monitors.rs", "src/config.rs"],
    },
    Fact {
        what: "whether moi keeps cards in Homepage (config::Homepage::on)",
        pattern: ".homepage.enabled",
        allowed: &["src/config/schema.rs"],
    },
    Fact {
        what: "whether the devbox integration is on (devbox::enabled)",
        pattern: ".devbox.enabled",
        // `moi devbox up` and `down` read and write the owner's own choice, not whether it is on
        allowed: &["src/devbox.rs", "src/cli.rs"],
    },
    Fact { what: "this server's LAN address (lan::look)", pattern: "args([\"route\"])", allowed: &["src/lan.rs"] },
    Fact {
        what: "where Uptime Kuma keeps its database (monitors::inventory::database_in)",
        pattern: "/kuma.db\"",
        allowed: &["src/monitors/inventory.rs"],
    },
    // sweep 3 of QA pass 5: one key per container, which knows Swarm services and tasks (5X, 5E)
    Fact {
        what: "the Swarm service a container is a task of (docker::service_of)",
        pattern: "swarm.service.name\"",
        allowed: &["src/docker.rs"],
    },
    Fact {
        what: "whether a container is a Swarm task (docker::is_task)",
        pattern: "swarm.task.id\"",
        allowed: &["src/docker.rs"],
    },
    // sweep 4 of QA pass 5: one list of what is made again by itself (5L, 5G, 5Y)
    Fact {
        what: "what a walker of the server's files leaves out (deployers::left_out)",
        pattern: "app_data_in_etc(",
        allowed: &["src/deployers.rs"],
    },
    Fact {
        what: "what a walker of the server's files leaves out (deployers::left_out; the backup takes remade alone)",
        pattern: "deployers::remade(",
        allowed: &["src/deployers.rs", "src/backup.rs"],
    },
];

#[test]
fn every_fact_is_read_through_its_one_function() {
    let files = source_files();
    let found: Vec<String> = FACTS.iter().flat_map(|fact| strays(&files, fact)).collect();
    assert!(found.is_empty(), "facts read around their one reader:\n{}", found.join("\n"));
}

#[test]
fn a_read_around_the_reader_is_found() {
    let files = vec![(
        "src/elsewhere.rs".to_string(),
        "fn token(config: &Config) -> Option<Secret> {\n    config.cloudflare.api_token.clone() // the one\n}\n"
            .to_string(),
    )];
    let found = strays(&files, &FACTS[0]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("src/elsewhere.rs:2: the Cloudflare API token"), "{found:?}");
}

const CONFIG: &str = "/etc/moi/moi.toml";

fn paths() -> Paths {
    Paths::new(CONFIG.into(), None)
}

#[test]
fn the_token_is_found_as_a_secret_without_a_cloudflare_line_and_the_line_is_written_where_moi_keeps_it() {
    let host = common::minimal_rw("sources-token");
    common::write_config(&host, "", Some("[secrets]\ncloudflare_api_token = \"FAKE-token\"\n"));
    let loaded = config::load(host.as_ref(), &paths()).unwrap();
    assert!(loaded.config.cloudflare.api_token.is_none());
    let token = cestmoi::cloudflare::token::stored(host.as_ref(), &loaded).expect("the secret by its usual name");
    assert_eq!(token.expose(), "FAKE-token");
    // where moi keeps the token, the file says where it is; the owner's lines stay as they are
    let owners = "[server]\nname = \"atlas\"\n\n[cloudflare]\n# mine\ndomain = \"example.com\"\n";
    host.write(Path::new(CONFIG), owners.as_bytes(), 0o644).unwrap();
    cestmoi::cloudflare::token::kept(host.as_ref(), &paths()).unwrap();
    let text = host.read_to_string(Path::new(CONFIG)).unwrap();
    assert_eq!(text, format!("{owners}api_token = \"secret:cloudflare_api_token\"\n"));
    // once is enough
    cestmoi::cloudflare::token::kept(host.as_ref(), &paths()).unwrap();
    assert_eq!(host.read_to_string(Path::new(CONFIG)).unwrap(), text);
    // a file without the section gets it, with the domain where one is known
    host.write(Path::new(CONFIG), b"[server]\nname = \"atlas\"\n", 0o644).unwrap();
    cestmoi::cloudflare::token::write_section(host.as_ref(), &paths(), Some("example.com")).unwrap();
    assert_eq!(
        host.read_to_string(Path::new(CONFIG)).unwrap(),
        "[server]\nname = \"atlas\"\n\n# Written by moi: the Cloudflare account this server uses (`moi cloudflare status`).\n[cloudflare]\ndomain = \"example.com\"\napi_token = \"secret:cloudflare_api_token\"\n"
    );
    // without the secret, nothing is written: the line would name a secret that is not there
    let bare = common::minimal_rw("sources-token-none");
    common::write_config(&bare, "[server]\nname = \"atlas\"\n", None);
    cestmoi::cloudflare::token::kept(bare.as_ref(), &paths()).unwrap();
    assert_eq!(bare.read_to_string(Path::new(CONFIG)).unwrap(), "[server]\nname = \"atlas\"\n");
}
