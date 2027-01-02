use cma_sandbox_adapter::hosted_mutation_authority::{
    mutation_origin, mutation_receipt_matches, retained_home_matches, retained_target,
    MutationOrigin, RetainedTarget,
};

#[test]
fn original_fence_and_retained_target_keep_exact_evidence() {
    assert!(matches!(
        mutation_origin::<&str>(None, 5),
        MutationOrigin::Missing
    ));
    assert!(matches!(
        mutation_origin(Some((0, "receiver")), 5),
        MutationOrigin::Invalid
    ));
    assert!(matches!(
        mutation_origin(Some((6, "receiver")), 5),
        MutationOrigin::Invalid
    ));
    assert!(matches!(
        mutation_origin(Some((5, "receiver")), 5),
        MutationOrigin::Receiver("receiver")
    ));
    assert!(matches!(
        mutation_origin(Some((4, "receiver")), 5),
        MutationOrigin::Receiver("receiver")
    ));

    let expected = ("sandbox", 2);
    assert!(matches!(
        retained_target::<&str>(expected, expected, None),
        RetainedTarget::NoHome
    ));
    assert!(matches!(
        retained_target(expected, expected, Some("home")),
        RetainedTarget::VerifyHome("home")
    ));
    assert!(matches!(
        retained_target(expected, ("foreign", 2), Some("home")),
        RetainedTarget::Changed
    ));
    assert!(matches!(
        retained_target(expected, ("sandbox", 3), Some("home")),
        RetainedTarget::Changed
    ));
}

#[test]
fn home_and_echoed_receipt_keep_exact_identity() {
    assert!(retained_home_matches("home", "home"));
    assert!(!retained_home_matches("home", "gone"));
    assert!(mutation_receipt_matches((7, "first"), (7, "first")));
    assert!(!mutation_receipt_matches((7, "first"), (6, "first")));
    assert!(!mutation_receipt_matches((7, "first"), (7, "other")));
}
