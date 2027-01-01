use cma_core_store::agent_log_segments::evidence::record::{position_allowed, LegacyPosition};
use vstd::prelude::*;

verus! {
    fn legacy_evidence_refs_keep_their_exact_order() {
        let equal_operation = position_allowed(LegacyPosition::Operation { origin: 3, sequence: 3 }, 20);
        let equal_queued = position_allowed(LegacyPosition::Queued { sequence: 3, consumed_by: Some(3) }, 20);
        assert(equal_operation && !equal_queued); // checks writer_evidence_position_rule with legacy_evidence_refs_keep_their_exact_order in writer_evidence_record::legacy_evidence_refs_keep_their_exact_order
    }

    fn legacy_evidence_role_and_approval_boundaries() {
        let owner = position_allowed(LegacyPosition::Message { sequence: 3, turn: 4, agent_role: false }, 20);
        let agent = position_allowed(LegacyPosition::Message { sequence: 3, turn: 4, agent_role: true }, 20);
        let earliest_request = position_allowed(LegacyPosition::Approval { epoch: 0, request: Some(1), turn: None }, 20);
        let future_turn = position_allowed(LegacyPosition::Approval { epoch: 0, request: Some(1), turn: Some(21) }, 20);
        assert(owner && !agent && earliest_request && !future_turn);
    }
}
