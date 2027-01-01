use cma_core_store::agent_commands::reconciliation_filter::rules::{active_marker, unchecked_park};
use vstd::prelude::*;

verus! {
    fn active_marker_keeps_every_condition() {
        let marker = active_marker();
        assert(marker.version.0@ == "version"@ && marker.version.1 == 1 && marker.revision.0@ == "command_revision"@ && marker.revision.1@ == "$revision"@ && marker.sequence.0@ == "operation_sequence"@ && marker.sequence.1@ == "missing"@ && marker.parked.0@ == "parked"@ && marker.parked.1 && marker.retry.0@ == "retry_after"@ && marker.retry.1@ == "$$NOW"@); // checks active_marker_query_rule with reconciliation_filter_client::active_marker_keeps_every_condition in reconciliation_park::active_marker_expression_keeps_every_condition
        assert(marker.every@ == "$and"@ && marker.either@ == "$or"@ && marker.equal@ == "$eq"@ && marker.later@ == "$gt"@
            && marker.type_of@ == "$type"@ && marker.fallback@ == "$ifNull"@);
    }

    fn unchecked_park_keeps_the_target_loss_reasons() {
        let park = unchecked_park();
        assert(park.parked.0@ == "parked"@ && park.parked.1 && park.reason@ == "reason"@ && park.reasons@[0]@ == "stop_response_runtime_replaced"@ && park.reasons@[1]@ == "stop_response_turn_changed"@ && park.reasons@[2]@ == "stop_response_source_settled"@ && park.checked.0@ == "stop_response_failure_checked"@ && park.checked.1 && park.recheck@ == "stop_response_recheck_reason"@); // checks unchecked_park_query_rule with reconciliation_filter_client::unchecked_park_keeps_the_target_loss_reasons in reconciliation_park::discovery_expression_excludes_only_the_unchecked_target_loss_park
        assert(park.every@ == "$and"@ && park.either@ == "$or"@ && park.negate@ == "$not"@ && park.equal@ == "$eq"@
            && park.different@ == "$ne"@ && park.member@ == "$in"@ && park.fallback@ == "$ifNull"@);
    }
}
