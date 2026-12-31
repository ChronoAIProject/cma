use cma_sandbox_domain::home_restore_custody::{
    restore_replacement_allowed, revive_restore_pin, SandboxHomeRestoreEvidenceKind,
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

pub fn check_revive_restore_pin(restore: Option<(&str, bool)>, operation: &str) {
    let blocked = revive_restore_pin(restore, operation);
    let missing = revive_restore_pin(None, "current");
    let pending = revive_restore_pin(Some(("earlier", false)), "current");
    let current = revive_restore_pin(Some(("current", true)), "current");
    let earlier = revive_restore_pin(Some(("earlier", true)), "current");
    proof { reveal_strlit("earlier"); reveal_strlit("current"); }
    assert((blocked == (restore matches Some((owner, completed)) && (!completed || owner@ == operation@))) && !missing && pending && current && !earlier); // checks revive_restore_pin_result with home_restore_custody_client::check_revive_restore_pin in home_restore_custody::pending_or_same_operation_restore_pins_revive
}

}
