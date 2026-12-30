use cma_sandbox_adapter::aborted_cleanup_rules::{checkpoint_uid, owner_reference_uid, CheckpointUid};
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_uid(retained: Option<&str>, observed: &str) {
    proof { reveal_strlit("first"); reveal_strlit("other"); }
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
    proof {
        reveal_strlit("other-version"); reveal_strlit("version");
        reveal_strlit("SandboxClaim"); reveal_strlit("Sandbox");
        reveal_strlit("member"); reveal_strlit("other"); reveal_strlit("missing");
        reveal_strlit(""); reveal_strlit("first"); reveal_strlit("second");
    }
    let mut owners = Vec::new();
    owners.push(("other-version", "Sandbox", "member", "wrong-version"));
    owners.push(("version", "SandboxClaim", "member", "wrong-kind"));
    owners.push(("version", "Sandbox", "other", "wrong-name"));
    owners.push(("version", "Sandbox", "member", ""));
    owners.push(("version", "Sandbox", "member", "first"));
    owners.push(("version", "Sandbox", "member", "second"));
    proof {
        assert(owners@.len() == 6);
        assert(owners@[4].0@ == "version"@ && owners@[4].1@ == "Sandbox"@
            && owners@[4].2@ == "member"@ && owners@[4].3@ == "first"@);
        assert forall |i: int| 0 <= i < 4 implies {
            let row = #[trigger] owners@[i];
            row.0@ != "version"@ || row.1@ != "Sandbox"@
                || row.2@ != "member"@ || row.3@.len() == 0
        } by {
            assert(i == 0 || i == 1 || i == 2 || i == 3);
        }
    }
    let first = owner_reference_uid(&owners, "version", "Sandbox", "member");
    assert(first.is_some() && first->Some_0@ == "first"@); // checks owner_reference_uid_rule with check_owner_reference_uid in aborted_cleanup_takes_first_exact_nonempty_owner_uid
    let absent = owner_reference_uid(&owners, "version", "Sandbox", "missing");
    assert(absent is None);
    let selected = owner_reference_uid(rows, version, kind, name);
    if let Some(uid) = selected {
        assert(uid@.len() > 0);
    }
}

}
