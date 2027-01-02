//! MongoDB predicates and lookup shape for account-deletion standing.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("standing_query_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECORDS: &str = "account_deletions";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Condition {
    Exists,
    NotEqual(&'static str),
    HasType(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Clause {
    pub field: &'static str,
    pub condition: Condition,
}

#[cfg_attr(verus_keep_ghost, verus_spec(clauses =>
    ensures erasing_query_clauses_rule(clauses),
))]
pub fn erasing_clauses() -> [Clause; 3] {
    [
        Clause {
            field: "active_subject_hash",
            condition: Condition::Exists,
        },
        Clause {
            field: "status",
            condition: Condition::NotEqual("completed"),
        },
        Clause {
            field: "status",
            condition: Condition::HasType("array"),
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementLookup<'a> {
    pub source: &'static str,
    pub subject_field: &'static str,
    pub subject_hash: &'a str,
    pub projected_field: &'static str,
    pub limit: i64,
    pub output: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures retirement_erasing_lookup_rule(subject_hash, plan),
))]
pub fn retirement_lookup(subject_hash: &str) -> RetirementLookup<'_> {
    RetirementLookup {
        source: RECORDS,
        subject_field: "subject_hash",
        subject_hash,
        projected_field: "_id",
        limit: 1,
        output: "account_deletions",
    }
}
