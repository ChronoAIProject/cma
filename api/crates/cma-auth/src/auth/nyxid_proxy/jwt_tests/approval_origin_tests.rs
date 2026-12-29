use super::*;

pub(super) async fn question_origin() -> &'static str {
    use layer2_core::sandbox::agent_io::ApprovalOrigin;
    match ApprovalOrigin::current() {
        Some(ApprovalOrigin::Person) => "person",
        Some(ApprovalOrigin::AgentKey {
            id: Some(id),
            sha256: None,
        }) if id == "chat" => "chat",
        Some(ApprovalOrigin::AgentKey { id: None, .. }) => "unknown",
        _ => "unexpected",
    }
}

#[tokio::test]
async fn approval_origin_uses_only_the_signed_principal_without_a_forwarded_key() {
    let app = app(false);
    let at = now();
    for (assertion, expected) in [
        (person(at), "person"),
        (legacy(at), "unknown"),
        (
            with(
                at,
                json!({"principal_kind":"agent","api_key_id":"chat","owner_sub":OWNER}),
            ),
            "chat",
        ),
        (
            with(
                at,
                json!({"principal_kind":"agent","api_key_id":"chat","owner_sub":"other"}),
            ),
            "unknown",
        ),
    ] {
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/agents/a/approvals/r",
            Some(&assertion),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, expected);
    }
}
