verus! {

pub open spec fn command_queue_filter_rule(agent: &str, query: QueueQuery) -> bool {
    &&& query.agent@ == agent@
    &&& query.agent_field@ == "agent_id"@
    &&& query.status_field@ == "status"@
    &&& query.statuses@[0]@ == "queued"@
    &&& query.statuses@[1]@ == "waiting_action"@
}

pub open spec fn claim_lane_join_rule(agent: &str, target: ClaimRelation, plan: LaneJoin) -> bool {
    &&& plan.agent@ == agent@
    &&& plan.id_field@ == "_id"@
    &&& plan.output@ == "related"@
    &&& plan.unwind@ == "$related"@
    &&& plan.preserve_empty
    &&& match target {
        ClaimRelation::Agent => plan.collection@ == "agents"@
            && (plan.related matches RelatedQuery::Id(id) && id@ == agent@),
        ClaimRelation::Command(command) => plan.collection@ == "agent_commands"@
            && (plan.related matches RelatedQuery::Id(id) && id@ == command@),
        ClaimRelation::Queue => plan.collection@ == "agent_commands"@
            && (plan.related matches RelatedQuery::Queued(query) && command_queue_filter_rule(agent, query)),
    }
}

pub open spec fn optional_claim_record_rule<T>(
    observed: JoinedRecord<T>, result: Result<Option<T>, JoinedRefusal>,
) -> bool {
    match result {
        Ok(None) => observed is Missing,
        Ok(Some(record)) => observed matches JoinedRecord::Document(original) && original == record,
        Err(reason) => observed is Malformed && reason is Malformed,
    }
}

pub open spec fn required_claim_record_rule<T>(
    observed: JoinedRecord<T>, result: Result<T, JoinedRefusal>,
) -> bool {
    match result {
        Ok(record) => observed matches JoinedRecord::Document(original) && original == record,
        Err(reason) => (observed is Missing && reason is Missing)
            || (observed is Malformed && reason is Malformed),
    }
}

}
