//! Bound the retirement page and advance on its last scanned row.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementPageMode {
    Invalid,
    Empty,
    Scan,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_page_mode_rule(limit, maximum, cursor_current, buckets_empty, result)))]
pub fn retirement_page_mode(
    limit: u16,
    maximum: u16,
    cursor_current: bool,
    buckets_empty: bool,
) -> RetirementPageMode {
    if limit == 0 || limit > maximum || !cursor_current {
        RetirementPageMode::Invalid
    } else if buckets_empty {
        RetirementPageMode::Empty
    } else {
        RetirementPageMode::Scan
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementPageKey<'a> {
    StringId,
    After(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_page_key_rule(after, result)))]
pub fn retirement_page_key(after: Option<&str>) -> RetirementPageKey<'_> {
    match after {
        Some(after) => RetirementPageKey::After(after),
        None => RetirementPageKey::StringId,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_page_checkpoint_rule(scanned, limit, result)))]
pub fn retirement_page_checkpoint(scanned: u16, limit: u16) -> bool {
    scanned == limit
}

/// One condition of the query on a stored Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementTerm {
    Status(&'static str),
    LeaseKind(&'static str),
    SealHasReceipt,
    SealMissing,
    OperatorIdIsText,
    OperatorFenceIsInteger,
    OperatorIdIsLeaseId,
    OperatorFenceIsLeaseFence,
}

/// A due Sandbox meets `status` and `lease_kind` and either `sealed` or every term of `operator`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementQuery {
    pub status: RetirementTerm,
    pub lease_kind: RetirementTerm,
    pub sealed: RetirementTerm,
    pub operator: [RetirementTerm; 5],
    /// The BSON type name of a seal that the operator still has to write.
    pub unsealed_type: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures retirement_query_rule(query)))]
pub fn retirement_query() -> RetirementQuery {
    let query = RetirementQuery {
        status: RetirementTerm::Status("retiring"),
        lease_kind: RetirementTerm::LeaseKind("retire_sandbox"),
        sealed: RetirementTerm::SealHasReceipt,
        operator: [
            RetirementTerm::SealMissing,
            RetirementTerm::OperatorIdIsText,
            RetirementTerm::OperatorFenceIsInteger,
            RetirementTerm::OperatorIdIsLeaseId,
            RetirementTerm::OperatorFenceIsLeaseFence,
        ],
        unsealed_type: "missing",
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        // The query asks for each of its five terms, whatever they are.
        assert forall |row: StoredRetirement, i: int| 0 <= i < 5 && #[trigger] retirement_selected(query, row)
            && !retirement_term_holds(query.sealed, row) implies retirement_term_holds(#[trigger] query.operator@[i], row) by {}
        let ghost terms = query.operator@;
        assert(terms.len() == 5 && terms[0] == query.operator@[0] && terms[1] == query.operator@[1] && terms[2] == query.operator@[2]
            && terms[3] == query.operator@[3] && terms[4] == query.operator@[4]);
    }
    query
}

/// The test of one stored field that a term stands for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementTest {
    /// The field, then the text that it must hold.
    Is(&'static str, &'static str),
    /// The field, then the name of its BSON type.
    HasType(&'static str, &'static str),
    IsInteger(&'static str),
    Absent(&'static str),
    /// The admission of the operator and the lease hold the same value under this name.
    SameInLease(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(test => ensures retirement_term_rule(term, test)))]
pub fn retirement_term_test(term: RetirementTerm) -> RetirementTest {
    match term {
        RetirementTerm::Status(name) => RetirementTest::Is("status", name),
        RetirementTerm::LeaseKind(name) => RetirementTest::Is("op_lease.op_kind", name),
        RetirementTerm::SealHasReceipt => {
            RetirementTest::HasType("retirement_seal.receipt", "object")
        }
        RetirementTerm::SealMissing => RetirementTest::Absent("retirement_seal"),
        RetirementTerm::OperatorIdIsText => {
            RetirementTest::HasType("operator_retirement_admission.op_id", "string")
        }
        RetirementTerm::OperatorFenceIsInteger => {
            RetirementTest::IsInteger("operator_retirement_admission.op_fence")
        }
        RetirementTerm::OperatorIdIsLeaseId => RetirementTest::SameInLease("op_id"),
        RetirementTerm::OperatorFenceIsLeaseFence => RetirementTest::SameInLease("op_fence"),
    }
}
