use axum::http::{Method, StatusCode};
use cma_gateway::activity::{
    queue::ActivitySink,
    request::{classify, outcome, PendingRequestActivity},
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
    for method in [Method::OPTIONS, Method::GET] {
        PendingRequestActivity::new(
            method,
            None,
            Instant::now(),
            "2025-01-02T03:04:06Z".into(),
            None,
            false,
        )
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
