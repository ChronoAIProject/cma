use super::qualify_rules::{
    credential_qualification, qualification_scope, CredentialQualification, RetainedLease,
    RetirementScope,
};

#[test]
fn retirement_qualification_retains_the_exact_local_lease() {
    assert!(matches!(
        qualification_scope::<u64>(None, 17),
        RetirementScope::Ready
    ));
    for (hold, shard, allowed) in [
        (false, Some(17), true),
        (true, Some(17), false),
        (false, Some(18), false),
        (false, None, false),
    ] {
        let retained = RetainedLease {
            lease: 49,
            removal_held: hold,
            shard,
        };
        let scope = qualification_scope(Some(retained), 17);
        assert!(if allowed {
            matches!(scope, RetirementScope::ReadSeal(49))
        } else {
            matches!(scope, RetirementScope::Blocked)
        });
    }
}

#[test]
fn a_required_credential_needs_a_positive_issuance_fence() {
    use CredentialQualification::{Blocked, ReadCredentials, ReadDebts, ReadLateKey};
    assert!(matches!(
        credential_qualification(false, None, None),
        Blocked
    ));
    assert!(matches!(
        credential_qualification(false, Some(false), Some(1)),
        Blocked
    ));
    assert!(matches!(
        credential_qualification(false, Some(true), Some(1)),
        Blocked
    ));
    assert!(matches!(
        credential_qualification(true, None, Some(1)),
        ReadCredentials
    ));
    assert!(matches!(
        credential_qualification(true, Some(false), None),
        ReadDebts
    ));
    assert!(matches!(
        credential_qualification(true, Some(false), Some(1)),
        ReadDebts
    ));
    assert!(matches!(
        credential_qualification(true, Some(true), None),
        Blocked
    ));
    assert!(matches!(
        credential_qualification(true, Some(true), Some(-1)),
        Blocked
    ));
    assert!(matches!(
        credential_qualification(true, Some(true), Some(0)),
        Blocked
    ));
    assert!(matches!(
        credential_qualification(true, Some(true), Some(1)),
        ReadLateKey
    ));
}

#[test]
fn only_a_settled_prepared_adoption_advances_the_debt_scan() {
    use super::qualify_rules::{retirement_adoption_action, AdoptionAction};
    use AdoptionAction::{Blocked, Driver, NextDebt, ReadReceipt};

    assert!(matches!(
        retirement_adoption_action::<u8>(false, None),
        Blocked
    ));
    assert!(matches!(
        retirement_adoption_action(true, Some(Ok::<_, u8>(true))),
        NextDebt
    ));
    assert!(matches!(
        retirement_adoption_action(true, Some(Ok::<_, u8>(false))),
        Blocked
    ));
    assert!(matches!(
        retirement_adoption_action::<u8>(true, None),
        ReadReceipt
    ));
    assert!(matches!(
        retirement_adoption_action(true, Some(Err(7_u8))),
        Driver(7)
    ));
    assert!(matches!(
        retirement_adoption_action(false, Some(Err(7_u8))),
        Blocked
    ));
}

#[test]
fn only_a_scalar_owned_settlement_advances_without_adoption() {
    use super::qualify_rules::{direct_debt_action, DirectDebtAction::*};

    let classify =
        |sandbox, owner, status| direct_debt_action(sandbox, owner, status, "local", "owner");
    assert!(matches!(
        classify(Some("local"), Some("owner"), Some("settled")),
        NextDebt
    ));
    assert!(matches!(
        classify(Some("local"), Some("owner"), Some("pending")),
        ReadAdoption
    ));
    assert!(matches!(
        classify(Some("local"), Some("pool"), Some("settled")),
        ReadAdoption
    ));
    for candidate in [
        (Some("local"), None, Some("settled")),
        (Some("local"), Some("owner"), None),
        (None, Some("owner"), Some("settled")),
        (Some("foreign"), Some("owner"), Some("settled")),
    ] {
        assert!(matches!(
            classify(candidate.0, candidate.1, candidate.2),
            Blocked
        ));
    }
}
