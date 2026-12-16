use axum::{body::to_bytes, http::header};
use layer2_core::sandbox::financial_admission::{
    FinancialAdmission, FinancialAdmissionError, FinancialPayer, RestrictionReason, SpendingAction,
};

use super::*;

struct RefusedStanding(FinancialAdmissionError);

#[async_trait]
impl FinancialAdmission for RefusedStanding {
    async fn require_current(
        &self,
        payer: FinancialPayer<'_>,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError> {
        assert_eq!(payer.subject().as_str(), "owner-a");
        assert_eq!(action, SpendingAction::ContinueCompute);
        Err(self.0.clone())
    }
}

#[tokio::test]
async fn c5_mounted_responses_refuses_before_accepting_a_command() {
    let restricted = FinancialAdmissionError::Restricted {
        reason: RestrictionReason::BufferExceeded,
        account_ref: "synthetic-account".into(),
        standing_revision: 42,
        top_up_url: "https://identity.example/billing/top-up"
            .parse()
            .map(Box::new)
            .unwrap(),
    };
    for (error, expected_status, expected_retry, expected_revision) in [
        (restricted, StatusCode::PAYMENT_REQUIRED, None, json!("42")),
        (
            FinancialAdmissionError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("5"),
            Value::Null,
        ),
    ] {
        let (state, store) = fixtures::conversation_fixture().await;
        fixtures::insert_agent(
            &store,
            fixtures::seeded_agent("agt_fixture", AgentStatus::Ready, 2, None),
            vec![],
        )
        .await;
        let authority = Arc::new(Authority);
        let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
        let commands = AgentCommandService::new(store.clone(), access.clone(), authority)
            .with_financial_admission(Some(Arc::new(RefusedStanding(error.clone()))));
        let reads = state.reads.with_resource_access(access);
        let app = super::super::router(super::super::ResponsesV2State::new(
            crate::agent_page::AgentPageOrigin::test(),
            commands,
            reads,
        ));

        let response = app
            .oneshot(request(
                Method::POST,
                "/api/v2/responses",
                "owner-a",
                Some("synthetic-paid-turn"),
                Some(json!({"conversation":"agt_fixture","input":"Synthetic input","stream":true})),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), expected_status);
        let headers = response.headers();
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            headers
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()),
            expected_retry
        );
        assert!(!headers.contains_key(header::ETAG));
        assert!(!headers.contains_key("x-cma-response-id"));
        assert!(!headers.contains_key("x-cma-command-id"));
        let body = to_bytes(response.into_body(), 8192).await.unwrap();
        let problem: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["error"]["code"], error.code());
        assert_eq!(problem["error"]["standing_revision"], expected_revision);
        assert!(store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }
}
