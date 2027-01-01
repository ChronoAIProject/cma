use cma_sandbox_adapter::sandbox_owner_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_identity(expected: SandboxOwnerIdentity, observed: SandboxOwnerIdentity) {
    let same = sandbox_owner_identity_matches(expected, observed);
    assert(same == (expected.handle@ == observed.handle@ && expected.sandbox@ == observed.sandbox@ // checks sandbox_owner_identity_rule with sandbox_owner::checks_identity in sandbox_owner::sandbox_owner_matches_every_runtime_coordinate
        && expected.generation == observed.generation && expected.home@ == observed.home@
        && expected.boot@ == observed.boot@));
}

pub fn checks_scope() {
    let matching = sandbox_owner_scope_matches("runtime", Some("runtime"));
    let foreign = sandbox_owner_scope_matches("runtime", Some("runtime-new"));
    let absent = sandbox_owner_scope_matches("runtime", None);
    assert(matching && !foreign && !absent); // checks sandbox_owner_scope_rule with sandbox_owner::checks_scope in sandbox_owner::sandbox_owner_matches_every_runtime_coordinate
}

}
