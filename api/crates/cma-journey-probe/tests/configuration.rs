use std::process::Command;

use serde_json::json;
use tempfile::TempDir;

#[test]
fn initialization_accepts_only_valid_probe_identifiers() {
    let limit = "a".repeat(128);
    let too_long = "a".repeat(129);
    for (identifier, accepted) in [
        ("probe:_-9.v", true),
        ("...", true),
        (limit.as_str(), true),
        ("", false),
        (".", false),
        ("..", false),
        ("with/slash", false),
        ("with space", false),
        ("café", false),
        (too_long.as_str(), false),
    ] {
        let temp = TempDir::new().unwrap();
        let state = temp.path().join("state.sqlite");
        let witness = temp.path().join("witness.sqlite");
        let config = temp.path().join("journey.json");
        let origin = "https://journey.example.test/";
        std::fs::write(&config, json!({
            "environment": identifier,
            "location": "test",
            "revision": "rev-1",
            "candidate": "fixture:1",
            "runner_sha": option_env!("CMA_JOURNEY_BUILD_SHA")
                .unwrap_or("0123456789012345678901234567890123456789"),
            "state_path": state,
            "witness_path": witness,
            "listen": "127.0.0.1:0",
            "web": origin,
            "issuer": origin,
            "cma": origin,
            "gateway": origin,
            "owner_bearer_file": temp.path().join("unused-owner"),
            "gateway_bearer_file": temp.path().join("unused-gateway"),
            "reference": {
                "agent": "agent", "sandbox": "sandbox", "run": "3", "after": 2,
                "answer": "fixture", "channel": "cmaeg1.ch.fixture", "event": "event", "consumer": "reader"
            }
        }).to_string()).unwrap();

        let output = Command::new(env!("CARGO_BIN_EXE_cma-journey-probe"))
            .arg("init")
            .arg(&config)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.success(),
            accepted,
            "{identifier:?}: {stderr}"
        );
        assert_eq!(state.exists(), accepted, "{identifier:?}");
        assert_eq!(witness.exists(), accepted, "{identifier:?}");
        if !accepted {
            assert!(stderr.contains("invalid location, revision, state paths or schedule offset"));
        }
    }
}
