//! Preserve the order of custody and live observations in the Agent registry.

use crate::live_recovery_selection::{
    live_recovery_attachment, published_connection_identity, reconnect_target_matches,
    AttachmentIdentity, AttachmentSlot, StagingOwner,
};
use crate::ownership::{exact_owner, OwnerStamp};
use cma_sandbox_domain::agent_operation_error::AgentRuntimeError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("live_registry_rules_spec.rs");

// Rule — The requested generation must match. An owner-scoped read additionally needs the same owner and its unfinished recording.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires registry_one_finished(expected_generation, generation, expected_owner, owner, is_finished),
    ensures registry_owner_ready_rule(expected_generation, generation, expected_owner, owner, is_finished, allowed),
))]
pub fn registry_owner_ready(
    expected_generation: u64,
    generation: u64,
    expected_owner: Option<OwnerStamp<'_>>,
    owner: Option<OwnerStamp<'_>>,
    is_finished: impl FnOnce() -> bool,
) -> bool {
    if generation != expected_generation {
        return false;
    }
    match expected_owner {
        None => true,
        Some(expected) => exact_owner(expected, owner) && !is_finished(),
    }
}

// Rule — Observe the writer only for a published entry and the owner only while that writer is live.
#[cfg_attr(verus_keep_ghost, verus_spec(available =>
    requires registry_one_publication_read(published, writer_live, owner_current),
    ensures registry_published_current_rule(published, writer_live, owner_current, available),
))]
pub fn registry_published_current(
    published: bool,
    writer_live: impl FnOnce() -> bool,
    owner_current: impl FnOnce() -> bool,
) -> bool {
    published && writer_live() && owner_current()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryLookup {
    Ready,
    MissingConnection,
    StaleManager,
}

// Rule — Only exact published identity reaches manager revalidation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires registry_one_current(expected, retained, published, owner_current),
    ensures registry_resolve_identity_rule(expected, retained, published, owner_current, result),
))]
pub fn registry_resolve_identity(
    expected: &str,
    retained: &str,
    published: bool,
    owner_current: impl FnOnce() -> bool,
) -> RegistryLookup {
    if !published_connection_identity(expected, retained, published) {
        return RegistryLookup::MissingConnection;
    }
    if !owner_current() {
        return RegistryLookup::StaleManager;
    }
    RegistryLookup::Ready
}

// Rule — An exact published target needs an open writer and current custody.
#[cfg_attr(verus_keep_ghost, verus_spec(available =>
    requires registry_one_target_read(expected, retained, published, writer_live, owner_current),
    ensures registry_target_available_rule(expected, retained, published, writer_live, owner_current, available),
))]
pub fn registry_target_available(
    expected: (&str, u64),
    retained: (&str, u64),
    published: bool,
    writer_live: impl FnOnce() -> bool,
    owner_current: impl FnOnce() -> bool,
) -> bool {
    published
        && writer_live()
        && reconnect_target_matches(expected, retained)
        && owner_current()
}

// Rule — Prune stale verified-attachment lock entries at the original size threshold.
#[cfg_attr(verus_keep_ghost, verus_spec(prune => ensures registry_prune_locks_rule(count, prune)))]
pub fn registry_prune_locks(count: usize) -> bool {
    count >= 64
}

// Rule — A cached weak lock survives pruning only while it has one or more strong references.
#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures registry_keep_lock_rule(strong, keep)))]
pub fn registry_keep_lock(strong: usize) -> bool {
    strong > 0
}

// Rule — A rollback removes only the exact staged attachment inserted by this receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(remove => ensures registry_rollback_staged_rule(inserted, expected, retained, remove)))]
pub fn registry_rollback_staged(
    inserted: bool,
    expected: AttachmentIdentity<'_>,
    retained: Option<AttachmentIdentity<'_>>,
) -> bool {
    match retained {
        Some(candidate) => inserted && live_recovery_attachment(expected, candidate, AttachmentSlot::Receipt),
        None => false,
    }
}

// Rule — The fence carries the requested generation, or the original watermark generation when none is supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(generation =>
    requires registry_one_watermark(requested, read_watermark),
    ensures registry_fence_generation_rule(requested, read_watermark, generation),
))]
pub fn registry_fence_generation(
    requested: Option<u64>,
    read_watermark: impl FnOnce() -> Option<u64>,
) -> u64 {
    if let Some(generation) = requested {
        generation
    } else {
        read_watermark().unwrap_or(0)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RegistrySettingsRead<Value> {
    Return(Result<Value, AgentRuntimeError>),
    Recover,
}

// Rule — A scoped settings lookup requests recovery only for a missing connection.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures registry_settings_read_rule(&observed, &next)))]
pub fn registry_settings_read<Value>(
    observed: Result<Value, AgentRuntimeError>,
) -> RegistrySettingsRead<Value> {
    match observed {
        Err(AgentRuntimeError::NotFound) => RegistrySettingsRead::Recover,
        result => RegistrySettingsRead::Return(result),
    }
}

// Rule — Only a completed wait can re-enter settings resolution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registry_settings_wait_rule(&wait, &result)))]
pub fn registry_settings_wait<Deadline>(
    wait: Result<(), Deadline>,
) -> Result<(), AgentRuntimeError> {
    match wait {
        Ok(()) => Ok(()),
        Err(_) => Err(AgentRuntimeError::NotFound),
    }
}

// Rule — A runtime fence request must carry a positive authority fence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures registry_runtime_fence_rule(fence, accepted)))]
pub fn registry_runtime_fence(fence: u64) -> bool {
    fence != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RegistryStageOwner<Handle> {
    Local,
    Adopting,
    Compare { retained: Handle, requested: Handle },
    Unavailable,
}

// Rule — Only an observed current owner may adopt or be compared with a retained owner.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures registry_stage_owner_rule(&observed, &incoming, &next)))]
pub fn registry_stage_owner<Handle>(
    observed: Option<Handle>,
    incoming: Option<(Handle, bool)>,
) -> RegistryStageOwner<Handle> {
    match (observed, incoming) {
        (None, None) => RegistryStageOwner::Local,
        (None, Some((_, true))) => RegistryStageOwner::Adopting,
        (Some(retained), Some((requested, true))) => {
            RegistryStageOwner::Compare { retained, requested }
        }
        _ => RegistryStageOwner::Unavailable,
    }
}

// Rule — Reuse consults the same recording's task. Replacement checks the former owner before comparing its token.
#[cfg_attr(verus_keep_ghost, verus_spec(owner =>
    requires registry_one_related_owner(same_handle, reuse, finished, former_current),
    ensures registry_related_owner_rule(same_handle, reuse, old, new, finished, former_current, owner),
))]
pub fn registry_related_owner(
    same_handle: bool,
    reuse: bool,
    old: OwnerStamp<'_>,
    new: OwnerStamp<'_>,
    finished: impl FnOnce() -> bool,
    former_current: impl FnOnce() -> bool,
) -> StagingOwner {
    if same_handle {
        StagingOwner::Same {
            task_finished: if reuse { Some(finished()) } else { None },
        }
    } else {
        let current = former_current();
        StagingOwner::Different {
            former_current: current,
            same_token: !current && exact_owner(old, Some(new)),
        }
    }
}

// Rule — The next receipt nonce is the exact successor when the counter can advance.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures registry_next_nonce_rule(previous, next)))]
pub fn registry_next_nonce(previous: u64) -> Option<u64> {
    previous.checked_add(1)
}

// Rule — A closed receiver exposes no input writer. An open receiver exposes its original writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registry_open_writer_rule(closed, writer, result)))]
pub fn registry_open_writer<Writer>(closed: bool, writer: &Writer) -> Option<&Writer> {
    if closed {
        None
    } else {
        Some(writer)
    }
}
