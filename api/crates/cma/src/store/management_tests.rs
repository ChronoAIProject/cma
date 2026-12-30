//! Route admission with the real authentication middleware, Mongo stores,
//! and loopback identity and gateway services.
mod fixture;
mod scope_tests;

use crate::auth::persistence::AuthStore;
use axum::{
    body::{to_bytes, Body},
    http::Request,
    Router,
};
use fixture::{unique, Fixture};
use layer2_core::{bots::*, SubjectId};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};
use tower::ServiceExt;

const SHARES: &str = "/api/v1/guild-shares";
const BOTS: &str = "/api/v1/bots";

fn create_share() -> Value {
    json!({"guild_workspace_id":unique(), "agent_id":"agt_first"})
}

fn create_bot() -> Value {
    json!({"name":"Bot","nyxid_bot_id":unique(),"agent":{"model":"test"},
        "admission":{"type":"all"},"reply":{"auto_final":true,"ack_after_ms":0}})
}

fn launch() -> Value {
    json!({"expected_version":1,"access":"owner",
        "expires_at":layer2_core::rfc3339_at(SystemTime::now()+Duration::from_secs(3600))})
}

impl Fixture {
    async fn send(
        &self,
        who: &str,
        method: &str,
        path: &str,
        body: &Value,
        key: &str,
        expected: u16,
    ) -> Value {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("idempotency-key", key);
        let request = match who {
            "browser" => request.header("cookie", format!("cma_session={}", self.browser)),
            "token" => request.header("authorization", format!("Bearer {}", self.access)),
            "other-token" => request.header("authorization", format!("Bearer {}", unique())),
            kind => request.header("authorization", format!("Bearer nyx_{kind}.{}", unique())),
        };
        let request = request
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), 1_048_576).await.unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        assert_eq!(
            status,
            expected,
            "{who} {method} {path} {:?}",
            value.get("code")
        );
        value
    }

    async fn share(&self) -> String {
        let row = self
            .send("browser", "POST", SHARES, &create_share(), &unique(), 201)
            .await;
        format!("{SHARES}/{}", row["share_id"].as_str().unwrap())
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn management_caller_by_route() {
    let f = Fixture::new().await;
    f.sign_in("owner", true, 3600).await;
    for who in ["browser", "token", "outside", "sandbox"] {
        let share = f.share().await;
        let cancelled = f.share().await;
        let version = json!({"expected_version":1});
        f.send(
            "browser",
            "POST",
            &format!("{cancelled}/cancel"),
            &version,
            &unique(),
            200,
        )
        .await;
        let replace = f.share().await;
        let grants = format!("{}/launch-grants", f.share().await);
        let revoke = format!("{}/launch-grants", f.share().await);
        let grant = f
            .send("browser", "POST", &revoke, &launch(), &unique(), 201)
            .await;
        let grant = format!("{revoke}/{}", grant["grant_id"].as_str().unwrap());
        let bot = format!("{BOTS}/{}", f.bound_bot(BotState::Active).await);
        let enable = f.bound_bot(BotState::Disabled).await;
        let rotate = f.bound_bot(BotState::Active).await;
        let delete = f.bound_bot(BotState::Active).await;
        let restore = json!({"expected_version":2});
        let successor = json!({"expected_version":1,"agent_id":"agt_second"});
        let empty = Value::Null;
        // Method, URL, body, success, key of the target Sandbox, refuses that key.
        let cases = [
            ("GET", SHARES.into(), empty.clone(), 200, "first", false),
            ("GET", share.clone(), empty.clone(), 200, "first", false),
            ("POST", SHARES.into(), create_share(), 201, "first", true),
            (
                "POST",
                format!("{share}/cancel"),
                version,
                200,
                "first",
                false,
            ),
            (
                "POST",
                format!("{cancelled}/restore"),
                restore,
                200,
                "first",
                true,
            ),
            (
                "POST",
                format!("{replace}/replace-agent"),
                successor,
                200,
                "second",
                true,
            ),
            ("GET", grants.clone(), empty.clone(), 200, "first", false),
            ("POST", grants, launch(), 201, "first", true),
            (
                "POST",
                format!("{grant}/revoke"),
                empty.clone(),
                200,
                "first",
                false,
            ),
            (
                "GET",
                format!("{grant}/uses"),
                empty.clone(),
                200,
                "first",
                false,
            ),
            ("GET", BOTS.into(), empty.clone(), 200, "second", false),
            ("GET", bot.clone(), empty.clone(), 200, "second", false),
            (
                "GET",
                format!("{BOTS}/nyxid-bots"),
                empty.clone(),
                200,
                "second",
                false,
            ),
            (
                "GET",
                format!("{BOTS}/connections"),
                empty.clone(),
                200,
                "second",
                false,
            ),
            // The new profile has no Agent or Sandbox yet.
            ("POST", BOTS.into(), create_bot(), 201, "second", false),
            (
                "POST",
                format!("{bot}/test"),
                empty.clone(),
                200,
                "second",
                false,
            ),
            (
                "POST",
                format!("{bot}/disable"),
                empty.clone(),
                202,
                "second",
                false,
            ),
            (
                "POST",
                format!("{BOTS}/{enable}/enable"),
                empty.clone(),
                202,
                "second",
                true,
            ),
            (
                "POST",
                format!("{BOTS}/{rotate}/rotate-keys"),
                empty.clone(),
                202,
                "second",
                true,
            ),
            (
                "DELETE",
                format!("{BOTS}/{delete}"),
                empty,
                202,
                "second",
                false,
            ),
        ];
        for (method, path, body, success, own, grants_rights) in cases {
            let key = unique();
            if who == "sandbox" {
                for (kind, status) in [
                    ("expired", 401),
                    ("wrong-service", 401),
                    ("ambiguous", 403),
                    ("no-permission", 403),
                ] {
                    f.send(kind, method, &path, &body, &key, status).await;
                }
                if grants_rights {
                    f.send(&format!("old-{own}"), method, &path, &body, &key, 403)
                        .await;
                    f.send(own, method, &path, &body, &key, 403).await;
                    // Only the target Sandbox is excluded. Another Sandbox of
                    // this owner may act, including the Agent being replaced.
                    let other = if own == "first" { "second" } else { "first" };
                    f.send(other, method, &path, &body, &key, success).await;
                    continue;
                }
            }
            f.send(
                if who == "sandbox" { own } else { who },
                method,
                &path,
                &body,
                &key,
                success,
            )
            .await;
        }
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn management_rechecks_before_replay_and_keeps_owner_records() {
    let f = Fixture::new().await;
    f.sign_in("owner", true, 3600).await;
    let request = create_share();
    let share = f
        .send("outside", "POST", SHARES, &request, "create", 201)
        .await;
    f.send("first", "POST", SHARES, &request, "create", 403)
        .await;
    assert_eq!(
        share,
        f.send("token", "POST", SHARES, &request, "create", 200)
            .await
    );
    let path = format!("{SHARES}/{}", share["share_id"].as_str().unwrap());
    f.send("foreign", "GET", &path, &Value::Null, "read", 404)
        .await;
    f.send("foreign", "POST", SHARES, &request, "create", 404)
        .await;
    let grants = format!("{path}/launch-grants");
    let body = launch();
    let grant = f
        .send("outside", "POST", &grants, &body, "grant", 201)
        .await;
    f.send("first", "POST", &grants, &body, "grant", 403).await;
    assert_eq!(
        grant,
        f.send("browser", "POST", &grants, &body, "grant", 200)
            .await
    );
    assert_eq!(
        grant,
        f.send("second", "POST", &grants, &body, "grant", 200).await
    );

    let body = create_bot();
    let created = f.send("outside", "POST", BOTS, &body, "create", 201).await;
    let id = created["bot_id"].as_str().unwrap();
    let mut row = f.bots.get(id).await.unwrap().unwrap();
    assert!(row.ownership.is_none());
    assert_eq!(row.owner, SubjectId::new("owner"));
    assert_eq!(
        created,
        f.send("browser", "POST", BOTS, &body, "create", 201).await
    );
    assert_eq!(row, f.bots.get(id).await.unwrap().unwrap());
    f.bind(&mut row, BotState::Disabled);
    row.revision += 1;
    f.bots.replace(row.revision - 1, &row).await.unwrap();
    f.send("second", "POST", BOTS, &body, "create", 403).await;
    let current = f.send("first", "POST", BOTS, &body, "create", 201).await;
    assert_eq!(current["bot_id"], id);
    let path = format!("{BOTS}/{id}");
    f.send("foreign", "GET", &path, &Value::Null, "read", 404)
        .await;
    let enable = format!("{path}/enable");
    f.send("outside", "POST", &enable, &Value::Null, "enable", 202)
        .await;
    f.send("second", "POST", &enable, &Value::Null, "enable", 403)
        .await;
    f.send("token", "POST", &enable, &Value::Null, "enable", 202)
        .await;
    let pending = f.bots.pending(None, 10).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].work.as_ref().unwrap().operation,
        BotOperation::Enable
    );
    assert!(pending[0].ownership.is_none());
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn management_local_reads_and_provider_authority() {
    let f = Fixture::new().await;
    let bot = f.bound_bot(BotState::Disabled).await;
    let body = create_bot();
    for renewable in [false, true] {
        f.send("outside", "GET", BOTS, &Value::Null, "list", 200)
            .await;
        f.send(
            "outside",
            "GET",
            &format!("{BOTS}/{bot}"),
            &Value::Null,
            "read",
            200,
        )
        .await;
        f.send("outside", "GET", SHARES, &Value::Null, "list", 200)
            .await;
        for (method, path, body) in [
            ("GET", format!("{BOTS}/connections"), Value::Null),
            ("GET", format!("{BOTS}/nyxid-bots"), Value::Null),
            ("POST", BOTS.to_owned(), body.clone()),
            ("POST", format!("{BOTS}/{bot}/enable"), Value::Null),
            ("POST", format!("{BOTS}/{bot}/test"), Value::Null),
            ("POST", format!("{BOTS}/{bot}/rotate-keys"), Value::Null),
            ("POST", format!("{BOTS}/{bot}/disable"), Value::Null),
            ("DELETE", format!("{BOTS}/{bot}"), Value::Null),
        ] {
            let error = f
                .send("outside", method, &path, &body, "deferred", 403)
                .await;
            assert_eq!(error["code"], "bot_owner_authority_required");
            assert!(error["detail"].as_str().unwrap().contains("Sign in"));
        }
        f.sign_in("owner", renewable, 10).await;
    }
    f.send("outside", "POST", BOTS, &body, "deferred", 201)
        .await;
    let login = f
        .logins
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    assert!(login.tokens.unwrap().access_token.expose() == f.renewed);
    f.send("other-token", "GET", BOTS, &Value::Null, "list", 403)
        .await;
    f.send("other-token", "GET", SHARES, &Value::Null, "list", 200)
        .await;
    f.db.drop().await.unwrap();
}
