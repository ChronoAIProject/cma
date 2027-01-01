//! Operation-specific authority and limits for Hosted runtime requests.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("adapter_access_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Unsupported,
    Stale,
    Ready,
}

// Rule — The retained receiver and the addressed sandbox generation must coincide.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_scope_rule(stored, request, result)))]
pub fn runtime_scope(stored: (&str, u64), request: (&str, u64)) -> bool {
    request.0 == stored.0 && request.1 == stored.1
}

// Rule — Report absent support first. Supported access requires the same ready boot with no restore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_readiness_rule(enabled, observed, requested, credentials, restoring, result)))]
pub fn readiness(
    enabled: bool,
    observed: &str,
    requested: &str,
    credentials: bool,
    restoring: bool,
) -> Readiness {
    if !enabled {
        Readiness::Unsupported
    } else if observed != requested || !credentials || restoring {
        Readiness::Stale
    } else {
        Readiness::Ready
    }
}

// Rule — A read has a positive byte budget up to the inclusive Wire maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_budget_rule(requested, limit, result)))]
pub fn read_budget(requested: u64, limit: u64) -> bool {
    requested != 0 && requested <= limit
}

// Rule — A mutation may name a file, never the home root.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_target_rule(path, result)))]
pub fn file_target(path: &str) -> bool {
    !path.is_empty()
}

// Rule — A conditional write preserves the old allowance for either case of hexadecimal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_compare_digest_rule(expected, result)))]
pub fn write_digest(expected: Option<&str>) -> bool {
    let Some(text) = expected else {
        return true;
    };
    let bytes = text.as_bytes();
    bytes.len() == 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == file_hex(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte) || (b'A'..=b'F').contains(byte)
    )
}

// Rule — A returned Workspace must be from the exact admitted lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_lineage_rule(expected, returned, result)))]
pub fn workspace_lineage(expected: &str, returned: &str) -> bool {
    expected == returned
}

// Rule — Purge receipts name the admitted slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_slot_rule(requested, returned, result)))]
pub fn purge_slot(requested: &str, returned: &str) -> bool {
    requested == returned
}

// Rule — Stop receipts prove the exact slot has no process left.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_slot_rule(requested, returned, live, result)))]
pub fn stopped_slot(requested: &str, returned: &str, live: u32) -> bool {
    requested == returned && live == 0
}

// Rule — Both components of the retained Agent identity must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_lineage_rule(expected, actual, result)))]
pub fn restart_lineage(expected: (&str, &str), actual: (&str, &str)) -> bool {
    expected.0 == actual.0 && expected.1 == actual.1
}

// Rule — Context recovery needs a positive sequence and no simultaneous prompt recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_recovery_rule(sequence, prompt, result)))]
pub fn context_recovery(sequence: Option<u64>, prompt: bool) -> bool {
    match sequence {
        None => true,
        Some(seq) => seq != 0 && !prompt,
    }
}

// Rule — If a request binds a retained conversation, it must bind the admitted one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_scope_rule(session, requested, fence, result)))]
pub fn attachment_scope(session: &str, requested: Option<&str>, fence: u64) -> bool {
    if fence == 0 {
        return false;
    }
    match requested {
        Some(id) => session == id,
        None => true,
    }
}

// Rule — An attachment receipt must echo the original conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_receipt_rule(session, observed, result)))]
pub fn attachment_receipt(session: &str, observed: Option<&str>) -> bool {
    match observed {
        Some(id) => session == id,
        None => false,
    }
}

// Rule — Hosted retains nonempty conversation IDs no longer than 512 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_size_rule(size, result)))]
pub fn conversation_size(size: usize) -> bool {
    size != 0 && size <= 512
}

// Rule — Accept a newer generation of the same sandbox under identical custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_successor_rule(previous, next, old, new, credential, directory, volume, result)))]
pub fn retained_successor(
    previous: &str,
    next: &str,
    old: u64,
    new: u64,
    credential: bool,
    directory: bool,
    volume: bool,
) -> bool {
    previous == next && old < new && credential && directory && volume
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheAttachment {
    Insert,
    Keep,
    Refuse,
}

// Rule — Insert an absent runtime, retain an identical entry, and replace a different entry only for an admitted successor adoption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_attachment_rule(observed, adopting, result)))]
pub fn cache_attachment(observed: Option<(bool, bool)>, adopting: bool) -> CacheAttachment {
    match observed {
        None => CacheAttachment::Insert,
        Some((true, _)) => CacheAttachment::Keep,
        Some((false, true)) if adopting => CacheAttachment::Insert,
        Some(_) => CacheAttachment::Refuse,
    }
}

// Rule — Fence the exact runtime, generation and requested action with both provider preconditions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transition_identity_rule(runtime, admitted, generation, expected, action_matches, controller, version, result)))]
pub fn transition_identity(
    runtime: &str,
    admitted: &str,
    generation: u64,
    expected: u64,
    action_matches: bool,
    controller: &str,
    version: &str,
) -> bool {
    runtime == admitted
        && generation == expected
        && action_matches
        && !controller.is_empty()
        && !version.is_empty()
}

// Rule — A successor advances the generation and retains the allowed specification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transition_successor_rule(before, after, allowed, result)))]
pub fn transition_successor(before: u64, after: u64, allowed: bool) -> bool {
    after > before && allowed
}

// Rule — Only the exact original receipt and delete operation can authorize forgetting a runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finality_scope_rule(same_receipt, expected, actual, result)))]
pub fn finality_scope(same_receipt: bool, expected: &str, actual: &str) -> bool {
    same_receipt && actual == expected
}

// Rule — Retirement requires the exact retained Home, with its original missing-Home refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_home_rule(home, result)))]
pub fn retirement_home<T>(home: Option<T>) -> Result<T, &'static str> {
    match home {
        Some(original) => Ok(original),
        None => Err("retirement requires the original home"),
    }
}

// Rule — A retirement challenge belongs to the original handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_target_rule(requested, receiver, result)))]
pub fn retirement_target(requested: &str, receiver: &str) -> bool {
    requested == receiver
}

// Rule — Correlate a suspended runtime with the admitted controller and resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_evidence_rule(runtime, admitted, observed, expected, controller, owner, result)))]
pub fn suspend_evidence(
    runtime: &str,
    admitted: &str,
    observed: &str,
    expected: &str,
    controller: Option<&str>,
    owner: &str,
) -> bool {
    runtime == admitted
        && observed == expected
        && match controller {
            Some(uid) => uid == owner,
            None => false,
        }
}

// Rule — Retained startup requires an explicit image, including when there is no deployment default.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_image_rule(expected, target, generation, image, result)))]
pub fn retained_image(expected: u64, target: &str, generation: u64, image: Option<&str>) -> bool {
    match image {
        Some(actual) => generation == expected && actual == target,
        None => false,
    }
}

// Rule — An archive upload commits only the identical returned digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_echo_rule(expected, actual, result)))]
pub fn archive_echo(expected: &str, actual: &str) -> bool {
    expected == actual
}
