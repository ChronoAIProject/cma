use cma_sandbox_adapter::provider_reclaimer_confirmation::reclaimer_confirmation;
use vstd::prelude::*;

verus! {

pub fn checks_confirmation() {
    proof { reveal_strlit(""); reveal_strlit("saved"); reveal_strlit("saved-new"); }
    let absent = reclaimer_confirmation("saved", None);
    let no_uid = reclaimer_confirmation("saved", Some(None));
    let empty_uid = reclaimer_confirmation("saved", Some(Some("")));
    let original = reclaimer_confirmation("saved", Some(Some("saved")));
    let replacement = reclaimer_confirmation("saved", Some(Some("saved-new")));
    assert(absent is Absent && no_uid is MissingUid && empty_uid is MissingUid // checks reclaimer_confirmation_rule with reclaimer_confirmation::checks_confirmation in provider_reclaimer::confirmation_requires_the_original_uid
        && original is WaitForOriginal && replacement is Absent);
}

}
