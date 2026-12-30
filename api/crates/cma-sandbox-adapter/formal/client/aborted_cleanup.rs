use cma_sandbox_adapter::aborted_cleanup_rules::{checkpoint_uid, owner_reference_uid, CheckpointUid};
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_uid(retained: Option<&str>, observed: &str) {
    let missing = checkpoint_uid(None, "first");
    assert(match missing {
        CheckpointUid::Record(uid) => uid@ == "first"@,
        _ => false,
    });
    let current = checkpoint_uid(Some("first"), "first");
    assert(current is Keep);
    let replaced = checkpoint_uid(Some("first"), "other");
    assert(replaced is Conflict); // checks checkpoint_uid_rule with check_checkpoint_uid in aborted_cleanup_preserves_checkpoint_identity
    let result = checkpoint_uid(retained, observed);
    assert((result is Conflict) == (retained.is_some() && retained->Some_0@ != observed@));
    if let CheckpointUid::Record(uid) = result {
        assert(retained.is_none() && uid@ == observed@);
    }
}

pub fn check_owner_reference_uid(rows: &[(&str, &str, &str, &str)], version: &str, kind: &str, name: &str) {
    let owners = [
        ("other-version", "Sandbox", "member", "wrong-version"),
        ("version", "SandboxClaim", "member", "wrong-kind"),
        ("version", "Sandbox", "other", "wrong-name"),
        ("version", "Sandbox", "member", ""),
        ("version", "Sandbox", "member", "first"),
        ("version", "Sandbox", "member", "second"),
    ];
    let first = owner_reference_uid(&owners, "version", "Sandbox", "member");
    assert(first == Some("first")); // checks owner_reference_uid_rule with check_owner_reference_uid in aborted_cleanup_takes_first_exact_nonempty_owner_uid
    let absent = owner_reference_uid(&owners, "version", "Sandbox", "missing");
    assert(absent is None);
    let selected = owner_reference_uid(rows, version, kind, name);
    if let Some(uid) = selected {
        assert(uid@.len() > 0);
    }
}

}
