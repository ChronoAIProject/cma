use axum::http::{Method, StatusCode};
use cma_gateway::activity::{
    queue::ActivitySink,
    request::{
        classify, matched_target, outcome, request_excluded, usage_view_probe,
        PendingRequestActivity,
    },
};
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityQuery, ActivityRecord, ActivityService, ActivityStore,
    ActivityTarget, DetailKey, Page, StoreError, SubjectId,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const CONTROL_RECEIPT: &str = "/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup";

#[test]
fn request_activity_classifies_the_exact_method_and_route() {
    for (method, route, expected) in [
        (Method::POST, "/auth/logout", ActivityAction::Authenticate),
        (Method::POST, "/auth/session", ActivityAction::Create),
        (Method::POST, "/auth/session/", ActivityAction::Authenticate),
        (Method::POST, "/auth", ActivityAction::Create),
        (
            Method::POST,
            "/api/v1/profile-authoring/repositories/resolve",
            ActivityAction::Read,
        ),
        (
            Method::POST,
            "/api/v1/admin/usage/metrics/options",
            ActivityAction::Read,
        ),
        (Method::POST, CONTROL_RECEIPT, ActivityAction::Read),
        (
            Method::POST,
            "/api/v2/agents/agent-a/responses/response-a/controls/lookup",
            ActivityAction::Create,
        ),
        (Method::PATCH, CONTROL_RECEIPT, ActivityAction::Update),
        (Method::DELETE, "/resource", ActivityAction::Delete),
        (Method::HEAD, "/resource", ActivityAction::Read),
        (Method::OPTIONS, "/resource", ActivityAction::Read),
    ] {
        assert_eq!(
            classify(&method, route, CONTROL_RECEIPT),
            expected,
            "{method} {route}"
        );
    }
}

#[test]
fn request_activity_preserves_the_exact_status_evidence() {
    for (code, expected) in [
        (100, ActivityOutcome::Failed("100".into())),
        (101, ActivityOutcome::Succeeded),
        (102, ActivityOutcome::Failed("102".into())),
        (199, ActivityOutcome::Failed("199".into())),
        (200, ActivityOutcome::Succeeded),
        (299, ActivityOutcome::Succeeded),
        (300, ActivityOutcome::Succeeded),
        (399, ActivityOutcome::Succeeded),
        (400, ActivityOutcome::Refused("400".into())),
        (499, ActivityOutcome::Refused("499".into())),
        (500, ActivityOutcome::Failed("500".into())),
        (600, ActivityOutcome::Failed("600".into())),
    ] {
        assert_eq!(outcome(StatusCode::from_u16(code).unwrap()), expected);
    }
}

#[derive(Default)]
struct Store(Mutex<Vec<ActivityRecord>>);

#[async_trait::async_trait]
impl ActivityStore for Store {
    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.0.lock().unwrap().push(record.clone());
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(self.0.lock().unwrap().clone(), None))
    }
}

#[derive(Default)]
struct RejectingSink(Mutex<Vec<ActivityRecord>>);

impl ActivitySink for RejectingSink {
    fn try_enqueue(&self, record: ActivityRecord) -> bool {
        self.0.lock().unwrap().push(record);
        false
    }
}

#[tokio::test(start_paused = true)]
async fn request_activity_writes_the_captured_record_to_only_one_destination() {
    let durable = Arc::new(Store::default());
    let service = ActivityService::new(durable.clone());
    let sink = RejectingSink::default();
    let actor = SubjectId::new("fixture-owner");
    let pending = PendingRequestActivity::new(
        Method::POST,
        Some("/resource/{id}".into()),
        Instant::now(),
        "2025-01-02T03:04:05Z".into(),
        Some(actor.clone()),
        false,
    );
    assert!(!pending.sampling_enabled());
    tokio::time::advance(Duration::from_millis(175)).await;
    pending
        .record(
            StatusCode::FORBIDDEN,
            CONTROL_RECEIPT,
            &service,
            Some(&sink),
        )
        .await;
    assert!(durable.0.lock().unwrap().is_empty());
    {
        let rows = sink.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.at, "2025-01-02T03:04:05Z");
        assert_eq!(row.actor, Some(actor));
        assert_eq!(row.action, ActivityAction::Create);
        assert_eq!(row.outcome, ActivityOutcome::Refused("403".into()));
        assert_eq!(
            row.target,
            Some(ActivityTarget::Resource("/resource/{id}".into()))
        );
        assert_eq!(row.detail.get(DetailKey::RequestMethod), Some("POST"));
        assert_eq!(
            row.detail.get(DetailKey::RequestRoute),
            Some("/resource/{id}")
        );
        assert_eq!(row.detail.get(DetailKey::HttpStatus), Some("403"));
        assert_eq!(row.detail.get(DetailKey::DurationMs), Some("175"));
    }
    for (method, sampling) in [(Method::OPTIONS, true), (Method::GET, false)] {
        let pending = PendingRequestActivity::new(
            method,
            None,
            Instant::now(),
            "2025-01-02T03:04:06Z".into(),
            None,
            sampling,
        );
        assert_eq!(pending.sampling_enabled(), sampling);
        pending
            .record(StatusCode::OK, CONTROL_RECEIPT, &service, None)
            .await;
    }
    let rows = durable.0.lock().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| {
        row.target == Some(ActivityTarget::Resource("unknown".into()))
            && row.action == ActivityAction::Read
            && row.outcome == ActivityOutcome::Succeeded
    }));
    for key in [
        DetailKey::RequestMethod,
        DetailKey::RequestRoute,
        DetailKey::HttpStatus,
        DetailKey::DurationMs,
    ] {
        assert_eq!(rows[0].detail.get(key), None);
    }
    assert_eq!(rows[1].detail.get(DetailKey::RequestMethod), Some("GET"));
    assert_eq!(rows[1].detail.get(DetailKey::RequestRoute), Some("unknown"));
}

#[test]
fn request_activity_excludes_only_exact_routes_and_typed_views() {
    let creation = "/api/v1/sandbox-creation-outcomes/lookup";
    for route in [
        "/livez",
        "/ready",
        "/readyz",
        creation,
        "/api/v1/account/deletion",
    ] {
        assert!(request_excluded(route, creation), "{route}");
    }
    for route in [
        "unknown",
        "/livez/",
        "/ready/once",
        "/api/v1/sandbox-creation-outcomes",
        "/api/v1/account/deletion/",
    ] {
        assert!(!request_excluded(route, creation), "{route}");
    }

    let views = [
        ("GET", "/api/v1/admin/usage/metrics/view"),
        ("GET", "/api/v1/usage/metrics/view"),
        ("POST", "/api/v1/admin/usage/metrics/initial/view"),
        ("POST", "/api/v1/usage/metrics/initial/view"),
    ];
    for (method, route) in views {
        assert!(usage_view_probe(method, Some(route), 501, true));
        assert!(!usage_view_probe(method, Some(route), 501, false));
        assert!(!usage_view_probe(method, Some(route), 503, true));
        assert!(!usage_view_probe(method, None, 501, true));
        assert!(!usage_view_probe("HEAD", Some(route), 501, true));
    }
    assert!(!usage_view_probe(
        "POST",
        Some("/api/v1/admin/usage/metrics/view"),
        501,
        true
    ));
    assert!(!usage_view_probe(
        "GET",
        Some("/api/v1/usage/metrics/view/"),
        501,
        true
    ));
}

#[test]
fn request_activity_attributes_the_first_valid_resource() {
    const SANDBOX: &str = "sbx_0123456789abcdef0123456789abcdef";
    const WORKSPACE: &str = "wks_0123456789abcdef0123456789abcdef";
    const AGENT: &str = "agt_0123456789abcdef0123456789abcdef";
    let route = "/api/v1/sandboxes/{sandbox_id}/workspaces/{id}/agents/{agent_id}";
    let path = format!("/api/v1/sandboxes/{SANDBOX}/workspaces/{WORKSPACE}/agents/{AGENT}");
    assert_eq!(matched_target(route, &path).as_deref(), Some(SANDBOX));

    let wrong = "sbx_0123456789ABCDEF0123456789abcdef";
    let path = format!("/api/v1/sandboxes/{wrong}/workspaces/{WORKSPACE}/agents/{AGENT}");
    assert_eq!(matched_target(route, &path).as_deref(), Some(WORKSPACE));

    let path = format!("/api/v1/sandboxes/{AGENT}/workspaces/{WORKSPACE}a/agents/{AGENT}");
    assert_eq!(matched_target(route, &path).as_deref(), Some(AGENT));

    assert_eq!(
        matched_target(
            "/api/v1/agents/{workspace_id}",
            &format!("/api/v1/agents/{AGENT}")
        ),
        None
    );
    assert_eq!(
        matched_target("/api/v1/aliases/{id}", &format!("/api/v1/aliases/{AGENT}")),
        None
    );
    assert_eq!(
        matched_target("/api/v1/agents/{id}", "/api/v1/agents/agt_0123"),
        None
    );
    assert_eq!(
        matched_target("/api/v1/agents/{id}", "/api/v1/agents"),
        None
    );

    // Attribution uses aligned segments from the matched route, including empty segments.
    assert_eq!(
        matched_target("/api/v1//agents/{id}", &format!("/api/例//alias/{AGENT}")).as_deref(),
        Some(AGENT)
    );
    assert_eq!(
        matched_target("/api/v1//agents/{id}", &format!("/api/v1/agents/{AGENT}")),
        None
    );
    assert_eq!(
        matched_target("agents/{id}", &format!("other/{AGENT}/extra")).as_deref(),
        Some(AGENT)
    );
    assert_eq!(
        matched_target("/api/v1/agents", &format!("/api/v1/agents/{AGENT}")),
        None
    );
}
