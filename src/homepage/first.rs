//! The files of a new Homepage: its compose file and a first configuration. Every name and path in
//! them comes from the caller, who read it off the machine or asked the owner; the pictures are drawn
//! here. Nothing in them makes a browser or Homepage itself ask a server the owner did not choose.
//!
//! Spec: ARCHITECTURE.md § Homepage (The first configuration).

use std::fmt::Write;
use std::path::PathBuf;

use super::services::scalar;

/// The one group of cards the first configuration has; empty until the caller adds to it.
pub const GROUP: &str = "Services";

/// The name of the Docker server in `docker.yaml`: what a card with a `container` gives as `server`.
pub const DOCKER_SERVER: &str = "docker";

const HOMEPAGE_IMAGE: &str = "ghcr.io/gethomepage/homepage:v2.9.1";
const PROXY_IMAGE: &str = "ghcr.io/tecnativa/docker-socket-proxy:v0.4.2";

/// An external drive: what to call it, where it is mounted, and how large the disk says it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub name: String,
    pub mount: PathBuf,
    /// Its size as the caller read it off the disk (`3.6 TB`); empty: not known, and not shown.
    pub size: String,
}

/// A place the owner named for the weather on the page. Homepage asks Open-Meteo for it, with these
/// coordinates and no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weather {
    pub place: String,
    pub latitude: String,
    pub longitude: String,
}

/// What the first configuration is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct First {
    /// The server's name: the title of the page and of the server's group.
    pub server: String,
    /// What machine it is: the card of the server's group.
    pub model: String,
    pub drives: Vec<Drive>,
    /// The names (with the port where there is one) the page is opened under: Homepage answers no other.
    pub hosts: Vec<String>,
    /// Where it listens on the host: `3000`, `127.0.0.1:3000`. `None`: no port is published.
    pub listen: Option<String>,
    /// The shared network it joins, where the proxy reaches it by name (§ The shared network).
    pub network: Option<String>,
    /// The search engine of the search field, one of Homepage's: `duckduckgo`, `google`, `brave`, …
    pub search: String,
    /// Docker runs as a swarm: the containers of services are asked for as tasks.
    pub swarm: bool,
    /// `None`: no weather on the page, and nothing asks a weather service.
    pub weather: Option<Weather>,
}

/// The directory of the compose project moi installs.
pub const DIR: &str = "/opt/services/homepage";
/// The container of the Homepage moi installs.
pub const CONTAINER: &str = "homepage";

/// The first words of every file moi writes for a new Homepage: what makes the install moi's.
pub(super) const MADE: &str = "# Written by moi for a new Homepage.";
pub(super) const BY_MOI: &str = "# Written by moi for a new Homepage. From here on it is yours to edit.\n";
/// The compose file's header: the one line moi goes on keeping in it is named.
const COMPOSE_BY_MOI: &str = "# Written by moi for a new Homepage. From here on it is yours to edit, but for one line:\n\
# moi keeps HOMEPAGE_ALLOWED_HOSTS to the names it gives this Homepage (homepage.<ending> at home,\n\
# and a public name that `moi route add` made) and restarts Homepage when they change.\n";

/// The files, by their path under the directory of the install: `compose.yaml`, `config/…` (what the
/// container has as `/app/config`), and the pictures the configuration uses.
pub fn first(from: &First) -> Vec<(&'static str, String)> {
    vec![
        ("compose.yaml", compose(from)),
        ("config/settings.yaml", settings(from)),
        ("config/widgets.yaml", widgets(from)),
        ("config/services.yaml", services(from)),
        ("config/docker.yaml", docker(from)),
        ("config/bookmarks.yaml", format!("{BY_MOI}[]\n")),
        ("images/background.svg", BACKGROUND.to_string()),
        ("icons/server.svg", SERVER_ICON.to_string()),
        ("icons/drive.svg", DRIVE_ICON.to_string()),
    ]
}

pub(super) fn quoted(text: &str) -> String {
    scalar(text, Some('"'))
}

fn compose(from: &First) -> String {
    // the first label says whose the container is; the second keeps Watchtower from replacing a
    // pinned image
    let mark = crate::network::MARK;
    let keep = |what: &str| {
        format!("    labels:\n      {mark}: \"{what}\"\n      com.centurylinklabs.watchtower.enable: \"false\"\n")
    };
    let mut out = String::from(COMPOSE_BY_MOI);
    let _ = write!(
        out,
        "name: homepage\n\
         services:\n  \
           homepage:\n    \
             image: {HOMEPAGE_IMAGE}\n    \
             container_name: homepage\n    \
             restart: unless-stopped\n    \
             depends_on:\n      \
               - docker-proxy\n    \
             environment:\n      \
               HOMEPAGE_ALLOWED_HOSTS: {}\n",
        quoted(&from.hosts.join(",")),
    );
    if let Some(listen) = &from.listen {
        let _ = writeln!(out, "    ports:\n      - {}", quoted(&format!("{listen}:3000")));
    }
    let _ = write!(
        out,
        "    networks:\n      \
               - {}\n      \
               - docker\n    \
             volumes:\n      \
               - ./config:/app/config\n      \
               - ./images:/app/public/images:ro\n      \
               - ./icons:/app/public/icons:ro\n",
        if from.network.is_some() { "shared" } else { "default" },
    );
    for drive in &from.drives {
        let mount = drive.mount.display();
        let _ = writeln!(out, "      - {}", quoted(&format!("{mount}:{mount}:ro")));
    }
    out.push_str(&keep(CONTAINER));
    // Docker is asked through a proxy that passes on reading and nothing else, on a network that
    // leads nowhere: Homepage never holds Docker's socket
    let _ = write!(
        out,
        "  docker-proxy:\n    \
             image: {PROXY_IMAGE}\n    \
             container_name: homepage-docker-proxy\n    \
             restart: unless-stopped\n    \
             environment:\n      \
               CONTAINERS: 1\n",
    );
    if from.swarm {
        out.push_str("      SERVICES: 1\n      TASKS: 1\n");
    }
    out.push_str(
        "      POST: 0\n    \
             networks:\n      \
               - docker\n    \
             volumes:\n      \
               - /var/run/docker.sock:/var/run/docker.sock:ro\n",
    );
    out.push_str(&keep("homepage-docker-proxy"));
    out.push_str("networks:\n  docker:\n    internal: true\n");
    if let Some(network) = &from.network {
        let _ = write!(out, "  shared:\n    name: {}\n    external: true\n", quoted(network));
    }
    out
}

fn settings(from: &First) -> String {
    let mut out = String::from(BY_MOI);
    let _ = write!(
        out,
        "title: {}\n\
         theme: dark\n\
         color: slate\n\
         background:\n  \
           image: /images/background.svg\n  \
           blur: sm\n\
         headerStyle: clean\n\
         statusStyle: dot\n\
         maxGroupColumns: 5\n\
         hideVersion: true\n\
         disableUpdateCheck: true\n\
         layout:\n  \
           {}:\n    \
             style: row\n    \
             columns: 5\n  \
           {}:\n    \
             style: row\n    \
             columns: 5\n",
        quoted(&from.server),
        scalar(GROUP, None),
        scalar(&from.server, None),
    );
    out
}

fn widgets(from: &First) -> String {
    let mut out = String::from(BY_MOI);
    let _ = write!(
        out,
        "- datetime:\n    \
             text_size: xl\n    \
             format:\n      \
               timeStyle: short\n\
         - search:\n    \
             provider: {}\n    \
             target: _blank\n\
         - resources:\n    \
             cpu: true\n    \
             memory: true\n    \
             uptime: true\n\
         - resources:\n    \
             disk:\n      \
               - /\n",
        scalar(&from.search, None),
    );
    for drive in &from.drives {
        let _ = writeln!(out, "      - {}", quoted(&drive.mount.display().to_string()));
    }
    if let Some(weather) = &from.weather {
        let _ = write!(
            out,
            "- openmeteo:\n    \
                 label: {}\n    \
                 latitude: {}\n    \
                 longitude: {}\n    \
                 units: metric\n    \
                 cache: 15\n",
            quoted(&weather.place),
            weather.latitude,
            weather.longitude,
        );
    }
    out
}

fn services(from: &First) -> String {
    let mut out = String::from(BY_MOI);
    let _ = write!(
        out,
        "- {}: []\n\n\
         - {}:\n    \
             - {}:\n        \
                 icon: /icons/server.svg\n        \
                 description: Server\n",
        scalar(GROUP, None),
        scalar(&from.server, None),
        scalar(&from.model, None),
    );
    for drive in &from.drives {
        let _ = write!(
            out,
            "    - {}:\n        \
                 icon: /icons/drive.svg\n        \
                 description: {}\n",
            scalar(&drive.name, None),
            quoted(&if drive.size.is_empty() {
                drive.mount.display().to_string()
            } else {
                format!("{}, {}", drive.size, drive.mount.display())
            }),
        );
    }
    out
}

fn docker(from: &First) -> String {
    let swarm = if from.swarm { "  swarm: true\n" } else { "" };
    format!("{BY_MOI}{DOCKER_SERVER}:\n  host: docker-proxy\n  port: 2375\n{swarm}")
}

/// Slate with two soft lights: drawn here, so that the page loads no picture from anywhere.
const BACKGROUND: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 900" preserveAspectRatio="xMidYMid slice">
  <defs>
    <linearGradient id="base" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#0f172a"/>
      <stop offset="1" stop-color="#1e293b"/>
    </linearGradient>
    <radialGradient id="light" cx="0.5" cy="0.5" r="0.5">
      <stop offset="0" stop-color="#64748b" stop-opacity="0.55"/>
      <stop offset="1" stop-color="#64748b" stop-opacity="0"/>
    </radialGradient>
    <radialGradient id="glow" cx="0.5" cy="0.5" r="0.5">
      <stop offset="0" stop-color="#38bdf8" stop-opacity="0.22"/>
      <stop offset="1" stop-color="#38bdf8" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="1600" height="900" fill="url(#base)"/>
  <ellipse cx="320" cy="180" rx="620" ry="460" fill="url(#light)"/>
  <ellipse cx="1320" cy="760" rx="700" ry="520" fill="url(#glow)"/>
  <ellipse cx="1180" cy="120" rx="380" ry="260" fill="url(#light)" opacity="0.5"/>
</svg>
"##;

const SERVER_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#cbd5e1" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
  <rect x="3" y="4" width="18" height="7" rx="1.5"/>
  <rect x="3" y="13" width="18" height="7" rx="1.5"/>
  <path d="M7 7.5h.01M7 16.5h.01M11 7.5h6M11 16.5h6"/>
</svg>
"##;

const DRIVE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#cbd5e1" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
  <path d="M5 4h14l2 10v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-5z"/>
  <path d="M3 14h18M7 17h.01M11 17h6"/>
</svg>
"##;
