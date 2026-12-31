//! Launch grant routes over the real Layer 2 services and in-memory records.
use super::*;
use crate::rest::guild_shares::launch_grants::GuildLaunchProblem;
use layer2_core::guild_shares::launch::{
    GuildLaunchAccess, GuildLaunchEnd, GuildLaunchEndPhase, GuildLaunchEndReason, GuildLaunchError,
    GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchGrantInsert, GuildLaunchGrantState,
    GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseState,
};
use layer2_core::ids::{AgentCommandId, AgentResponseId};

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
        owner_last_disabled_ms: None,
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

const RUN_ENDED: &str = "glu_11111111111111111111111111111111";
const RUN_REFUSED: &str = "glu_22222222222222222222222222222222";
const RUN_STARTED: &str = "glu_33333333333333333333333333333333";

/// One run under the seeded grant: its message, and the turn if one began.
fn run(id: &str, key: &str, state: GuildLaunchUseState, turn: Option<u64>) -> GuildLaunchUse {
    let started = turn.map(|_| "2026-12-10T07:01:00Z".to_owned());
    GuildLaunchUse {
        use_id: GuildLaunchUseId(id.into()),
        owner: SubjectId::new(OWNER),
        grant_id: Some(GuildLaunchGrantId(GRANT.into())),
        share_id: GuildShareId(SHARE.into()),
        agent_id: AgentId("agt_one".into()),
        use_key: key.into(),
        command_id: Some(AgentCommandId(format!("cmd_{key}"))),
        response_id: Some(AgentResponseId(format!("resp_{key}"))),
        turn_sequence: turn,
        state,
        refusal: (state == GuildLaunchUseState::Refused).then(|| "queue_timeout".into()),
        admitted_at: "2026-12-10T07:00:00Z".into(),
        started_at: started,
        settled_at: (!state.open()).then(|| "2026-12-10T07:30:00Z".into()),
    }
}

/// What Guild did under the seeded grant: one run finished, one never
/// started, one is running.
fn runs() -> Vec<GuildLaunchUse> {
    vec![
        run(RUN_ENDED, "run-1", GuildLaunchUseState::Ended, Some(4)),
        run(RUN_REFUSED, "run-2", GuildLaunchUseState::Refused, None),
        run(RUN_STARTED, "run-3", GuildLaunchUseState::Started, Some(9)),
    ]
}

fn used(rows: Vec<GuildLaunchUse>) -> Arc<dyn GuildLaunchUseStore> {
    let store = InMemoryGuildLaunchUseStore::default();
    for row in rows {
        row.validate().unwrap();
        store.put(row);
    }
    Arc::new(store)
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
) -> (
    Arc<dyn GuildLaunchGrantStore>,
    Arc<dyn GuildLaunchUseStore>,
    GuildLaunchPolicy,
) {
    let (grants, uses) = match mode {
        "owner_granted" | "foreign" | "launchoff" => (history(), runs()),
        _ => (Vec::new(), Vec::new()),
    };
    let policy = match mode {
        "launchoff" => GuildLaunchPolicy::default(),
        "nolimits" => GuildLaunchPolicy {
            daily_limit: None,
            ..launch_policy()
        },
        _ => launch_policy(),
    };
    (records(grants).await, used(uses), policy)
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
        used(runs()),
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
async fn grant_refuses_a_missing_key_before_a_malformed_body() {
    let router = fixture(Vec::new(), launch_policy(), false).await;
    let (status, problem) = give(&router, SHARE, None, json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(problem["code"], "missing_idempotency_key");

    let (status, _) = give(&router, SHARE, Some("valid-key"), json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn grant_schema_names_the_exact_expiry_format() {
    let api = serde_json::to_value(crate::rest::guild_shares::document()).unwrap();
    let request = &api["components"]["schemas"]["GrantGuildLaunchRequest"];
    assert_eq!(
        request["properties"]["expires_at"]["description"],
        "UTC time in whole seconds, exactly `YYYY-MM-DDTHH:MM:SSZ`, at most 30 days ahead."
    );
}

#[tokio::test]
async fn grant_expiry_requires_whole_seconds_in_utc() {
    let router = fixture(Vec::new(), launch_policy(), false).await;
    for stamp in [
        "2026-12-31T08:00:00.123Z",
        "2026-12-31T08:00:00.000Z",
        "2026-12-31T08:00:00+00:00",
        "2026-12-31t08:00:00z",
    ] {
        let (status, problem) = give(&router, SHARE, Some("expiry"), request(1, stamp)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{stamp}");
        assert_eq!(problem["code"], "guild_launch_grant_invalid", "{stamp}");
        assert_eq!(
            problem["detail"],
            "expires_at must be in UTC, in whole seconds, exactly YYYY-MM-DDTHH:MM:SSZ",
            "{stamp}"
        );
    }
    let (status, grant) = give(&router, SHARE, Some("expiry"), request(1, EXPIRES)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(grant["expires_at"], EXPIRES);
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
async fn every_reason_a_grant_ended_for_is_read_under_its_own_word() {
    let reasons = [
        (GuildLaunchEndReason::Revoked, "revoked"),
        (GuildLaunchEndReason::Expired, "expired"),
        (GuildLaunchEndReason::ShareChanged, "share_changed"),
        (GuildLaunchEndReason::Exhausted, "exhausted"),
        // The workspace took the shared Agent off its list.
        (
            GuildLaunchEndReason::RemovedFromWorkspace,
            "removed_from_workspace",
        ),
    ];
    // One grant for each, the first given longest ago.
    let ended = reasons.iter().enumerate().map(|(nth, (reason, _))| {
        let id = format!("ggr_{}", nth.to_string().repeat(32));
        let given = format!("2026-12-0{}T08:00:00Z", nth + 1);
        grant(&id, &given, Some(*reason))
    });
    let router = fixture(ended.collect(), launch_policy(), false).await;
    let (status, page, _) = call(&router, Some(OWNER), "GET", &grants_of(SHARE), None).await;
    assert_eq!(status, StatusCode::OK);
    let read: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["end"]["reason"].as_str().unwrap())
        .collect();
    // Newest first.
    let expected: Vec<&str> = reasons.iter().rev().map(|(_, word)| *word).collect();
    assert_eq!(read, expected);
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

#[tokio::test]
async fn the_runs_of_a_grant_are_paged_for_its_owner_alone() {
    let uses = |grant: &str, query: &str| format!("{}/{grant}/uses{query}", grants_of(SHARE));
    // Reading needs no switch: what was done stays readable.
    for policy in [launch_policy(), GuildLaunchPolicy::default()] {
        let router = fixture(history(), policy, false).await;
        let (status, page, cache) = call(&router, Some(OWNER), "GET", &uses(GRANT, ""), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache.as_deref(), Some("private, no-store"));
        assert_eq!(page["next"], Value::Null);
        // The whole record: no owner, Agent, command or turn is shown.
        assert_eq!(
            page["items"],
            json!([
                {"use_id": RUN_ENDED, "grant_id": GRANT, "use_key": "run-1", "state": "ended",
                 "refusal": null, "admitted_at": "2026-12-10T07:00:00Z",
                 "started_at": "2026-12-10T07:01:00Z", "settled_at": "2026-12-10T07:30:00Z"},
                {"use_id": RUN_REFUSED, "grant_id": GRANT, "use_key": "run-2", "state": "refused",
                 "refusal": "queue_timeout", "admitted_at": "2026-12-10T07:00:00Z",
                 "started_at": null, "settled_at": "2026-12-10T07:30:00Z"},
                {"use_id": RUN_STARTED, "grant_id": GRANT, "use_key": "run-3", "state": "started",
                 "refusal": null, "admitted_at": "2026-12-10T07:00:00Z",
                 "started_at": "2026-12-10T07:01:00Z", "settled_at": null},
            ])
        );
    }
    let router = fixture(history(), launch_policy(), false).await;
    let (_, first, _) = call(&router, Some(OWNER), "GET", &uses(GRANT, "?limit=2"), None).await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    assert_eq!(first["next"], RUN_REFUSED);
    let next = uses(GRANT, &format!("?limit=2&cursor={RUN_REFUSED}"));
    let (_, last, _) = call(&router, Some(OWNER), "GET", &next, None).await;
    assert_eq!(last["items"].as_array().unwrap().len(), 1);
    assert_eq!(last["items"][0]["use_id"], RUN_STARTED);
    assert_eq!(last["next"], Value::Null);
    // A grant with no runs has an empty page, not an error.
    let (status, none, _) = call(&router, Some(OWNER), "GET", &uses(OLDER, ""), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(none, json!({"items": [], "next": null}));

    // Another person's share and a share that does not exist read alike.
    let absent = format!("/api/v1/guild-shares/gsh_absent/launch-grants/{GRANT}/uses");
    let foreign = call(&router, Some(STRANGER), "GET", &uses(GRANT, ""), None).await;
    let missing = call(&router, Some(STRANGER), "GET", &absent, None).await;
    assert_eq!(foreign.0, StatusCode::NOT_FOUND);
    assert_eq!(foreign.1["code"], "guild_share_not_found");
    assert_eq!((foreign.0, &foreign.1), (missing.0, &missing.1));
    let (status, problem, _) =
        call(&router, Some(OWNER), "GET", &uses("ggr_absent", ""), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "guild_launch_grant_not_found");
    for query in ["?limit=0", "?limit=101", "?limit=many", "?page=2"] {
        let (status, problem, _) =
            call(&router, Some(OWNER), "GET", &uses(GRANT, query), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(problem["code"], "guild_share_invalid", "{query}");
    }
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
