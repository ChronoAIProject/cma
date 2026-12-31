//! Exact service authentication for Gateway authority checks and runtime policy reads.
use super::{
    bearer,
    http_projection::{HttpProjection, IdentityMarker, Refusal},
    identity,
    permissions::PermissionEvidence,
    AuthMode, AuthState,
};
use crate::rules::{
    runtime_reader_audience_matches, runtime_reader_subject_matches, worker_claim_subject,
    worker_compact_payload, worker_dispatch, worker_ingress, worker_provider_action,
    worker_provider_binding, worker_provider_response, worker_target, worker_token_within_budget,
    WorkerAudience, WorkerClaims, WorkerDispatch, WorkerIngress, WorkerProviderAction,
    WorkerProviderError, WorkerRequest, WorkerTarget, WorkerVerification,
};
use axum::{
    extract::Request,
    http::{header, StatusCode},
    middleware::Next,
    response::Response,
};
use base64::Engine as _;
use layer2_core::{Capability, SubjectId};
use serde_json::Value;
use std::time::Duration;

pub(super) mod audit_writer;

// formal: core — Supply the classifier, audit and runtime reader paths to the exact route matcher. | rules::worker_route_matches
pub fn matches_path(http: &dyn HttpProjection, path: &str) -> bool {
    let routes = http.routes();
    crate::rules::worker_route_matches(
        path,
        routes.worker_classifier,
        cma_service_auth::request_audit::PATH,
        routes.runtime_projection,
    )
}

#[derive(Clone)]
pub struct VerifiedAuditWriter(pub(crate) SubjectId);

impl VerifiedAuditWriter {
    pub fn subject(&self) -> &SubjectId {
        &self.0
    }
}

// Applies worker_ingress before parsing, worker_target before provider IO, and account standing before inserting any marker.
// formal: core — Run the selected provider verification under the original timeout and apply the exact identity or refusal. | rules::worker_dispatch
pub(super) async fn attach(auth: &AuthState, mut request: Request, next: Next) -> Response {
    use crate::request_observation::{Consumer, Resolution};
    let mut observation = Resolution::start(&request, "worker");
    let headers = request.headers();
    let projection = match worker_ingress(&WorkerRequest {
        path: request.uri().path(),
        runtime_path: auth.http_projection.routes().runtime_projection,
        method: request.method().as_str(),
        has_query: request.uri().query().is_some(),
        has_cookie: headers.contains_key(header::COOKIE),
        has_resource_proof: headers.contains_key(super::resource_request::HEADER),
        has_proxy_proof: headers.contains_key(super::nyxid_proxy::HEADER),
    }) {
        WorkerIngress::RuntimeRead => true,
        WorkerIngress::GatewayWrite => false,
        WorkerIngress::RefuseRuntimeRead => {
            return observation.rejected(rejected(auth.http_projection, true));
        }
        WorkerIngress::RefuseGatewayWrite => {
            return observation.rejected(rejected(auth.http_projection, false));
        }
    };
    let Some(token) = bearer::bearer_token(request.headers()) else {
        return observation.rejected(rejected(auth.http_projection, projection));
    };
    let Some(subject) = service_subject(&token) else {
        return observation.rejected(rejected(auth.http_projection, projection));
    };
    let target = worker_target(
        projection,
        request.uri().path(),
        cma_service_auth::request_audit::PATH,
    );
    let verified = async {
        match target {
            WorkerTarget::RuntimeRead => verify_projection(auth, &token, &subject).await,
            WorkerTarget::AuditWrite => verify(auth, &token, &subject, true).await,
            WorkerTarget::Gateway => verify(auth, &token, &subject, false).await,
        }
    };
    match worker_dispatch(
        target,
        tokio::time::timeout(Duration::from_secs(2), verified).await,
    ) {
        WorkerDispatch::Verified(subject, target) => {
            if let Some(response) = auth
                .account_gate(
                    request.method().as_str(),
                    request.uri().path(),
                    &subject,
                    false,
                )
                .await
            {
                return observation.rejected(response);
            }
            observation.finish("resolved", Consumer::Internal);
            drop(observation);
            auth.http_projection.attach(
                request.extensions_mut(),
                IdentityMarker::Subject(subject.clone()),
            );
            match target {
                WorkerTarget::RuntimeRead => auth.http_projection.attach(
                    request.extensions_mut(),
                    IdentityMarker::RuntimeSwitchReader,
                ),
                WorkerTarget::AuditWrite => {
                    request
                        .extensions_mut()
                        .insert(VerifiedAuditWriter(subject));
                }
                WorkerTarget::Gateway => auth.http_projection.attach(
                    request.extensions_mut(),
                    IdentityMarker::GatewayService(subject),
                ),
            }
            next.run(request).await
        }
        WorkerDispatch::Forbidden(code) => {
            observation.rejected(auth.http_projection.refusal(Refusal::Worker(
                StatusCode::FORBIDDEN,
                code,
                "Current Gateway machine service authority is required.",
            )))
        }
        WorkerDispatch::Unavailable(code) => {
            observation.finish("unavailable", Consumer::Unknown);
            auth.http_projection.refusal(Refusal::Worker(
                StatusCode::SERVICE_UNAVAILABLE,
                code,
                "Gateway machine service authority is temporarily unavailable.",
            ))
        }
    }
}

// formal: core — Project the proved route-specific code through the existing HTTP refusal. | rules::worker_auth_required_code
fn rejected(http: &dyn HttpProjection, projection: bool) -> Response {
    http.refusal(Refusal::Worker(
        StatusCode::UNAUTHORIZED,
        crate::rules::worker_auth_required_code(projection),
        "Gateway machine service authentication is required.",
    ))
}

// The audit path also applies audit_writer::has_required_grant to the original provider names.
// formal: core — Obtain provider evidence and apply the exact requirement for both machine capabilities. | rules::worker_permissions_allow
async fn verify(
    auth: &AuthState,
    token: &str,
    subject: &str,
    audit: bool,
) -> Result<Option<SubjectId>, ()> {
    let Some((subject, names)) = verified_permissions(auth, token, subject).await? else {
        return Ok(None);
    };
    let required_grant = audit_writer::required_audit_grant(audit);
    let audit_write = audit_writer::has_required_grant(&names, required_grant);
    let grants = crate::permissions::capabilities_from_permissions(names);
    Ok(crate::rules::worker_permissions_allow(
        audit,
        audit_write,
        grants.allows(Capability::ManageProviderBindings),
        grants.allows(Capability::ManageGatewayRecords),
    )
    .then_some(subject))
}

pub(super) struct RuntimeSwitchReaderBinding {
    pub(super) subject: SubjectId,
    pub(super) audience: String,
}

impl AuthState {
    /// Restrict runtime policy reads to the explicitly assigned Gateway service.
    pub fn with_runtime_switch_reader(
        mut self: std::sync::Arc<Self>,
        subject: SubjectId,
        audience: String,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::get_mut(&mut self)
            .expect("configure the runtime switch reader before sharing auth")
            .runtime_switch_reader = Some(RuntimeSwitchReaderBinding { subject, audience });
        self
    }
}

// Also applies rules::runtime_reader_subject_matches and audit_writer::has_required_grant.
// formal: core — Check the bound subject and projected audience before provider verification, then apply the exact read grant. | rules::runtime_reader_audience_matches
async fn verify_projection(
    auth: &AuthState,
    token: &str,
    subject: &str,
) -> Result<Option<SubjectId>, ()> {
    let Some(binding) = &auth.runtime_switch_reader else {
        return Ok(None);
    };
    if !runtime_reader_subject_matches(binding.subject.as_str(), subject)
        || !service_claims(token).is_some_and(|claims| audience_matches(&claims, &binding.audience))
    {
        return Ok(None);
    }
    let Some((subject, names)) = verified_permissions(auth, token, subject).await? else {
        return Ok(None);
    };
    Ok(audit_writer::has_required_grant(
        &names,
        Some(auth.http_projection.routes().runtime_read_permission),
    )
    .then_some(subject))
}

// formal: core — Project the actual Serde audience members and apply the exact audience decision. | rules::runtime_reader_audience_matches
fn audience_matches(claims: &Value, expected: &str) -> bool {
    match claims.get("aud") {
        Some(Value::String(aud)) => {
            runtime_reader_audience_matches(WorkerAudience::Text(aud), expected)
        }
        Some(Value::Array(aud)) => {
            let members = aud.iter().map(Value::as_str).collect::<Vec<_>>();
            runtime_reader_audience_matches(WorkerAudience::List(&members), expected)
        }
        _ => runtime_reader_audience_matches(WorkerAudience::Missing, expected),
    }
}

// Applies the provider result and exact access-token subject binding before using active permission evidence.
// formal: core — Run discovery and verification only as selected by the provider readiness rule. | rules::worker_provider_action
async fn verified_permissions(
    auth: &AuthState,
    token: &str,
    subject: &str,
) -> Result<Option<(SubjectId, Vec<String>)>, ()> {
    let provider = matches!(auth.mode, AuthMode::Provider { .. });
    if !matches!(
        worker_provider_action(provider, None),
        WorkerProviderAction::Discover
    ) {
        return Err(());
    }
    let metadata = auth.metadata().await.map_err(|_| ())?;
    // Userinfo alone cannot establish that the exact service JWT was verified.
    if !matches!(
        worker_provider_action(provider, Some(metadata.introspection_endpoint.as_deref())),
        WorkerProviderAction::Verify
    ) {
        return Err(());
    }
    let received = identity::verify_subject(auth, &metadata, token)
        .await
        .map_err(|error| match error {
            super::verification_error::ProviderVerificationError::Rejected(_) => {
                WorkerProviderError::Rejected
            }
            _ => WorkerProviderError::Unavailable,
        });
    let verified = match worker_provider_response(received) {
        WorkerVerification::Verified(verified) => verified,
        WorkerVerification::Forbidden => return Ok(None),
        WorkerVerification::Unavailable => return Err(()),
    };
    if !worker_provider_binding(subject, verified.subject.as_str(), verified.api_expires_at) {
        return Ok(None);
    }
    let PermissionEvidence::Active(names) = verified.permissions else {
        return Ok(None);
    };
    Ok(Some((verified.subject, names)))
}

/// This only refuses unsuitable shapes. The exact original bearer must then
/// pass current provider userinfo AND introspection, binding its signed subject,
/// access-token type, expiry and permissions before the marker is installed.
// Also applies the token byte budget and the ambient restriction before decoding.
// formal: core — Split the input on its ASCII separators and decode the selected Base64url payload with Serde. | rules::worker_compact_payload
fn service_claims(token: &str) -> Option<Value> {
    if !worker_token_within_budget(token.as_bytes()) || !bearer::permits_ambient_auth(token) {
        return None;
    }
    let parts: Vec<_> = token.split('.').collect();
    let payload = worker_compact_payload(&parts)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    Some(claims)
}

// formal: core — Project the actual Serde claim properties and return the selected subject. | rules::worker_claim_subject
fn service_subject(token: &str) -> Option<String> {
    let claims = service_claims(token)?;
    let restricted_claims = [
        "act",
        "cnf",
        "resources",
        "resource",
        "api_key_id",
        "allowed_service_ids",
        "allowed_node_ids",
        "allow_all_services",
        "allow_all_nodes",
        "assistant_forward",
    ]
    .map(|field| claims.get(field).is_some_and(|value| !value.is_null()));
    worker_claim_subject(&WorkerClaims {
        service: claims.get("sa").and_then(Value::as_bool),
        token_type: claims.get("token_type").and_then(Value::as_str),
        delegation: claims
            .get("delegated")
            .filter(|value| !value.is_null())
            .map(Value::as_bool),
        restricted_claims: &restricted_claims,
        subject: claims.get("sub").and_then(Value::as_str),
    })
    .map(str::to_owned)
}

#[cfg(test)]
mod runtime_switch_tests;
