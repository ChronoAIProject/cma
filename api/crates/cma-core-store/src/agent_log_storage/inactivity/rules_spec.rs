verus! {

pub open spec fn dormant_tip_matches(sequence: Option<u64>, head: u64, accepted: bool) -> bool {
    accepted <==> sequence == Some(head)
}

pub open spec fn dormant_progress_read<P>(quarantined: bool, input: Option<P>, read: ProgressRead<P>) -> bool {
    if quarantined {
        read is Quarantined
    } else {
        match input {
            None => read is Missing,
            Some(observed) => read matches ProgressRead::Decode(value) && value == observed,
        }
    }
}

pub open spec fn dormant_version_projection(plan: Version) -> bool {
    plan.condition@ == "$cond"@ && plan.in_types@ == "$in"@
        && plan.type_of@ == "$type"@ && plan.source@ == "$document_schema_version"@
        && plan.integer_types@[0]@ == "int"@ && plan.integer_types@[1]@ == "long"@
        && plan.fallback is Null
}

pub open spec fn dormant_metadata(metadata: Metadata) -> bool {
    metadata.omit_id.0@ == "_id"@ && metadata.omit_id.1 == 0
        && metadata.sequence.0@ == "seq"@ && metadata.sequence.1 == 1
        && metadata.schema@ == "document_schema_version"@
}

pub open spec fn dormant_tip_query(agent: &str, plan: Tip) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent@
        && plan.sort.0@ == "seq"@ && plan.sort.1 == -1
        && plan.hint@ == "agent_log_sequence"@ && dormant_metadata(plan.metadata)
}

pub open spec fn dormant_size_projection(plan: SizeProjection) -> bool {
    plan.field@ == "bytes"@ && plan.long@ == "$toLong"@
        && plan.bson_size@ == "$bsonSize"@ && plan.root@ == "$$ROOT"@
}

pub open spec fn dormant_page_sizes(agent: &str, after: Option<i64>, plan: PageSizes) -> bool {
    super::super::legacy_integrity_rules::legacy_integrity_after_head(agent, after, plan.filter)
        && plan.stages@[0]@ == "$match"@ && plan.stages@[1]@ == "$sort"@
        && plan.stages@[2]@ == "$limit"@ && plan.stages@[3]@ == "$project"@
        && plan.sort.0@ == "seq"@ && plan.sort.1 == 1 && plan.limit == 128
        && dormant_metadata(plan.metadata) && dormant_size_projection(plan.bytes)
        && plan.hint@ == "agent_log_sequence"@
}

pub open spec fn dormant_point_size(id: &str, agent: &str, plan: PointSize) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.agent.0@ == "agent_id"@ && plan.agent.1@ == agent@
        && plan.stages@[0]@ == "$match"@ && plan.stages@[1]@ == "$project"@
        && plan.omit_id.0@ == "_id"@ && plan.omit_id.1 == 0
        && plan.schema@ == "document_schema_version"@ && dormant_size_projection(plan.bytes)
}

pub open spec fn dormant_page_rows(agent: &str, first: i64, last: i64, plan: PageRows) -> bool {
    super::super::publication_read_plan::agent_log_active_tail_range(agent, first, last, plan.filter)
        && plan.sort == 1 && plan.hint@ == "agent_log_sequence"@
}

pub open spec fn dormant_metadata_schema(observed: Option<i64>, accepted: bool) -> bool {
    accepted <==> observed == Some(DOCUMENT_SCHEMA_VERSION)
}

}
