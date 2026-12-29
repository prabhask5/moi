//! The apps moi knows: one table, and the lookup by image. For an app that many people run, the table
//! supplies what moi would otherwise guess: its name, the port its page is on, a health address that
//! says more than "a page came". An app that is not here works as any container does, and whatever the
//! user wrote in `moi.toml` wins over the table.
//!
//! Spec: ARCHITECTURE.md § Config (The apps moi knows), which also says how to add one. Used by
//! `moi init` for the probes of `[checks.services]`. The same table knows the stores of data
//! ([`STORES`]: databases, poolers, caches), which never count as having a web page.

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
    /// The other ports its page is commonly on, where the user chooses the port (AdGuard Home's setup
    /// page asks for it). Such an app has an `answer`: a port is taken only if it holds it.
    pub ports: &'static [u16],
    /// Where the app's own configuration says the port, for an app whose owner chooses it.
    pub port_file: Option<PortFile>,
    /// The environment variables of the app (or of its image) that move that port; one that is set wins.
    pub port_env: &'static [&'static str],
    /// The address that says whether the app is well: answered with success by a fresh app, without
    /// signing in, cheaply, and without a line in the app's log.
    pub health: &'static str,
    /// The variable that lists the `Host` names the app answers to, where it refuses every other
    /// (Homepage's `HOMEPAGE_ALLOWED_HOSTS`, with commas; `*` is every name). Without it the app
    /// answers to `localhost:<port>` only.
    pub hosts_env: Option<&'static str>,
    /// What the answer at `health` holds, where that is fixed.
    pub answer: Option<&'static str>,
    /// The paths other programs and the app's own apps need to reach without the login that a proxy
    /// puts in front of the page. Only what the app's documentation names.
    pub public: &'static [&'static str],
    /// Whether it serves video or other large files.
    pub large: bool,
    /// The paths nobody from outside has a use for and that give away much: refused on a public name.
    pub blocked: &'static [&'static str],
    /// The container that answers for the app from outside, where that is another one than the page's.
    pub front: Option<Front>,
    /// The paths behind the app's page that only some of its services answer, and the images of those
    /// services (as [`repository`] gives them): a path is offered (for health, or open to everybody)
    /// only where one of them runs in the app's project. A path not listed is the page's own.
    pub serves: &'static [(&'static str, &'static [&'static str])],
    /// The key the app publishes to every browser, where its health needs one ([`Keys`]).
    pub keys: Option<Keys>,
    /// The logs the app keeps among its data, by their path inside the container; a file whose name
    /// starts with one's is a generation of it (`querylog.json.1`). They are written again as the app
    /// runs, so no backup takes them.
    pub logs: &'static [&'static str],
    /// How the app names the short-lived Swarm services it deploys, where it deploys some
    /// ([`Previews`]).
    pub previews: Option<Previews>,
}

/// The services an app that deploys others makes for a pull request and takes away with it (Dokploy's
/// preview deployments). Dokploy puts no label on one that says so, so its name is what tells:
/// `<prefix><the app's service>-<random>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Previews {
    /// What the name begins with.
    pub prefix: &'static str,
    /// How many random letters and digits the name of a service of the app ends in, a preview's and an
    /// app's alike.
    pub random: usize,
}

impl Previews {
    /// The service `name` is a preview of, or `None` where it is none. It is one where the app itself is
    /// among `services`; where it is not deployed, only a name that ends in the app's own random part
    /// says so, and that has to hold a digit: an app somebody called `preview-my-worker` is an app.
    pub fn of<'a>(&self, name: &'a str, services: &[&str]) -> Option<&'a str> {
        let drawn = |part: &str| {
            part.len() == self.random && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        };
        let (app, random) = name.strip_prefix(self.prefix)?.rsplit_once('-')?;
        let made = |app: &str| {
            app.rsplit_once('-').is_some_and(|(_, own)| drawn(own) && own.bytes().any(|b| b.is_ascii_digit()))
        };
        (drawn(random) && (services.contains(&app) || made(app))).then_some(app)
    }
}

/// The keys of an app with a key it gives to every browser that talks to it, as a part of every page
/// it serves (Supabase's anon key): that key may go into a monitor, after a question; a secret key never
/// does. The values are read from the app each time they are needed and never kept by moi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    /// The variables of the app's containers (any container of its compose project) that hold the
    /// publishable key, the first set one wins.
    pub publishable: &'static [&'static str],
    /// The variables that hold its secret keys: never read into anything moi sends.
    pub secret: &'static [&'static str],
    /// The header the key is sent in.
    pub header: &'static str,
    /// The path that says whether the app is well when asked with the key.
    pub health: &'static str,
    /// What the answer at `health` holds.
    pub answer: Option<&'static str>,
    /// Where the app's documentation says which key is which, for the question.
    pub source: &'static str,
}

/// A gateway an app puts in front of itself: the container of this image in the app's own compose
/// project. It carries the app's name; its page and its other paths are reached through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Front {
    /// As [`repository`] gives them.
    pub images: &'static [&'static str],
    pub port: u16,
    /// Answered with success through the gateway without a key.
    pub health: &'static str,
    /// Paths behind the gateway that want the project's key: a 401 there is why, never a health.
    pub keyed: &'static [&'static str],
}

/// A key of a YAML file of the app's, in a directory the container mounts, that holds the port of its
/// page: a number, or an address that ends in `:<port>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortFile {
    /// The directory inside the container; moi reads the file through the mount on the host.
    pub dir: &'static str,
    pub file: &'static str,
    /// The key, with dots between the levels.
    pub key: &'static str,
}

pub(crate) const APP: App = App {
    images: &[],
    name: "",
    lan: None,
    icon: "",
    port: 80,
    ports: &[],
    port_file: None,
    port_env: &[],
    health: "/",
    hosts_env: None,
    answer: None,
    public: &[],
    large: false,
    blocked: &[],
    front: None,
    serves: &[],
    keys: None,
    logs: &[],
    previews: None,
};

/// The table, by name. Every health address was asked of a fresh container of the app; the pull
/// request that adds or changes an entry says which version answered what.
pub static APPS: &[App] = &[
    App {
        images: &["adguard/adguardhome"],
        name: "AdGuard Home",
        lan: Some("adguard"),
        icon: "adguard-home",
        // the user picks the port in the setup page, which is on 3000 and offers 80; the page has no
        // word of AdGuard's in it, its title is all there is
        port: 80,
        ports: &[3000, 8080],
        port_file: Some(PortFile { dir: "/opt/adguardhome/conf", file: "AdGuardHome.yaml", key: "http.address" }),
        health: "/login.html",
        answer: Some("<title>Login</title>"),
        // every DNS question the house asked, 90 days of them by default
        logs: &["/opt/adguardhome/work/data/querylog.json"],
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
        previews: Some(Previews { prefix: "preview-", random: 6 }),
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
        // asked under any other name than its variable lists, Homepage answers 400 and writes a line to
        // its log (`localhost:<port>` is always allowed; tried against v2.9.1)
        hosts_env: Some("HOMEPAGE_ALLOWED_HOSTS"),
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
        lan: Some("outline"),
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
        // what Supabase's own gateway (`volumes/api/kong.yml`) serves for client libraries, each
        // behind the project's keys; `/pg/` is the database's administration and wants the service key
        public: &[
            "/auth/v1/",
            "/rest/v1/",
            "/graphql/v1/",
            "/realtime/v1/",
            "/storage/v1/",
            "/functions/v1/",
            "/analytics/v1/",
        ],
        blocked: &["/pg/"],
        // the page publishes no port; the gateway (Kong, in newer releases Envoy) is what a proxy is
        // pointed at, and answers `/` with the dashboard's sign-in. The
        // storage service's status is the one address behind it that wants no key
        // (Kong's `kong.yml` and Envoy's `lds.template.yaml` in Supabase's docker/ both leave
        // `/storage/v1/` without the key, read 2026-12-11)
        front: Some(Front {
            images: &["kong", "envoyproxy/envoy"],
            port: 8000,
            health: "/storage/v1/status",
            keyed: &["/auth/v1/", "/rest/v1/", "/graphql/v1/", "/realtime/v1/", "/analytics/v1/", "/pg/"],
        }),
        // each path of the gateway leads to one of Supabase's services, and a Supabase need not run them
        // all (without storage and edge functions, `/storage/v1/` and `/functions/v1/` answer 503
        // "no healthy upstream"); the services as Supabase's docker/
        // docker-compose.yml names their images
        serves: &[
            ("/auth/v1/", &["supabase/gotrue"]),
            ("/rest/v1/", &["postgrest/postgrest"]),
            ("/graphql/v1/", &["postgrest/postgrest"]),
            ("/realtime/v1/", &["supabase/realtime"]),
            ("/storage/v1/", &["supabase/storage-api"]),
            ("/functions/v1/", &["supabase/edge-runtime"]),
            ("/analytics/v1/", &["supabase/logflare"]),
            ("/pg/", &["supabase/postgres-meta"]),
        ],
        // the anon key (newer projects: the publishable key, `sb_publishable_…`) is in every app that
        // talks to the project and can only do what the database's row-level rules let anybody do; the
        // service role key (`sb_secret_…`) passes every rule and is never sent (supabase.com/docs/guides/
        // api/api-keys). With it, the gateway passes `/auth/v1/health` to GoTrue, which answers with its
        // name and version
        keys: Some(Keys {
            publishable: &["SUPABASE_PUBLISHABLE_KEY", "ANON_KEY", "SUPABASE_ANON_KEY"],
            secret: &["SERVICE_ROLE_KEY", "SUPABASE_SERVICE_KEY", "SUPABASE_SECRET_KEY", "JWT_SECRET"],
            header: "apikey",
            health: "/auth/v1/health",
            answer: Some("GoTrue"),
            source: "supabase.com/docs/guides/api/api-keys",
        }),
        ..APP
    },
    App {
        images: &["louislam/uptime-kuma"],
        name: "Uptime Kuma",
        lan: Some("uptime"),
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

/// What a known image is, as far as a web page goes: an app with one ([`App`]), or a store of data
/// that other containers talk to and that has no page for people ([`Store`]): a database, a pooler in
/// front of one, a cache. A store never counts as having a web page, whatever its ports answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App(&'static App),
    Store(&'static Store),
}

/// A store of data: a database, a pooler in front of one, a cache. Data only, like [`App`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Store {
    /// The last part of the images it is recognised by (`postgres` for `postgres`, `supabase/postgres`
    /// and `bitnami/postgres`; `supavisor` for `supabase/supavisor`): the same software under another
    /// publisher is the same store.
    pub images: &'static [&'static str],
    /// Its name for people.
    pub name: &'static str,
    /// What it is, in a few words, for the user who does not know the name.
    pub what: &'static str,
}

/// The stores, by name. Some answer HTTP on a port of their own (Supavisor's and PgBouncer's admin
/// ports, ClickHouse's, CouchDB's): that is for programs, and none of them gets a name at home or a
/// place on the shared network.
pub static STORES: &[Store] = &[
    Store { images: &["clickhouse-server", "clickhouse"], name: "ClickHouse", what: "a database" },
    Store { images: &["dragonfly"], name: "Dragonfly", what: "a cache, like Redis" },
    Store { images: &["etcd"], name: "etcd", what: "a store of settings for other programs" },
    Store { images: &["influxdb"], name: "InfluxDB", what: "a database of measurements" },
    Store { images: &["keydb"], name: "KeyDB", what: "a cache, like Redis" },
    Store { images: &["mariadb"], name: "MariaDB", what: "a database" },
    Store { images: &["memcached"], name: "Memcached", what: "a cache" },
    Store { images: &["mongo", "mongodb", "mongodb-community-server"], name: "MongoDB", what: "a database" },
    Store { images: &["mysql", "percona-server"], name: "MySQL", what: "a database" },
    Store { images: &["pgbouncer"], name: "PgBouncer", what: "a pooler in front of a PostgreSQL database" },
    Store { images: &["pgpool", "pgpool2"], name: "Pgpool-II", what: "a pooler in front of a PostgreSQL database" },
    Store {
        images: &["postgres", "postgresql", "pgvector", "postgis", "timescaledb", "timescaledb-ha"],
        name: "PostgreSQL",
        what: "a database",
    },
    Store { images: &["redis", "redis-stack-server"], name: "Redis", what: "a cache" },
    Store { images: &["supavisor"], name: "Supavisor", what: "Supabase's pooler in front of its database" },
    Store { images: &["valkey"], name: "Valkey", what: "a cache, like Redis" },
];

/// The store an image is, if it is one: by the last part of its name, or, for an image of its own
/// that carries a database, by the database's variables (`PGDATA`, `MYSQL_ROOT_PASSWORD`, as the
/// backup recognises them).
pub fn store(image: &str, env: &Value) -> Option<&'static Store> {
    let base = repository(image).rsplit('/').next().unwrap_or_default().to_lowercase();
    STORES.iter().find(|s| s.images.contains(&base.as_str())).or_else(|| {
        let engine = crate::backup::database_engine(image, env)?;
        let name = if engine == "postgres" { "PostgreSQL" } else { "MySQL" };
        STORES.iter().find(|s| s.name == name)
    })
}

/// What an image is, where moi knows: an app with a page, or a store that has none.
pub fn kind(image: &str, env: &Value) -> Option<Kind> {
    lookup(image).map(Kind::App).or_else(|| store(image, env).map(Kind::Store))
}

/// What a container is, in a few words for the user: the app's name, the store's name and what it
/// is, else its image as Docker names it.
pub fn described(image: &str, env: &Value) -> String {
    match kind(image, env) {
        Some(Kind::App(app)) => app.name.to_string(),
        Some(Kind::Store(store)) => format!("{}, {}", store.name, store.what),
        None => format!("image {}", repository(image)),
    }
}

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
/// The app a container is the gateway of: its image is the gateway's, and a container of the app's
/// page is in the same compose project (`others`: the images of that project's containers).
pub fn fronted<'a>(image: &str, others: impl IntoIterator<Item = &'a str>) -> Option<(&'static App, Front)> {
    let image = repository(image);
    others
        .into_iter()
        .filter_map(lookup)
        .find_map(|app| app.front.filter(|f| f.images.contains(&image)).map(|f| (app, f)))
}

/// Why `path` of the app called `app` answers 401: it is behind the project's key. `None` where the
/// table does not say. It names no other path: what moi has not seen answer is never offered.
pub fn asks_key(app: &str, path: &str) -> Option<String> {
    let front = APPS.iter().find(|a| a.name == app)?.front.as_ref()?;
    front
        .keyed
        .iter()
        .any(|prefix| path.starts_with(prefix))
        .then(|| format!("{app}'s gateway asks for its key there (401 means it answers, not that it is well)"))
}

/// The app called `name` in the table.
pub fn named(name: &str) -> Option<&'static App> {
    APPS.iter().find(|a| a.name == name)
}

/// Whether a key is one an app publishes, by its own form: Supabase's `sb_publishable_…`, or a JWT
/// whose role is `anon`. A secret one (`sb_secret_…`, a JWT of any other role) is not, nor anything
/// that cannot be read: what moi cannot tell is never sent.
pub fn publishable(key: &str) -> bool {
    let key = key.trim();
    if key.starts_with("sb_publishable_") {
        return true;
    }
    let mut parts = key.split('.');
    let (Some(_), Some(payload), Some(_), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    crate::context::share::base64_decode(payload)
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .is_some_and(|claims| claims["role"] == "anon")
}

pub fn lookup(image: &str) -> Option<&'static App> {
    let repository = repository(image);
    APPS.iter().find(|app| app.images.contains(&repository))
}

/// What a line calls the app of a container: its name in the table, else the container's own.
pub fn called<'a>(image: &str, container: &'a str) -> &'a str {
    lookup(image).map_or(container, |app| app.name)
}

impl App {
    /// Whether `path` is answered where these images run in the app's project: a path one of the app's
    /// services answers needs that service ([`App::serves`]); any other is the page's own.
    pub fn served<'a>(&self, path: &str, running: impl IntoIterator<Item = &'a str> + Clone) -> bool {
        let needs = self.serves.iter().find(|(prefix, _)| crate::routes::below(path, prefix));
        needs.is_none_or(|(_, images)| running.into_iter().any(|image| images.contains(&repository(image))))
    }

    /// The publishable key among the environments of the app's containers (`Config.Env` of each): the
    /// first set variable of [`Keys::publishable`] whose value [`publishable`] recognises. A value that
    /// is set and not recognised is refused, with why.
    ///
    /// # Errors
    /// When a variable is set and its value is not a publishable key.
    pub fn publishable_key<'a>(&self, envs: impl IntoIterator<Item = &'a Value>) -> Result<Option<String>, String> {
        let Some(keys) = self.keys else { return Ok(None) };
        let envs: Vec<&Value> = envs.into_iter().collect();
        for name in keys.publishable {
            let set = envs.iter().find_map(|env| {
                env.as_array()?.iter().filter_map(Value::as_str).find_map(|e| e.strip_prefix(name)?.strip_prefix('='))
            });
            let Some(value) = set.map(str::trim).filter(|v| !v.is_empty()) else { continue };
            if keys.secret.iter().any(|secret| {
                envs.iter().any(|env| {
                    env.as_array().into_iter().flatten().filter_map(Value::as_str).any(|e| {
                        e.strip_prefix(secret).and_then(|e| e.strip_prefix('=')).is_some_and(|v| v.trim() == value)
                    })
                })
            }) || !publishable(value)
            {
                return Err(format!(
                    "{}'s {name} does not hold a key it publishes (an anon or sb_publishable_ key), so moi sends none",
                    self.name
                ));
            }
            return Ok(Some(value.to_string()));
        }
        Ok(None)
    }

    /// The port in the app's own configuration file (`port_file`), given the file's text.
    pub fn port_from(&self, text: &str) -> Option<u16> {
        let file = self.port_file?;
        let mut node = &crate::yaml::parse(text);
        for key in file.key.split('.') {
            node = node.get(key)?;
        }
        let value = node.as_str().map(str::to_string).or_else(|| node.as_u64().map(|n| n.to_string()))?;
        value.rsplit(':').next()?.trim().parse::<u16>().ok().filter(|port| *port != 0)
    }

    /// The port the app's own configuration file gives, read through the container's mount of its
    /// directory (`port_file`: AdGuard Home's `http.address`).
    pub fn port_written(&self, host: &dyn crate::host::Host, container: &serde_json::Value) -> Option<u16> {
        let file = self.port_file?;
        let dir = container["Mounts"]
            .as_array()?
            .iter()
            .find_map(|m| (m["Destination"].as_str() == Some(file.dir)).then(|| m["Source"].as_str())?)?;
        self.port_from(&host.read_to_string(&std::path::Path::new(dir).join(file.file)).ok()?)
    }

    /// The `Host` to ask the app under in a container with this environment, where the address it is
    /// asked at would be refused: the first name its variable lists, `localhost:<port>` when it lists
    /// none. `None` when it answers to every name.
    pub fn host_in(&self, env: &Value, port: u16) -> Option<String> {
        let key = self.hosts_env?;
        let listed = env
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|e| e.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default();
        let mut names = listed.split(',').map(str::trim).filter(|name| !name.is_empty());
        if names.clone().any(|name| name == "*") {
            return None;
        }
        Some(names.next().map_or_else(|| format!("localhost:{port}"), str::to_string))
    }

    /// The names the app accepts in a container with this environment, where it keeps a list of them
    /// (`hosts_env`, names with commas, a port allowed after each). `None` where it keeps none, or
    /// accepts every name (`*`).
    pub fn hosts_listed(&self, env: &Value) -> Option<Vec<String>> {
        let key = self.hosts_env?;
        let listed = env
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|e| e.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default();
        let names: Vec<String> =
            listed.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_string).collect();
        (!names.iter().any(|name| name == "*")).then_some(names)
    }

    /// The port of its page in a container with this environment (`Config.Env` of the Docker API):
    /// the table's, unless the user moved it through one of the app's own variables.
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
