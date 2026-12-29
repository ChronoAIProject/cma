pub use receipts::{accepts_completion_link, matches_completed_attempt, matches_receipt_identity};

verus! {

pub open spec fn receipt_identity_rule(
    schema_matches: bool,
    service_matches: bool,
    migration_matches: bool,
    checksum_matches: bool,
    result: bool,
) -> bool {
    result == (schema_matches && service_matches && migration_matches && checksum_matches)
}

pub open spec fn completion_link_rule(
    identity_matches: bool,
    is_completion: bool,
    has_attempt: bool,
    fence: i64,
    result: bool,
) -> bool {
    result == (identity_matches && is_completion && has_attempt && fence >= 1)
}

pub open spec fn completed_attempt_rule(
    identity_matches: bool,
    id_matches: bool,
    is_attempt: bool,
    is_completed: bool,
    stored_fence: Option<i64>,
    fence: i64,
    result: bool,
) -> bool {
    result == (identity_matches && id_matches && is_attempt && is_completed
        && stored_fence == Some(fence))
}

}
