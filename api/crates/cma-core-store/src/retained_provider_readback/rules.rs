//! Exact persisted counter rules for Pause and Revive provider readback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredCounter {
    Missing,
    InvalidType,
    Signed(i64),
}

/// Older rows without an attempt represent attempt zero. Generation is required.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_provider_counter_binding(attempt, generation, expected_attempt, expected_generation, accepted)))]
pub fn retained_provider_counters_match(
    attempt: StoredCounter,
    generation: StoredCounter,
    expected_attempt: u32,
    expected_generation: u64,
) -> bool {
    let attempt = match attempt {
        StoredCounter::Missing => 0,
        StoredCounter::Signed(value) if value >= 0 => value as u64,
        _ => return false,
    };
    match generation {
        StoredCounter::Signed(value) if value >= 0 => {
            attempt == expected_attempt as u64 && value as u64 == expected_generation
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitAction {
    Suspend,
    Resume,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderPermit<'a> {
    pub operation_id: &'a str,
    pub action: PermitAction,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub controller_uid: &'a str,
    pub resource_version: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedProviderPermit<'a> {
    pub operation_id: &'a str,
    pub action: PermitAction,
    pub runtime_id: &'a str,
    pub generation: Option<u64>,
    pub controller_uid: &'a str,
}

/// Reuse the original permit only for the exact effect and provider identity.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures provider_permit_binding(permit, expected, accepted)))]
pub fn provider_permit_matches(
    permit: &ProviderPermit<'_>,
    expected: &ExpectedProviderPermit<'_>,
) -> bool {
    let action_matches = matches!(
        (&permit.action, &expected.action),
        (PermitAction::Suspend, PermitAction::Suspend)
            | (PermitAction::Resume, PermitAction::Resume)
    );
    permit.operation_id == expected.operation_id
        && action_matches
        && permit.runtime_id == expected.runtime_id
        && Some(permit.generation) == expected.generation
        && permit.controller_uid == expected.controller_uid
        && !permit.resource_version.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RevivePublication<'a> {
    pub payload: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub generation: u64,
    pub image: Option<&'a str>,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedRevivePublication<'a> {
    pub payload: &'a str,
    pub runtime: &'a str,
    pub previous_boot: Option<&'a str>,
    pub generation: u64,
    pub image: &'a str,
    pub home: Option<&'a str>,
}

/// Publication must be for the same retained runtime on a different boot.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_publication_rule(observed, expected, accepted)))]
pub fn revive_publication_matches(
    observed: &RevivePublication<'_>,
    expected: &ExpectedRevivePublication<'_>,
) -> bool {
    let reuses_previous_boot = match expected.previous_boot {
        Some(boot) => observed.boot == boot,
        None => false,
    };
    let image_matches = match observed.image {
        Some(image) => image == expected.image,
        None => false,
    };
    let home_matches = match expected.home {
        Some(home) => observed.home == home,
        None => false,
    };
    observed.payload == expected.payload
        && observed.runtime == expected.runtime
        && !reuses_previous_boot
        && observed.generation == expected.generation
        && image_matches
        && home_matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LossRollbackPath {
    Refused,
    Unlaunched,
    Dispatched,
}

/// Any dispatch or permit key, including BSON null, uses the dispatched path.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures loss_rollback_path_rule(phase, receipt, dispatch_present, permit_present, suspend_present, path)))]
pub fn loss_rollback_path(
    phase: Option<&str>,
    receipt: Option<&str>,
    dispatch_present: bool,
    permit_present: bool,
    suspend_present: bool,
) -> LossRollbackPath {
    if !matches!(phase, Some(phase) if phase == "fencing_rollback") || receipt.is_none() {
        LossRollbackPath::Refused
    } else if dispatch_present || permit_present || suspend_present {
        LossRollbackPath::Dispatched
    } else {
        LossRollbackPath::Unlaunched
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UnlaunchedLossRollback<'a> {
    pub cause: Option<&'a str>,
    pub stored_image: Option<&'a str>,
    pub source_image: &'a str,
    pub source_generation: Option<u64>,
    pub home_generation: u64,
    pub high_water: u64,
}

/// An unlaunched rollback retains the stopped predecessor's generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures unlaunched_loss_rollback_rule(facts, accepted)))]
pub fn unlaunched_loss_rollback_matches(facts: &UnlaunchedLossRollback<'_>) -> bool {
    matches!(facts.cause, Some(cause) if cause == "deadline")
        && matches!(facts.stored_image, Some(image) if image == facts.source_image)
        && facts.source_generation == Some(facts.home_generation)
        && facts.home_generation < facts.high_water
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DispatchedLossRollback<'a> {
    pub high_water: u64,
    pub stopped_generation: Option<u64>,
    pub stopped_boot: Option<&'a str>,
    pub stopped_runtime: &'a str,
    pub home_generation: u64,
    pub home_identity: &'a str,
    pub dispatch_home: &'a str,
    pub dispatch_boot: &'a str,
    pub dispatch_runtime: &'a str,
    pub permit_runtime: &'a str,
    pub permit_action: PermitAction,
    pub permit_generation: u64,
}

/// The original Resume permit identifies an earlier generation of the stopped runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures dispatched_loss_rollback_rule(facts, accepted)))]
pub fn dispatched_loss_rollback_matches(facts: &DispatchedLossRollback<'_>) -> bool {
    facts.stopped_generation == Some(facts.high_water)
        && facts.stopped_boot.is_none()
        && facts.home_generation == facts.high_water
        && facts.home_identity == facts.dispatch_home
        && !facts.dispatch_boot.is_empty()
        && facts.stopped_runtime == facts.dispatch_runtime
        && facts.permit_runtime == facts.dispatch_runtime
        && matches!(facts.permit_action, PermitAction::Resume)
        && facts.permit_generation < facts.high_water
}

/// A committed renewal advances the credential authority by exactly one generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_credential_generation_rule(current, admitted, accepted)))]
pub fn revive_credential_generation_matches(current: u64, admitted: u64) -> bool {
    current.checked_add(1) == Some(admitted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProviderClaimVersion<'a> {
    pub uid: &'a str,
    pub resource_version: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveAllocation<'a> {
    pub allocation_id: &'a str,
    pub generation: u64,
    pub claim: Option<ProviderClaimVersion<'a>>,
    pub controller_uid: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedReviveSource<'a> {
    pub allocation_id: &'a str,
    pub runtime_present: bool,
    pub generation_high_water: u64,
    pub binding_generation: Option<u64>,
    pub home_source_generation: u64,
    pub claim: ProviderClaimVersion<'a>,
    pub controller_uid: &'a str,
}

/// Qualify the retained predecessor and its native claim for this exact Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_source_authority_rule(retained, requested, accepted)))]
pub fn revive_source_authority_matches(
    retained: &RetainedReviveSource<'_>,
    requested: &ReviveAllocation<'_>,
) -> bool {
    let claim_matches = match requested.claim {
        Some(claim) => {
            claim.uid == retained.claim.uid
                && claim.resource_version == retained.claim.resource_version
        }
        None => false,
    };
    let controller_matches = match requested.controller_uid {
        Some(uid) => uid == retained.controller_uid,
        None => true,
    };
    !retained.runtime_present
        && retained.generation_high_water == requested.generation
        && retained.binding_generation == Some(retained.home_source_generation)
        && retained.home_source_generation < requested.generation
        && requested.allocation_id == retained.allocation_id
        && claim_matches
        && controller_matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedPauseSource<'a> {
    pub runtime_id: &'a str,
    pub boot_id: Option<&'a str>,
    pub home_identity: &'a str,
    pub binding_generation: Option<u64>,
    pub generation_high_water: u64,
    pub runtime_image: &'a str,
    pub stored_image: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseReplayTarget<'a> {
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
    pub generation: u64,
}

/// A Suspend permit can only be replayed for the retained runtime and its Home.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures pause_source_authority_rule(retained, target, accepted)))]
pub fn pause_source_authority_matches(
    retained: &RetainedPauseSource<'_>,
    target: &PauseReplayTarget<'_>,
) -> bool {
    retained.runtime_id == target.runtime_id
        && matches!(retained.boot_id, Some(boot) if boot == target.boot_id)
        && retained.home_identity == target.home_identity
        && retained.binding_generation == Some(target.generation)
        && retained.generation_high_water == target.generation
        && matches!(retained.stored_image, Some(image) if image == retained.runtime_image)
}

/// Rule — A renewal names the exact successor of the stored credential generation. The last generation has none.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_credential_generation_rule(stored, next)))]
pub fn next_credential_generation(stored: u64) -> Option<u64> {
    stored.checked_add(1)
}

/// The records of a settled rollback that can be compared.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LossRollbackEvidence<S, H, D, P> {
    Incomplete,
    Unlaunched {
        source: S,
        home: H,
    },
    Dispatched {
        source: S,
        home: H,
        dispatch: D,
        permit: P,
    },
}

/// Rule — Every rollback path needs its source and Home. The dispatched path also needs its dispatch and permit.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence =>
    ensures loss_rollback_evidence_rule(path, source, home, dispatch, permit, evidence)
))]
pub fn loss_rollback_evidence<S, H, D, P>(
    path: LossRollbackPath,
    source: Option<S>,
    home: Option<H>,
    dispatch: Option<D>,
    permit: Option<P>,
) -> LossRollbackEvidence<S, H, D, P> {
    match (path, source, home, dispatch, permit) {
        (LossRollbackPath::Unlaunched, Some(source), Some(home), _, _) => {
            LossRollbackEvidence::Unlaunched { source, home }
        }
        (LossRollbackPath::Dispatched, Some(source), Some(home), Some(dispatch), Some(permit)) => {
            LossRollbackEvidence::Dispatched {
                source,
                home,
                dispatch,
                permit,
            }
        }
        _ => LossRollbackEvidence::Incomplete,
    }
}

// Rule — A permit to resume is checked as resume, the other one as suspend.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provider_permit_action_rule(resume, action)))]
pub fn provider_permit_action(resume: bool) -> PermitAction {
    if resume {
        PermitAction::Resume
    } else {
        PermitAction::Suspend
    }
}
