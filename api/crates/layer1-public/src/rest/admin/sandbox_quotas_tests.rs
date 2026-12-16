use super::*;
use layer2_core::DetailKey;

const PUT: &str = "/api/v1/admin/settings/sandbox-quotas";
const LOOKUP: &str = "/api/v1/admin/settings/sandbox-quotas/lookup";
const CONFIGURE: [Capability; 1] = [Capability::ConfigurePlatform];

#[test]
fn sandbox_quotas_openapi_requires_an_explicit_nullable_limit() {
    let document = serde_json::to_value(crate::rest::openapi::document()).unwrap();
    let change = &document["components"]["schemas"]["SandboxQuotaChange"];
    let limit = &change["properties"]["limit"];
    assert!(change["required"]
        .as_array()
        .unwrap()
        .contains(&json!("limit")));
    assert!(limit["type"].as_array().unwrap().contains(&json!("null")));
    assert_eq!(limit["minimum"], 0);
    assert_eq!(limit["maximum"], u16::MAX);
}

async fn change(app: &Router, owner: &str, revision: u64, limit: Option<u16>) -> Response {
    send(
        app,
        Method::PUT,
        PUT,
        Some(json!({
            "owner_id": owner, "expected_revision": revision, "limit": limit
        })),
        CONFIGURE,
    )
    .await
}

async fn lookup(app: &Router, owner: &str) -> Value {
    let response = send(
        app,
        Method::POST,
        LOOKUP,
        Some(json!({"owner_id": owner})),
        CONFIGURE,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    response_json(response).await
}

#[tokio::test]
async fn sandbox_quotas_are_scoped_revisioned_and_audited_separately_from_platform_settings() {
    let f = fixture(false);
    let before = f.settings.current().await.unwrap();
    let owner = "subject/unit-a";
    let default = before.settings.limits.max_sandboxes_per_user;
    let initial = lookup(&f.app, owner).await;
    assert_eq!(
        initial,
        json!({
            "owner_id":owner, "revision":0, "default_limit":default,
            "override_limit":null, "effective_limit":default
        })
    );
    for (index, limit) in [Some(u16::MAX), Some(1), Some(0), None]
        .into_iter()
        .enumerate()
    {
        let revision = index as u64;
        let response = change(&f.app, owner, revision, limit).await;
        assert_eq!(response.status(), StatusCode::OK);
        let expected = json!({
            "owner_id":owner, "revision":revision + 1, "default_limit":default,
            "override_limit":limit, "effective_limit":limit.map_or(default, u32::from),
        });
        assert_eq!(response_json(response).await, expected);
        assert_eq!(lookup(&f.app, owner).await, expected);
    }
    assert_eq!(
        change(&f.app, owner, 0, Some(7)).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(lookup(&f.app, "subject/unit-A").await["revision"], 0);
    assert_eq!(f.settings.current().await.unwrap(), before);
    let records = f.activity.records.lock().unwrap();
    let changes = records
        .iter()
        .filter(|r| r.action == ActivityAction::Configure)
        .collect::<Vec<_>>();
    assert_eq!(changes.len(), 4);
    let last = changes[3];
    assert_eq!(last.actor, Some(SubjectId::new("operator-a")));
    assert_eq!(
        last.target,
        Some(ActivityTarget::Subject(SubjectId::new(owner)))
    );
    assert_eq!(last.detail.get(DetailKey::Setting), Some("sandbox_quota"));
    assert_eq!(last.detail.get(DetailKey::Revision), Some("4"));
    assert_eq!(last.detail.get(DetailKey::Limit), Some("default"));
}

#[tokio::test]
async fn sandbox_quotas_require_operator_access_even_for_bad_requests() {
    let f = fixture(false);
    for (method, path) in [(Method::PUT, PUT), (Method::POST, LOOKUP)] {
        for body in [
            json!({"owner_id":"other-owner","limit":1,"expected_revision":0}),
            json!({"owner_id":"other-owner"}),
        ] {
            let response = send(
                &f.app,
                method.clone(),
                path,
                Some(body),
                [Capability::ReadAllSandboxes, Capability::UseOwnSandboxes],
            )
            .await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert!(!response_json(response)
                .await
                .to_string()
                .contains("other-owner"));
        }
    }
    assert!(f.activity.records.lock().unwrap().is_empty());
}

#[tokio::test]
async fn sandbox_quotas_reject_missing_or_ambiguous_limits_and_invalid_owner_ids() {
    let f = fixture(false);
    for invalid in [
        json!({"owner_id":"a", "expected_revision":0}),
        json!({"owner_id":"a", "limit":0}),
        json!({"owner_id":"a", "expected_revision":0, "limit":-1}),
        json!({"owner_id":"a", "expected_revision":0, "limit":65536}),
        json!({"owner_id":"a", "expected_revision":0, "limit":1.5}),
        json!({"owner_id":"a", "expected_revision":0, "limit":"1"}),
        json!({"owner_id":"a", "expected_revision":0, "limit":0, "extra":0}),
        json!({"owner_id":"a", "expected_revision":9007199254740991_u64, "limit":1}),
    ] {
        let response = send(&f.app, Method::PUT, PUT, Some(invalid.clone()), CONFIGURE).await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{invalid}"
        );
    }
    for owner in ["", " ", " a", "a ", "a\nb", &"a".repeat(257)] {
        let response = change(&f.app, owner, 0, Some(0)).await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{owner:?}"
        );
    }
    assert!(f.activity.records.lock().unwrap().is_empty());
    assert_eq!(lookup(&f.app, &"a".repeat(256)).await["revision"], 0);
}
