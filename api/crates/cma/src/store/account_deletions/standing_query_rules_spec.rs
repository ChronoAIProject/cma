verus! {

pub open spec fn erasing_query_clauses_rule(clauses: [Clause; 3]) -> bool {
    &&& clauses@[0].field@ == "active_subject_hash"@
    &&& clauses@[0].condition is Exists
    &&& clauses@[1].field@ == "status"@
    &&& (clauses@[1].condition matches Condition::NotEqual(value) && value@ == "completed"@)
    &&& clauses@[2].field@ == "status"@
    &&& (clauses@[2].condition matches Condition::HasType(value) && value@ == "array"@)
}

pub open spec fn retirement_erasing_lookup_rule(
    subject_hash: &str, plan: RetirementLookup<'_>,
) -> bool {
    &&& plan.source@ == "account_deletions"@
    &&& plan.subject_field@ == "subject_hash"@
    &&& plan.subject_hash@ == subject_hash@
    &&& plan.projected_field@ == "_id"@
    &&& plan.limit == 1
    &&& plan.output@ == "account_deletions"@
}

}
