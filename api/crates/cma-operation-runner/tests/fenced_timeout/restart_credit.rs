use cma_operation_runner::fenced_timeout::restart_credit_rules::*;

#[test]
fn restart_credit_precedes_new_pin_build() {
    use DispatchCredit::*;
    assert_eq!(
        dispatch_credit::<u8>(false, true, "owner", None, None),
        ReadParent
    );
    assert_eq!(
        dispatch_credit(false, true, "owner", Some(None), Some(Err(2))),
        MissingParent
    );
    assert_eq!(
        dispatch_credit(false, true, "owner", Some(Some("other")), Some(Err(2))),
        OwnerConflict
    );
    assert_eq!(
        dispatch_credit::<u8>(false, true, "owner", Some(Some("owner")), None),
        CheckStanding
    );
    assert_eq!(
        dispatch_credit(false, true, "owner", Some(Some("owner")), Some(Err(2))),
        Refused(2)
    );
    assert_eq!(
        dispatch_credit::<u8>(false, true, "owner", Some(Some("owner")), Some(Ok(()))),
        Proceed
    );
    assert_eq!(
        dispatch_credit(false, false, "owner", None, Some(Err(2))),
        Proceed
    );
    assert_eq!(
        dispatch_credit(true, true, "owner", Some(None), Some(Err(2))),
        Proceed
    );
}
