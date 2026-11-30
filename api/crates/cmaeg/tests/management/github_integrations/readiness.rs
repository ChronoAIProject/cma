use std::{path::Path, time::Duration};

use reqwest::{Client, StatusCode};
use tokio::{process::Child, time};

const POLL_INTERVAL: Duration = Duration::from_millis(20);
// The optional initializer has a 30-second budget after checking the base guard.
const INITIALIZATION_BUDGET: Duration = Duration::from_secs(35);
const CAPABILITIES_BUDGET: Duration = Duration::from_secs(10);

pub(super) async fn wait_for_initialization(child: &mut Child, log: &Path) {
    time::timeout(INITIALIZATION_BUDGET, async {
        loop {
            if let Some(status) = child
                .try_wait()
                .expect("stage=github_initialization outcome=child_status_unavailable")
            {
                panic!(
                    "stage=github_initialization outcome=child_exited code={:?}",
                    status.code()
                );
            }
            let output = std::fs::read_to_string(log)
                .expect("stage=github_initialization outcome=log_unavailable");
            if let Some(outcome) = initialization_outcome(&output) {
                assert_eq!(
                    outcome, "ready",
                    "stage=github_initialization outcome={outcome}"
                );
                return;
            }
            time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .expect("stage=github_initialization outcome=deadline_elapsed budget_secs=35");
}

// Read only fixed event markers. Child logs can contain fixture data.
fn initialization_outcome(output: &str) -> Option<&'static str> {
    let events = output.lines().filter_map(|line| {
        line.split_once(" cmaeg::github::startup: ")
            .map(|(_, event)| event)
    });
    for event in events {
        if event == "GitHub integration storage is ready" {
            return Some("ready");
        }
        if event.starts_with("Gateway RECORDS guard migration did not complete;") {
            return Some("base_guard_migration_failed");
        }
        if event.starts_with("GitHub initialization did not complete;") {
            let reason = event.split_ascii_whitespace().find_map(|field| {
                field
                    .strip_prefix("reason=")
                    .map(|value| value.trim_matches('"'))
            });
            return Some(match reason {
                Some("schema_marker_unavailable_or_unsupported") => {
                    "schema_marker_unavailable_or_unsupported"
                }
                Some("database_authority_unavailable") => "database_authority_unavailable",
                Some("startup_migration_permission_required") => {
                    "startup_migration_permission_required"
                }
                Some("startup_migration_failed") => "startup_migration_failed",
                Some("startup_initialization_timeout") => "startup_initialization_timeout",
                Some("storage_verification_failed") => "storage_verification_failed",
                _ => "storage_initialization_failed",
            });
        }
    }
    None
}

pub(super) async fn wait_for_capabilities(client: &Client, base: &str) {
    #[derive(serde::Deserialize)]
    struct Capabilities {
        store_ready: bool,
    }

    let url = format!("{base}/v1/github/capabilities");
    let mut last = "no_response";
    let result = time::timeout(CAPABILITIES_BUDGET, async {
        loop {
            let response = client
                .get(&url)
                .bearer_auth("token-alice")
                .timeout(Duration::from_secs(2))
                .send()
                .await;
            match response {
                Ok(response) => {
                    assert_eq!(
                        response.status(),
                        StatusCode::OK,
                        "stage=github_capabilities outcome=unexpected_http_status"
                    );
                    last = "reading_response_body";
                    last = match response.json::<Capabilities>().await {
                        Ok(capabilities) if capabilities.store_ready => return,
                        Ok(_) => "store_not_ready",
                        Err(error) if error.is_timeout() => "response_body_timed_out",
                        Err(_) => panic!("stage=github_capabilities outcome=invalid_response"),
                    };
                }
                Err(error) if error.is_connect() || error.is_timeout() => {
                    last = if error.is_timeout() {
                        "request_timed_out"
                    } else {
                        "connection_unavailable"
                    };
                }
                Err(_) => panic!("stage=github_capabilities outcome=request_failed"),
            }
            time::sleep(POLL_INTERVAL).await;
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "stage=github_capabilities outcome=deadline_elapsed budget_secs=10 last={last}"
    );
}
