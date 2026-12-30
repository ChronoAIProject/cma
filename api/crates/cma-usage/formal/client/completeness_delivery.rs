use cma_usage::completeness_delivery::{
    claim_statement_guard, delivery_disposition, first_difference, frozen_statement, FrozenStatement,
    StatementDelivery, StatementIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_first_difference() {
    let exact = first_difference(&[0u8, 1u8], &[0u8, 1u8]);
    assert(exact.is_none());
    let changed = first_difference(&[0u8, 1u8], &[0u8, 2u8]);
    assert(changed == Some(1)); // checks first_difference_rule as completeness_matching_bytes with check_first_difference in completeness_delivery::tests::retained_statement_bytes_and_conflict_disposition
    let longer = first_difference(&[0u8, 1u8], &[0u8, 1u8, 2u8]);
    assert(longer == Some(2));
}

pub fn check_claim_statement() {
    let clean = claim_statement_guard(false, None, "current");
    assert(clean);
    let same = claim_statement_guard(false, Some("current"), "current");
    assert(same);
    let successor = claim_statement_guard(false, Some("current"), "later");
    assert(!successor);
    let sealed = claim_statement_guard(true, Some("current"), "current");
    assert(!sealed); // checks claim_statement_rule as completeness_claim_statement with check_claim_statement in completeness_delivery::tests::retained_statement_bytes_and_conflict_disposition
}

pub fn check_frozen_statement() {
    let same = frozen_statement(
        StatementIdentity { id: &[1u8], namespace: &[2u8] },
        FrozenStatement {
            identity: StatementIdentity { id: &[1u8], namespace: &[2u8] },
            digest: &[3u8], computed_digest: &[3u8], canonical: &[4u8, 5u8], encoded: &[4u8, 5u8],
        },
    );
    assert(same.is_some() && same.unwrap()@ == seq![4u8, 5u8]);
    let changed = frozen_statement(
        StatementIdentity { id: &[1u8], namespace: &[2u8] },
        FrozenStatement {
            identity: StatementIdentity { id: &[1u8], namespace: &[2u8] },
            digest: &[3u8], computed_digest: &[3u8], canonical: &[4u8, 5u8], encoded: &[4u8, 6u8],
        },
    );
    assert(changed.is_none()); // checks frozen_statement_rule as completeness_frozen_statement with check_frozen_statement in completeness_delivery::tests::retained_statement_bytes_and_conflict_disposition
}

pub fn check_delivery_disposition() {
    let conflict = delivery_disposition(StatementDelivery::Conflict);
    assert(conflict is HoldStream); // checks delivery_disposition_rule as completeness_delivery_disposition with check_delivery_disposition in completeness_delivery::tests::retained_statement_bytes_and_conflict_disposition
    let invalid = delivery_disposition(StatementDelivery::Invalid);
    assert(invalid is HoldStatement);
    let retry = delivery_disposition(StatementDelivery::Retry);
    assert(retry is Retry);
    let predecessor = delivery_disposition(StatementDelivery::Prerequisite);
    assert(predecessor is WaitForPredecessor);
    let accepted = delivery_disposition(StatementDelivery::Accepted);
    assert(accepted is Accept);
}

}
