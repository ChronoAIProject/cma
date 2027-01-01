use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use cma_api_rest::{rest::sandbox_commands_router, AuthenticatedSubject, DelegatedCredential};
use layer2_core::{
    admission::AdmissionRefusal,
    ids::SandboxCommandId,
    resource_access::{
        CallerContext, CredentialContext, CredentialSource, MembershipError, OrganizationAuthority,
        OrganizationChoice, ResourceAccessService, ResourceActor, ResourceOwner,
    },
    sandbox::{
        agent_io::{
            AgentAuthorizationRevision, AgentCommandAdmissionAuthority, CommandAuthorizationError,
        },
        control::{
            SandboxControl, SandboxControlAuthorization, SandboxControlDecision,
            SandboxControlError, SandboxControlRecord, SandboxControlService, SandboxControlStore,
        },
        store::{InMemorySandboxStore, Page, PageRequest, SandboxStore},
        SandboxStatus, INSUFFICIENT_CREDIT_DETAIL,
    },
    Authorization, Caller, Capability, SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

#[allow(dead_code)]
mod agent_records;

struct PersonalAuthority;

#[async_trait::async_trait]
impl OrganizationAuthority for PersonalAuthority {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("a personal Revive does not query organization membership")
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("a personal Revive does not list organizations")
    }
}

#[async_trait::async_trait]
impl AgentCommandAdmissionAuthority for PersonalAuthority {
    async fn command_admission_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &ResourceOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        assert_eq!(context.caller.subject.as_str(), agent_records::OWNER);
        assert_eq!(credential, "fixture-credential");
        assert_eq!(
            owner,
            &ResourceOwner::Person {
                subject: SubjectId::new(agent_records::OWNER)
            }
        );
        Ok(AgentAuthorizationRevision {
            authority_id: "fixture-sign-in".into(),
            policy_revision: 1,
            grant_revision: None,
            replay_principal: None,
        })
    }
}

struct RefusedReservation;

#[async_trait::async_trait]
impl SandboxControlStore for RefusedReservation {
    async fn reserve_sandbox_control(
        &self,
        record: SandboxControlRecord,
        authorization: Arc<SandboxControlAuthorization>,
        new_commitment: Result<(), AdmissionRefusal>,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        assert_eq!(record.envelope.command, SandboxControl::Revive);
        assert_eq!(record.envelope.sandbox_id.as_str(), "sbx_route");
        assert_eq!(record.envelope.expected_revision, 1);
        assert_eq!(authorization.envelope(), &record.envelope);
        assert!(new_commitment.is_ok());
        Err(SandboxControlError::CreditRestricted)
    }

    async fn sandbox_control(
        &self,
        _: &SandboxCommandId,
    ) -> Result<Option<SandboxControlRecord>, SandboxControlError> {
        panic!("no receipt is created on refusal")
    }

    async fn queued_sandbox_controls(
        &self,
        _: &PageRequest,
    ) -> Result<Page<SandboxControlRecord>, SandboxControlError> {
        panic!("the route does not run the command worker")
    }

    async fn finish_sandbox_control(
        &self,
        _: &SandboxControlRecord,
        _: Option<&str>,
        _: SandboxControlDecision,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        panic!("the route does not apply the command")
    }
}

#[tokio::test]
async fn restricted_durable_revive_returns_a_private_payment_problem_without_a_receipt() {
    let sandboxes = Arc::new(InMemorySandboxStore::default());
    let mut sandbox = agent_records::sandbox("sbx_route", agent_records::OWNER);
    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    sandboxes.create_sandbox(sandbox).await.unwrap();

    let authority = Arc::new(PersonalAuthority);
    let access = Arc::new(ResourceAccessService::new(sandboxes, authority.clone()));
    let router = sandbox_commands_router(SandboxControlService::new(
        Arc::new(RefusedReservation),
        access,
        authority,
    ))
    .layer(axum::middleware::from_fn_with_state(
        url::Url::parse("https://accounts.example/billing").unwrap(),
        cma_api_rest::credit_recovery::with_billing_url,
    ));
    let subject = SubjectId::new(agent_records::OWNER);
    let authorization = Authorization::new([Capability::UseOwnSandboxes]);
    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), authorization.clone()),
        credential: CredentialContext {
            issuer: "https://identity.example".into(),
            subject: subject.clone(),
            credential_id: "fixture-sign-in".into(),
        },
        actor: ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: None,
        },
        memberships: Vec::new(),
    };
    let mut request = Request::post("/api/v1/sandboxes/sbx_route/commands")
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", "fixture-revive")
        .body(Body::from(
            json!({"command": "revive", "expected_revision": 1}).to_string(),
        ))
        .unwrap();
    request.extensions_mut().insert(context);
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(subject));
    request.extensions_mut().insert(authorization);
    request
        .extensions_mut()
        .insert(DelegatedCredential::new("fixture-credential".into()));

    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYMENT_REQUIRED);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    assert!(!response.headers().contains_key(header::LOCATION));
    assert!(!response.headers().contains_key(header::RETRY_AFTER));
    let body = to_bytes(response.into_body(), 65_536).await.unwrap();
    let problem: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(problem["code"], "insufficient_credits");
    assert_eq!(problem["detail"], INSUFFICIENT_CREDIT_DETAIL);
    assert_eq!(problem["recovery_actions"], json!(["top_up"]));
    assert_eq!(problem["top_up_url"], "https://accounts.example/billing");
}
