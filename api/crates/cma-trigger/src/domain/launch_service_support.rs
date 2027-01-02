use async_trait::async_trait;
use cma_types::operation::valid_idempotency_key;
use serde::Serialize;
use sha2::{Digest, Sha256};

use layer2_core::{Caller, ServiceId};

use super::{
    CreateOrResumeLaunch, Launch, LaunchAdmissionResult, LaunchCreateResult, LaunchEventKind,
    LaunchServiceError, LaunchStoreError, PublicTriggerId, RequirementsSnapshot, ResolvedResource,
    ServiceConnectionError, StartLaunch, TriggerStoreError,
};

use crate::rules::{
    check_create_validation, create_request_validation, launch_hash_parts,
    matching_requirement_ids, valid_launch_acknowledgements, valid_optional_launch_digest,
    valid_parsed_referrer_origin, LaunchHashDomain, ParsedReferrerOrigin,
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

// Open proof obligation — Read the capabilities from the Authorization BTreeSet iterator. The exact capability selection and refusal are verified in require_trigger_launcher.
pub(super) fn require_launcher(caller: &Caller) -> Result<(), LaunchServiceError> {
    let capabilities: Vec<_> = caller.authorization.iter().collect();
    crate::authority::require_trigger_launcher(&capabilities, LaunchServiceError::Forbidden)
}

pub(super) fn validate_create_request(
    request: &CreateOrResumeLaunch,
) -> Result<(), LaunchServiceError> {
    let decision = create_request_validation(
        valid_idempotency_key(request.idempotency_key.as_bytes()),
        request.referrer_origin.as_deref(),
    );
    if let Some(origin) =
        check_create_validation(decision, LaunchServiceError::InvalidIdempotencyKey)?
    {
        validate_referrer_origin(origin)?;
    }
    Ok(())
}

// Convert retained UTF-8 strings to exact scalar/byte observations, then validate them.
pub(super) fn validate_start_request(request: &StartLaunch) -> Result<(), LaunchServiceError> {
    let digest = request.trust_confirmed_digest.as_deref().map(str::as_bytes);
    // A 33rd acknowledgement or a 129th byte already guarantees refusal.
    // Retain the original lengths and bound the scalar projection accordingly.
    let scalars: Vec<Vec<char>> = request
        .acknowledgements
        .iter()
        .take(33)
        .map(|value| value.chars().take(129).collect())
        .collect();
    let acknowledgements: Vec<_> = request
        .acknowledgements
        .iter()
        .zip(&scalars)
        .map(|(value, scalars)| (scalars.as_slice(), value.len()))
        .collect();
    if !valid_optional_launch_digest(digest) || !valid_launch_acknowledgements(&acknowledgements) {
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
        LaunchStoreError::CreditRestricted => LaunchServiceError::CreditRestricted,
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

const INVALID_REFERRER: &str = "referrer_origin is invalid";

// formal: blocked — Parse the supplied origin and borrow its URL fields. | url::Url::parse owns URL parsing. | rules::valid_parsed_referrer_origin | launch_service_cases::request_validation::parsed_referrer_checks_the_live_url_fields
fn validate_referrer_origin(value: &str) -> Result<(), LaunchServiceError> {
    let url = url::Url::parse(value)
        .map_err(|_| LaunchServiceError::InvalidRequest(INVALID_REFERRER.into()))?;
    if !valid_parsed_referrer_origin(
        value.len(),
        ParsedReferrerOrigin {
            scheme: url.scheme(),
            host: url.host_str(),
            username: url.username(),
            password: url.password(),
            query: url.query(),
            fragment: url.fragment(),
            path: url.path(),
        },
    ) {
        return Err(LaunchServiceError::InvalidRequest(INVALID_REFERRER.into()));
    }
    Ok(())
}
