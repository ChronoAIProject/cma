use cma_usage::{
    billing_authority::{AuthorityError, AuthorityObservation, BillingMode},
    billing_format_verification::{floor_admits, observe_pair, state_from_row, BillingAuthorityRow, epoch_value},
};
use vstd::prelude::*;

verus! {

fn floor(fields: usize) -> (row: BillingAuthorityRow<'static>)
    ensures row.fields == fields,
        row.id matches Some(id) && id@ == "billing-authority-floor-v1"@,
        row.protocol matches Some(protocol) && protocol@ == "billing-authority-v1"@,
        row.version == Some(2), row.minimum_reader == Some(1),
        row.revision.is_none(), row.epoch.is_none(), row.mode.is_none(),
{
    BillingAuthorityRow {
        fields, id: Some("billing-authority-floor-v1"), version: Some(2),
        protocol: Some("billing-authority-v1"), minimum_reader: Some(1),
        revision: None, epoch: None, mode: None,
    }
}

fn state(revision: i64) -> (row: BillingAuthorityRow<'static>)
    ensures row.fields == 6,
        row.id matches Some(id) && id@ == "billing-authority-state-v1"@,
        row.protocol matches Some(protocol) && protocol@ == "billing-authority-v1"@,
        row.version == Some(2), row.minimum_reader.is_none(),
        row.revision == Some(revision), row.epoch == Some(11),
        row.mode matches Some(mode) && mode@ == "nyxid"@,
{
    BillingAuthorityRow {
        fields: 6, id: Some("billing-authority-state-v1"), version: Some(2),
        protocol: Some("billing-authority-v1"), minimum_reader: None,
        revision: Some(revision), epoch: Some(11), mode: Some("nyxid"),
    }
}

pub fn check_floor_shape() {
    let valid = floor_admits(&floor(4));
    assert(valid);
    let unsupported = floor_admits(&floor(5));
    assert(!unsupported); // checks billing_floor_rule as billing_authority_floor with check_floor_shape in store::billing_authority_format::tests::authority_pair_preserves_types_identity_and_order_independence
}

pub fn check_state_values() {
    let valid = state_from_row(&state(3));
    assert(valid matches Ok(AuthorityObservation::Retained { epoch, mode: BillingMode::External })
        && epoch_value(epoch) == 11);
    let unsupported = state_from_row(&state(0));
    assert(unsupported == Err(AuthorityError::Malformed)); // checks billing_state_rule as billing_authority_state with check_state_values in store::billing_authority_format::tests::authority_pair_preserves_types_identity_and_order_independence
}

pub fn check_exact_pair() {
    let empty = observe_pair(&[]);
    assert(empty == Ok(AuthorityObservation::Absent));
    let rows = [state(3), floor(4)];
    let reversed = observe_pair(&rows);
    assert(reversed matches Ok(AuthorityObservation::Retained { epoch, mode: BillingMode::External })
        && epoch_value(epoch) == 11);
    let partial = observe_pair(&[floor(4)]);
    assert(partial == Err(AuthorityError::Malformed)); // checks billing_pair_rule as billing_authority_pair with check_exact_pair in store::billing_authority_format::tests::authority_pair_preserves_types_identity_and_order_independence
}

}
