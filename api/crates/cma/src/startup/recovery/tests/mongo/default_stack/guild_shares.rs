//! The Guild share switch across a full startup, over real MongoDB and HTTP.
use std::{process::Stdio, time::Duration};

use layer2_core::{
    guild_shares::{GuildShare, GuildShareId, GuildShareState, GuildShareStore as _},
    AgentId, SubjectId,
};
use serde_json::{json, Value};

use super::super::{bind_test_address, http, inventory_stub, until_ready_with_budget};
use super::{identity, production_binary, Fixture, Instant, StatusCode, TcpListener};
use crate::store::guild_shares::MongoGuildShareStore;

const SWITCH: &str = "CHRONO_GUILD_SHARES_ENABLED";
const SHARES: &str = "/api/v1/guild-shares";
const SEEDED: &str = "gsh_11111111111111111111111111111111";

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn guild_share_switch_requires_schema_and_authority_before_serving() {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(Box::pin(exercise_guild_share_switch()));
}

/// The identity provider and an idle Sandbox provider behind one address.
async fn upstream() -> (String, tokio::task::JoinHandle<()>) {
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

/// Starts the service and signs the fixture owner in.
async fn serving(
    fixture: &Fixture,
    upstream: &str,
    switch: Option<&str>,
) -> (tokio::process::Child, String, reqwest::Client) {
    let bind = bind_test_address();
    let origin = format!("http://{bind}");
    let started = Instant::now();
    let mut command = candidate(fixture, &bind, upstream);
    if let Some(value) = switch {
        command.env(SWITCH, value);
    }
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

/// With the switch on, startup must end with `reason` instead of serving.
/// The fixture process reports why it stopped on its error stream.
async fn refused(fixture: &Fixture, upstream: &str, credential: Option<&str>, reason: &str) {
    let mut command = fixture.command(&bind_test_address(), upstream, "isolated");
    command.env(SWITCH, "true");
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

async fn call(request: reqwest::RequestBuilder) -> (StatusCode, Value) {
    let response = request
        .bearer_auth(identity::ACCESS_TOKEN)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

async fn exercise_guild_share_switch() {
    let (upstream, provider) = upstream().await;
    let unknown_agent = json!({"guild_workspace_id": "ws_fixture", "agent_id": "agt_unknown"});
    let empty = json!({"items": [], "next": null});

    // Off by default: the service starts without the schema and makes no share.
    let fixture = Box::pin(Fixture::start(0, false)).await;
    let (mut child, origin, client) = serving(&fixture, &upstream, None).await;
    let (status, problem) = call(
        client
            .post(format!("{origin}{SHARES}"))
            .json(&unknown_agent),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    assert_eq!(problem["code"], "guild_shares_disabled");
    let (status, page) = call(client.get(format!("{origin}{SHARES}"))).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page, empty);
    child.kill().await.unwrap();
    fixture.cleanup().await;

    // On, before the schema step has run.
    let fixture = Box::pin(Fixture::start(0, false)).await;
    refused(
        &fixture,
        &upstream,
        None,
        "guild share schema must be migrated",
    )
    .await;
    fixture.prepare_guild_share_schema().await;
    // A change to a share also ends its launch grant, so that schema step is
    // required before serving as well.
    refused(
        &fixture,
        &upstream,
        None,
        "guild launch schema must be migrated",
    )
    .await;
    fixture.prepare_guild_launch_schema().await;
    // On, with a credential that was never granted the collection. This
    // MongoDB authenticates the user without enforcing its grants, so the
    // schema read succeeds and the privilege check is what refuses.
    let ungranted = fixture.uri_without_guild_share_authority().await;
    refused(
        &fixture,
        &upstream,
        Some(&ungranted),
        "guild share authority is incomplete",
    )
    .await;

    // On, with the schema and the generated runtime role.
    let (mut child, origin, client) = serving(&fixture, &upstream, Some("true")).await;
    let (status, page) = call(client.get(format!("{origin}{SHARES}"))).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page, empty);
    // Creation reaches the Agent records: this owner has no such Agent.
    let (status, problem) = call(
        client
            .post(format!("{origin}{SHARES}"))
            .json(&unknown_agent),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{problem}");
    assert_eq!(problem["code"], "guild_share_not_found");

    // A stored share is served from MongoDB. Its Agent does not exist, so the
    // read closes it: the response shows the service both read and wrote the
    // record with the runtime credential.
    let agent = AgentId("agt_removed".into());
    let at = "2026-01-01T00:00:00Z";
    MongoGuildShareStore::handles(&fixture.db)
        .insert(&GuildShare {
            share_id: GuildShareId(SEEDED.into()),
            owner: SubjectId::new("fixture-owner"),
            guild_workspace_id: "ws_fixture".into(),
            current_agent_id: agent.clone(),
            agent_lineage: vec![agent],
            state: GuildShareState::Active,
            mapping_version: 1,
            created_at: at.into(),
            updated_at: at.into(),
        })
        .await
        .unwrap();
    let (status, share) = call(client.get(format!("{origin}{SHARES}/{SEEDED}"))).await;
    assert_eq!(status, StatusCode::OK, "{share}");
    assert_eq!(share["state"], "closed");
    assert_eq!(share["mapping_version"], 2);
    let (status, page) = call(client.get(format!("{origin}{SHARES}"))).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"], json!([share]));

    // Its launch grants are read from MongoDB too. None can be given: the
    // launch switch cannot be turned on in this version.
    let grants = format!("{origin}{SHARES}/{SEEDED}/launch-grants");
    let (status, page) = call(client.get(&grants)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page, empty);
    let (status, problem) = call(
        client
            .post(&grants)
            .header("idempotency-key", "fixture-grant-1")
            .json(&json!({"expected_version": 2, "access": "owner",
                "expires_at": "2099-01-01T00:00:00Z"})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    assert_eq!(problem["code"], "guild_launch_disabled");

    child.kill().await.unwrap();
    provider.abort();
    assert!(provider.await.unwrap_err().is_cancelled());
    fixture.cleanup().await;
}
