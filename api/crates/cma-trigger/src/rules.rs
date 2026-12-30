//! Decisions over supplied Launch observations. Effects remain with the application service.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatPolicy {
    ResumeExisting,
    AlwaysNew,
    Ask,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatRequest {
    Unspecified,
    Resume,
    New,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatDecision {
    Reuse,
    RequireChoice,
    ResolveNew,
    Refuse,
}

/// Explicit repeat choices belong only to the publisher's Ask policy.
// Rule — Decide whether the repeat input is applicable before reading candidates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures choice_allowed_result(policy, request, result)))]
pub fn choice_allowed(policy: RepeatPolicy, request: RepeatRequest) -> bool {
    matches!(policy, RepeatPolicy::Ask) || matches!(request, RepeatRequest::Unspecified)
}

/// Choose the repeat outcome after checking the observed Agent and its parent.
// Rule — Resolve a supplied repeat request according to the policy and availability of an eligible Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repeat_result(policy, request, available, result)))]
pub fn repeat_decision(
    policy: RepeatPolicy,
    request: RepeatRequest,
    available: bool,
) -> RepeatDecision {
    use RepeatDecision::*;
    match (policy, request, available) {
        (RepeatPolicy::ResumeExisting, RepeatRequest::Unspecified, true)
        | (RepeatPolicy::Ask, RepeatRequest::Resume, true) => Reuse,
        (RepeatPolicy::Ask, RepeatRequest::Unspecified, true) => RequireChoice,
        (RepeatPolicy::Ask, RepeatRequest::New, _)
        | (RepeatPolicy::ResumeExisting, RepeatRequest::Unspecified, false)
        | (RepeatPolicy::Ask, RepeatRequest::Unspecified, false)
        | (RepeatPolicy::AlwaysNew, RepeatRequest::Unspecified, _) => ResolveNew,
        _ => Refuse,
    }
}

/// An explicit start at the landing page suffices when publisher review is optional.
// Rule — Record Landing consent exactly on explicit start without publisher-required review.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures landing_result(explicit_start, publisher_review, result)))]
pub fn record_landing_consent(explicit_start: bool, publisher_review: bool) -> bool {
    explicit_start && !publisher_review
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartConsent {
    RequireReview,
    UseRecorded,
    RefuseMissingPublisherReview,
    RefuseReplacement,
}

/// A previously recorded landing confirmation may be reused but never replaced.
// Rule — Refuse a recorded confirmation for required publisher review before refusing replacement acknowledgements.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures start_consent_result(recorded, publisher_review, acknowledgements, result)))]
pub fn start_consent(
    recorded: bool,
    publisher_review: bool,
    acknowledgements: bool,
) -> StartConsent {
    if !recorded {
        StartConsent::RequireReview
    } else if publisher_review {
        StartConsent::RefuseMissingPublisherReview
    } else if acknowledgements {
        StartConsent::RefuseReplacement
    } else {
        StartConsent::UseRecorded
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureDisposition {
    DeferReady,
    DeferApplied,
    Retry,
    Fail,
}

/// Ready Launches and applied effects retain durable authority while being observed.
// Rule — Defer all failures after readiness, defer retryable applied effects, retry other transient failures, and fail remaining terminal errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_result(ready, retryable, applied, result)))]
pub fn failure_disposition(ready: bool, retryable: bool, applied: bool) -> FailureDisposition {
    if ready {
        FailureDisposition::DeferReady
    } else if retryable && applied {
        FailureDisposition::DeferApplied
    } else if retryable {
        FailureDisposition::Retry
    } else {
        FailureDisposition::Fail
    }
}

/// Exponential retry delay in whole seconds, capped by the caller's durable retry limit.
// Rule — Clamp the exponent at 30, multiply the base delay by two to that exponent, and cap the mathematical product.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_result(base, attempts, cap, result)))]
pub fn retry_delay_seconds(base: u64, attempts: u32, cap: u64) -> u64 {
    let exponent = attempts.min(30);
    let multiplier = 1u64 << exponent;
    base.saturating_mul(multiplier).min(cap)
}

/// Provider requirements must correspond one-for-one, in frozen profile order.
// Rule — Accept exactly the same ordered service identities, including the empty sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requirement_identity_result(expected, actual, result)))]
pub fn matching_requirement_ids(expected: &[&str], actual: &[&str]) -> bool {
    if expected.len() != actual.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() == actual.len(),
            i <= expected.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] expected@[j]@ == actual@[j]@,
        decreases expected.len() - i,
    ))]
    while i < expected.len() {
        if expected[i] != actual[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentResolution {
    Pending,
    Reused,
    Created,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedAgentEffect {
    Absent,
    CreateAgent,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveAgentAction {
    Create,
    ReadReused,
    Refuse,
}

// Rule — Recover an existing CreateAgent effect before considering the resolution; refuse a foreign effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resolve_agent_result(effect, resolution, result)))]
pub fn resolve_agent_action(
    effect: RecordedAgentEffect,
    resolution: AgentResolution,
) -> ResolveAgentAction {
    match effect {
        RecordedAgentEffect::CreateAgent => ResolveAgentAction::Create,
        RecordedAgentEffect::Other => ResolveAgentAction::Refuse,
        RecordedAgentEffect::Absent => match resolution {
            AgentResolution::Pending => ResolveAgentAction::Create,
            AgentResolution::Reused => ResolveAgentAction::ReadReused,
            AgentResolution::Created => ResolveAgentAction::Refuse,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchPolicy {
    pub enabled: bool,
    pub orchestration_paused: bool,
    pub visitor_launches_per_day: u32,
}

// Rule — Preserve the live enablement, pause, and visitor limit in their corresponding fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_projection_result(enabled, paused, visitor_limit, result)))]
pub fn project_launch_policy(enabled: bool, paused: bool, visitor_limit: u32) -> LaunchPolicy {
    LaunchPolicy {
        enabled,
        orchestration_paused: paused,
        visitor_launches_per_day: visitor_limit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchBlock {
    None,
    Paused,
    Connection,
    Reviving,
    Recovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryAction {
    Continue,
    BlockPaused,
    ResumePaused,
    RefreshConnection,
    ReadReviving,
    RefuseRecovery,
}

// Rule — A live pause takes precedence over a previously recorded block; recovery work does not wake automatically.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures boundary_result(paused, blocked, result)))]
pub fn boundary_action(paused: bool, blocked: LaunchBlock) -> BoundaryAction {
    if paused {
        return BoundaryAction::BlockPaused;
    }
    match blocked {
        LaunchBlock::None => BoundaryAction::Continue,
        LaunchBlock::Paused => BoundaryAction::ResumePaused,
        LaunchBlock::Connection => BoundaryAction::RefreshConnection,
        LaunchBlock::Reviving => BoundaryAction::ReadReviving,
        LaunchBlock::Recovery => BoundaryAction::RefuseRecovery,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRequirements {
    Continue,
    RefreshMissing,
    RefuseCorruptReview,
    RefreshTrustMismatch,
}

// Rule — Missing connections refresh first; inconsistent stored review refuses before submitted trust is compared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures start_requirements_result(missing, stored_review_matches, submitted_digest_matches, result)))]
pub fn start_requirements(
    missing: bool,
    stored_review_matches: bool,
    submitted_digest_matches: bool,
) -> StartRequirements {
    if missing {
        StartRequirements::RefreshMissing
    } else if !stored_review_matches {
        StartRequirements::RefuseCorruptReview
    } else if !submitted_digest_matches {
        StartRequirements::RefreshTrustMismatch
    } else {
        StartRequirements::Continue
    }
}

// Rule — Only a Launch or Sandbox creation capability permits a Launch request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_authority_result(launch, create_sandbox, result)))]
pub fn launch_authorized(launch: bool, create_sandbox: bool) -> bool {
    launch || create_sandbox
}

// Rule — A visitor's current admission count must be below the configured limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visitor_allowance_result(used, limit, result)))]
pub fn visitor_allowance_exhausted(used: u32, limit: u32) -> bool {
    used >= limit
}

// Rule — Every frozen profile digest, including every nested Workspace, must match its record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_digests_result(sandbox, nested, workspace, agent, result)))]
pub fn valid_frozen_profile_digests(
    sandbox: bool,
    nested: bool,
    workspace: bool,
    agent: bool,
) -> bool {
    sandbox && nested && workspace && agent
}

// Rule — A service connection needs a nonblank bounded service and intent, and a Launch ID with a nonempty suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_request_result(service_nonblank, service_len, intent_nonblank, intent_len, launch_prefixed, launch_len, result)))]
pub fn valid_connection_request(
    service_nonblank: bool,
    service_len: usize,
    intent_nonblank: bool,
    intent_len: usize,
    launch_prefixed: bool,
    launch_len: usize,
) -> bool {
    service_nonblank
        && service_len <= 128
        && intent_nonblank
        && intent_len <= 256
        && launch_prefixed
        && launch_len > 4
}

// Rule — A parsed referrer origin has a supported scheme and host, no credentials or suffix, and at most 512 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_result(length, web_scheme, host, credentials, query, fragment, root_path, result)))]
pub fn valid_origin_observation(
    length: usize,
    web_scheme: bool,
    host: bool,
    credentials: bool,
    query: bool,
    fragment: bool,
    root_path: bool,
) -> bool {
    length <= 512 && web_scheme && host && !credentials && !query && !fragment && root_path
}

// Rule — A supplied trust digest consists of exactly 64 ASCII hexadecimal bytes (either case).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_result(bytes, result)))]
pub fn valid_trust_digest(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 64, i <= bytes.len(),
            forall|j: int| 0 <= j < i ==> hex_byte(#[trigger] bytes@[j]),
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !byte.is_ascii_hexdigit() {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — An acknowledgement must be nonblank and at most 128 bytes; at most 32 may be supplied with a valid or absent trust digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures start_request_result(digest_valid, acknowledgement_count, acknowledgements_valid, result)))]
pub fn valid_start_observation(
    digest_valid: bool,
    acknowledgement_count: usize,
    acknowledgements_valid: bool,
) -> bool {
    digest_valid && acknowledgement_count <= 32 && acknowledgements_valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchResourceError {
    pub code: &'static str,
    pub safe_detail: &'static str,
    pub retryable: bool,
}

impl std::fmt::Display for LaunchResourceError {
    // formal: no decision — Format the supplied code and safe detail with the resource error separator.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.safe_detail)
    }
}

impl std::error::Error for LaunchResourceError {}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl LaunchResourceError {
    // Rule — Preserve the supplied refusal code and safe detail and mark the dependency failure retryable.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retryable_error_result(code, safe_detail, result)))]
    pub const fn retryable(code: &'static str, safe_detail: &'static str) -> Self {
        Self {
            code,
            safe_detail,
            retryable: true,
        }
    }

    // Rule — Preserve the supplied refusal code and safe detail and mark the dependency failure terminal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_error_result(code, safe_detail, result)))]
    pub const fn terminal(code: &'static str, safe_detail: &'static str) -> Self {
        Self {
            code,
            safe_detail,
            retryable: false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchCounts {
    pub launches: u64,
    pub ready: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountOverflow {
    Launches,
    ReadyAgents,
}

// Rule — Add both placement counters exactly and refuse Launch overflow before ready-Agent overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures counter_addition_result(total, row, result)))]
pub fn add_launch_counts(
    total: LaunchCounts,
    row: LaunchCounts,
) -> Result<LaunchCounts, CountOverflow> {
    if row.launches > u64::MAX - total.launches {
        return Err(CountOverflow::Launches);
    }
    if row.ready > u64::MAX - total.ready {
        return Err(CountOverflow::ReadyAgents);
    }
    Ok(LaunchCounts {
        launches: total.launches + row.launches,
        ready: total.ready + row.ready,
    })
}

// Rule — Only new Workspace and Agent effects that have not applied must consult an active checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_observation_result(creates_child, applied, result)))]
pub fn needs_checkpoint_observation(creates_child: bool, applied: bool) -> bool {
    creates_child && !applied
}

// Rule — Rediscover a pending Workspace when reuse is selected or a newly created Sandbox contains the frozen Workspace profile.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_discovery_result(pending, reuse_workspace, created_sandbox, contains_profile, result)))]
pub fn should_discover_workspace(
    pending: bool,
    reuse_workspace: bool,
    created_sandbox: bool,
    contains_profile: bool,
) -> bool {
    pending && (reuse_workspace || (created_sandbox && contains_profile))
}

// Rule — Recheck publisher erasure only after a terminal refusal to create a Sandbox, Workspace, or Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_recheck_result(code, retryable, result)))]
pub fn should_recheck_publisher(code: &str, retryable: bool) -> bool {
    !retryable
        && (code == "sandbox_launch_rejected"
            || code == "workspace_launch_rejected"
            || code == "agent_launch_rejected")
}

// Rule — Accept a resource identifier only with the required prefix and a bounded, nonempty, control-character-free suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_id_result(prefixed, length, prefix_length, has_controls, result)))]
pub fn valid_resource_observation(
    prefixed: bool,
    length: usize,
    prefix_length: usize,
    has_controls: bool,
) -> bool {
    prefixed && length > prefix_length && length <= 256 && !has_controls
}

// Rule — Accept a retained origin identifier only if it is nonblank, at most 128 bytes, and contains no control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_id_result(nonblank, length, has_controls, result)))]
pub fn valid_origin_id_observation(nonblank: bool, length: usize, has_controls: bool) -> bool {
    nonblank && length <= 128 && !has_controls
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionChoice {
    Missing,
    First,
    Second,
    RefuseDifferent,
}

// Rule — The two canonical admission keys may identify at most one Agent; the last observed record for the same Agent wins.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_choice_result(first, second, result)))]
pub fn admission_candidate_choice(first: Option<&str>, second: Option<&str>) -> AdmissionChoice {
    match (first, second) {
        (None, None) => AdmissionChoice::Missing,
        (Some(_), None) => AdmissionChoice::First,
        (None, Some(_)) => AdmissionChoice::Second,
        (Some(first), Some(second)) => {
            if first == second {
                AdmissionChoice::Second
            } else {
                AdmissionChoice::RefuseDifferent
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryPage {
    Accept,
    RefuseBound,
    RefuseOrder,
    RefuseCursor,
}

// Rule — Refuse an oversized page before ordering, and ordering before a cursor that fails to name the last row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_page_result(count, bound, strictly_ordered, next_present, next_matches_tail, result)))]
pub fn discovery_page(
    count: usize,
    bound: usize,
    strictly_ordered: bool,
    next_present: bool,
    next_matches_tail: bool,
) -> DiscoveryPage {
    if count > bound {
        DiscoveryPage::RefuseBound
    } else if !strictly_ordered {
        DiscoveryPage::RefuseOrder
    } else if next_present && !next_matches_tail {
        DiscoveryPage::RefuseCursor
    } else {
        DiscoveryPage::Accept
    }
}

// Rule — Select the newest parsed creation time, breaking equal times by increasing resource ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_rank_result(current_time, candidate_time, candidate_id_greater, result)))]
pub fn replace_discovery_candidate(
    current_time: Option<u64>,
    candidate_time: u64,
    candidate_id_greater: bool,
) -> bool {
    match current_time {
        None => true,
        Some(current) => {
            candidate_time > current || (candidate_time == current && candidate_id_greater)
        }
    }
}

// Rule — A durable Agent admission receipt must match all key identities and contain exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_receipt_result(id_matches, owner_matches, key_matches, fingerprint, result)))]
pub fn valid_admission_receipt(
    id_matches: bool,
    owner_matches: bool,
    key_matches: bool,
    fingerprint: &[u8],
) -> bool {
    if !id_matches || !owner_matches || !key_matches || fingerprint.len() != 64 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant id_matches, owner_matches, key_matches, fingerprint.len() == 64, i <= fingerprint.len(),
            forall|j: int| 0 <= j < i ==> lower_hex(#[trigger] fingerprint@[j]),
        decreases fingerprint.len() - i,
    ))]
    while i < fingerprint.len() {
        let byte = fingerprint[i];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — A committed Agent must match the Launch owner and parents, and must match either the receipt identity or the direct admission origin and key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_lineage_result(owner_matches, sandbox_matches, workspace_matches, receipt_matches, origin_matches, creation_key_matches, result)))]
pub fn valid_admission_lineage(
    owner_matches: bool,
    sandbox_matches: bool,
    workspace_matches: bool,
    receipt_matches: Option<bool>,
    origin_matches: bool,
    creation_key_matches: bool,
) -> bool {
    if !owner_matches || !sandbox_matches || !workspace_matches {
        return false;
    }
    match receipt_matches {
        Some(matches) => matches,
        None => origin_matches && creation_key_matches,
    }
}

// Rule — A locally expired pending handoff must not consult the provider at or after its expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_expiry_result(now, expires, result)))]
pub fn locally_expired_handoff(now: u64, expires: u64) -> bool {
    expires <= now
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffUpdate {
    Keep,
    Save { revision: u64 },
    Overflow,
}

// Rule — Preserve any settled handoff and any pending provider observation; persist a terminal observation only with the next representable revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_update_result(current_pending, observed_pending, current_revision, result)))]
pub fn handoff_update(
    current_pending: bool,
    observed_pending: bool,
    current_revision: u64,
) -> HandoffUpdate {
    if !current_pending || observed_pending {
        HandoffUpdate::Keep
    } else if current_revision == u64::MAX {
        HandoffUpdate::Overflow
    } else {
        HandoffUpdate::Save {
            revision: current_revision + 1,
        }
    }
}

// Rule — A repeated handoff intent may return the retained handoff only for its exact service identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_replay_result(stored, requested, result)))]
pub fn same_handoff_service(stored: &str, requested: &str) -> bool {
    stored == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverFailureKind {
    DependencyUnavailable,
    ResourceCorrupt,
    SandboxNotReady,
    MissingFrozenProfile,
    ConnectionRefused,
    CredentialSetupRequired,
    GlobalSandboxCapacity,
    SandboxChanged,
    SandboxLimit,
    SandboxRejected,
    WorkspaceLimit,
    WorkspaceRejected,
    AgentLimit,
    AgentRejected,
}

// Rule — Preserve the exact client-safe refusal code and detail of a resource failure and retry only transient dependency, readiness, capacity and state-change failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures driver_failure_result(kind, result)))]
pub fn driver_failure(kind: DriverFailureKind) -> LaunchResourceError {
    match kind {
        DriverFailureKind::DependencyUnavailable => LaunchResourceError::retryable(
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
        ),
        DriverFailureKind::ResourceCorrupt => LaunchResourceError::terminal(
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
        ),
        DriverFailureKind::SandboxNotReady => LaunchResourceError::retryable(
            "launch_sandbox_not_ready",
            "The Sandbox is not ready for launch creation",
        ),
        DriverFailureKind::MissingFrozenProfile => LaunchResourceError::terminal(
            "frozen_profile_missing",
            "A profile revision required by this launch is unavailable",
        ),
        DriverFailureKind::ConnectionRefused => LaunchResourceError::terminal(
            "service_connection_refused",
            "Service connection status could not be verified",
        ),
        DriverFailureKind::CredentialSetupRequired => LaunchResourceError::terminal(
            "sandbox_credential_setup_required",
            "Sign in to CMA with this same account before starting a new Launch",
        ),
        DriverFailureKind::GlobalSandboxCapacity => LaunchResourceError::retryable(
            "sandbox_capacity_unavailable",
            "Sandbox capacity is temporarily unavailable; the original Launch will retry",
        ),
        DriverFailureKind::SandboxChanged => LaunchResourceError::retryable(
            "sandbox_state_changed",
            "Sandbox state changed while launch work was running",
        ),
        DriverFailureKind::SandboxLimit => LaunchResourceError::terminal(
            "sandbox_limit_reached",
            "Sandbox capacity is unavailable for this launch",
        ),
        DriverFailureKind::SandboxRejected => LaunchResourceError::terminal(
            "sandbox_launch_rejected",
            "Sandbox creation or recovery was rejected",
        ),
        DriverFailureKind::WorkspaceLimit => LaunchResourceError::terminal(
            "workspace_limit_reached",
            "Workspace capacity is unavailable for this launch",
        ),
        DriverFailureKind::WorkspaceRejected => LaunchResourceError::terminal(
            "workspace_launch_rejected",
            "Workspace creation was rejected",
        ),
        DriverFailureKind::AgentLimit => LaunchResourceError::terminal(
            "agent_limit_reached",
            "Agent capacity is unavailable for this launch",
        ),
        DriverFailureKind::AgentRejected => {
            LaunchResourceError::terminal("agent_launch_rejected", "Agent creation was rejected")
        }
    }
}

// Rule — A retained Launch command may be replayed only for its exact request fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_replay_result(stored, requested, result)))]
pub fn same_command_fingerprint(stored: &str, requested: &str) -> bool {
    stored == requested
}

// Rule — After an admission failure, prefer a concurrently committed replay, preserve the original failure if there is no replay, and propagate a replay lookup failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_recovery_result(original, replay, result)))]
pub fn reconcile_failed_admission<T, E>(original: E, replay: Result<Option<T>, E>) -> Result<T, E> {
    match replay {
        Ok(Some(replay)) => Ok(replay),
        Ok(None) => Err(original),
        Err(lookup) => Err(lookup),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedAgentAction {
    RefuseLineage,
    Skip,
    ValidateConversation,
}

// Rule — Refuse a crossed Launch binding even if the Agent is ineligible; only live prepared Agents with a warm conversation proceed to validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_agent_result(lineage_matches, live, prepared_origin, warm_conversation, result)))]
pub fn prepared_agent_action(
    lineage_matches: bool,
    live: bool,
    prepared_origin: bool,
    warm_conversation: bool,
) -> PreparedAgentAction {
    if !lineage_matches {
        PreparedAgentAction::RefuseLineage
    } else if !live || !prepared_origin || !warm_conversation {
        PreparedAgentAction::Skip
    } else {
        PreparedAgentAction::ValidateConversation
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSourceAuthority {
    Forbidden,
    NotFound,
    Read,
}

// Rule — Refuse missing own-Sandbox capability before considering ownership, and disclose provenance only to the Agent owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_source_authority_result(allowed, caller, owner, result)))]
pub fn agent_source_authority(allowed: bool, caller: &str, owner: &str) -> AgentSourceAuthority {
    if !allowed {
        AgentSourceAuthority::Forbidden
    } else if caller != owner {
        AgentSourceAuthority::NotFound
    } else {
        AgentSourceAuthority::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SourceLaunchIdentity<'a> {
    pub launch_id: &'a str,
    pub owner: &'a str,
    pub trigger_id: &'a str,
}

// Rule — The Launch fetched for a Trigger-origin Agent must match its exact Launch, owner and Trigger identities, and any resolved Agent identity must also match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_source_binding_result(expected, actual, resolved_agent, agent, result)))]
pub fn agent_source_binding(
    expected: SourceLaunchIdentity<'_>,
    actual: SourceLaunchIdentity<'_>,
    resolved_agent: Option<&str>,
    agent: &str,
) -> bool {
    expected.launch_id == actual.launch_id
        && expected.owner == actual.owner
        && expected.trigger_id == actual.trigger_id
        && match resolved_agent {
            None => true,
            Some(id) => id == agent,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchHashDomain {
    CommandKey,
    RequestFingerprint,
}

// Rule — Hash the exact namespace, then a single zero byte, then the complete input bytes, preserving their order and contents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_hash_parts_result(domain, value, result)))]
pub fn launch_hash_parts(domain: LaunchHashDomain, value: &[u8]) -> [&[u8]; 3] {
    let prefix: &[u8] = match domain {
        LaunchHashDomain::CommandKey => b"cma.trigger-launch.command-key.v1",
        LaunchHashDomain::RequestFingerprint => b"cma.trigger-launch.request-fingerprint.v1",
    };
    let delimiter: &[u8] = &[0u8];
    [prefix, delimiter, value]
}

// Rule — The publisher capability admits a publication operation; absence returns the exact supplied refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_permission_result(allowed, forbidden, result)))]
pub fn publisher_permission<E>(allowed: bool, forbidden: E) -> Result<(), E> {
    if allowed {
        Ok(())
    } else {
        Err(forbidden)
    }
}

// Rule — Unavailable publisher standing and erasing publisher standing both prevent public access, with their distinct stable refusal messages.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_standing_result(standing, result)))]
pub fn publisher_standing<E>(standing: Result<bool, E>) -> Result<(), &'static str> {
    match standing {
        Ok(false) => Ok(()),
        Ok(true) => Err("publisher is unavailable"),
        Err(_) => Err("publisher standing is unavailable"),
    }
}

// Rule — A connection handoff may be created only for the exact requested service when at least one Launch requirement identifies it as needing connection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unmet_requirement_result(service, requirements, result)))]
pub fn has_unmet_requirement(service: &str, requirements: &[(&str, bool)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= requirements.len(),
            forall|i: int| 0 <= i < index ==> !((#[trigger] requirements@[i]).0@ == service@ && requirements@[i].1),
        decreases requirements.len() - index,
    ))]
    while index < requirements.len() {
        let (required, needs_connection) = requirements[index];
        if required == service && needs_connection {
            return true;
        }
        index += 1;
    }
    false
}

// Projection — Construct the stable terminal refusal for a retired publisher.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_retired_result(result)))]
pub fn publisher_retired_refusal() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "trigger_retired",
        "The Trigger publisher is unavailable; choose another Trigger to start a new Launch",
    )
}

// Rule — An erased publisher refuses new Launch work with the stable terminal retirement code; a nonerased publisher preserves the original refusal when its revision exists; a retryable observation failure keeps its exact failure, while missing or invalid evidence is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_recheck_observation_result(original, erasure, result)))]
pub fn publisher_recheck_observation(
    original: Option<LaunchResourceError>,
    erasure: Result<bool, LaunchResourceError>,
) -> Result<LaunchResourceError, &'static str> {
    match erasure {
        Ok(true) => Ok(publisher_retired_refusal()),
        Ok(false) => original.ok_or("frozen Trigger revision is unexpectedly missing"),
        Err(error) if error.retryable => Ok(error),
        Err(_) => Err("publisher erasure evidence is not usable"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchResourceIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: Option<&'a str>,
    pub workspace: Option<&'a str>,
    pub agent: Option<&'a str>,
}

// Rule — An observed hierarchy must preserve the owner and every applicable resource identity, including whether that identity is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_resource_identity_result(expected, actual, result)))]
pub fn launch_resource_identity_matches(
    expected: LaunchResourceIdentity<'_>,
    actual: LaunchResourceIdentity<'_>,
) -> bool {
    expected.owner == actual.owner
        && expected.sandbox == actual.sandbox
        && expected.workspace == actual.workspace
        && expected.agent == actual.agent
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchProfilePin<'a> {
    pub id: &'a str,
    pub revision: u32,
    pub digest: &'a str,
}

// Rule — An observed resource must keep the exact frozen profile ID, revision, digest and content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures frozen_resource_pin_result(expected, actual, content_matches, result)))]
pub fn frozen_resource_pin_matches(
    expected: LaunchProfilePin<'_>,
    actual: LaunchProfilePin<'_>,
    content_matches: bool,
) -> bool {
    expected.id == actual.id
        && expected.revision == actual.revision
        && expected.digest == actual.digest
        && content_matches
}

// Rule — Return the exact persisted fence only for a lease held by this worker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_fence_result(holder, lease, result)))]
pub fn worker_fence(holder: &str, lease: Option<(&str, u64)>) -> Option<u64> {
    match lease {
        Some((owner, fence)) if owner == holder => Some(fence),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateRequestValidation<'a> {
    RefuseKey,
    ValidateOrigin(&'a str),
    Accept,
}

// Rule — Refuse an invalid command key before any optional origin validation; otherwise validate the exact supplied origin or accept its absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_request_validation_result(key_valid, origin, result)))]
pub fn create_request_validation(
    key_valid: bool,
    origin: Option<&str>,
) -> CreateRequestValidation<'_> {
    if !key_valid {
        CreateRequestValidation::RefuseKey
    } else if let Some(origin) = origin {
        CreateRequestValidation::ValidateOrigin(origin)
    } else {
        CreateRequestValidation::Accept
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildGrantReadiness<T> {
    WorkspaceMismatch(Option<T>),
    ShareInactive(Option<T>),
    GrantMissing,
    CheckGrant(T),
}

// Rule — Bind a Guild request to its workspace, an active share, and a grant, in that refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_grant_readiness_result(request_workspace, share_workspace, active, grant, result)))]
pub fn guild_grant_readiness<T>(
    request_workspace: &str,
    share_workspace: &str,
    active: bool,
    grant: Option<T>,
) -> GuildGrantReadiness<T> {
    if request_workspace != share_workspace {
        GuildGrantReadiness::WorkspaceMismatch(grant)
    } else if !active {
        GuildGrantReadiness::ShareInactive(grant)
    } else {
        match grant {
            Some(grant) => GuildGrantReadiness::CheckGrant(grant),
            None => GuildGrantReadiness::GrantMissing,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildShareChange {
    Closed,
    VersionConflict,
    Proceed,
}

// Rule — A terminal share refuses any change. A nonterminal share accepts only its current version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_share_change_result(closed, current, expected, result)))]
pub fn guild_share_change(closed: bool, current: u64, expected: u64) -> GuildShareChange {
    if closed {
        GuildShareChange::Closed
    } else if current != expected {
        GuildShareChange::VersionConflict
    } else {
        GuildShareChange::Proceed
    }
}

// Rule — An Agent must be present and belong to the exact owner for the share to refer to it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_agent_owned_result(owner, observed_owner, present, result)))]
pub fn guild_agent_owned(owner: &str, observed_owner: &str, present: bool) -> bool {
    present && owner == observed_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildPolicyRefusal {
    Disabled,
    LimitsUnconfigured,
}

// Rule — No launch may start with the switch off or either limit absent; otherwise preserve both configured limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_policy_limits_result(enabled, daily, total, result)))]
pub fn guild_policy_limits<T>(
    enabled: bool,
    daily: Option<T>,
    total: Option<T>,
) -> Result<(T, T), GuildPolicyRefusal> {
    if !enabled {
        return Err(GuildPolicyRefusal::Disabled);
    }
    match (daily, total) {
        (Some(daily), Some(total)) => Ok((daily, total)),
        _ => Err(GuildPolicyRefusal::LimitsUnconfigured),
    }
}

// Rule — Guild registration cooling grows from five minutes in successive doubling steps, with a one-hour maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_cool_seconds_result(step, result)))]
pub const fn guild_cool_seconds(step: u32) -> u64 {
    match step {
        0 => 300,
        1 => 600,
        2 => 1200,
        3 => 2400,
        _ => 3600,
    }
}

// Rule — A turn to be stopped keeps the earliest durable reason's timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_stop_origin_result(ended, marked, result)))]
pub fn guild_stop_origin(ended: Option<u64>, marked: Option<u64>) -> Option<u64> {
    match (ended, marked) {
        (Some(ended), Some(marked)) => Some(ended.min(marked)),
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => None,
    }
}

// Rule — A Guild question requires a held, unhalted run with a nonzero workspace fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_hold_result(held, halted, fence, result)))]
pub fn guild_question_hold(held: bool, halted: bool, fence: u64) -> bool {
    held && !halted && fence != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuildQuestionTarget<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub share: &'a str,
    pub run: &'a str,
    pub turn: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuildQuestionObservation<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub share: &'a str,
    pub run: &'a str,
    pub turn: Option<u64>,
    pub started: bool,
    pub stopped: bool,
}

// Rule — A question may use only the currently started, unstopped turn of the exact owner, Agent, share and run.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_scope_result(expected, observed, result)))]
pub fn guild_question_scope(
    expected: GuildQuestionTarget<'_>,
    observed: GuildQuestionObservation<'_>,
) -> bool {
    observed.started
        && !observed.stopped
        && observed.turn == Some(expected.turn)
        && observed.owner == expected.owner
        && observed.agent == expected.agent
        && observed.share == expected.share
        && observed.run == expected.run
}

// Rule — The grant used for a turn can authorize its question only while enabled, without a pending handover and for its exact Agent, owner and workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_grant_result(enabled, handover, grant_agent, record_agent, grant_owner, record_owner, grant_workspace, workspace, result)))]
#[allow(clippy::too_many_arguments)]
pub fn guild_question_grant(
    enabled: bool,
    handover: bool,
    grant_agent: &str,
    record_agent: &str,
    grant_owner: &str,
    record_owner: &str,
    grant_workspace: &str,
    workspace: &str,
) -> bool {
    enabled
        && !handover
        && grant_agent == record_agent
        && grant_owner == record_owner
        && grant_workspace == workspace
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const GUILD_QUESTION_BYTES: usize = 4096;

// Rule — The trimmed question is nonempty, at most 4096 UTF-8 bytes, and has no NUL byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_text_result(bytes, result)))]
pub fn guild_question_text_valid(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > GUILD_QUESTION_BYTES {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < bytes.len() <= 4096,
            i <= bytes.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] bytes@[j] != 0,
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        if bytes[i] == 0 {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Only the grant's exact started use and recorded turn can be stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_stop_target_result(grant, recorded_grant, started, recorded_turn, target_turn, result)))]
pub fn guild_stop_target(
    grant: &str,
    recorded_grant: Option<&str>,
    started: bool,
    recorded_turn: Option<u64>,
    target_turn: Option<u64>,
) -> bool {
    started
        && recorded_grant == Some(grant)
        && recorded_turn.is_some()
        && recorded_turn == target_turn
}

// Rule — A recorded stop blocks a waiting command. It blocks a started turn only when it calls for interruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_gate_stop_result(interrupts, waiting, result)))]
pub fn guild_gate_stop(interrupts: Option<bool>, waiting: bool) -> bool {
    match interrupts {
        Some(interrupts) => interrupts || waiting,
        None => false,
    }
}

// Rule — Renew the full work hold only after a confirmation for a claiming or held run.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_renewal_result(claiming_or_held, confirmed, result)))]
pub fn guild_renewal(claiming_or_held: bool, confirmed: bool) -> bool {
    claiming_or_held && confirmed
}

// Rule — A work retry never waits less than one second and leaves time for one last try when a hold needs renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_retry_window_result(requested, seconds_left, renewal_due, result)))]
pub fn guild_retry_window(requested: u64, seconds_left: u64, renewal_due: bool) -> u64 {
    let bounded = if !renewal_due || seconds_left == 0 {
        requested
    } else if seconds_left > 15 {
        requested.min(seconds_left - 15)
    } else {
        requested.min(seconds_left)
    };
    bounded.max(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildQuestionReplayError {
    Lost,
    Conflict,
}

// Rule — After a competing reservation, only the question on the same run with the exact requested fingerprint may be replayed.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_question_replay_result(requested_run, observed_run, previous, fingerprint, r)))]
pub fn guild_question_replay<T>(
    requested_run: &str,
    observed_run: &str,
    previous: Option<(&str, T)>,
    fingerprint: &str,
) -> Result<T, GuildQuestionReplayError> {
    if requested_run != observed_run {
        return Err(GuildQuestionReplayError::Lost);
    }
    let Some((stored, receipt)) = previous else {
        return Err(GuildQuestionReplayError::Lost);
    };
    if stored != fingerprint {
        Err(GuildQuestionReplayError::Conflict)
    } else {
        Ok(receipt)
    }
}

// Rule — Stop retries use ten-second buckets whose window width doubles each time, with earlier clocks falling in the first window.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_stop_window_result(since, now, r)))]
pub fn guild_stop_window(since: u64, now: u64) -> u64 {
    let elapsed = now.saturating_sub(since);
    let bucket = elapsed / 10 + 1;
    let mut window = 0u64;
    let mut lower = 1u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= lower <= bucket <= u64::MAX / 10 + 1,
            lower as int == stop_window_power(window as nat),
            window < lower,
        decreases bucket - lower,
    ))]
    while lower <= bucket / 2 {
        lower *= 2;
        window += 1;
    }
    window
}

// Rule — An ended grant stops its own turn at the recorded end time, except when the grant was exhausted.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_ended_stop_result(ended, end, r)))]
pub fn guild_ended_stop_at(ended: bool, end: Option<(bool, &str)>) -> Option<&str> {
    match end {
        Some((false, at)) if ended => Some(at),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildOwnerStanding<'a, Owner, Grant> {
    WithdrawOwner { owner: Owner, asked_at: &'a str },
    WithdrawGrant { grant: Grant, asked_at: &'a str },
    Stands,
    Unavailable,
}

// Rule — An absent owner loses grants given up to the observation time; a returned owner loses only a grant preceding the new disable evidence. Missing or ambiguous evidence changes nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_owner_standing_result(owner, grant, asked_at, answer, r)))]
pub fn guild_owner_standing<'a, Owner, Grant>(
    owner: Owner,
    grant: Grant,
    asked_at: &'a str,
    answer: Option<(bool, bool)>,
) -> GuildOwnerStanding<'a, Owner, Grant> {
    match answer {
        Some((false, _)) => GuildOwnerStanding::WithdrawOwner { owner, asked_at },
        Some((true, true)) => GuildOwnerStanding::WithdrawGrant { grant, asked_at },
        Some((true, false)) => GuildOwnerStanding::Stands,
        None => GuildOwnerStanding::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStopReceipt {
    InFlight,
    Delivered,
    Lost,
}

// Rule — Retry a recorded stop only after the latest request was lost and another window has begun.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_retry_stop_result(receipt, asked_in, window, r)))]
pub fn guild_retry_stop(receipt: GuildStopReceipt, asked_in: u64, window: u64) -> bool {
    match receipt {
        GuildStopReceipt::Lost => asked_in < window,
        GuildStopReceipt::InFlight | GuildStopReceipt::Delivered => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStopFailure {
    LedgerNotAdmissible,
    LedgerNotFound,
    LedgerStaleClaim,
    LedgerIdempotencyConflict,
    AccountDeletionInProgress,
    AccessNotFound,
    LedgerUnavailable,
    LedgerCorrupt,
    OwnerAgentSandboxMissing,
    AccessForbidden,
    AccessRevalidationRequired,
    AccessUnsafeInteractiveShare,
    AccessStore,
    AccessMembership,
    Authority,
    LedgerBudget,
    LedgerOwnerBudgetExhausted,
    LedgerAdmissionPaused,
    LedgerSessionCapacityUnavailable,
    LedgerApprovalRequiresExternalCaller,
    LedgerInvalid,
    LedgerConflict,
    LedgerControlBusy,
    LedgerKnownAborted,
    LedgerQueueFull,
    Input,
    ModelMismatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStopDisposition {
    Settled,
    Retry,
    Unavailable,
}

// Rule — A stop refusal settles a round when nothing remains to ask or the same request was recorded; unavailable authority or records abort the round; every other refusal is retried.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_stop_refusal_result(failure, r)))]
pub fn guild_stop_refusal(failure: GuildStopFailure) -> GuildStopDisposition {
    use GuildStopFailure::*;
    match failure {
        LedgerNotAdmissible
        | LedgerNotFound
        | LedgerStaleClaim
        | LedgerIdempotencyConflict
        | AccountDeletionInProgress
        | AccessNotFound => GuildStopDisposition::Settled,
        LedgerUnavailable
        | LedgerCorrupt
        | OwnerAgentSandboxMissing
        | AccessForbidden
        | AccessRevalidationRequired
        | AccessUnsafeInteractiveShare
        | AccessStore
        | AccessMembership
        | Authority => GuildStopDisposition::Unavailable,
        LedgerBudget
        | LedgerOwnerBudgetExhausted
        | LedgerAdmissionPaused
        | LedgerSessionCapacityUnavailable
        | LedgerApprovalRequiresExternalCaller
        | LedgerInvalid
        | LedgerConflict
        | LedgerControlBusy
        | LedgerKnownAborted
        | LedgerQueueFull
        | Input
        | ModelMismatch => GuildStopDisposition::Retry,
    }
}

// Rule — An observed share predating a grant cannot establish that grant's current coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_share_refresh_result(share_version, grant_version, r)))]
pub fn guild_share_needs_refresh(share_version: u64, grant_version: Option<u64>) -> bool {
    match grant_version {
        Some(version) => version > share_version,
        None => false,
    }
}

// Rule — Missing shares end their grants; present shares can establish lost coverage only from the grant's own version onward.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_share_moved_result(grant_version, observed, r)))]
pub fn guild_share_moved_on(grant_version: u64, observed: Option<(u64, bool)>) -> bool {
    match observed {
        None => true,
        Some((share_version, covers)) => share_version >= grant_version && !covers,
    }
}

// Rule — The configured total is owed an exhaustion check exactly when the grant has taken at least that many starts.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_exhaustion_limit_result(used_total, total, r)))]
pub fn guild_exhaustion_limit(used_total: u64, total: Option<u32>) -> Option<u32> {
    match total {
        Some(limit) if used_total >= u64::from(limit) => Some(limit),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidCredentialSource {
    Personal,
    OrganizationAllowed,
    Unspecified,
    OrganizationDenied,
}

// Rule — Denied sources rank last; among allowed sources prefer active, then personal, then organization, then unspecified.
#[cfg_attr(verus_keep_ghost, verus_spec(rank => ensures nyxid_service_rank_result(source, active, rank)))]
pub fn nyxid_service_rank(source: NyxidCredentialSource, active: bool) -> u8 {
    use NyxidCredentialSource::*;
    let priority = match source {
        Personal => 0,
        OrganizationAllowed => 1,
        Unspecified => 2,
        OrganizationDenied => return 6,
    };
    if active {
        priority
    } else {
        priority + 3
    }
}

// Rule — A listing is usable through one thousand rows inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nyxid_user_service_rows_result(rows, r)))]
pub fn nyxid_user_service_rows_allowed(rows: usize) -> bool {
    rows <= 1000
}

// Rule — Match the entire supplied endpoint byte prefix in order.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nyxid_path_prefix_result(bytes, prefix, r)))]
pub fn nyxid_path_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() >= prefix.len(), index <= prefix.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Only GET may repeat, and only for the two exact collection paths or a single nonempty credential path segment.
#[allow(
    clippy::byte_char_slices,
    reason = "Verus exposes the credential path prefix as literal scalar bytes to external clients"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nyxid_retry_endpoint_result(get, path, r)))]
pub fn nyxid_retry_endpoint(get: bool, path: &[u8]) -> Option<&'static str> {
    if !get {
        return None;
    }
    let services: &[u8] = b"/api/v1/user-services";
    if path.len() == services.len() && nyxid_path_prefix(path, services) {
        return Some("user_services");
    }
    let readiness: &[u8] = b"/api/v1/assistant/readiness";
    if path.len() == readiness.len() && nyxid_path_prefix(path, readiness) {
        return Some("readiness");
    }
    let keys: &[u8] = &[
        b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/',
    ];
    if path.len() <= keys.len() || !nyxid_path_prefix(path, keys) {
        return None;
    }
    let mut index = keys.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            get,
            !(path@ =~= b"/api/v1/user-services"@),
            !(path@ =~= b"/api/v1/assistant/readiness"@),
            keys@ =~= seq![b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/'],
            path.len() > keys.len(),
            keys.len() <= index <= path.len(),
            forall|i: int| 0 <= i < keys.len() ==> #[trigger] path@[i] == keys@[i],
            forall|i: int| keys.len() <= i < index ==> #[trigger] path@[i] != b'/',
        decreases path.len() - index,
    ))]
    while index < path.len() {
        if path[index] == b'/' {
            return None;
        }
        index += 1;
    }
    Some("credential")
}
