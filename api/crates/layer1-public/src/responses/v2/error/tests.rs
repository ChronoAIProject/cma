use super::*;

#[tokio::test]
async fn owner_budget_reset_preserves_the_responses_error_shape() {
    let reset_at = layer2_core::seconds_from_rfc3339("2026-12-01T00:00:00Z").unwrap();
    let response = admission(CommandLedgerError::OwnerBudgetExhausted { reset_at }.into());
    assert_eq!(response.status(), StatusCode::PAYMENT_REQUIRED);
    assert!(response.headers().get("retry-after").is_none());

    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let error = &body["error"];
    assert_eq!(error["code"], "owner_budget_exhausted");
    assert_eq!(error.as_object().unwrap().len(), 4);
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("2026-12-01T00:00:00Z"));
}

mod admission_pause_tests {
    use super::*;

    #[tokio::test]
    async fn response_admission_and_binding_admission_keep_operator_pause_typed() {
        for response in [
            admission(CommandAdmissionError::Ledger(
                CommandLedgerError::AdmissionPaused,
            )),
            binding_admission(CommandAdmissionError::Ledger(
                CommandLedgerError::AdmissionPaused,
            )),
        ] {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "60");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["error"]["code"], "admission_paused");
            assert_eq!(
                body["error"]["message"],
                layer2_core::admission::ADMISSION_PAUSED_GUIDANCE
            );
        }
    }
}

mod session_capacity_tests {
    use super::*;

    #[tokio::test]
    async fn session_capacity_refusals_preserve_the_response_error_contract() {
        for response in [
            admission(CommandAdmissionError::Ledger(
                CommandLedgerError::SessionCapacityUnavailable,
            )),
            binding_admission(CommandAdmissionError::Input(
                layer2_core::sandbox::AgentOperationError::SessionCapacityUnavailable,
            )),
        ] {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "60");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["error"]["code"], "session_capacity_unavailable");
            assert_eq!(
                body["error"]["message"],
                layer2_core::admission::CapacityKind::ActiveSessions.guidance()
            );
            assert!(!body.to_string().contains("limit"));
            assert!(!body.to_string().contains("count"));
        }
    }
}

#[tokio::test]
async fn responses_model_funding_contract() {
    crate::model_funding_problem_tests::assert_funding_contract(
        |value| admission(value.into()),
        true,
    )
    .await;
}

#[tokio::test]
async fn responses_invalid_input_remains_invalid() {
    crate::model_funding_problem_tests::assert_invalid_contract(
        |value| admission(value.into()),
        "invalid_response_input",
    )
    .await;
}

#[tokio::test]
async fn binding_model_funding_contract() {
    crate::model_funding_problem_tests::assert_funding_contract(
        |value| binding_admission(value.into()),
        true,
    )
    .await;
}

#[tokio::test]
async fn binding_invalid_input_remains_invalid() {
    crate::model_funding_problem_tests::assert_invalid_contract(
        |value| binding_admission(value.into()),
        "invalid_response_input",
    )
    .await;
}
