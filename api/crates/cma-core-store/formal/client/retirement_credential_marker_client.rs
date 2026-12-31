use cma_core_store::sandbox_storage::retirement_credential_marker::rules::{
    require_original_issuance, validate_marker, IssuanceMarker,
};
use vstd::prelude::*;

verus! {
    pub fn linked_issuance_marker(fence: i64, accounted: bool) {
        let observed = validate_marker(IssuanceMarker::Int64(fence), accounted);
        let settled = validate_marker(IssuanceMarker::Int64(6), true);
        let missing_intent = validate_marker(IssuanceMarker::Int64(6), false);
        let wrong_width = validate_marker(IssuanceMarker::Int32(6), true);
        let ghost exact_result =
            ((fence > 0 && !accounted) ==> (observed is MissingOriginalIntent))
            && (settled is Allow)
            && (missing_intent is MissingOriginalIntent)
            && (wrong_width is InvalidFence);
        assert(exact_result); // checks issuance_marker_rule with retirement_credential_marker_client::linked_issuance_marker in retirement_credential_marker::checks_the_bson_width_and_original_retirement_intent
    }

    pub fn linked_issuance_result(fence: i64, accounted: bool) {
        let observed = require_original_issuance(IssuanceMarker::Int64(fence), accounted);
        let zero = require_original_issuance(IssuanceMarker::Int32(0), false);
        let valid = require_original_issuance(IssuanceMarker::Int64(19), true);
        let missing = require_original_issuance(IssuanceMarker::Int64(19), false);
        let width = require_original_issuance(IssuanceMarker::Int32(19), true);
        let ghost exact = ((observed == Ok(())) <==> (fence == 0 || (fence > 0 && accounted)))
            && zero == Ok(()) && valid == Ok(())
            && (missing matches Err(reason)
                && reason@ == "retirement credential issuance fence has no original intent"@)
            && (width matches Err(reason) && reason@ == "invalid retirement credential issuance fence"@);
        assert(exact); // checks issuance_marker_result_rule with retirement_credential_marker_client::linked_issuance_result in retirement_credential_marker::checks_the_bson_width_and_original_retirement_intent
    }
}
