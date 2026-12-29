//! `moi devbox`: devbox's host commands through moi's own host, firewall and records (ARCHITECTURE.md §
//! devbox). The machine's Incus and the programs devbox runs are devbox's own fakes
//! (`devbox_core::fake`), put behind a moi fixture host; what is printed is compared with devbox's golden
//! files, copied from its `tests/fixtures/setup/` into `tests/fixtures/expected/devbox/`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::cloudflare;
use crate::fakes::igd;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use cestmoi::cli;
use cestmoi::devbox::{self, DevboxHost};
use cestmoi::host::{Cmd, CmdOutput, Conn, FixtureHost, Host};
use devbox_core::fake::FakeSystem;
use devbox_core::system::{self as dsys, System};

const HEALTH_OK: &str =
    r#"{"v":1,"status":"ok","problems":[],"vm":"running","phase":"idle","checkedAt":1790000000000}"#;
const GATEWAY_STATUS: &str = r#"{"v":1,"version":"3f9c2d1","phase":"idle","vm":"running","idle":{"gatewayIdleMs":240000,"idleMs":0,"limitMs":300000,"vmBusy":["claude on pts/3","node vite"],"vmIdleMs":0},"lastStop":{"at":1789990000000,"reason":"idle","mode":"stateful","ms":4200},"ssh":{"banned":1,"bans":2,"failures":14,"yoursBans":0}}"#;
const VM_FINE: &str = "code_server=active\ndevrexd=active\ncontext_timer=active\ngateway_key=ssh-ed25519 AAAAFAKEGATEWAYUPSTREAMKEY\nhost_key=ssh-ed25519 AAAAFAKEVMHOSTKEY\nagent_claude=yes\nversion_claude=2.1.332 (Claude Code)\nagent_codex=yes\nversion_codex=codex-cli 0.174.0\nagent_opencode=yes\nversion_opencode=1.4.2\nlogin_claude=yes\ngithub=yes\ngit_author=yes\ndocker=yes\nbrowser=yes\nsync=2026-09-21T14:00:00Z\ncontext=2026-09-21T12:00:00Z\ndotfiles_mirror=main main 0 0 0\nagent_rules=yes\ndevbox=devbox 2.0.0\n";
const INCUS: &str = "/var/lib/incus/unix.socket";
const GATEWAY_SSH: &str = "/var/lib/devbox/gateway/ssh";
const KEYS: &str = "/etc/devbox/authorized_keys";
const TRAEFIK_ID: &str = "53d84987f78e5788d4d86806a800f9afdee2b907e9116bc8cc7f7e06c5b6b5d8";
const TRAEFIK_CONTAINER: &str = r#"[{"Id": "53d84987f78e5788d4d86806a800f9afdee2b907e9116bc8cc7f7e06c5b6b5d8", "Name": "/dokploy-traefik", "Config": {"Image": "traefik:v3.6.1", "Labels": {}}, "Mounts": [{"Source": "/etc/dokploy/traefik/dynamic"}], "NetworkSettings": {"Networks": {"dokploy-network": {"IPAddress": "172.18.0.3", "Gateway": "172.18.0.1"}}}}]"#;
const DOKPLOY_NETWORK: &str = r#"[{"Name": "dokploy-network", "Driver": "bridge", "IPAM": {"Config": [{"Subnet": "172.18.0.0/16", "Gateway": "172.18.0.1"}]}}]"#;
const HOMELAB_NETWORK: &str = r#"[{"Name": "homelab", "Driver": "bridge", "IPAM": {"Config": [{"Subnet": "172.19.0.0/16", "Gateway": "172.19.0.1"}]}}]"#;
/// What `moi devbox up` asks when no GitHub token is found, as `devbox up` asks it.
const TOKEN_QUESTION: &str = "\nA GitHub token for the devbox\n\nAt GitHub: make a token for devbox\n  1. Open this page, which fills in the scopes:\n     https://github.com/settings/tokens/new?scopes=repo,workflow,read:org&description=devbox\n  2. Keep the scopes repo, workflow (to push changes to GitHub Actions) and\n     read:org (which gh needs), then click Generate token and copy it.\n  Then:       devbox asks GitHub what the token may do before it keeps it.\n  If not:     devbox says what it lacks; or run `gh auth login --scopes\n              workflow` and then `moi devbox up` again.\n\n  Now:      there is no GitHub token on this server, so the devbox would not\n            clone or sync your repositories, and agents could not open pull\n            requests.\n  Typed:    it is kept in /etc/devbox/github-token (mode 0600), and the\n            devbox clones and syncs your repositories with it.\n  If empty: devbox goes on without one: the devbox clones and syncs nothing.\nGitHub token: (not shown as you type) ";

/// devbox's "Apply?" after its plan, a question with its If yes, If no and Undo.
/// The end of devbox's question on its plan, after the "Now:" line that counts the plan's changes.
const APPLY: &str = "\n  If yes:   each change in it is made, shown as it is done, and summed up at\n            the end.\n  If no:    nothing changes.\n  Undo:     `moi devbox down` takes away what devbox added; nothing of yours\n            goes.\nApply? [y/N] ";

const NO_TOKEN_YET: &str = "there is no Cloudflare API token yet";

/// What `up` asks when moi has no token that can keep the SSH host's DNS record.
fn dns_question(why: &str) -> String {
    cestmoi::devbox::dns_token_question("atlas", "devbox.example.com", why, None).render("", cestmoi::talk::width())
}

/// One of the questions `devbox up` asks before it plans (the user, the dotfiles, the size of a new
/// VM; on a later run one line with what is set): devbox's own, put through moi's host.
fn settling(question: &str) -> bool {
    // devbox's questions of the settings (`1 of 3 · The user in the devbox`, each saying where its value
    // comes from) and its review of them
    question.contains("Where it comes from: ") || question.starts_with("\nSet: ")
}

fn golden(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/devbox").join(name);
    let theirs = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    // as devbox prints it under moi: the commands it names are the one typed here (`render::retyped`)
    devbox_core::render::retyped(&theirs, "moi devbox")
}

fn mine(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/devbox/moi").join(name)
}

/// devbox's connection to its fake Incus, as a moi connection.
#[derive(Debug)]
struct Bridge(Box<dyn dsys::Conn>);

impl Read for Bridge {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for Bridge {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Conn for Bridge {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.0.set_timeout(timeout)
    }
}

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    /// devbox's fake machine: only its programs and its Incus are used; the files are the fixture's.
    machine: Arc<FakeSystem>,
}

fn printed(text: &str) -> Option<dsys::Output> {
    Some(dsys::Output { code: Some(0), stdout: text.as_bytes().to_vec(), ..dsys::Output::default() })
}

fn failed(code: i32) -> Option<dsys::Output> {
    Some(dsys::Output { code: Some(code), ..dsys::Output::default() })
}

/// What programs run inside the VM answer.
fn inside(command: &[String]) -> (i64, String, String) {
    let script = command.get(2).map(String::as_str).unwrap_or_default();
    if script.starts_with("id -u 'dev'") {
        (0, "1000\n1000\n/home/dev\n".to_owned(), String::new())
    } else if script.starts_with("id -u") {
        (1, String::new(), "id: no such user\n".to_owned())
    } else if script.contains("ssh_host_ed25519_key.pub") && !script.contains("code_server=") {
        (0, "ssh-ed25519 AAAAFAKEVMHOSTKEY root@devbox\n".to_owned(), String::new())
    } else if script.contains("echo \"code_server=") {
        (0, VM_FINE.to_owned(), String::new())
    } else {
        (0, "done\n".to_owned(), String::new())
    }
}

/// A hub's public key, as devbox's own tests have it: 32 bytes of 7 as an ed25519 key.
const HUB_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH";

/// Gives the VM a stand-in for devbox's metrics script (after `agent` in devbox's
/// `tests/rust/src/hosts.rs`): it answers as the script does and keeps how it was called, `on` with
/// the key it was given. Everything else in the VM answers as before.
fn metrics_agent(s: &Server) -> Arc<Mutex<Vec<String>>> {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (kept, key) = (Arc::clone(&calls), Mutex::new(None::<String>));
    let program = move |command: &[String]| {
        if !command.get(2).is_some_and(|script| script.starts_with("#!/bin/sh\n# devbox's metrics agent in the VM")) {
            return inside(command);
        }
        let mut key = key.lock().unwrap();
        let said = match command.get(4).map(String::as_str) {
            Some("on") => {
                *key = Some(format!("{} {}", command[5], command[6]));
                kept.lock().unwrap().push(format!("on {} {}", command[5], command[6]));
                format!("version={0}\nbanner=SSH-2.0-beszel_{0}\n", command[7])
            }
            Some("off") => {
                *key = None;
                kept.lock().unwrap().push("off".to_string());
                "removed=yes\n".to_string()
            }
            _ if key.is_none() => "unit=no\ntaken=\n".to_string(),
            _ => {
                let version = devbox_core::metrics::VERSION;
                format!("unit=yes\nactive=active\nversion={version}\nbanner=SSH-2.0-beszel_{version}\ntaken=\n")
            }
        };
        (0, said, String::new())
    };
    s.machine.incus(|incus| incus.inside = Some(Box::new(program)));
    calls
}

/// The atlas server with what devbox's own tests put on theirs (`tests/rust/src/hosts.rs` there,
/// and its stand-in for moi, `tests/compat/moi-consumer`): Incus, Dokploy's Traefik on its network,
/// a release of devbox installed, `dev` running the command with sudo.
#[allow(clippy::too_many_lines)] // one machine, every program it has
fn server(test: &str) -> Server {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch(test)).unwrap(),
    );
    let machine = Arc::new(FakeSystem::new());
    let made = Arc::new(Mutex::new(false));
    for (program, there) in [("useradd", true), ("userdel", false)] {
        let made = Arc::clone(&made);
        machine.program(program, move |_| {
            *made.lock().unwrap() = there;
            printed("")
        });
    }
    machine.program("id", move |command| match command.args.as_slice() {
        [flag, user] if user == "devbox-gateway" && *made.lock().unwrap() => {
            printed(if flag == "-u" { "998\n" } else { "997\n" })
        }
        [_, user] if user == "devbox-gateway" => failed(1),
        _ => printed("0\n"),
    });
    let on = Arc::new(Mutex::new(BTreeSet::<String>::new()));
    machine.program("systemctl", move |command| {
        let args = &command.args;
        let units: Vec<&String> = args.iter().skip(1).filter(|arg| !arg.starts_with('-')).collect();
        let mut on = on.lock().unwrap();
        match args.first().map(String::as_str) {
            Some("enable") => on.extend(units.into_iter().cloned()),
            Some("disable") => units.into_iter().for_each(|unit| {
                on.remove(unit);
            }),
            Some(ask @ ("is-enabled" | "is-active")) => {
                let (yes, no) = if ask == "is-active" { ("active", "inactive") } else { ("enabled", "disabled") };
                let lines: Vec<&str> = units.iter().map(|unit| if on.contains(*unit) { yes } else { no }).collect();
                let all = units.iter().all(|unit| on.contains(*unit));
                return Some(dsys::Output {
                    code: Some(if all { 0 } else { 3 }),
                    stdout: (lines.join("\n") + "\n").into_bytes(),
                    ..dsys::Output::default()
                });
            }
            _ => {}
        }
        printed("")
    });
    // Docker as on devbox's own Dokploy host (its `tests/fixtures/docker/dokploy/`): Dokploy's Traefik
    // container on the bridge network dokploy-network, where devbox finds it
    machine.program("docker", |command| {
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        match args.as_slice() {
            ["ps", "-q", "--no-trunc"] => printed(&format!("{TRAEFIK_ID}\n")),
            ["inspect", id] if *id == TRAEFIK_ID => printed(TRAEFIK_CONTAINER),
            ["network", "inspect", "dokploy-network", "--format", _] => printed("172.18.0.0/16 172.18.0.1\n"),
            ["network", "inspect", "dokploy-network"] => printed(DOKPLOY_NETWORK),
            // the bridge network the fixture server's Traefik is on, which moi names to devbox
            ["network", "inspect", "homelab", "--format", _] => printed("172.19.0.0/16 172.19.0.1\n"),
            ["network", "inspect", "homelab"] => printed(HOMELAB_NETWORK),
            _ => failed(1),
        }
    });
    machine.prints("chown", "");
    machine.program("getent", |command| match command.args.as_slice() {
        [database, name] if database == "group" && name == "devbox-gateway" => printed("devbox-gateway:x:997:\n"),
        _ => printed(&format!("203.0.113.7 {}\n", command.args.last().map(String::as_str).unwrap_or_default())),
    });
    machine.program("sh", |command| {
        let script = command.args.get(1).map(String::as_str).unwrap_or_default();
        if script.starts_with("getent passwd dev") { printed("/home/dev\n") } else { None }
    });
    machine.program("curl", |command| {
        let url = command.args.last().map(String::as_str).unwrap_or_default();
        if url == "-" {
            // DevRex's API, asked at its own name, the address on standard input: somebody can sign in
            let config = String::from_utf8_lossy(command.stdin.as_deref().unwrap_or_default()).into_owned();
            let me = config.contains("/api/v1/me\"") && config.contains("header = \"Host: dev.");
            me.then(|| printed(r#"{"gate":{"is":"out"},"signedIn":false}"#)).flatten()
        } else if url == "https://api.ipify.org" {
            printed("203.0.113.7")
        } else if url.ends_with("/__devbox/health") || url.ends_with("/api/v1/health") {
            printed(HEALTH_OK)
        } else if url.ends_with("/__devbox/status") {
            printed(GATEWAY_STATUS)
        } else if url.ends_with("/releases?per_page=100") {
            // the newest first, as GitHub lists them: the SSH client's, a pre-release, a release
            printed(
                r#"[{"tag_name": "ssh-v0.3.0"}, {"tag_name": "v2.3.0-rc.1", "prerelease": true}, {"tag_name": "v2.0.3"}, {"tag_name": "v2.0.2"}]"#,
            )
        } else {
            None
        }
    });
    // from the internet, port 22 of the public address is the gateway (the router forwards it)
    machine.prints("ssh-keyscan", "203.0.113.7 ssh-ed25519 AAAAFAKEGATEWAYHOSTKEY\n");
    // ssh-keygen -l: the size, a fingerprint made from the key, and its kind; -t makes a key, whose two
    // files are left on the fixture (as devbox's fake machine leaves them on its own)
    let files = fixture.clone();
    machine.program("ssh-keygen", move |command| {
        let after = |flag: &str| command.args.iter().skip_while(|arg| *arg != flag).nth(1).cloned();
        if let (Some(kind), Some(file)) = (after("-t"), after("-f")) {
            let name = file.rsplit('/').next().unwrap().split('_').next().unwrap().to_uppercase();
            let public = format!("ssh-{kind} AAAAFAKEGATEWAY{name}KEY {}\n", after("-C").unwrap_or_default());
            files.create_dir_all(Path::new(&file).parent().unwrap(), 0o755).unwrap();
            files.write(Path::new(&file), b"FAKE private key\n", 0o600).unwrap();
            files.write(Path::new(&format!("{file}.pub")), public.as_bytes(), 0o644).unwrap();
            return printed("");
        }
        let line = String::from_utf8_lossy(command.stdin.as_deref().unwrap_or_default()).into_owned();
        let mut words = line.split_whitespace();
        let (kind, blob) = (words.next()?, words.next()?);
        if !blob.starts_with("AAAA") && !blob.starts_with("FAKE") {
            return Some(dsys::Output { code: Some(255), ..dsys::Output::default() });
        }
        let (bits, name) = match kind {
            "ssh-rsa" if blob.contains("SHORT") => (2048, "RSA"),
            "ssh-rsa" => (4096, "RSA"),
            "ssh-ed25519" => (256, "ED25519"),
            _ => (256, "ECDSA"),
        };
        printed(&format!("{bits} SHA256:{} no comment ({name})\n", blob.trim_start_matches("AAAA")))
    });
    machine.incus(|incus| incus.inside = Some(Box::new(inside)));
    // the programs devbox runs are the fake machine's; a command given a directory arrives as `env -C`
    let programs = machine.clone();
    fixture.set_programs(Arc::new(move |cmd: &Cmd| {
        let (program, args, cwd) = match (cmd.program.as_str(), cmd.args.as_slice()) {
            ("env", [flag, dir, program, rest @ ..]) if flag == "-C" => {
                (program.clone(), rest.to_vec(), Some(PathBuf::from(dir)))
            }
            _ => (cmd.program.clone(), cmd.args.clone(), None),
        };
        let command =
            dsys::Command { program, args, cwd, env: cmd.env.clone(), stdin: cmd.stdin.clone(), timeout: cmd.timeout };
        programs.run(&command).ok().map(|out| CmdOutput {
            status: out.code.unwrap_or(1),
            stdout: out.stdout,
            stderr: out.stderr,
            timed_out: out.timed_out,
        })
    }));
    let incus = machine.clone();
    fixture.set_unix(
        Path::new(INCUS),
        Arc::new(move || Ok(Box::new(Bridge(incus.connect_unix(Path::new(INCUS))?)) as Box<dyn Conn>)),
    );
    fixture.set_env("SUDO_USER", "dev");
    fixture.set_now(UNIX_EPOCH + Duration::from_secs(1_790_000_000));
    let s = Server { host: fixture.clone(), fixture, machine };
    s.write("/home/dev/.ssh/authorized_keys", "ssh-ed25519 FAKEkeyFAKEkeyFAKEkey dev@laptop\n# a comment\n", 0o600);
    // the release of devbox that is installed: older than the library, and `up` leaves it as it is
    s.write("/usr/local/lib/devbox/releases/v2.0.0/devbox", "FAKE devbox binary", 0o755);
    s.write("/usr/local/lib/devbox/releases/v2.0.0/devbox-gateway", "FAKE gateway binary", 0o755);
    s.host.symlink(Path::new("releases/v2.0.0"), Path::new("/usr/local/lib/devbox/current")).unwrap();
    // the release's checksums beside it, as devbox's installer keeps them: `up` sends the devbox
    // only a program that matches them, in the build `uname -m` names
    let sums: String = [("devbox", "FAKE devbox binary"), ("devbox-gateway", "FAKE gateway binary")]
        .iter()
        .map(|(name, content)| format!("{}  {name}-linux-amd64\n", devbox_core::sha256::hex(content.as_bytes())))
        .collect();
    s.write("/usr/local/lib/devbox/releases/v2.0.0/SHA256SUMS", &sums, 0o644);
    s.machine.prints("uname", "x86_64\n");
    s.write("/etc/dokploy/traefik/dynamic/dokploy.yml", "http: {}\n", 0o644);
    // what devbox's own `moi` manager asks when it only looks (doctor): is moi's firewall in force
    s.fixture.add_command("moi firewall status", 0, "");
    s
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
    }

    fn write(&self, path: &str, text: &str, mode: u32) {
        self.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        self.host.write(Path::new(path), text.as_bytes(), mode).unwrap();
    }

    fn read(&self, path: &str) -> String {
        self.host.read_to_string(Path::new(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// What was asked from `from` on, without devbox's questions about the settings.
    fn asked_from(&self, from: usize) -> Vec<String> {
        self.fixture.asked()[from..].iter().filter(|q| !settling(q)).cloned().collect()
    }

    /// Enter to each of the three questions of a first `up` whose domain was given: the user, the
    /// dotfiles, the size of the new VM.
    fn keep_the_settings(&self) {
        for _ in 0..3 {
            self.fixture.answer("");
        }
    }

    fn up(&self) -> (u8, String) {
        self.moi(&["devbox", "up", "--domain", "example.com", "--yes"])
    }
}

#[test]
fn every_system_method_goes_through_the_moi_host() {
    let s = server("devbox-adapter");
    let system = DevboxHost(s.host.as_ref());
    // files with their modes and owners; directories made on the way
    system.write(Path::new("/etc/devbox/new/file.toml"), b"a = 1\n", 0o600).unwrap();
    system.append(Path::new("/etc/devbox/new/file.toml"), b"b = 2\n", 0o600).unwrap();
    assert_eq!(system.read(Path::new("/etc/devbox/new/file.toml")).unwrap(), b"a = 1\nb = 2\n");
    let meta = system.metadata(Path::new("/etc/devbox/new/file.toml")).unwrap();
    assert_eq!((meta.kind, meta.mode, meta.size), (dsys::FileKind::File, 0o600, 12));
    system.set_owner(Path::new("/etc/devbox/new/file.toml"), 65532, 65532).unwrap();
    system.set_mode(Path::new("/etc/devbox/new/file.toml"), 0o640).unwrap();
    let meta = s.host.metadata(Path::new("/etc/devbox/new/file.toml")).unwrap();
    assert_eq!((meta.mode, meta.uid, meta.gid), (0o640, 65532, 65532));
    system.create_dir_all(Path::new("/var/lib/devbox/gateway"), 0o750).unwrap();
    assert_eq!(system.metadata(Path::new("/var/lib/devbox/gateway")).unwrap().kind, dsys::FileKind::Dir);
    assert_eq!(system.read_dir(Path::new("/etc/devbox/new")).unwrap(), ["file.toml"]);
    system.symlink(Path::new("file.toml"), Path::new("/etc/devbox/new/link")).unwrap();
    assert_eq!(system.read_link(Path::new("/etc/devbox/new/link")).unwrap(), Path::new("file.toml"));
    assert!(system.exists(Path::new("/etc/devbox/new/file.toml")));
    system.remove_file(Path::new("/etc/devbox/new/file.toml")).unwrap();
    system.remove_file(Path::new("/etc/devbox/new/file.toml")).unwrap();
    assert!(!system.exists(Path::new("/etc/devbox/new/file.toml")));
    // standard input, which devbox reads as the file /dev/stdin (`devbox ssh keys add -`)
    s.fixture.set_stdin("ssh-ed25519 AAAAFAKE one\n\nsecond line");
    assert_eq!(system.read(Path::new("/dev/stdin")).unwrap(), b"ssh-ed25519 AAAAFAKE one\n\nsecond line\n");
    assert_eq!(system.read(Path::new("/dev/stdin")).unwrap(), b"");
    // commands: arguments, environment, input — and a working directory as `env -C`
    let command = dsys::Command::new("getent", ["hosts", "example.com"])
        .in_dir(Path::new("/opt/services"))
        .env("X", "1")
        .stdin("in")
        .timeout(Duration::from_secs(5));
    let out = system.run(&command).unwrap();
    assert_eq!((out.code, out.text().as_str()), (Some(0), "203.0.113.7 example.com"));
    assert_eq!(s.fixture.commands_run().last().unwrap(), "env -C /opt/services getent hosts example.com");
    assert_eq!(s.fixture.environment_of("env -C /opt/services getent"), [("X".to_string(), "1".to_string())]);
    let ran = s.machine.ran();
    assert_eq!(ran.last().unwrap().cwd.as_deref(), Some(Path::new("/opt/services")));
    // a unix connection: the fake Incus answers through it
    let mut conn = system.connect_unix(Path::new(INCUS)).unwrap();
    conn.write_all(b"GET /1.0 HTTP/1.1\r\nHost: incus\r\n\r\n").unwrap();
    let mut answer = String::new();
    conn.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("\"server_version\":\"6.0.5\""), "{answer}");
    // the clock, the environment, randomness
    assert_eq!(system.now(), UNIX_EPOCH + Duration::from_secs(1_790_000_000));
    assert_eq!(system.env("SUDO_USER").as_deref(), Some("dev"));
    assert_eq!(system.random_bytes(16).unwrap().len(), 16);
    let before = system.monotonic();
    system.sleep(Duration::from_secs(3));
    assert!(system.monotonic() - before >= Duration::from_secs(3));
}

#[test]
fn without_devbox_the_commands_say_how_to_set_it_up() {
    let s = server("devbox-absent");
    let (code, out) = s.moi(&["devbox", "status"]);
    assert_eq!(code, 2);
    assert!(
        out.contains("devbox is not set up on this server (no /etc/devbox/devbox.toml)")
            && out.contains("moi devbox up --domain"),
        "{out}"
    );
    // and nothing of it is anywhere in moi's records
    assert!(!devbox::enabled(
        s.host.as_ref(),
        &cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
            .unwrap()
            .config
    ));
}

#[test]
fn up_status_and_doctor_print_what_devbox_prints() {
    let s = server("devbox-up");
    // this server's address on its network, as devbox's own test host has it: the router line names it
    s.fixture.add_command(
        "ip -4 route get 1.1.1.1",
        0,
        "1.1.1.1 via 192.168.1.1 dev eth0 src 192.168.1.20 uid 0\n    cache\n",
    );
    // the plan: devbox's, with the firewall step in moi's words, and nothing changed
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    common::assert_golden(&mine("plan-atlas.txt"), &plan);
    assert!(plan.contains(" 9. Firewall\n    + moi: allow tcp 2222 from anywhere, tcp 172.19.0.1:8080 from 172.19.0.0/16 in /etc/moi/firewall/rules4.txt (moi's rules file, applied by moi with its rollback)\n"), "{plan}");
    assert!(!s.host.exists(Path::new("/etc/devbox/devbox.toml")));
    // everything but the firewall step is devbox's own golden plan …
    let theirs = golden("plan-fresh.txt");
    // the router's part is steps on both sides: devbox's own (`render::for_owner`, with the address the
    // provider may share in them) and moi's in place of devbox's lines (`render::human`), tried apart
    let steps = |text: &str| -> String {
        let mut kept = String::new();
        let mut in_steps = false;
        for line in text.lines() {
            in_steps = line.starts_with("    On your router: ")
                || line.starts_with("    if the internet address on your router's status page")
                || line.starts_with("    left to you: on your router's ")
                || (in_steps && line.starts_with("      "));
            if !in_steps {
                kept.push_str(line);
                kept.push('\n');
            }
        }
        kept
    };
    let same = |text: &str| -> Vec<String> {
        steps(text)
            .lines()
            .filter(|l| {
                !l.starts_with("    + moi: allow ") && !l.contains("left to you: allow") && !l.contains("changes.")
            })
            .filter(|l| !l.starts_with("      moi does this for you with a Cloudflare API token"))
            // atlas runs in New York and devbox's own test host in UTC: only here does the devbox take the
            // server's zone, a line devbox's golden plan has no cause for
            .filter(|l| !l.contains("the devbox's time zone:") && !l.contains("the new devbox's time zone to"))
            .map(|l| l.replace("firewall: none", "firewall: moi"))
            // the release installed on devbox's own test server is another than the one on atlas
            .map(|l| l.replace("devbox (v1.1.0, as on this server)", "devbox (v2.0.0, as on this server)"))
            // the commands it names are the one the user ran: the same but for the program
            .map(|l| l.replace("moi devbox ", "devbox "))
            .collect()
    };
    // no line under moi says that what moi does is left to the user, or names a command with sudo
    for contradicts in
        ["routing left to you", "left to you: route", "Uptime Kuma push monitor \"Devbox updates\"", "sudo "]
    {
        assert!(!plan.contains(contradicts), "{contradicts}: {plan}");
    }
    let (ours, theirs) = (same(&plan), same(&theirs));
    // … and the routing, which is moi's: the gateway on the proxy's bridge network, no file of devbox's
    let differ: Vec<&str> = ours.iter().filter(|line| !theirs.contains(line)).map(|line| line.trim()).collect();
    assert_eq!(
        differ,
        [
            "ok: root, Incus 6.0.5, routing by moi, firewall: moi",
            "Traefik network: homelab (172.19.0.1; from --traefik-network)",
            "check that it answers at http://172.19.0.1:8080/__devbox/health",
            "moi: https://dev.example.com becomes a public name of moi's, only for you, to http://172.19.0.1:8080, once moi has a Cloudflare API token: `devbox up` at a terminal asks for one",
            "moi: https://code.example.com becomes a public name of moi's, only for you, to http://172.19.0.1:8080, once moi has a Cloudflare API token: `devbox up` at a terminal asks for one",
            "moi's: the DNS records of dev.example.com and code.example.com, their routes, and what stands in front of them",
            "+ moi: an Uptime Kuma push monitor \"Devbox Updates\" (heartbeat interval 26 h), which every update reports to",
        ]
    );

    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    // devbox's own file, with moi as the firewall's manager and the routing left to moi
    let config = s.read("/etc/devbox/devbox.toml");
    common::assert_golden(&mine("devbox.toml"), &config);
    assert!(config.contains("manager = \"moi\"") && config.contains("provider = \"none\""), "{config}");
    assert!(s.machine.incus(|incus| incus.instances.contains_key("devbox")));

    // devbox's own output
    let (code, status) = s.moi(&["devbox", "status", "--json"]);
    assert_eq!(code, 0, "{status}");
    common::assert_golden(&mine("status.json"), &status);
    let (code, status) = s.moi(&["devbox", "status"]);
    assert_eq!(code, 0, "{status}");
    common::assert_golden(&mine("status.txt"), &status);
    // doctor: devbox's golden was made on a host without a firewall manager, where that one check is
    // skipped; here it is moi's and it passes, and the routing is moi's too. Every other check is
    // devbox's golden, byte for byte.
    // the gateway lets the key `up` let in reach the devbox, as a device's client asks it
    s.fixture.add_command_then(
        "/usr/local/lib/devbox/current/devbox-gateway probe-key ...",
        0,
        "{\"accepted\":true}\n",
    );
    let (code, doctor) = s.moi(&["devbox", "doctor", "--json"]);
    assert_eq!(code, 0, "{doctor}");
    common::assert_golden(&mine("doctor.json"), &doctor);
    let checks = |text: &str| -> Vec<serde_json::Value> {
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        // devbox's golden host lets no key in, so it has no check of one
        let moi_s = |c: &serde_json::Value| {
            c["id"] == "firewall"
                || c["id"] == "routing"
                || c["id"].as_str().is_some_and(|id| id.starts_with("ssh-key-"))
        };
        // a time is said in the host's zone: devbox's host is in UTC, atlas in New York, so the same
        // moment reads apart; each is held below
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| !moi_s(c))
            .cloned()
            .map(|mut c| {
                if c["id"] == "sync" || c["id"] == "context" {
                    c["detail"] = "a time".into();
                }
                // the release installed there is another than the one on atlas
                if c["id"] == "vm-devbox" {
                    c["detail"] = "a release".into();
                }
                c
            })
            .collect()
    };
    assert_eq!(checks(&doctor), checks(&golden("doctor-healthy.json")));
    let detail = |text: &str, id: &str| -> String {
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        v["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["detail"].as_str().unwrap().to_string()
    };
    // 14:00 and 12:00 UTC on a day of September, in New York
    assert_eq!((detail(&doctor, "sync").as_str(), detail(&doctor, "context").as_str()), ("10:00 EDT", "08:00 EDT"));
    assert_eq!(detail(&golden("doctor-healthy.json"), "sync"), "14:00 UTC");
    let ours: serde_json::Value = serde_json::from_str(&doctor).unwrap();
    let firewall = ours["checks"].as_array().unwrap().iter().find(|c| c["id"] == "firewall").unwrap();
    assert_eq!(firewall["result"], "ok", "{firewall}");
    // the routing is not devbox's to check: the editor's name is a route of moi's (`moi route test`),
    // which devbox says by itself, from the command `moi devbox up` recorded in ssh-host.json
    let routing = ours["checks"].as_array().unwrap().iter().find(|c| c["id"] == "routing").unwrap();
    assert_eq!(
        (routing["result"].as_str(), routing["detail"].as_str()),
        (Some("skipped"), Some("the route is moi's, which checks it"))
    );
    let (code, text) = s.moi(&["devbox", "doctor"]);
    assert_eq!(code, 0, "{text}");
    common::assert_golden(&mine("doctor.txt"), &text);
    assert!(text.contains("the route is moi's, which checks it") && !text.contains("left to you"), "{text}");
    assert!(status.contains("\n  Routing     moi's route\n") && !status.contains("left to you"), "{status}");
    let recorded: serde_json::Value = serde_json::from_str(&s.read("/etc/devbox/ssh-host.json")).unwrap();
    assert_eq!(recorded["command"], "moi devbox", "{recorded}");

    // again: nothing to do, and nothing asked but what `devbox up` asks too while there is no
    // GitHub token (without echo; nobody answers, so it goes on without)
    let asked = s.fixture.asked().len();
    let (code, again) = s.moi(&["devbox", "up"]);
    assert_eq!(code, 0, "{again}");
    // devbox's part is done; the push monitor this server's Uptime Kuma could not make is moi's to
    // try again, and the one change left
    assert!(again.contains("\n1 change.\n"), "{again}");
    assert_eq!(
        again.lines().filter(|l| l.starts_with("    + ")).collect::<Vec<_>>(),
        [
            "    + moi: an Uptime Kuma push monitor \"Devbox Updates\" (heartbeat interval 26 h), which every update reports to"
        ]
    );
    assert!(again.contains(" 9. Firewall\n    up to date: moi: allow tcp 2222 from anywhere"), "{again}");
    // devbox's review and its "Apply?" are put only to a person at a terminal (`talk::ask_yes_no`):
    // nobody is, so the plan is shown and nothing is applied
    assert_eq!(s.asked_from(asked), [TOKEN_QUESTION.to_string(), dns_question(NO_TOKEN_YET)]);
    assert_eq!(s.fixture.asked_secret(), [TOKEN_QUESTION.to_string(), dns_question(NO_TOKEN_YET)]);
    // the release that was installed is the one in use: `up` does not update it
    assert_eq!(s.host.read_link(Path::new("/usr/local/lib/devbox/current")).unwrap(), Path::new("releases/v2.0.0"));
}

#[test]
fn up_asks_for_a_github_token_without_echo_when_none_is_found_and_keeps_it() {
    let s = server("devbox-github-token");
    // a dry run and --yes ask nothing: the plan says what is missing
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains("    no GitHub token on this server: your repositories are not cloned or kept current. Run moi devbox up on a terminal to be asked for one, or sign in with `gh auth login`\n"), "{plan}");
    assert!(s.fixture.asked().is_empty());

    // asked without echo before the plan, which then stores it and gives it to the VM
    s.keep_the_settings();
    s.fixture.answer("FAKEghpTOKENtyped0123456789");
    s.fixture.answer(""); // the DNS record is the user's to keep
    s.fixture.answer("y");
    let (code, out) = s.moi(&["devbox", "up", "--domain", "example.com"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked_secret(), [TOKEN_QUESTION.to_string(), dns_question(NO_TOKEN_YET)]);
    let apply = &s.asked_from(0)[2];
    assert!(apply.starts_with("\nThe plan above\n  Now:      20 changes are planned, listed above"), "{apply}");
    assert!(apply.ends_with(APPLY), "{apply}");
    // the questions before it are devbox's own: the user, the dotfiles and the size, each with its place
    assert!(s.fixture.asked()[0].starts_with("\n1 of 3 · The user in the devbox\n"), "{:?}", s.fixture.asked()[0]);
    assert!(
        out.contains(
            "+ store the GitHub token you gave in /etc/devbox/github-token (mode 0600), and use it from now on"
        ),
        "{out}"
    );
    assert!(!out.contains("no GitHub token on this server") && !out.contains("FAKEghpTOKENtyped"), "{out}");
    assert_eq!(s.read("/etc/devbox/github-token"), "FAKEghpTOKENtyped0123456789\n");
    assert_eq!(s.host.metadata(Path::new("/etc/devbox/github-token")).unwrap().mode, 0o600);
    // never in moi's records: not in the state, not in the context
    assert!(!s.host.exists(Path::new("/var/lib/moi/state/snapshot/files/etc/devbox/github-token")));
    for file in ["snapshot/devbox/status.json", "volatile/devbox/state.json", "CONTEXT.md"] {
        assert!(!s.read(&format!("/var/lib/moi/state/{file}")).contains("FAKEghpTOKENtyped"), "{file}");
    }
    // found from then on: not asked again
    let asked = s.fixture.asked().len();
    assert_eq!(s.moi(&["devbox", "up"]).0, 0);
    // (nobody answers: devbox's "Apply?" is put only to a person at the terminal)
    assert_eq!(s.asked_from(asked), [dns_question(NO_TOKEN_YET)], "only what is still missing");

    // one in the environment is used as it is, and --yes never asks
    let s = server("devbox-github-token-env");
    s.fixture.set_env("GITHUB_TOKEN", "FAKEghpTOKENfromENV");
    s.keep_the_settings();
    s.fixture.answer("");
    s.fixture.answer("n");
    let (_, out) = s.moi(&["devbox", "up", "--domain", "example.com"]);
    let asked = s.asked_from(0);
    assert_eq!((asked.len(), &asked[0]), (2, &dns_question(NO_TOKEN_YET)), "{out}");
    assert!(asked[1].starts_with("\nThe plan above\n  Now:      ") && asked[1].ends_with(APPLY), "{out}");
    let s = server("devbox-github-token-yes");
    assert_eq!(s.up().0, 0);
    assert!(s.fixture.asked().is_empty());
    assert!(!s.host.exists(Path::new("/etc/devbox/github-token")));
}

#[test]
fn the_dry_run_shows_the_release_install_the_proxy_s_network_and_the_snapshot() {
    use devbox_core::fake::FakeInstance;
    let s = server("devbox-plan-steps");
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    // routing is moi's (`moi route`), and the gateway listens on the bridge network over which the
    // proxy reaches this server: moi names it to devbox
    assert!(plan.contains("    ok: root, Incus 6.0.5, routing by moi, firewall: moi\n"), "{plan}");
    assert!(plan.contains("    Traefik network: homelab (172.19.0.1; from --traefik-network)\n"), "{plan}");
    // the user's own word wins
    let (_, named) =
        s.moi(&["devbox", "up", "--domain", "example.com", "--traefik-network", "dokploy-network", "--dry-run"]);
    assert!(named.contains("    Traefik network: dokploy-network (172.18.0.1; from --traefik-network)\n"), "{named}");

    // devbox not installed on this host: a release is installed first, the newest final one or --release
    for path in ["releases/v2.0.0/devbox", "releases/v2.0.0/devbox-gateway", "current"] {
        s.host.remove_file(&Path::new("/usr/local/lib/devbox").join(path)).unwrap();
    }
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains("\n 2. Release\n    + install devbox v2.0.3: downloaded, checked against its SHA256SUMS (and its build attestations, where gh can), unpacked into /usr/local/lib/devbox/releases/v2.0.3 and made current, with /usr/local/bin/devbox linked to it unless it is there, as install.sh does\n"), "{plan}");
    let (_, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--release", "v2.3.0", "--dry-run"]);
    assert!(plan.contains("    + install devbox v2.3.0: downloaded,"), "{plan}");
    // --no-install: devbox stops and says so
    let (code, refused) = s.moi(&["devbox", "up", "--domain", "example.com", "--no-install", "--dry-run"]);
    assert_eq!(code, 2, "{refused}");
    assert!(refused.contains("and --no-install says not to install it"), "{refused}");
    assert!(!s.host.exists(Path::new("/usr/local/lib/devbox/current")), "a dry run installs nothing");

    // a VM of devbox's with scheduled snapshots: devbox takes none of its own, and the schedule is
    // Incus's and the user's, left as it is
    let s = server("devbox-plan-snapshots");
    s.machine.incus(|incus| {
        incus.instances.insert(
            "devbox".to_owned(),
            FakeInstance::stopped().config("user.devbox", "1").config("snapshots.schedule", "@daily").snapshot(
                "snap0",
                "2026-09-20T03:00:00Z",
                1 << 30,
            ),
        );
    });
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(!plan.contains("devbox-before-up-"), "{plan}");
    assert!(!plan.contains("schedule"), "{plan}");
    assert!(s.machine.incus(|incus| incus.instances["devbox"].snapshots.len() == 1), "a dry run takes none");
    // the flags that skipped the snapshot and kept the schedule are gone, with the ones that took things over
    for flag in ["--no-snapshot", "--keep-snapshot-schedule", "--adopt", "--adopt-dns"] {
        assert!(cli::parse(&["devbox", "up", "--domain", "example.com", flag]).is_err(), "{flag}");
    }
}

#[test]
fn update_asks_first_and_says_how_it_went() {
    let s = server("devbox-update");
    assert_eq!(s.up().0, 0);
    // a release newer than the one in use
    s.machine.program("curl", |command| {
        let url = command.args.last().map(String::as_str).unwrap_or_default();
        if url.ends_with("/releases?per_page=100") {
            printed(r#"[{"tag_name": "v2.3.0"}, {"tag_name": "v2.0.0"}]"#)
        } else if url.ends_with("/__devbox/health") {
            printed(HEALTH_OK)
        } else {
            None
        }
    });
    let (code, out) = s.moi(&["devbox", "update", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("moi:"), "a dry run records nothing: {out}");
    let system = DevboxHost(s.host.as_ref());
    let options = devbox_core::setup::update::UpdateOptions {
        paths: devbox_core::setup::Paths::from_env(&system),
        release: None,
        dry_run: true,
    };
    let theirs = devbox_core::setup::update::update(&system, &options).unwrap();
    // devbox's own report, in the words of the command typed here
    assert_eq!(out, devbox_core::render::retyped(&devbox_core::render::human(&theirs), "moi devbox"));
    assert_eq!(theirs.outcome, devbox_core::setup::update::UpdateOutcome::Planned, "{out}");
    assert!(out.contains("v2.3.0"), "{out}");
    // nobody at the terminal: devbox asks nobody, and nothing changes
    let (code, out) = s.moi(&["devbox", "update"]);
    assert!(code == 0 && out.ends_with("Nothing was changed.\n") && !out.contains("moi:"), "{out}");
    assert!(s.fixture.asked().is_empty(), "{:?}", s.fixture.asked());
    // a no: nothing changes, nothing is recorded
    s.fixture.answer("n");
    let (code, out) = s.moi(&["devbox", "update"]);
    assert!(code == 0 && out.ends_with("Nothing was changed.\n") && !out.contains("moi:"), "{out}");
    assert!(s.fixture.asked().iter().any(|q| q.contains("Update devbox?")), "{:?}", s.fixture.asked());
    assert_eq!(s.host.read_link(Path::new("/usr/local/lib/devbox/current")).unwrap(), Path::new("releases/v2.0.0"));
}

/// devbox's rules as devbox writes them (`devbox_core::setup::files::iptables_line`): the gateway's SSH
/// port from anywhere, its HTTP port from Traefik's network to the host's address on it.
const MARKER: &str = "# devbox: the gateway's ports, kept by `moi devbox up`";
const RULES: &str = "-A INPUT -p tcp -m tcp --dport 2222 -m comment --comment \"devbox: gateway\" -j ACCEPT\n-A INPUT -s 172.19.0.0/16 -d 172.19.0.1/32 -p tcp -m tcp --dport 8080 -m comment --comment \"devbox: gateway\" -j ACCEPT";

fn rule() -> devbox_core::firewall::Rule {
    use devbox_core::firewall::{Allow, Rule};
    Rule::new(vec![
        Allow::anywhere(2222),
        Allow { source: Some("172.19.0.0/16".into()), address: Some("172.19.0.1".into()), port: 8080 },
    ])
}

fn firewall_commands(s: &Server) -> Vec<String> {
    s.fixture
        .commands_run()
        .into_iter()
        .filter(|c| c.contains("tables-restore") || c.starts_with("systemd-run"))
        .collect()
}

#[test]
fn the_rules_are_marked_lines_in_mois_rules_file_applied_by_moi() {
    let s = server("devbox-firewall");
    let before = s.read("/etc/moi/firewall/rules4.txt");
    assert_eq!(s.up().0, 0);
    // in front of the first INPUT rule, so that they are reached before the chain's DROP
    let after = s.read("/etc/moi/firewall/rules4.txt");
    assert_eq!(after, format!("{MARKER}\n{RULES}\n{before}"));
    // each line is the one devbox writes itself
    for allow in &rule().allow {
        assert!(after.contains(&devbox_core::setup::files::iptables_line(allow)), "{after}");
    }
    // applied the way `moi firewall apply` applies: one transaction per family, the old rules saved
    let applied = firewall_commands(&s);
    assert_eq!(applied.iter().filter(|c| c.starts_with("iptables-restore --noflush")).count(), 1, "{applied:?}");
    assert!(
        s.host.read_dir(Path::new("/var/lib/moi/archive/firewall")).unwrap().iter().any(|f| f.ends_with(".v4.rules"))
    );
    assert_eq!(s.moi(&["firewall", "status"]).0, 0, "moi's own view: in sync");
    // the only firewall commands are moi's own apply: devbox ran none (no ufw, no nft, no `moi firewall apply`)
    let own: Vec<String> = s
        .fixture
        .commands_run()
        .into_iter()
        .filter(|c| {
            c.starts_with("moi firewall apply")
                || c.starts_with("ufw allow")
                || c.starts_with("ufw delete")
                || c.starts_with("ufw route")
                || c.starts_with("nft -f")
                || c.starts_with("nft delete")
        })
        .collect();
    assert!(own.is_empty(), "{own:?}");

    // again: a no-op
    let commands = s.fixture.commands_run().len();
    assert_eq!(s.moi(&["devbox", "up", "--yes"]).0, 0);
    assert!(firewall_commands(&s).len() == applied.len() && s.read("/etc/moi/firewall/rules4.txt") == after);
    assert!(s.fixture.commands_run()[commands..].iter().all(|c| !c.contains("restore")));

    // other ports: the rules are replaced in place, not added twice
    let mut other = rule();
    other.allow[0].port = 2200;
    let moved = devbox::rules_with(&after, Some(&other));
    assert_eq!(moved.matches(MARKER).count(), 1);
    assert!(moved.contains("--dport 2200 ") && !moved.contains("--dport 2222 "), "{moved}");
    // rules a standalone `devbox` left without the marker line are found by devbox's comment and replaced
    let unmarked = before.replace("-A INPUT -i lo", &format!("{RULES}\n-A INPUT -i lo"));
    assert_eq!(devbox::rules_with(&unmarked, Some(&rule())), after);
    assert_eq!(devbox::rules_with(&after, None), before);
}

#[test]
fn other_ports_reach_the_rule_and_the_router_step_and_the_old_port_goes() {
    let s = server("devbox-ports");
    let before = s.read("/etc/moi/firewall/rules4.txt");
    assert_eq!(s.up().0, 0);
    assert!(s.read("/etc/moi/firewall/rules4.txt").contains("--dport 2222 "));
    let other = ["devbox", "up", "--ssh-port", "2200", "--http-port", "8081"];
    let (code, plan) = s.moi(&[&other[..], &["--dry-run"]].concat());
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains("    + moi: allow tcp 2200 from anywhere, tcp 172.19.0.1:8081 from 172.19.0.0/16 in /etc/moi/firewall/rules4.txt (moi's rules file, applied by moi with its rollback)\n"), "{plan}");
    assert!(plan.contains("    left to you: on your router's port forwarding page, forward TCP port 22 (external) to this server's port 2200 (`hostname -I` on the server shows its address)\n"), "{plan}");
    let (code, out) = s.moi(&[&other[..], &["--yes"]].concat());
    assert_eq!(code, 0, "{out}");
    let rules = s.read("/etc/moi/firewall/rules4.txt");
    assert_eq!(
        rules,
        format!(
            "{MARKER}\n{}\n{before}",
            RULES.replace("--dport 2222 ", "--dport 2200 ").replace("--dport 8080 ", "--dport 8081 ")
        )
    );
    assert_eq!(s.moi(&["firewall", "status"]).0, 0, "in force, not only in the file");
    // the ports stay when they are not named again
    assert_eq!(s.moi(&["devbox", "up", "--yes"]).0, 0);
    assert_eq!(s.read("/etc/moi/firewall/rules4.txt"), rules);
}

#[test]
fn a_metrics_key_reaches_devbox_and_an_up_without_the_flag_keeps_the_agent() {
    let s = server("devbox-metrics-key");
    let calls = metrics_agent(&s);
    // without either flag devbox is told "as it is": nothing about metrics is asked of the VM or written
    assert_eq!(s.up().0, 0);
    assert!(!s.read(devbox::CONFIG).contains("[metrics]"));
    let (code, out) = s.moi(&["devbox", "up", "--metrics-key", &format!("{HUB_KEY} hub@beszel"), "--yes"]);
    assert_eq!(code, 0, "{out}");
    // devbox checked the key, dropped its comment, wrote it down and installed the agent for it
    assert!(
        s.read(devbox::CONFIG).contains(&format!("[metrics]\nkey = \"{HUB_KEY}\"\n")),
        "{}",
        s.read(devbox::CONFIG)
    );
    assert_eq!(*calls.lock().unwrap(), [format!("on {HUB_KEY}")], "{out}");
    assert_eq!(devbox_core::metrics::configured(&DevboxHost(s.host.as_ref()), &paths(&s)).as_deref(), Some(HUB_KEY));
    // an `up` for something else, and the unattended one, keep it: no flag is "as it is", never "off"
    for again in [&["devbox", "up", "--yes"][..], &["devbox", "up", "--yes", "--keep-asleep"]] {
        let (code, out) = s.moi(again);
        assert_eq!(code, 0, "{out}");
    }
    assert!(s.read(devbox::CONFIG).contains(&format!("key = \"{HUB_KEY}\"")));
    assert!(!calls.lock().unwrap().contains(&"off".to_string()), "{calls:?}");
    // devbox refuses what is not one ed25519 public key, and changes nothing
    let (code, out) = s.moi(&["devbox", "up", "--metrics-key", "not a key", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(s.read(devbox::CONFIG).contains(&format!("key = \"{HUB_KEY}\"")));
}

#[test]
fn no_metrics_reaches_devbox_and_the_agent_and_its_key_go() {
    let s = server("devbox-no-metrics");
    let calls = metrics_agent(&s);
    assert_eq!(s.up().0, 0);
    assert_eq!(s.moi(&["devbox", "up", "--metrics-key", HUB_KEY, "--yes"]).0, 0);
    let (code, out) = s.moi(&["devbox", "up", "--no-metrics", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!s.read(devbox::CONFIG).contains("[metrics]"), "{}", s.read(devbox::CONFIG));
    assert_eq!(calls.lock().unwrap().last().map(String::as_str), Some("off"), "{out}");
    assert_eq!(devbox_core::metrics::configured(&DevboxHost(s.host.as_ref()), &paths(&s)), None);
    // on and off at once is nothing moi passes on
    let both = cli::parse(&["devbox", "up", "--metrics-key", HUB_KEY, "--no-metrics"]);
    assert!(both.is_err(), "the two flags exclude each other");
}

/// A gateway that listens where `devbox.toml` says and reports `problems` as its health.
fn gateway_says(s: &Server, problems: &[&str]) {
    gateway_says_of(s, "running", problems);
}

/// The same, for a VM that is `running` or `stopped`.
fn gateway_says_of(s: &Server, vm: &str, problems: &[&str]) {
    gateway_answers(s, vm, problems, None);
}

/// The gateway's `/__devbox/health` (`vm`, `problems`) and, when given, its `/__devbox/status`; a
/// 404 without one.
fn gateway_answers(s: &Server, vm: &str, problems: &[&str], status: Option<serde_json::Value>) {
    let health = if problems.is_empty() { "ok" } else { "problem" };
    let body = serde_json::json!({ "v": 1, "status": health, "problems": problems, "vm": vm, "phase": "idle", "checkedAt": 1_790_000_000_000_u64 }).to_string();
    let status = status.map(|status| status.to_string());
    // devbox asks the same gateway with curl (its "now" line, its status): the same answers
    let (theirs, health) = (status.clone(), body.clone());
    s.machine.program("curl", move |command| {
        let url = command.args.last().map(String::as_str).unwrap_or_default();
        if url.ends_with("/__devbox/health") {
            printed(&health)
        } else if url.contains("/__devbox/status") {
            match &theirs {
                Some(status) => printed(status),
                None => failed(22),
            }
        } else {
            None
        }
    });
    s.fixture.set_http_at(
        "172.19.0.1:8080",
        Arc::new(move |_, request| {
            let reply = |code: &str, body: &str| {
                format!(
                    "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .into_bytes()
            };
            if request.starts_with(b"GET /__devbox/status ") {
                return match &status {
                    Some(status) => reply("200 OK", status),
                    None => reply("404 Not Found", "{}"),
                };
            }
            assert!(request.starts_with(b"GET /__devbox/health "), "{}", String::from_utf8_lossy(request));
            // unhealthy is not 200 for a monitor: what is wrong is in the body all the same
            reply(if body.contains("\"ok\"") { "200 OK" } else { "503 Service Unavailable" }, &body)
        }),
    );
}

/// The screen's devbox line is one line: how the devbox is, what keeps it awake and when it sleeps,
/// and nothing of what devbox adds to explain it.
#[test]
fn devboxs_line_is_short_on_the_screen_whatever_it_says() {
    for (line, short) in [
        (
            "awake, nothing: it sleeps at 21:40 EST (in 8m): 10 minutes after its wake, unless you type, an agent works or a program runs; last activity 21:30 EST, the gateway started (kept awake at 21:32 EST: typing in a terminal)",
            "awake, idle: sleeps at 21:40 EST (in 8m)",
        ),
        (
            "awake, running: claude on pts/3 (it said it works, 2m ago), cargo build; it sleeps 5m after that stops; waiting for you, which does not keep it awake: codex on pts/1 since 21:00 EST",
            "awake, running: claude on pts/3 and 1 more; sleeps 5m after it",
        ),
        ("awake, running: node vite", "awake, running: node vite"),
        (
            "awake, nothing runs; sleeping is turned off; waiting for you, which does not keep it awake: codex on pts/1",
            "awake, nothing runs; sleeping is turned off",
        ),
        ("awake, nothing runs; sleeps in about 5m; last activity 21:30 EST", "awake, nothing runs; sleeps in about 5m"),
        (
            "awake, ✗ the devbox has not said for 3m whether anything runs; it stays awake until it does",
            "awake: it has not said for 3m whether anything runs",
        ),
        ("awake (kept awake at 21:34 EST: typing in a terminal)", "awake"),
        ("awake", "awake"),
        (
            "warning: goes to sleep in 42s (idle 5m) unless you do something: a key in any terminal or the editor keeps it awake",
            "awake, goes to sleep in 42s",
        ),
        (
            "warning: goes to sleep now (idle 5m) unless you do something: a key in any terminal or the editor keeps it awake",
            "awake, goes to sleep now",
        ),
        ("going to sleep now: saving its memory, 40s of about 1m 30s; this can't be stopped", "going to sleep now"),
        ("asleep since 22:14 UTC, its memory saved", "asleep since 22:14 UTC"),
        ("waking", "waking"),
    ] {
        let said = cestmoi::devbox::brief(line);
        assert_eq!(said.as_deref(), Some(short), "{line}");
    }
    assert_eq!(cestmoi::devbox::brief("the gateway does not answer: `moi devbox status` says how it is"), None);
}

#[test]
fn the_screen_says_in_one_line_why_the_devbox_is_awake_and_whom_its_ssh_banned() {
    use cestmoi::screen::{self, State};
    let s = server("devbox-screen-why");
    assert_eq!(s.up().0, 0);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let look = || {
        s.fixture.advance(std::time::Duration::from_secs(61));
        screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker)
    };
    let line = |facts: &screen::Facts| {
        let devbox = facts.services.iter().find(|service| service.name == "devbox").unwrap();
        (devbox.state, devbox.says.clone())
    };
    // awake, nothing runs: the minutes until it sleeps, and what last kept it up
    let now_ms = cestmoi::host::unix_seconds(s.host.now()) * 1000;
    let awake = serde_json::json!({
        "v": 1, "state": "awake",
        "idle": { "idleMs": 120_000, "limitMs": 900_000, "sleepsAt": now_ms + 780_000,
                  "lastActivity": { "at": now_ms - 120_000, "kind": "ssh-vm", "detail": "typing in a terminal of the devbox (laptop)" } },
        "ssh": { "banned": 0, "bannedAddresses": [], "bans": 0, "failures": 0 }
    });
    // the screen has the short of devbox's own line, the one `moi devbox status --why` begins with;
    // `moi status` says all of it
    let now = || -> String {
        let (code, why) = s.moi(&["devbox", "status", "--why", "--json"]);
        assert_eq!(code, 0, "{why}");
        serde_json::from_str::<serde_json::Value>(&why).unwrap()["now"].as_str().unwrap().to_string()
    };
    gateway_answers(&s, "running", &[], Some(awake.clone()));
    let facts = look();
    let said = now();
    let clock = cestmoi::daemon::zone::load(s.host.as_ref()).clock(now_ms / 1000 + 780);
    assert_eq!(line(&facts), (State::Good, format!("awake, idle: sleeps at {clock} (in 13m)")));
    assert!(
        said.starts_with("awake, ")
            && said.contains("in 13m")
            && said.contains("typing in a terminal of the devbox (laptop)"),
        "{said}"
    );
    let (_, status) = s.moi(&["status"]);
    assert!(status.contains(&format!("\ndevbox: {said}\n")), "{status}");
    let (_, json) = s.moi(&["status", "--json"]);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["devbox_now"], said.as_str());
    // the VM's own disk, in devbox's words, with what to do once it is nearly full
    let mut full = awake.clone();
    full["vmDisk"] = serde_json::json!({ "total": 62_277_025_792_u64, "free": 514_850_816_u64 });
    gateway_answers(&s, "running", &[], Some(full));
    let (_, status) = s.moi(&["status"]);
    assert!(
        status.contains("\ndevbox: its VM's disk ")
            && status.contains("(100%)")
            && status.contains("`devbox clean` in the devbox"),
        "{status}"
    );
    gateway_answers(&s, "running", &[], Some(awake.clone()));

    // something runs in the VM: that is why
    let mut busy = awake.clone();
    busy["idle"]["vmBusy"] = serde_json::json!(["cargo build"]);
    gateway_answers(&s, "running", &[], Some(busy));
    let facts = look();
    let said = now();
    assert_eq!(line(&facts).1, "awake, running: cargo build; sleeps 15m after it");
    assert!(said.contains("cargo build"), "{said}");

    // a banned address is a problem, with the command that lifts the ban
    let mut banned = awake.clone();
    banned["ssh"]["bannedAddresses"] = serde_json::json!([
        { "address": "198.51.100.7", "until": now_ms + 600_000, "after": "5 logins that failed: not a key of the devbox", "house": false }
    ]);
    gateway_answers(&s, "running", &[], Some(banned));
    let facts = look();
    // the line says how the devbox is, and counts the problem, which is a line of its own
    let (state, says) = line(&facts);
    assert!(state == State::Good && says.ends_with("; 1 problem below"), "{says}");
    let ban = facts.problems.iter().find(|p| p.command.starts_with("moi devbox ssh unban")).unwrap();
    assert_eq!(ban.command, "moi devbox ssh unban 198.51.100.7");
    assert!(ban.what.starts_with("devbox's SSH has banned 198.51.100.7 until "), "{}", ban.what);

    // asleep: since when, as the gateway put it to sleep
    s.machine.incus(|incus| incus.instances.values_mut().for_each(|instance| instance.status = "Stopped".to_string()));
    let stopped = now_ms - 3_600_000;
    gateway_answers(
        &s,
        "stopped",
        &[],
        Some(serde_json::json!({ "v": 1, "state": "asleep", "lastStop": { "at": stopped, "by": "idle" } })),
    );
    // devbox says the time in the server's own zone: the hour as the server's clock has it
    let zone = cestmoi::daemon::zone::load(s.host.as_ref());
    let local = zone.to_local(stopped / 1000).rem_euclid(86_400);
    let since = format!("{:02}:{:02}", local / 3600, local % 3600 / 60);
    let facts = look();
    assert_eq!(line(&facts).0, State::Resting);
    assert!(line(&facts).1.starts_with(&format!("asleep since {since} ")), "{:?}", line(&facts));
    assert_eq!(now(), format!("{}, its memory saved", line(&facts).1));

    // the gateway's own word for the VM is another (it did not see the memory saved): Incus says it
    // sleeps, and the time is the gateway's record of the stop, as `moi devbox status` reads it
    let clock = zone.clock(stopped / 1000);
    gateway_answers(
        &s,
        "stopped",
        &[],
        Some(serde_json::json!({ "v": 1, "state": "stopped", "lastStop": { "at": stopped, "by": "idle" } })),
    );
    assert_eq!(line(&look()), (State::Resting, format!("asleep since {clock}")));
    // a gateway that gives no status just now: the time it last gave
    gateway_answers(&s, "stopped", &[], None);
    assert_eq!(line(&look()), (State::Resting, format!("asleep since {clock}")));
}

#[test]
fn a_strangers_ssh_ban_is_no_problem_anywhere_and_the_owners_is_one_with_its_unban() {
    // a scanner's ban (`yours: false`) is no ✗ and is not counted in "I need you"
    use cestmoi::screen::{self, State};
    let s = server("devbox-screen-bans");
    assert_eq!(s.up().0, 0);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let look = || {
        s.fixture.advance(std::time::Duration::from_secs(61));
        screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker)
    };
    let line = |facts: &screen::Facts| {
        let devbox = facts.services.iter().find(|service| service.name == "devbox").unwrap();
        (devbox.state, devbox.says.clone())
    };
    let now_ms = cestmoi::host::unix_seconds(s.host.now()) * 1000;
    let answer = |bans: serde_json::Value| {
        serde_json::json!({
            "v": 1, "state": "awake",
            "idle": { "idleMs": 120_000, "limitMs": 900_000, "sleepsAt": now_ms + 780_000,
                      "lastActivity": { "at": now_ms - 120_000, "kind": "ssh-vm", "detail": "typing in a terminal of the devbox (laptop)" } },
            "ssh": { "banned": bans.as_array().unwrap().len(), "bannedAddresses": bans, "bans": 1, "failures": 5 }
        })
    };
    gateway_answers(&s, "running", &[], Some(answer(serde_json::json!([]))));
    let before = look();

    // a stranger's ban: the line, the problems and the headline stay as they were
    let stranger = serde_json::json!({ "address": "203.0.113.45", "until": now_ms + 600_000,
        "after": "5 connections that offered no key", "house": false, "yours": false });
    gateway_answers(&s, "running", &[], Some(answer(serde_json::json!([stranger]))));
    let facts = look();
    assert_eq!(line(&facts), line(&before));
    assert_eq!(facts.problems.len(), before.problems.len(), "{:?}", facts.problems);
    assert!(!facts.problems.iter().any(|p| p.what.contains("203.0.113.45")), "{:?}", facts.problems);
    // nor in `moi status`, nor in CONTEXT.md
    let (_, status) = s.moi(&["status"]);
    assert!(!status.contains("203.0.113.45") && !status.contains("banned"), "{status}");
    assert_eq!(s.moi(&["snapshot"]).0, 0);
    let context = s.read("/var/lib/moi/state/CONTEXT.md");
    assert!(!context.contains("203.0.113.45") && !context.contains("banned"), "{context}");

    // the user's own address: a problem, counted on the line, with the command that lifts the ban
    let yours = serde_json::json!({ "address": "198.51.100.23", "until": now_ms + 600_000,
        "after": "5 logins that failed: not a key of the devbox", "house": false, "yours": true });
    gateway_answers(&s, "running", &[], Some(answer(serde_json::json!([stranger, yours]))));
    let facts = look();
    let (shows, says) = line(&facts);
    assert!(shows == State::Good && says.ends_with("; 1 problem below"), "{says}");
    assert_eq!(facts.problems.len(), before.problems.len() + 1, "{:?}", facts.problems);
    let bans: Vec<_> = facts.problems.iter().filter(|p| p.command.starts_with("moi devbox ssh unban")).collect();
    assert_eq!(bans.len(), 1, "{bans:?}");
    assert_eq!(bans[0].command, "moi devbox ssh unban 198.51.100.23");
    assert!(bans[0].what.starts_with("devbox's SSH has banned 198.51.100.23 until "), "{}", bans[0].what);
    // and the headline counts it
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    cestmoi::screen::write(&s.host, &loaded.config, &paths.config, &state, &loaded.masker, true).unwrap();
    let (code, shown) = s.moi(&[]);
    assert_eq!(code, 0, "{shown}");
    assert!(shown.contains("✗ devbox's SSH has banned 198.51.100.23") && !shown.contains("203.0.113.45"), "{shown}");
}

/// A change that moi's record and devbox's both hold is one change: `moi log` shows it once, as
/// moi's, and the entries of the two records together are newest first.
#[test]
fn a_change_both_records_hold_is_shown_once_and_the_log_is_newest_first() {
    use cestmoi::talk::{Change, Kept, Place};
    let s = server("devbox-log-once");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let db = cestmoi::state::StateDir::new("/var/lib/moi").open_db(s.host.as_ref()).unwrap();
    let now = s.host.now();
    let change = |what: &str, by: &str| Change {
        by: by.to_string(),
        ..Change::new(Place::Kuma, what, "the monitor reports at once").before("retries 1").after("retries 0")
    };
    let at = |ago: u64| now - Duration::from_secs(ago);
    // moi made it inside `moi devbox up`: kept by moi, and two seconds later by devbox
    cestmoi::talk::store(&db, at(600), &[change("the monitor Devbox Record", "moi devbox up")]).unwrap();
    // an earlier change that only moi holds
    cestmoi::talk::store(&db, at(3_600), &[change("the monitor Earlier", "moi monitors sync")]).unwrap();
    let kept = |ago: u64, what: &str| {
        serde_json::to_string(&Kept { time: cestmoi::host::format_rfc3339(at(ago)), change: change(what, "devbox up") })
            .unwrap()
    };
    // devbox's file: the same change, and one of its own between moi's two
    let file = format!("{}\n{}\n", kept(1_800, "the monitor Between"), kept(598, "the monitor Devbox Record"));
    s.write("/var/lib/devbox/changes.jsonl", &file, 0o600);
    let (code, log) = s.moi(&["log", "the monitor"]);
    assert_eq!(code, 0, "{log}");
    assert_eq!(log.matches("changed the monitor Devbox Record").count(), 1, "{log}");
    assert!(log.contains("moi devbox up changed the monitor Devbox Record"), "moi's own is the one shown: {log}");
    let order: Vec<usize> = ["the monitor Devbox Record", "the monitor Between", "the monitor Earlier"]
        .iter()
        .map(|what| log.find(&format!("changed {what}")).expect(what))
        .collect();
    assert!(order.is_sorted(), "newest first: {log}");
    let (_, json) = s.moi(&["log", "the monitor", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["devbox_changes"].as_array().map(Vec::len), Some(1), "{json}");
}

#[test]
fn devboxs_own_update_is_recorded_by_the_daily_job_and_its_sleeps_warning_is_a_problem_on_the_screen() {
    use cestmoi::screen;
    let s = server("devbox-daily");
    assert_eq!(s.up().0, 0);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded.clone()).unwrap();
    let daily = |daemon: &mut cestmoi::daemon::Daemon| -> String {
        let next = daemon.jobs().iter().find(|j| j.name == "daily").unwrap().next;
        s.fixture.set_now(UNIX_EPOCH + Duration::from_secs(u64::try_from(next).unwrap()));
        let ran = daemon.tick().unwrap();
        ran.into_iter().find(|(name, _)| name == "daily").expect("the daily job ran").1.message
    };
    // the first look: no update of devbox's yet, and a day without many sleeps
    let first = daily(&mut daemon);
    assert!(!first.contains("devbox"), "{first}");
    let facts = screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
    assert!(!facts.problems.iter().any(|p| p.what.contains("sleeps")), "{:?}", facts.problems);

    // devbox's daily update, by its own timer: devbox keeps it in its own file
    let now = cestmoi::host::unix_seconds(s.host.now());
    let at = cestmoi::host::format_rfc3339(UNIX_EPOCH + Duration::from_secs(u64::try_from(now + 3_600).unwrap()));
    let change =
        devbox_core::kept::update(Some("v1.2.0"), "v1.3.0", "devbox's daily update found a newer release", "devbox");
    let line = serde_json::to_string(&devbox_core::talk::Kept {
        time: at,
        change: devbox_core::talk::Change { by: "devbox update".into(), ..change },
    })
    .unwrap();
    s.write("/var/lib/devbox/changes.jsonl", &format!("{line}\n"), 0o600);
    // and a day of sleeps, each writing the VM's 5 GiB of memory: past what devbox thinks a disk should take
    // within the day before the next daily look
    let next = daemon.jobs().iter().find(|j| j.name == "daily").unwrap().next;
    let ms = (next - 60) * 1000;
    let slept: Vec<serde_json::Value> = (0..24)
        .map(|n| serde_json::json!({ "at": ms - n * 3_000_000, "kind": "slept", "text": "idle for 5 min" }))
        .collect();
    s.write("/var/lib/devbox/gateway/decisions.json", &serde_json::to_string(&slept).unwrap(), 0o644);

    let second = daily(&mut daemon);
    assert!(second.contains("; devbox updated from v1.2.0 to v1.3.0"), "{second}");
    // one log, read from both files: devbox's change is shown as devbox's, and not copied into moi's
    let (code, log) = s.moi(&["log", "release"]);
    assert_eq!(code, 0, "{log}");
    // an update reads as one, with its release notes
    assert!(log.contains("  devbox updated from v1.2.0 to v1.3.0 (https://github.com/"), "{log}");
    assert!(log.contains("devbox update changed devbox's release (This server)"), "{log}");
    assert!(log.contains("v1.2.0 → v1.3.0"), "{log}");
    // its undo is the command typed here, never a bare `devbox`
    assert!(log.contains("`moi devbox update --release v1.2.0`"), "{log}");
    assert!(!log.contains("`devbox update"), "{log}");
    assert!(log.contains("kept by devbox, in /var/lib/devbox/changes.jsonl"), "{log}");
    assert!(cestmoi::talk::stored(&db, Some("v1.3.0"), 10).unwrap().is_empty(), "never copied into moi's");
    let (_, json) = s.moi(&["log", "release", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["devbox_changes"][0]["after"], "v1.3.0", "{json}");
    // the screen: what happened lately, and the sleeps' warning in devbox's words, with what to do
    let facts = screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
    assert!(facts.lately.iter().any(|e| e.what == "devbox updated from v1.2.0 to v1.3.0"), "{:?}", facts.lately);
    let sleeps = facts.problems.iter().find(|p| p.what.contains("sleeps")).expect("the sleeps' warning");
    assert!(sleeps.what.starts_with("devbox: the devbox's sleeps wrote 24 in the last day, about "), "{}", sleeps.what);
    assert!(sleeps.what.contains("a longer `--idle` writes less"), "{}", sleeps.what);
    assert_eq!(sleeps.command, "moi devbox up --idle 10m");
}

#[test]
fn a_storage_pool_that_is_nearly_full_is_on_the_screen_and_in_moi_status() {
    use cestmoi::screen::{self, State};
    const POOL: &str = "storage pool is nearly full: default has 3 GiB free of 100 GiB, and saving the devbox's memory needs 5 GiB, so it stays awake";
    let s = server("devbox-pool-space");
    assert_eq!(s.up().0, 0);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    // the screen reads the gateway's answer for a minute (ARCHITECTURE.md § The whole): each look here
    // comes a minute after the last
    let look = || {
        s.fixture.advance(std::time::Duration::from_secs(61));
        screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker)
    };
    let line = |facts: &screen::Facts| {
        let devbox = facts.services.iter().find(|service| service.name == "devbox").unwrap();
        (devbox.state, devbox.says.clone())
    };

    // the key `up` let in is the one device
    // a healthy gateway, and one that does not answer: the line is what Incus says, and nothing is a problem
    for healthy in [false, true] {
        if healthy {
            gateway_says(&s, &[]);
        } else {
            // not to devbox either, which asks it with curl
            s.machine.program("curl", |command| {
                let url = command.args.last().map(String::as_str).unwrap_or_default();
                if url.contains("/__devbox/") { failed(7) } else { None }
            });
        }
        let facts = look();
        assert_eq!(line(&facts), (State::Good, "awake".to_string()));
        assert!(!facts.problems.iter().any(|p| p.command == "moi devbox doctor"), "{:?}", facts.problems);
        let (_, status) = s.moi(&["status"]);
        assert!(!status.contains("storage pool"), "{status}");
    }
    let (_, json) = s.moi(&["status", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["devbox_problems"], serde_json::json!([]));

    // the pool is nearly full: devbox's sentence, word for word, with the command that says what helps
    gateway_says(&s, &[POOL]);
    let facts = look();
    assert_eq!(line(&facts), (State::Good, "awake; 1 problem below".to_string()));
    let problem = facts.problems.iter().find(|p| p.command == "moi devbox doctor").unwrap();
    assert_eq!((problem.what.as_str(), problem.command.as_str()), (&*format!("devbox: {POOL}"), "moi devbox doctor"));
    let (_, status) = s.moi(&["status"]);
    assert!(status.contains(&format!("\ndevbox: {POOL}\n")), "{status}");
    let (_, json) = s.moi(&["status", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["devbox_problems"], serde_json::json!([POOL]));

    // asleep it is said too (the gateway looks at the pool without the VM), next to any other problem
    s.machine.incus(|incus| incus.instances.values_mut().for_each(|instance| instance.status = "Stopped".to_string()));
    gateway_says_of(&s, "stopped", &["the devbox's sshd does not answer", POOL]);
    let facts = look();
    assert_eq!(line(&facts), (State::Resting, "asleep, since when is not known; 2 problems below".to_string()));
    assert!(facts.problems.iter().any(|p| p.what == format!("devbox: {POOL}")), "{:?}", facts.problems);
}

#[test]
fn without_a_managed_firewall_moi_refuses_and_says_what_to_do() {
    let s = server("devbox-firewall-off");
    let config = s.read("/etc/moi/moi.toml").replace("[firewall]\nmanage = true", "[firewall]\nmanage = false");
    s.write("/etc/moi/moi.toml", &config, 0o644);
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("no firewall is in charge of this server: neither firewalld nor ufw runs, and moi does not manage one (firewall.manage is off)")
            && !out.contains("moi.toml")
            && !out.contains("`devbox "),
        "{out}"
    );
    assert!(!s.host.exists(Path::new("/etc/devbox/devbox.toml")), "nothing was set up");
    assert!(!s.machine.incus(|incus| incus.instances.contains_key("devbox")));
}

#[test]
fn over_ssh_the_rollback_is_armed_before_the_rule_is_applied() {
    let s = server("devbox-firewall-ssh");
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    s.fixture.add_command_then("systemd-run ...", 0, "");
    s.fixture.add_command("systemctl stop moi-firewall-rollback.timer", 0, "");
    s.fixture.answer("yes");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let commands = firewall_commands(&s);
    let at = |needle: &str| {
        commands.iter().position(|c| c.starts_with(needle)).unwrap_or_else(|| panic!("{needle}: {commands:?}"))
    };
    assert!(
        at("systemd-run --quiet --collect --unit=moi-firewall-rollback") < at("iptables-restore --noflush"),
        "{commands:?}"
    );
    assert!(
        s.fixture.asked().iter().any(|q| q.ends_with("Can you still reach the server, and keep the rules? [y/N] "))
    );

    // not confirmed: the rules go back, and so does the file — devbox's step fails and says so
    let s = server("devbox-firewall-ssh-unconfirmed");
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    s.fixture.add_command_then("systemd-run ...", 0, "");
    s.fixture.add_command_then("iptables-restore ...", 0, "");
    s.fixture.add_command_then("ip6tables-restore ...", 0, "");
    s.fixture.add_command("systemctl stop moi-firewall-rollback.timer", 0, "");
    let before = s.read("/etc/moi/firewall/rules4.txt");
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("not confirmed within 60 seconds: the firewall rules there were before are back in place"),
        "{out}"
    );
    assert_eq!(s.read("/etc/moi/firewall/rules4.txt"), before);
}

#[test]
fn down_takes_the_block_out_and_restores_what_up_wrote_and_both_are_recorded() {
    let s = server("devbox-down");
    let rules_before = s.read("/etc/moi/firewall/rules4.txt");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    // moi's records after `up`: devbox's identity among the backup paths, a snapshot, the context file
    assert!(out.contains("moi: snapshot and CONTEXT.md updated\n"), "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("- backup.paths in /etc/moi/moi.toml: the paths there were → /etc/devbox and /var/lib/devbox/gateway added; because devbox is set up here"),
        "{out}"
    );
    let config = s.read("/etc/moi/moi.toml");
    assert!(config.contains("\"/etc/moi\", \"/etc/devbox\", \"/var/lib/devbox/gateway\"]   # devbox's identity, added by `moi devbox up`"), "{config}");
    assert_eq!(s.moi(&["config", "check", "--quiet"]).0, 0);
    assert!(s.host.exists(Path::new("/var/lib/moi/state/snapshot/meta/hostname")));
    // a second `up` adds nothing twice
    assert_eq!(s.moi(&["devbox", "up", "--yes"]).0, 0);
    assert_eq!(s.read("/etc/moi/moi.toml"), config);

    // what `down` would do, with nothing done
    let (code, would) = s.moi(&["devbox", "down", "--dry-run"]);
    assert_eq!(code, 0, "{would}");
    assert!(
        would.contains("/etc/devbox/devbox.toml") && s.host.exists(Path::new("/etc/devbox/devbox.toml")),
        "{would}"
    );
    assert!(s.read("/etc/moi/firewall/rules4.txt").contains(MARKER));

    let (code, out) = s.moi(&["devbox", "down", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.read("/etc/moi/firewall/rules4.txt"), rules_before, "the block is gone, the rest untouched");
    assert!(
        !s.host.exists(Path::new("/etc/devbox/devbox.toml"))
            && !s.host.exists(Path::new("/etc/dokploy/traefik/dynamic/devbox.yml"))
    );
    assert!(s.machine.incus(|incus| incus.instances.contains_key("devbox")), "--yes keeps the VM");
    assert!(out.contains("moi: snapshot and CONTEXT.md updated\n"), "{out}");
    assert_eq!(s.moi(&["firewall", "status"]).0, 0);
}

#[test]
fn down_deletes_the_vm_only_when_its_name_is_typed() {
    let vm_question =
        "\n  Undo:     none: once deleted, the devbox's VM cannot be brought back.\nType devbox to delete it: ";
    // no flag deletes it
    for flag in ["--destroy", "--keep-vm"] {
        assert!(cli::parse(&["devbox", "down", flag]).is_err(), "{flag}");
    }
    // nobody at a terminal: nobody is asked, nothing removed
    let s = server("devbox-down-vm");
    assert_eq!(s.up().0, 0);
    let asked = s.fixture.asked().len();
    let (code, out) = s.moi(&["devbox", "down"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.ends_with("Nothing was changed.\n"), "{out}");
    assert_eq!(s.fixture.asked().len(), asked, "{:?}", s.fixture.asked());
    assert!(s.host.exists(Path::new("/etc/devbox/devbox.toml")));
    // Enter keeps it
    s.fixture.answer("");
    s.fixture.answer("y");
    let (code, out) = s.moi(&["devbox", "down"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked()[asked].ends_with(vm_question), "{:?}", s.fixture.asked());
    let last = s.fixture.asked().last().unwrap().clone();
    assert!(
        last.contains("If yes:   devbox removes it, and keeps the devbox's VM devbox.")
            && last.ends_with("Take devbox down? [y/N] "),
        "{last}"
    );
    assert!(s.machine.incus(|incus| incus.instances.contains_key("devbox")));
    // its name typed: it goes with the rest
    let s = server("devbox-down-vm-deleted");
    assert_eq!(s.up().0, 0);
    s.fixture.answer("devbox");
    s.fixture.answer("y");
    let (code, out) = s.moi(&["devbox", "down"]);
    assert_eq!(code, 0, "{out}");
    let last = s.fixture.asked().last().unwrap().clone();
    assert!(
        last.contains("delete")
            && last.contains("the devbox's VM devbox")
            && last.ends_with("Take devbox down? [y/N] "),
        "{last}"
    );
    assert!(!s.machine.incus(|incus| incus.instances.contains_key("devbox")), "{out}");
}

#[test]
fn backup_paths_are_extended_the_way_people_write_arrays() {
    use cestmoi::devbox::records::with_paths;
    let extra = ["/etc/devbox", "/var/lib/devbox/gateway"];
    let one_line =
        "[backup]\nlocal_dir = \"/srv/b\"\npaths = [\"/opt\", \"/etc/moi\"]\n\n[backup.offsite]\nrepository = \"x\"\n";
    assert_eq!(
        with_paths(one_line, &extra).unwrap(),
        "[backup]\nlocal_dir = \"/srv/b\"\npaths = [\"/opt\", \"/etc/moi\", \"/etc/devbox\", \"/var/lib/devbox/gateway\"]   # devbox's identity, added by `moi devbox up`\n\n[backup.offsite]\nrepository = \"x\"\n"
    );
    let many_lines =
        "[backup]\npaths = [\n  \"/opt\",   # stacks ] and more\n  \"/etc/moi\",\n]\nexclude = [\"*/cache\"]\n";
    let extended = with_paths(many_lines, &extra).unwrap();
    assert!(
        extended.contains("  \"/etc/moi\",\n\"/etc/devbox\", \"/var/lib/devbox/gateway\"]   # devbox's identity")
            && extended.ends_with("exclude = [\"*/cache\"]\n"),
        "{extended}"
    );
    assert!(extended.parse::<toml::Table>().is_ok());
    assert!(with_paths(one_line, &extra).unwrap().parse::<toml::Table>().is_ok());
    assert_eq!(
        with_paths("[backup]\npaths = []\n", &["/etc/devbox"]).unwrap(),
        "[backup]\npaths = [\"/etc/devbox\"]   # devbox's identity, added by `moi devbox up`\n"
    );
    // no [backup], or no paths key: nothing is invented
    assert_eq!(with_paths("[server]\nname = \"x\"\n", &extra), None);
    assert_eq!(with_paths("[backup]\nlocal_dir = \"/srv/b\"\n", &extra), None);
}

#[test]
fn up_takes_the_ssh_host_and_lets_the_owners_keys_in() {
    let s = server("devbox-ssh-host");
    let (code, plan) =
        s.moi(&["devbox", "up", "--domain", "example.com", "--ssh-host", "box.example.org", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains("at your DNS provider: an A record for box.example.org"), "{plan}");
    // not given: devbox.<domain>, and the VM is told to let the gateway in
    let (_, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert!(
        plan.contains("at your DNS provider: an A record for devbox.example.com")
            && plan.contains(
                "+ let the gateway's SSH key into the devbox, from 10.77.0.1 only, and record the devbox's SSH host key"
            )
            && plan.contains("+ let 1 SSH key(s) of yours in through the gateway (/etc/devbox/authorized_keys)"),
        "{plan}"
    );
    assert_eq!(s.up().0, 0);
    let config = s.read("/etc/devbox/devbox.toml");
    assert!(
        config.contains("\nssh = \"devbox.example.com\"\n")
            && config.contains("\nssh_host_key = \"ssh-ed25519 AAAAFAKEVMHOSTKEY\"\n"),
        "{config}"
    );
    // the user's own key is the first one let in; the file is root's, readable by the gateway's group
    assert_eq!(s.read(KEYS), "ssh-ed25519 FAKEkeyFAKEkeyFAKEkey dev@laptop paired 2026-09-21\n");
    let meta = s.host.metadata(Path::new(KEYS)).unwrap();
    assert_eq!((meta.mode, meta.uid, meta.gid), (0o640, 0, 997));
}

#[test]
fn ssh_keys_and_status_print_what_devbox_prints_and_a_change_is_recorded() {
    let s = server("devbox-ssh-keys");
    assert_eq!(s.up().0, 0);
    // paired from two computers since (as the gateway writes it), one of them used
    s.write(KEYS, "ssh-ed25519 AAAAlaptopFAKEFAKEFAKE Ada's MacBook Pro paired 2026-09-22\nssh-rsa AAAAserverFAKEFAKE build server paired 2026-09-23\n", 0o640);
    s.host.set_owner(Path::new(KEYS), 0, 997).unwrap();
    s.write(
        &format!("{GATEWAY_SSH}/keys-used.json"),
        r#"{"v": 1, "keys": [{"fingerprint": "SHA256:laptopFAKEFAKEFAKE", "at": 1790003600000}]}"#,
        0o600,
    );
    // devbox's golden host is in UTC, atlas in New York: the same moment, in the host's zone
    let theirs = golden("ssh-keys.txt");
    assert!(theirs.contains("2026-09-21 15:13 UTC"), "{theirs}");
    assert_eq!(s.moi(&["devbox", "ssh", "keys"]), (0, theirs.replace("2026-09-21 15:13 UTC", "2026-09-21 11:13 EDT")));
    assert_eq!(s.moi(&["devbox", "ssh", "keys", "--json"]), (0, golden("ssh-keys.json")));
    // looking records nothing
    assert!(!s.moi(&["devbox", "ssh", "status"]).1.contains("moi:"));

    // added without pairing: from a file, under the key's own comment — and moi's records follow
    s.write("/home/dev/desk.pub", "ssh-ed25519 AAAAdeskFAKEFAKE dev@desk\n", 0o644);
    let (code, out) = s.moi(&["devbox", "ssh", "keys", "add", "/home/dev/desk.pub"]);
    assert_eq!(code, 0, "{out}");
    // devbox's change is moi's run's: summed up at the end, and kept for `moi log`
    assert_eq!(
        out,
        "Added dev@desk (ED25519 SHA256:deskFAKEFAKE). It can log in now: ssh devbox\nmoi: snapshot and CONTEXT.md updated\n\nWhat changed in this run (1 change):\n  This server\n    - SSH key dev@desk (SHA256:deskFAKEFAKE): not let in → let in; because\n      you added it with `moi devbox ssh keys add`; undo: `moi devbox ssh\n      keys remove SHA256:deskFAKEFAKE`\nEvery change is kept: `moi log` shows them again, with what made each.\n"
    );
    let (_, log) = s.moi(&["log", "desk"]);
    assert!(log.contains("moi devbox ssh changed SSH key dev@desk (SHA256:deskFAKEFAKE) (This server)"), "{log}");
    let recorded = s.read("/var/lib/moi/state/snapshot/devbox/status.json");
    assert!(recorded.contains("\"name\": \"dev@desk\"") && recorded.contains("SHA256:deskFAKEFAKE"), "{recorded}");
    assert!(!recorded.contains("AAAAdeskFAKEFAKE"), "the key itself is not in the state: {recorded}");
    // the same key again, as a line and with a name: renamed
    let (_, out) = s.moi(&["devbox", "ssh", "keys", "add", "ssh-ed25519 AAAAdeskFAKEFAKE", "--name", "desk"]);
    assert!(out.starts_with("That key was there already; it is now named desk (SHA256:deskFAKEFAKE).\n"), "{out}");
    assert!(s.read(KEYS).ends_with("\nssh-ed25519 AAAAdeskFAKEFAKE desk paired 2026-09-21\n"));
    let meta = s.host.metadata(Path::new(KEYS)).unwrap();
    assert_eq!((meta.mode, meta.uid, meta.gid), (0o640, 0, 997), "the file stays root's, the gateway's group reads it");

    // what is not a key devbox accepts is refused in devbox's words, and changes nothing
    let before = s.read(KEYS);
    for (key, why) in [
        ("ssh-rsa AAAASHORTFAKE old", "moi devbox ssh: an RSA key of 2048 bits is too short"),
        ("ssh-dss AAAAFAKE old", "moi devbox ssh: that is not a public key devbox accepts"),
        ("command=\"sh\" ssh-ed25519 AAAAFAKE x", "moi devbox ssh: that is not a public key devbox accepts"),
    ] {
        let (code, out) = s.moi(&["devbox", "ssh", "keys", "add", key]);
        assert!(code == 2 && out.starts_with(why), "{key}: {out}");
    }
    assert_eq!(s.read(KEYS), before);

    // removed by name or by fingerprint
    let (code, out) = s.moi(&["devbox", "ssh", "keys", "remove", "Ada's MacBook Pro"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        out,
        "Removed Ada's MacBook Pro (ED25519 SHA256:laptopFAKEFAKEFAKE). Connections that came in with it are closed within two seconds.\nmoi: snapshot and CONTEXT.md updated\n\nWhat changed in this run (1 change):\n  This server\n    - SSH key Ada's MacBook Pro (SHA256:laptopFAKEFAKEFAKE): let in → taken\n      away; because you removed it with `moi devbox ssh keys remove`; undo:\n      `moi devbox ssh keys add 'ssh-ed25519 AAAAlaptopFAKEFAKEFAKE' --name\n      'Ada'\\''s MacBook Pro'`\nEvery change is kept: `moi log` shows them again, with what made each.\n"
    );
    // its undo is the very key, put back under its name, as the shell takes the words
    let undo = cestmoi::cli::split_words(
        "devbox ssh keys add 'ssh-ed25519 AAAAlaptopFAKEFAKEFAKE' --name 'Ada'\\''s MacBook Pro'",
    );
    assert_eq!(undo[4..], ["ssh-ed25519 AAAAlaptopFAKEFAKEFAKE", "--name", "Ada's MacBook Pro"]);
    let words: Vec<&str> = undo.iter().map(String::as_str).collect();
    assert_eq!(s.moi(&words).0, 0);
    assert!(s.read(KEYS).contains("AAAAlaptopFAKEFAKEFAKE Ada's MacBook Pro"), "{}", s.read(KEYS));
    assert_eq!(s.moi(&["devbox", "ssh", "keys", "remove", "Ada's MacBook Pro"]).0, 0);
    assert_eq!(s.moi(&["devbox", "ssh", "keys", "remove", "SHA256:serverFAKEFAKE"]).0, 0);
    let (code, out) = s.moi(&["devbox", "ssh", "keys", "remove", "nobody"]);
    assert_eq!(code, 2);
    assert!(out.starts_with("moi devbox ssh: no key is named nobody or has that fingerprint"), "{out}");
    assert_eq!(s.read(KEYS), "ssh-ed25519 AAAAdeskFAKEFAKE desk paired 2026-09-21\n");
    let recorded = s.read("/var/lib/moi/state/snapshot/devbox/status.json");
    assert!(recorded.contains("\"name\": \"desk\"") && !recorded.contains("MacBook"), "{recorded}");
    // a key that was removed is not brought back by the next `up`
    assert_eq!(s.moi(&["devbox", "up", "--yes"]).0, 0);
    assert_eq!(s.read(KEYS), "ssh-ed25519 AAAAdeskFAKEFAKE desk paired 2026-09-21\n");

    assert_eq!(s.moi(&["devbox", "ssh", "status"]), (0, golden("ssh-status.txt")));
    assert_eq!(s.moi(&["devbox", "ssh", "status", "--json"]), (0, golden("ssh-status.json")));
    // the JSON of a change is devbox's too
    let (_, out) = s.moi(&["devbox", "ssh", "keys", "remove", "desk", "--json"]);
    let change: serde_json::Value = serde_json::from_str(out.split("moi:").next().unwrap()).unwrap();
    assert_eq!((change["change"].as_str(), change["keys"][0]["name"].as_str()), (Some("removed"), Some("desk")));
}

#[test]
fn a_key_is_read_from_standard_input_with_a_dash() {
    let s = server("devbox-ssh-stdin");
    assert_eq!(s.up().0, 0);
    s.fixture.set_stdin("# pasted\nssh-ed25519 AAAApastedFAKEFAKE dev@tablet\n\n");
    let (code, out) = s.moi(&["devbox", "ssh", "keys", "add", "-"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("Added dev@tablet (ED25519 SHA256:pastedFAKEFAKE)."), "{out}");
    assert!(s.read(KEYS).contains("\nssh-ed25519 AAAApastedFAKEFAKE dev@tablet paired 2026-09-21\n"));
    // nothing on standard input: devbox's own words
    let (code, out) = s.moi(&["devbox", "ssh", "keys", "add", "-", "--name", "x"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.starts_with("moi devbox ssh: give one public key"), "{out}");
}

#[test]
fn on_a_phone_devboxs_questions_under_moi_devbox_fit_its_width() {
    // a phone held upright: 40 columns, as moi's entry measures them for moi's questions and devbox's
    let s = server("devbox-phone");
    let look = |width| devbox_core::talk::Look { width, color: false };
    let _theirs = devbox_core::talk::look_as(look(40));
    let _ours = cestmoi::talk::look_as(cestmoi::talk::Look { width: 40, color: false });
    s.fixture.answer("");
    let (code, out) = s.moi(&["devbox", "up", "--domain", "example.com"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    assert!(asked.iter().any(|q| q.contains("A GitHub token for the devbox")), "{asked:?}");
    for question in &asked {
        // the prompt's own line may run on: what is typed follows it
        let body = question.rsplit_once('\n').map_or("", |(body, _)| body);
        for line in body.lines() {
            // a link, or a word longer than the room, is not broken, so that it can be opened or copied
            if line.contains("https://") || !line.trim().contains(' ') {
                continue;
            }
            assert!(devbox_core::ui::columns(line) <= 40, "wider than a phone: {line:?} in {question}");
        }
    }
}

#[test]
fn the_two_ssh_commands_say_which_is_which() {
    use clap::CommandFactory;
    let flat = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut top = cestmoi::cli::Cli::command();
    let help = flat(top.render_help().to_string());
    assert!(
        help.contains(
            "SSH to this server itself from anywhere, through a tunnel (keys for the devbox: `moi devbox ssh`)"
        ),
        "{help}"
    );
    let devbox = flat(top.find_subcommand_mut("devbox").unwrap().render_help().to_string());
    assert!(devbox.contains("SSH to the devbox (this server itself: `moi ssh`)"), "{devbox}");
}

/// devbox's `up` flags that moi does not take, and why: moi does that part itself.
const NOT_UNDER_MOI: [&str; 4] = ["routing", "traefik-file", "firewall", "kuma-monitor"];

#[test]
fn moi_devbox_is_devbox() {
    use clap::CommandFactory;
    // devbox's own list of its host commands (`commands::HOST_COMMANDS`) is the list here, both ways,
    // each with devbox's help line. devbox exports no definition of its flags (its clap `Cli` is
    // private to devbox-cli), so they are held to devbox's by the goldens of what each prints, and
    // to nothing written here by hand
    let mut top = cestmoi::cli::Cli::command();
    let devbox = top.find_subcommand_mut("devbox").unwrap().clone();
    // what moi does itself is never a flag of `moi devbox`, anywhere below it
    let mut below = vec![&devbox];
    while let Some(command) = below.pop() {
        for flag in command.get_arguments().filter_map(clap::Arg::get_long) {
            assert!(
                !NOT_UNDER_MOI.contains(&flag),
                "moi devbox {} --{flag}: moi does that part itself",
                command.get_name()
            );
        }
        below.extend(command.get_subcommands());
    }
    // `wake` is moi's own: the button of the app, for a devbox that nobody uses yet
    let ours: BTreeSet<&str> = devbox.get_subcommands().map(clap::Command::get_name).filter(|n| *n != "wake").collect();
    let theirs: BTreeSet<&str> = devbox_core::commands::HOST_COMMANDS.iter().map(|c| c.name).collect();
    assert_eq!(ours, theirs);
    for command in devbox_core::commands::HOST_COMMANDS {
        let about = devbox.find_subcommand(command.name).unwrap().get_about().map(ToString::to_string);
        // moi may add to it (`ssh` says which of the two SSH commands it is), never say it otherwise
        assert!(
            about.as_deref().is_some_and(|a| a.starts_with(command.about)),
            "moi devbox {}'s help: {about:?}",
            command.name
        );
    }
    // every flag devbox lists for a command (`HostCommand::flags`), but those moi does itself, is
    // one of moi's for it; `--json` is moi's global flag
    for command in devbox_core::commands::HOST_COMMANDS {
        let ours = devbox.find_subcommand(command.name).unwrap();
        let flags: BTreeSet<String> =
            ours.get_arguments().filter_map(clap::Arg::get_long).map(|f| format!("--{f}")).collect();
        for flag in command.flags {
            if *flag == "--json" || NOT_UNDER_MOI.iter().any(|own| flag.trim_start_matches("--") == *own) {
                continue;
            }
            assert!(flags.contains(*flag), "moi devbox {} has no {flag}, which devbox's has", command.name);
        }
    }
    let architecture =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/architecture/devbox.md")).unwrap();
    for command in devbox_core::commands::HOST_COMMANDS {
        let name = command.name;
        assert!(architecture.contains(&format!("`moi devbox {name}")), "ARCHITECTURE.md § devbox lists {name}");
    }

    // and says the same, byte for byte but for the command's name: what only looks, run as `devbox`
    // and as `moi devbox` on one server
    let s = server("devbox-parity");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    use devbox_core::commands;
    type Run = fn(&devbox_core::commands::Front<'_>, bool, &mut dyn Write) -> Result<commands::Done, commands::Failed>;
    let runs: [(&[&str], Run); 5] = [
        (&["status"], |f, json, out| commands::status(f, json, out)),
        (&["status", "--why"], |f, json, out| commands::status_why(f, json, false, out)),
        (&["status", "--why", "--all"], |f, json, out| commands::status_why(f, json, true, out)),
        (&["ssh", "status"], |f, json, out| commands::ssh_status(f, json, out)),
        (&["ssh", "keys"], |f, json, out| commands::ssh_keys(f, commands::Keys::List, json, out)),
    ];
    for (args, run) in runs {
        for json in [false, true] {
            let mut theirs = Vec::new();
            devbox::run_as(s.host.as_ref(), "devbox", |front| run(front, json, &mut theirs)).unwrap();
            let theirs = String::from_utf8(theirs).unwrap();
            let mut line = vec!["devbox"];
            line.extend_from_slice(args);
            if json {
                line.push("--json");
            }
            let (code, ours) = s.moi(&line);
            assert_eq!(code, 0, "moi {}: {ours}", line.join(" "));
            assert_eq!(ours.replace("moi devbox ", "devbox "), theirs, "moi {} is not devbox's", line.join(" "));
            // the host is moi's (devbox says "moi's route" as itself too); the commands it names are moi's
            assert!(!ours.contains("`devbox ") && !ours.contains("sudo "), "moi {}: {ours}", line.join(" "));
        }
    }

    // `moi devbox doctor --fix` runs moi's `up` for a fix, the same one `moi devbox up` runs: the same
    // plan, line for line, with moi's route and the record moi keeps (nobody is at the terminal, so
    // neither applies it)
    let (s, _api) = with_cloudflare("devbox-parity-fix");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let config = s.read(devbox::CONFIG).replace("AAAAFAKEVMHOSTKEY", "AAAAFAKEANOTHERKEY");
    s.write(devbox::CONFIG, &config, 0o640);
    let (_, fix) = s.moi(&["devbox", "doctor", "--fix"]);
    let (_, up) = s.moi(&["devbox", "up"]);
    let plan = |text: &str| -> String {
        let from = text.find(" 1. Preflight").unwrap_or_else(|| panic!("no plan: {text}"));
        let to = text[from..].find("Nothing was changed.").map_or(text.len(), |at| from + at);
        text[from..to].to_string()
    };
    assert_eq!(plan(&fix), plan(&up), "{fix}");
    assert!(fix.contains("on the server, `moi devbox up` fixes it"), "{fix}");
    for said in [&fix, &up] {
        let plan = plan(said);
        assert!(plan.contains("+ moi: make https://dev.example.com a public name of its own"), "{plan}");
        assert!(
            plan.contains("ok: moi: A devbox.example.com → 203.0.113.7, DNS only, kept current by moi's daemon"),
            "{plan}"
        );
        for never in ["left to you: route", "at your DNS provider", "sudo moi", "sudo devbox"] {
            assert!(!said.contains(never), "{never}: {said}");
        }
        let bare = said.match_indices("devbox ").filter(|(at, _)| {
            let before = &said[..*at];
            before.ends_with('`') || before.ends_with("run ")
        });
        assert_eq!(bare.count(), 0, "a command without `moi`: {said}");
    }
}

// ------------------------------------------------------------------------------------------------ what moi observes

const KUMA_DB: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";

fn config_of(s: &Server) -> cestmoi::config::Config {
    cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
        .unwrap()
        .config
}

/// `moi devbox log` is devbox's own record of what it changed, with what moi changed in its `moi devbox`
/// commands: each once, with the commands as they are typed here.
#[test]
fn moi_devbox_log_shows_what_devbox_and_moi_changed_for_it() {
    let (s, _api) = with_cloudflare("devbox-log");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let (code, log) = s.moi(&["devbox", "log"]);
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("moi devbox up changed DNS record A devbox.example.com (Cloudflare)"), "{log}");
    assert!(log.contains("undo: `moi devbox down`, which takes away what `moi devbox up` set up"), "{log}");
    assert!(!log.contains("`devbox ") && !log.contains("sudo "), "{log}");
    let kept = |args: &[&str]| -> Vec<serde_json::Value> { serde_json::from_str(&s.moi(args).1).unwrap() };
    let all = kept(&["--json", "devbox", "log"]);
    let whats: Vec<&str> = all.iter().filter_map(|change| change["what"].as_str()).collect();
    for what in ["DNS record A devbox.example.com", "systemctl daemon-reload", "backup.paths in /etc/moi/moi.toml"] {
        assert_eq!(whats.iter().filter(|w| **w == what).count(), 1, "{what}: {whats:#?}");
    }
    // only the ones that say the word
    let (_, found) = s.moi(&["devbox", "log", "dns record"]);
    assert!(found.contains("DNS record A devbox.example.com") && !found.contains("daemon-reload"), "{found}");
    let found = kept(&["--json", "devbox", "log", "DNS record"]);
    assert!(!found.is_empty() && found.iter().all(|change| change["what"].as_str().unwrap().contains("DNS record")));
    assert_eq!(kept(&["--json", "devbox", "log", "no such word"]), Vec::<serde_json::Value>::new());
}

/// devbox's paths on this server.
fn paths(s: &Server) -> devbox_core::setup::Paths {
    devbox_core::setup::Paths::from_env(&DevboxHost(s.host.as_ref()))
}

/// What moi wants in Uptime Kuma on this server.
fn wanted_monitors(s: &Server) -> Vec<cestmoi::monitors::Desired> {
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    state.ensure(s.host.as_ref()).unwrap();
    let db = state.open_db(s.host.as_ref()).unwrap();
    let docker = cestmoi::docker::Docker::new(s.host.clone());
    cestmoi::monitors::desired(s.host.as_ref(), &config_of(s), &docker, &db).rows
}

#[test]
fn the_health_monitor_is_created_when_missing_and_put_right_when_it_points_elsewhere() {
    use cestmoi::monitors::inventory::{Inventory, KumaMonitor};
    use cestmoi::monitors::{self, Action, Kind, Wanted};
    let s = server("devbox-monitor");
    assert_eq!(s.up().0, 0);
    let config = config_of(&s);
    let row = wanted_monitors(&s).into_iter().find(|d| d.owner == "devbox").expect("a row for devbox");
    assert_eq!(
        (row.name.as_str(), row.kind, row.interval, row.retries, row.url.as_deref()),
        ("Devbox", Kind::Http, 60, 2, Some("https://dev.example.com/api/v1/health"))
    );
    let wanted = Wanted { rows: vec![row.clone()], unjudged: Vec::new(), stopped: Default::default() };
    let plan = |monitors: Vec<KumaMonitor>| {
        let inventory = Inventory { monitors, notifications: vec![(1, "Email".to_string())], ..Inventory::default() };
        monitors::plan(&config, &wanted, &inventory, &[], &Default::default(), &[])
    };
    // missing: created, with what Kuma will ask
    let created = plan(Vec::new());
    assert_eq!(
        (created.steps[0].action, created.steps[0].detail.as_str()),
        (Action::Create, "https://dev.example.com/api/v1/health every 1 minute")
    );
    // moi's, pointing at the old address and checking less often: put right in place
    let old = KumaMonitor {
        id: 7,
        name: "Devbox".into(),
        kind: "http".into(),
        active: true,
        interval: Some(120),
        retries: Some(0),
        url: Some("http://10.77.0.10:8080/healthz".into()),
        tags: vec!["moi".into()],
        description: Some("Managed by moi (devbox)".into()),
        notifications: vec!["Email".into()],
        ..KumaMonitor::default()
    };
    let updated = plan(vec![old.clone()]);
    assert_eq!(
        (updated.steps[0].action, updated.steps[0].kuma_id, updated.steps[0].detail.as_str()),
        (
            Action::Update,
            Some(7),
            "interval 120 → 60, retries 0 → 2, url http://10.77.0.10:8080/healthz → https://dev.example.com/api/v1/health"
        )
    );
    // as it should be: nothing to say
    let right = KumaMonitor { interval: Some(60), retries: Some(2), url: row.url.clone(), ..old.clone() };
    assert_eq!(plan(vec![right]).steps, []);
    // one of that name somebody else made is a question, and nothing happens to it
    let theirs = KumaMonitor { tags: Vec::new(), description: None, ..old };
    let asked = plan(vec![theirs]);
    assert_eq!((asked.steps.len(), asked.questions.len(), asked.questions[0].kuma_id), (0, 1, 7));
}

#[test]
fn up_creates_or_repoints_the_monitor_in_kuma() {
    use cestmoi::monitors::inventory;
    let s = server("devbox-monitor-kuma");
    let kuma = common::fake_kuma::FakeKuma::new("1.23.17", "FAKE-kuma_username-value", "FAKE-kuma_password-value");
    kuma.seed(&inventory::read(s.host.as_ref(), KUMA_DB).unwrap());
    kuma.serve(&s.fixture);
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("moi: monitor \"Devbox\": create (https://dev.example.com/api/v1/health every 1 minute)\n"),
        "{out}"
    );
    let monitor = kuma.monitor_named("Devbox").expect("the monitor exists in Kuma");
    assert_eq!(
        (
            monitor["type"].as_str(),
            monitor["url"].as_str(),
            monitor["interval"].as_u64(),
            monitor["maxretries"].as_u64()
        ),
        (Some("http"), Some("https://dev.example.com/api/v1/health"), Some(60), Some(2))
    );
    assert_eq!(monitor["accepted_statuscodes"], serde_json::json!(["200-299"]));
    assert!(kuma.tags_of(monitor["id"].as_i64().unwrap()).contains(&"moi".to_string()), "tagged as moi's");
    assert_eq!(monitor["description"], "Managed by moi (devbox)");

    // the push monitor every `devbox update` reports to: created once the plan is agreed to, before
    // devbox is set up, so that devbox.toml has its URL
    let updates = kuma.monitor_named("Devbox Updates").expect("the updates monitor exists in Kuma");
    assert_eq!((updates["type"].as_str(), updates["interval"].as_u64()), (Some("push"), Some(26 * 3600)));
    let token = updates["pushToken"].as_str().unwrap();
    assert!(
        out.contains("moi: monitor \"Devbox Updates\": create (expects a report from moi every 26 hours)\n"),
        "{out}"
    );
    let config = s.read("/etc/devbox/devbox.toml");
    assert!(
        config.contains(&format!("[monitor]\nupdates_url = \"http://uptime.home/api/push/{token}\"\n")),
        "{config}"
    );
    // again: bound, so known without asking Kuma; nothing changes
    let (code, again) = s.moi(&["devbox", "up", "--yes"]);
    assert_eq!(code, 0, "{again}");
    // (the steps shown come from the fixture's kuma.db, which the fake Kuma does not write; what Kuma
    // itself has decides what is done)
    assert!(
        again.contains("\nEverything is already up to date.\n")
            && again.contains("moi: monitor done (nothing to do: every monitor of moi's is as moi wants it)"),
        "{again}"
    );
    // the token is not in CONTEXT.md
    assert!(!s.read("/var/lib/moi/state/CONTEXT.md").contains(token));
}

#[test]
fn the_updates_monitor_is_a_push_row_once_devbox_is_set_up() {
    use cestmoi::monitors::{self, Kind};
    let s = server("devbox-updates-monitor");
    // before devbox is set up, there is no row (the integration is off by itself)
    assert!(!wanted_monitors(&s).iter().any(|d| d.owner == monitors::DEVBOX_UPDATES));
    // none in Kuma yet: the plan says moi makes it, and moi creates it once the plan is agreed to
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(
        plan.contains("+ moi: an Uptime Kuma push monitor \"Devbox Updates\" (heartbeat interval 26 h)"),
        "none yet: {plan}"
    );
    assert_eq!(s.up().0, 0);
    let row = wanted_monitors(&s)
        .into_iter()
        .find(|d| d.owner == monitors::DEVBOX_UPDATES)
        .expect("a row once devbox is set up");
    assert_eq!((row.name.as_str(), row.kind, row.interval, row.retries), ("Devbox Updates", Kind::Push, 93_600, 0));
}

#[test]
fn without_input_among_mois_chains_moi_names_the_question_that_asks_for_it() {
    let s = server("devbox-firewall-no-input");
    let config =
        s.read("/etc/moi/moi.toml").replace("chains = [\"INPUT\", \"DOCKER-USER\"]", "chains = [\"DOCKER-USER\"]");
    s.write("/etc/moi/moi.toml", &config, 0o644);
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    // nobody edits moi.toml: without a terminal, doctor --fix is named, which asks
    assert!(
        out.contains("for devbox's ports (SSH, DevRex and the editor), moi's firewall needs the INPUT chain")
            && out.contains("`moi doctor --fix` at a terminal shows the rules INPUT has and asks whether moi's firewall may own it, then `moi devbox up` again")
            && !out.contains("moi.toml"),
        "{out}"
    );
    assert!(!s.host.exists(Path::new("/etc/devbox/devbox.toml")), "nothing was set up");
}

#[test]
fn snapshot_context_and_audit_describe_devbox_and_never_its_secrets() {
    let s = server("devbox-records");
    assert_eq!(s.up().0, 0);
    // the link that makes a passkey is in no file, and the file with its hash is not moi's to keep
    let (code, link) = s.moi(&["devbox", "passkey"]);
    assert!(code == 0 && link.starts_with("https://dev.example.com/link/"), "{link}");
    let key = link.lines().next().unwrap().rsplit('/').next().unwrap().to_string();
    assert!(s.host.exists(Path::new("/etc/devbox/passkey.json")));
    let snapshot = Path::new("/var/lib/moi/state/snapshot/devbox");
    // (no routing file of devbox's: the editor's name is a route of moi's)
    assert_eq!(s.host.read_dir(snapshot).unwrap(), ["devbox.toml", "status.json"]);
    assert_eq!(s.read("/var/lib/moi/state/snapshot/devbox/devbox.toml"), s.read("/etc/devbox/devbox.toml"));
    assert!(!s.host.exists(Path::new("/etc/dokploy/traefik/dynamic/devbox.yml")));
    let status = s.read("/var/lib/moi/state/snapshot/devbox/status.json");
    common::assert_golden(&mine("snapshot-status.json"), &status);
    common::assert_golden(&mine("snapshot-state.json"), &s.read("/var/lib/moi/state/volatile/devbox/state.json"));
    for file in
        ["snapshot/devbox/status.json", "snapshot/devbox/devbox.toml", "volatile/devbox/state.json", "CONTEXT.md"]
    {
        assert!(!s.read(&format!("/var/lib/moi/state/{file}")).contains(&key), "the link's key is in {file}");
    }
    assert!(!s.host.exists(Path::new("/var/lib/moi/state/snapshot/files/etc/devbox/passkey.json")));

    let context = s.read("/var/lib/moi/state/CONTEXT.md");
    let block: String =
        context.split("### devbox\n").nth(1).expect("a devbox block").split("\n## ").next().unwrap().to_string();
    common::assert_golden(&mine("context-devbox.md"), &block);
    assert!(
        block.contains("**DevRex:** `https://dev.example.com`")
            && block.contains("**Editor:** `https://code.example.com`")
            && block.contains("the devbox's VM is running")
            && block.contains("**Health:** ok"),
        "{block}"
    );

    // the audit: the configuration is covered (up added it to backup.paths), the disk is fungible
    s.moi(&["audit"]);
    let audit = s.read("/var/lib/moi/state/audit.md");
    let section: String =
        audit.split("\n## devbox\n").nth(1).expect("a devbox section").split("\n## ").next().unwrap().to_string();
    common::assert_golden(&mine("audit-devbox.md"), &section);
    assert!(
        section.contains("`/etc/devbox` is in the backup") && section.contains("can be had again: `/var/lib/incus`"),
        "{section}"
    );

    // problems are on the attention list
    s.machine.program("curl", |command| {
        let url = command.args.last().map(String::as_str).unwrap_or_default();
        (url.ends_with("/__devbox/health") || url.ends_with("/api/v1/health")).then(|| dsys::Output { code: Some(0), stdout: br#"{"v":1,"status":"degraded","problems":["code-server does not answer"],"vm":"running","phase":"idle","checkedAt":1790000000000}"#.to_vec(), ..dsys::Output::default() })
    });
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    let context = s.read("/var/lib/moi/state/CONTEXT.md");
    let attention = context.split("## ⚠ Attention").nth(1).unwrap().split("\n## ").next().unwrap().to_string();
    assert!(attention.contains("devbox: code-server does not answer"), "{attention}");
}

#[test]
fn the_context_tells_the_way_to_the_vm_apart_from_the_way_to_the_server() {
    let s = server("devbox-ssh-access");
    let config = format!("{}\n[ssh]\nhostname = \"ssh.example.com\"\n", s.read("/etc/moi/moi.toml"));
    s.write("/etc/moi/moi.toml", &config, 0o644);
    assert_eq!(s.up().0, 0);
    let context = s.read("/var/lib/moi/state/CONTEXT.md");
    let access = context.split("### SSH access\n").nth(1).expect("an SSH access block");
    assert!(
        access.contains("- **devbox (`devbox`):** `ssh devbox` with plain OpenSSH — to `devbox.example.com`, devbox's own gateway, whose SSH server listens on port 2222 of this server")
            && access.contains("`moi ssh` is only the way to this server, and stays the way in when the gateway is down"),
        "{access}"
    );
}

#[test]
fn an_uncovered_devbox_is_a_gap_and_an_undeclared_disk_a_question() {
    let s = server("devbox-audit-gaps");
    // devbox set up by its own CLI, moi told nothing: not in backup.paths, the disk not declared
    assert_eq!(s.up().0, 0);
    let config = s
        .read("/etc/moi/moi.toml")
        .replace(", \"/etc/devbox\", \"/var/lib/devbox/gateway\"]", "]")
        .replace("fungible = [\"/mnt/storage/media\", \"/var/lib/incus\"]", "fungible = [\"/mnt/storage/media\"]")
        .replace(", \"/var/lib/incus\" = \"devbox VM — rebuilt from github.com/example/dotfiles\"", "");
    s.write("/etc/moi/moi.toml", &config, 0o644);
    assert_eq!(s.moi(&["config", "check", "--quiet"]).0, 0);
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert_eq!(s.moi(&["audit"]).0, 1);
    let audit = s.read("/var/lib/moi/state/audit.md");
    let section: String = audit.split("\n## devbox\n").nth(1).unwrap().split("\n## ").next().unwrap().to_string();
    assert!(
        section.contains("✗ `/etc/devbox` is not in the backup")
            && section.contains("✗ `/var/lib/devbox/gateway` is not in the backup"),
        "{section}"
    );
    assert!(
        section.contains("✗ `/var/lib/incus` (the disk of the devbox's VM) is neither backed up nor declared data that can be had again: `moi data fungible /var/lib/incus"),
        "{section}"
    );
}

/// Nobody edits moi.toml: the integration switched off is asked about at a terminal; a yes switches it
/// on, as a change whose undo switches it off again.
#[test]
fn the_integration_switched_off_is_asked_about_and_a_yes_switches_it_on() {
    let s = server("devbox-switch");
    assert_eq!(s.up().0, 0);
    let base = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{base}\n[devbox]\nenabled = false\n"), 0o644);
    s.fixture.answer("y");
    let (code, out) = s.moi(&["devbox", "status"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    assert!(asked.last().is_some_and(|q| q.starts_with("\nthe devbox integration, switched off\n")), "{asked:?}");
    assert!(devbox::enabled(s.host.as_ref(), &config_of(&s)));
    let (_, log) = s.moi(&["log", "devbox.enabled"]);
    let code = log.split("`moi undo ").nth(1).and_then(|r| r.split('`').next()).unwrap_or_else(|| panic!("{log}"));
    assert_eq!(s.moi(&["undo", code, "--yes"]).0, 0);
    assert!(!devbox::enabled(s.host.as_ref(), &config_of(&s)), "the undo switches it off again");
}

#[test]
fn the_integration_is_on_by_itself_where_devbox_is_and_can_be_switched_off() {
    let s = server("devbox-config");
    assert!(!devbox::enabled(s.host.as_ref(), &config_of(&s)), "auto: off without /etc/devbox/devbox.toml");
    assert_eq!(s.up().0, 0);
    assert!(devbox::enabled(s.host.as_ref(), &config_of(&s)), "auto: on once devbox is set up");
    let base = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{base}\n[devbox]\nenabled = false\n"), 0o644);
    assert!(!devbox::enabled(s.host.as_ref(), &config_of(&s)));
    let (code, out) = s.moi(&["devbox", "status"]);
    assert_eq!(code, 2);
    assert!(
        out.contains("the devbox integration is switched off (devbox.enabled = false), and nothing was changed: `moi devbox up` at a terminal asks whether to switch it on"),
        "{out}"
    );
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert!(!s.host.exists(Path::new("/var/lib/moi/state/snapshot/devbox")), "switched off: nothing recorded");
    // what is not a setting is refused
    s.write("/etc/moi/moi.toml", &format!("{base}\n[devbox]\nenabled = \"sometimes\"\nmonitr = \"x\"\n"), 0o644);
    let (code, out) = s.moi(&["config", "check"]);
    assert_eq!(code, 2);
    assert!(out.contains("devbox.enabled: expected \"auto\", true or false") && out.contains("devbox.monitr"), "{out}");
}

#[test]
fn init_writes_the_section_and_declares_the_disk_only_where_devbox_is() {
    let s = server("devbox-init");
    let text = cestmoi::init::config_text(
        &cestmoi::init::discover(&s.host),
        &cestmoi::init::observed::Observed::default(),
        None,
    );
    assert!(!text.contains("[devbox]"), "{text}");
    assert_eq!(s.up().0, 0);
    let found = cestmoi::init::discover(&s.host);
    assert!(found.devbox && found.fungible.contains(&"/var/lib/incus".to_string()));
    let text = cestmoi::init::config_text(&found, &cestmoi::init::observed::Observed::default(), None);
    assert!(text.contains("\n[devbox]\nenabled = \"auto\"\n") && !text.contains("monitor = \"Devbox\""), "{text}");
    assert!(
        text.contains("\n\"/var/lib/incus\" = \"the devbox's VM, rebuilt by `moi devbox up`\"\n")
            && text.contains("[data.fungible_reason]\n"),
        "{text}"
    );
    assert!(text.parse::<toml::Table>().is_ok());
}

#[test]
fn a_rebuild_recreates_the_vm_from_the_restored_configuration_without_a_question() {
    let s = server("devbox-restore");
    assert_eq!(s.up().0, 0);
    // the new machine: /etc/devbox and moi's rules file came back with the data, the VM's disk did not
    s.machine.incus(|incus| incus.instances.clear());
    s.host.remove_file(Path::new("/var/lib/devbox/provisioned.json")).unwrap();
    let paired = format!("{}ssh-ed25519 AAAAlaptopFAKEFAKEFAKE laptop paired 2026-09-22\n", s.read(KEYS));
    s.write(KEYS, &paired, 0o600);
    s.fixture.add_command("incus list -c n -f csv", 0, "");
    s.host.create_dir_all(Path::new("/root/bundle/var/lib/moi/state/snapshot"), 0o700).unwrap();
    s.write("/root/bundle/etc/moi/moi.toml", &s.read("/etc/moi/moi.toml"), 0o644);
    s.write("/root/bundle/etc/moi/secrets.toml", &s.read("/etc/moi/secrets.toml"), 0o600);
    let asked = s.fixture.asked().len();
    let restores = firewall_commands(&s).len();

    let (code, plan) = s.moi(&["restore", "--bundle", "/root/bundle", "--only", "devbox", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(
        plan.contains("the instance devbox does not exist: rebuilt from /etc/devbox")
            && plan.contains("     3. Incus instance\n        + create devbox:"),
        "{plan}"
    );
    assert!(!s.machine.incus(|incus| incus.instances.contains_key("devbox")), "a dry run creates nothing");

    let (code, out) = s.moi(&["restore", "--bundle", "/root/bundle", "--only", "devbox", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.machine.incus(|incus| incus.instances.contains_key("devbox")), "{out}");
    assert!(out.contains("  ✓ devbox answers: health ok."), "{out}");
    assert_eq!(s.fixture.asked().len(), asked, "no password and no confirmation was asked for");
    // SSH comes back with it: the gateway's keys and the paired computers were in the backup
    // (/var/lib/devbox/gateway is identity), the new VM lets the gateway in and its host key is recorded
    assert!(cestmoi::devbox::records::IDENTITY.iter().any(|path| Path::new(GATEWAY_SSH).starts_with(path)));
    assert_eq!(s.read(KEYS), paired, "the paired computers are kept");
    assert!(s.read("/etc/devbox/devbox.toml").contains("\nssh_host_key = \"ssh-ed25519 AAAAFAKEVMHOSTKEY\"\n"));
    let (code, doctor) = s.moi(&["devbox", "doctor", "--json"]);
    assert_eq!(code, 0, "{doctor}");
    for id in ["ssh-public", "ssh-upstream", "ssh-host-key"] {
        assert!(doctor.contains(&format!("\"id\": \"{id}\",\n      \"result\": \"ok\"")), "{id}: {doctor}");
    }
    // the rule is in moi's file already; applying it is the firewall phase's job
    assert!(s.read("/etc/moi/firewall/rules4.txt").contains(MARKER));
    assert_eq!(firewall_commands(&s).len(), restores, "{:?}", firewall_commands(&s));

    // a machine whose disk came along: the instance devbox.toml names is devbox's, also without
    // devbox's mark on it — used again, not set aside and not made anew
    s.machine.incus(|incus| {
        incus
            .instances
            .insert("devbox".to_owned(), devbox_core::fake::FakeInstance::stopped().config("user.kept", "disk"));
    });
    s.fixture.add_command("incus list -c n -f csv", 0, "devbox\n");
    let (code, out) = s.moi(&["restore", "--bundle", "/root/bundle", "--only", "devbox", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("the instance devbox exists: used again, its disk and data kept"), "{out}");
    s.machine.incus(|incus| {
        assert_eq!(incus.instances.keys().collect::<Vec<_>>(), ["devbox"], "nothing set aside");
        assert_eq!(incus.instances["devbox"].config.get("user.kept").map(String::as_str), Some("disk"));
    });
    assert_eq!(s.fixture.asked().len(), asked, "and nothing was asked");
    // the phase comes after the VM host and the stacks, and before the firewall
    let phases: Vec<&str> = cestmoi::restore::PHASES.iter().map(|(name, _)| *name).collect();
    let at = |name: &str| phases.iter().position(|p| *p == name).unwrap();
    assert!(at("incus") < at("devbox") && at("docker") < at("devbox") && at("devbox") < at("firewall"));
}

#[test]
fn a_vm_that_is_not_devboxs_stops_up_and_is_set_aside_only_by_an_answer() {
    use devbox_core::fake::FakeInstance;
    let s = server("devbox-foreign-vm");
    s.machine.incus(|incus| {
        incus.instances.insert("devbox".to_owned(), FakeInstance::stopped().config("user.kept", "theirs"));
    });
    let rules = s.read("/etc/moi/firewall/rules4.txt");
    // --yes agrees to a plan, never to this: `up` stops, in devbox's words, and nothing is changed
    for flags in [&["--yes"][..], &["--dry-run"][..]] {
        let (code, out) = s.moi(&[&["devbox", "up", "--domain", "example.com"], flags].concat());
        assert_eq!(code, 2, "{out}");
        assert!(out.contains("an instance named devbox is on this server, and devbox did not make it. On a terminal, `moi devbox up` asks whether to set it aside (stopped and renamed devbox-old, never deleted)") && out.ends_with("Nothing was changed."), "{out}");
    }
    assert!(s.fixture.asked().is_empty());
    assert!(!s.host.exists(Path::new("/etc/devbox/devbox.toml")));
    assert_eq!(s.read("/etc/moi/firewall/rules4.txt"), rules);
    s.machine.incus(|incus| {
        assert_eq!(incus.instances.keys().collect::<Vec<_>>(), ["devbox"]);
        assert_eq!(incus.instances["devbox"].config.get("user.kept").map(String::as_str), Some("theirs"));
    });
    // nobody at a terminal: nobody is asked, and it stops
    let up = ["devbox", "up", "--domain", "example.com"];
    let (code, out) = s.moi(&up);
    assert_eq!(code, 2, "{out}");
    assert!(s.fixture.asked().is_empty(), "{:?}", s.fixture.asked());
    // at a terminal devbox asks, through moi's host; anything but yes stops there too
    s.fixture.answer("n");
    let (code, out) = s.moi(&up);
    assert_eq!(code, 2, "{out}");
    assert!(s.fixture.asked()[0].ends_with("Set devbox aside? [y/N] "), "{:?}", s.fixture.asked());
    assert_eq!(s.machine.incus(|incus| incus.instances.len()), 1);
    // yes: theirs is renamed, never deleted, and devbox makes its own
    s.fixture.answer("y");
    s.keep_the_settings();
    for answer in ["", "", "y"] {
        s.fixture.answer(answer); // no GitHub token, the DNS record stays the user's, apply
    }
    let (code, out) = s.moi(&up);
    assert_eq!(code, 0, "{out}");
    s.machine.incus(|incus| {
        assert_eq!(incus.instances.keys().collect::<Vec<_>>(), ["devbox", "devbox-old"]);
        assert_eq!(incus.instances["devbox-old"].config.get("user.kept").map(String::as_str), Some("theirs"));
    });
}

#[test]
fn a_vm_that_devbox_toml_names_is_used_not_recreated() {
    use devbox_core::fake::FakeInstance;
    let s = server("devbox-named-vm");
    // what a restore leaves: devbox's configuration, and the instance it names, with no mark of devbox's
    s.write(
        "/etc/devbox/devbox.toml",
        &golden("devbox.toml").replace("manager = \"none\"", "manager = \"moi\""),
        0o644,
    );
    s.machine.incus(|incus| {
        incus.instances.insert("devbox".to_owned(), FakeInstance::stopped());
    });
    let (code, plan) = s.moi(&["devbox", "up", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    common::assert_golden(&mine("plan-named-vm.txt"), &plan);
    assert!(plan.contains(". Incus instance\n") && !plan.contains("+ create devbox"), "{plan}");
    assert!(
        plan.contains("/etc/moi/firewall/rules4.txt (moi's rules file, applied by moi with its rollback)"),
        "{plan}"
    );
    // the settings a later `up` may name: the user in the VM, the dotfiles, a release
    let (code, named) = s.moi(&[
        "devbox",
        "up",
        "--instance",
        "devbox",
        "--user",
        "dev",
        "--dotfiles",
        "git@github.com:example/dotfiles",
        "--release",
        "v1.0.0-rc.3",
        "--dry-run",
    ]);
    assert_eq!(code, 0, "{named}");
    assert!(named.contains("git@github.com:example/dotfiles"), "{named}");
}

// ---------------------------------------------------------------------------------------------- DNS

const SSH_HOST: &str = "devbox.example.com";

/// atlas with a Cloudflare API token that may edit DNS in the zone example.com.
fn with_cloudflare(test: &str) -> (Server, cloudflare::FakeCloudflare) {
    let s = server(test);
    let api = cloudflare::FakeCloudflare::new();
    api.serve(&s.fixture);
    let secrets = s.read("/etc/moi/secrets.toml");
    s.write(
        "/etc/moi/secrets.toml",
        &format!("{secrets}cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN),
        0o600,
    );
    (s, api)
}

impl Server {
    fn db(&self) -> cestmoi::state::db::Db {
        cestmoi::state::StateDir::new("/var/lib/moi").open_db(self.host.as_ref()).unwrap()
    }

    /// The public address changes: what `https://api.ipify.org` answers from now on.
    fn public_address(&self, address: &'static str) {
        self.machine.program("curl", move |command| {
            (command.args.last().map(String::as_str) == Some("https://api.ipify.org"))
                .then(|| printed(address))
                .flatten()
        });
    }

    /// One run of the daemon's `devbox:dns` job.
    fn dns_job(&self) -> Result<String, String> {
        let api =
            cestmoi::cloudflare::Api::new(&self.host, cestmoi::config::Secret::new(cloudflare::API_TOKEN.to_string()));
        devbox::dns::keep_current(&self.host, &api, &self.db())
    }
}

#[test]
fn up_makes_the_ssh_hosts_record_the_daemon_keeps_it_current_and_down_takes_it_away() {
    let (s, api) = with_cloudflare("devbox-dns-create");
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains("10. From the internet\n    moi's: the DNS records of dev.example.com and code.example.com, their routes, and what stands in front of them\n    left to you: on your router's DHCP page (\"address reservation\", \"static lease\" or \"DHCP binding\"), reserve this server's address for this server, so that the forwarding still leads to it after the router or the server restarts\n    left to you: on your router's port forwarding page, forward TCP port 22 (external) to this server's port 2222 (`hostname -I` on the server shows its address)\n    On your router: forward TCP port 22 to this server's port 2222\n"), "{plan}");
    assert!(plan.contains("\n    + moi: create A devbox.example.com → 203.0.113.7 in the Cloudflare zone example.com, DNS only (not proxied), commented \"managed by moi (devbox)\"; the daemon keeps it current\n"), "{plan}");
    assert!(api.changes().is_empty(), "a dry run changes nothing");
    // the step stands in the place of devbox's own line and counts as one change more. Both are found
    // by devbox's wording: were that to change, moi's step would be gone without a word, and this fails
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{config}\n[devbox]\ndns = \"off\"\n"), 0o644);
    let (_, theirs) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    s.write("/etc/moi/moi.toml", &config, 0o644);
    let changes = |text: &str| -> usize {
        let last = text.lines().last().unwrap();
        last.strip_suffix(" changes.").unwrap_or_else(|| panic!("{last}")).parse().unwrap()
    };
    assert_eq!(
        theirs
            .lines()
            .filter(|l| l.starts_with("    left to you: at your DNS provider: an A record for devbox.example.com "))
            .count(),
        1
    );
    assert!(!plan.contains("left to you: at your DNS provider"), "{plan}");
    assert_eq!(changes(&plan), changes(&theirs) + 1);
    assert_eq!(plan.lines().count(), theirs.lines().count(), "one line for one line");

    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat(&out).contains("- DNS record A devbox.example.com: none: the zone had none → A 203.0.113.7, DNS only"),
        "{out}"
    );
    let records = api.records_of(SSH_HOST);
    assert_eq!(records.len(), 1);
    assert_eq!(
        (&records[0]["type"], &records[0]["content"], &records[0]["proxied"], &records[0]["comment"]),
        (
            &serde_json::json!("A"),
            &serde_json::json!("203.0.113.7"),
            &serde_json::json!(false),
            &serde_json::json!(devbox::dns::COMMENT)
        )
    );
    // again: in place, nothing to do
    let (code, again) = s.moi(&["devbox", "up"]);
    assert_eq!(code, 0, "{again}");
    assert!(
        again.contains("    ok: moi: A devbox.example.com → 203.0.113.7, DNS only, kept current by moi's daemon\n"),
        "{again}"
    );
    // devbox's part is in place: what is left is moi's own, which this fixture cannot make (the
    // two public names, the push monitor), said again
    let left: Vec<&str> = again.lines().filter(|line| line.trim_start().starts_with('+')).collect();
    assert_eq!(
        left,
        [
            "    + moi: make https://dev.example.com a public name of its own, only for you, to http://172.19.0.1:8080",
            "    + moi: make https://code.example.com a public name of its own, only for you, to http://172.19.0.1:8080",
            "    + moi: an Uptime Kuma push monitor \"Devbox Updates\" (heartbeat interval 26 h), which every update reports to"
        ],
        "{again}"
    );

    // the daemon runs the job, every 10 minutes
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap();
    assert!(daemon.jobs().iter().any(|j| j.name == "devbox:dns"));
    assert_eq!(s.dns_job(), Ok("devbox.example.com points at this server".to_string()));
    s.public_address("198.51.100.20");
    assert_eq!(s.dns_job(), Ok("devbox dns: 203.0.113.7 → 198.51.100.20".to_string()));
    assert_eq!(api.records_of(SSH_HOST)[0]["content"], "198.51.100.20");

    // down: the record moi made goes
    let (code, would) = s.moi(&["devbox", "down", "--dry-run"]);
    assert_eq!(code, 0, "{would}");
    assert!(
        flat(&would)
            .contains("would change DNS record A devbox.example.com: moi's, on this server's public address → gone"),
        "{would}"
    );
    assert_eq!(api.records_of(SSH_HOST).len(), 1);
    let (code, out) = s.moi(&["devbox", "down", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&out).contains("- DNS record A devbox.example.com: moi's, on this server's public address → gone"),
        "{out}"
    );
    assert!(api.records_of(SSH_HOST).is_empty());
    assert_eq!(s.dns_job(), Ok("no record of devbox's is moi's to keep".to_string()));
}

/// What `up` asks about one record on the SSH host's name that moi did not make.
fn replace_question(theirs: &str, would: &str) -> String {
    cestmoi::devbox::dns::question("devbox.example.com", &[theirs.to_string()], &[would.to_string()])
        .render(cestmoi::talk::hint(false), cestmoi::talk::width())
}

const UP_AT_A_TERMINAL: [&str; 4] = ["devbox", "up", "--domain", "example.com"];

#[test]
fn a_record_that_is_not_mois_is_left_alone_without_an_answer_and_up_goes_on() {
    let theirs = serde_json::json!({ "type": "A", "name": SSH_HOST, "content": "192.0.2.1", "proxied": true, "ttl": 1, "comment": "ddns" });
    let stays = "    left to you: the DNS record of devbox.example.com stays yours, because moi did not make it: it is A 192.0.2.1, proxied, comment \"ddns\"; it should be A 203.0.113.7, DNS only (not proxied), and follow this server's address\n      moi keeps it for you once it may replace it: `moi devbox up` at a terminal asks, and Enter there leaves it to you\n";
    // --yes and a dry run: not asked, nothing changed at Cloudflare, and `up` goes on
    let (s, api) = with_cloudflare("devbox-dns-foreign-yes");
    api.add(theirs.clone());
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains(stays), "{plan}");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(stays), "{out}");
    assert!(s.fixture.asked().is_empty() && api.changes().is_empty(), "{:?}", api.changes());
    assert!(s.host.exists(Path::new("/etc/devbox/devbox.toml")), "devbox is set up all the same");
    assert_eq!(devbox::dns::kept(&s.db()), None, "and the record is not moi's to keep");
    // nor does `down` touch it
    assert_eq!(s.moi(&["devbox", "down", "--yes"]).0, 0);
    assert!(api.changes().is_empty());

    // nobody at a terminal: not asked, nothing changed
    let (s, api) = with_cloudflare("devbox-dns-foreign-nobody");
    api.add(theirs.clone());
    let (code, out) = s.moi(&UP_AT_A_TERMINAL);
    assert_eq!(code, 0, "{out}");
    assert!(!s.fixture.asked().iter().any(|q| q.contains("Replace")), "{:?}", s.fixture.asked());
    assert!(out.contains(stays) && api.changes().is_empty(), "{out}");

    // the answer no: the same, and devbox is set up
    let (s, api) = with_cloudflare("devbox-dns-foreign-no");
    api.add(theirs.clone());
    s.keep_the_settings();
    for answer in ["", "n", "y"] {
        s.fixture.answer(answer); // no GitHub token; the record: no; apply
    }
    let (code, out) = s.moi(&UP_AT_A_TERMINAL);
    assert_eq!(code, 0, "{out}");
    let question = replace_question(
        "A 192.0.2.1, proxied, comment \"ddns\"",
        "~ moi: replace A devbox.example.com (A 192.0.2.1, proxied, comment \"ddns\"): DNS only → 203.0.113.7, commented \"managed by moi (devbox)\"; it is moi's from then on, and the daemon keeps it current",
    );
    let asked = s.asked_from(0);
    assert_eq!(asked[..2], [TOKEN_QUESTION.to_string(), question]);
    assert!(asked[2].starts_with("\nThe plan above\n  Now:      ") && asked[2].ends_with(APPLY), "{asked:?}");
    assert!(out.contains(stays) && api.changes().is_empty(), "{out}");
    assert!(s.host.exists(Path::new("/etc/devbox/devbox.toml")));

    // a record that is right already is the user's too: moi takes nothing by itself
    let (s, api) = with_cloudflare("devbox-dns-foreign-right");
    api.add(serde_json::json!({ "type": "A", "name": SSH_HOST, "content": "203.0.113.7", "proxied": false, "ttl": 1 }));
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(
            "stays yours, because moi did not make it: it is A 203.0.113.7; it should be A 203.0.113.7, DNS only"
        ),
        "{out}"
    );
    assert!(api.changes().is_empty() && devbox::dns::kept(&s.db()).is_none());

    // [devbox] dns = "cloudflare" says the record is moi's to keep: there it is a STOP
    let (s, api) = with_cloudflare("devbox-dns-foreign-explicit");
    api.add(theirs);
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{config}\n[devbox]\ndns = \"cloudflare\"\n"), 0o644);
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("STOP: devbox.example.com has a record that is not moi's (A 192.0.2.1, proxied, comment \"ddns\"), and [devbox] dns = \"cloudflare\" says that moi keeps it (A 203.0.113.7, DNS only): `moi devbox up` at a terminal asks whether moi may replace it"), "{out}");
    assert!(out.ends_with("Nothing was changed."), "{out}");
    assert!(api.changes().is_empty() && !s.host.exists(Path::new("/etc/devbox/devbox.toml")), "nothing changed at all");
}

#[test]
fn with_the_owners_yes_the_record_becomes_mois_in_place_and_down_deletes_it() {
    let (s, api) = with_cloudflare("devbox-dns-replace");
    let id = api.add(serde_json::json!({ "type": "A", "name": SSH_HOST, "content": "192.0.2.1", "proxied": true, "ttl": 1, "comment": "ddns" }));
    s.keep_the_settings();
    for answer in ["", "y", "y"] {
        s.fixture.answer(answer); // no GitHub token; the record: yes; apply
    }
    let (code, out) = s.moi(&UP_AT_A_TERMINAL);
    assert_eq!(code, 0, "{out}");
    // the plan says what happens, after the answer
    assert!(out.contains("    ~ moi: replace A devbox.example.com (A 192.0.2.1, proxied, comment \"ddns\"), as you agreed: DNS only → 203.0.113.7, commented \"managed by moi (devbox)\"; it is moi's from then on, and the daemon keeps it current\n"), "{out}");
    assert!(
        out.split_whitespace().collect::<Vec<_>>().join(" ").contains(
            "- DNS record A devbox.example.com: A 192.0.2.1, proxied, comment \"ddns\" → A 203.0.113.7, DNS only"
        ),
        "{out}"
    );
    assert_eq!(s.fixture.asked().iter().filter(|q| q.ends_with("Replace it? [y/N] ")).count(), 1);
    // changed in place: the same record, so the name never stopped resolving
    assert_eq!(
        api.changes(),
        [format!("PATCH /client/v4/zones/{}/dns_records/{id}", cloudflare::ZONE)],
        "{:?}",
        api.changes()
    );
    let records = api.records_of(SSH_HOST);
    assert_eq!(
        (&records[0]["id"], &records[0]["content"], &records[0]["proxied"], &records[0]["comment"]),
        (
            &serde_json::json!(id),
            &serde_json::json!("203.0.113.7"),
            &serde_json::json!(false),
            &serde_json::json!(devbox::dns::COMMENT)
        )
    );
    // moi's from then on: kept current, not asked about again, and deleted by `down` — nothing is put back
    s.public_address("198.51.100.20");
    assert_eq!(s.dns_job(), Ok("devbox dns: 203.0.113.7 → 198.51.100.20".to_string()));
    let asked = s.fixture.asked().len();
    let (code, again) = s.moi(&["devbox", "up"]);
    assert_eq!(code, 0, "{again}");
    assert!(
        again.contains("    ok: moi: A devbox.example.com → 198.51.100.20, DNS only, kept current by moi's daemon\n"),
        "{again}"
    );
    assert!(!s.fixture.asked()[asked..].iter().any(|q| q.contains("Replace")));
    let (code, out) = s.moi(&["devbox", "down", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("- DNS record A devbox.example.com: moi's, on this server's public address → gone"),
        "{out}"
    );
    assert!(api.records_of(SSH_HOST).is_empty());
    assert_eq!(devbox::dns::kept(&s.db()), None);
}

#[test]
fn a_cname_goes_before_the_record_is_made_and_other_address_records_go_too() {
    // a CNAME: no address record can stand next to it, so it is deleted first
    let (s, api) = with_cloudflare("devbox-dns-cname");
    let cname = api.add(serde_json::json!({ "type": "CNAME", "name": SSH_HOST, "content": "home.example.net", "proxied": false, "ttl": 1 }));
    // without an answer it stays, and the plan says what it is
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains("stays yours, because moi did not make it: it is CNAME home.example.net; it should be A 203.0.113.7, DNS only"), "{plan}");
    s.keep_the_settings();
    for answer in ["", "y", "y"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&UP_AT_A_TERMINAL);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked().contains(&replace_question(
        "CNAME home.example.net",
        "- moi: delete CNAME devbox.example.com (CNAME home.example.net): an address record cannot stand next to a CNAME"
    )), "{:?}", s.fixture.asked());
    assert!(out.contains("    - moi: delete CNAME devbox.example.com (CNAME home.example.net), as you agreed: an address record cannot stand next to a CNAME\n    + moi: create A devbox.example.com → 203.0.113.7 in the Cloudflare zone example.com"), "{out}");
    assert_eq!(
        api.changes(),
        [
            format!("DELETE /client/v4/zones/{}/dns_records/{cname}", cloudflare::ZONE),
            format!("POST /client/v4/zones/{}/dns_records", cloudflare::ZONE)
        ]
    );
    let records = api.records_of(SSH_HOST);
    assert_eq!(
        (records.len(), &records[0]["type"], &records[0]["content"]),
        (1, &serde_json::json!("A"), &serde_json::json!("203.0.113.7"))
    );

    // two address records and one of the other family: one is changed in place, the others go, or the
    // name would still answer with an old address
    let (s, api) = with_cloudflare("devbox-dns-several");
    let first = api
        .add(serde_json::json!({ "type": "A", "name": SSH_HOST, "content": "192.0.2.1", "proxied": false, "ttl": 1 }));
    let second = api
        .add(serde_json::json!({ "type": "A", "name": SSH_HOST, "content": "192.0.2.2", "proxied": false, "ttl": 1 }));
    let v6 = api.add(
        serde_json::json!({ "type": "AAAA", "name": SSH_HOST, "content": "2001:db8::2", "proxied": false, "ttl": 1 }),
    );
    s.keep_the_settings();
    for answer in ["", "y", "y"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&UP_AT_A_TERMINAL);
    assert_eq!(code, 0, "{out}");
    assert!(
        s.fixture.asked().iter().any(|q| q.starts_with("\ndevbox.example.com has DNS records that moi did not make\n")
            && q.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("devbox.example.com answers with A 192.0.2.1; A 192.0.2.2; AAAA 2001:db8::2 today")
            && q.ends_with("Replace them? [y/N] ")),
        "{:?}",
        s.fixture.asked()
    );
    let zone = cloudflare::ZONE;
    assert_eq!(
        api.changes(),
        [
            format!("PATCH /client/v4/zones/{zone}/dns_records/{first}"),
            format!("DELETE /client/v4/zones/{zone}/dns_records/{second}"),
            format!("DELETE /client/v4/zones/{zone}/dns_records/{v6}")
        ]
    );
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("- DNS record devbox.example.com: A 192.0.2.2 → gone")
            && flat.contains("- DNS record devbox.example.com: AAAA 2001:db8::2 → gone"),
        "{out}"
    );
    let kept = devbox::dns::kept(&s.db()).unwrap();
    assert_eq!(kept.records, [devbox::dns::KeptRecord { id: first, kind: "A".to_string() }]);
}

#[test]
fn a_proxied_wildcard_that_answers_for_the_name_is_named() {
    let (s, api) = with_cloudflare("devbox-dns-wildcard");
    api.add(
        serde_json::json!({ "type": "A", "name": "*.example.com", "content": "192.0.2.9", "proxied": true, "ttl": 1 }),
    );
    let (_, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert!(plan.contains("    the proxied wildcard *.example.com (A 192.0.2.9, proxied) answers for devbox.example.com now; the record of its own overrides it for devbox.example.com alone\n"), "{plan}");
}

#[test]
fn up_asks_for_a_cloudflare_token_where_it_needs_one_and_keeps_the_one_that_works() {
    let up = ["devbox", "up", "--domain", "example.com"];
    // none yet: the wrong one is said and asked for again, the right one stored and used
    let (s, api) = with_cloudflare("devbox-dns-ask");
    let secrets = s.read("/etc/moi/secrets.toml");
    let token_line = format!("cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN);
    s.write("/etc/moi/secrets.toml", &secrets.replace(&token_line, ""), 0o600);
    s.keep_the_settings();
    for answer in ["", "FAKE-wrong", cloudflare::API_TOKEN, "y"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&up);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked_secret();
    assert_eq!(asked[1], dns_question(NO_TOKEN_YET));
    // asked again, the same question, with what was wrong with the one typed
    assert!(
        asked[2].starts_with("\nA Cloudflare API token, for the DNS record devbox.example.com\n")
            && asked[2]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("The one typed does not work: Cloudflare does not accept the token."),
        "{}",
        asked[2]
    );
    assert!(
        out.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("- DNS record A devbox.example.com: none: the zone had none → A 203.0.113.7, DNS only"),
        "{out}"
    );
    assert_eq!(api.records_of(SSH_HOST).len(), 1);
    assert!(s.read("/etc/moi/secrets.toml").contains(&token_line));

    // down without it any more: asked for as well
    s.write("/etc/moi/secrets.toml", &secrets.replace(&token_line, ""), 0o600);
    s.fixture.answer(cloudflare::API_TOKEN);
    let (code, out) = s.moi(&["devbox", "down", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(api.records_of(SSH_HOST).is_empty());

    // a token that cannot see the zone: a dry run says why moi leaves the record, `up` asks
    let (s, api) = with_cloudflare("devbox-dns-no-zone");
    api.state().may_edit_dns = false;
    let why = "the token cannot see the zone of devbox.example.com: it needs Zone → DNS → Edit, with that zone among its Zone Resources";
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(plan.contains(&format!("    left to you: at your DNS provider: an A record for devbox.example.com with the address 203.0.113.7, DNS only (not proxied); if that address changes, a DDNS updater keeps the record current\n      moi does this for you with a Cloudflare API token: {why}. `moi devbox up` at a terminal asks for one, and Enter there leaves the record to you\n")), "{plan}");
    assert!(s.fixture.asked().is_empty(), "a dry run asks nothing");
    // at a terminal: the steps that give the stored token the permission (its value stays), then a choice
    s.keep_the_settings();
    for answer in ["", "3"] {
        s.fixture.answer(answer); // no GitHub token; leave the record to me
    }
    let (_, out) = s.moi(&up);
    let asked = s.fixture.asked();
    let choice =
        asked.iter().find(|q| q.contains("The Cloudflare API token moi has, for the DNS record devbox.example.com"));
    assert!(
        choice.is_some_and(
            |q| q.contains("At Cloudflare: give the token moi has") && q.contains("  1. Try the token again")
        ),
        "{asked:?}\n{out}"
    );
    assert!(api.changes().is_empty(), "left to the user: {out}");
}

#[test]
fn without_a_token_or_with_dns_off_the_record_stays_the_owners() {
    // no token: devbox's own words
    let s = server("devbox-dns-none");
    let (_, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert!(plan.contains("left to you: at your DNS provider: an A record for devbox.example.com"), "{plan}");
    // off: the same, and Cloudflare is not asked
    let (s, api) = with_cloudflare("devbox-dns-off");
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{config}\n[devbox]\ndns = \"off\"\n"), 0o644);
    let (_, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert!(plan.contains("left to you: at your DNS provider: an A record for devbox.example.com"), "{plan}");
    assert!(api.state().requests.is_empty());
    // "cloudflare" without a token: a STOP
    let s = server("devbox-dns-explicit");
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{config}\n[devbox]\ndns = \"cloudflare\"\n"), 0o644);
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("STOP: [devbox] dns = \"cloudflare\" needs a Cloudflare API token with Zone → DNS → Edit"),
        "{out}"
    );
}

#[test]
fn the_job_says_so_when_the_token_may_no_longer_edit_dns() {
    let (s, api) = with_cloudflare("devbox-dns-forbidden");
    assert_eq!(s.up().0, 0);
    api.state().may_edit_dns = false;
    let said = s.dns_job().unwrap_err();
    assert_eq!(
        said,
        "devbox dns: the Cloudflare API token may no longer edit DNS (devbox.example.com): give it Zone → DNS → Edit"
    );
    // and with "auto", a token that cannot see the zone leaves the record to the user
    let (s, api) = with_cloudflare("devbox-dns-forbidden-auto");
    api.state().may_edit_dns = false;
    let (_, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--dry-run"]);
    assert!(plan.contains("left to you: at your DNS provider: an A record for devbox.example.com"), "{plan}");
}

#[test]
fn a_ddns_tool_writing_the_same_name_is_named() {
    let env = vec!["CLOUDFLARE_API_TOKEN=FAKE", "DOMAINS=home.example.com, devbox.example.com"];
    assert_eq!(
        devbox::dns::other_writers([("/ddns", "favonia/cloudflare-ddns:1.15.1", env.clone())], SSH_HOST),
        ["ddns"]
    );
    assert!(
        devbox::dns::other_writers(
            [("/ddns", "favonia/cloudflare-ddns:1.15.1", vec!["DOMAINS=home.example.com"])],
            SSH_HOST
        )
        .is_empty()
    );
    assert_eq!(
        devbox::dns::other_writers(
            [("cf", "oznu/cloudflare-ddns", vec!["ZONE=example.com", "SUBDOMAIN=devbox"])],
            SSH_HOST
        ),
        ["cf"]
    );
    assert!(devbox::dns::other_writers([("web", "nginx", env)], SSH_HOST).is_empty(), "only DDNS clients");
}

#[test]
fn the_audit_names_a_ddns_tool_that_fights_moi_over_the_record() {
    let (s, _api) = with_cloudflare("devbox-dns-audit");
    assert_eq!(s.up().0, 0);
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    // (a note of the full report: no one command of moi's closes it, so the terminal does not print it)
    let report = "/var/lib/moi/state/audit.md";
    s.moi(&["audit"]);
    let audit = s.read(report);
    assert!(!audit.contains("DDNS container"), "{audit}");
    // the DDNS stack is told to write the name too
    let containers = "/var/lib/moi/state/snapshot/docker/containers.json";
    let text = s.read(containers).replace("DOMAINS=home.example.com", "DOMAINS=home.example.com,devbox.example.com");
    s.write(containers, &text, 0o644);
    s.moi(&["audit"]);
    let audit = s.read(report);
    assert!(
        audit.contains(
            "the DDNS container `ddns` also writes `devbox.example.com`, whose record moi keeps (`[devbox] dns`)"
        ),
        "{audit}"
    );
}

#[test]
fn with_firewalld_in_charge_up_opens_the_gateways_ports_in_it_and_down_closes_only_those() {
    let s = server("devbox-firewalld");
    // firewalld runs, and moi manages no firewall of its own here
    let config = s.read("/etc/moi/moi.toml").replace("[firewall]\nmanage = true", "[firewall]\nmanage = false");
    s.write("/etc/moi/moi.toml", &config, 0o644);
    s.write("/usr/bin/firewall-cmd", "", 0o755);
    let rules_before = s.read("/etc/moi/firewall/rules4.txt");
    for (line, code, out) in [
        ("firewall-cmd --state", 0, "running\n"),
        ("ip -4 route show default", 0, "default via 192.0.2.1 dev enp1s0 proto dhcp\n"),
        (
            "ip -o -4 addr show",
            0,
            "2: enp1s0    inet 192.0.2.10/24 scope global enp1s0\n5: br-proxy    inet 172.19.0.1/16 scope global br-proxy\n",
        ),
        ("firewall-cmd --get-zone-of-interface=enp1s0", 0, "public\n"),
        ("firewall-cmd --get-zone-of-interface=br-proxy", 0, "docker\n"),
        ("firewall-cmd --get-default-zone", 0, "public\n"),
        ("firewall-cmd --permanent --zone=public --get-target", 0, "default\n"),
        ("firewall-cmd --permanent --zone=docker --get-target", 0, "ACCEPT\n"),
        ("firewall-cmd --permanent --zone=public --query-...", 1, "no\n"),
        ("firewall-cmd --zone=public --query-...", 1, "no\n"),
        ("firewall-cmd --permanent --zone=public --add-...", 0, "success\n"),
        ("firewall-cmd --zone=public --add-...", 0, "success\n"),
        ("firewall-cmd --permanent --zone=public --remove-...", 0, "success\n"),
        ("firewall-cmd --zone=public --remove-...", 0, "success\n"),
    ] {
        s.fixture.add_command(line, code, out);
    }
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let changes = |s: &Server| -> Vec<String> {
        s.fixture
            .commands_run()
            .into_iter()
            .filter(|c| c.starts_with("firewall-cmd") && (c.contains("--add-") || c.contains("--remove-")))
            .collect()
    };
    // the gateway's SSH port, from anywhere: for good and at once; no reload, no rule of moi's own
    assert_eq!(
        changes(&s),
        [
            "firewall-cmd --permanent --zone=public --add-port=2222/tcp",
            "firewall-cmd --zone=public --add-port=2222/tcp"
        ],
        "{out}"
    );
    assert!(!s.fixture.commands_run().iter().any(|c| c.contains("--reload") || c.contains("tables-restore")));
    assert_eq!(s.read("/etc/moi/firewall/rules4.txt"), rules_before);
    assert!(s.read("/etc/devbox/devbox.toml").contains("firewalld"), "{}", s.read("/etc/devbox/devbox.toml"));
    let (_, status) = s.moi(&["firewall", "status"]);
    assert!(status.contains("in charge: firewalld (zone public)") && status.contains("devbox"), "{status}");

    // down: what up opened is closed again, and nothing else
    s.fixture.add_command("firewall-cmd --permanent --zone=public --query-...", 0, "yes\n");
    s.fixture.add_command("firewall-cmd --zone=public --query-...", 0, "yes\n");
    let (code, out) = s.moi(&["devbox", "down", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        changes(&s)[2..],
        [
            "firewall-cmd --permanent --zone=public --remove-port=2222/tcp",
            "firewall-cmd --zone=public --remove-port=2222/tcp"
        ]
    );
}

#[test]
fn the_cleanup_reaches_devbox_and_an_up_without_the_flag_keeps_it() {
    let s = server("devbox-cleanup");
    assert_eq!(s.up().0, 0);
    let (code, out) = s.moi(&["devbox", "up", "--cleanup", "off", "--yes"]);
    assert!(code == 0 && out.contains("~ the cleanup after closed terminals in the devbox: on → off"), "{out}");
    assert!(s.read(devbox::CONFIG).contains("cleanup = false"));
    let (code, out) = s.moi(&["devbox", "up", "--yes"]);
    assert!(code == 0 && s.read(devbox::CONFIG).contains("cleanup = false"), "no flag is as it is: {out}");
    assert!(cli::parse(&["devbox", "up", "--cleanup", "sometimes"]).is_err());
}

#[test]
fn devboxs_new_health_sentences_reach_the_screen_word_for_word() {
    let s = server("devbox-new-sentences");
    assert_eq!(s.up().0, 0);
    let said = [
        "session cleanup failed: /home/alex/.cache is not writable",
        "disk use grew outside cleanup and its limits: 12 GiB in a day",
        "no sync has succeeded in 30 h while the devbox was awake",
    ];
    gateway_says(&s, &said);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    s.fixture.advance(std::time::Duration::from_secs(61));
    let facts = cestmoi::screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
    for sentence in said {
        let problem = facts.problems.iter().find(|p| p.what == format!("devbox: {sentence}"));
        assert_eq!(problem.map(|p| p.command.as_str()), Some("moi devbox doctor"), "{sentence}: {:?}", facts.problems);
    }
    let (_, status) = s.moi(&["status"]);
    for sentence in said {
        assert!(status.contains(&format!("\ndevbox: {sentence}\n")), "{status}");
    }
}

/// Where the router offers UPnP, moi's step stands in the place of devbox's router line, found by
/// devbox's own words: were they to change, devbox's line would stay and moi's step be gone.
#[test]
fn where_the_router_offers_upnp_mois_step_replaces_devboxs_router_line() {
    let s = server("devbox-upnp-plan");
    let gateway = igd::FakeIgd::new();
    gateway.serve(&s.fixture);
    let (code, plan) = s.moi(&["devbox", "up", "--domain", "example.com", "--router-port", "--dry-run"]);
    assert_eq!(code, 0, "{plan}");
    assert!(!plan.contains("left to you: on your router's port forwarding page"), "{plan}");
    assert!(
        plan.contains(
            "moi opens port 22 on the router (192.168.1.1, through UPnP) to this server's port 2222, then tries it from outside your home"
        ),
        "{plan}"
    );
}

/// Every line the screen promises, drawn through the binary's own path (`moi` alone), on a server
/// where each is there: devbox awake with its devices, a ban, a stopped daemon, a monitor paused
/// while its container is gone (with the day it goes), the router's port that does not reach the
/// devbox, a name that does not answer, and the recovery card's reminder.
#[test]
fn the_screen_through_moi_shows_every_line_it_promises() {
    let s = server("devbox-screen-all");
    assert_eq!(s.up().0, 0);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    let loaded = cestmoi::config::load(s.host.as_ref(), &paths).unwrap();
    let db = state.open_db(s.host.as_ref()).unwrap();
    let now = cestmoi::host::unix_seconds(s.host.now());
    let now_ms = now * 1000;
    gateway_answers(
        &s,
        "running",
        &[],
        Some(serde_json::json!({
            "v": 1, "state": "awake",
            "idle": { "idleMs": 120_000, "limitMs": 900_000, "sleepsAt": now_ms + 780_000,
                      "lastActivity": { "at": now_ms - 120_000, "kind": "ssh-vm", "detail": "typing in a terminal of the devbox (laptop)" } },
            "ssh": { "banned": 1, "bans": 1, "failures": 5, "bannedAddresses": [
                { "address": "198.51.100.7", "until": now_ms + 600_000, "after": "5 logins that failed: not a key of the devbox", "house": false }
            ] }
        })),
    );
    // a monitor moi paused two days ago, while AdGuard Home is gone
    let boot = s
        .host
        .read_to_string(Path::new("/proc/sys/kernel/random/boot_id"))
        .map(|id| id.trim().to_string())
        .unwrap_or_default();
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO monitor_bindings (owner, kuma_id, paused_by_moi, updated_at)
               VALUES ('adguard:dns', 41, 1, {now});
             INSERT INTO monitor_absences (owner, seen, total, boot, boot_total)
               VALUES ('adguard:dns', {now}, 172800, '{boot}', 172800);"
        ))
        .unwrap();
    db.set_setting("monitors.standing", &serde_json::json!({ "at": now, "reached": true, "failed": 0, "undecided": [], "alerts": ["email"], "watchdog": true }).to_string());
    // the router's port, which a try from outside did not get through
    db.set_setting(
        "devbox.router",
        &serde_json::json!({ "agreed": true, "problem": ["the router at 192.0.2.1 does not keep port 2222 for this server", now - 3_600] }).to_string(),
    );
    // a name that does not answer, as the daemon's look found it
    db.set_setting(
        "routes.wrong",
        &serde_json::json!([{ "name": "notes.example.com", "why": "its health path /_health answers 502", "fix": null }]).to_string(),
    );
    cestmoi::screen::write(&s.host, &loaded.config, &paths.config, &state, &loaded.masker, true).unwrap();
    // the daemon that wrote it has stopped since (init is seen, so a missing process says something)
    s.write("/proc/1/comm", "systemd\n", 0o444);
    let facts = s.read(cestmoi::screen::FACTS);
    let mut facts: serde_json::Value = serde_json::from_str(&facts).unwrap();
    facts["pid"] = serde_json::json!(424_242);
    s.write(cestmoi::screen::FACTS, &facts.to_string(), 0o644);
    let (code, screen) = s.moi(&[]);
    assert_eq!(code, 0, "{screen}");
    common::assert_golden(&mine("screen-every-line.txt"), &screen);
    for promised in [
        "awake, idle: sleeps at 10:26 EDT (in 13m)",
        "devbox's SSH has banned 198.51.100.7",
        "moi devbox ssh unban 198.51.100.7",
        "moi's service is stopped",
        "the monitor of AdGuard Home paused, deleted on",
        "does not keep port 2222",
        "notes.example.com",
        "the recovery card's secrets to keep elsewhere",
    ] {
        let flat = screen.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains(promised), "{promised} is missing:\n{screen}");
    }
}

/// A key into the devbox that nothing logged in with for two weeks waits for the user on the screen,
/// with the command that takes it away; `moi keep key:<name>` says it is meant to be there. One that
/// was used lately, and one that never was, say nothing.
#[test]
fn a_devbox_key_not_used_for_weeks_waits_on_the_screen_until_it_is_removed_or_kept() {
    let s = server("devbox-unused-key");
    assert_eq!(s.up().0, 0);
    s.write(KEYS, "ssh-ed25519 AAAAlaptopFAKEFAKEFAKE Ada's MacBook Pro paired 2026-09-22\nssh-rsa AAAAserverFAKEFAKE build server paired 2026-09-23\n", 0o640);
    let used = |days: u64| {
        let at = cestmoi::host::unix_seconds(s.host.now()) - i64::try_from(days).unwrap() * 86_400;
        let text = format!(r#"{{"v": 1, "keys": [{{"fingerprint": "SHA256:laptopFAKEFAKEFAKE", "at": {at}000}}]}}"#);
        s.write(&format!("{GATEWAY_SSH}/keys-used.json"), &text, 0o600);
    };
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    let waiting = || {
        let loaded = cestmoi::config::load(s.host.as_ref(), &paths).unwrap();
        let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
        let db = state.open_db(s.host.as_ref()).unwrap();
        let facts = cestmoi::screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
        let keys = facts.waiting.into_iter().filter(|w| w.what.contains("devbox key"));
        keys.map(|w| (w.what, w.command)).collect::<Vec<_>>()
    };
    used(13);
    assert_eq!(waiting(), []);
    used(36);
    let what = "the devbox key Ada's MacBook Pro, not used for 5 weeks (keep it, and say no more: `moi keep 'key:Ada'\\''s MacBook Pro'`): if its device is gone, take it away with";
    let remove = "moi devbox ssh keys remove 'Ada'\\''s MacBook Pro'";
    assert_eq!(waiting(), [(what.to_string(), remove.to_string())]);
    // not looked up again while no key file changed: listing runs ssh-keygen for every key
    let listed = |s: &Server| s.fixture.commands_run().iter().filter(|c| c.contains("ssh-keygen -l")).count();
    let before = listed(&s);
    assert_eq!(waiting().len(), 1);
    assert_eq!(listed(&s), before);

    // a name no key has is refused, and nothing is kept
    let (code, out) = s.moi(&["keep", "key:phone"]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("no key into the devbox is named phone") && out.contains("`moi devbox ssh keys` lists them"),
        "{out}"
    );

    let (code, out) = s.moi(&["keep", "key:Ada's MacBook Pro"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with(
            "kept as yours: the devbox key Ada's MacBook Pro. moi's screen says no more that it was not used"
        ),
        "{out}"
    );
    assert_eq!(waiting(), []);
    let (_, out) = s.moi(&["keep", "--list"]);
    assert!(out.contains("\n  the devbox key Ada's MacBook Pro\n"), "{out}");
    // its undo makes the screen say it again
    let (_, log) = s.moi(&["log", "devbox key"]);
    let code = log.split("moi undo ").nth(1).unwrap().split(['`', ' ', '\n']).next().unwrap().to_string();
    let (done, out) = s.moi(&["undo", &code, "--yes"]);
    assert_eq!(done, 0, "{code}: {out}");
    assert_eq!(waiting().len(), 1);

    // the command it names takes the key away, and with it the line and what was kept
    assert_eq!(s.moi(&["keep", "key:Ada's MacBook Pro"]).0, 0);
    let words = cestmoi::cli::split_words(remove.strip_prefix("moi ").unwrap());
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (code, out) = s.moi(&words);
    assert_eq!(code, 0, "{out}");
    assert_eq!(waiting(), []);
    let (_, out) = s.moi(&["keep", "--list"]);
    assert!(out.contains("Nothing is kept"), "{out}");
}

// --------------------------------------------------------------------- DevRex's and the editor's public names

/// A server with its domain at Cloudflare, moi's tunnel connected, and an answer behind the proxy.
fn with_a_domain(test: &str) -> (Server, cloudflare::FakeCloudflare) {
    let (s, api) = with_cloudflare(test);
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{config}\n[cloudflare]\ndomain = \"example.com\"\n"), 0o644);
    s.write(&cestmoi::cloudflare::tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    cloudflare::serve_metrics(&s.fixture, "127.0.0.1:20241", 4);
    // the proxy serves what moi's file says: 418 on a route's own probe path, else the app
    let host = s.host.clone();
    let proxy = Arc::new(move |_: &str, raw: &[u8]| {
        let text = String::from_utf8_lossy(raw);
        let path = text.split(' ').nth(1).unwrap_or_default().to_string();
        let name = text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or_default().trim().to_string();
        let file = host.read_to_string(Path::new(MOI_YML)).unwrap_or_default();
        let status = if file.contains(&format!("Host(`{name}`) && Path(`{path}`)")) {
            418
        } else if file.contains(&format!("Host(`{name}`)")) {
            200
        } else {
            404
        };
        format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
    });
    for door in ["127.0.0.1:80", "127.0.0.1:443"] {
        s.fixture.set_http_at(door, proxy.clone());
    }
    // the gateway, where it listens on this server
    let gateway = Arc::new(|_: &str, _: &[u8]| {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{HEALTH_OK}", HEALTH_OK.len())
            .into_bytes()
    });
    for at in ["127.0.0.1:8080", "172.19.0.1:8080"] {
        s.fixture.set_http_at(at, gateway.clone());
    }
    (s, api)
}

/// moi's file in the proxy's folder.
const MOI_YML: &str = "/etc/dokploy/traefik/dynamic/moi.yml";

impl Server {
    /// `up` at a terminal, every question answered.
    fn up_at_a_terminal(&self) {
        self.keep_the_settings();
        for answer in ["FAKEghpTOKENtyped0123456789", "y", "alex@example.com"] {
            self.fixture.answer(answer);
        }
        let (code, out) = self.moi(&UP_AT_A_TERMINAL);
        assert_eq!(code, 0, "{out}");
    }

    fn entry(&self, name: &str) -> Option<cestmoi::routes::Entry> {
        cestmoi::routes::Book::load(&self.db()).entry(name).cloned()
    }
}

/// What everybody reaches of a name, by the applications at Cloudflare that let everybody through.
fn open_to_all(api: &cloudflare::FakeCloudflare, name: &str) -> Vec<String> {
    let all = api.everything();
    let mut open: Vec<String> = all["apps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|app| {
            app["name"].as_str().is_some_and(|n| n.ends_with("API (moi)") || n.ends_with("Healthcheck (moi)"))
        })
        .flat_map(|app| app["destinations"].as_array().cloned().unwrap_or_default())
        .filter_map(|to| to["uri"].as_str().map(str::to_string))
        .filter(|uri| uri.starts_with(name))
        .collect();
    open.sort();
    open
}

#[test]
fn up_gives_devrex_and_the_editor_their_public_names_and_the_short_ones_at_home() {
    let (s, api) = with_a_domain("devbox-names");
    s.up_at_a_terminal();
    for (name, app, health) in
        [("dev.example.com", "DevRex", "/api/v1/health"), ("code.example.com", "devbox", "/__devbox/health")]
    {
        let entry = s.entry(name).unwrap_or_else(|| panic!("{name} has no public name"));
        assert_eq!((entry.app.as_str(), entry.who, entry.port()), (app, cestmoi::routes::Who::Me, 8080));
        assert_eq!(entry.health, health);
        assert_eq!(api.records_of(name).len(), 1, "{name}");
    }
    // only DevRex's API and its demo pass without the sign-in, and the health address of the other name
    assert_eq!(open_to_all(&api, "dev.example.com"), ["dev.example.com/api", "dev.example.com/demo"]);
    assert_eq!(open_to_all(&api, "code.example.com"), ["code.example.com/__devbox/health"]);
    // at home both short names lead to the public ones, where the passkey belongs
    let file = s.read(MOI_YML);
    for name in ["dev", "code"] {
        assert!(file.contains(&format!("Host(`{name}.home`)")), "{file}");
        assert!(file.contains(&format!("{{\"redirect\":\"https://{name}.example.com\"}}")), "{file}");
    }
    // one monitor asks the gateway: what fails for one name fails for both
    let rows = wanted_monitors(&s);
    let of = |owner: &str| rows.iter().filter(|d| d.owner == owner).count();
    assert_eq!((of("devbox"), of("route:dev.example.com"), of("route:code.example.com")), (1, 0, 0));
    // the app's page says both, and leads nowhere
    let page = devbox::for_app(&s.host, &config_of(&s), &s.db());
    assert_eq!(page["names"], serde_json::json!(["code.example.com", "dev.example.com"]));
    assert_eq!(page["home"], serde_json::json!(["code.home", "dev.home"]));

    // again: both are there, and nothing of them is made or asked
    let changes = api.changes().len();
    let asked = s.fixture.asked().len();
    let (code, again) = s.moi(&["devbox", "up", "--yes"]);
    assert_eq!(code, 0, "{again}");
    assert!(again.contains("moi: https://dev.example.com is a public name of moi's, only for you"), "{again}");
    assert_eq!((api.changes().len(), s.fixture.asked().len()), (changes, asked), "{again}");

    // what the user changed of a name stays as he left it
    let (code, out) = s.moi(&["route", "edit", "dev.example.com", "--public", "/api"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.moi(&["devbox", "up", "--yes"]).0, 0);
    assert_eq!(s.entry("dev.example.com").unwrap().open, ["/api"]);

    // `down`: the names at home go
    let (code, out) = s.moi(&["devbox", "down", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let file = s.read(MOI_YML);
    assert!(!file.contains("dev.home") && !file.contains("code.home"), "{file}");
}

/// The server as devbox 1 left it: its release, no DevRex, and the editor's name with the pairing page
/// open to everybody. The newest release is devbox 2, whose own `up` says where DevRex is, and goes
/// back unless DevRex's name leads here already.
fn with_devbox_1(test: &str) -> (Server, cloudflare::FakeCloudflare) {
    let (s, api) = with_a_domain(test);
    s.up_at_a_terminal();
    let (code, out) = s.moi(&["route", "remove", "dev.example.com"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = s.moi(&["route", "edit", "code.example.com", "--public", "/__devbox/pair/*"]);
    assert_eq!(code, 0, "{out}");
    s.with_house(|cx, docker| {
        cestmoi::house::gateway_remove(cx, docker, cestmoi::house::Gateway::Dev);
    });
    let places = s.read("/etc/devbox/dev.json");
    s.host.remove_file(Path::new("/etc/devbox/dev.json")).unwrap();
    let current = Path::new("/usr/local/lib/devbox/current");
    s.host.remove_file(current).unwrap();
    s.host.symlink(Path::new("releases/v1.23.0"), current).unwrap();
    let files = [("devbox-linux-amd64", "FAKE devbox 2"), ("devbox-gateway-linux-amd64", "FAKE gateway 2")];
    let sums: String =
        files.iter().map(|(name, text)| format!("{}  {name}\n", devbox_core::sha256::hex(text.as_bytes()))).collect();
    s.machine.program("curl", move |command| {
        let url = command.args.last()?;
        if url.contains("/releases?per_page=") {
            return printed(r#"[{"tag_name": "v2.3.0"}, {"tag_name": "v1.23.0"}]"#);
        }
        let file = url.strip_prefix("https://github.com/prabhask5/devbox/releases/download/v2.3.0/")?;
        if file == "SHA256SUMS" { printed(&sums) } else { printed(files.iter().find(|(name, _)| *name == file)?.1) }
    });
    for program in ["rm", "gh"] {
        s.machine.prints(program, "");
    }
    let host = s.host.clone();
    s.machine.program("/usr/local/lib/devbox/current/devbox", move |command| {
        assert_eq!(command.args, ["up", "--yes", "--keep-asleep"]);
        if !host.read_to_string(Path::new(MOI_YML)).unwrap().contains("Host(`dev.example.com`)") {
            return failed(2);
        }
        host.write(Path::new("/etc/devbox/dev.json"), places.as_bytes(), 0o640).unwrap();
        printed("")
    });
    (s, api)
}

impl Server {
    fn with_house(&self, f: impl Fn(&cestmoi::routes::Cx<'_>, &cestmoi::docker::Docker)) {
        let loaded =
            cestmoi::config::load(self.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
                .unwrap();
        let state = cestmoi::state::StateDir::new("/var/lib/moi");
        let db = self.db();
        let cx = cestmoi::routes::Cx { host: &self.host, loaded: &loaded, state: &state, db: &db };
        f(&cx, &cestmoi::docker::Docker::new(self.host.clone()));
    }

    fn release(&self) -> String {
        self.host.read_link(Path::new("/usr/local/lib/devbox/current")).unwrap().display().to_string()
    }
}

#[test]
fn an_update_from_devbox_1_makes_devrexs_public_name_first() {
    let (s, api) = with_devbox_1("devbox-from-1");
    // until then the screen says what to run, and no monitor asks an address nobody answers at
    let waiting = |s: &Server| {
        let config = config_of(s);
        let state = cestmoi::state::StateDir::new("/var/lib/moi");
        let facts =
            cestmoi::screen::gather(&s.host, &config, &state, &s.db(), &cestmoi::redact::Masker::new(Vec::new()));
        facts.waiting.into_iter().filter(|w| w.command == "moi devbox update").map(|w| w.what).collect::<Vec<_>>()
    };
    assert_eq!(
        waiting(&s),
        ["devbox v1.23.0 is installed; the next one brings DevRex, whose public name moi makes with"]
    );
    assert!(!wanted_monitors(&s).iter().any(|d| d.owner == "devbox"), "left as it is in Uptime Kuma");

    // a no changes nothing, at Cloudflare neither
    let changes = api.changes().len();
    s.fixture.answer("n");
    let (code, out) = s.moi(&["devbox", "update"]);
    assert!(code == 0 && out.ends_with("Nothing was changed.\n"), "{out}");
    assert_eq!((api.changes().len(), s.release().as_str()), (changes, "releases/v1.23.0"));
    let question = s.fixture.asked().last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(question.contains("If yes: first, moi makes https://dev.example.com a public name, for DevRex, the app devbox 2 brings, behind the sign-in that lets only you in (/api and /demo stay open"), "{question}");
    assert!(question.contains("Then v2.3.0 is installed and set up"), "{question}");

    // a yes: the name, then the release, then the rest of moi's part
    s.fixture.answer("y");
    let (code, out) = s.moi(&["devbox", "update"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.release(), "releases/v2.3.0", "{out}");
    let dev = s.entry("dev.example.com").expect("DevRex's public name");
    assert_eq!((dev.app.as_str(), dev.health.as_str()), ("DevRex", "/api/v1/health"));
    assert_eq!(open_to_all(&api, "dev.example.com"), ["dev.example.com/api", "dev.example.com/demo"]);
    // the pairing page is gone, and nothing of the editor's name is open for it any more
    assert_eq!(open_to_all(&api, "code.example.com"), ["code.example.com/__devbox/health"]);
    assert!(s.read(MOI_YML).contains("Host(`dev.home`)"));
    assert!(wanted_monitors(&s).iter().any(|d| d.owner == "devbox"));
    assert!(waiting(&s).is_empty());
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("because devbox's gateway answers") && !flat.contains("because you changed it with"),
        "{out}"
    );
    assert!(out.contains("moi: snapshot and CONTEXT.md updated"), "{out}");
}

#[test]
fn up_on_a_server_of_devbox_1_updates_it_first_and_a_name_that_cannot_be_made_changes_nothing() {
    let (s, _api) = with_devbox_1("devbox-from-1-up");
    // what sets devbox up is this devbox's: not before the release is
    let (code, out) = s.moi(&["devbox", "doctor", "--fix"]);
    assert!(code == 2 && out.contains("`moi devbox update` installs it. Nothing was changed."), "{out}");
    let (code, out) = s.moi(&["devbox", "up", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("devbox v1.23.0 is installed on this server, and this moi sets up devbox "), "{out}");
    assert_eq!(s.release(), "releases/v2.3.0");
    assert!(s.entry("dev.example.com").is_some() && out.contains(" 1. Preflight"), "{out}");

    let (s, api) = with_devbox_1("devbox-from-1-refused");
    let secrets = s.read("/etc/moi/secrets.toml").replace(cloudflare::API_TOKEN, "FAKE-a-token-that-was-deleted");
    s.write("/etc/moi/secrets.toml", &secrets, 0o600);
    let changes = api.changes().len();
    let (code, out) = s.moi(&["devbox", "update", "--yes"]);
    assert!(
        code == 2 && out.contains("https://dev.example.com could not be made, and devbox stays as it is: "),
        "{out}"
    );
    assert_eq!((api.changes().len(), s.release().as_str()), (changes, "releases/v1.23.0"));
}
