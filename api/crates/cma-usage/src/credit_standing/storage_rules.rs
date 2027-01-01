//! Decisions on the retained credit standing row and write observation.
use super::{CreditStanding, CreditState, StandingEvidence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("storage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct StandingWire {
    pub highest_revision: u64,
    pub last: Option<EvidenceWire>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct EvidenceWire {
    pub revision: u64,
    pub restricted_since_revision: Option<u64>,
    pub exhausted_credit: bool,
    pub observed_at_ms: u64,
    pub valid_until_ms: u64,
    pub state: StateWire,
    pub low: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum StateWire {
    NotBilled,
    Normal,
    Restricted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_stored_row_rule(keys_match, version, stop_write, stored, result)
))]
pub fn credit_stored_row(
    keys_match: bool,
    version: i64,
    stop_write: i64,
    stored: &StandingWire,
) -> Option<CreditStanding> {
    if !keys_match || version <= 0 || stop_write < 0 {
        return None;
    }
    Some(CreditStanding {
        highest_revision: stored.highest_revision,
        last: match &stored.last {
            Some(evidence) => Some(credit_evidence_from_wire(evidence)),
            None => None,
        },
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_evidence_from_wire_rule(evidence, result)
))]
pub fn credit_evidence_from_wire(evidence: &EvidenceWire) -> StandingEvidence {
    StandingEvidence {
        revision: evidence.revision,
        restricted_since_revision: evidence.restricted_since_revision,
        exhausted_credit: evidence.exhausted_credit,
        observed_at_ms: evidence.observed_at_ms,
        valid_until_ms: evidence.valid_until_ms,
        state: match evidence.state {
            StateWire::NotBilled => CreditState::NotBilled,
            StateWire::Normal => CreditState::Normal,
            StateWire::Restricted => CreditState::Restricted,
        },
        low: evidence.low,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_standing_to_wire_rule(standing, &result)
))]
pub fn credit_standing_to_wire(standing: CreditStanding) -> StandingWire {
    StandingWire {
        highest_revision: standing.highest_revision,
        last: match standing.last {
            None => None,
            Some(evidence) => Some(EvidenceWire {
                revision: evidence.revision,
                restricted_since_revision: evidence.restricted_since_revision,
                exhausted_credit: evidence.exhausted_credit,
                observed_at_ms: evidence.observed_at_ms,
                valid_until_ms: evidence.valid_until_ms,
                state: match evidence.state {
                    CreditState::NotBilled => StateWire::NotBilled,
                    CreditState::Normal => StateWire::Normal,
                    CreditState::Restricted => StateWire::Restricted,
                },
                low: evidence.low,
            }),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_standing_number_rule(value, result)
))]
pub fn credit_standing_number(value: u64) -> Option<i64> {
    if value <= i64::MAX as u64 {
        Some(value as i64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_standing_insert_race_rule(inserting, write_error_code, result)
))]
pub fn credit_standing_insert_race(inserting: bool, write_error_code: Option<i32>) -> bool {
    // MongoDB Error Codes reference, DuplicateKey.
    let duplicate_key_code = 11000;
    inserting && write_error_code == Some(duplicate_key_code)
}
