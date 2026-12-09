use std::{future::Future, time::Duration};

use reqwest::{Client, StatusCode};
use tokio::{process::Child, time};

use super::EphemeralGateway;

const POLL_INTERVAL: Duration = Duration::from_millis(20);
// Startup can converge the base guard before the 30-second GitHub initializer.
const CAPABILITIES_BUDGET: Duration = Duration::from_secs(45);

pub(super) async fn wait_for_github(client: &Client, gateway: &mut EphemeralGateway) {
    let capabilities = wait_for_capabilities(client, &gateway.base);
    if let Err(failure) = while_running(&mut gateway.child, capabilities).await {
        let logs_complete = if matches!(gateway.child.try_wait(), Ok(Some(_))) {
            gateway.finish_logs().await
        } else {
            false
        };
        let Ok(output) = std::fs::read_to_string(&gateway.log_path) else {
            panic!("stage=github_capabilities outcome={failure} log_unavailable");
        };
        let initialization = initialization_outcome(&output).unwrap_or("unobserved");
        let drain = output.lines().any(|line| {
            line.ends_with(" cmaeg::replicas::drain: Event Gateway replica drain requested")
        });
        let membership = membership_outcome(&output);
        panic!(
            "stage=github_capabilities outcome={failure} initialization={initialization} drain={drain} membership={membership} logs_complete={logs_complete}"
        );
    }
}

fn membership_outcome(output: &str) -> &'static str {
    const MARKER: &str =
        " cmaeg::replicas::membership::renewal: replica membership authority withdrawn failure=";
    let Some((_, reason)) = output
        .lines()
        .rev()
        .find_map(|line| line.split_once(MARKER))
    else {
        return "unobserved";
    };
    match reason {
        "Expired" => "expired",
        "IdentityMismatch" => "identity_mismatch",
        "Protocol" => "protocol",
        _ => "withdrawn",
    }
}

async fn while_running(
    child: &mut Child,
    ready: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    let status = tokio::select! {
        biased;
        status = child.wait() => status.map(Some),
        result = ready => {
            result?;
            child.try_wait()
        }
    };
    match status {
        Ok(None) => Ok(()),
        Ok(Some(status)) => Err(format!("child_exited ({status})")),
        Err(_) => Err("child_status_unavailable".into()),
    }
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

async fn wait_for_capabilities(client: &Client, base: &str) -> Result<(), String> {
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
                    if response.status() != StatusCode::OK {
                        return Err(format!("unexpected_http_status ({})", response.status()));
                    }
                    last = "reading_response_body";
                    last = match response.json::<Capabilities>().await {
                        Ok(capabilities) if capabilities.store_ready => return Ok(()),
                        Ok(_) => "store_not_ready",
                        Err(error) if error.is_timeout() => "response_body_timed_out",
                        Err(_) => return Err("invalid_response".into()),
                    };
                }
                Err(error) if error.is_connect() || error.is_timeout() => {
                    last = if error.is_timeout() {
                        "request_timed_out"
                    } else {
                        "connection_unavailable"
                    };
                }
                Err(_) => return Err("request_failed".into()),
            }
            time::sleep(POLL_INTERVAL).await;
        }
    })
    .await;
    result.unwrap_or_else(|_| Err(format!("deadline_elapsed last={last}")))
}

#[cfg(unix)]
#[tokio::test]
async fn a_clean_child_exit_is_a_readiness_failure() {
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "exit 0"])
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let outcome = time::timeout(
        Duration::from_secs(5),
        while_running(&mut child, std::future::pending()),
    )
    .await
    .expect("child exit must interrupt the readiness probe");

    assert_eq!(outcome, Err("child_exited (exit status: 0)".into()));
}
