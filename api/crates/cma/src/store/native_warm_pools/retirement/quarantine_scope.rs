//! Fail-closed target scoping for quarantined Sandbox records during retirement.
//!
//! A quarantined Sandbox cannot be trusted via full aggregate decoding, so this
//! module inspects its raw BSON fields directly and only exempts a retiring
//! warm-pool target when the document affirmatively proves zero dependency on
//! that target. Any missing, malformed, conflicting, or in-flight state keeps
//! the global hold (`true`).

use layer2_core::sandbox::store::RuntimeMigrationAdmissionBasis;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCustomRuntimeState, SandboxHome, SandboxHomeRecovery, SandboxNativePool,
    SandboxRuntimeUpdateState, SandboxStatus,
};
use layer2_core::{seconds_from_rfc3339, SandboxId};
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolClaim};
use mongodb::bson::{deserialize_from_bson, Bson, Document};

use crate::warm_pools::PoolTarget;

const BLOCKING_LIFECYCLE_FIELDS: &[&str] = &[
    "operation",
    "runtime_provision",
    "failed_provision",
    "unpublished_recovery",
    "checkpoint_capture",
    "background_checkpoint",
    "home_restore",
];

/// Returns `true` when the quarantined Sandbox document must hold `target` as
/// `QuarantinedSandbox`, and `false` only when it affirmatively proves zero
/// dependency on `target`.
pub(super) fn quarantined_blocks_target(document: &Document, target: &PoolTarget) -> bool {
    let Ok(record) = document.get_document("record") else {
        return true;
    };
    let Some(sandbox_id) = consistent_non_empty_str(document, record, "_id", "id") else {
        return true;
    };
    let Some(owner) = consistent_non_empty_str(document, record, "owner", "owner") else {
        return true;
    };
    let Some(status) = consistent_settled_status(document, record) else {
        return true;
    };
    let Ok(lifecycle) = record.get_document("lifecycle") else {
        return true;
    };
    if lifecycle_has_unresolved_state(record, lifecycle, sandbox_id, owner, target) {
        return true;
    }
    let Ok(runtime) = decode_optional_runtime(record, "runtime") else {
        return true;
    };
    let Ok(suspended_runtime) = decode_optional_runtime(lifecycle, "suspended_runtime") else {
        return true;
    };
    if runtime_bindings_conflict_or_match(document, status, &runtime, &suspended_runtime, target) {
        return true;
    }
    if profile_image_invalid_or_matches(record, target) {
        return true;
    }
    home_blocks_target(
        lifecycle,
        sandbox_id,
        status,
        runtime.is_some(),
        suspended_runtime.is_some(),
        target,
    )
}

fn consistent_non_empty_str<'a>(
    document: &Document,
    record: &'a Document,
    top_key: &str,
    record_key: &str,
) -> Option<&'a str> {
    let value = record.get_str(record_key).ok()?;
    if value.trim().is_empty() {
        return None;
    }
    if let Some(top) = document.get(top_key) {
        if top.as_str() != Some(value) {
            return None;
        }
    }
    Some(value)
}

fn consistent_settled_status(document: &Document, record: &Document) -> Option<SandboxStatus> {
    let status = decode_status(record.get("status")?)?;
    if document
        .get("status")
        .is_some_and(|top| decode_status(top) != Some(status))
    {
        return None;
    }
    matches!(
        status,
        SandboxStatus::Active
            | SandboxStatus::Paused
            | SandboxStatus::Failed
            | SandboxStatus::Retiring
            | SandboxStatus::Retired
    )
    .then_some(status)
}

fn decode_status(value: &Bson) -> Option<SandboxStatus> {
    if !matches!(value, Bson::String(_)) {
        return None;
    }
    deserialize_from_bson::<SandboxStatus>(value.clone()).ok()
}

fn lifecycle_has_unresolved_state(
    record: &Document,
    lifecycle: &Document,
    sandbox_id: &str,
    owner: &str,
    target: &PoolTarget,
) -> bool {
    if BLOCKING_LIFECYCLE_FIELDS
        .iter()
        .any(|field| is_present_non_null(lifecycle, field))
    {
        return true;
    }
    if let Some(attempted) = present_non_null(lifecycle, "unpublished_recovery_attempted") {
        if attempted != &Bson::Boolean(false) {
            return true;
        }
    }
    if let Some(superseded) = present_non_null(lifecycle, "superseded_homes") {
        if !matches!(superseded, Bson::Array(items) if items.is_empty()) {
            return true;
        }
    }
    runtime_update_blocks(record, lifecycle, sandbox_id, owner)
        || custom_runtime_blocks(lifecycle, sandbox_id, owner, target)
        || migration_admission_blocks(lifecycle, target)
}

fn valid_runtime_update_version(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

fn runtime_update_blocks(
    record: &Document,
    lifecycle: &Document,
    sandbox_id: &str,
    owner: &str,
) -> bool {
    let Some(raw) = present_non_null(lifecycle, "runtime_update") else {
        return false;
    };
    let Ok(state) = deserialize_from_bson::<SandboxRuntimeUpdateState>(raw.clone()) else {
        return true;
    };
    if seconds_from_rfc3339(&state.checked_at).is_none()
        || !valid_runtime_update_version(&state.observed_version)
    {
        return true;
    }
    let Some(request) = &state.request else {
        return false;
    };
    let (Some(started_at), Some(completed_at)) = (&request.started_at, &request.completed_at)
    else {
        return true;
    };
    if !valid_runtime_update_version(&request.target_version)
        || seconds_from_rfc3339(&request.requested_at).is_none()
        || seconds_from_rfc3339(started_at).is_none()
        || seconds_from_rfc3339(completed_at).is_none()
        || request.failure.is_some()
    {
        return true;
    }
    if let Some(transition) = &request.retained_transition {
        if transition.request.sandbox_id.as_str() != sandbox_id
            || transition.request.owner.as_str() != owner
            || request.automatic
            || request.target_version != transition.request.target_image
            || transition.successor_generation <= transition.request.predecessor.generation
            || bson_u64(record.get("revision"))
                .is_none_or(|revision| transition.request.expected_revision >= revision)
            || bson_u64(lifecycle.get("runtime_generation_high_water"))
                .is_none_or(|high_water| transition.successor_generation > high_water)
        {
            return true;
        }
    }
    false
}

fn custom_runtime_blocks(
    lifecycle: &Document,
    sandbox_id: &str,
    owner: &str,
    target: &PoolTarget,
) -> bool {
    let Some(raw) = present_non_null(lifecycle, "custom_runtime") else {
        return false;
    };
    let Ok(state) = deserialize_from_bson::<SandboxCustomRuntimeState>(raw.clone()) else {
        return true;
    };
    if state
        .completed_at
        .as_deref()
        .is_none_or(|at| seconds_from_rfc3339(at).is_none())
        || state.source_generation == 0
        || bson_u64(lifecycle.get("runtime_generation_high_water"))
            .is_none_or(|high_water| state.source_generation > high_water)
        || state.migration.expected_image == state.migration.target_image
        || state.effective_image != state.migration.target_image
        || state.migration.origin.sandbox_id.as_str() != sandbox_id
        || state.migration.origin.owner.as_str() != owner
    {
        return true;
    }
    let target_image = target.plan.spec.image.uri.as_str();
    [
        state.effective_image.as_str(),
        state.migration.target_image.as_str(),
        state.migration.expected_image.as_str(),
        state.migration.origin.profile_image.as_str(),
    ]
    .into_iter()
    .any(|image| image.trim().is_empty() || image == target_image)
        || state
            .admission_basis
            .as_deref()
            .is_some_and(|basis| migration_basis_matches_target(basis, target_image))
}

fn migration_admission_blocks(lifecycle: &Document, target: &PoolTarget) -> bool {
    let Some(raw) = present_non_null(lifecycle, "runtime_migration_admission") else {
        return false;
    };
    let Ok(basis) = deserialize_from_bson::<RuntimeMigrationAdmissionBasis>(raw.clone()) else {
        return true;
    };
    migration_basis_matches_target(&basis, &target.plan.spec.image.uri)
}

fn migration_basis_matches_target(
    basis: &RuntimeMigrationAdmissionBasis,
    target_image: &str,
) -> bool {
    basis.approved_target.trim().is_empty()
        || basis.approved_target == target_image
        || basis.source_runtime.as_ref().is_some_and(|runtime| {
            runtime.runtime_version.trim().is_empty() || runtime.runtime_version == target_image
        })
        || basis
            .earlier_admissions
            .iter()
            .any(|earlier| migration_basis_matches_target(earlier, target_image))
}

fn decode_optional_runtime(document: &Document, field: &str) -> Result<Option<RuntimeBinding>, ()> {
    let Some(raw) = present_non_null(document, field) else {
        return Ok(None);
    };
    let binding = deserialize_from_bson::<RuntimeBinding>(raw.clone()).map_err(|_| ())?;
    if binding.runtime_version.trim().is_empty() || binding.runtime_id.trim().is_empty() {
        return Err(());
    }
    Ok(Some(binding))
}

fn runtime_bindings_conflict_or_match(
    document: &Document,
    status: SandboxStatus,
    runtime: &Option<RuntimeBinding>,
    suspended_runtime: &Option<RuntimeBinding>,
    target: &PoolTarget,
) -> bool {
    if runtime.is_some() && (suspended_runtime.is_some() || status == SandboxStatus::Paused) {
        return true;
    }
    if let Some(top_rv) = document.get("runtime_version") {
        let valid = match (top_rv, runtime.as_ref()) {
            (Bson::Null, None) => true,
            (Bson::String(actual), Some(binding)) => actual == &binding.runtime_version,
            _ => false,
        };
        if !valid {
            return true;
        }
    }
    let target_image = target.plan.spec.image.uri.as_str();
    runtime
        .iter()
        .chain(suspended_runtime.iter())
        .any(|binding| binding.runtime_version == target_image)
}

fn profile_image_invalid_or_matches(record: &Document, target: &PoolTarget) -> bool {
    let Ok(profile) = record.get_document("profile") else {
        return true;
    };
    let Ok(content) = profile.get_document("content") else {
        return true;
    };
    match content.get("runtime_image") {
        None | Some(Bson::Null) => false,
        Some(Bson::String(image)) => {
            image.trim().is_empty() || image == &target.plan.spec.image.uri
        }
        Some(_) => true,
    }
}

fn home_blocks_target(
    lifecycle: &Document,
    sandbox_id: &str,
    status: SandboxStatus,
    has_runtime: bool,
    has_suspended_runtime: bool,
    target: &PoolTarget,
) -> bool {
    let Some(raw_home) = present_non_null(lifecycle, "home") else {
        return is_present_non_null(lifecycle, "home_recovery")
            || !(status == SandboxStatus::Retired && !has_runtime && !has_suspended_runtime);
    };
    let Ok(home) = deserialize_from_bson::<SandboxHome>(raw_home.clone()) else {
        return true;
    };
    if home.validate(&SandboxId(sandbox_id.to_owned())).is_err()
        || (has_runtime && home.attachment().is_none())
        || (home.released && !matches!(status, SandboxStatus::Retiring | SandboxStatus::Retired))
        || (status == SandboxStatus::Retired && !home.released)
    {
        return true;
    }
    if home.released {
        return has_runtime
            || has_suspended_runtime
            || is_present_non_null(lifecycle, "home_recovery")
            || home.native_pool.as_deref().is_some_and(|native| {
                !native.cleaned
                    || native.cleanup.is_none()
                    || native_pool_allocation_unresolved(&home, native)
            });
    }
    let Some(native) = home.native_pool.as_deref() else {
        return true;
    };
    native.cleaned
        || native.cleanup.is_some()
        || native_pool_allocation_unresolved(&home, native)
        || home_recovery_blocks(lifecycle, status, &home)
        || pool_blocks_target(&native.request.pool, target)
}

fn claim_identity_invalid(claim: &NativePoolClaim, native: &SandboxNativePool) -> bool {
    claim.request != native.request
        || claim.name.trim().is_empty()
        || claim.uid.trim().is_empty()
        || claim.resource_version.trim().is_empty()
        || claim
            .sandbox_name
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
}

fn claims_disagree(expected: &NativePoolClaim, observed: &NativePoolClaim) -> bool {
    observed.uid != expected.uid
        || observed.name != expected.name
        || (expected.sandbox_name.is_some() && observed.sandbox_name != expected.sandbox_name)
}

fn native_pool_allocation_unresolved(home: &SandboxHome, native: &SandboxNativePool) -> bool {
    if native.claim.is_none() && !native.cleaned {
        return true;
    }
    if native
        .claim
        .as_ref()
        .is_some_and(|claim| claim_identity_invalid(claim, native))
    {
        return true;
    }
    if let Some(cleanup) = &native.cleanup {
        if cleanup
            .claim
            .as_ref()
            .is_some_and(|claim| claim_identity_invalid(claim, native))
            || native.claim.as_ref().is_some_and(|claim| {
                cleanup
                    .claim
                    .as_ref()
                    .is_none_or(|observed| claims_disagree(claim, observed))
            })
        {
            return true;
        }
    }
    home.receipt
        .as_ref()
        .and_then(|receipt| receipt.native_authority.as_deref())
        .is_some_and(|origin| {
            claim_identity_invalid(&origin.claim, native)
                || native
                    .claim
                    .as_ref()
                    .is_some_and(|claim| claims_disagree(claim, &origin.claim))
                || native.cleanup.as_ref().is_some_and(|cleanup| {
                    cleanup
                        .claim
                        .as_ref()
                        .is_none_or(|observed| claims_disagree(&origin.claim, observed))
                })
        })
}

/// A settled `Paused` native-home Sandbox retains `home_recovery` pointing at
/// its own bound home attachment (`resume_pause: None`). Accept that exact
/// settled identity match; fail closed for any other status or mismatch.
fn home_recovery_blocks(lifecycle: &Document, status: SandboxStatus, home: &SandboxHome) -> bool {
    let Some(raw) = present_non_null(lifecycle, "home_recovery") else {
        return false;
    };
    if status != SandboxStatus::Paused {
        return true;
    }
    let Ok(recovery) = deserialize_from_bson::<SandboxHomeRecovery>(raw.clone()) else {
        return true;
    };
    let Some(high_water) = bson_u64(lifecycle.get("runtime_generation_high_water")) else {
        return true;
    };
    if recovery.resume_pause.is_some()
        || recovery.source_generation == 0
        || recovery.source_generation > high_water
    {
        return true;
    }
    home.attachment()
        .and_then(|attachment| attachment.identity().ok())
        .is_none_or(|identity| recovery.home_identity != identity)
}

fn pool_blocks_target(pool: &NativePoolBinding, target: &PoolTarget) -> bool {
    if [
        pool.uid.as_str(),
        pool.name.as_str(),
        pool.template_name.as_str(),
        pool.template_uid.as_str(),
        pool.config_sha256.as_str(),
        pool.spec.image.uri.as_str(),
    ]
    .into_iter()
    .any(|value| value.trim().is_empty())
    {
        return true;
    }
    if pool.config_sha256 == target.plan.config_sha256
        || pool.spec.image.uri == target.plan.spec.image.uri
    {
        return true;
    }
    target.binding.as_ref().is_some_and(|binding| {
        binding.uid == pool.uid
            || binding.name == pool.name
            || binding.template_name == pool.template_name
            || (!binding.template_uid.is_empty() && binding.template_uid == pool.template_uid)
    })
}

fn present_non_null<'a>(document: &'a Document, field: &str) -> Option<&'a Bson> {
    document
        .get(field)
        .filter(|value| !matches!(value, Bson::Null))
}

fn is_present_non_null(document: &Document, field: &str) -> bool {
    present_non_null(document, field).is_some()
}

fn bson_u64(value: Option<&Bson>) -> Option<u64> {
    match value {
        Some(Bson::Int64(number)) => u64::try_from(*number).ok(),
        Some(Bson::Int32(number)) => u64::try_from(*number).ok(),
        _ => None,
    }
}
