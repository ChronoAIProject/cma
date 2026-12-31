use cma_runtime::ledger_import_authority::{
    AuthorityObservation, AuthorityPresence, AuthorityRole, authority_new_source, authority_witness,
};

#[test]
fn witness_roles_resolve_equal_fences_in_the_original_order() {
    let rows = [
        AuthorityObservation {
            source: 15,
            fence: 80,
            presence: AuthorityPresence::Absent,
        },
        AuthorityObservation {
            source: 20,
            fence: 80,
            presence: AuthorityPresence::Absent,
        },
        AuthorityObservation {
            source: 25,
            fence: 90,
            presence: AuthorityPresence::Present,
        },
    ];
    assert_eq!(
        authority_witness(&rows, AuthorityRole::FirstAbsent),
        Some(15)
    );
    assert_eq!(
        authority_witness(&rows, AuthorityRole::LatestAbsent),
        Some(20)
    );
    assert_eq!(
        authority_witness(&rows, AuthorityRole::LatestPresent),
        Some(25)
    );
    assert_eq!(
        authority_witness(&rows[..2], AuthorityRole::LatestPresent),
        None
    );
}

#[test]
fn record_source_deduplication_uses_the_inventory_index() {
    let prior = [(3, "four"), (5, "six")];
    assert!(!authority_new_source(&prior, 5));
    assert!(authority_new_source(&prior, 6));
}
