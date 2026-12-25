//! Exercises the Guild runtime switch through configuration, the real
//! binary, MongoDB and HTTP: what it needs before it serves, and the events
//! it then takes.
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use mongodb::bson::{doc, Document};
use serde_json::json;

use super::super::http;
use super::service::{misconfigured, serving, unready, upstream};
use super::{Fixture, StatusCode};
use crate::store::guild_events::COLLECTION as EVENTS;
use crate::store::guild_registrations::COLLECTION as REGISTRATIONS;
use crate::store::guild_runs::COLLECTION as RUNS;

const SHARES: &str = "CHRONO_GUILD_SHARES_ENABLED";
const SWITCH: &str = "CHRONO_GUILD_RUNTIME_ENABLED";
const RUNTIME_ID: &str = "CHRONO_GUILD_RUNTIME_ID";
const SECRETS: &str = "CHRONO_GUILD_EVENT_SIGNING_SECRETS";
const URL: &str = "CHRONO_GUILD_URL";
const CLIENT_ID: &str = "CHRONO_GUILD_CLIENT_ID";
const CLIENT_SECRET: &str = "CHRONO_GUILD_CLIENT_SECRET";
/// An address nothing answers at.
const GUILD: &str = "https://guild.invalid/";
const ROUTE: &str = "/api/v1/guild/events";
const RUNTIME: &str = "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9";
const WORKSPACE: &str = "wsp_01kd2yq6v8w3x5z7a9b1c2d3e4";

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn guild_event_switch_requires_its_settings_and_schema_before_serving() {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(Box::pin(exercise_guild_event_switch()));
}

/// A secret as Guild writes one, its key 32 bytes of `fill`.
fn secret(fill: u8) -> String {
    format!("whsec_{}", STANDARD.encode([fill; 32]))
}

/// Delivers `body` to the event route as Guild would, labelled as Guild
/// labels a batch and signed now with `secret`, or with no signature
/// header at all.
async fn deliver(origin: &str, id: &str, body: &[u8], secret: Option<&str>) -> StatusCode {
    let sent = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let timestamp = sent.as_secs().to_string();
    let mut request = http()
        .post(format!("{origin}{ROUTE}"))
        .header("content-type", "application/cloudevents-batch+json")
        .header("webhook-id", id)
        .header("webhook-timestamp", &timestamp)
        .body(body.to_vec());
    if let Some(secret) = secret {
        let key = STANDARD
            .decode(secret.trim_start_matches("whsec_"))
            .unwrap();
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key);
        let message = [id.as_bytes(), b".", timestamp.as_bytes(), b".", body].concat();
        let tag = STANDARD.encode(ring::hmac::sign(&key, &message));
        request = request.header("webhook-signature", format!("v1,{tag}"));
    }
    request.send().await.unwrap().status()
}

fn event(id: &str, kind: &str, data: serde_json::Value) -> serde_json::Value {
    json!({"specversion": "1.0", "id": id, "type": kind,
        "source": format!("/v1/workspaces/{WORKSPACE}"), "workspaceid": WORKSPACE,
        "sequence": "0000000000000000042", "time": "2026-12-22T08:00:00.250Z",
        "actortype": "system", "data": data})
}

async fn exercise_guild_event_switch() {
    let (upstream, provider) = upstream().await;
    // What this fixture's Guild signs with, the secret being replaced, and
    // one this service was never given.
    let (signed_with, replaced, other) = (secret(1), secret(2), secret(3));
    let both = format!("{signed_with} {replaced}");
    let offered = json!({"work_item": {"id": "wrk_1"}, "offer": 1,
        "candidates": [{"type": "agent", "id": "agt_1"}]});
    let stopped = json!({"id": WORKSPACE, "revision": 9, "fields": ["stopped"],
        "state": "active", "stopped": true});
    let theirs = json!({"runtime_id": "rtm_another", "revision": 2, "scopes": [],
        "connected": true, "delivery_state": "healthy"});
    let batch = json!([
        event("evt_offered", "work_item.offered", offered),
        event("evt_stopped", "workspace.updated", stopped),
        event("evt_theirs", "connection.updated", theirs),
        event("evt_unrouted", "work_item.unrouted", json!({"work_item": {"id": "wrk_1"}})),
        {"type": "nameless"},
    ])
    .to_string()
    .into_bytes();

    // Off by default: the service starts without the schema, and there is
    // no such path whatever is sent to it.
    let fixture = Box::pin(Fixture::start(0, false)).await;
    let (mut child, origin, _) = serving(&fixture, &upstream, &[]).await;
    let answer = deliver(&origin, "dlv_off", &batch, Some(&signed_with)).await;
    assert_eq!(answer, StatusCode::NOT_FOUND);
    child.kill().await.unwrap();
    let created = fixture.db.list_collection_names().await.unwrap();
    assert!(!created.iter().any(|name| name == EVENTS), "{created:?}");

    // On, it needs shares, the id Guild knows this service by, and well
    // formed secrets. It does not need launches.
    misconfigured(
        &fixture,
        &upstream,
        &[(SWITCH, "true")],
        "CHRONO_GUILD_RUNTIME_ENABLED requires CHRONO_GUILD_SHARES_ENABLED",
    )
    .await;
    // The share switch waits for its own three schema steps, with or
    // without launches.
    fixture.prepare_guild_share_schema().await;
    fixture.prepare_guild_launch_schema().await;
    fixture.prepare_guild_launch_mark_schema().await;
    misconfigured(
        &fixture,
        &upstream,
        &[(SHARES, "true"), (SWITCH, "true"), (SECRETS, &signed_with)],
        "CHRONO_GUILD_RUNTIME_ENABLED requires CHRONO_GUILD_RUNTIME_ID",
    )
    .await;
    for secrets in [None, Some("whsec_"), Some("synthetic-value")] {
        let mut set = vec![(SHARES, "true"), (SWITCH, "true"), (RUNTIME_ID, RUNTIME)];
        set.extend(secrets.map(|secrets| (SECRETS, secrets)));
        let reason = "CHRONO_GUILD_RUNTIME_ENABLED requires CHRONO_GUILD_EVENT_SIGNING_SECRETS";
        misconfigured(&fixture, &upstream, &set, reason).await;
    }
    // And where Guild is, over HTTPS, and the service account it is called
    // as, all of it.
    let taken = [
        (SHARES, "true"),
        (SWITCH, "true"),
        (RUNTIME_ID, RUNTIME),
        (SECRETS, both.as_str()),
    ];
    let client = (CLIENT_ID, "synthetic-guild-client");
    for (more, missing) in [
        (vec![], URL),
        (vec![(URL, "http://guild.invalid/")], URL),
        (vec![(URL, GUILD)], CLIENT_ID),
        (vec![(URL, GUILD), client], CLIENT_SECRET),
    ] {
        let mut set = taken.to_vec();
        set.extend(more);
        let reason = format!("CHRONO_GUILD_RUNTIME_ENABLED requires {missing}");
        misconfigured(&fixture, &upstream, &set, &reason).await;
    }
    let mut on = taken.to_vec();
    on.extend([(URL, GUILD), client, (CLIENT_SECRET, "synthetic-value")]);
    // Then the schema steps for what is kept of the events, for what the
    // workspaces are told, and for the work held from them, before
    // anything is served.
    unready(
        &fixture,
        &upstream,
        &on,
        None,
        "guild event schema must be migrated",
    )
    .await;
    fixture.prepare_guild_event_schema().await;
    unready(
        &fixture,
        &upstream,
        &on,
        None,
        "guild registration schema must be migrated",
    )
    .await;
    fixture.prepare_guild_registration_schema().await;
    unready(
        &fixture,
        &upstream,
        &on,
        None,
        "guild run schema must be migrated",
    )
    .await;
    fixture.prepare_guild_run_schema().await;

    let (mut child, origin, _) = serving(&fixture, &upstream, &on).await;
    let events = fixture.db.collection::<Document>(EVENTS);
    // Unsigned it is not a delivery, and signed by anybody else it is not
    // Guild's. Neither is read or stored.
    let answer = deliver(&origin, "dlv_1", &batch, None).await;
    assert_eq!(answer, StatusCode::BAD_REQUEST);
    let answer = deliver(&origin, "dlv_1", &batch, Some(&other)).await;
    assert_eq!(answer, StatusCode::UNAUTHORIZED);
    assert_eq!(events.count_documents(doc! {}).await.unwrap(), 0);

    // Signed by Guild, with either secret while one is being replaced: what
    // this service acts on is stored before the answer, once however often
    // it arrives, by the service's own credential.
    for (delivery, secret) in [
        ("dlv_1", &signed_with),
        ("dlv_1", &signed_with),
        ("dlv_2", &replaced),
    ] {
        let taken = deliver(&origin, delivery, &batch, Some(secret)).await;
        assert_eq!(taken, StatusCode::ACCEPTED);
    }
    assert_eq!(events.count_documents(doc! {}).await.unwrap(), 2);
    let offer = events
        .find_one(doc! {"_id": "evt_offered"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(offer.get_str("kind").unwrap(), "work_offered");
    assert_eq!(offer.get_str("guild_workspace_id").unwrap(), WORKSPACE);
    assert_eq!(offer.get_str("work_item_id").unwrap(), "wrk_1");
    assert_eq!(offer.get_i64("sequence").unwrap(), 42);
    let stop = events
        .find_one(doc! {"_id": "evt_stopped"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stop.get_str("kind").unwrap(), "workspace_stop_changed");
    assert!(stop.get_bool("stopped").unwrap());
    // A week from now each is removed by its own deadline.
    let kept = stop.get_datetime("expire_at").unwrap().timestamp_millis()
        - mongodb::bson::DateTime::now().timestamp_millis();
    let week = 7 * 24 * 60 * 60 * 1000;
    assert!((week - 60_000..=week).contains(&kept), "{kept}");

    // Signed and not a batch, or larger than a batch may be.
    let answer = deliver(&origin, "dlv_3", b"{}", Some(&signed_with)).await;
    assert_eq!(answer, StatusCode::BAD_REQUEST);
    let limit = layer1_public::rest::signed_deliveries::MAX_GUILD_EVENT_BATCH_BYTES;
    let oversized = vec![b' '; limit + 1];
    let answer = deliver(&origin, "dlv_4", &oversized, Some(&signed_with)).await;
    assert_eq!(answer, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(events.count_documents(doc! {}).await.unwrap(), 2);

    // The rounds that tell Guild of shares run beside all this. No share
    // has a grant, so they have recorded nothing, and the service serves
    // on with a Guild that does not answer.
    let told = fixture.db.collection::<Document>(REGISTRATIONS);
    assert_eq!(told.count_documents(doc! {}).await.unwrap(), 0);
    // So do the rounds that carry work from Guild. An offer is stored as
    // it arrives, and nothing takes it up yet: no work is asked for.
    let held = fixture.db.collection::<Document>(RUNS);
    assert_eq!(held.count_documents(doc! {}).await.unwrap(), 0);
    let alive = http().get(format!("{origin}/readyz")).send().await;
    assert_eq!(alive.unwrap().status(), StatusCode::OK);

    child.kill().await.unwrap();
    fixture.cleanup().await;
    provider.abort();
}
