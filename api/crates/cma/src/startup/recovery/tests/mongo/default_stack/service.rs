//! The service as these tests start it: the real binary against the
//! fixture's MongoDB, with the identity provider and an idle Sandbox
//! provider beside it.
use std::{process::Stdio, time::Duration};

use super::super::{ChildListener, http, inventory_stub, until_ready_with_budget};
use super::{identity, production_binary, Fixture, Instant, TcpListener};

/// The identity provider and an idle Sandbox provider behind one address.
pub(super) async fn upstream() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let routes =
        identity::routes(&format!("http://{address}")).fallback(
            |uri: axum::http::Uri| async move {
                axum::Json(inventory_stub::provider_response(uri.path()))
            },
        );
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    (address, server)
}

fn candidate(fixture: &Fixture, bind: &str, upstream: &str) -> tokio::process::Command {
    let mut command = fixture.configured_command(production_binary(), bind, upstream, "isolated");
    command
        .env_remove("RUST_MIN_STACK")
        .env("CHRONO_AUTH_MODE", "provider")
        .env("CHRONO_NYXID_BASE_URL", format!("http://{upstream}"))
        .env(
            "CHRONO_NYXID_PUBLIC_URL",
            "https://identity.fixture.example",
        )
        .env("CHRONO_NYXID_CLIENT_ID", "synthetic-client")
        .env("CHRONO_NYXID_CLIENT_SECRET", "synthetic-value");
    command
}

/// Starts the service with `switches` set and signs the fixture owner in.
pub(super) async fn serving(
    fixture: &Fixture,
    upstream: &str,
    switches: &[(&str, &str)],
) -> (tokio::process::Child, String, reqwest::Client) {
    let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
    let bind = reservation.address.to_string();
    let origin = format!("http://{bind}");
    let started = Instant::now();
    let mut command = candidate(fixture, &bind, upstream);
    command.envs(switches.iter().copied());
    let mut child = command.stderr(Stdio::inherit()).spawn().unwrap();
    until_ready_with_budget(
        &http(),
        &origin,
        "/readyz",
        &mut child,
        started,
        Duration::from_secs(20),
    )
    .await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    identity::sign_in(&client, &origin).await;
    (child, origin, client)
}

/// With `switches` set, startup must end with `reason` instead of serving.
/// The fixture process reports why it stopped on its error stream.
pub(super) async fn unready(
    fixture: &Fixture,
    upstream: &str,
    switches: &[(&str, &str)],
    credential: Option<&str>,
    reason: &str,
) {
    let mut command = fixture.command("127.0.0.1:0", upstream, "isolated");
    command.envs(switches.iter().copied());
    if let Some(uri) = credential {
        command.env("CHRONO_MONGODB_URI", uri);
    }
    let child = command.spawn().unwrap();
    let output = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
        .await
        .expect("startup must refuse instead of serving")
        .unwrap();
    let evidence = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{evidence}");
    assert!(
        evidence.contains(reason),
        "startup refused for another reason: {evidence}"
    );
}

/// The service itself, given `switches`, must stop with `reason` before it
/// serves anything.
pub(super) async fn misconfigured(
    fixture: &Fixture,
    upstream: &str,
    switches: &[(&str, &str)],
    reason: &str,
) {
    let mut command = candidate(fixture, "127.0.0.1:0", upstream);
    command.envs(switches.iter().copied());
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
        .await
        .expect("the service must stop instead of serving")
        .unwrap();
    let evidence = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{evidence}");
    assert!(
        evidence.contains(reason),
        "the service stopped for another reason: {evidence}"
    );
}
