use cma_core_store::agent_capacity_recovery::agent_fence::recovery_agent_fence_plan;
use vstd::prelude::*;

verus! {
    fn filter_binds_coordinates_and_envelope() {
        let plan = recovery_agent_fence_plan("agent", "owner-a", "sandbox", 19, 23);
        assert(plan.id.0@ == "_id"@ && plan.id.1@ == "agent"@);
        assert(plan.owner.0@ == "owner"@ && plan.owner.1@ == "owner-a"@);
        assert(plan.sandbox.0@ == "sandbox_id"@ && plan.sandbox.1@ == "sandbox"@);
        assert(plan.revision.0@ == "revision"@ && plan.revision.1 == 19);
        assert(plan.last_sequence.0@ == "last_seq"@ && plan.last_sequence.1 == 23);
        assert(plan.envelope_fields@[0]@ == "document_schema_version"@);
        assert(plan.envelope_fields@[1]@ == "agent_log_format"@);
        assert(plan.envelope_fields@[2]@ == "agent_log_incarnation"@);
        assert(plan.envelope_fields@[3]@ == "agent_log_head_revision"@); // checks recovery_agent_fence_rule with capacity_agent_fence_client::filter_binds_coordinates_and_envelope in recovery_agent_fence::agent_fence_keeps_signed_coordinates_and_exact_envelope
    }
}
