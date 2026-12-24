//! The Guild share and launch switches across a full startup, over real
//! MongoDB and HTTP.
use std::{
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use layer2_core::{
    guild_shares::{GuildShare, GuildShareId, GuildShareState, GuildShareStore as _},
    AgentId, SubjectId,
};
use mongodb::bson::{doc, Document};
use serde_json::{json, Value};

use super::super::{bind_test_address, http, inventory_stub, until_ready_with_budget};
use super::{identity, production_binary, Fixture, Instant, StatusCode, TcpListener};
use crate::store::account_notices::COLLECTION as NOTICES;
use crate::store::guild_launch::{ARCHIVE_TODOS, GRANTS};
use crate::store::guild_shares::MongoGuildShareStore;

const SWITCH: &str = "CHRONO_GUILD_SHARES_ENABLED";
const LAUNCHES: &str = "CHRONO_GUILD_LAUNCH_ENABLED";
const DAILY: &str = "CHRONO_GUILD_LAUNCH_DAILY_LIMIT";
const TOTAL: &str = "CHRONO_GUILD_LAUNCH_TOTAL_LIMIT";
const WAIT: &str = "CHRONO_GUILD_LAUNCH_APPROVAL_WAIT_SECONDS";
const EVENTS: &str = "CHRONO_IDENTITY_EVENTS_ENABLED";
const SIGNING_SECRET: &str = "CHRONO_IDENTITY_EVENTS_SIGNING_SECRET";
/// What this fixture's identity source signs its deliveries with.
const SIGNED_WITH: &str = "synthetic-signing-value";
const EVENT_ROUTE: &str = "/api/v1/identity-events";
const EVENT: &str = "3f2b8a61-7c4d-4e1f-9a5b-0d6c2e8f4a17";
/// A grant written straight into the database, already past its time.
const LAPSED: &str = "ggr_22222222222222222222222222222222";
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

/// Starts the service with `switches` set and signs the fixture owner in.
async fn serving(
    fixture: &Fixture,
    upstream: &str,
    switches: &[(&str, &str)],
) -> (tokio::process::Child, String, reqwest::Client) {
    let bind = bind_test_address();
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

/// With the switch on, startup must end with `reason` instead of serving.
async fn refused(fixture: &Fixture, upstream: &str, credential: Option<&str>, reason: &str) {
    unready(fixture, upstream, &[(SWITCH, "true")], credential, reason).await;
}

/// With `switches` set, startup must end with `reason` instead of serving.
/// The fixture process reports why it stopped on its error stream.
async fn unready(
    fixture: &Fixture,
    upstream: &str,
    switches: &[(&str, &str)],
    credential: Option<&str>,
    reason: &str,
) {
    let mut command = fixture.command(&bind_test_address(), upstream, "isolated");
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
async fn misconfigured(fixture: &Fixture, upstream: &str, switches: &[(&str, &str)], reason: &str) {
    let mut command = candidate(fixture, &bind_test_address(), upstream);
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

/// Asks for a launch grant on the seeded share, to last one day.
async fn grant(client: &reqwest::Client, origin: &str, key: &str) -> (StatusCode, Value) {
    let expires_at = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(86_400));
    call(
        client
            .post(format!("{origin}{SHARES}/{SEEDED}/launch-grants"))
            .header("idempotency-key", key)
            .json(&json!({"expected_version": 2, "access": "owner", "expires_at": expires_at})),
    )
    .await
}

/// Delivers `body` to the event route as the identity source would, signed
/// now with `secret`, or unsigned.
async fn deliver(origin: &str, body: &str, secret: Option<&str>) -> StatusCode {
    let sent = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let timestamp = sent.as_secs().to_string();
    let mut request = http()
        .post(format!("{origin}{EVENT_ROUTE}"))
        .header("content-type", "application/json")
        .header("x-nyxid-delivery-id", EVENT)
        .header("x-nyxid-timestamp", &timestamp)
        .body(body.to_owned());
    if let Some(secret) = secret {
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
        let tag = ring::hmac::sign(&key, format!("{timestamp}.{body}").as_bytes());
        let tag: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        request = request.header("x-nyxid-signature", format!("sha256={tag}"));
    }
    request.send().await.unwrap().status()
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
    let disabled_at = layer2_core::rfc3339_at(SystemTime::now() - Duration::from_secs(5));
    let event = json!({"event_id": EVENT, "occurred_at": disabled_at,
        "event_type": "user.disabled", "data": {"user_id": "fixture-owner"}})
    .to_string();

    // Off by default: the service starts without the schema and makes no share.
    let fixture = Box::pin(Fixture::start(0, false)).await;
    let (mut child, origin, client) = serving(&fixture, &upstream, &[]).await;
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
    // Nor does it take the identity source's events: there is no such path.
    let answer = deliver(&origin, &event, Some(SIGNED_WITH)).await;
    assert_eq!(answer, StatusCode::NOT_FOUND);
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
    // So is the step for what is recorded against the uses of those grants:
    // work that began under one is stopped by reading it, launches on or off.
    refused(
        &fixture,
        &upstream,
        None,
        "guild launch mark schema must be migrated",
    )
    .await;
    fixture.prepare_guild_launch_mark_schema().await;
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
    let (mut child, origin, client) = serving(&fixture, &upstream, &[(SWITCH, "true")]).await;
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

    // Its launch grants are read from MongoDB too. None is given while the
    // launch switch is off.
    let grants = format!("{origin}{SHARES}/{SEEDED}/launch-grants");
    let (status, page) = call(client.get(&grants)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page, empty);
    let (status, problem) = grant(&client, &origin, "fixture-grant-1").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    assert_eq!(problem["code"], "guild_launch_disabled");
    child.kill().await.unwrap();

    // The launch switch needs the share switch. Alone it stops the service.
    misconfigured(
        &fixture,
        &upstream,
        &[(LAUNCHES, "true")],
        "CHRONO_GUILD_LAUNCH_ENABLED requires CHRONO_GUILD_SHARES_ENABLED",
    )
    .await;

    // Launches are not on without the wait a turn may spend on an approval.
    // Shares alone did not need it.
    misconfigured(
        &fixture,
        &upstream,
        &[(SWITCH, "true"), (LAUNCHES, "true")],
        "CHRONO_GUILD_LAUNCH_ENABLED requires CHRONO_GUILD_LAUNCH_APPROVAL_WAIT_SECONDS",
    )
    .await;
    // Nor without hearing from the identity source when an owner can no
    // longer sign in. Shares alone did not need that either.
    misconfigured(
        &fixture,
        &upstream,
        &[(SWITCH, "true"), (LAUNCHES, "true"), (WAIT, "1800")],
        "CHRONO_GUILD_LAUNCH_ENABLED requires CHRONO_IDENTITY_EVENTS_ENABLED",
    )
    .await;
    // Hearing it needs the secret its deliveries are signed with, and the
    // schema step for what is recorded of them, before anything is served.
    misconfigured(
        &fixture,
        &upstream,
        &[(SWITCH, "true"), (EVENTS, "true")],
        "CHRONO_IDENTITY_EVENTS_ENABLED requires CHRONO_IDENTITY_EVENTS_SIGNING_SECRET",
    )
    .await;
    let hearing = [
        (SWITCH, "true"),
        (EVENTS, "true"),
        (SIGNING_SECRET, SIGNED_WITH),
    ];
    let reason = "account notice schema must be migrated";
    unready(&fixture, &upstream, &hearing, None, reason).await;
    fixture.prepare_account_notice_schema().await;

    // With launches off the events are taken all the same: a delivery
    // signed by the source is recorded and acted on by the service's own
    // credential, and one signed by anybody else is turned away.
    let (mut child, origin, _) = serving(&fixture, &upstream, &hearing).await;
    let notices = fixture.db.collection::<Document>(NOTICES);
    for signer in [None, Some("another-value")] {
        let answer = deliver(&origin, &event, signer).await;
        assert_eq!(answer, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(notices.count_documents(doc! {}).await.unwrap(), 0);
    for _ in 0..2 {
        let taken = deliver(&origin, &event, Some(SIGNED_WITH)).await;
        assert_eq!(taken, StatusCode::NO_CONTENT);
    }
    assert_eq!(notices.count_documents(doc! {}).await.unwrap(), 1);
    // Acted on once, it waits out its grace before it is finished.
    let deadline = Instant::now() + Duration::from_secs(30);
    let notice = loop {
        let row = notices
            .find_one(doc! {"_id": EVENT})
            .await
            .unwrap()
            .unwrap();
        if row.get_str("due_at").unwrap() > row.get_str("received_at").unwrap() {
            break row;
        }
        assert!(Instant::now() < deadline, "the notice was left as {row}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    assert_eq!(notice.get_str("state").unwrap(), "pending");
    assert_eq!(notice.get_str("subject").unwrap(), "fixture-owner");
    assert_eq!(notice.get_str("disabled_at").unwrap(), disabled_at);
    child.kill().await.unwrap();
    let on = [
        (SWITCH, "true"),
        (LAUNCHES, "true"),
        (WAIT, "1800"),
        (EVENTS, "true"),
        (SIGNING_SECRET, SIGNED_WITH),
    ];

    // Both on, no limit configured: the service serves and gives no grant.
    let (mut child, origin, client) = serving(&fixture, &upstream, &on).await;
    let (status, problem) = grant(&client, &origin, "fixture-grant-2").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    assert_eq!(problem["code"], "guild_launch_limits_unconfigured");
    child.kill().await.unwrap();

    // Both on with both limits: a request is decided by the share itself.
    // This one is closed, so it is refused for that and nothing else.
    let limited = [
        (SWITCH, "true"),
        (LAUNCHES, "true"),
        (WAIT, "1800"),
        (EVENTS, "true"),
        (SIGNING_SECRET, SIGNED_WITH),
        (DAILY, "20"),
        (TOTAL, "200"),
    ];
    let (mut child, origin, client) = serving(&fixture, &upstream, &limited).await;
    let (status, problem) = grant(&client, &origin, "fixture-grant-3").await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(problem["code"], "guild_share_closed");
    child.kill().await.unwrap();

    // The ending rounds run in the service whenever shares are on, with
    // launches switched off again: a grant past its time is ended, its
    // ending completed and its one notice recorded, by the service's own
    // credential.
    let at = |seconds: u64, earlier: bool| {
        let now = SystemTime::now();
        let offset = Duration::from_secs(seconds);
        layer2_core::rfc3339_at(if earlier { now - offset } else { now + offset })
    };
    let records = fixture.db.collection::<Document>(GRANTS);
    records
        .insert_one(doc! {"_id": LAPSED, "document_schema_version": 1_i64,
        "owner": "fixture-owner", "guild_workspace_id": "ws_fixture", "share_id": SEEDED,
        "agent_id": "agt_removed", "mapping_version": 1_i64, "access": "owner",
        "state": "active", "granted_at": at(7200, true), "expires_at": at(60, true),
        "used_total": 0_i64, "usage_day": &at(7200, true)[..10], "used_today": 0_i64,
        "admission_fence": 0_i64, "key_sha256": "0".repeat(64)})
        .await
        .unwrap();
    let (mut child, origin, client) = serving(&fixture, &upstream, &[(SWITCH, "true")]).await;
    let deadline = Instant::now() + Duration::from_secs(30);
    let ended = loop {
        let row = records
            .find_one(doc! {"_id": LAPSED})
            .await
            .unwrap()
            .unwrap();
        let phase = row.get_document("end").and_then(|end| end.get_str("phase"));
        if phase.ok() == Some("done") {
            break row;
        }
        assert!(Instant::now() < deadline, "the grant was left as {row}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    assert_eq!(ended.get_str("state").unwrap(), "ended");
    let end = ended.get_document("end").unwrap();
    assert_eq!(end.get_str("reason").unwrap(), "expired");
    let todos = fixture.db.collection::<Document>(ARCHIVE_TODOS);
    let todo = todos.find_one(doc! {}).await.unwrap().unwrap();
    assert_eq!(todo.get_str("_id").unwrap(), LAPSED);
    assert_eq!(todo.get_str("share_id").unwrap(), SEEDED);
    assert_eq!(todos.count_documents(doc! {}).await.unwrap(), 1);
    // The owner reads the ended grant and its runs through the routes.
    let (status, page) = call(client.get(format!("{origin}{SHARES}/{SEEDED}/launch-grants"))).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["grant_id"], LAPSED);
    assert_eq!(page["items"][0]["state"], "ended");
    assert_eq!(page["items"][0]["end"]["reason"], "expired");
    assert_eq!(page["items"][0]["end"]["phase"], "done");
    let runs = format!("{origin}{SHARES}/{SEEDED}/launch-grants/{LAPSED}/uses");
    let (status, page) = call(client.get(runs)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page, empty);

    child.kill().await.unwrap();
    provider.abort();
    assert!(provider.await.unwrap_err().is_cancelled());
    fixture.cleanup().await;
}
