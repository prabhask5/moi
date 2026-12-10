//! moi's R2 buckets against a real S3 server (ARCHITECTURE.md § Buckets): the keys are tried
//! by a server that checks their signatures, and the share that follows gives a link that works.
//! Cloudflare's own API stays the fake: only the bucket's S3 side is real.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::config::{ContextShare, Dur, Secret};
use cestmoi::host::{Host, HttpHandler};
use cestmoi::net::Client;
use cloudflare::{API_TOKEN, FakeCloudflare};

/// Forward the fixture's network to the real one: only the integration job does this, against the
/// service container it started.
fn real_network() -> HttpHandler {
    Arc::new(|authority, raw| {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(authority).unwrap();
        stream.write_all(raw).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        response
    })
}

#[test]
#[ignore = "needs MOI_IT services (an S3-compatible server at MOI_IT_S3_ENDPOINT)"]
fn the_keys_are_tried_by_a_real_s3_server_and_the_share_that_follows_works() {
    let endpoint = std::env::var("MOI_IT_S3_ENDPOINT").expect("MOI_IT_S3_ENDPOINT");
    let access = std::env::var("MOI_IT_S3_ACCESS_KEY").expect("MOI_IT_S3_ACCESS_KEY");
    let secret = std::env::var("MOI_IT_S3_SECRET_KEY").expect("MOI_IT_S3_SECRET_KEY");
    let fixture = common::minimal_rw("r2-integration");
    common::write_config(
        &fixture,
        "[cloudflare]\ndomain = \"example.com\"\napi_token = \"secret:cloudflare_api_token\"\n",
        Some(&format!("[secrets]\ncloudflare_api_token = \"{API_TOKEN}\"\n")),
    );
    // everything but Cloudflare's API goes to the real network; signatures are checked against real time
    fixture.set_http(real_network());
    let api = FakeCloudflare::new();
    api.serve(&fixture);
    fixture.set_env("MOI_R2_S3_URL", &endpoint);
    fixture.set_now(std::time::SystemTime::now());
    let host: Arc<dyn Host> = fixture.clone();
    let moi = |args: &[&str]| -> Result<String, String> {
        let mut out = Vec::new();
        cli::execute(&cli::parse(args).unwrap(), host.clone(), &mut out)
            .map(|()| String::from_utf8(out).unwrap())
            .map_err(|e| e.to_string())
    };
    // Cloudflare makes the bucket on its S3 side as well; here the S3 server is told separately
    let name = cestmoi::cloudflare::r2::bucket_name(&cestmoi::host::short_hostname(host.as_ref()), "context");
    let share = ContextShare {
        enabled: true,
        endpoint: Some(Secret::new(endpoint.clone())),
        bucket: name.clone(),
        region: "us-east-1".to_string(),
        access_key_id: Some(Secret::new(access.clone())),
        secret_access_key: Some(Secret::new(secret.clone())),
        default_ttl: Dur::from_secs(300),
        max_ttl: Dur::from_secs(300),
        notify: false,
    };
    let bucket = cestmoi::context::share::Bucket::new(&host, &share).unwrap();
    let created = bucket.request("PUT", "", "", &[], b"").unwrap();
    assert!(created.is_success() || created.status == 409, "create bucket: {} {}", created.status, created.text());

    // a secret that is not the key's: the server's own refusal, and nothing written down
    let keys = Path::new("/etc/moi/keys");
    host.write(keys, format!("{access}\nFAKEnotthesecret\n").as_bytes(), 0o600).unwrap();
    let refused = moi(&["cloudflare", "r2", "--context", "--yes", "--keys-from", "/etc/moi/keys"]).unwrap_err();
    assert!(refused.contains("do not work") && refused.contains("HTTP 403"), "{refused}");
    assert!(!host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap().contains("[context.share]"));

    host.write(keys, format!("{access}\n{secret}\n").as_bytes(), 0o600).unwrap();
    moi(&["cloudflare", "r2", "--context", "--yes", "--keys-from", "/etc/moi/keys"]).unwrap();
    assert_eq!(api.buckets(), std::slice::from_ref(&name));
    // the trial left nothing behind
    assert!(bucket.list_under("").unwrap().is_empty());

    // and the section moi wrote is one `moi context share` works with
    let out = moi(&["context", "share", "--ttl", "5m"]).unwrap();
    let url = out.lines().next().unwrap().to_string();
    assert!(url.contains(&format!("/{name}/ctx/")), "{url}");
    let fetched = Client::new(host.clone()).send("GET", &url, &[], None).unwrap();
    assert_eq!(fetched.status, 200, "{}", fetched.text());
    assert_eq!(moi(&["context", "share", "--revoke"]).unwrap(), "1 shared copy deleted: its link no longer works\n");
    assert!(bucket.list_under("").unwrap().is_empty());
}
