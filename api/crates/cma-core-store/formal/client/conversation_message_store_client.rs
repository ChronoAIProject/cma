use cma_core_store::conversation_message_store::rules::*;
use vstd::prelude::*;

verus! {
    fn key(id: &str) {
        let filter = snapshot_key("agent-snapshot");
        assert(filter.0@ == "_id"@); // checks message_snapshot_key_rule with conversation_message_store_client::key in conversation_message_store::checkpoint_and_snapshot_share_the_agent_lookup_key
        assert(filter.1@ == "agent-snapshot"@);
        let general = snapshot_key(id);
        assert(general.0@ == "_id"@ && general.1@ == id@);
    }

    fn shared(row: Option<u64>) {
        let present = snapshot_reads(Some(7u64));
        assert(present.is_some()); // checks message_snapshot_order_rule with conversation_message_store_client::shared in conversation_message_store::missing_row_skips_both_decoders_and_agent_refusal_wins
        assert(present.unwrap().0.0 == 7 && present.unwrap().1.0 == 7);
        let absent = snapshot_reads(None::<u64>);
        assert(absent.is_none());
        let read = snapshot_reads(row);
        assert(read.is_some() <==> row.is_some());
        if let Some((agent, checkpoint)) = read {
            assert(row == Some(agent.0) && row == Some(checkpoint.0));
        }
    }

    fn publication(kind: Publication, has_mutation: bool) {
        let live = commit_plan(Publication::Live, true);
        assert(live.prepare_adoption); // checks message_commit_plan_rule with conversation_message_store_client::publication in conversation_message_store::only_live_mutations_prepare_adoption
        assert(live.platform_lock && live.expect_agent_on_readback);
        let reopen = commit_plan(Publication::Other, true);
        assert(!reopen.prepare_adoption && !reopen.expect_agent_on_readback);
        let plan = commit_plan(kind, has_mutation);
        assert(plan.platform_lock == has_mutation);
        assert(plan.prepare_adoption <==> kind == Publication::Live && has_mutation);
        assert(plan.expect_agent_on_readback <==> kind != Publication::Other);
    }
}
