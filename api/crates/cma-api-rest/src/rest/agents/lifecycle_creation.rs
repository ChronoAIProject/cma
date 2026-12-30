use std::sync::Arc;

use axum::{
    extract::{Extension, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::Capability;

use super::{require_use, AgentRoutesState};
use crate::rest::agent_lifecycle::{
    AgentLifecycleCreateOutcome, AgentLifecycleCreateReceipt, AgentLifecycleCreateRequest,
    AgentLifecycleCreateSubmission, AgentLifecycleProvisioningError,
};
use crate::rest::creation_outcomes::{
    is_covered_key,
    routes::{begin_submission, problem, verify_agent_proof},
    Algorithm, Identity, Operation, RefusalCode, ValidationRefusal,
};
use crate::rest::idempotency::{IdempotencyKey, RequestBody};
use crate::rest::BodyProblem;
use crate::{AuthenticatedCaller, DelegatedCredential};

/// Create an Agent from one inline lifecycle request.  The provisioning port
/// owns the sandbox/workspace/agent orchestration; this boundary never accepts
/// profile, worktree, pod, or runtime identifiers. An optional owned workspace
/// selects an existing context; the service verifies its creation authority.
#[utoipa::path(
    post,
    path = "/api/v1/agents",
    tag = "agents",
    params(("Idempotency-Key" = String, Header)),
    request_body = AgentLifecycleCreateRequest,
    responses(
        (status = 202, body = AgentLifecycleCreateReceipt),
        (status = 422, description = "idempotency_key_reused or invalid template inputs: task_template_field_required, task_template_field_placeholder, task_template_field_unknown, task_template_id_unknown, task_template_version_unsupported, task_template_message_mismatch or task_template_message_too_large; other invalid lifecycle requests use their existing problem codes.", body = crate::rest::ProblemDocument),
        (status = 409, description = "The creation authority or current resource state conflicts with the request.", body = crate::rest::ProblemDocument),
        (status = 429, description = "sandbox_limit_reached", body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)
    )
)]
pub(crate) async fn create_lifecycle(
    State(state): State<AgentRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    context: Option<Extension<layer2_core::resource_access::CallerContext>>,
    credential: Option<Extension<DelegatedCredential>>,
    creation: Option<Extension<Arc<dyn crate::rest::creation_outcomes::Backend>>>,
    key: IdempotencyKey,
    body: Result<RequestBody<AgentLifecycleCreateRequest>, BodyProblem>,
) -> Response {
    if let Err(problem) = require_use(&caller) {
        return problem.into_response();
    }
    let Some(provisioner) = state.lifecycle.clone() else {
        return AgentLifecycleProvisioningError::Unavailable.into_response();
    };
    // The lifecycle ledger owns the operation and its public receipt.
    let key = match key.into_required_value() {
        Ok(key) => key,
        Err(error) => return error.into_response(),
    };
    let (request, wire_digest, wire_fingerprint) = match body.and_then(|body| {
        let digest = body.creation_digest().map(str::to_owned);
        let (request, fingerprint) = body.into_parts();
        request.map(|request| (request, digest, fingerprint))
    }) {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let backend = creation.as_ref().map(|Extension(backend)| backend.as_ref());
    let new_sandbox = request.sandbox_id.is_none() && request.workspace_id.is_none();
    let covered = is_covered_key(&key);
    if covered && !caller.authorization.allows(Capability::CreateSandbox) {
        return problem(StatusCode::FORBIDDEN);
    }
    let proof = match backend.filter(|_| covered) {
        Some(backend) => {
            let Some(digest) = wire_digest.as_deref() else {
                return problem(StatusCode::BAD_REQUEST);
            };
            let identity = Identity {
                owner: &caller.subject,
                deployment: backend.deployment(),
                operation: Operation::AgentBootstrap,
                key: &key,
                algorithm: Algorithm::NyxidWire,
                wire_digest: digest,
            };
            if let Err(response) = verify_agent_proof(backend, &identity, &request).await {
                return response;
            }
            Some((backend, identity))
        }
        None => None,
    };
    let validation_error = request.validate_template().err().or_else(|| {
        (request.desktop && request.initial_message.is_none()).then(|| {
            AgentLifecycleProvisioningError::Invalid(
                "desktop creation requires initial_message".into(),
            )
        })
    });
    if let Some(error) = validation_error {
        if let Some((backend, identity)) = proof
            .as_ref()
            .filter(|(backend, _)| new_sandbox && backend.validation_settlement_enabled())
        {
            let refusal = match &error {
                AgentLifecycleProvisioningError::Template(error) => {
                    ValidationRefusal::TaskTemplate {
                        code: error.code,
                        field: error.field,
                    }
                }
                AgentLifecycleProvisioningError::Invalid(_) => {
                    ValidationRefusal::DesktopInitialMessageRequired
                }
                _ => return error.into_response(),
            };
            if let Err(status) = backend.refuse_validation(identity, refusal).await {
                return problem(status);
            }
        }
        return error.into_response();
    }
    if covered && !new_sandbox {
        return problem(StatusCode::BAD_REQUEST);
    }
    let submission = if new_sandbox {
        match begin_submission(
            backend,
            &caller,
            Operation::AgentBootstrap,
            Some(&key),
            wire_digest.as_deref(),
        )
        .await
        {
            Ok(submission) => submission,
            Err(response) => return response,
        }
    } else {
        None
    };
    let context = context.as_ref().map(|Extension(value)| value);
    let credential = credential.as_ref().map(|Extension(value)| value.value());
    let fence = submission
        .as_ref()
        .and_then(|submission| submission.fence.clone());
    let result = provisioner
        .submit_creation(
            &caller,
            context,
            credential,
            AgentLifecycleCreateSubmission {
                request,
                idempotency_key: &key,
                wire_fingerprint,
                proof: submission,
            },
        )
        .await;
    if let (Err(error), Some(backend), Some(fence)) = (&result, backend, fence) {
        let refusal = match error {
            AgentLifecycleProvisioningError::SandboxLimitReached { .. } => {
                Some(RefusalCode::SandboxLimitReached)
            }
            // These failures end admission. The proof-store CAS still requires
            // an unlinked submission, so an operation that won admission keeps authority.
            AgentLifecycleProvisioningError::Invalid(_)
            | AgentLifecycleProvisioningError::DesktopUnsupported(_)
            | AgentLifecycleProvisioningError::ImageAccessDenied
            | AgentLifecycleProvisioningError::ImageSelectionUnsupported
                if backend.terminal_settlement_enabled() =>
            {
                Some(RefusalCode::CreationFailed)
            }
            _ => None,
        };
        if let Some(code) = refusal {
            if !matches!(
                backend.refuse_direct(&caller.subject, &fence, code).await,
                Ok(true)
            ) {
                return problem(StatusCode::SERVICE_UNAVAILABLE);
            }
        }
    }
    match result {
        Ok(outcome) => creation_response(outcome),
        Err(error) => error.into_response(),
    }
}

fn creation_response(outcome: AgentLifecycleCreateOutcome) -> Response {
    match outcome {
        AgentLifecycleCreateOutcome::InFlight(receipt) => {
            (StatusCode::ACCEPTED, Json(receipt)).into_response()
        }
        AgentLifecycleCreateOutcome::IdempotencyPayloadMismatch => {
            problem(StatusCode::UNPROCESSABLE_ENTITY)
        }
        AgentLifecycleCreateOutcome::StaleFence => crate::rest::problem_response(
            StatusCode::CONFLICT,
            crate::rest::problem_document(
                StatusCode::CONFLICT,
                "stale-fence",
                "A newer operation superseded this creation authority.",
                "stale_fence",
            ),
        ),
        AgentLifecycleCreateOutcome::Terminal {
            status,
            content_type,
            body,
        } => {
            let status = StatusCode::from_u16(status);
            let content_type = HeaderValue::from_str(&content_type);
            match (status, content_type) {
                (Ok(status), Ok(content_type))
                    if (200..600).contains(&status.as_u16()) && status != StatusCode::ACCEPTED =>
                {
                    (status, [(header::CONTENT_TYPE, content_type)], body).into_response()
                }
                _ => {
                    tracing::warn!("Invalid stored Agent creation response metadata");
                    AgentLifecycleProvisioningError::Unavailable.into_response()
                }
            }
        }
    }
}

impl IntoResponse for AgentLifecycleProvisioningError {
    fn into_response(self) -> Response {
        let (status, slug, code, detail) = match &self {
            Self::AdmissionPaused => return crate::rest::admission_problem::paused(),
            Self::CreditRestricted => {
                return crate::rest::instances_problem::HierarchyProblem::CreditRestricted
                    .into_response()
            }
            Self::HomeCapacity => return crate::rest::admission_problem::home_capacity(),
            Self::Template(error) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "task-template-invalid",
                error.code,
                self.to_string(),
            ),
            Self::SandboxLimitReached {
                limit,
                live,
                quota_usage,
            } => {
                let status = StatusCode::TOO_MANY_REQUESTS;
                let mut body = crate::rest::problem_document(
                    status,
                    "resource-limit-reached",
                    "The owner has reached the live resource limit.",
                    "sandbox_limit_reached",
                );
                body["limit"] = (*limit).into();
                body["live"] = (*live).into();
                if let Some(usage) = quota_usage {
                    body["quota_usage"] = crate::rest::sandbox_capacity::quota_usage_json(*usage);
                }
                return crate::rest::problem_response(status, body);
            }
            Self::DesktopUnsupported(_) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "agent-manager-desktop-unsupported",
                "desktop_unsupported",
                self.to_string(),
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent-manager-unavailable",
                "temporarily_unavailable",
                self.to_string(),
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "agent-manager-forbidden",
                "permission_denied",
                self.to_string(),
            ),
            Self::SignInRequired => (
                StatusCode::UNAUTHORIZED,
                "agent-manager-sign-in-required",
                "not_authenticated",
                self.to_string(),
            ),
            Self::ImageAccessDenied => (
                StatusCode::FORBIDDEN,
                "agent-manager-image-access-denied",
                "permission_denied",
                self.to_string(),
            ),
            Self::ImageSelectionUnsupported => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "agent-manager-image-selection-unsupported",
                "image_selection_unsupported",
                self.to_string(),
            ),
            Self::Invalid(_) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "agent-manager-invalid-request",
                "invalid_request",
                self.to_string(),
            ),
            Self::ConnectionRequired { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "agent-manager-connection-required",
                "connection_required",
                self.to_string(),
            ),
            Self::RepositoryAccessRequired { .. } => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent-manager-repository-verification-unavailable",
                "repository_verification_unavailable",
                self.to_string(),
            ),
            Self::Conflict(_) | Self::ParentReadinessTimedOut { .. } => (
                StatusCode::CONFLICT,
                "agent-manager-conflict",
                "agent_busy",
                self.to_string(),
            ),
        };
        let mut body = crate::rest::problem_document(status, slug, &detail, code);
        if let Self::Template(error) = &self {
            if let Some(field) = error.field {
                body["field"] = serde_json::json!(field);
            }
        }
        if let Self::ConnectionRequired {
            services,
            connection_target,
        } = self
        {
            if let Some(object) = body.as_object_mut() {
                object.insert(
                    "services".into(),
                    serde_json::to_value(services).expect("service identifiers are JSON values"),
                );
                object.insert("connection_target".into(), connection_target);
            }
        }
        crate::rest::problem_response(status, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, http::Method};
    use layer2_core::{resource_access::CallerContext, Caller};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use tower::ServiceExt;

    use crate::rest::{
        agent_lifecycle::AgentLifecycleProvisioner,
        agents_tests::{fixture, request},
    };

    #[tokio::test]
    async fn restricted_lifecycle_creation_returns_the_shared_payment_problem() {
        let response = AgentLifecycleProvisioningError::CreditRestricted.into_response();
        assert_eq!(response.status(), StatusCode::PAYMENT_REQUIRED);
        let body = to_bytes(response.into_body(), 65_536).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["code"], "insufficient_credits");
    }

    struct RecordedCreation(AgentLifecycleCreateOutcome);

    #[async_trait::async_trait]
    impl AgentLifecycleProvisioner for RecordedCreation {
        async fn submit_creation(
            &self,
            caller: &Caller,
            _: Option<&CallerContext>,
            _: Option<&str>,
            submission: AgentLifecycleCreateSubmission<'_>,
        ) -> Result<AgentLifecycleCreateOutcome, AgentLifecycleProvisioningError> {
            assert_eq!(caller.subject.as_str(), "owner-a");
            assert_eq!(submission.idempotency_key, "same-intent");
            assert_eq!(
                submission.request.workspace_id.as_deref(),
                Some("ws-context")
            );
            assert!(submission.proof.is_none());
            let original = json!({ "name": submission.request.name, "workspace_id": "ws-context" });
            let fingerprint: [u8; 32] = Sha256::digest(original.to_string()).into();
            assert_eq!(submission.wire_fingerprint, fingerprint);
            if submission.request.name != "Original" {
                return Ok(AgentLifecycleCreateOutcome::IdempotencyPayloadMismatch);
            }
            Ok(self.0.clone())
        }

        async fn create(
            &self,
            _: &Caller,
            _: Option<&CallerContext>,
            _: Option<&str>,
            _: AgentLifecycleCreateRequest,
            _: &str,
        ) -> Result<AgentLifecycleCreateReceipt, AgentLifecycleProvisioningError> {
            panic!("route must use submit_creation")
        }
    }

    #[tokio::test]
    async fn c1b_public_create_preserves_terminal_status_and_body() {
        let fixture = fixture().await;
        let router = |outcome| {
            super::super::agent_router(
                fixture
                    .state
                    .clone()
                    .with_lifecycle(Arc::new(RecordedCreation(outcome))),
            )
        };
        let submit = |name| {
            request(
                Method::POST,
                "/api/v1/agents",
                "owner-a",
                Some("same-intent"),
                Some(json!({ "name": name, "workspace_id": "ws-context" })),
            )
        };
        let pending = router(AgentLifecycleCreateOutcome::InFlight(
            AgentLifecycleCreateReceipt {
                id: "original-operation".into(),
                status: "provisioning".into(),
            },
        ))
        .oneshot(submit("Original"))
        .await
        .unwrap();
        assert_eq!(pending.status(), StatusCode::ACCEPTED);
        let pending: serde_json::Value =
            serde_json::from_slice(&to_bytes(pending.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(
            pending,
            json!({"id": "original-operation", "status": "provisioning"})
        );

        for (status, content_type, body) in [
            (
                StatusCode::CREATED,
                "application/json",
                &b"{ \"status\": \"ready\", \"id\": \"original-operation\" }\n"[..],
            ),
            (
                StatusCode::CONFLICT,
                "application/problem+json",
                &b"{\"detail\": \"recorded failure\", \"code\": \"original_code\"}\n"[..],
            ),
        ] {
            let router = router(AgentLifecycleCreateOutcome::Terminal {
                status: status.as_u16(),
                content_type: content_type.into(),
                body: body.to_vec(),
            });
            for _ in 0..2 {
                let replay = router.clone().oneshot(submit("Original")).await.unwrap();
                assert_eq!(replay.status(), status);
                assert_eq!(replay.headers()[header::CONTENT_TYPE], content_type);
                assert_eq!(to_bytes(replay.into_body(), 4096).await.unwrap(), body);
            }
            let changed = router.oneshot(submit("Changed")).await.unwrap();
            assert_eq!(changed.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let changed: serde_json::Value =
                serde_json::from_slice(&to_bytes(changed.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(changed["code"], "idempotency_key_reused");
        }
    }
}
