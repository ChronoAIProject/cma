verus! {
// Debt keys, stored records and metric labels share the same spelling.
pub open spec fn debt_label(kind: CompensationDebtKind, label: &str) -> bool {
    &&& (kind is CredentialRevoke) == (label@ == "credential_revoke"@)
    &&& (kind is ChannelUnbind) == (label@ == "channel_unbind"@)
    &&& (kind is HomeStorageRelease) == (label@ == "home_storage_release"@)
    &&& (kind is PoolClaimCleanup) == (label@ == "pool_claim_cleanup"@)
}

// Outbox storage and metric labels use the same spelling.
pub open spec fn outbox_label(kind: OutboxStatus, label: &str) -> bool {
    &&& (kind is GuardPending) == (label@ == "guard_pending"@)
    &&& (kind is Pending) == (label@ == "pending"@)
    &&& (kind is Settled) == (label@ == "settled"@)
    &&& (kind is DeadLetter) == (label@ == "dead_letter"@)
}

// The accessor borrows the complete stored key. No digest is computed here.
pub open spec fn stored_key(text: &String, borrowed: &str) -> bool {
    text@ == borrowed@
}

pub closed spec fn tree_identity(tree: &DeterministicKeyTree) -> (Seq<char>, Seq<char>, u64) {
    (tree.resource_id@, tree.op_id@, tree.op_fence)
}

pub open spec fn deterministic_key_tree_identity(
    resource: String, operation: String, fence: u64, result: &DeterministicKeyTree,
) -> bool {
    tree_identity(result) == (resource@, operation@, fence)
}

pub closed spec fn key_value(key: &DerivedOpKey) -> &String {
    &key.0
}
}

// Expose the private module's checked functions to verification clients.
pub use key_inputs::*;
pub use selection::*;
