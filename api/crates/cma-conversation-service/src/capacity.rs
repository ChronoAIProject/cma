//! Read-only recovery checks for a published Agent attachment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_spec.rs");

// Rule — Only a positive generation and a positive fence can name a live connection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures can_observe_attachment_rule(generation, fence, result)))]
pub fn can_observe_attachment(generation: u64, fence: u64) -> bool {
    generation != 0 && fence != 0
}

// Rule — The current watermark must be unfenced and identify both counters exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_watermark_rule(generation, fence, watermark, result)))]
pub fn active_watermark(generation: u64, fence: u64, watermark: Option<(u64, u64, bool)>) -> bool {
    match watermark {
        Some((current, owner, revoked)) => !revoked && current == generation && owner == fence,
        None => false,
    }
}

// Rule — A live published task must match the exact conversation, generation and owner fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_entry_rule(conversation, generation, fence, entry, result)))]
pub fn active_entry(
    conversation: &str,
    generation: u64,
    fence: u64,
    entry: Option<(&str, u64, u64, bool, bool)>,
) -> bool {
    let Some((recorded, attached, owner, published, finished)) = entry else {
        return false;
    };
    published && !finished && recorded == conversation && attached == generation && owner == fence
}

// formal: core — Open a single snapshot after the nonzero gate and observe a task only under a current watermark. | capacity::active_watermark
pub fn recovery_attachment_is_active<S>(
    conversation: &str,
    generation: u64,
    fence: u64,
    lock: impl FnOnce() -> S,
    watermark: impl FnOnce(&S) -> Option<(u64, u64, bool)>,
    entry: impl FnOnce(&S) -> Option<(&str, u64, u64, bool, &tokio::task::AbortHandle)>,
) -> bool {
    if !can_observe_attachment(generation, fence) {
        return false;
    }
    let state = lock();
    if !active_watermark(generation, fence, watermark(&state)) {
        return false;
    }
    let observed = entry(&state).map(|(id, attached, owner, published, task)| {
        (
            id,
            attached,
            owner,
            published,
            published && task.is_finished(),
        )
    });
    active_entry(conversation, generation, fence, observed)
}
