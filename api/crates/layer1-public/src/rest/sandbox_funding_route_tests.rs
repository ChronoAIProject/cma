use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    body::to_bytes,
    http::{header, Method, StatusCode},
    response::Response,
};
use layer2_core::profiles::ProfileVisibility;
use layer2_core::sandbox::financial_admission::{
    FinancialAdmission, FinancialAdmissionError, FinancialPayer, RestrictionReason, SpendingAction,
};
use layer2_core::{
    sandbox::store::{SandboxEventStore, SandboxStore},
    SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::instances_tests::{
    authenticated, fixture, paused_sandbox, publish_sandbox_profile,
    runtime_update_tests::retained::reopen::paused_with_retained_home,
};

struct Refusal {
    error: FinancialAdmissionError,
    action: SpendingAction,
}

#[async_trait]
impl FinancialAdmission for Refusal {
    async fn require_current(
        &self,
        payer: FinancialPayer<'_>,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError> {
        assert_eq!(payer.subject().as_str(), "owner");
        assert_eq!(action, self.action);
        Err(self.error.clone())
    }
}

#[tokio::test]
async fn mounted_sandbox_creation_projects_c5_before_admission() {
    for error in [restricted(), FinancialAdmissionError::Unavailable] {
        let f = fixture(2);
        let (profile, _) = publish_sandbox_profile(
            &f.profiles,
            "sbp_financial",
            "owner",
            ProfileVisibility::Private,
            vec![],
        )
        .await;
        f.state
            .sandboxes
            .attach_financial_admission(Arc::new(Refusal {
                error: error.clone(),
                action: SpendingAction::CreateSandbox,
            }))
            .unwrap();
        let request = authenticated(
            Method::POST,
            "/api/v1/sandboxes",
            Some(json!({
                "sandbox_profile": {"id": profile, "revision": 1}, "name": "synthetic-funded"
            })),
            Some("synthetic-create"),
        );
        assert_funding_problem(f.router.oneshot(request).await.unwrap(), &error).await;
        assert!(f
            .store
            .list_sandboxes(&SubjectId::new("owner"), &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }
}

#[tokio::test]
async fn mounted_sandbox_revival_projects_c5_without_scheduling() {
    for error in [restricted(), FinancialAdmissionError::Unavailable] {
        let f = fixture(2);
        let sandbox = paused_with_retained_home(paused_sandbox("sbx_financial", "owner"));
        f.store.create_sandbox(sandbox.clone()).await.unwrap();
        f.state
            .sandboxes
            .attach_financial_admission(Arc::new(Refusal {
                error: error.clone(),
                action: SpendingAction::ResumeSandbox,
            }))
            .unwrap();

        let request = authenticated(
            Method::POST,
            "/api/v1/sandboxes/sbx_financial/revive",
            None,
            Some("synthetic-revive"),
        );
        assert_funding_problem(f.router.oneshot(request).await.unwrap(), &error).await;
        let retained = f.store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(retained.status, sandbox.status);
        assert_eq!(retained.revision, sandbox.revision);
        assert!(f
            .store
            .sandbox_events(&sandbox.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
    }
}

fn restricted() -> FinancialAdmissionError {
    FinancialAdmissionError::Restricted {
        reason: RestrictionReason::BufferExceeded,
        account_ref: "synthetic-account".into(),
        standing_revision: 42,
        top_up_url: "https://identity.example/billing/top-up"
            .parse()
            .map(Box::new)
            .unwrap(),
    }
}

async fn assert_funding_problem(response: Response, error: &FinancialAdmissionError) {
    let (status, retry, authority) = match error {
        FinancialAdmissionError::Restricted {
            standing_revision, ..
        } => (
            StatusCode::PAYMENT_REQUIRED,
            None,
            json!(standing_revision.to_string()),
        ),
        FinancialAdmissionError::Unavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, Some("5"), Value::Null)
        }
    };
    assert_eq!(response.status(), status);
    let headers = response.headers();
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(
        headers
            .get(header::RETRY_AFTER)
            .and_then(|header| header.to_str().ok()),
        retry
    );
    assert!(!headers.contains_key("x-cma-response-id"));
    assert!(!headers.contains_key(header::ETAG));
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    let payload: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(payload["error"]["code"], error.code());
    assert_eq!(payload["error"]["standing_revision"], authority);
}
