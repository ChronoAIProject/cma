use cma_core_store::conversation_reopen_fence::rules::{
    reopen_match, reopen_plan, restart_filter_plan, ReopenPlan, RestartFilter, RestartValue,
};
use vstd::prelude::*;

verus! {
    fn check_reopen(validation: Result<(), u16>, restart: Option<u64>) {
        let stale = reopen_plan(Err(5u16), Some(17u64));
        assert(stale == ReopenPlan::Stale); // checks reopen_write_rule with conversation_reopen_fence_client::check_reopen in conversation_reopen_fence::reopen_fences_agent_before_sandbox_and_stops_on_refusal
        let ordinary_refusal = reopen_plan::<u64, _>(Err(9u16), None);
        assert(ordinary_refusal == ReopenPlan::Stale);
        let owned = reopen_plan(Ok::<(), u16>(()), Some(17u64));
        assert(owned == ReopenPlan::AgentThenSandbox(17u64));
        let ordinary = reopen_plan::<u64, u16>(Ok(()), None);
        assert(ordinary == ReopenPlan::Sandbox);
        let plan = reopen_plan(validation, restart);
        match plan {
            ReopenPlan::Stale => assert(validation.is_err()),
            ReopenPlan::AgentThenSandbox(owner) => assert(validation is Ok && restart == Some(owner)),
            ReopenPlan::Sandbox => assert(validation is Ok && restart.is_none()),
        }
    }

    fn filter(input: RestartFilter<u32>) {
        let filter = restart_filter_plan(RestartFilter {
            agent: "agt_probe", revision: 21, lease: 17u32, owner: "usr_probe",
            restart_operation: "restart", fence: 7, open_operation: "open",
            open_request_sha256: "digest", live_lease: 33u32,
        });
        assert(filter@[5] == ("control_restart_active_v1.operation_id", RestartValue::Text("restart")));
        assert(filter@[6] == ("agent_restart_dispatch.operation_id", RestartValue::Text("restart"))); // checks restart_filter_rule with conversation_reopen_fence_client::filter in conversation_reopen_fence::restart_filter_keeps_original_field_order_and_values
        assert(filter@.len() == 11);
        assert(filter@[2] == ("op_lease", RestartValue::Bson(17)));
        assert(filter@[10] == ("$expr", RestartValue::Bson(33)));
        assert(filter@[3] == ("status", RestartValue::Text("restarting")));
        let expected_revision = input.revision;
        let expected_owner = input.owner;
        let expected_fence = input.fence;
        let actual = restart_filter_plan(input);
        assert(actual@[1] == ("revision", RestartValue::Integer(expected_revision)));
        assert(actual@[4] == ("owner", RestartValue::Text(expected_owner)));
        assert(actual@[7] == ("agent_restart_dispatch.write_fence", RestartValue::Integer(expected_fence)));
    }

    fn match_count(matched: u64) {
        let excess = reopen_match(2);
        assert(!excess); // checks reopen_match_rule with conversation_reopen_fence_client::match_count in conversation_reopen_fence::reopen_requires_exactly_one_record_match
        let missing = reopen_match(0);
        assert(!missing);
        let exact = reopen_match(1);
        assert(exact);
        let observed = reopen_match(matched);
        assert(observed == (matched == 1));
    }
}
