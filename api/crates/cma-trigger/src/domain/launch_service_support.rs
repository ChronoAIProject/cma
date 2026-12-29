use async_trait::async_trait;
use cma_types::operation::valid_idempotency_key;
use serde::Serialize;
use sha2::{Digest, Sha256};

use layer2_core::{Caller, Capability, ServiceId};

use super::{
    CreateOrResumeLaunch, Launch, LaunchAdmissionResult, LaunchCreateResult, LaunchEventKind,
    LaunchServiceError, LaunchStoreError, PublicTriggerId, RequirementsSnapshot, ResolvedResource,
    ServiceConnectionError, StartLaunch, TriggerStoreError,
};

use crate::rules::{
    create_request_validation, launch_authorized, launch_hash_parts, matching_requirement_ids,
    valid_origin_observation, valid_start_observation, valid_trust_digest, CreateRequestValidation,
    LaunchHashDomain,
};

pub use crate::rules::LaunchPolicy;

#[async_trait]
pub trait LaunchPolicySource: Send + Sync {
    async fn current_launch_policy(&self) -> Result<LaunchPolicy, LaunchServiceError>;

    fn allows_machine(&self, _owner: &layer2_core::SubjectId) -> bool {
        false
    }
}

#[async_trait]
impl LaunchPolicySource for LaunchPolicy {
    async fn current_launch_policy(&self) -> Result<LaunchPolicy, LaunchServiceError> {
        Ok(*self)
    }
}

// formal: core — Convert the two authorization observations to the exact Launch refusal. | rules::launch_authorized
pub(super) fn require_launcher(caller: &Caller) -> Result<(), LaunchServiceError> {
    if launch_authorized(
        caller.authorization.allows(Capability::LaunchTriggers),
        caller.authorization.allows(Capability::CreateSandbox),
    ) {
        Ok(())
    } else {
        Err(LaunchServiceError::Forbidden)
    }
}

// formal: blocked — Refuse a malformed command key before validating the exact optional referrer origin | url::Url::parse and URL field accessors | cma_types::operation::valid_idempotency_key proves the key grammar; rules::create_request_validation proves refusal and validation precedence; rules::valid_origin_observation proves the parsed origin decision. | launch_service_cases::request_validation::command_key_refusal_precedes_referrer_validation
pub(super) fn validate_create_request(
    request: &CreateOrResumeLaunch,
) -> Result<(), LaunchServiceError> {
    match create_request_validation(
        valid_idempotency_key(request.idempotency_key.as_bytes()),
        request.referrer_origin.as_deref(),
    ) {
        CreateRequestValidation::RefuseKey => Err(LaunchServiceError::InvalidIdempotencyKey),
        CreateRequestValidation::ValidateOrigin(origin) => validate_referrer_origin(origin),
        CreateRequestValidation::Accept => Ok(()),
    }
}

// formal: core — Convert the optional digest and acknowledgement observations to the exact request refusal. | rules::valid_start_observation
pub(super) fn validate_start_request(request: &StartLaunch) -> Result<(), LaunchServiceError> {
    if !valid_start_observation(
        request
            .trust_confirmed_digest
            .as_deref()
            .is_none_or(|digest| valid_trust_digest(digest.as_bytes())),
        request.acknowledgements.len(),
        request
            .acknowledgements
            .iter()
            .all(|value| !value.trim().is_empty() && value.len() <= 128),
    ) {
        return Err(LaunchServiceError::InvalidRequest(
            "launch confirmation is invalid".into(),
        ));
    }
    Ok(())
}

pub(super) fn command_hash(key: &str) -> String {
    separated_hash(LaunchHashDomain::CommandKey, key.as_bytes())
}

// Open proof obligation — Hash the exact public Trigger and submitted request identity fields. launch_hash_parts verifies namespace and separator. Serde JSON serialization of LaunchRequestIdentity still needs exact field projection and encoding evidence before SHA-256. Boundary: launch_service_cases::exact_replay_precedes_mutable_launch_dependencies.
pub(super) fn request_fingerprint(
    public_id: &PublicTriggerId,
    request: &CreateOrResumeLaunch,
) -> Result<String, LaunchServiceError> {
    let bytes = serde_json::to_vec(&LaunchRequestIdentity {
        public_id,
        placement_id: request.placement_id.as_ref(),
        referrer_origin: request.referrer_origin.as_deref(),
        start_if_ready: request.start_if_ready,
        choice: request.choice,
    })
    .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
    Ok(separated_hash(LaunchHashDomain::RequestFingerprint, &bytes))
}

// formal: core — Project frozen and observed service IDs in order and return the identity refusal. | rules::matching_requirement_ids
pub(super) fn validate_requirement_identity(
    expected: &[ServiceId],
    snapshot: &RequirementsSnapshot,
) -> Result<(), LaunchServiceError> {
    let expected = expected.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    let actual = snapshot
        .services
        .iter()
        .map(|requirement| requirement.service.as_str())
        .collect::<Vec<_>>();
    if matching_requirement_ids(&expected, &actual) {
        Ok(())
    } else {
        Err(LaunchServiceError::Corrupt(
            "service requirements do not match the frozen Sandbox Profile".into(),
        ))
    }
}

pub(super) fn append_resolution_events(launch: &Launch, events: &mut Vec<LaunchEventKind>) {
    match &launch.resolution.sandbox {
        ResolvedResource::Reused(id) => events.push(LaunchEventKind::SandboxResolved {
            sandbox_id: id.clone(),
            reused: true,
        }),
        ResolvedResource::Created(id) => events.push(LaunchEventKind::SandboxResolved {
            sandbox_id: id.clone(),
            reused: false,
        }),
        ResolvedResource::Pending => {}
    }
    match &launch.resolution.workspace {
        ResolvedResource::Reused(id) => events.push(LaunchEventKind::WorkspaceResolved {
            workspace_id: id.clone(),
            reused: true,
        }),
        ResolvedResource::Created(id) => events.push(LaunchEventKind::WorkspaceResolved {
            workspace_id: id.clone(),
            reused: false,
        }),
        ResolvedResource::Pending => {}
    }
    match &launch.resolution.agent {
        ResolvedResource::Reused(id) => events.push(LaunchEventKind::AgentResolved {
            agent_id: id.clone(),
            reused: true,
        }),
        ResolvedResource::Created(id) => events.push(LaunchEventKind::AgentResolved {
            agent_id: id.clone(),
            reused: false,
        }),
        ResolvedResource::Pending => {}
    }
}

pub(super) fn create_result(result: LaunchAdmissionResult) -> LaunchCreateResult {
    let created = result.was_created();
    LaunchCreateResult {
        launch: match result {
            LaunchAdmissionResult::Created(launch) | LaunchAdmissionResult::Existing(launch) => {
                launch
            }
        },
        created,
    }
}

pub(super) fn trigger_error(error: TriggerStoreError) -> LaunchServiceError {
    match error {
        TriggerStoreError::Unavailable(detail) => LaunchServiceError::Unavailable(detail),
        TriggerStoreError::Corrupt(detail) => LaunchServiceError::Corrupt(detail),
        TriggerStoreError::NotFound => LaunchServiceError::TriggerNotFound,
        other => LaunchServiceError::Corrupt(other.to_string()),
    }
}

pub(super) fn connection_error(error: ServiceConnectionError) -> LaunchServiceError {
    match error {
        ServiceConnectionError::Malformed(detail) => LaunchServiceError::Corrupt(detail),
        other => LaunchServiceError::Unavailable(other.to_string()),
    }
}

pub(super) fn store_error(error: LaunchStoreError) -> LaunchServiceError {
    match error {
        LaunchStoreError::VisitorQuota { limit, reset_at } => {
            LaunchServiceError::VisitorQuota { limit, reset_at }
        }
        LaunchStoreError::AccountDeletionInProgress => {
            LaunchServiceError::AccountDeletionInProgress
        }
        LaunchStoreError::NotFound => LaunchServiceError::NotFound,
        LaunchStoreError::CommandConflict => LaunchServiceError::IdempotencyKeyReused,
        LaunchStoreError::Conflict { .. } | LaunchStoreError::LeaseHeld => {
            LaunchServiceError::Conflict
        }
        LaunchStoreError::InvalidCursor => LaunchServiceError::InvalidCursor,
        LaunchStoreError::TriggerUnavailable => LaunchServiceError::TriggerNotFound,
        LaunchStoreError::TriggerRetired => LaunchServiceError::TriggerRetired,
        LaunchStoreError::Unavailable(detail) => LaunchServiceError::Unavailable(detail),
        LaunchStoreError::Corrupt(detail) => LaunchServiceError::Corrupt(detail),
        LaunchStoreError::Budget(reason) => LaunchServiceError::Budget(reason),
        LaunchStoreError::AdmissionPaused => LaunchServiceError::AdmissionPaused,
        LaunchStoreError::GlobalCapacityReached => LaunchServiceError::GlobalCapacityReached,
        other => LaunchServiceError::Corrupt(other.to_string()),
    }
}

#[derive(Serialize)]
struct LaunchRequestIdentity<'a> {
    public_id: &'a PublicTriggerId,
    placement_id: Option<&'a super::PlacementId>,
    referrer_origin: Option<&'a str>,
    start_if_ready: bool,
    choice: Option<super::RepeatChoice>,
}

// formal: blocked — Apply the exact namespace, separator and value bytes and return the lowercase digest | sha2::Sha256 and std::fmt::LowerHex | rules::launch_hash_parts proves the complete ordered chunks; sha2::Digest::update/finalize and the lower-hex formatter are external library operations. | launch_service_cases::request_validation::maximum_visible_command_key_keeps_its_stored_hash_and_replays
fn separated_hash(domain: LaunchHashDomain, value: &[u8]) -> String {
    let mut digest = Sha256::new();
    for part in launch_hash_parts(domain, value) {
        digest.update(part);
    }
    format!("{:x}", digest.finalize())
}

// formal: core — Parse the URL, convert its supplied fields, and return the typed invalid origin refusal. | rules::valid_origin_observation
fn validate_referrer_origin(value: &str) -> Result<(), LaunchServiceError> {
    let url = url::Url::parse(value).map_err(|_| invalid_referrer())?;
    if !valid_origin_observation(
        value.len(),
        matches!(url.scheme(), "http" | "https"),
        url.host_str().is_some(),
        !url.username().is_empty() || url.password().is_some(),
        url.query().is_some(),
        url.fragment().is_some(),
        matches!(url.path(), "" | "/"),
    ) {
        return Err(invalid_referrer());
    }
    Ok(())
}

// formal: no decision — Construct the fixed invalid referrer refusal.
fn invalid_referrer() -> LaunchServiceError {
    LaunchServiceError::InvalidRequest("referrer_origin is invalid".into())
}
