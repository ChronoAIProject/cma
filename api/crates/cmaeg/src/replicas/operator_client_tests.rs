use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use cmaeg_core::seal::open_connection;

#[test]
fn targets_accept_http_https_ipv4_ipv6_and_dns_but_refuse_ambiguous_urls() {
    for (value, local) in [
        ("http://127.0.0.1:8090", true),
        ("http://[::1]:8090", true),
        ("https://localhost:8090/", true),
        ("http://operator.invalid:8090", false),
        ("https://operator.invalid", false),
        ("http://10.1.2.3:8090", false),
        ("https://[fd00::2]:8443", false),
    ] {
        assert_eq!(Target::parse(value).unwrap().loopback(), local);
    }
    for value in [
        "",
        "operator.invalid",
        "ftp://operator.invalid",
        "file:///tmp/test",
        "http://user@operator.invalid",
        "https://user:pass@operator.invalid",
        "http://operator.invalid/path",
        "http://operator.invalid?query=1",
        "http://operator.invalid#fragment",
        "http://operator.invalid:0",
    ] {
        assert!(Target::parse(value).is_err(), "{value}");
    }
}

#[test]
fn minimal_environment_builds_v2_request_without_server_configuration() {
    use ring::rand::SecureRandom;
    let mut key = [0; 32];
    ring::rand::SystemRandom::new().fill(&mut key).unwrap();
    let key = format!("1:{}", STANDARD.encode(key));
    let file = std::env::temp_dir().join(format!("operator-key-fixture-{}", uuid::Uuid::new_v4()));
    std::fs::write(&file, format!("{key}\n")).unwrap();
    for (via_file, invalid_listen) in [(false, false), (true, false), (false, true)] {
        let mut process = std::process::Command::new(std::env::current_exe().unwrap());
        process
            .args([
                "--exact",
                "replicas::operator_client::tests::minimal_environment_child",
                "--ignored",
            ])
            .env_clear()
            .env("CMAEG_PUBLIC_URL", "https://operator-fixture.invalid");
        if via_file {
            process.env("CMAEG_MASTER_KEYS_FILE", &file);
        } else {
            process.env("CMAEG_MASTER_KEYS", &key);
        }
        if invalid_listen {
            process.env("CMAEG_LISTEN", "invalid-and-unused");
        }
        let output = process.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::remove_file(file).unwrap();
}

#[test]
#[ignore = "runs in an isolated subprocess with only operator settings"]
fn minimal_environment_child() {
    let config =
        Config::from_env(Some(Target::parse("http://operator.invalid:8090").unwrap())).unwrap();
    let client = client().unwrap();
    let bodies = [
        (
            operator_http::PATH,
            br#"{"action":"list","request":null,"audit":null}"#.to_vec(),
        ),
        (drain::PATH, Vec::new()),
    ];
    let requests = bodies
        .iter()
        .map(|(path, body)| {
            config
                .request(&client, path, body.clone())
                .unwrap()
                .build()
                .unwrap()
        })
        .collect::<Vec<_>>();
    let v2 = operator_auth::Verifier::new(std::sync::Arc::new(config.keys), &config.origin);
    for (request, (path, body)) in requests.iter().zip(&bodies) {
        assert_eq!(
            request.url().as_str(),
            format!("http://operator.invalid:8090{path}")
        );
        let raw = request.headers()["authorization"]
            .to_str()
            .unwrap()
            .strip_prefix("Bearer ")
            .unwrap();
        assert!(v2
            .authorize(
                "10.1.2.3:42000".parse().unwrap(),
                raw,
                path,
                body,
                time::OffsetDateTime::now_utc().unix_timestamp()
            )
            .is_some());
    }
}

#[test]
fn loopback_targets_mint_existing_v1_formats() {
    use ring::rand::SecureRandom;
    let mut material = [0; 32];
    ring::rand::SystemRandom::new().fill(&mut material).unwrap();
    let config = Config {
        keys: MasterKeyRing::parse(&format!("1:{}", STANDARD.encode(material))).unwrap(),
        origin: "https://operator-fixture.invalid".into(),
        target: Target::parse("http://[::1]:8090").unwrap(),
    };
    for (path, purpose) in [
        (operator_http::PATH, "cmaeg_replica_operator_v1"),
        (drain::PATH, "cmaeg_replica_drain_v1"),
    ] {
        let request = config
            .request(&client().unwrap(), path, Vec::new())
            .unwrap()
            .build()
            .unwrap();
        let raw = request.headers()["authorization"]
            .to_str()
            .unwrap()
            .strip_prefix("Bearer ")
            .unwrap();
        let payload = open_connection(&config.keys, purpose, raw.as_bytes())
            .unwrap()
            .payload;
        let payload: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(payload["purpose"], purpose);
        assert_eq!(payload["port"], 8090);
        assert_eq!(payload["path"], path);
    }
}
