use cma_sandbox_ops::reconciliation_maintenance_rules::*;
use cma_sandbox_ops::rules::Phase;

#[test]
fn maintenance_candidate_phase_rule() {
    assert_eq!(maintenance_candidate_phase(0), Phase::Candidates);
    assert_eq!(maintenance_candidate_phase(1), Phase::Profiles);
}

#[test]
fn maintenance_hold_allows_rule() {
    assert!(maintenance_hold_allows(false, false, false));
    assert!(maintenance_hold_allows(true, true, false));
    assert!(maintenance_hold_allows(true, false, true));
    assert!(!maintenance_hold_allows(true, false, false));
}

#[test]
fn maintenance_try_inactivity_rule() {
    assert!(maintenance_try_inactivity(false));
    assert!(!maintenance_try_inactivity(true));
}

#[test]
fn maintenance_profile_route_rule() {
    use MaintenanceProfileRoute::*;
    assert_eq!(maintenance_profile_route(false, true, true), Reconcile);
    assert_eq!(maintenance_profile_route(true, true, false), ManualUpdate);
    assert_eq!(maintenance_profile_route(true, false, true), ManualUpdate);
    assert_eq!(maintenance_profile_route(true, false, false), Skip);
}

#[test]
fn maintenance_pause_rule() {
    use MaintenancePause::*;
    assert_eq!(maintenance_pause(true, Some(30)), SpendStop);
    assert_eq!(maintenance_pause(true, None), SpendStop);
    assert_eq!(maintenance_pause(false, Some(30)), Inactivity(30));
    assert_eq!(maintenance_pause(false, None), Disabled);
}

#[test]
fn maintenance_conflict_retry_rule() {
    assert!(maintenance_conflict_retry(2));
    assert!(!maintenance_conflict_retry(3));
    assert!(!maintenance_conflict_retry(4));
}

#[test]
fn maintenance_inactivity_threshold_rule() {
    assert_eq!(maintenance_inactivity_threshold(true, 31), Some(31));
    assert_eq!(maintenance_inactivity_threshold(false, 31), None);
}

#[test]
fn maintenance_page_rule() {
    use MaintenancePageRefusal::*;
    assert_eq!(
        maintenance_page(None, &["a", "ab", "é"], 3, Some("é")),
        Ok(())
    );
    assert_eq!(
        maintenance_page(Some("a"), &["a"], 0, Some("other")),
        Err(Unordered)
    );
    assert_eq!(maintenance_page(None, &["b", "a"], 2, None), Err(Unordered));
    assert_eq!(
        maintenance_page(None, &["a"], 0, None),
        Err(InvalidContinuation)
    );
    assert_eq!(
        maintenance_page(None, &["a"], 1, Some("other")),
        Err(InvalidContinuation)
    );
    assert_eq!(
        maintenance_page(None, &[], 0, Some("a")),
        Err(InvalidContinuation)
    );
    assert_eq!(maintenance_page(Some("a"), &[], 0, None), Ok(()));
}

#[test]
fn maintenance_read_disposition_rule() {
    assert_eq!(
        maintenance_read_disposition::<u64>(MaintenanceRead::Missing),
        Err(false)
    );
    assert_eq!(
        maintenance_read_disposition::<u64>(MaintenanceRead::Quarantined),
        Err(true)
    );
    assert_eq!(
        maintenance_read_disposition(MaintenanceRead::Present(17)),
        Ok(17)
    );
}

#[test]
fn maintenance_update_phase_rule() {
    assert_eq!(maintenance_update_phase(true), Phase::IdlePause);
    assert_eq!(maintenance_update_phase(false), Phase::ManualUpdate);
}
