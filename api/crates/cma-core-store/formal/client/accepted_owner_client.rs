use cma_core_store::agent_capacity_recovery::accepted_owner::*;
use vstd::prelude::*;

verus! {
    fn same_subject_does_not_authorize_an_organization() {
        let creation = OwnerCreation { key: "original", fingerprint: "digest" };
        let owner = accepted_recovery_owner_matches(RecoveryOwner::Person("owner"), "owner", creation, creation);
        assert(owner);
        proof { reveal_strlit("owner"); reveal_strlit("foreign"); }
        let foreign = accepted_recovery_owner_matches(RecoveryOwner::Person("foreign"), "owner", creation, creation);
        assert(!foreign);
        let organization = accepted_recovery_owner_matches(RecoveryOwner::Organization("owner"), "owner", creation, creation);
        assert(!organization); // checks accepted_recovery_owner_rule with accepted_owner_client::same_subject_does_not_authorize_an_organization in recovery_accepted_owner::retained_recovery_requires_original_person_and_creation
    }
}
