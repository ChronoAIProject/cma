use cma_sandbox_ops::worker::retry_rules::*;

#[test]
fn initial_native_home_rule() {
    let mut facts = InitialNativeHome {
        provisioning_execution: true,
        runtime: false,
        suspended: false,
        retirement: false,
        interruption: false,
        home_recovery: false,
        unpublished_recovery: false,
        runtime_update: false,
        runtime_high_water: 1,
        credential_generation: 0,
        credential_delivered: false,
        credential_pending: false,
        credential_current: false,
        retained_native_claim: true,
        native_vct: true,
    };
    assert!(initial_native_home(facts));
    facts.credential_generation = 1;
    assert!(!initial_native_home(facts));
    facts.credential_generation = 0;
    facts.runtime = true;
    assert!(!initial_native_home(facts));
    facts.runtime = false;
    facts.home_recovery = true;
    assert!(!initial_native_home(facts));
    facts.home_recovery = false;
    facts.retained_native_claim = false;
    assert!(!initial_native_home(facts));
}

#[test]
fn initial_native_class_rule() {
    assert_eq!(initial_native_class(true, 4, true, true), Some("machine"));
    assert_eq!(initial_native_class(true, 4, true, false), Some("plain"));
    assert_eq!(initial_native_class(true, 5, true, false), None);
    assert_eq!(initial_native_class(false, 4, true, false), None);
    assert_eq!(initial_native_class(true, 4, false, false), None);
}

#[test]
fn initial_home_recheck_rule() {
    assert!(initial_home_recheck(true, true, true, true));
    assert!(!initial_home_recheck(true, true, false, true));
    assert!(!initial_home_recheck(true, true, true, false));
    assert!(!initial_home_recheck(true, false, true, true));
    assert!(!initial_home_recheck(false, true, true, true));
}
