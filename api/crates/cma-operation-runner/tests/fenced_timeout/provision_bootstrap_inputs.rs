use cma_operation_runner::fenced_timeout::provision_bootstrap_inputs::*;

#[test]
fn bootstrap_inputs_keep_original_payloads_and_refusals() {
    type Seen = BootstrapHomeObservation<u64, u64, u64, u64, u64>;
    use BootstrapHomeAction as Action;
    assert_eq!(
        provision_bootstrap_home(Seen::Home(Some(17))),
        Action::Validate(17)
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Validated(17, Ok(()))),
        Action::ReadAttachment(17)
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Validated(17, Err(19))),
        Action::InvalidAuthority
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Attachment(Some(21))),
        Action::BuildTarget(21)
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Attachment(None)),
        Action::InvalidAuthority
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Identity(Err(27))),
        Action::Refuse(27)
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Identity(Ok(23))),
        Action::ValidateTarget(23)
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Target(23, Err(25))),
        Action::Refuse(25)
    );
    assert_eq!(
        provision_bootstrap_home(Seen::Target(23, Ok(()))),
        Action::Ready(23)
    );
    assert_eq!(
        provision_bootstrap_execution(Some((600, 1800, 1000))),
        Some((600, 1800, 1000))
    );
    assert_eq!(provision_bootstrap_execution(Some((600, 599, 1000))), None);
    assert_eq!(provision_bootstrap_execution(None), None);
    assert_eq!(provision_bootstrap_clock::<u8>(Ok(17)), 17);
    assert_eq!(provision_bootstrap_clock(Err(19u8)), 0);
    assert_eq!(provision_bootstrap_fingerprint::<u64, u8>(Ok(17)), Some(17));
    assert_eq!(provision_bootstrap_fingerprint::<u64, u8>(Err(19)), None);
}
