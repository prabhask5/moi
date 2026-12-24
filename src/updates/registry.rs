//! What a registry has under a tag, asked over its API (the OCI distribution API every registry
//! speaks: Docker Hub, ghcr.io, quay.io, lscr.io, one of the user's own). Nothing is downloaded but
//! descriptions: whether a tag points at another image than the one that runs is asked with `HEAD`,
//! which Docker Hub does not count as a pull. ARCHITECTURE.md § Updates (What is asked of a registry).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::host::Host;
use crate::net::{Client, Response, Url};

/// Every kind of description a tag may lead to: an index of an image for several machines, and the
/// description of one image, in the names of the standard and in Docker's older ones.
const MANIFESTS: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// The most pages of a list of tags that are read: the largest images have tens of thousands.
const PAGES: usize = 40;

/// An image as a container names it, in its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Where the registry answers: `registry-1.docker.io`, `ghcr.io`, `localhost:5000`.
    pub registry: String,
    /// `library/postgres`, `linuxserver/sonarr`.
    pub repository: String,
    pub tag: String,
}

impl Image {
    /// `None` for one that names no tag of a registry: an id, or a fixed digest.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text.contains('@') || text.starts_with("sha256:") {
            return None;
        }
        let (name, tag) = match text.rsplit_once(':') {
            Some((name, tag)) if !tag.contains('/') => (name, tag),
            _ => (text, "latest"),
        };
        let (registry, repository) = match name.split_once('/') {
            Some((host, rest)) if host.contains(['.', ':']) || host == "localhost" => (host, rest.to_string()),
            Some(_) => ("docker.io", name.to_string()),
            None => ("docker.io", format!("library/{name}")),
        };
        let registry =
            if matches!(registry, "docker.io" | "index.docker.io") { "registry-1.docker.io" } else { registry };
        // Docker Hub's own images may be named either way
        let repository = if registry == "registry-1.docker.io" && !repository.contains('/') {
            format!("library/{repository}")
        } else {
            repository
        };
        Some(Self { registry: registry.to_string(), repository, tag: tag.to_string() })
    }

    /// The name as `docker login` keeps its credentials under.
    fn login(&self) -> &str {
        if self.registry == "registry-1.docker.io" { "https://index.docker.io/v1/" } else { &self.registry }
    }

    fn url(&self, what: &str) -> String {
        // a registry on this machine or in this house without TLS, as Docker itself allows
        let scheme = if self.registry.starts_with("localhost") || self.registry.starts_with("127.0.0.1") {
            "http"
        } else {
            "https"
        };
        format!("{scheme}://{}/v2/{}/{what}", self.registry, self.repository)
    }
}

/// What an image says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Described {
    pub env: Vec<String>,
    pub labels: BTreeMap<String, String>,
}

/// Asks registries. Keeps the tokens it was given while it lives.
pub struct Registry {
    client: Client,
    /// `docker login`'s credentials on this server, by registry; for images of the user's own.
    logins: BTreeMap<String, String>,
    tokens: Mutex<BTreeMap<String, String>>,
}

impl std::fmt::Debug for Registry {
    /// Without the logins and the tokens.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Registry")
    }
}

fn headers_of(token: Option<&String>, accept: &str) -> Vec<(String, String)> {
    let mut headers = vec![("Accept".to_string(), accept.to_string())];
    headers.extend(token.map(|token| ("Authorization".to_string(), token.clone())));
    headers
}

/// A part of `WWW-Authenticate: Bearer realm="…",service="…",scope="…"`.
fn part<'a>(challenge: &'a str, name: &str) -> Option<&'a str> {
    let at = challenge.find(&format!("{name}=\""))? + name.len() + 2;
    challenge[at..].split('"').next()
}

impl Registry {
    pub fn new(host: &Arc<dyn Host>) -> Self {
        let text = host.read_to_string(Path::new("/root/.docker/config.json")).unwrap_or_default();
        let logins = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)["auths"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(registry, login)| Some((registry.clone(), login["auth"].as_str()?.to_string())))
            .filter(|(_, auth)| !auth.is_empty())
            .collect();
        Self {
            client: Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(20)),
            logins,
            tokens: Mutex::new(BTreeMap::new()),
        }
    }

    /// The token a registry's challenge asks for, or its `Basic` login where it wants that.
    fn token(&self, image: &Image, challenge: &str) -> Result<String, String> {
        let login = self.logins.get(image.login()).map(|auth| format!("Basic {auth}"));
        if !challenge.to_ascii_lowercase().starts_with("bearer") {
            return login
                .ok_or_else(|| format!("{} asks for a login: `docker login {}`", image.registry, image.registry));
        }
        let realm = part(challenge, "realm")
            .filter(|realm| realm.starts_with("https://") || image.url("").starts_with("http://"));
        let realm = realm.ok_or_else(|| format!("{} does not say where it gives its tokens", image.registry))?;
        let scope = format!("repository:{}:pull", image.repository);
        let mut url = format!("{realm}?scope={}", crate::net::encode(&scope));
        if let Some(service) = part(challenge, "service") {
            url.push_str(&format!("&service={}", crate::net::encode(service)));
        }
        let answer = self
            .client
            .send("GET", &url, &headers_of(login.as_ref(), "application/json"), None)
            .map_err(|e| format!("{} does not answer: {e}", image.registry))?;
        let body: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);
        let token = body["token"].as_str().or_else(|| body["access_token"].as_str());
        token.map(|token| format!("Bearer {token}")).ok_or_else(|| {
            format!("{} gives no token for {} (HTTP {})", image.registry, image.repository, answer.status)
        })
    }

    /// Ask for something of an image's repository, with a token where the registry wants one, and
    /// where it sends elsewhere (`lscr.io` to another registry, a blob to its storage).
    fn fetch(&self, image: &Image, method: &str, what: &str, accept: &str) -> Result<Response, String> {
        let mut url = if what.starts_with("http") { what.to_string() } else { image.url(what) };
        let mut asked_token = false;
        for _ in 0..8 {
            let at = Url::parse(&url)?.host;
            let key = format!("{at} {}", image.repository);
            let token = self.tokens.lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned();
            let answer = self
                .client
                .send(method, &url, &headers_of(token.as_ref(), accept), None)
                .map_err(|e| format!("{at} does not answer: {e}"))?;
            match answer.status {
                200..=299 => return Ok(answer),
                301 | 302 | 303 | 307 | 308 => {
                    let next = answer.header("location").unwrap_or_default().to_string();
                    url = if next.starts_with('/') {
                        let whole = Url::parse(&url)?;
                        format!("{}://{}{next}", if whole.https { "https" } else { "http" }, whole.authority())
                    } else {
                        next
                    };
                }
                401 if !asked_token => {
                    asked_token = true;
                    let challenge = answer.header("www-authenticate").unwrap_or_default().to_string();
                    let token = self.token(image, &challenge)?;
                    self.tokens.lock().unwrap_or_else(PoisonError::into_inner).insert(key, token);
                }
                401 | 403 => {
                    return Err(format!(
                        "{at} lets nobody read {} without a login: `docker login {}`",
                        image.repository, image.registry
                    ));
                }
                404 => return Err(format!("{at} has no {}:{}", image.repository, image.tag)),
                429 => return Err(format!("{at} says it was asked too often; moi asks again the next night")),
                status => return Err(format!("{at} answers HTTP {status} for {}", image.repository)),
            }
        }
        Err(format!("{} sends moi in circles", image.registry))
    }

    /// The digest the tag points at now.
    pub fn digest(&self, image: &Image) -> Result<String, String> {
        let answer = self.fetch(image, "HEAD", &format!("manifests/{}", image.tag), MANIFESTS)?;
        let digest = answer.header("docker-content-digest").filter(|digest| digest.starts_with("sha256:"));
        digest
            .map(str::to_string)
            .ok_or_else(|| format!("{} does not say which image {} is", image.registry, image.tag))
    }

    fn json(&self, image: &Image, what: &str) -> Result<Value, String> {
        let answer = self.fetch(image, "GET", what, MANIFESTS)?;
        serde_json::from_slice(&answer.body)
            .map_err(|e| format!("{} answers something else than a description: {e}", image.registry))
    }

    /// What the image under the tag says of itself, for this kind of machine (`amd64`, `arm64`).
    pub fn describe(&self, image: &Image, machine: &str) -> Result<Described, String> {
        let mut manifest = self.json(image, &format!("manifests/{}", image.tag))?;
        if let Some(list) = manifest["manifests"].as_array() {
            let fits = |m: &&Value| m["platform"]["os"] == "linux" && m["platform"]["architecture"] == machine;
            let one = list.iter().find(fits).and_then(|m| m["digest"].as_str());
            let one = one.ok_or_else(|| {
                format!("{}:{} has no image for this machine ({machine})", image.repository, image.tag)
            })?;
            manifest = self.json(image, &format!("manifests/{one}"))?;
        }
        let config =
            manifest["config"]["digest"].as_str().ok_or("the registry's description names no configuration")?;
        let config = self.json(image, &format!("blobs/{config}"))?;
        let list = |v: &Value| -> Vec<String> {
            v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
        };
        Ok(Described {
            env: list(&config["config"]["Env"]),
            labels: config["config"]["Labels"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect(),
        })
    }

    /// Every tag of the image's repository.
    pub fn tags(&self, image: &Image) -> Result<Vec<String>, String> {
        let mut tags = Vec::new();
        let mut next = "tags/list?n=1000".to_string();
        for _ in 0..PAGES {
            let answer = self.fetch(image, "GET", &next, "application/json")?;
            let page: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);
            tags.extend(page["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
            // `Link: </v2/library/traefik/tags/list?last=…&n=1000>; rel="next"`
            let Some(link) = answer.header("link").and_then(|l| l.strip_prefix('<')?.split('>').next()) else { break };
            next = if link.starts_with("http") {
                link.to_string()
            } else {
                let base = image.url("");
                let site = base.find("/v2/").map_or(base.as_str(), |at| &base[..at]);
                format!("{site}{link}")
            };
        }
        Ok(tags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_asked_of_the_registry_docker_would_ask() {
        let parts = |text: &str| Image::parse(text).map(|i| (i.registry, i.repository, i.tag));
        let is = |a: &str, b: &str, c: &str| Some((a.to_string(), b.to_string(), c.to_string()));
        assert_eq!(parts("postgres:16"), is("registry-1.docker.io", "library/postgres", "16"));
        assert_eq!(parts("docker.io/postgres"), is("registry-1.docker.io", "library/postgres", "latest"));
        assert_eq!(parts("louislam/uptime-kuma:2.5.13"), is("registry-1.docker.io", "louislam/uptime-kuma", "2.5.13"));
        assert_eq!(parts("ghcr.io/a/b/c"), is("ghcr.io", "a/b/c", "latest"));
        assert_eq!(parts("localhost:5000/mine:v1"), is("localhost:5000", "mine", "v1"));
        assert_eq!(parts("postgres@sha256:00"), None);
        assert_eq!(parts("sha256:00"), None);
    }
}
