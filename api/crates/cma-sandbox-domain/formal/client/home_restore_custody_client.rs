use cma_sandbox_domain::home_restore_custody::{
    restore_replacement_allowed, SandboxHomeRestoreEvidenceKind,
};
use vstd::prelude::*;

verus! {

pub fn check_restore_replacement(attested: Option<&str>, observed: Option<&str>) {
    use SandboxHomeRestoreEvidenceKind::*;
    let present = restore_replacement_allowed(Present, attested, observed);
    assert(present ==> attested is Some && observed is Some && attested->0@ == observed->0@); // checks restore_replacement_rule with home_restore_custody_client::check_restore_replacement in home_restore_custody::replacement_requires_the_original_present_or_unbound_generation
    let unbound = restore_replacement_allowed(Unbound, attested, observed);
    assert(unbound == present);
    let absent = restore_replacement_allowed(Gone, None, None);
    assert(absent);
    let missing = restore_replacement_allowed(Present, None, Some("old"));
    assert(!missing);
    let exact = restore_replacement_allowed(Unbound, Some("old"), Some("old"));
    assert(exact);
}

}
