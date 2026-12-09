//! The apps moi knows: one table, and the lookup by image. For an app that many people run, the table
//! supplies what moi would otherwise guess: its name, the port its page is on, a health address that
//! says more than "a page came". An app that is not here works as any container does, and whatever the
//! owner wrote in `moi.toml` wins over the table.
//!
//! Spec: ARCHITECTURE.md § Config (The apps moi knows), which also says how to add one. Used by
//! `moi init` for the probes of `[checks.services]`.

use serde_json::Value;

/// One app. Data only: nothing in moi asks "is this Jellyfin?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct App {
    /// The images it is recognised by, as [`repository`] gives them: no registry, no tag. Of an app
    /// with several containers, the image of the one that serves the page.
    pub images: &'static [&'static str],
    /// Its name for people.
    pub name: &'static str,
    /// Its short name on the LAN, where the container that serves the page is usually not called
    /// after the app; otherwise the container's name is the name.
    pub lan: Option<&'static str>,
    /// Its icon: the name in Homepage's icon set (dashboard-icons).
    pub icon: &'static str,
    /// The port of the web page inside the container.
    pub port: u16,
    /// The environment variables of the app (or of its image) that move that port; one that is set wins.
    pub port_env: &'static [&'static str],
    /// The address that says whether the app is well: answered with success by a fresh app, without
    /// signing in, cheaply, and without a line in the app's log.
    pub health: &'static str,
    /// What the answer at `health` holds, where that is fixed.
    pub answer: Option<&'static str>,
    /// The paths other programs and the app's own apps need to reach without the login that a proxy
    /// puts in front of the page. Only what the app's documentation names.
    pub public: &'static [&'static str],
    /// Whether it serves video or other large files.
    pub large: bool,
}

const APP: App = App {
    images: &[],
    name: "",
    lan: None,
    icon: "",
    port: 80,
    port_env: &[],
    health: "/",
    answer: None,
    public: &[],
    large: false,
};

/// The table, by name. Every health address was asked of a fresh container of the app; the pull
/// request that adds or changes an entry says which version answered what.
pub static APPS: &[App] = &[
    App {
        images: &["adguard/adguardhome"],
        name: "AdGuard Home",
        icon: "adguard-home",
        // the setup page is on 3000; the page the owner then uses is on the port chosen there, 80 unless changed
        port: 80,
        health: "/login.html",
        ..APP
    },
    App {
        images: &["advplyr/audiobookshelf"],
        name: "Audiobookshelf",
        icon: "audiobookshelf",
        port: 80,
        port_env: &["PORT"],
        health: "/healthcheck",
        answer: Some("OK"),
        large: true,
        ..APP
    },
    App {
        images: &["linuxserver/bazarr", "hotio/bazarr"],
        name: "Bazarr",
        icon: "bazarr",
        port: 6767,
        health: "/api/system/ping",
        answer: Some("\"status\": \"OK\""),
        ..APP
    },
    App {
        images: &["henrygd/beszel"],
        name: "Beszel",
        icon: "beszel",
        port: 8090,
        health: "/api/health",
        answer: Some("API is healthy"),
        ..APP
    },
    App {
        images: &["bookorbit/bookorbit"],
        name: "BookOrbit",
        icon: "bookorbit",
        port: 3000,
        port_env: &["PORT"],
        health: "/api/v1/health",
        answer: Some("\"status\":\"ok\""),
        // what e-readers and reading apps sync through (bookorbit.app/auth-proxies)
        public: &["/api/v1/opds", "/api/v1/koreader", "/api/v1/kobo/", "/api/v3/", "/api/UserStorage/"],
        large: true,
        ..APP
    },
    App {
        images: &["dokploy/dokploy"],
        name: "Dokploy",
        lan: Some("dokploy"),
        icon: "dokploy",
        port: 3000,
        health: "/api/trpc/settings.health",
        ..APP
    },
    App { images: &["amir20/dozzle"], name: "Dozzle", icon: "dozzle", port: 8080, health: "/healthcheck", ..APP },
    App {
        images: &["forgejo/forgejo"],
        name: "Forgejo",
        icon: "forgejo",
        port: 3000,
        port_env: &["FORGEJO__server__HTTP_PORT", "GITEA__server__HTTP_PORT"],
        health: "/api/healthz",
        answer: Some("\"status\": \"pass\""),
        ..APP
    },
    App {
        images: &["gitea/gitea"],
        name: "Gitea",
        icon: "gitea",
        port: 3000,
        port_env: &["GITEA__server__HTTP_PORT"],
        health: "/api/healthz",
        answer: Some("\"status\": \"pass\""),
        ..APP
    },
    App {
        images: &["grafana/grafana", "grafana/grafana-oss", "grafana/grafana-enterprise"],
        name: "Grafana",
        icon: "grafana",
        port: 3000,
        port_env: &["GF_SERVER_HTTP_PORT"],
        health: "/api/health",
        answer: Some("\"database\": \"ok\""),
        ..APP
    },
    App {
        images: &["home-assistant/home-assistant", "homeassistant/home-assistant", "linuxserver/homeassistant"],
        name: "Home Assistant",
        icon: "home-assistant",
        port: 8123,
        // `/api/` wants a token, and Home Assistant writes each refusal to its log and counts it against the address
        health: "/manifest.json",
        ..APP
    },
    App {
        images: &["gethomepage/homepage", "benphelps/homepage"],
        name: "Homepage",
        icon: "homepage",
        port: 3000,
        // answered only under a name in `HOMEPAGE_ALLOWED_HOSTS`: asked at the container's address without
        // it, Homepage refuses every path with 400 and a line in its log
        health: "/api/healthcheck",
        answer: Some("up"),
        ..APP
    },
    App {
        images: &["immich-app/immich-server", "altran1502/immich-server"],
        name: "Immich",
        lan: Some("immich"),
        icon: "immich",
        port: 2283,
        port_env: &["IMMICH_PORT"],
        health: "/api/server/ping",
        answer: Some("pong"),
        large: true,
        ..APP
    },
    App {
        images: &["jellyfin/jellyfin", "linuxserver/jellyfin"],
        name: "Jellyfin",
        icon: "jellyfin",
        port: 8096,
        health: "/health",
        answer: Some("Healthy"),
        large: true,
        ..APP
    },
    App {
        images: &["mealie-recipes/mealie", "hkotel/mealie"],
        name: "Mealie",
        icon: "mealie",
        port: 9000,
        port_env: &["API_PORT"],
        health: "/api/app/about",
        ..APP
    },
    App {
        images: &["n8nio/n8n"],
        name: "n8n",
        icon: "n8n",
        port: 5678,
        port_env: &["N8N_PORT"],
        health: "/healthz",
        answer: Some("\"status\":\"ok\""),
        ..APP
    },
    App {
        images: &["deluan/navidrome", "navidrome/navidrome"],
        name: "Navidrome",
        icon: "navidrome",
        port: 4533,
        port_env: &["ND_PORT"],
        health: "/ping",
        // Subsonic clients and shared links (navidrome.org, "Externalized Authentication")
        public: &["/rest/", "/share/"],
        large: true,
        ..APP
    },
    App {
        images: &["nextcloud", "linuxserver/nextcloud"],
        name: "Nextcloud",
        icon: "nextcloud",
        port: 80,
        health: "/status.php",
        large: true,
        ..APP
    },
    App {
        images: &["outlinewiki/outline"],
        name: "Outline",
        icon: "outline",
        port: 3000,
        port_env: &["PORT"],
        health: "/_health",
        answer: Some("OK"),
        ..APP
    },
    App {
        images: &["paperless-ngx/paperless-ngx", "paperlessngx/paperless-ngx"],
        name: "Paperless-ngx",
        lan: Some("paperless"),
        icon: "paperless-ngx",
        port: 8000,
        port_env: &["PAPERLESS_PORT"],
        health: "/accounts/login/",
        ..APP
    },
    App {
        images: &["plexinc/pms-docker", "linuxserver/plex", "hotio/plex"],
        name: "Plex",
        icon: "plex",
        port: 32400,
        health: "/identity",
        answer: Some("machineIdentifier"),
        large: true,
        ..APP
    },
    App {
        images: &["portainer/portainer-ce", "portainer/portainer-ee"],
        name: "Portainer",
        icon: "portainer",
        port: 9000,
        health: "/api/system/status",
        answer: Some("\"Version\""),
        ..APP
    },
    App {
        images: &["linuxserver/prowlarr", "hotio/prowlarr"],
        name: "Prowlarr",
        icon: "prowlarr",
        port: 9696,
        health: "/ping",
        answer: Some("OK"),
        // the API has its key (the Servarr wiki on reverse proxies); other programs reach an indexer at `/<its number>/api` too
        public: &["/api/"],
        ..APP
    },
    App {
        images: &["linuxserver/qbittorrent", "hotio/qbittorrent", "qbittorrentofficial/qbittorrent-nox"],
        name: "qBittorrent",
        icon: "qbittorrent",
        port: 8080,
        port_env: &["WEBUI_PORT", "QBT_WEBUI_PORT"],
        health: "/",
        ..APP
    },
    App {
        images: &["linuxserver/radarr", "hotio/radarr"],
        name: "Radarr",
        icon: "radarr",
        port: 7878,
        health: "/ping",
        answer: Some("OK"),
        public: &["/api/"],
        ..APP
    },
    App {
        images: &["linuxserver/sabnzbd", "hotio/sabnzbd", "sabnzbd/sabnzbd"],
        name: "SABnzbd",
        icon: "sabnzbd",
        port: 8080,
        // the one call of its API that wants no key
        health: "/api?mode=version",
        answer: Some("\"version\""),
        ..APP
    },
    App {
        // with its earlier names, Jellyseerr and Overseerr
        images: &[
            "seerr-team/seerr",
            "seerr/seerr",
            "fallenbagel/jellyseerr",
            "sctx/overseerr",
            "linuxserver/overseerr",
        ],
        name: "Seerr",
        icon: "seerr",
        port: 5055,
        port_env: &["PORT"],
        health: "/api/v1/status",
        answer: Some("\"version\""),
        ..APP
    },
    App {
        images: &["linuxserver/sonarr", "hotio/sonarr"],
        name: "Sonarr",
        icon: "sonarr",
        port: 8989,
        health: "/ping",
        answer: Some("OK"),
        public: &["/api/"],
        ..APP
    },
    App {
        // the dashboard; `supabase/postgres` and the rest are what it looks after
        images: &["supabase/studio"],
        name: "Supabase",
        lan: Some("supabase"),
        icon: "supabase",
        port: 3000,
        health: "/api/platform/profile",
        ..APP
    },
    App {
        images: &["louislam/uptime-kuma"],
        name: "Uptime Kuma",
        icon: "uptime-kuma",
        port: 3001,
        port_env: &["UPTIME_KUMA_PORT", "PORT"],
        health: "/api/entry-page",
        ..APP
    },
    App {
        images: &["vaultwarden/server", "dani-garcia/vaultwarden"],
        name: "Vaultwarden",
        icon: "vaultwarden",
        port: 80,
        port_env: &["ROCKET_PORT"],
        health: "/alive",
        ..APP
    },
];

/// An image without what does not say which app it is: the registry, the tag and the digest go, and
/// so does Docker Hub's `library/` for its official images. `lscr.io/linuxserver/jellyfin:10.11.3`
/// is `linuxserver/jellyfin`; `docker.io/library/nextcloud@sha256:…` is `nextcloud`.
pub fn repository(image: &str) -> &str {
    let image = image.split('@').next().unwrap_or_default();
    // a colon after the last slash starts the tag; one before it belongs to the registry's port
    let name = image.rfind('/').map_or(0, |slash| slash + 1);
    let image = image[name..].find(':').map_or(image, |colon| &image[..name + colon]);
    // Docker's rule: the first part is a registry when it has a dot or a port, or is `localhost`
    let image = match image.split_once('/') {
        Some((first, rest)) if first.contains(['.', ':']) || first == "localhost" => rest,
        _ => image,
    };
    match image.strip_prefix("library/") {
        Some(official) if !official.contains('/') => official,
        _ => image,
    }
}

/// The app an image is, if moi knows it. The image decides, never the container's name, and it must be
/// the app's image exactly: `supabase/postgres` is not Supabase's page, `nextcloud/aio-nextcloud`
/// is not `nextcloud`.
pub fn lookup(image: &str) -> Option<&'static App> {
    let repository = repository(image);
    APPS.iter().find(|app| app.images.contains(&repository))
}

impl App {
    /// The port of its page in a container with this environment (`Config.Env` of the Docker API):
    /// the table's, unless the owner moved it through one of the app's own variables.
    pub fn port_in(&self, env: &Value) -> u16 {
        let set = |key: &str| {
            env.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find_map(|e| e.strip_prefix(key)?.strip_prefix('=')?.trim().parse::<u16>().ok())
                .filter(|port| *port != 0)
        };
        self.port_env.iter().find_map(|key| set(key)).unwrap_or(self.port)
    }
}
