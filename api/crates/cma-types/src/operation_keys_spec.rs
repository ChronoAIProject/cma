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

pub open spec fn allocation_name_text(input: &str, result: &String) -> bool {
    result@ == "sbx-"@ + input@
}

pub open spec fn operation_digit(value: int) -> char {
    (if value < 10 { 48 + value } else { 87 + value }) as char
}

pub open spec fn operation_digest_text_rule(bytes: Seq<u8>, text: Seq<char>) -> bool {
    &&& text.len() == 2 * bytes.len()
    &&& forall |i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i] as int;
        text[2 * i] == operation_digit(byte / 16)
            && text[2 * i + 1] == operation_digit(byte % 16)
    }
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
