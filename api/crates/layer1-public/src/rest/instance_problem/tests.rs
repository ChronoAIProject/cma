use super::*;

#[tokio::test]
async fn transcript_budget_returns_a_typed_pagination_instruction() {
    let response =
        InstanceProblem::from(AgentReadError::TranscriptPaginationRequired).into_response();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["code"], "transcript_pagination_required");
    assert!(body["detail"].as_str().unwrap().contains("limit=32"));
}

#[tokio::test]
async fn exhausted_skill_admission_is_service_unavailable_without_a_busy_claim() {
    let response = InstanceProblem::from(AgentOperationError::Unavailable(
        "skill admission contention".into(),
    ))
    .into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["code"], "instance_service_unavailable");
}

#[tokio::test]
async fn skill_version_upgrade_refusal_has_a_named_conflict_code() {
    let response = InstanceProblem::from(AgentOperationError::SkillVersionUpgradeUnsupported {
        id: "research".into(),
        installed: "1.0".into(),
        requested: "1.1".into(),
    })
    .into_response();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["code"], "agent_skill_version_upgrade_unsupported");
    assert!(body["detail"]
        .as_str()
        .unwrap()
        .contains("new Idempotency-Key"));
}
