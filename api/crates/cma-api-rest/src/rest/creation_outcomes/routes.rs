use std::{sync::Arc, time::Duration};

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Extension, Json, Router,
};
use layer2_core::{sandbox::store::CreationFence, Caller};

use super::*;
use crate::rest::AgentLifecycleCreateRequest;

#[derive(Clone)]
pub struct AuthorizedLookup(pub SubjectId);

pub type Submission = crate::creation_key::CreationSubmission<CreationFence>;

pub type Begin = crate::creation_key::CreationBegin<CreationFence>;

#[async_trait::async_trait]
pub trait Backend: Send + Sync {
    fn deployment(&self) -> &str;

    fn terminal_settlement_enabled(&self) -> bool;

    fn validation_settlement_enabled(&self) -> bool;

    async fn refuse_validation(
        &self,
        identity: &Identity<'_>,
        refusal: ValidationRefusal,
    ) -> Result<(), StatusCode>;

    async fn lookup(
        &self,
        identity: &Identity<'_>,
        query: &LookupRequest,
    ) -> Result<Outcome, StatusCode>;

    async fn begin(&self, identity: &Identity<'_>) -> Result<Begin, StatusCode>;

    /// This read may classify a mismatch only for a key already admitted by
    /// this owner and route, after verifying its original stored wire proof.
    // formal: no decision — The default backend records no admitted payload mismatch.
    async fn admitted_bootstrap_key_has_different_payload(
        &self,
        _identity: &Identity<'_>,
        _request: &AgentLifecycleCreateRequest,
    ) -> Result<bool, StatusCode> {
        Ok(false)
    }

    async fn refuse_direct(
        &self,
        owner: &SubjectId,
        fence: &CreationFence,
        code: RefusalCode,
    ) -> Result<bool, StatusCode>;
}

// formal: no decision — Mount one fixed lookup route with its fixed body limit.
pub fn router(backend: Arc<dyn Backend>) -> Router {
    Router::new()
        .route(LOOKUP_PATH, post(lookup))
        .layer(DefaultBodyLimit::max(MAX_LOOKUP_BYTES))
        .with_state(backend)
}

#[utoipa::path(
    post,
    path = "/api/v1/sandbox-creation-outcomes/lookup",
    tag = "sandboxes",
    operation_id = "lookupSandboxCreationOutcome",
    request_body = LookupRequest,
    responses(
        (status = 200, body = LookupResponse),
        (status = 400, body = crate::rest::ProblemDocument),
        (status = 401, body = crate::rest::ProblemDocument),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 429, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)
    )
)]
// formal: core — Check lookup authority before decoding, bound the encoded reply, and preserve the completed outcome through the clock. | creation_key::creation_lookup_deadline
pub(in crate::rest) async fn lookup(
    State(backend): State<Arc<dyn Backend>>,
    authority: Option<Extension<AuthorizedLookup>>,
    request: Result<Json<LookupRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    use crate::creation_key::{
        creation_lookup_body_fits, creation_lookup_deadline, creation_lookup_intake,
        CreationLookupRefusal,
    };

    let timed = tokio::time::timeout(Duration::from_secs(2), async {
        let (Extension(AuthorizedLookup(owner)), Json(query)) =
            creation_lookup_intake(authority, request).map_err(|refusal| match refusal {
                CreationLookupRefusal::Unauthenticated => StatusCode::UNAUTHORIZED,
                CreationLookupRefusal::Malformed => StatusCode::BAD_REQUEST,
            })?;
        let identity = query
            .identity(&owner, backend.deployment())
            .map_err(identity_status)?;
        identity.period().map_err(identity_status)?;
        let result = backend.lookup(&identity, &query).await?;
        let response = LookupResponse {
            version: 1,
            deployment: identity.deployment.to_owned(),
            operation: identity.operation,
            identity_digest: identity.digest(),
            result,
        };
        let encoded = serde_json::to_vec(&response).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if !creation_lookup_body_fits(&encoded) {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Ok(([(header::CONTENT_TYPE, "application/json")], encoded).into_response())
    })
    .await;
    let mut response = match creation_lookup_deadline(timed, StatusCode::SERVICE_UNAVAILABLE) {
        Ok(response) => response,
        Err(status) => problem(status),
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

// formal: core — Project the proved creation identity refusal through HTTP status construction. | creation_key::creation_identity_http_status
pub(in crate::rest) fn identity_status(error: IdentityError) -> StatusCode {
    StatusCode::from_u16(crate::creation_key::creation_identity_http_status(error))
        .expect("known creation identity refusal status")
}

// formal: core — Inspect the original admitted payload only when the period contract selects that lookup. | creation_key::bootstrap_proof_action
pub(in crate::rest) async fn verify_agent_proof(
    backend: &dyn Backend,
    identity: &Identity<'_>,
    request: &AgentLifecycleCreateRequest,
) -> Result<(), Response> {
    use crate::creation_key::{bootstrap_proof_action, bootstrap_proof_status, BootstrapProofAction};

    match bootstrap_proof_action(identity.period()) {
        BootstrapProofAction::Continue => Ok(()),
        BootstrapProofAction::CheckAdmittedPayload => {
            let mismatch = backend
                .admitted_bootstrap_key_has_different_payload(identity, request)
                .await
                .map_err(problem)?;
            let status = StatusCode::from_u16(bootstrap_proof_status(mismatch))
                .expect("known bootstrap proof refusal status");
            Err(problem(status))
        }
        BootstrapProofAction::RejectInvalid => Err(problem(identity_status(IdentityError::Invalid))),
    }
}

// formal: core — Render the proved creation problem metadata with the original HTTP status. | creation_key::creation_problem_metadata
pub fn problem(status: StatusCode) -> Response {
    let (code, text) = crate::creation_key::creation_problem_metadata(status.as_u16());
    crate::rest::problem_response(
        status,
        crate::rest::problem_document(status, code, text, code),
    )
}

// formal: core — Carry the original deployment, digest and selected receipt through the creation backend. | creation_key::creation_submission_fields
pub(in crate::rest) async fn begin_submission(
    backend: Option<&dyn Backend>,
    caller: &Caller,
    operation: Operation,
    key: Option<&str>,
    digest: Option<&str>,
) -> Result<Option<Submission>, Response> {
    use crate::creation_key::{
        creation_submission_inputs, creation_submission_receipt, CreationSubmissionReceipt,
    };

    let Some((backend, key, digest)) =
        creation_submission_inputs(backend, key, digest)
            .map_err(|()| problem(StatusCode::BAD_REQUEST))?
    else {
        return Ok(None);
    };
    let versioned = is_covered_key(key);
    let (fence, replay_operation_id) = if versioned {
        let identity = Identity {
            owner: &caller.subject,
            deployment: backend.deployment(),
            operation,
            key,
            algorithm: Algorithm::NyxidWire,
            wire_digest: digest,
        };
        identity
            .period()
            .map_err(|error| problem(identity_status(error)))?;
        let receipt = backend.begin(&identity).await.map_err(problem)?;
        match creation_submission_receipt(operation.path(), receipt) {
            CreationSubmissionReceipt::Acquired(fence) => (Some(fence), None),
            // The lifecycle service reauthorizes the linked resource and
            // checks the caller's canonical payload before returning its receipt.
            CreationSubmissionReceipt::LinkedAgent(id) => (None, Some(id)),
            CreationSubmissionReceipt::CachedSandbox(bytes) => {
                return Err(crate::rest::idempotency::decode_response(&bytes)
                    .unwrap_or_else(|_| problem(StatusCode::SERVICE_UNAVAILABLE)));
            }
            CreationSubmissionReceipt::Conflict => {
                return Err(problem(StatusCode::CONFLICT));
            }
        }
    } else {
        (None, None)
    };
    Ok(Some(crate::creation_key::creation_submission_fields(
        backend.deployment().to_owned(),
        digest.to_owned(),
        fence,
        replay_operation_id,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, http::Method};
    use layer2_core::{resource_access::CallerContext, Authorization, Capability};
    use serde_json::json;
    use tower::ServiceExt;

    struct LinkedBootstrap {
        deployment: String,
        admitted_key: String,
    }

    #[async_trait::async_trait]
    impl Backend for LinkedBootstrap {
        fn deployment(&self) -> &str {
            &self.deployment
        }

        fn terminal_settlement_enabled(&self) -> bool {
            true
        }

        fn validation_settlement_enabled(&self) -> bool {
            true
        }

        async fn refuse_validation(
            &self,
            _: &Identity<'_>,
            _: ValidationRefusal,
        ) -> Result<(), StatusCode> {
            unreachable!("test only reads linked submissions")
        }

        async fn lookup(&self, _: &Identity<'_>, _: &LookupRequest) -> Result<Outcome, StatusCode> {
            unreachable!("test only reads linked submissions")
        }

        async fn begin(&self, identity: &Identity<'_>) -> Result<Begin, StatusCode> {
            assert_eq!(identity.owner.as_str(), "owner");
            assert_eq!(identity.operation, Operation::AgentBootstrap);
            Ok(Begin::Existing {
                operation_id: Some("linked-operation".into()),
                cached_response: Some(b"outer cache cannot authorize this replay".to_vec()),
            })
        }

        async fn admitted_bootstrap_key_has_different_payload(
            &self,
            identity: &Identity<'_>,
            request: &AgentLifecycleCreateRequest,
        ) -> Result<bool, StatusCode> {
            Ok(identity.owner.as_str() == "owner"
                && identity.operation == Operation::AgentBootstrap
                && identity.deployment == self.deployment
                && identity.key == self.admitted_key
                && request.name != "Original")
        }

        async fn refuse_direct(
            &self,
            _: &SubjectId,
            _: &CreationFence,
            _: RefusalCode,
        ) -> Result<bool, StatusCode> {
            unreachable!("test only reads linked submissions")
        }
    }

    fn linked_bootstrap(digest: &str) -> LinkedBootstrap {
        let deployment = "a".repeat(64);
        let epoch = "1".repeat(32);
        let day = "20000";
        let nonce = "2".repeat(32);
        let binding = hash_fields(&[
            "cma-creation-key-v1",
            &epoch,
            day,
            &nonce,
            "owner",
            &deployment,
            "POST",
            Operation::AgentBootstrap.path(),
            digest,
        ]);
        LinkedBootstrap {
            deployment,
            admitted_key: format!("cma1.{epoch}.{day}.{nonce}.{binding}"),
        }
    }

    #[tokio::test]
    async fn covered_agent_replay_carries_the_verified_link_to_the_service() {
        let owner = Caller::new(SubjectId::new("owner"), Authorization::new([]));
        let digest = wire_digest(br#"{"name":"Original"}"#);
        let backend = linked_bootstrap(&digest);
        let key = &backend.admitted_key;
        let operation = Operation::AgentBootstrap;

        let submission =
            begin_submission(Some(&backend), &owner, operation, Some(key), Some(&digest))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(submission.wire_digest, digest);
        assert_eq!(submission.deployment, backend.deployment());
        assert!(submission.fence.is_none());
        assert_eq!(
            submission.replay_operation_id.as_deref(),
            Some("linked-operation")
        );

        let other = Caller::new(SubjectId::new("other-owner"), Authorization::new([]));
        let replay =
            begin_submission(Some(&backend), &other, operation, Some(key), Some(&digest)).await;
        assert!(matches!(replay, Err(response) if response.status() == StatusCode::CONFLICT));
    }

    #[tokio::test]
    async fn lookup_refuses_absent_authority_before_the_decoder_error() {
        let app = router(Arc::new(linked_bootstrap("fixture-digest")));
        for (has_authority, expected_status, expected_code) in [
            (false, StatusCode::UNAUTHORIZED, "not_authenticated"),
            (true, StatusCode::BAD_REQUEST, "invalid_creation_identity"),
        ] {
            let mut request = axum::http::Request::builder()
                .method(Method::POST)
                .uri(LOOKUP_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::from("{"))
                .unwrap();
            if has_authority {
                request
                    .extensions_mut()
                    .insert(AuthorizedLookup(SubjectId::new("owner")));
            }
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected_status);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "private, no-store");
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["status"], expected_status.as_u16());
            assert_eq!(body["code"], expected_code);
        }
    }

    struct NoProvision;

    #[async_trait::async_trait]
    impl crate::rest::AgentLifecycleProvisioner for NoProvision {
        async fn create(
            &self,
            _: &Caller,
            _: Option<&CallerContext>,
            _: Option<&str>,
            _: AgentLifecycleCreateRequest,
            _: &str,
        ) -> Result<
            crate::rest::AgentLifecycleCreateReceipt,
            crate::rest::AgentLifecycleProvisioningError,
        > {
            panic!("a mismatched proof must not reach provisioning")
        }
    }

    #[tokio::test]
    async fn covered_create_distinguishes_owner_mismatch_from_foreign_or_unknown_proof() {
        let backend = linked_bootstrap(&wire_digest(br#"{"name":"Original"}"#));
        let key = backend.admitted_key.clone();
        let unknown = linked_bootstrap(&wire_digest(br#"{"name":"Unknown"}"#)).admitted_key;
        let backend: Arc<dyn Backend> = Arc::new(backend);
        let fixture = crate::rest::agents_tests::fixture().await;
        let app = crate::rest::agent_router(fixture.state.with_lifecycle(Arc::new(NoProvision)))
            .layer(Extension(backend));
        for (owner, key, status, code) in [
            (
                "owner",
                &key,
                StatusCode::UNPROCESSABLE_ENTITY,
                "idempotency_key_reused",
            ),
            (
                "other-owner",
                &key,
                StatusCode::CONFLICT,
                "creation_identity_conflict",
            ),
            (
                "owner",
                &unknown,
                StatusCode::CONFLICT,
                "creation_identity_conflict",
            ),
        ] {
            let mut request = crate::rest::agents_tests::request(
                Method::POST,
                Operation::AgentBootstrap.path(),
                owner,
                Some(key),
                Some(json!({"name": "Changed"})),
            );
            request.extensions_mut().insert(Authorization::new([
                Capability::UseOwnSandboxes,
                Capability::CreateSandbox,
            ]));
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status);
            let body: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(body["code"], code);
            assert!(body.get("operation_id").is_none());
            assert!(body.get("id").is_none());
        }
    }
}
