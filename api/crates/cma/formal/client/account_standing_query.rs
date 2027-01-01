use cma::store::account_deletions::standing_query_rules::{
    erasing_clauses, retirement_lookup, Condition,
};
use vstd::prelude::*;

verus! {

fn exclude_only_scalar_completion_without_an_active_marker() {
    let clauses = erasing_clauses();
    let ghost noncompleted = clauses@[1].condition matches Condition::NotEqual(value) && value@ == "completed"@;
    let ghost array = clauses@[2].condition matches Condition::HasType(value) && value@ == "array"@;
    assert(clauses@[0].field@ == "active_subject_hash"@ && clauses@[0].condition is Exists && clauses@[1].field@ == "status"@ && noncompleted && clauses@[2].field@ == "status"@ && array); // checks erasing_query_clauses_rule with exclude_only_scalar_completion_without_an_active_marker in store::account_deletions::standing_query_test::the_lookup_uses_the_same_erasing_filters_as_the_standing_read
}

fn use_the_original_subject_and_return_one_identity() {
    let plan = retirement_lookup("requested-subject-hash");
    assert(plan.source@ == "account_deletions"@ && plan.subject_field@ == "subject_hash"@ && plan.subject_hash@ == "requested-subject-hash"@ && plan.projected_field@ == "_id"@ && plan.output@ == "account_deletions"@ && plan.limit == 1); // checks retirement_erasing_lookup_rule with use_the_original_subject_and_return_one_identity in store::account_deletions::standing_query_test::the_lookup_uses_the_same_erasing_filters_as_the_standing_read
}

}
