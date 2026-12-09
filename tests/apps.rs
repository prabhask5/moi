//! The table of apps moi knows (`src/apps.rs`, ARCHITECTURE.md § Config, "The apps moi knows"): every
//! entry is well formed, and an image is the app it is and no other.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use cestmoi::apps::{self, APPS};
use serde_json::json;

/// The apps the table holds, in its order.
const NAMES: [&str; 31] = [
    "AdGuard Home",
    "Audiobookshelf",
    "Bazarr",
    "Beszel",
    "BookOrbit",
    "Dokploy",
    "Dozzle",
    "Forgejo",
    "Gitea",
    "Grafana",
    "Home Assistant",
    "Homepage",
    "Immich",
    "Jellyfin",
    "Mealie",
    "n8n",
    "Navidrome",
    "Nextcloud",
    "Outline",
    "Paperless-ngx",
    "Plex",
    "Portainer",
    "Prowlarr",
    "qBittorrent",
    "Radarr",
    "SABnzbd",
    "Seerr",
    "Sonarr",
    "Supabase",
    "Uptime Kuma",
    "Vaultwarden",
];

fn label(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !text.starts_with('-')
        && !text.ends_with('-')
}

fn path(text: &str) -> bool {
    text.starts_with('/') && !text.starts_with("//") && text.chars().all(|c| c.is_ascii_graphic())
}

#[test]
fn the_table_holds_the_apps_by_name_and_each_once() {
    let names: Vec<&str> = APPS.iter().map(|a| a.name).collect();
    assert_eq!(names, NAMES);
    let mut sorted = names.clone();
    sorted.sort_by_key(|n| n.to_lowercase());
    assert_eq!(names, sorted, "the table is in the order of the names");
    assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());
}

#[test]
fn every_entry_is_well_formed() {
    let mut images = BTreeSet::new();
    let mut lans = BTreeSet::new();
    for app in APPS {
        let name = app.name;
        assert!(!name.is_empty() && name == name.trim(), "{name:?}");
        assert!(!app.images.is_empty(), "{name} is recognised by no image");
        for image in app.images {
            // as the lookup compares it: no registry, no tag, no digest, lower case
            assert_eq!(apps::repository(image), *image, "{name}: {image}");
            assert!(*image == image.to_lowercase() && image.split('/').all(|part| !part.is_empty()), "{name}: {image}");
            assert!(images.insert(*image), "{image} belongs to two apps");
            assert_eq!(apps::lookup(image).map(|a| a.name), Some(name));
        }
        assert!(label(app.icon), "{name}: icon {:?}", app.icon);
        if let Some(lan) = app.lan {
            assert!(label(lan), "{name}: lan {lan:?}");
            assert!(lans.insert(lan), "{lan} is the LAN name of two apps");
        }
        assert!(app.port != 0, "{name}");
        for key in app.port_env {
            assert!(
                !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{name}: variable {key:?}"
            );
        }
        assert!(path(app.health), "{name}: health {:?}", app.health);
        // an app whose owner chooses the port is told from another program by what its page holds
        assert!(app.ports.is_empty() || app.answer.is_some(), "{name}: ports without an answer to know it by");
        assert!(!app.ports.contains(&0) && !app.ports.contains(&app.port), "{name}: {:?}", app.ports);
        if let Some(file) = app.port_file {
            assert!(file.dir.starts_with('/') && !file.dir.ends_with('/'), "{name}: {}", file.dir);
            assert!(!file.file.is_empty() && !file.file.contains('/'), "{name}: {}", file.file);
            assert!(file.key.split('.').all(|k| !k.is_empty()), "{name}: {}", file.key);
        }
        if let Some(key) = app.hosts_env {
            assert!(key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "{name}: variable {key:?}");
        }
        assert!(app.answer.is_none_or(|a| !a.trim().is_empty()), "{name}");
        for public in app.public {
            assert!(path(public) && *public != "/", "{name}: public {public:?}");
        }
        assert_eq!(app.public.iter().collect::<BTreeSet<_>>().len(), app.public.len(), "{name}");
        for blocked in app.blocked {
            assert!(path(blocked) && *blocked != "/", "{name}: blocked {blocked:?}");
            // a path cannot be open to other programs and refused at once
            assert!(!app.public.iter().any(|p| p.starts_with(blocked) || blocked.starts_with(p)), "{name}: {blocked}");
        }
        if let Some(front) = app.front {
            for image in front.images {
                assert_eq!(apps::repository(image), *image, "{name}: {image}");
            }
            assert!(front.port != 0 && path(front.health), "{name}: {front:?}");
            // a gateway carries the app's name, so the app has a short one
            assert!(app.lan.is_some(), "{name}: a gateway without a name for it");
        }
        // what `moi init` writes for it is a probe the configuration takes
        let probe = format!("{}{}", app.port, app.health);
        assert!(!probe.contains('"') && !probe.contains('\\'), "{name}: {probe}");
    }
}

#[test]
fn an_image_is_its_app_whatever_registry_tag_or_digest_it_carries() {
    let digest = format!("sha256:{}", "4".repeat(64));
    let jellyfin = [
        "jellyfin/jellyfin".to_string(),
        "jellyfin/jellyfin:10.11.3".to_string(),
        "docker.io/jellyfin/jellyfin:latest".to_string(),
        "ghcr.io/jellyfin/jellyfin".to_string(),
        "lscr.io/linuxserver/jellyfin:10.11.3".to_string(),
        "linuxserver/jellyfin:version-10.11.3ubu2404".to_string(),
        format!("jellyfin/jellyfin@{digest}"),
        format!("lscr.io/linuxserver/jellyfin:10.11.3@{digest}"),
        "registry.example.com:5000/jellyfin/jellyfin:10".to_string(),
        "localhost:5000/jellyfin/jellyfin".to_string(),
        "localhost/jellyfin/jellyfin:10".to_string(),
    ];
    for image in &jellyfin {
        assert_eq!(apps::lookup(image).map(|a| a.name), Some("Jellyfin"), "{image}");
    }
    // Docker Hub's official images have one part, or `library/` before it
    for image in ["nextcloud", "nextcloud:31-apache", "library/nextcloud", "docker.io/library/nextcloud:31"] {
        assert_eq!(apps::lookup(image).map(|a| a.name), Some("Nextcloud"), "{image}");
    }
    assert_eq!(apps::lookup("codeberg.org/forgejo/forgejo:13").map(|a| a.name), Some("Forgejo"));
    assert_eq!(apps::lookup("ghcr.io/immich-app/immich-server:v2.3.1").map(|a| a.name), Some("Immich"));
    // the earlier names of Seerr
    for image in [
        "ghcr.io/seerr-team/seerr:v3.0.1",
        "fallenbagel/jellyseerr:2.7.3",
        "sctx/overseerr",
        "lscr.io/linuxserver/overseerr",
    ] {
        assert_eq!(apps::lookup(image).map(|a| a.name), Some("Seerr"), "{image}");
    }
    assert_eq!(apps::repository("registry.example.com:5000/a/b:1@sha256:00"), "a/b");
    assert_eq!(apps::repository("redis:8-alpine"), "redis");
    assert_eq!(apps::repository("library/a/b"), "library/a/b");
    assert_eq!(apps::repository(""), "");
}

#[test]
fn an_image_that_only_looks_like_an_apps_is_not_it() {
    for image in [
        // other containers of an app with several
        "supabase/postgres:17.6.1.054",
        "supabase/gotrue:v2.182.1",
        "supabase/storage-api",
        "ghcr.io/immich-app/immich-machine-learning:v2.3.1",
        "ghcr.io/immich-app/postgres:14",
        "ghcr.io/bookorbit/bookorbit-read-aloud-worker",
        // another product under the same name
        "nextcloud/aio-nextcloud",
        "nextcloud/all-in-one",
        "ghcr.io/nextcloud-releases/aio-nextcloud:latest",
        "jellyfin/jellyfin-vue",
        "grafana/loki:3",
        "grafana/grafana-image-renderer",
        "portainer/agent",
        "henrygd/beszel-agent",
        "gitea/act_runner",
        "louislam/dockge:1",
        // somebody's own build, a name that merely ends or starts alike
        "someone/jellyfin",
        "jellyfin",
        "ghcr.io/someone/jellyfin/jellyfin",
        "example/linuxserver/sonarr",
        "linuxserver/sonarr-extended",
        "mynextcloud",
        "library/jellyfin/jellyfin",
        // upper case is another name: Docker has none
        "Jellyfin/Jellyfin",
        // a registry is not a namespace
        "nextcloud.example.com/web",
        "",
    ] {
        assert_eq!(apps::lookup(image).map(|a| a.name), None, "{image}");
    }
}

#[test]
fn a_port_the_owner_moved_through_the_apps_own_variable_wins() {
    let app = |image: &str| apps::lookup(image).unwrap();
    let qbittorrent = app("lscr.io/linuxserver/qbittorrent:5.1.4");
    assert_eq!(qbittorrent.port_in(&json!(["PUID=1000", "TZ=Etc/UTC"])), 8080);
    assert_eq!(qbittorrent.port_in(&json!(["PUID=1000", "WEBUI_PORT=8081"])), 8081);
    assert_eq!(qbittorrent.port_in(&json!(["QBT_WEBUI_PORT=8090"])), 8090);
    // not that variable, and not a port
    assert_eq!(qbittorrent.port_in(&json!(["WEBUI_PORT_OLD=1", "XWEBUI_PORT=2", "TORRENTING_PORT=6881"])), 8080);
    for value in ["", "0", "abc", "8080/tcp", "70000", "-1"] {
        assert_eq!(qbittorrent.port_in(&json!([format!("WEBUI_PORT={value}")])), 8080, "{value:?}");
    }
    // no environment at all
    assert_eq!(qbittorrent.port_in(&serde_json::Value::Null), 8080);
    // an app without such a variable keeps its port whatever is set
    assert_eq!(app("jellyfin/jellyfin").port_in(&json!(["PORT=1234", "WEBUI_PORT=1"])), 8096);
    assert_eq!(app("grafana/grafana:12").port_in(&json!(["GF_SERVER_HTTP_PORT=3030"])), 3030);
}

#[test]
fn the_port_an_owner_chose_is_read_from_the_apps_own_configuration() {
    let adguard = apps::lookup("adguard/adguardhome:v1.0.2").unwrap();
    assert_eq!((adguard.port, adguard.ports), (80, &[3000u16, 8080][..]));
    // as AdGuard Home writes it: `pprof.port` is another port, `dns.port` too
    let yaml = "http:\n  pprof:\n    port: 6060\n    enabled: false\n  address: 0.0.0.0:8085\n  session_ttl: 30d\ndns:\n  port: 53\n";
    assert_eq!(adguard.port_from(yaml), Some(8085));
    assert_eq!(adguard.port_from("http:\n  address: \"[::]:3000\"\n"), Some(3000));
    assert_eq!(adguard.port_from("http:\n  address: 192.168.1.2:80 # the LAN\n"), Some(80));
    for unreadable in [
        "",
        "http:\n  session_ttl: 30d\n",
        "http: 8085\n",
        "http:\n  address: 0.0.0.0\n",
        "http:\n  address: 0.0.0.0:0\n",
        "bind_port: 3000\n",
        ": : :",
    ] {
        assert_eq!(adguard.port_from(unreadable), None, "{unreadable:?}");
    }
    // an app whose port is the table's has no such file
    assert_eq!(apps::lookup("jellyfin/jellyfin").unwrap().port_from("http:\n  address: 0.0.0.0:1\n"), None);
}

#[test]
fn an_app_that_answers_to_certain_names_only_is_asked_under_one_of_them() {
    let homepage = apps::lookup("ghcr.io/gethomepage/homepage:v2.9.1").unwrap();
    assert_eq!(homepage.host_in(&json!(["PUID=1000"]), 3000), Some("localhost:3000".to_string()));
    assert_eq!(homepage.host_in(&serde_json::Value::Null, 3100), Some("localhost:3100".to_string()));
    assert_eq!(homepage.host_in(&json!(["HOMEPAGE_ALLOWED_HOSTS="]), 3000), Some("localhost:3000".to_string()));
    assert_eq!(
        homepage.host_in(&json!(["HOMEPAGE_ALLOWED_HOSTS= home.example.com , 10.0.0.2:3000"]), 3000),
        Some("home.example.com".to_string())
    );
    assert_eq!(homepage.host_in(&json!(["HOMEPAGE_ALLOWED_HOSTS=*"]), 3000), None);
    assert_eq!(homepage.host_in(&json!(["HOMEPAGE_ALLOWED_HOSTS=home.example.com,*"]), 3000), None);
    // another variable that starts alike is not it
    assert_eq!(homepage.host_in(&json!(["HOMEPAGE_ALLOWED_HOSTS_OLD=x"]), 3000), Some("localhost:3000".to_string()));
    // every other app answers under its address
    assert_eq!(apps::lookup("jellyfin/jellyfin").unwrap().host_in(&json!(["HOMEPAGE_ALLOWED_HOSTS=x"]), 8096), None);
}

#[test]
fn a_gateway_is_its_apps_only_next_to_the_apps_page() {
    // Supabase's Kong, in the project that holds the dashboard
    let (app, front) = apps::fronted("kong:2.8.1", ["supabase/postgres:15", "supabase/studio:2025.06.30"]).unwrap();
    assert_eq!((app.name, app.lan, front.port), ("Supabase", Some("supabase"), 8000));
    assert!(apps::fronted("envoyproxy/envoy:v1.36.2", ["supabase/studio:2026.11.03"]).is_some());
    // anybody else's Kong is a container like any other
    assert!(apps::fronted("kong:3.9", ["postgres:17", "kong:3.9"]).is_none());
    assert!(apps::fronted("kong:3.9", []).is_none());
    // and the dashboard's own image is no gateway
    assert!(apps::fronted("supabase/studio", ["supabase/studio"]).is_none());
}
