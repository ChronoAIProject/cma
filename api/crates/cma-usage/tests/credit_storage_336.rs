use cma_usage::credit_standing::{storage_rules::*, CreditStanding, CreditState, StandingEvidence};

#[test]
fn retained_standing_coordinates_refuse_invalid_rows() {
    let stored = StandingWire {
        highest_revision: 8,
        last: None,
    };
    assert_eq!(
        credit_stored_row(true, 1, 0, &stored),
        Some(CreditStanding {
            highest_revision: 8,
            last: None
        })
    );
    assert!(credit_stored_row(false, 1, 0, &stored).is_none());
    assert!(credit_stored_row(true, 0, 0, &stored).is_none());
    assert!(credit_stored_row(true, 1, -1, &stored).is_none());
}

#[test]
fn wire_translations_keep_the_original_state_and_episode() {
    let wire = |state| EvidenceWire {
        revision: 9,
        restricted_since_revision: Some(7),
        exhausted_credit: true,
        observed_at_ms: 100,
        valid_until_ms: 200,
        state,
        low: true,
    };
    let evidence = |state| StandingEvidence {
        revision: 9,
        restricted_since_revision: Some(7),
        exhausted_credit: true,
        observed_at_ms: 100,
        valid_until_ms: 200,
        state,
        low: true,
    };
    assert_eq!(
        credit_evidence_from_wire(&wire(StateWire::NotBilled)),
        evidence(CreditState::NotBilled)
    );
    assert_eq!(
        credit_evidence_from_wire(&wire(StateWire::Normal)),
        evidence(CreditState::Normal)
    );
    assert_eq!(
        credit_evidence_from_wire(&wire(StateWire::Restricted)),
        evidence(CreditState::Restricted)
    );

    let stored = |state| {
        credit_standing_to_wire(CreditStanding {
            highest_revision: 11,
            last: Some(evidence(state)),
        })
    };
    assert!(matches!(
        stored(CreditState::NotBilled).last.unwrap().state,
        StateWire::NotBilled
    ));
    assert!(matches!(
        stored(CreditState::Normal).last.unwrap().state,
        StateWire::Normal
    ));
    let restricted = stored(CreditState::Restricted);
    assert_eq!(restricted.highest_revision, 11);
    let saved = restricted.last.unwrap();
    assert!(matches!(saved.state, StateWire::Restricted));
    assert_eq!(
        (
            saved.revision,
            saved.restricted_since_revision,
            saved.exhausted_credit
        ),
        (9, Some(7), true)
    );
    assert_eq!(
        (saved.observed_at_ms, saved.valid_until_ms, saved.low),
        (100, 200, true)
    );
    let absent = credit_standing_to_wire(CreditStanding {
        highest_revision: 11,
        last: None,
    });
    assert_eq!(absent.highest_revision, 11);
    assert!(absent.last.is_none());
}

#[test]
fn signed_values_and_duplicate_observations_keep_exact_boundaries() {
    assert_eq!(credit_standing_number(0), Some(0));
    assert_eq!(credit_standing_number(i64::MAX as u64), Some(i64::MAX));
    assert!(credit_standing_number(i64::MAX as u64 + 1).is_none());
    assert!(credit_standing_insert_race(true, Some(11000)));
    assert!(!credit_standing_insert_race(false, Some(11000)));
    assert!(!credit_standing_insert_race(true, Some(11001)));
    assert!(!credit_standing_insert_race(true, None));
}
