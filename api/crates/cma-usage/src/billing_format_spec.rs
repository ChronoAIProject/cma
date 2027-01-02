verus! {

use crate::billing_authority::epoch_value;

pub open spec fn current_protocol(row: &BillingAuthorityRow<'_>) -> bool {
    &&& row.version == Some(2)
    &&& row.protocol matches Some(protocol) && protocol@ == "billing-authority-v1"@
}

pub open spec fn floor_format(row: &BillingAuthorityRow<'_>) -> bool {
    &&& row.fields == 4
    &&& row.id matches Some(id) && id@ == "billing-authority-floor-v1"@
    &&& current_protocol(row)
    &&& row.minimum_reader == Some(1)
}

pub open spec fn billing_floor_rule(row: &BillingAuthorityRow<'_>, valid: bool) -> bool {
    valid <==> floor_format(row)
}

pub open spec fn state_format(row: &BillingAuthorityRow<'_>) -> bool {
    &&& row.fields == 6
    &&& row.id matches Some(id) && id@ == "billing-authority-state-v1"@
    &&& current_protocol(row)
    &&& row.revision matches Some(revision) && revision > 0
    &&& row.epoch matches Some(epoch) && epoch >= 0
    &&& row.mode matches Some(mode) && (mode@ == "legacy"@ || mode@ == "nyxid"@)
}

pub open spec fn billing_state_rule(
    row: &BillingAuthorityRow<'_>, result: Result<AuthorityObservation, AuthorityError>,
) -> bool {
    match result {
        Ok(AuthorityObservation::Retained { epoch, mode }) => {
            &&& state_format(row)
            &&& row.epoch matches Some(stored) && epoch_value(epoch) as int == stored as int
            &&& row.mode matches Some(name)
                && name@ == (if mode is Legacy { "legacy"@ } else { "nyxid"@ })
        },
        Err(AuthorityError::Malformed) => !state_format(row),
        _ => false,
    }
}

pub open spec fn valid_billing_pair(rows: Seq<BillingAuthorityRow<'_>>) -> bool {
    rows.len() == 2 && (
        (floor_format(&rows[0]) && state_format(&rows[1]))
        || (state_format(&rows[0]) && floor_format(&rows[1]))
    )
}

pub open spec fn billing_pair_rule(
    rows: Seq<BillingAuthorityRow<'_>>, result: Result<AuthorityObservation, AuthorityError>,
) -> bool {
    match result {
        Ok(AuthorityObservation::Absent) => rows.len() == 0,
        Ok(AuthorityObservation::Retained { .. }) => rows.len() == 2 && (
            (floor_format(&rows[0]) && billing_state_rule(&rows[1], result))
            || (billing_state_rule(&rows[0], result) && floor_format(&rows[1]))
        ),
        Err(AuthorityError::Malformed) => rows.len() != 0 && !valid_billing_pair(rows),
        _ => false,
    }
}

}
