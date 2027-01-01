use cma_sandbox_contract::inspection_admission_rules::{
    InspectionMode, inspection_fallback, inspection_pending, inspection_ready,
};

#[test]
fn inspection_rules_preserve_mode_and_watch() {
    let owned_watch = String::from("held inspection");
    let pending = InspectionMode::Pending(owned_watch);
    let observed = inspection_pending(&pending).unwrap();
    match &pending {
        InspectionMode::Pending(original) => assert!(std::ptr::eq(original, observed)),
        _ => panic!("missing original watch"),
    }
    assert!(!inspection_fallback(&pending));
    for (mode, fallback) in [
        (InspectionMode::<String>::Ready, false),
        (InspectionMode::OwnerReopen, true),
        (InspectionMode::PublisherReopen, true),
        (InspectionMode::InitialInstall, true),
        (InspectionMode::ClaimedAgentStart, true),
    ] {
        assert!(inspection_pending(&mode).is_none());
        assert_eq!(inspection_fallback(&mode), fallback);
    }
    assert!(inspection_ready(None));
    assert!(!inspection_ready(Some(false)));
    assert!(inspection_ready(Some(true)));
}
