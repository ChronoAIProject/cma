use super::*;
use layer2_core::resource_access::{
    AgentShareAudience, CreateAgentShareLink, ResourceSelector, ResourceShare, ShareChange,
    ShareCommand, ShareMode,
};

const RESPONSES: &str = "/api/v2/agents/agt_fixture/responses";

/// Admits whoever asks with their own sign-in, as production does. The share alone decides
/// whether that person may use the Agent.
struct OwnSignIn;

#[async_trait]
impl AgentCommandAdmissionAuthority for OwnSignIn {
    async fn control_receipt_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        self.command_admission_authority(context, credential, owner)
            .await
    }

    async fn command_admission_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        _: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        if credential != "fixture-credential" || !context.validate_principal() {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: format!("custody-of-{}", context.caller.subject.as_str()),
            policy_revision: 1,
            grant_revision: None,
        })
    }
}

#[async_trait]
impl OrganizationAuthority for OwnSignIn {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        Err(MembershipError::NotMember)
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Ok(vec![])
    }
}

/// Gives the share after the recipient has opened its link, because that changes its revision.
async fn share_with(
    access: &ResourceAccessService,
    subject: &str,
    mode: ShareMode,
) -> ResourceShare {
    let token = if mode == ShareMode::View { "1" } else { "2" }.repeat(64);
    let link = access
        .create_agent_share_link(
            &context("owner-a"),
            None,
            CreateAgentShareLink {
                agent_id: AgentId("agt_fixture".into()),
                audience: AgentShareAudience::Public,
                mode,
                token: token.clone(),
                idempotency_key: subject.into(),
            },
        )
        .await
        .unwrap();
    access
        .redeem_agent_share_link(&context(subject), None, &link.share.id, &token)
        .await
        .unwrap()
}

async fn submit(
    router: &Router,
    subject: &str,
    body: &serde_json::Value,
) -> axum::response::Response {
    router
        .clone()
        .oneshot(request(
            Method::POST,
            RESPONSES,
            subject,
            Some("same-key"),
            Some(body.clone()),
        ))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_recipient_who_may_write_sends_finds_and_follows_a_message_until_the_share_ends() {
    let (router, store, _, access) =
        admission_fixture_with(AdmissionFailure::KnownAborted, Arc::new(OwnSignIn)).await;
    let share = share_with(&access, "writer", ShareMode::ViewWrite).await;
    let receipt = format!("{RESPONSES}/receipt");
    let body = json!({"input":"From the recipient", "stream":true});

    // The key is not known before the message, and that is an answer and no refusal.
    let (status, unknown) = read_json(
        &router,
        Method::POST,
        &receipt,
        "writer",
        Some(body.clone()),
    )
    .await;
    assert_eq!((status, unknown), (StatusCode::OK, serde_json::Value::Null));

    let sent = submit(&router, "writer", &body).await;
    assert_eq!(sent.status(), StatusCode::OK);
    let command = sent.headers()["x-cma-command-id"]
        .to_str()
        .unwrap()
        .to_owned();

    let (status, found) = read_json(
        &router,
        Method::POST,
        &receipt,
        "writer",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["receipt"]["command_id"], command);

    let again = submit(&router, "writer", &body).await;
    assert_eq!(again.status(), StatusCode::OK);
    assert_eq!(again.headers()["x-cma-command-id"], command);
    let admitted = store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap();
    assert_eq!(admitted.items.len(), 1);

    let path = format!("/api/v2/commands/{command}");
    let (status, followed) = read_json(&router, Method::GET, &path, "writer", None).await;
    assert_eq!(status, StatusCode::OK, "{followed}");
    assert_eq!(followed["receipt"]["command_id"], command);
    assert_eq!(followed["status"], "queued");

    // The same key of the owner names a request of the owner.
    let (status, other) = read_json(
        &router,
        Method::POST,
        &receipt,
        "owner-a",
        Some(body.clone()),
    )
    .await;
    assert_eq!((status, other), (StatusCode::OK, serde_json::Value::Null));

    access
        .change_share(
            &context("owner-a"),
            Some("fixture-credential"),
            ShareCommand {
                selector: ResourceSelector::Agent {
                    agent_id: AgentId("agt_fixture".into()),
                },
                change: ShareChange::Revoke {
                    share_id: share.id.clone(),
                },
                expected_share_revision: Some(share.revision),
                idempotency_key: "end-of-the-share".into(),
            },
        )
        .await
        .unwrap();
    let mut refused = vec![];
    for (method, path, body) in [
        (Method::POST, RESPONSES, Some(body.clone())),
        (Method::POST, receipt.as_str(), Some(body)),
        (Method::GET, path.as_str(), None),
    ] {
        let (status, problem) = read_json(&router, method, path, "writer", body).await;
        refused.push((status.as_u16(), problem["error"]["code"].clone()));
    }
    assert_eq!(refused, vec![(404, json!("response_not_found")); 3]);
}

#[tokio::test]
async fn a_recipient_who_may_only_read_sends_nothing() {
    let (router, store, _, access) =
        admission_fixture_with(AdmissionFailure::KnownAborted, Arc::new(OwnSignIn)).await;
    share_with(&access, "reader", ShareMode::View).await;
    let sent = submit(&router, "reader", &json!({"input":"No", "stream":true})).await;
    assert!(sent.status().is_client_error(), "{}", sent.status());
    let admitted = store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap();
    assert!(admitted.items.is_empty());
}
