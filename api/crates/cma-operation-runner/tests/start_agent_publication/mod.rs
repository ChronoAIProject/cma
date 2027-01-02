use cma_operation_runner::fenced_timeout::start_agent_publication::*;

#[test]
fn publication_keeps_the_exact_existing_entry_first() {
    use RegistryPublication::*;
    assert_eq!(
        registry_publication(Some((true, true)), None),
        AlreadyPublished
    );
    assert_eq!(
        registry_publication(Some((false, true)), Some(true)),
        NotAttached
    );
    assert_eq!(
        registry_publication(Some((true, false)), Some(true)),
        NotAttached
    );
    assert_eq!(registry_publication(None, None), ReadStaged);
    assert_eq!(registry_publication(None, Some(false)), NotAttached);
    assert_eq!(registry_publication(None, Some(true)), RemoveStaged);
}

#[test]
fn activation_waits_for_the_actual_send() {
    use RegistryActivation::*;
    assert_eq!(registry_activation(false, None, None), Abort);
    assert_eq!(registry_activation(true, None, None), ReadTask);
    assert_eq!(registry_activation(true, Some(false), None), Abort);
    assert_eq!(registry_activation(true, Some(true), None), TakeActivation);
    assert_eq!(registry_activation(true, Some(true), Some(None)), Install);
    assert_eq!(
        registry_activation(true, Some(true), Some(Some(None))),
        SendActivation
    );
    assert_eq!(
        registry_activation(true, Some(true), Some(Some(Some(false)))),
        Abort
    );
    assert_eq!(
        registry_activation(true, Some(true), Some(Some(Some(true)))),
        Install
    );
}

#[test]
fn published_entry_requires_exact_conversation_and_live_ownership() {
    use RegistryPublishedRead::*;
    let expected = ("conversation", 3);
    let owned = Some(("conversation", 3, true, true));
    assert_eq!(registry_published_read(expected, None, None), Refuse);
    assert_eq!(registry_published_read(expected, owned, None), ReadOwner);
    assert_eq!(
        registry_published_read(expected, owned, Some(false)),
        Refuse
    );
    assert_eq!(registry_published_read(expected, owned, Some(true)), Accept);
    assert_eq!(
        registry_published_read(expected, Some(("conversation", 3, true, false)), None),
        Accept
    );
    assert_eq!(
        registry_published_read(expected, Some(("old", 3, true, true)), None),
        Refuse
    );
    assert_eq!(
        registry_published_read(expected, Some(("conversation", 2, true, true)), None),
        Refuse
    );
    assert_eq!(
        registry_published_read(expected, Some(("conversation", 3, false, true)), None),
        Refuse
    );
}

#[test]
fn verified_placement_requires_exact_recovery_and_authority() {
    use RegistryVerifiedPlacement::*;
    let expected = ("agent", "sandbox");
    let target = ("conversation", 3, 7);
    let lost = Some((Some("conversation"), 3, 7, true));
    assert_eq!(
        registry_verified_placement(expected, None, target, lost),
        Refuse
    );
    assert_eq!(
        registry_verified_placement(expected, Some(("agent", "foreign")), target, lost),
        Refuse
    );
    assert_eq!(
        registry_verified_placement(expected, Some(("foreign", "sandbox")), target, lost),
        Refuse
    );
    assert_eq!(
        registry_verified_placement(expected, Some(expected), target, lost),
        Recover
    );
    for drift in [
        None,
        Some((None, 3, 7, true)),
        Some((Some("old"), 3, 7, true)),
        Some((Some("conversation"), 2, 7, true)),
        Some((Some("conversation"), 3, 6, true)),
        Some((Some("conversation"), 3, 7, false)),
    ] {
        assert_eq!(
            registry_verified_placement(expected, Some(expected), target, drift),
            CheckWatermark
        );
    }
}
