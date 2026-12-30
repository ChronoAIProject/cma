use cma_core_store::unclaimed_command_refusal::rules::*;
use vstd::prelude::*;

verus! {
    fn custody(admitted: bool, revive: bool) {
        let held = revive_custody(true, true);
        assert(held); // checks revive_custody_rule with unclaimed_command_refusal_client::custody in unclaimed_command_refusal::admitted_revive_owns_the_refusal
        let ordinary = revive_custody(true, false);
        assert(!ordinary);
        if revive_custody(admitted, revive) { assert(admitted && revive); }
    }

    fn identity(same_receipt: bool, expected: ExpectedKey, stored: StoredKey) {
        proof! { reveal_strlit("same"); reveal_strlit("foreign"); }
        let wrong = refusal_identity(true, ExpectedKey("same"), StoredKey("foreign"));
        assert(!wrong); // checks refusal_identity_rule with unclaimed_command_refusal_client::identity in unclaimed_command_refusal::refusal_requires_the_exact_retained_receipt_and_key
        let exact = refusal_identity(true, ExpectedKey("same"), StoredKey("same"));
        assert(exact);
        let expected_key = expected.0;
        let stored_key = stored.0;
        if refusal_identity(same_receipt, expected, stored) {
            assert(same_receipt && expected_key@ == stored_key@);
        }
    }

    fn writes() {
        let sequence = refusal_writes();
        let ordered = sequence.0 == RefusalWrite::Parent && sequence.1 == RefusalWrite::Source
            && sequence.2 == RefusalWrite::ReleaseBudget;
        assert(ordered); // checks refusal_writes_rule with unclaimed_command_refusal_client::writes in unclaimed_command_refusal::only_a_persisted_refusal_releases_budget
    }
}
