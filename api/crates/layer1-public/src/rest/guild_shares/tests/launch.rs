//! Launch grant routes over the real Layer 2 services and in-memory records.
use super::*;
use crate::rest::guild_shares::launch_grants::GuildLaunchProblem;
use layer2_core::guild_shares::launch::{
    GuildLaunchAccess, GuildLaunchEnd, GuildLaunchEndPhase, GuildLaunchEndReason, GuildLaunchError,
    GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchGrantInsert, GuildLaunchGrantState,
};

pub(super) const GRANT: &str = "ggr_11111111111111111111111111111111";
const OLDER: &str = "ggr_22222222222222222222222222222222";
const OLDEST: &str = "ggr_33333333333333333333333333333333";
/// The store clock of every fixture.
const CLOCK: &str = "2026-12-10T08:00:00Z";
pub(super) const EXPIRES: &str = "2026-12-31T08:00:00Z";

pub(super) fn request(expected_version: u64, expires_at: &str) -> Value {
    json!({"expected_version": expected_version, "access": "owner", "expires_at": expires_at})
}

/// A grant of the seeded share that has started work three times, once today.
fn grant(id: &str, granted_at: &str, ended: Option<GuildLaunchEndReason>) -> GuildLaunchGrant {
    GuildLaunchGrant {
        grant_id: GuildLaunchGrantId(id.into()),
        owner: SubjectId::new(OWNER),
        guild_workspace_id: WORKSPACE.into(),
        share_id: GuildShareId(SHARE.into()),
        agent_id: AgentId("agt_one".into()),
        mapping_version: 1,
        access: GuildLaunchAccess::Owner,
        state: match ended {
            Some(_) => GuildLaunchGrantState::Ended,
            None => GuildLaunchGrantState::Active,
        },
        end: ended.map(|reason| GuildLaunchEnd {
            reason,
            at: "2026-12-06T08:00:00Z".into(),
            phase: GuildLaunchEndPhase::Stopping,
        }),
        granted_at: granted_at.into(),
        expires_at: EXPIRES.into(),
        used_total: 3,
        usage_day: "2026-12-10".into(),
        used_today: 1,
        admission_fence: 3,
        key_sha256: layer2_core::document_artifacts::digest(id.as_bytes()),
    }
}

fn history() -> Vec<GuildLaunchGrant> {
    let revoked = Some(GuildLaunchEndReason::Revoked);
    vec![
        grant(OLDEST, "2026-12-02T08:00:00Z", revoked),
        grant(OLDER, "2026-12-03T08:00:00Z", revoked),
        grant(GRANT, "2026-12-05T08:00:00Z", None),
    ]
}

async fn records(grants: Vec<GuildLaunchGrant>) -> Arc<dyn GuildLaunchGrantStore> {
    let store = InMemoryGuildLaunchGrantStore::default();
    store.set_now(CLOCK);
    for grant in grants {
        assert_eq!(
            store.insert(&grant).await,
            Ok(GuildLaunchGrantInsert::Inserted)
        );
    }
    Arc::new(store)
}

/// The grants and settings a contract scenario of this mode runs against.
pub(super) async fn contract_records(
    mode: &str,
) -> (Arc<dyn GuildLaunchGrantStore>, GuildLaunchPolicy) {
    let grants = match mode {
        "owner_granted" | "foreign" | "launchoff" => history(),
        _ => Vec::new(),
    };
    let policy = match mode {
        "launchoff" => GuildLaunchPolicy::default(),
        "nolimits" => GuildLaunchPolicy {
            daily_limit: None,
            ..launch_policy()
        },
        _ => launch_policy(),
    };
    (records(grants).await, policy)
}

/// An active share and a cancelled one, with `grants` on the active share.
async fn fixture(
    grants: Vec<GuildLaunchGrant>,
    policy: GuildLaunchPolicy,
    erasing: bool,
) -> Router {
    let shares = seeded(vec![
        share(SHARE, &["agt_one"], GuildShareState::Active, 1),
        share(SECOND, &["agt_two"], GuildShareState::Cancelled, 2),
    ])
    .await;
    signed_in(launch_router(
        shares,
        records(grants).await,
        policy,
        true,
        erasing,
    ))
}

fn grants_of(share: &str) -> String {
    format!("/api/v1/guild-shares/{share}/launch-grants")
}

async fn give(router: &Router, share: &str, key: Option<&str>, body: Value) -> (StatusCode, Value) {
    let (status, body, cache) = send(
        router,
        Some(OWNER),
        "POST",
        &grants_of(share),
        key,
        Some(body),
    )
    .await;
    assert_eq!(cache.as_deref(), Some("private, no-store"));
    (status, body)
}

#[tokio::test]
async fn granting_reports_whether_a_grant_was_made() {
    let router = fixture(Vec::new(), launch_policy(), false).await;
    let (status, created) = give(&router, SHARE, Some("key-1"), request(1, EXPIRES)).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["grant_id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("ggr_"));
    // The whole record: no owner, request key or internal counter is shown.
    assert_eq!(
        created,
        json!({
            "grant_id": id, "share_id": SHARE, "guild_workspace_id": WORKSPACE,
            "agent_id": "agt_one", "mapping_version": 1, "access": "owner",
            "state": "active", "end": null, "granted_at": CLOCK, "expires_at": EXPIRES,
            "daily_limit": 5, "total_limit": 20, "used_today": 0, "used_total": 0,
            "usage_day": "2026-12-10", "resets_at": "2026-12-11T00:00:00Z",
        })
    );

    // The same request key is the same decision, whatever the body says.
    for body in [request(1, EXPIRES), request(9, "2026-12-11T08:00:00Z")] {
        let (status, repeated) = give(&router, SHARE, Some("key-1"), body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(repeated, created);
    }
    let (status, problem) = give(&router, SHARE, Some("key-2"), request(1, EXPIRES)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "guild_launch_grant_active");
    for (key, code) in [
        (None, "missing_idempotency_key"),
        (Some("two words"), "invalid_idempotency_key"),
    ] {
        let (status, problem) = give(&router, SHARE, key, request(1, EXPIRES)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{code}");
        assert_eq!(problem["code"], code);
    }
}

#[tokio::test]
async fn a_grant_that_cannot_be_given_is_refused_by_name() {
    let open = fixture(Vec::new(), launch_policy(), false).await;
    let mut wider = request(1, EXPIRES);
    wider["access"] = json!("admin");
    let mut extended = request(1, EXPIRES);
    extended["force"] = json!(true);
    for (share, body, status, code) in [
        // Thirty days from the store clock is 2027-01-09T08:00:00Z.
        (
            SHARE,
            request(1, "2027-01-09T08:00:01Z"),
            422,
            "guild_launch_grant_invalid",
        ),
        (SHARE, request(1, CLOCK), 422, "guild_launch_grant_invalid"),
        (
            SHARE,
            request(1, "next week"),
            422,
            "guild_launch_grant_invalid",
        ),
        (SHARE, wider, 422, "guild_launch_grant_invalid"),
        (
            SHARE,
            request(7, EXPIRES),
            409,
            "guild_share_version_conflict",
        ),
        (
            SECOND,
            request(2, EXPIRES),
            409,
            "guild_share_state_conflict",
        ),
        (SHARE, extended, 422, "invalid_json"),
        (SHARE, json!({"expected_version": 1}), 422, "invalid_json"),
    ] {
        let (answered, problem) = give(&open, share, Some("key-1"), body).await;
        assert_eq!(answered.as_u16(), status, "{problem}");
        assert_eq!(problem["code"], code);
    }

    let off = GuildLaunchPolicy {
        enabled: false,
        ..launch_policy()
    };
    let unlimited = GuildLaunchPolicy {
        total_limit: None,
        ..launch_policy()
    };
    for (policy, erasing, status, code) in [
        (off, false, 503, "guild_launch_disabled"),
        (unlimited, false, 503, "guild_launch_limits_unconfigured"),
        (launch_policy(), true, 403, "account_deletion_in_progress"),
    ] {
        let router = fixture(Vec::new(), policy, erasing).await;
        let (answered, problem) = give(&router, SHARE, Some("key-1"), request(1, EXPIRES)).await;
        assert_eq!(answered.as_u16(), status, "{code}");
        assert_eq!(problem["code"], code);
        // Reading stays available, and nothing was written.
        let (status, page, _) = call(&router, Some(OWNER), "GET", &grants_of(SHARE), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(page, json!({"items": [], "next": null}));
    }
    let (_, page, _) = call(&open, Some(OWNER), "GET", &grants_of(SHARE), None).await;
    assert_eq!(page, json!({"items": [], "next": null}));
}

#[tokio::test]
async fn revoking_ends_a_grant_once_and_needs_no_switch() {
    let router = fixture(history(), GuildLaunchPolicy::default(), false).await;
    let revoke = |share: &'static str, grant: &'static str| {
        let router = router.clone();
        async move {
            let path = format!("{}/{grant}/revoke", grants_of(share));
            let (status, body, _) = call(&router, Some(OWNER), "POST", &path, None).await;
            (status, body)
        }
    };
    let (status, revoked) = revoke(SHARE, GRANT).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoked["state"], "ended");
    assert_eq!(
        revoked["end"],
        json!({"reason": "revoked", "at": CLOCK, "phase": "stopping"})
    );
    // Counts are kept; with no limits configured they read as null.
    assert_eq!(
        (&revoked["used_today"], &revoked["used_total"]),
        (&json!(1), &json!(3))
    );
    assert_eq!(
        (&revoked["daily_limit"], &revoked["total_limit"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(revoke(SHARE, GRANT).await, (StatusCode::OK, revoked));

    // An ended grant stays as it ended.
    let (status, older) = revoke(SHARE, OLDER).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(older["end"]["at"], "2026-12-06T08:00:00Z");
    for (share, grant) in [
        (SHARE, "ggr_00000000000000000000000000000000"),
        (SECOND, GRANT),
    ] {
        let (status, problem) = revoke(share, grant).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{share}");
        assert_eq!(problem["code"], "guild_launch_grant_not_found", "{share}");
    }
}

#[tokio::test]
async fn grant_pages_follow_the_cursor_newest_first() {
    let router = fixture(history(), launch_policy(), false).await;
    let read = |query: String| {
        let router = router.clone();
        async move {
            let path = format!("{}{query}", grants_of(SHARE));
            call(&router, Some(OWNER), "GET", &path, None).await
        }
    };
    let ids = |page: &Value| -> Vec<String> {
        let items = page["items"].as_array().unwrap();
        items
            .iter()
            .map(|item| item["grant_id"].as_str().unwrap().to_owned())
            .collect()
    };
    let (status, first, cache) = read("?limit=2".into()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some("private, no-store"));
    assert_eq!(ids(&first), [GRANT, OLDER]);
    assert_eq!(first["next"], OLDER);
    assert_eq!(first["items"][0]["used_today"], 1);
    let (_, last, _) = read(format!("?limit=2&cursor={OLDER}")).await;
    assert_eq!(ids(&last), [OLDEST]);
    assert_eq!(last["next"], Value::Null);
    let (_, all, _) = read(String::new()).await;
    assert_eq!(ids(&all), [GRANT, OLDER, OLDEST]);
    assert_eq!(all["next"], Value::Null);
    for query in [
        "?limit=0",
        "?limit=101",
        "?limit=two",
        "?unknown=1",
        "?cursor=ggr_00000000000000000000000000000000",
    ] {
        let (status, problem, _) = read(query.into()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(problem["code"], "guild_share_invalid", "{query}");
    }
}

#[tokio::test]
async fn changing_the_share_ends_its_grant() {
    let router = fixture(history(), launch_policy(), false).await;
    let change = |action: &'static str, version: u64| {
        let router = router.clone();
        async move {
            let path = format!("/api/v1/guild-shares/{SHARE}/{action}");
            let body = json!({"expected_version": version});
            call(&router, Some(OWNER), "POST", &path, Some(body))
                .await
                .0
        }
    };
    assert_eq!(change("cancel", 1).await, StatusCode::OK);
    let (_, page, _) = call(&router, Some(OWNER), "GET", &grants_of(SHARE), None).await;
    assert_eq!(page["items"][0]["grant_id"], GRANT);
    assert_eq!(page["items"][0]["state"], "ended");
    assert_eq!(
        page["items"][0]["end"],
        json!({"reason": "share_changed", "at": CLOCK, "phase": "stopping"})
    );

    // Restoring the share does not restore the grant. The owner decides anew.
    assert_eq!(change("restore", 2).await, StatusCode::OK);
    let (status, fresh) = give(&router, SHARE, Some("key-new"), request(3, EXPIRES)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(fresh["grant_id"], GRANT);
    assert_eq!(fresh["mapping_version"], 3);
    let (_, page, _) = call(&router, Some(OWNER), "GET", &grants_of(SHARE), None).await;
    assert_eq!(page["items"][0], fresh);
    assert_eq!(page["items"][1]["state"], "ended");
}

#[test]
fn every_launch_refusal_has_one_public_status() {
    let expected = [
        (GuildLaunchError::Share(GuildShareError::NotFound), 404),
        (
            GuildLaunchError::Share(GuildShareError::VersionConflict),
            409,
        ),
        (GuildLaunchError::Share(GuildShareError::Unavailable), 503),
        (
            GuildLaunchError::Share(GuildShareError::Invalid("fixture")),
            400,
        ),
        (GuildLaunchError::Invalid("fixture"), 422),
        (GuildLaunchError::GrantNotFound, 404),
        (GuildLaunchError::GrantActive, 409),
        (GuildLaunchError::Disabled, 503),
        (GuildLaunchError::LimitsUnconfigured, 503),
    ];
    for (error, status) in expected {
        let code = error.code();
        let response = GuildLaunchProblem::from(error).into_response();
        assert_eq!(response.status().as_u16(), status, "{code}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
    }
}
