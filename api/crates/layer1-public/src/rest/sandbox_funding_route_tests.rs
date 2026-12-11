use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    body::to_bytes,
    http::{header, Method, StatusCode},
};
use layer2_core::profiles::ProfileVisibility;
use layer2_core::sandbox::financial_admission::{
    FinancialAdmission, FinancialAdmissionError, RestrictionReason, SpendingAction,
};
use layer2_core::{sandbox::store::SandboxStore, SubjectId};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::instances_tests::{authenticated, fixture, publish_sandbox_profile};

struct Refusal(FinancialAdmissionError);

#[async_trait]
impl FinancialAdmission for Refusal {
    async fn require_current(
        &self,
        owner: &SubjectId,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError> {
        assert_eq!(owner.as_str(), "owner");
        assert_eq!(action, SpendingAction::CreateSandbox);
        Err(self.0.clone())
    }
}

#[tokio::test]
async fn mounted_sandbox_creation_projects_c5_before_admission() {
    for (error, status, retry, authority) in [
        (
            FinancialAdmissionError::Restricted {
                reason: RestrictionReason::BufferExceeded,
                account_ref: "synthetic-account".into(),
                standing_revision: 42,
                top_up_url: "https://identity.example/billing/top-up".parse().unwrap(),
            },
            StatusCode::PAYMENT_REQUIRED,
            None,
            json!("42"),
        ),
        (
            FinancialAdmissionError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("5"),
            Value::Null,
        ),
    ] {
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
            .attach_financial_admission(Arc::new(Refusal(error.clone())))
            .unwrap();
        let request = authenticated(
            Method::POST,
            "/api/v1/sandboxes",
            Some(json!({
                "sandbox_profile": {"id": profile, "revision": 1}, "name": "synthetic-funded"
            })),
            Some("synthetic-create"),
        );
        let response = f.router.oneshot(request).await.unwrap();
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
        assert!(f
            .store
            .list_sandboxes(&SubjectId::new("owner"), &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }
}
