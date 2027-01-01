use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use vstd::prelude::*;

verus! {

pub fn check_exact_lease_copy(source: &ActiveOpLease) {
    let copied = source.copy_exact();
    let ghost original = lease_facts(source);
    let ghost duplicate = lease_facts(&copied);
    assert(duplicate.3 == original.3); // checks exact_lease_copy_rule with exact_lease_copy_client::check_exact_lease_copy in lease_cases::exact_copy_preserves_explicit_and_absent_admitted_fence
    assert((duplicate.0, duplicate.1, duplicate.2, duplicate.4, duplicate.5, duplicate.6, duplicate.7)
        == (original.0, original.1, original.2, original.4, original.5, original.6, original.7));
    let stored = ActiveOpLease::successor(
        None, "pause".to_owned(), MajorOpKind::PauseSandbox, "member".to_owned(), 1,
    );
    if let Some(stored) = stored {
        let copied = stored.copy_exact();
        let ghost copied = lease_facts(&copied);
        assert(copied.2 == 1 && copied.3 is None && copied.5 == 5001);
    }
}

} // verus!
