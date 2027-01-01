use super::purge_rules::{
    purge_deadline_due, purge_is_admitted, purge_next, unknown_purge_action, PurgeNext,
    PurgeOutcome, UnknownPurgeAction,
};

#[test]
fn only_unsealed_rows_require_a_credential_observation() {
    assert!(matches!(purge_next(true, None), PurgeNext::Qualify));
    assert!(matches!(
        purge_next(false, None),
        PurgeNext::ReadCredentials
    ));
    assert!(matches!(purge_next(false, Some(true)), PurgeNext::Block));
    assert!(matches!(purge_next(false, Some(false)), PurgeNext::Qualify));
}

#[test]
fn purge_compares_decoded_instants() {
    assert!(purge_deadline_due(Some(-10), Some(-10)));
    assert!(!purge_deadline_due(Some(200), Some(199)));
    assert!(purge_deadline_due(Some(200), Some(201)));
    assert!(!purge_deadline_due(None, Some(200)));
    assert!(!purge_deadline_due(Some(200), None));
}

#[test]
fn all_purge_conditions_are_required() {
    assert!(purge_is_admitted(9, 9, true, true, true));
    assert!(!purge_is_admitted(10, 9, true, true, true));
    assert!(!purge_is_admitted(9, 9, false, true, true));
    assert!(!purge_is_admitted(9, 9, true, false, true));
    assert!(!purge_is_admitted(9, 9, true, true, false));
}

#[test]
fn only_a_purged_and_absent_row_confirms_an_unknown_commit() {
    use PurgeOutcome::{Deferred, Purged};
    use UnknownPurgeAction::{Confirmed, ReadSandbox, Unresolved};
    assert!(matches!(unknown_purge_action(Purged, None), ReadSandbox));
    assert!(matches!(
        unknown_purge_action(Purged, Some(true)),
        Unresolved
    ));
    assert!(matches!(
        unknown_purge_action(Purged, Some(false)),
        Confirmed
    ));
    for present in [None, Some(true), Some(false)] {
        assert!(matches!(
            unknown_purge_action(Deferred, present),
            Unresolved
        ));
    }
}

#[test]
fn retired_claims_require_the_original_owner_lease_kind_and_deadline() {
    use super::purge_rules::retired_claim_deadline;
    assert_eq!(
        retired_claim_deadline(true, "owner", "owner", true, true, Some("end")),
        Some("end")
    );
    assert_eq!(
        retired_claim_deadline(false, "owner", "owner", true, true, Some("end")),
        None
    );
    assert_eq!(
        retired_claim_deadline(true, "other", "owner", true, true, Some("end")),
        None
    );
    assert_eq!(
        retired_claim_deadline(true, "owner", "owner", false, true, Some("end")),
        None
    );
    assert_eq!(
        retired_claim_deadline(true, "owner", "owner", true, false, Some("end")),
        None
    );
    assert_eq!(
        retired_claim_deadline(true, "owner", "owner", true, true, None),
        None
    );
}
