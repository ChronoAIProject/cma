use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn projection_read_path_rule<Budget>(
    budget: Option<Budget>, snapshot: bool, result: ReadPath<Budget>,
) -> bool {
    match result {
        ReadPath::Budgeted { budget: retained } => budget == Some(retained),
        ReadPath::Point { snapshot: retained } => budget is None && retained == snapshot,
    }
}

pub open spec fn projection_point_key_rule(
    lookup: PointLookup<'_>, fields: Seq<PointFilter<'_>>,
) -> bool {
    match lookup {
        PointLookup::Projection { agent } => {
            &&& fields.len() == 1
            &&& (fields[0].field@, fields[0].value@) == ("_id"@, agent@)
        }
        PointLookup::Evidence { agent, incarnation, generation, kind, key } => {
            &&& fields.len() == 5
            &&& (fields[0].field@, fields[0].value@) == ("agent_id"@, agent@)
            &&& (fields[1].field@, fields[1].value@) == ("incarnation"@, incarnation@)
            &&& (fields[2].field@, fields[2].value@) == ("evidence_generation"@, generation@)
            &&& (fields[3].field@, fields[3].value@) == ("kind"@, kind@)
            &&& (fields[4].field@, fields[4].value@) == ("entity_key"@, key@)
        }
    }
}

}
