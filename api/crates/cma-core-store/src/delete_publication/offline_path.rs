//! Admit the original single-component Agent home slot for offline cleanup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("offline_path_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures offline_delete_slot_rule(slot@, valid)))]
pub fn offline_delete_slot(slot: &[u8]) -> bool {
    if slot.is_empty()
        || (slot.len() == 1 && slot[0] == b'.')
        || (slot.len() == 2 && slot[0] == b'.' && slot[1] == b'.')
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slot.len(),
            !slot.is_empty(),
            !(slot.len() == 1 && slot@[0] == b'.'),
            !(slot.len() == 2 && slot@[0] == b'.' && slot@[1] == b'.'),
            forall |i: int| 0 <= i < index ==> slot@[i] != b'/',
        decreases slot.len() - index,
    ))]
    while index < slot.len() {
        if slot[index] == b'/' {
            return false;
        }
        index += 1;
    }
    true
}

use cma_sandbox_domain::status::WorktreeStatus;

/// Which paths the offline settlement can retire from the original snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OfflineDeletePaths<'a, K> {
    InvalidAgentSlot,
    CheckRemovedCheckout(Option<K>),
    InvalidWorktreeIdentity,
    MissingReadyWorktree,
    AgentHome,
    AgentHomeAndWorktree { key: K, path: &'a str },
}

/// Rule — Qualify the Agent slot first. An already removed checkout requires
/// its original evidence. A retained key must name the exact checkout path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    offline_delete_paths_result(slot@, status, worktree_key, path, expected_path, result),
))]
pub fn offline_delete_paths<'a, K>(
    slot: &[u8],
    status: WorktreeStatus,
    worktree_key: Option<(&[u8], K)>,
    path: &'a str,
    expected_path: &str,
) -> OfflineDeletePaths<'a, K> {
    if !offline_delete_slot(slot) {
        return OfflineDeletePaths::InvalidAgentSlot;
    }
    if matches!(status, WorktreeStatus::Removed) {
        let retained = match worktree_key {
            Some((_, key)) => Some(key),
            None => None,
        };
        return OfflineDeletePaths::CheckRemovedCheckout(retained);
    }
    match worktree_key {
        Some((bytes, key)) if crate::rules::lower_hex_64(bytes) && path == expected_path => {
            OfflineDeletePaths::AgentHomeAndWorktree { key, path }
        }
        Some(_) => OfflineDeletePaths::InvalidWorktreeIdentity,
        None if matches!(status, WorktreeStatus::Ready) => OfflineDeletePaths::MissingReadyWorktree,
        None => OfflineDeletePaths::AgentHome,
    }
}
