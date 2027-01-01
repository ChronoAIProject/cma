use cma_sandbox_adapter::provider_reclaimer_capture_fields::{
    reclaimer_capture_fields, ReclaimerCaptureFields,
};
use vstd::prelude::*;

verus! {

pub fn checks_capture_fields() {
    proof { reveal_strlit(""); reveal_strlit("saved"); reveal_strlit("3"); }
    let no_uid = reclaimer_capture_fields(Some(""), None, None, None::<u8>);
    let no_version = reclaimer_capture_fields(Some("saved"), Some(""), None, None::<u8>);
    let no_generation = reclaimer_capture_fields(Some("saved"), Some("3"), Some(0), None::<u8>);
    let no_spec = reclaimer_capture_fields(Some("saved"), Some("3"), Some(1), None::<u8>);
    let complete = reclaimer_capture_fields(Some("saved"), Some("3"), Some(1), Some(37u8));
    assert(no_uid is MissingUid && no_version is MissingVersion && no_generation is MissingGeneration // checks reclaimer_capture_fields_rule with reclaimer_capture_fields::checks_capture_fields in provider_reclaimer::capture_fields_refuse_first_and_keep_exact_values
        && no_spec is MissingObjectSpec
        && complete == ReclaimerCaptureFields::Captured("saved", "3", 1, 37u8));
}

}
