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

#[derive(Clone)]
pub struct Submission {
    pub deployment: String,
    pub wire_digest: String,
    pub fence: Option<CreationFence>,
    pub replay_operation_id: Option<String>,
}

pub enum Begin {
    Acquired(CreationFence),
    Existing {
        operation_id: Option<String>,
        cached_response: Option<Vec<u8>>,
    },
    Closed,
}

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
pub(in crate::rest) async fn lookup(
    State(backend): State<Arc<dyn Backend>>,
    authority: Option<Extension<AuthorizedLookup>>,
    request: Result<Json<LookupRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let mut response = match tokio::time::timeout(Duration::from_secs(2), async {
        let Extension(AuthorizedLookup(owner)) = authority.ok_or(StatusCode::UNAUTHORIZED)?;
        let Json(query) = request.map_err(|_| StatusCode::BAD_REQUEST)?;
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
        if encoded.len() > MAX_LOOKUP_BYTES {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Ok(([(header::CONTENT_TYPE, "application/json")], encoded).into_response())
    })
    .await
    {
        Ok(Ok(response)) => response,
        Ok(Err(status)) => problem(status),
        Err(_) => problem(StatusCode::SERVICE_UNAVAILABLE),
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

pub(in crate::rest) fn identity_status(error: IdentityError) -> StatusCode {
    match error {
        IdentityError::Invalid => StatusCode::BAD_REQUEST,
        IdentityError::Mismatch => StatusCode::CONFLICT,
    }
}

pub(in crate::rest) async fn verify_agent_proof(
    backend: &dyn Backend,
    identity: &Identity<'_>,
    request: &AgentLifecycleCreateRequest,
) -> Result<(), Response> {
    match identity.period() {
        Ok(_) => {
            // A covered bootstrap otherwise reserves a key before the lifecycle
            // ledger can validate the name. Only an admitted operation may replay.
            use crate::rest::{AgentLifecycleProvisioningError, AgentLifecycleTitleMode};
            if request.title_mode == Some(AgentLifecycleTitleMode::Automatic) {
                return Ok(());
            }
            let Some(reason) = layer2_core::sandbox::AgentTitle::creation_name_error(&request.name)
            else {
                return Ok(());
            };
            let query = LookupRequest {
                version: 1,
                deployment: identity.deployment.into(),
                method: "POST".into(),
                path: identity.operation.path().into(),
                idempotency_key: identity.key.into(),
                fingerprint: RequestFingerprint {
                    algorithm: identity.algorithm,
                    digest: identity.wire_digest.into(),
                },
                claim_id: None,
                operation_id: None,
            };
            match backend.lookup(identity, &query).await.map_err(problem)? {
                Outcome::Created { operation_id: Some(_), .. }
                | Outcome::Refused { operation_id: Some(_), .. }
                | Outcome::InProgress { operation_id: Some(_) }
                // A previous writer may have failed the operation before
                // settling its proof. Begin still requires the linked ID.
                | Outcome::Unknown { reason: UnknownReason::RecoveryRequired } => Ok(()),
                _ => Err(AgentLifecycleProvisioningError::Invalid(reason.into()).into_response()),
            }
        }
        Err(IdentityError::Mismatch) => {
            let mismatch = backend
                .admitted_bootstrap_key_has_different_payload(identity, request)
                .await
                .map_err(problem)?;
            Err(problem(if mismatch {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::CONFLICT
            }))
        }
        Err(error) => Err(problem(identity_status(error))),
    }
}

pub fn problem(status: StatusCode) -> Response {
    let (code, text) = match status {
        StatusCode::BAD_REQUEST => (
            "invalid_creation_identity",
            "The creation identity is invalid.",
        ),
        StatusCode::UNAUTHORIZED => (
            "not_authenticated",
            "A verified owner identity is required.",
        ),
        StatusCode::FORBIDDEN => (
            "permission_denied",
            "This caller cannot inspect creation evidence.",
        ),
        StatusCode::CONFLICT => (
            "creation_identity_conflict",
            "This creation identity cannot be used.",
        ),
        StatusCode::UNPROCESSABLE_ENTITY => (
            "idempotency_key_reused",
            "The idempotency key was already used for a different creation request.",
        ),
        _ => (
            "creation_outcome_unavailable",
            "Creation evidence is temporarily unavailable.",
        ),
    };
    crate::rest::problem_response(
        status,
        crate::rest::problem_document(status, code, text, code),
    )
}

pub(in crate::rest) async fn begin_submission(
    backend: Option<&dyn Backend>,
    caller: &Caller,
    operation: Operation,
    key: Option<&str>,
    digest: Option<&str>,
) -> Result<Option<Submission>, Response> {
    let Some(backend) = backend else {
        return Ok(None);
    };
    let Some(key) = key else { return Ok(None) };
    let Some(digest) = digest else {
        return Err(problem(StatusCode::BAD_REQUEST));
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
        match backend.begin(&identity).await.map_err(problem)? {
            Begin::Acquired(fence) => (Some(fence), None),
            // The lifecycle service reauthorizes the linked resource and
            // checks the caller's canonical payload before returning its receipt.
            Begin::Existing {
                operation_id: Some(id),
                ..
            } if operation == Operation::AgentBootstrap => (None, Some(id)),
            Begin::Existing {
                cached_response: Some(bytes),
                ..
            } if operation == Operation::Sandbox => {
                return Err(crate::rest::idempotency::decode_response(&bytes)
                    .unwrap_or_else(|_| problem(StatusCode::SERVICE_UNAVAILABLE)));
            }
            Begin::Existing { .. } | Begin::Closed => {
                return Err(problem(StatusCode::CONFLICT));
            }
        }
    } else {
        (None, None)
    };
    Ok(Some(Submission {
        deployment: backend.deployment().to_owned(),
        wire_digest: digest.to_owned(),
        fence,
        replay_operation_id,
    }))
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
