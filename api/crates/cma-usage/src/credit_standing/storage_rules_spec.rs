verus! {

pub open spec fn credit_evidence_from_wire_rule(wire: &EvidenceWire, evidence: StandingEvidence) -> bool {
    &&& (wire.state is NotBilled) == (evidence.state is NotBilled)
    &&& (wire.state is Normal) == (evidence.state is Normal)
    &&& (wire.state is Restricted) == (evidence.state is Restricted)
    &&& wire.revision == evidence.revision
    &&& wire.restricted_since_revision == evidence.restricted_since_revision
    &&& wire.exhausted_credit == evidence.exhausted_credit
    &&& wire.observed_at_ms == evidence.observed_at_ms
    &&& wire.valid_until_ms == evidence.valid_until_ms
    &&& wire.low == evidence.low
}

pub open spec fn credit_standing_to_wire_rule(standing: CreditStanding, wire: &StandingWire) -> bool {
    standing.highest_revision == wire.highest_revision
        && match (standing.last, &wire.last) {
            (None, None) => true,
            (Some(evidence), Some(stored)) => credit_evidence_from_wire_rule(stored, evidence),
            _ => false,
        }
}

pub open spec fn credit_stored_row_rule(
    keys_match: bool, version: i64, stop_write: i64, stored: &StandingWire, result: Option<CreditStanding>,
) -> bool {
    result.is_some() == (keys_match && version > 0 && stop_write >= 0)
        && (result matches Some(standing) ==> credit_standing_to_wire_rule(standing, stored))
}

pub open spec fn credit_standing_number_rule(value: u64, result: Option<i64>) -> bool {
    result.is_some() == (value as int <= i64::MAX)
        && (result matches Some(number) ==> number as int == value as int)
}

pub open spec fn credit_standing_insert_race_rule(inserting: bool, write_error_code: Option<i32>, result: bool) -> bool {
    result == (inserting && write_error_code == Some(11000))
}

}
