use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use cma_api_rest::{
    rest::{
        retained_runtime_transition as retained,
        runtime_canary::{
            runtime_canary_router, CanaryGrantRequest, CanaryGrantView, CanaryPolicyRequest,
            CanaryPolicyView, CanaryRedeemRequest, CanaryRefusal, CanaryRevokeRequest,
            RuntimeCanaryService,
        },
        AgentLifecycleCreateReceipt,
    },
    AuthenticatedSubject,
};
use cma_types::{Authorization, Caller, Capability, LaunchId, SubjectId};
use layer2_core::resource_access::{
    CallerContext, CredentialContext, CredentialSource, ResourceActor,
};
use serde_json::{json, Value};
use tower::ServiceExt;

const CANARY: &str = "/api/v1/runtime-canary-redemptions";
const RETAINED: &str = "/api/v1/retained-runtime-redemptions";
const CANARY_BODY: &str = r#"{"grant_id":"fixture-grant","release_key":"candidate","policy_revision":2,"name":"Trial","initial_message":"Start"}"#;
const RETAINED_BODY: &str = r#"{"grant_id":"fixture-grant"}"#;
const KEY: &str = "fixture-redemption";

struct Service;

#[async_trait::async_trait]
impl RuntimeCanaryService for Service {
    async fn configure(
        &self,
        request: CanaryPolicyRequest,
    ) -> Result<CanaryPolicyView, CanaryRefusal> {
        assert!(request.open);
        assert_eq!(request.expected_revision, 51);
        Ok(CanaryPolicyView { revision: 52 })
    }

    async fn grant(&self, _: CanaryGrantRequest) -> Result<CanaryGrantView, CanaryRefusal> {
        unreachable!()
    }

    async fn revoke(&self, _: CanaryRevokeRequest) -> Result<CanaryGrantView, CanaryRefusal> {
        unreachable!()
    }

    async fn redeem(
        &self,
        context: &CallerContext,
        key: &str,
        request: CanaryRedeemRequest,
    ) -> Result<AgentLifecycleCreateReceipt, CanaryRefusal> {
        assert_eq!(context.caller.subject.as_str(), "fixture-owner");
        assert_eq!(key, KEY);
        assert_eq!(request.grant_id, "fixture-grant");
        assert_eq!(request.release_key, "candidate");
        assert_eq!(request.policy_revision, 2);
        assert_eq!(request.name, "Trial");
        assert_eq!(request.initial_message, "Start");
        Ok(AgentLifecycleCreateReceipt {
            id: "fixture-operation".into(),
            status: "provisioning".into(),
        })
    }
}

#[async_trait::async_trait]
impl retained::RetainedRuntimeTransitions for Service {
    async fn configure(&self, _: CanaryPolicyRequest) -> Result<CanaryPolicyView, CanaryRefusal> {
        unreachable!()
    }

    async fn preview(
        &self,
        _: retained::RetainedRuntimeProposal,
    ) -> Result<retained::RetainedRuntimePreview, CanaryRefusal> {
        unreachable!()
    }

    async fn grant(
        &self,
        operator: &SubjectId,
        request: retained::RetainedRuntimeGrantRequest,
    ) -> Result<retained::RetainedRuntimeGrantView, CanaryRefusal> {
        assert_eq!(operator.as_str(), "fixture-operator");
        assert_eq!(request.proposal.owner.as_str(), "fixture-member");
        assert_eq!(request.proposal.sandbox_id.as_str(), "fixture-sandbox");
        assert_eq!(request.proposal.sandbox_revision, 21);
        assert_eq!(request.proposal.release_key, "candidate");
        assert_eq!(request.proposal.policy_revision, 24);
        assert!(request.proposal.journal_recovery);
        assert_eq!(request.grant_id, "fixture-retained-grant");
        assert_eq!(request.plan_sha256, "fixture-plan");
        assert_eq!(request.consent_sha256, "fixture-consent");
        assert_eq!(request.custody_sha256, "fixture-custody");
        assert_eq!(request.expires_at, "2026-12-30T12:00:00Z");
        Ok(retained::RetainedRuntimeGrantView {
            grant_id: request.grant_id,
        })
    }

    async fn abort(
        &self,
        _: retained::RetainedRuntimeAbort,
    ) -> Result<retained::RetainedRuntimeGrantView, CanaryRefusal> {
        unreachable!()
    }

    async fn redeem(
        &self,
        owner: &SubjectId,
        request: retained::RetainedRuntimeRedemption,
    ) -> Result<retained::RetainedRuntimeReceipt, CanaryRefusal> {
        assert_eq!(owner.as_str(), "fixture-owner");
        assert_eq!(request.grant_id, "fixture-grant");
        Ok(retained::RetainedRuntimeReceipt {
            operation_id: "fixture-operation".into(),
            successor_generation: 2,
        })
    }
}

fn context(capabilities: impl IntoIterator<Item = Capability>) -> CallerContext {
    let subject = SubjectId::new("fixture-owner");
    CallerContext {
        caller: Caller::new(subject.clone(), Authorization::new(capabilities)),
        credential_source: CredentialSource::Retained,
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: subject.clone(),
            credential_id: "fixture-credential".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: Vec::new(),
    }
}

fn router() -> Router {
    let service = Arc::new(Service);
    runtime_canary_router(service.clone()).merge(retained::router(service))
}

async fn post(
    router: &Router,
    path: &str,
    caller: &Caller,
    context: Option<CallerContext>,
    key: Option<&str>,
    body: &'static str,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
        .header("content-type", "application/json")
        .extension(AuthenticatedSubject(caller.subject.clone()))
        .extension(caller.authorization.clone());
    if let Some(context) = context {
        request = request.extension(context);
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn both_routes_require_matching_valid_owner_custody_and_actor() {
    let router = router();
    let owner = context([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let subject = &owner.caller.subject;
    let retained_api = CallerContext {
        actor: ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: None,
        },
        ..owner.clone()
    };
    let independent_api = CallerContext {
        credential_source: CredentialSource::Independent { expires_at: None },
        ..retained_api.clone()
    };
    let mut bad_credential = owner.clone();
    bad_credential.credential.issuer.clear();
    let mut mismatched = owner.clone();
    mismatched.caller.authorization = Authorization::new([Capability::UseOwnSandboxes]);
    let delegated = CallerContext {
        credential_source: CredentialSource::delegated("fixture-delegation"),
        actor: ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: Some("fixture-delegation".into()),
        },
        ..owner.clone()
    };
    let trigger = CallerContext {
        actor: ResourceActor::Trigger {
            subject: subject.clone(),
            launch_id: LaunchId("fixture-launch".into()),
        },
        ..owner.clone()
    };
    let binding = CallerContext {
        credential_source: CredentialSource::Binding,
        ..owner.clone()
    };
    let proxy = CallerContext {
        credential_source: CredentialSource::IdentityProxy {
            grant_digest: [0; 32],
        },
        ..owner.clone()
    };
    let read = CallerContext {
        credential_source: CredentialSource::RequestBoundRead {
            expires_at: SystemTime::now() + Duration::from_secs(60),
        },
        ..owner.clone()
    };
    for valid_but_ineligible in [&mismatched, &delegated, &trigger, &binding, &proxy, &read] {
        assert!(valid_but_ineligible.validate_principal());
    }

    for (path, body, receipt) in [
        (
            CANARY,
            CANARY_BODY,
            json!({"id":"fixture-operation","status":"provisioning"}),
        ),
        (
            RETAINED,
            RETAINED_BODY,
            json!({"operation_id":"fixture-operation","successor_generation":2}),
        ),
    ] {
        for eligible in [&owner, &retained_api, &independent_api] {
            let response = post(
                &router,
                path,
                &owner.caller,
                Some(eligible.clone()),
                Some(KEY),
                body,
            )
            .await;
            assert_eq!(response, (StatusCode::ACCEPTED, receipt.clone()), "{path}");
        }
        for (case, ineligible) in [
            ("absent", None),
            ("credential", Some(&bad_credential)),
            ("caller", Some(&mismatched)),
            ("delegated", Some(&delegated)),
            ("trigger", Some(&trigger)),
            ("binding", Some(&binding)),
            ("proxy", Some(&proxy)),
            ("request-bound", Some(&read)),
        ] {
            let (status, problem) = post(
                &router,
                path,
                &owner.caller,
                ineligible.cloned(),
                Some(KEY),
                body,
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {case}");
            assert_eq!(
                problem["code"], "runtime_canary_forbidden",
                "{path}: {case}"
            );
        }
    }
}

#[tokio::test]
async fn redemption_preserves_header_authority_and_body_refusal_order() {
    let router = router();
    let owner = context([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let use_only = context([Capability::UseOwnSandboxes]);
    let create_only = context([Capability::CreateSandbox]);
    for (path, caller, context, key, status, code) in [
        (
            CANARY,
            &owner.caller,
            None,
            Some("bad key"),
            400,
            "invalid_idempotency_key",
        ),
        (
            CANARY,
            &use_only.caller,
            Some(&use_only),
            None,
            403,
            "runtime_canary_forbidden",
        ),
        (
            CANARY,
            &create_only.caller,
            Some(&create_only),
            Some(KEY),
            403,
            "runtime_canary_forbidden",
        ),
        (
            CANARY,
            &owner.caller,
            Some(&owner),
            None,
            400,
            "missing_idempotency_key",
        ),
        (
            CANARY,
            &owner.caller,
            Some(&owner),
            Some("bad key"),
            400,
            "invalid_idempotency_key",
        ),
        (
            CANARY,
            &owner.caller,
            Some(&owner),
            Some(KEY),
            422,
            "runtime_canary_invalid",
        ),
        (
            RETAINED,
            &create_only.caller,
            Some(&create_only),
            None,
            403,
            "runtime_canary_forbidden",
        ),
        (
            RETAINED,
            &owner.caller,
            None,
            None,
            403,
            "runtime_canary_forbidden",
        ),
        (
            RETAINED,
            &use_only.caller,
            Some(&use_only),
            None,
            422,
            "runtime_canary_invalid",
        ),
    ] {
        let (actual, problem) = post(&router, path, caller, context.cloned(), key, "{").await;
        assert_eq!(actual.as_u16(), status, "{path}: {code}");
        assert_eq!(problem["code"], code, "{path}");
    }

    let (status, receipt) = post(
        &router,
        RETAINED,
        &use_only.caller,
        Some(use_only.clone()),
        None,
        RETAINED_BODY,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(receipt["operation_id"], "fixture-operation");
}

#[tokio::test]
async fn runtime_operator_routes_check_capability_before_json() {
    let router = router();
    let operator = Authorization::new([Capability::ConfigurePlatform]);
    let owner = Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let submit = |method: &str, path: &str, auth: &Authorization, body: Body| {
        router.clone().oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .extension(AuthenticatedSubject(SubjectId::new("fixture-operator")))
                .extension(auth.clone())
                .body(body)
                .unwrap(),
        )
    };
    for (method, path) in [
        ("PUT", "/api/v1/admin/runtime-canary-policy"),
        ("POST", "/api/v1/admin/runtime-canary-grants"),
        ("POST", "/api/v1/admin/runtime-canary-grants/revoke"),
        ("PUT", "/api/v1/admin/retained-runtime-policy"),
        ("POST", "/api/v1/admin/retained-runtime-preview"),
        ("POST", "/api/v1/admin/retained-runtime-grants"),
        ("POST", "/api/v1/admin/retained-runtime-grants/abort"),
    ] {
        for (auth, expected, code) in [
            (&owner, StatusCode::FORBIDDEN, "runtime_canary_forbidden"),
            (
                &operator,
                StatusCode::UNPROCESSABLE_ENTITY,
                "runtime_canary_invalid",
            ),
        ] {
            let response = submit(method, path, auth, Body::from("{")).await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], code, "{path}");
        }
    }

    let configured = submit(
        "PUT",
        "/api/v1/admin/runtime-canary-policy",
        &operator,
        Body::from(r#"{"expected_revision":51,"open":true}"#),
    )
    .await
    .unwrap();
    assert_eq!(configured.status(), StatusCode::OK);
    let bytes = to_bytes(configured.into_body(), 4096).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"revision":52})
    );

    let request = json!({
        "proposal": {
            "sandbox_id": "fixture-sandbox", "owner": "fixture-member", "sandbox_revision": 21,
            "release_key": "candidate", "policy_revision": 24, "journal_recovery": true,
        },
        "grant_id": "fixture-retained-grant", "plan_sha256": "fixture-plan",
        "consent_sha256": "fixture-consent", "custody_sha256": "fixture-custody",
        "expires_at": "2026-12-30T12:00:00Z",
    });
    let granted = submit(
        "POST",
        "/api/v1/admin/retained-runtime-grants",
        &operator,
        Body::from(request.to_string()),
    )
    .await
    .unwrap();
    assert_eq!(granted.status(), StatusCode::CREATED);
    let bytes = to_bytes(granted.into_body(), 4096).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"grant_id":"fixture-retained-grant"})
    );
}
