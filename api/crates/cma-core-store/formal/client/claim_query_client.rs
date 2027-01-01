use cma_core_store::agent_commands::claim_query_rules::{lane_join, queue_query, ClaimRelation, RelatedQuery, JoinedRecord, JoinedRefusal, optional_record, required_record};
use vstd::prelude::*;

verus! {

pub fn queued_query_selects_the_original_agent_and_two_statuses(agent: &str) {
    let query = queue_query(agent);
    assert(query.agent@ == agent@ && query.agent_field@ == "agent_id"@ && query.status_field@ == "status"@ && query.statuses@[0]@ == "queued"@ && query.statuses@[1]@ == "waiting_action"@); // checks command_queue_filter_rule with queued_query_selects_the_original_agent_and_two_statuses in claim_join_uses_the_original_collections_filters_and_left_join
}

pub fn lane_join_selects_the_exact_related_record(agent: &str, command: &str) {
    let by_agent = lane_join(agent, ClaimRelation::Agent);
    let by_command = lane_join(agent, ClaimRelation::Command(command));
    let by_queue = lane_join(agent, ClaimRelation::Queue);
    assert(by_agent.collection@ == "agents"@ && (by_agent.related matches RelatedQuery::Id(id) && id@ == agent@) && by_command.collection@ == "agent_commands"@ && (by_command.related matches RelatedQuery::Id(id) && id@ == command@) && by_agent.agent@ == agent@ && by_agent.id_field@ == "_id"@ && by_agent.output@ == "related"@ && by_agent.unwind@ == "$related"@ && by_agent.preserve_empty && by_command.preserve_empty && by_queue.preserve_empty && by_queue.collection@ == "agent_commands"@ && (by_queue.related matches RelatedQuery::Queued(query) && query.agent@ == agent@ && query.statuses@[1]@ == "waiting_action"@)); // checks claim_lane_join_rule with lane_join_selects_the_exact_related_record in claim_join_uses_the_original_collections_filters_and_left_join
}

pub fn optional_lookup_preserves_absence_and_original_row(row: u64) {
    let absent = optional_record::<u64>(JoinedRecord::Missing);
    let present = optional_record(JoinedRecord::Document(row));
    let bad = optional_record::<u64>(JoinedRecord::Malformed);
    assert(absent == Ok(None) && present == Ok(Some(row)) && (bad matches Err(reason) && reason is Malformed)); // checks optional_claim_record_rule with optional_lookup_preserves_absence_and_original_row in claim_related_record_distinguishes_missing_from_malformed
}

pub fn required_lookup_refuses_missing_and_preserves_original_row(row: u64) {
    let absent = required_record::<u64>(JoinedRecord::Missing);
    let present = required_record(JoinedRecord::Document(row));
    let bad = required_record::<u64>(JoinedRecord::Malformed);
    assert((absent matches Err(reason) && reason is Missing) && present == Ok(row) && (bad matches Err(reason) && reason is Malformed)); // checks required_claim_record_rule with required_lookup_refuses_missing_and_preserves_original_row in claim_related_record_distinguishes_missing_from_malformed
}

}
