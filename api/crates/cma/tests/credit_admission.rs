#[path = "../src/store/credit_admission_rules.rs"]
mod rules;

use cma_core_store::credit_standing::CreditAdmission;
use layer2_core::sandbox::AgentOperationKind;
use rules::*;

#[test]
fn command_preflight_skips_interrupts_and_known_receipts() {
    use AgentOperationKind::{AnswerApproval, Interrupt, SendMessage, Steer};

    assert!(!command_credit_preflight::<u32, u32>(Interrupt, None));
    assert!(!command_credit_preflight(
        SendMessage,
        Some(Ok::<_, u32>(Some(13))),
    ));
    assert!(command_credit_preflight::<u32, u32>(Steer, Some(Ok(None))));
    assert!(command_credit_preflight::<u32, u32>(
        AnswerApproval,
        Some(Err(8)),
    ));
    assert!(command_credit_preflight::<u32, u32>(SendMessage, None));
}

#[test]
fn preflight_keeps_the_exact_parent_or_creation_owner() {
    assert_eq!(
        lifecycle_credit_payer(Some("sandbox"), "creation-owner"),
        LifecycleCreditPayer::Parent("sandbox")
    );
    assert_eq!(
        lifecycle_credit_payer(None::<&str>, "creation-owner"),
        LifecycleCreditPayer::Owner("creation-owner")
    );
}

#[test]
fn lifecycle_session_preserves_disabled_parent_and_owner_routes() {
    assert_eq!(lifecycle_credit_session(None::<u32>, Some(7), 19), None);
    assert_eq!(
        lifecycle_credit_session(Some(23), Some(7), 19),
        Some((23, LifecycleCreditPayer::Parent(7)))
    );
    assert_eq!(
        lifecycle_credit_session(Some(23), None::<u32>, 19),
        Some((23, LifecycleCreditPayer::Owner(19)))
    );
}

#[test]
fn a_first_effect_is_judged_for_the_owner_of_its_sandbox() {
    use FirstEffectCredit::{Check, ForeignParent, MissingParent, Unasked};

    for parent in [None, Some((7, "other")), Some((7, "owner"))] {
        assert_eq!(first_effect_credit(false, parent, "owner"), Unasked);
    }
    assert_eq!(
        first_effect_credit::<u32>(true, None, "owner"),
        MissingParent
    );
    assert_eq!(
        first_effect_credit(true, Some((7, "other")), "owner"),
        ForeignParent
    );
    assert_eq!(
        first_effect_credit(true, Some((7, "owner")), "owner"),
        Check(7)
    );
}

#[test]
fn lifecycle_session_rejects_missing_parent_and_keeps_driver_error() {
    assert_eq!(
        lifecycle_credit_parent_row::<u32, u32>(Ok(None)),
        Ok(Err(()))
    );
    assert_eq!(
        lifecycle_credit_parent_row::<u32, u32>(Ok(Some(7))),
        Ok(Ok(7))
    );
    assert_eq!(lifecycle_credit_parent_row::<u32, u32>(Err(19)), Err(19));
}

#[test]
fn canary_preflight_needs_fresh_material_and_skips_known_redemption() {
    assert!(!canary_credit_preflight::<u32, u32, u32>(None, None));
    assert!(!canary_credit_preflight(
        Some(13),
        Some(Ok::<_, u32>(Some(34)))
    ));
    assert!(canary_credit_preflight::<u32, u32, u32>(Some(13), None));
    assert!(canary_credit_preflight::<u32, u32, u32>(
        Some(13),
        Some(Ok(None))
    ));
    assert!(canary_credit_preflight::<u32, u32, u32>(
        Some(13),
        Some(Err(34))
    ));
}

#[test]
fn new_credit_verdict_distinguishes_disabled_denial_unavailable_and_driver_failure() {
    assert_eq!(new_credit_verdict::<u32>(None), Ok(Ok(())));
    assert_eq!(
        new_credit_verdict::<u32>(Some(Ok(CreditAdmission::Allowed))),
        Ok(Ok(()))
    );
    assert_eq!(
        new_credit_verdict::<u32>(Some(Ok(CreditAdmission::Restricted))),
        Ok(Err(NewCreditRefusal::Restricted))
    );
    assert_eq!(
        new_credit_verdict::<u32>(Some(Ok(CreditAdmission::Unavailable))),
        Ok(Err(NewCreditRefusal::Unavailable))
    );
    assert_eq!(new_credit_verdict::<u32>(Some(Err(19))), Err(19));
}
