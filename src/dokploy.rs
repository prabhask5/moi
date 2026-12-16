//! Dokploy's API, for the one thing moi asks of it: taking a domain off one of its applications, so
//! that `moi route add` can give the name to an app of moi's.
//! ARCHITECTURE.md § Routes (A name Dokploy serves).
//! Asked at Dokploy's own port on this server with an API key the owner makes in its page
//! (`x-api-key`, Dokploy's documentation "API"). Nothing else of Dokploy is changed.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::host::Host;
use crate::net::Client;

/// The secret the API key is kept as, referred to by `[routes] dokploy_api_key`.
pub const SECRET: &str = "dokploy_api_key";
/// Where Dokploy answers on this server: its install publishes port 3000 on the host.
pub const API: &str = "http://127.0.0.1:3000/api";
const TIMEOUT: Duration = Duration::from_secs(15);

/// Dokploy, with a key it takes.
#[derive(Debug)]
pub struct Dokploy {
    host: Arc<dyn Host>,
    key: String,
}

/// A domain of Dokploy's, found by its host name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Domain {
    pub id: String,
    /// The application's name for people (its `name`), else its `appName`.
    pub application: String,
    /// The project it is in.
    pub project: String,
    /// It belongs to a compose service, which applies a change only when it is deployed again.
    pub compose: bool,
    /// How it was, for putting it back: its port inside the app, its path, HTTPS on or off.
    pub port: Option<u64>,
    pub path: String,
    pub https: bool,
    /// The id of the application (or compose service) it belongs to: where `moi undo` makes it again.
    pub parent: String,
}

impl Dokploy {
    /// Dokploy with `key`, tried at once.
    ///
    /// # Errors
    /// Why it does not work, in words.
    pub fn open(host: &Arc<dyn Host>, key: &str) -> Result<Self, String> {
        let this = Self { host: Arc::clone(host), key: key.to_string() };
        this.call("GET", "project.all", None)?;
        Ok(this)
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let client = Client::new(Arc::clone(&self.host)).with_timeout(TIMEOUT);
        let mut headers = vec![("x-api-key".to_string(), self.key.clone())];
        let body = body.map(Value::to_string);
        if body.is_some() {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
        }
        let answer = client
            .send(method, &format!("{API}/{path}"), &headers, body.as_deref().map(str::as_bytes))
            .map_err(|e| format!("Dokploy does not answer at {API} ({e})"))?;
        match answer.status {
            200..=299 => Ok(serde_json::from_str(&answer.text()).unwrap_or(Value::Null)),
            401 | 403 => Err(format!("Dokploy refuses the key (HTTP {})", answer.status)),
            status => Err(format!("Dokploy answers HTTP {status} to {path}")),
        }
    }

    /// The domain `name` of the application or compose service Dokploy calls `app` (its `appName`,
    /// as its routers in Traefik are named).
    ///
    /// # Errors
    /// Dokploy could not be asked, or has no such domain.
    pub fn find(&self, app: &str, name: &str) -> Result<Domain, String> {
        let projects = self.call("GET", "project.all", None)?;
        let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
        for project in projects.as_array().into_iter().flatten() {
            // Dokploy keeps applications in environments now, and in the project itself before
            let places: Vec<&Value> =
                std::iter::once(project).chain(project["environments"].as_array().into_iter().flatten()).collect();
            for place in places {
                for (list, id_key, ask, compose) in [
                    ("applications", "applicationId", "domain.byApplicationId?applicationId=", false),
                    ("compose", "composeId", "domain.byComposeId?composeId=", true),
                ] {
                    for one in place[list].as_array().into_iter().flatten().filter(|one| text(one, "appName") == app) {
                        let domains = self.call("GET", &format!("{ask}{}", text(one, id_key)), None)?;
                        let found = domains.as_array().into_iter().flatten().find(|d| text(d, "host") == name);
                        if let Some(domain) = found {
                            let named = text(one, "name");
                            return Ok(Domain {
                                id: text(domain, "domainId"),
                                application: if named.is_empty() { app.to_string() } else { named },
                                project: text(project, "name"),
                                compose,
                                port: domain["port"].as_u64(),
                                path: text(domain, "path"),
                                https: domain["https"].as_bool().unwrap_or(false),
                                parent: text(one, id_key),
                            });
                        }
                    }
                }
            }
        }
        Err(format!("Dokploy has no domain {name} on its application {app}"))
    }

    /// Delete one domain. Its application keeps running, with its other domains.
    ///
    /// # Errors
    /// What Dokploy answered.
    pub fn delete(&self, domain: &Domain) -> Result<(), String> {
        self.call("POST", "domain.delete", Some(&json!({ "domainId": domain.id }))).map(|_| ())
    }

    /// Make a domain of an application again, as [`Dokploy::delete`] took it away (`moi undo`).
    ///
    /// # Errors
    /// What Dokploy answered.
    pub fn create(
        &self,
        name: &str,
        application: &str,
        port: Option<u64>,
        path: &str,
        https: bool,
    ) -> Result<(), String> {
        let body = json!({
            "host": name,
            "path": if path.is_empty() { "/" } else { path },
            "port": port,
            "https": https,
            "certificateType": if https { "letsencrypt" } else { "none" },
            "domainType": "application",
            "applicationId": application,
        });
        self.call("POST", "domain.create", Some(&body)).map(|_| ())
    }
}

/// How the domain was, in Dokploy's own words, to put it back by hand.
pub fn as_it_was(name: &str, domain: &Domain) -> String {
    let port = domain.port.map_or_else(String::new, |p| format!(", Container Port {p}"));
    let path =
        if domain.path.is_empty() || domain.path == "/" { String::new() } else { format!(", Path {}", domain.path) };
    let https = if domain.https { "on" } else { "off" };
    format!("Host {name}{path}{port}, HTTPS {https}")
}

/// Taking the domain off by hand, in Dokploy's page.
pub fn steps(name: &str, application: &str) -> crate::talk::Steps {
    crate::talk::Steps::new(
        format!("In Dokploy: take {name} off the application {application}"),
        format!("moi reads the reverse proxy again and goes on once {name} is no longer Dokploy's"),
        format!("{name} stays Dokploy's, and moi makes nothing"),
    )
    .why(format!(
        "Dokploy writes the reverse proxy's route for {name}; while it is there, a route of moi's for the same name would never be answered."
    ))
    .step("Open Dokploy's page (port 3000 on this server, or its own name) and sign in.")
    .step(format!("Open the project, then the application {application}, then its Domains tab."))
    .step(format!("At {name}, click the bin icon, then Delete Domain to confirm."))
    .step("For a compose service only: click Deploy, so that the change reaches the reverse proxy.")
}

/// Dokploy's own Swarm services and container: Dokploy itself, which moi manages (its page, its
/// database's monitor). Everything else Dokploy runs is an app it deployed.
pub const OWN: [&str; 4] = ["dokploy", "dokploy-postgres", "dokploy-redis", "dokploy-traefik"];

/// Whether a container (as Docker lists it, as it inspects it, or as the snapshot keeps it) or a Swarm
/// service of the snapshot is an app Dokploy deployed: a Compose project under `/etc/dokploy/`, or a
/// Swarm service (or its task) on `dokploy-network` that is not Dokploy's own. moi leaves those to
/// Dokploy: no name at home, no card, no monitor, no question (the owner's decision, 2026-12-14:
/// Dokploy routes them, and dokploy-bridge keeps their monitors). The one test of it, used by every
/// place that acts on every container (ARCHITECTURE.md § Routes, "Apps Dokploy deploys").
#[must_use]
pub fn deployed(c: &Value) -> bool {
    deployed_on(c, &[])
}

/// [`deployed`], for a swarm service that names its networks by id (Docker's own description, and a
/// snapshot's where the network list did not name it): `networks` is Docker's list of networks, or
/// the snapshot's, which turns the ids into names (4C of QA pass 4: a service was never Dokploy's).
pub fn deployed_on(c: &Value, networks: &[Value]) -> bool {
    let labels = ["/Config/Labels", "/Labels", "/labels"]
        .iter()
        .find_map(|at| c.pointer(at).filter(|l| l.is_object()))
        .unwrap_or(&Value::Null);
    let label = |key: &str| labels[key].as_str().unwrap_or_default();
    if label("com.docker.compose.project.working_dir").starts_with("/etc/dokploy/") {
        return true;
    }
    // a service as Docker describes it, as the snapshot keeps it, and a task with its service's name
    let service = if c["Spec"].is_object() {
        c["Spec"]["Name"].as_str().unwrap_or_default()
    } else if c["replicas"].is_null() {
        label("com.docker.swarm.service.name")
    } else {
        c["name"].as_str().unwrap_or_default()
    };
    if service.is_empty() || OWN.contains(&service) {
        return false;
    }
    // a network by its name, or by its id (whole or shortened) in the list of networks
    let named = |id: &str| {
        id == NETWORK
            || (id.len() >= 12
                && networks.iter().any(|n| {
                    let full = n["Id"].as_str().or(n["id"].as_str()).unwrap_or_default();
                    let name = n["Name"].as_str().or(n["name"].as_str()).unwrap_or_default();
                    name == NETWORK && (full.starts_with(id) || (full.len() >= 12 && id.starts_with(full)))
                }))
    };
    let on = |networks: &Value| match networks {
        Value::Object(map) => map.keys().any(|k| named(k)),
        Value::Array(list) => {
            list.iter().any(|n| [&n["name"], &n["Target"], n].iter().any(|v| v.as_str().is_some_and(named)))
        }
        _ => false,
    };
    let task = &c["Spec"]["TaskTemplate"]["Networks"];
    on(&c["NetworkSettings"]["Networks"]) || on(&c["networks"]) || on(task) || on(&c["Spec"]["Networks"])
}

/// The network Dokploy deploys its apps on.
const NETWORK: &str = "dokploy-network";

/// What moi says of an app Dokploy deployed, where it says why it does nothing for it.
pub const LEFT_TO_DOKPLOY: &str = "Dokploy's: left to Dokploy (it deploys and routes it)";
