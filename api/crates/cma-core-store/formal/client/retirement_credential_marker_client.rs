use cma_core_store::sandbox_storage::retirement_credential_marker::rules::{
    validate_marker, IssuanceMarker, IssuanceMarkerRefusal,
};
use vstd::prelude::*;

verus! {
    pub fn linked_issuance_marker(fence: i64, accounted: bool) {
        let observed = validate_marker(IssuanceMarker::Int64(fence), accounted);
        let settled = validate_marker(IssuanceMarker::Int64(6), true);
        let missing_intent = validate_marker(IssuanceMarker::Int64(6), false);
        let wrong_width = validate_marker(IssuanceMarker::Int32(6), true);
        let ghost exact_result =
            (fence > 0 && !accounted ==> observed == Err(IssuanceMarkerRefusal::MissingOriginalIntent))
            && settled == Ok(())
            && missing_intent == Err(IssuanceMarkerRefusal::MissingOriginalIntent)
            && wrong_width == Err(IssuanceMarkerRefusal::InvalidFence);
        assert(exact_result); // checks issuance_marker_rule with retirement_credential_marker_client::linked_issuance_marker in retirement_credential_marker::checks_the_bson_width_and_original_retirement_intent
    }
}
