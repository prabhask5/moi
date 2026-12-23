//! The firewall that is there, and SELinux (ARCHITECTURE.md § Firewalls and SELinux): who is in
//! charge, the one interface for letting a port in over moi's rules file, firewalld and ufw, and the
//! labels of what moi writes. The fixtures are the systems of § The system with a case layered over
//! them: `firewalld` (active), `ufw` (active), `selinux` (on).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::config::{self, Paths};
use cestmoi::firewall::ports::{self, Charge, Port};
use cestmoi::firewall::{file, ufw};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::selinux;
use cestmoi::state::StateDir;

fn case(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cases").join(name)
}

/// A system of § The system with cases over it and somewhere to write.
fn machine(test: &str, system: &str, cases: &[&str]) -> Arc<FixtureHost> {
    machine_of(test, system, cases, true)
}

/// … with a first configuration written (`configure`), or the one the fixture has.
fn machine_of(test: &str, system: &str, cases: &[&str], configure: bool) -> Arc<FixtureHost> {
    let mut fixture = FixtureHost::open(&common::fixture_dir(system)).unwrap();
    for name in cases {
        fixture = fixture.with_case(&case(name)).unwrap();
    }
    let fixture = Arc::new(fixture.with_overlay(&common::scratch(test)).unwrap());
    if configure {
        common::write_config(&fixture, "[server]\nname = \"box\"\n", None);
    }
    if cases.contains(&"firewalld") {
        for change in [
            "--permanent --zone=public --add-",
            "--zone=public --add-",
            "--permanent --zone=public --remove-",
            "--zone=public --remove-",
        ] {
            fixture.add_command(&format!("firewall-cmd {change}..."), 0, "success\n");
        }
    }
    fixture
}

fn moi(host: &Arc<FixtureHost>, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    let as_host: Arc<dyn Host> = host.clone();
    match cli::execute(&cli::parse(args).unwrap(), as_host, &mut out) {
        Ok(()) => (0, String::from_utf8(out).unwrap()),
        Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
        Err(e) => (e.exit_code(), e.to_string()),
    }
}

fn firewall_cmd(host: &FixtureHost) -> Vec<String> {
    host.commands_run()
        .into_iter()
        .filter(|c| c.starts_with("firewall-cmd") && (c.contains("--add-") || c.contains("--remove-")))
        .collect()
}

/// firewalld answers a query about `item` in `zone` with `permanent` and `runtime` (0: it has it).
fn firewalld_has(host: &FixtureHost, zone: &str, item: &str, permanent: bool, runtime: bool) {
    host.add_command(&format!("firewall-cmd --permanent --zone={zone} --query-{item}"), i32::from(!permanent), "");
    host.add_command(&format!("firewall-cmd --zone={zone} --query-{item}"), i32::from(!runtime), "");
}

#[test]
fn a_firewall_that_runs_is_in_charge_and_moi_applies_no_rules_of_its_own() {
    let fedora = machine("ports-in-charge-firewalld", "fedora", &["firewalld"]);
    assert_eq!(ports::in_charge(fedora.as_ref(), None), Charge::Firewalld);
    let ubuntu = machine("ports-in-charge-ufw", "minimal", &["ufw"]);
    assert_eq!(ports::in_charge(ubuntu.as_ref(), None), Charge::Ufw);
    // installed and not running is not in charge
    let stopped = machine("ports-in-charge-stopped", "fedora", &["firewalld"]);
    stopped.add_command("firewall-cmd --state", 252, "not running\n");
    assert_eq!(ports::in_charge(stopped.as_ref(), None), Charge::Nobody);

    // even with firewall.manage on, moi's rules are not applied next to it, and the sentence names it
    common::write_config(
        &fedora,
        "[server]\nname = \"box\"\n\n[firewall]\nmanage = true\nchains = [\"INPUT\"]\nrules_v4 = \"/etc/moi/firewall/rules4.txt\"\nrules_v6 = \"/etc/moi/firewall/rules6.txt\"\n",
        None,
    );
    fedora.create_dir_all(Path::new("/etc/moi/firewall"), 0o755).unwrap();
    fedora.write(Path::new("/etc/moi/firewall/rules4.txt"), b"-A INPUT -p tcp --dport 22 -j ACCEPT\n", 0o644).unwrap();
    fedora.write(Path::new("/etc/moi/firewall/rules6.txt"), b"", 0o644).unwrap();
    for command in ["apply", "diff"] {
        let (code, said) = moi(&fedora, &["firewall", command]);
        assert_eq!(code, 2, "{said}");
        assert!(said.contains("firewalld"), "{said}");
    }
    assert!(!fedora.commands_run().iter().any(|c| c.contains("tables-restore") || c.contains("systemd-run")));
    let (code, status) = moi(&fedora, &["firewall", "status"]);
    assert_eq!(code, 0, "{status}");
    assert!(status.starts_with("in charge: firewalld (zone public)"), "{status}");
}

#[test]
fn firewalld_gets_a_port_for_good_and_at_once_without_a_reload() {
    let host = machine("ports-firewalld-open", "fedora", &["firewalld"]);
    firewalld_has(&host, "public", "port=2222/tcp", false, false);
    let (code, said) = moi(&host, &["firewall", "open", "2222"]);
    assert_eq!(code, 0, "{said}");
    let flat = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("- the firewall (firewalld, zone public): the ports moi opened for you: nothing let in → lets in tcp 2222 from anywhere; because you asked for it"),
        "{said}"
    );
    assert_eq!(
        firewall_cmd(&host),
        [
            "firewall-cmd --permanent --zone=public --add-port=2222/tcp",
            "firewall-cmd --zone=public --add-port=2222/tcp"
        ]
    );
    // a reload drops Docker's rules in some versions: never
    assert!(!host.commands_run().iter().any(|c| c.contains("reload")), "{:?}", host.commands_run());
    // written down as moi's, with its zone
    let (_, status) = moi(&host, &["--json", "firewall", "status"]);
    let status: serde_json::Value = serde_json::from_str(&status).unwrap();
    assert_eq!(status["in_charge"], "firewalld");
    assert_eq!(status["zone"], "public");
    assert_eq!(status["opened"][0]["owner"], "owner");
    assert_eq!(status["opened"][0]["port"], 2222);
    assert_eq!(status["opened"][0]["zone"], "public");

    // closed again: what moi added goes, in both places
    firewalld_has(&host, "public", "port=2222/tcp", true, true);
    let (code, said) = moi(&host, &["firewall", "close", "2222/tcp"]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(
        firewall_cmd(&host)[2..],
        [
            "firewall-cmd --permanent --zone=public --remove-port=2222/tcp",
            "firewall-cmd --zone=public --remove-port=2222/tcp"
        ]
    );
    let (_, status) = moi(&host, &["firewall", "status"]);
    assert!(!status.contains("2222"), "{status}");
}

#[test]
fn nothing_closes_a_port_that_moi_did_not_open() {
    // firewalld: sshd listens on 2022, and its owner opened that port long before moi came
    let host = machine("ports-firewalld-theirs", "fedora", &["firewalld"]);
    firewalld_has(&host, "public", "port=2022/tcp", true, true);
    let (code, _) = moi(&host, &["firewall", "open", "2022/tcp"]);
    assert_eq!(code, 0);
    let (code, said) = moi(&host, &["firewall", "close", "2022/tcp"]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(firewall_cmd(&host), Vec::<String>::new(), "moi touched a port of the user's");
    // one that is kept for the next start and not in force (the user has not reloaded yet) is put
    // in force, and still not moi's to close
    firewalld_has(&host, "public", "port=2023/tcp", true, false);
    moi(&host, &["firewall", "open", "2023/tcp"]);
    firewalld_has(&host, "public", "port=2023/tcp", true, true);
    moi(&host, &["firewall", "close", "2023/tcp"]);
    assert_eq!(firewall_cmd(&host), ["firewall-cmd --zone=public --add-port=2023/tcp"]);

    // ufw: a rule of the user's is neither given moi's comment nor deleted
    let host = machine("ports-ufw-theirs", "minimal", &["ufw"]);
    host.add_command(
        "ufw show added",
        0,
        "Added user rules (see 'ufw status' for running firewall):\nufw allow 22/tcp\nufw allow 2022/tcp\n",
    );
    let (code, said) = moi(&host, &["firewall", "open", "2022/tcp"]);
    assert_eq!(code, 0, "{said}");
    let (code, said) = moi(&host, &["firewall", "close", "2022/tcp"]);
    assert_eq!(code, 0, "{said}");
    let changed: Vec<String> =
        host.commands_run().into_iter().filter(|c| c.starts_with("ufw allow") || c.starts_with("ufw delete")).collect();
    assert_eq!(changed, Vec::<String>::new());

    // moi's rules file: only the lines under moi's marker are moi's
    let owners = "*filter\n-A INPUT -p tcp -m tcp --dport 2022 -j ACCEPT\n-A INPUT -j DROP\nCOMMIT\n";
    let with = file::with_ports(owners, "owner", &[Port::tcp(2022), Port::tcp(9999)]);
    assert_eq!(file::with_ports(&with, "owner", &[]), owners);
    // and one owner's ports are not another's
    let both = file::with_ports(&with, "devbox", &[Port::tcp(2222)]);
    let without = file::with_ports(&both, "owner", &[]);
    assert!(without.contains("--dport 2222 ") && !without.contains("--dport 9999 "), "{without}");
    assert!(without.contains("-A INPUT -p tcp -m tcp --dport 2022 -j ACCEPT"), "{without}");
}

#[test]
fn a_port_for_one_network_goes_into_the_zone_of_that_network() {
    let host = machine("ports-firewalld-network", "fedora", &["firewalld"]);
    let config = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config;
    let state = StateDir::new(config.state.dir.clone());
    let as_host: Arc<dyn Host> = host.clone();
    let firewall = ports::ports(&as_host, &config, &state, true).unwrap();
    assert_eq!(firewall.name(), "firewalld");
    // from a Docker network to the bridge's address: firewalld's `docker` zone accepts everything,
    // so there is nothing to add and nothing to remember
    let gateway = Port::tcp(8080).from("172.18.0.0/16").to("172.18.0.1");
    let change = firewall.set("devbox", std::slice::from_ref(&gateway), true).unwrap();
    assert!(!change.changed, "{}", change.summary);
    assert!(firewall.in_force(&gateway).unwrap());
    assert!(firewall.opened().unwrap().is_empty());
    // from a network outside: a rich rule in the zone of the interface that has it
    let lan = Port::udp(53).from("192.0.2.0/24");
    let rule =
        "rich-rule=rule family=\"ipv4\" source address=\"192.0.2.0/24\" port port=\"53\" protocol=\"udp\" accept";
    firewalld_has(&host, "public", rule, false, false);
    assert!(firewall.set("adguard", std::slice::from_ref(&lan), true).unwrap().changed);
    assert_eq!(
        firewall_cmd(&host),
        [
            format!("firewall-cmd --permanent --zone=public --add-{rule}"),
            format!("firewall-cmd --zone=public --add-{rule}")
        ]
    );
    assert_eq!(firewall.of("adguard").unwrap(), [lan]);
    assert!(firewall.of("devbox").unwrap().is_empty());
}

#[test]
fn ufw_rules_carry_whose_they_are_and_only_moi_s_are_deleted() {
    let host = machine("ports-ufw", "minimal", &["ufw"]);
    host.add_command(
        "ufw show added",
        0,
        "Added user rules (see 'ufw status' for running firewall):\nufw allow 22/tcp\n",
    );
    host.add_command("ufw allow...", 0, "Rule added\n");
    host.add_command("ufw delete...", 0, "Rule deleted\n");
    let (code, said) = moi(&host, &["firewall", "open", "53/udp", "--from", "192.0.2.0/24"]);
    assert_eq!(code, 0, "{said}");
    assert!(
        host.commands_run()
            .contains(&"ufw allow from 192.0.2.0/24 to any port 53 proto udp comment moi: owner".to_string())
    );
    host.add_command(
        "ufw show added",
        0,
        "Added user rules (see 'ufw status' for running firewall):\nufw allow 22/tcp\nufw allow from 192.0.2.0/24 to any port 53 proto udp comment 'moi: owner'\nufw allow 2222/tcp comment 'devbox: gateway'\n",
    );
    let (_, status) = moi(&host, &["firewall", "status"]);
    assert!(status.starts_with("in charge: ufw, 2 ports opened by moi"), "{status}");
    assert!(status.contains("udp 53 from 192.0.2.0/24") && status.contains("tcp 2222 from anywhere"), "{status}");
    assert!(!status.contains("tcp 22 "), "{status}");
    let (code, said) = moi(&host, &["firewall", "close", "53/udp", "--from", "192.0.2.0/24"]);
    assert_eq!(code, 0, "{said}");
    let deleted: Vec<String> = host.commands_run().into_iter().filter(|c| c.starts_with("ufw delete")).collect();
    assert_eq!(deleted, ["ufw delete allow from 192.0.2.0/24 to any port 53 proto udp"]);
}

#[test]
fn moi_s_lines_for_devbox_are_the_ones_devbox_writes_itself() {
    use devbox_core::firewall::Allow;
    use devbox_core::setup::files;
    let cases = [
        (Allow::anywhere(2222), Port::tcp(2222)),
        (
            Allow { source: Some("172.18.0.0/16".into()), address: Some("172.18.0.1".into()), port: 8080 },
            Port::tcp(8080).from("172.18.0.0/16").to("172.18.0.1"),
        ),
        (Allow { source: Some("10.0.0.0/8".into()), address: None, port: 8081 }, Port::tcp(8081).from("10.0.0.0/8")),
    ];
    for (allow, port) in cases {
        // devbox's doctor looks for exactly these, under the manager names `moi` and `ufw`
        assert_eq!(file::line(file::DEVBOX, &port), files::iptables_line(&allow));
        let mut ours = ufw::args(&port);
        ours.extend(["comment".to_string(), files::RULE_COMMENT.to_string()]);
        assert_eq!(ours, files::ufw_args(&allow));
    }
}

#[test]
fn what_moi_writes_outside_its_own_directories_gets_the_label_of_its_place() {
    let host = machine("ports-selinux-labels", "fedora", &["selinux"]);
    let labelled = |host: &FixtureHost| -> Vec<String> {
        host.commands_run().into_iter().filter(|c| c.starts_with("restorecon")).collect()
    };
    for dir in ["/etc/systemd/system", "/etc/motd.d", "/etc/ssh"] {
        host.create_dir_all(Path::new(dir), 0o755).unwrap();
    }
    let before = labelled(&host).len();
    let labelled = |host: &FixtureHost| labelled(host).into_iter().skip(before).collect::<Vec<_>>();
    // moi's own directories: a new file there has the right label by being there
    host.write(Path::new("/etc/moi/secrets.toml"), b"", 0o600).unwrap();
    host.create_dir_all(Path::new("/var/lib/moi/archive/firewall"), 0o700).unwrap();
    host.write(Path::new("/run/motd.d-moi"), b"", 0o644).unwrap();
    assert_eq!(labelled(&host), Vec::<String>::new());
    // anywhere else: the one place that writes asks the policy, whoever called it
    host.write(Path::new("/etc/systemd/system/moi.service"), b"[Unit]\n", 0o644).unwrap();
    host.symlink(Path::new("/dev/null"), Path::new("/etc/motd.d/welcome")).unwrap();
    assert_eq!(labelled(&host), ["restorecon /etc/systemd/system/moi.service", "restorecon /etc/motd.d/welcome"]);
    // of a tree of directories only the topmost one moi made, and never what was there before
    host.create_dir_all(Path::new("/etc/ssh/sshd_config.d/deeper/still"), 0o755).unwrap();
    assert_eq!(labelled(&host)[2..], ["restorecon -R /etc/ssh/sshd_config.d"]);
    host.create_dir_all(Path::new("/etc/ssh/sshd_config.d"), 0o755).unwrap();
    assert_eq!(labelled(&host).len(), 3);

    // without SELinux nothing is asked
    let plain = machine("ports-selinux-off", "fedora", &[]);
    plain.create_dir_all(Path::new("/etc/systemd/system"), 0o755).unwrap();
    plain.write(Path::new("/etc/systemd/system/moi.service"), b"[Unit]\n", 0o644).unwrap();
    assert!(!plain.commands_run().iter().any(|c| c.starts_with("restorecon")));
    assert!(selinux::mode(plain.as_ref()).is_none());
    assert!(selinux::report(plain.as_ref()).is_empty());
}

#[test]
fn only_a_directory_moi_made_is_labelled_for_containers() {
    let host = machine("ports-selinux-volumes", "fedora", &["selinux"]);
    for dir in ["/opt/moi-apps/adguard/conf", "/home/alex/media", "/srv/media"] {
        host.create_dir_all(Path::new(dir), 0o755).unwrap();
    }
    host.add_command("chcon...", 0, "");
    let made = [PathBuf::from("/opt/moi-apps/adguard")];
    assert_eq!(selinux::label_volume(host.as_ref(), Path::new("/opt/moi-apps/adguard/conf"), &made), Ok(true));
    assert!(host.commands_run().contains(&"chcon -R -t container_file_t /opt/moi-apps/adguard/conf".to_string()));
    // a directory of the user's is never relabelled, whatever the caller says it made
    let before = host.commands_run().len();
    let theirs = selinux::label_volume(host.as_ref(), Path::new("/srv/media"), &made).unwrap_err();
    assert!(theirs.contains("not a directory moi made"), "{theirs}");
    let home = [PathBuf::from("/home")];
    let refused = selinux::label_volume(host.as_ref(), Path::new("/home/alex/media"), &home).unwrap_err();
    assert!(refused.contains("moi does not relabel it"), "{refused}");
    assert!(selinux::label_volume(host.as_ref(), Path::new("/etc"), &[PathBuf::from("/")]).is_err());
    assert!(!host.commands_run()[before..].iter().any(|c| c.starts_with("chcon")));
}

#[test]
fn doctor_shows_the_denials_that_concern_moi_and_never_says_to_turn_selinux_off() {
    let host = machine("ports-selinux-denials", "fedora", &["selinux"]);
    host.create_dir_all(Path::new("/var/log/audit"), 0o750).unwrap();
    let log = "type=AVC msg=audit(1796814000.123:410): avc:  denied  { read } for  pid=812 comm=\"sshd\" name=\"00-moi-keys-only.conf\" dev=\"vda2\" ino=77 scontext=system_u:system_r:sshd_t:s0 tcontext=system_u:object_r:var_lib_t:s0 tclass=file permissive=0\n\
type=AVC msg=audit(1796814001.000:411): avc:  denied  { execute } for  pid=900 comm=\"(oudflared)\" name=\"cloudflared\" dev=\"vda2\" ino=99 scontext=system_u:system_r:init_t:s0 tcontext=system_u:object_r:var_lib_t:s0 tclass=file permissive=0\n\
type=AVC msg=audit(1796814002.000:412): avc:  denied  { write } for  pid=1 comm=\"nginx\" name=\"cache\" dev=\"vda2\" ino=5 scontext=system_u:system_r:httpd_t:s0 tcontext=system_u:object_r:usr_t:s0 tclass=dir permissive=0\n";
    host.write(Path::new("/var/log/audit/audit.log"), log.as_bytes(), 0o600).unwrap();
    let denials = selinux::denials(host.as_ref());
    assert_eq!(denials.len(), 2, "{denials:?}");
    let report = selinux::report(host.as_ref());
    assert!(report.contains("SELinux: enforcing."), "{report}");
    assert!(report.contains("00-moi-keys-only.conf") && report.contains("cloudflared"), "{report}");
    assert!(!report.contains("nginx"), "{report}");
    assert!(report.contains("SELinux stays on") && !report.contains("<path>"), "{report}");
    for never in ["setenforce 0", "SELINUX=disabled", "permissive mode", "turn SELinux off", "disable SELinux"] {
        assert!(!report.contains(never), "{report}");
    }
    // `moi doctor` carries it
    let (_, doctor) = moi(&host, &["doctor"]);
    assert!(doctor.contains("SELinux: enforcing."), "{doctor}");
    assert!(doctor.contains("Denied in the last 24 hours, concerning moi (2):"), "{doctor}");
}

#[test]
fn a_container_refused_a_connection_to_a_program_of_the_servers_gets_no_relabelling() {
    // seen on Fedora: Beszel's hub in its container may not connect to the agent's socket, because the
    // agent runs as a host service; the socket's label has nothing to do with it
    let host = machine("ports-selinux-connectto", "fedora", &["selinux"]);
    host.create_dir_all(Path::new("/var/log/audit"), 0o750).unwrap();
    let socket = "/opt/services/beszel/beszel_socket/moi/moi-server.sock";
    host.create_dir_all(Path::new(socket).parent().unwrap(), 0o755).unwrap();
    host.write(Path::new(socket), b"", 0o666).unwrap();
    let log = format!(
        "type=AVC msg=audit(1796814000.123:410): avc:  denied  {{ connectto }} for  pid=812 comm=\"beszel\" path=\"{socket}\" scontext=system_u:system_r:container_t:s0:c1,c2 tcontext=system_u:system_r:unconfined_service_t:s0 tclass=unix_stream_socket permissive=0\n"
    );
    host.write(Path::new("/var/log/audit/audit.log"), log.as_bytes(), 0o600).unwrap();
    assert_eq!(selinux::denials(host.as_ref()).len(), 1);
    // putting a label right says whether one was wrong: one that was right already is no change
    host.add_command("restorecon -R -v /etc/ssh", 0, "");
    assert_eq!(selinux::relabel_said(host.as_ref(), Path::new("/etc/ssh")), Ok(false));
    host.add_command(
        "restorecon -R -v /etc/ssh",
        0,
        "Relabeled /etc/ssh/sshd_config.d/00-moi.conf from unconfined_u:object_r:user_tmp_t:s0 to unconfined_u:object_r:etc_t:s0\n",
    );
    assert_eq!(selinux::relabel_said(host.as_ref(), Path::new("/etc/ssh")), Ok(true));
    let report = selinux::report(host.as_ref());
    assert!(report.contains("that is the policy itself, which no label changes"), "{report}");
    assert!(!report.contains("the label the policy has for it (restorecon)"), "{report}");
    let before = host.commands_run().len();
    let (_, fixed) = moi(&host, &["doctor", "--fix"]);
    assert!(!host.commands_run()[before..].iter().any(|c| c.starts_with("restorecon")), "{fixed}");
}

#[test]
fn the_record_the_context_file_the_audit_and_the_screen_say_which_firewall_is_in_charge() {
    // the atlas server on the day its owner turns firewalld on, with moi.toml still saying `manage`
    let host = machine_of("ports-said-everywhere", "atlas", &["firewalld"], false);
    firewalld_has(&host, "public", "port=2222/tcp", false, false);
    host.add_command("systemctl is-active firewalld", 0, "active\n");
    host.add_command(
        "firewall-cmd --list-all-zones",
        0,
        "block\n  target: %%REJECT%%\n  services: \n\npublic (default, active)\n  target: default\n  interfaces: enp1s0\n  services: dhcpv6-client ssh\n  ports: 2222/tcp\n\ntrusted\n  target: ACCEPT\n",
    );
    assert_eq!(moi(&host, &["firewall", "open", "2222/tcp"]).0, 0);
    assert_eq!(moi(&host, &["snapshot", "--quiet"]).0, 0);
    let read = |path: &str| host.read_to_string(&Path::new("/var/lib/moi/state").join(path)).unwrap_or_default();
    assert_eq!(read("snapshot/firewall/in-charge.txt"), "firewalld (zone public), 1 port opened by moi\n");
    assert_eq!(read("snapshot/firewall/opened-by-moi.txt"), "tcp 2222 from anywhere for owner\n");
    let zones = read("snapshot/firewall/firewalld-zones.txt");
    assert!(zones.starts_with("public (default, active)\n") && !zones.contains("trusted"), "{zones}");

    assert_eq!(moi(&host, &["context"]).0, 0);
    let context = read("CONTEXT.md");
    assert!(context.contains("**In charge: firewalld (zone public), 1 port opened by moi.**"), "{context}");
    assert!(context.contains("- opened by moi: tcp 2222 from anywhere for owner"), "{context}");
    assert!(context.contains("### firewalld (the zones in use)"), "{context}");

    let (_, audit) = moi(&host, &["audit"]);
    let report = read("audit.md");
    assert!(
        report.contains("firewall: firewalld (zone public), 1 port opened by moi; it keeps its own rules"),
        "{report}"
    );
    assert!(report.contains("opened by moi, kept by that firewall: tcp 2222 from anywhere for owner"), "{report}");
    assert!(audit.contains("firewall.manage is on in moi.toml, but firewalld is in charge here"), "{audit}");

    // the screen reads what was stored, and asks firewalld nothing
    let as_host: Arc<dyn Host> = host.clone();
    let loaded = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let state = StateDir::new(loaded.config.state.dir.clone());
    let db = state.open_db(host.as_ref()).unwrap();
    let before = host.commands_run().len();
    let facts = cestmoi::screen::gather(&as_host, &loaded.config, &state, &db, &loaded.masker);
    let line = facts.services.iter().find(|service| service.name == "firewall").expect("a firewall line");
    assert_eq!(line.state, cestmoi::screen::State::Good);
    assert_eq!(line.says, "firewalld (zone public), 1 port opened by moi");
    let asked = host.commands_run()[before..].iter().any(|c| c.starts_with("firewall-cmd"));
    assert!(!asked, "the screen asked firewalld: {:?}", &host.commands_run()[before..]);
}

/// Where another firewall is in charge, `manage` in moi.toml only misleads: `moi doctor --fix` turns it
/// off and changes nothing else in the file, and the audit no longer says it.
#[test]
fn doctor_fix_turns_manage_off_where_another_firewall_is_in_charge() {
    let host = machine_of("ports-doctor-manage-off", "atlas", &["firewalld"], false);
    let before = host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(before.contains("manage = true"), "{before}");
    let (_, said) = moi(&host, &["doctor", "--fix"]);
    let flat = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("- firewall.manage in /etc/moi/moi.toml: true → false: firewalld keeps the rules; because"),
        "{said}"
    );
    let after = host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert_eq!(after, before.replacen("manage = true", "manage = false", 1));
    let (_, audit) = moi(&host, &["audit"]);
    assert!(!audit.contains("firewall.manage is on in moi.toml"), "{audit}");
    // run again, nothing more to do
    assert!(!moi(&host, &["doctor", "--fix"]).1.contains("firewall.manage in"));
}
