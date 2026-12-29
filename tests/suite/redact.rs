//! Redaction rules (ARCHITECTURE.md § Context (Redaction)).

use cestmoi::redact::{self, env_entry, is_sensitive_key, mask_token};

#[test]
fn sensitive_env_keys_are_masked() {
    for e in ["POSTGRES_PASSWORD=hunter2", "CF_DNS_API_TOKEN=abc", "SECRET_KEY_BASE=x", "TUNNEL_TOKEN=y"] {
        assert!(env_entry(e).ends_with("=***"), "{e}");
    }
}

#[test]
fn harmless_env_keys_are_kept() {
    for e in ["TZ=America/New_York", "PUID=1000", "NODE_ENV=production", "EMPTY_PASSWORD="] {
        assert_eq!(env_entry(e), e);
    }
    assert!(!is_sensitive_key("PGDATA"));
    assert!(!is_sensitive_key("org.opencontainers.image.licenses"));
    assert!(is_sensitive_key("PLEX_LICENSE"));
}

/// A secret whose value is a common word hides no other setting that has the same.
#[test]
fn a_word_every_setting_can_have_is_no_secret() {
    let masker = redact::Masker::new(["auto".to_string(), "FAKEtoken01".to_string()]);
    assert_eq!(masker.mask("auto"), "auto");
    assert_eq!(masker.mask("FAKEtoken01"), "***");
}

/// In an env file a value can be a secret under any name.
#[test]
fn an_env_file_keeps_no_value_that_looks_like_a_key() {
    let shown = redact::text_of(
        "/opt/shop/.env",
        "+DB_PASSWORD=hunter2\n+STRIPE=FAKE_51Habcdefghijk0123456789\n PORT=8080\n IMAGE=ghcr.io/example/shop/web:1.2.0\n",
    );
    assert_eq!(shown, "+DB_PASSWORD=***\n+STRIPE=***\n PORT=8080\n IMAGE=ghcr.io/example/shop/web:1.2.0\n");
    let other = "+id = FAKE_51Habcdefghijk0123456789\n";
    assert_eq!(redact::text_of("/etc/shop.conf", other), other);
}

#[test]
fn tokens_keep_last_four() {
    assert_eq!(mask_token("FAKEres0001"), "…0001");
    assert_eq!(mask_token("short"), "short");
}

#[test]
fn text_masks_secrets_by_shape() {
    for (input, expected) in [
        // env files and env lists
        ("POSTGRES_PASSWORD=hunter2", "POSTGRES_PASSWORD=***"),
        ("   \"TUNNEL_TOKEN=FAKEtunnel000\",", "   \"TUNNEL_TOKEN=***\","),
        ("+  -e CF_DNS_API_TOKEN=FAKEcf000 \\", "+  -e CF_DNS_API_TOKEN=*** \\"),
        ("SONARR_KEY=\"FAKE key with spaces\"; next", "SONARR_KEY=\"***\"; next"),
        ("TZ=America/New_York PUID=1000", "TZ=America/New_York PUID=1000"),
        // URLs with credentials
        (
            "DATABASE_URL=postgres://outline:FAKEpw@db:5432/outline",
            "DATABASE_URL=postgres://outline:***@db:5432/outline",
        ),
        ("see https://example.com/a:b@c for details", "see https://example.com/a:b@c for details"),
        // push and ping tokens keep their last four characters
        (
            "curl http://uptime.home/api/push/FAKEresourcesTok01?status=up",
            "curl http://uptime.home/api/push/…ok01?status=up",
        ),
        ("https://hc-ping.com/FAKEpingkey0000000000/slug", "https://hc-ping.com/…0000/slug"),
        // key: value forms
        ("  password: hunter2", "  password: ***"),
        ("  \"api_token\": \"FAKEtoken\",", "  \"api_token\": \"***\","),
        ("secret_access_key = \"FAKEsecret\"", "secret_access_key = \"***\""),
        ("-    smtpPassword: old", "-    smtpPassword: ***"),
        ("password = \"secret:kuma_password\"", "password = \"secret:kuma_password\""),
        ("  labels: {", "  labels: {"),
        ("image: postgres:18", "image: postgres:18"),
        // shadow
        ("alex:$y$j9T$FAKEsalt$FAKEhash:20400:0:99999:7:::", "alex:***:20400:0:99999:7:::"),
        ("root:!:20400:0:99999:7:::", "root:!:20400:0:99999:7:::"),
    ] {
        assert_eq!(redact::line(input), expected, "{input}");
    }
    assert_eq!(redact::text("A_SECRET=x\nplain\nB_TOKEN=y"), "A_SECRET=***\nplain\nB_TOKEN=***");
}
