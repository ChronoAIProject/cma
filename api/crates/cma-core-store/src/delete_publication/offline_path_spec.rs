verus! {

pub open spec fn offline_delete_slot_rule(slot: Seq<u8>, valid: bool) -> bool {
    valid == (
        slot.len() > 0
        && (slot.len() != 1 || slot[0] != b'.')
        && (slot.len() != 2 || slot[0] != b'.' || slot[1] != b'.')
        && (forall |i: int| 0 <= i < slot.len() ==> slot[i] != b'/')
    )
}

pub open spec fn offline_delete_paths_result<K>(
    slot: Seq<u8>,
    status: WorktreeStatus,
    worktree_key: Option<(&[u8], K)>,
    path: &str,
    expected_path: &str,
    result: OfflineDeletePaths<K>,
) -> bool {
    let valid_slot = slot.len() > 0
        && (slot.len() != 1 || slot[0] != b'.')
        && (slot.len() != 2 || slot[0] != b'.' || slot[1] != b'.')
        && (forall |i: int| 0 <= i < slot.len() ==> slot[i] != b'/');
    let current = valid_slot && !(status is Removed);
    let valid_worktree = worktree_key matches Some((bytes, _))
        && bytes@.len() == 64
        && (forall |i: int| 0 <= i < bytes@.len() ==> crate::rules::lower_hex_digit(bytes@[i]))
        && path@ == expected_path@;
    &&& (result is InvalidAgentSlot <==> !valid_slot)
    &&& (result is CheckRemovedCheckout <==> valid_slot && status is Removed)
    &&& (result matches OfflineDeletePaths::CheckRemovedCheckout(carried) ==>
        (worktree_key is None && carried is None)
            || (worktree_key matches Some((_, key)) && carried == Some(key)))
    &&& (result is InvalidWorktreeIdentity <==> current && worktree_key is Some && !valid_worktree)
    &&& (result is MissingReadyWorktree <==> current && worktree_key is None && status is Ready)
    &&& (result is AgentHome <==> current && worktree_key is None && !(status is Ready))
    &&& (result is AgentHomeAndWorktree <==> current && valid_worktree)
    &&& (result matches OfflineDeletePaths::AgentHomeAndWorktree { key, path: kept_path } ==>
        (worktree_key matches Some((_, original)) && key == original) && kept_path@ == path@)
}

}
