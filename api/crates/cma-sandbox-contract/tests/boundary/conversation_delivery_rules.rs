use cma_sandbox_contract::conversation_delivery_rules::{
    delivery_route, watch_allowed, DeliveryRoute as D, HandlerResult as R,
};

#[test]
fn delivery_reply_preserves_the_original_close_and_refusal_order() {
    assert_eq!(delivery_route(true, true, false, R::IdentityConflict), D::RefuseAndContinue);
    assert_eq!(delivery_route(true, false, false, R::IdentityConflict), D::AmbiguousAndClose);
    assert_eq!(delivery_route(true, false, false, R::Unsupported), D::RefuseAndContinue);
    assert_eq!(delivery_route(false, false, false, R::Unsupported), D::AmbiguousAndClose);
    assert_eq!(delivery_route(false, false, true, R::PromptNotWritten), D::RefuseAndClose);
    assert_eq!(delivery_route(false, false, false, R::PromptNotWritten), D::AmbiguousAndClose);
    assert_eq!(delivery_route(false, false, false, R::Written), D::Written);
}

#[test]
fn watch_refuses_legacy_and_foreign_owners() {
    assert!(watch_allowed(false, None));
    assert!(!watch_allowed(true, None));
    assert!(!watch_allowed(false, Some(true)));
    assert!(!watch_allowed(true, Some(false)));
    assert!(watch_allowed(true, Some(true)));
}

#[test]
fn watch_observation_checks_shapes_then_both_owners() {
    use cma_sandbox_contract::conversation_delivery_rules::watch_observation_allowed;

    assert!(!watch_observation_allowed(
        true, true, true, false,
        || panic!("a missing history watch must prevent the progress owner read"),
        || panic!("a missing history watch has no owner to read"),
    ));
    assert!(!watch_observation_allowed(
        true, true, true, true,
        || false,
        || panic!("a foreign progress watch must prevent the history owner read"),
    ));
    assert!(!watch_observation_allowed(
        true, true, true, true, || true, || false,
    ));
    assert!(watch_observation_allowed(
        true, false, true, false, || true, || true,
    ));
}
