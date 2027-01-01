use cma_core_store::sandbox_transactions::launch_repair_receipt::rules::{
    launch_repair_guard_pending, launch_repair_guard_route, launch_repair_missing_field,
    launch_repair_parent_matches, GuardRoute,
};

#[test]
fn launch_receipt_rules_keep_refusal_and_order() {
    let guard = 11;
    assert!(matches!(
        launch_repair_guard_route(true, Some(&guard)),
        GuardRoute::Read(value) if std::ptr::eq(value, &guard)
    ));
    assert!(matches!(
        launch_repair_guard_route(false, Some(&guard)),
        GuardRoute::Refused
    ));
    assert!(matches!(
        launch_repair_guard_route::<u64>(true, None),
        GuardRoute::Refused
    ));
    assert!(matches!(
        launch_repair_guard_route::<u64>(false, None),
        GuardRoute::Provided
    ));
    assert!(launch_repair_guard_pending(Some("guard_pending")));
    assert!(!launch_repair_guard_pending(Some("settled")));
    assert!(!launch_repair_guard_pending(None));

    let mut issued = [Some(&guard); 9];
    assert_eq!(launch_repair_missing_field(&issued), None);
    issued[5] = None;
    issued[2] = None;
    assert_eq!(launch_repair_missing_field(&issued), Some(2));

    assert!(launch_repair_parent_matches([true; 9], [true; 4]));
    for index in 0..9 {
        let mut matched = [true; 9];
        matched[index] = false;
        assert!(!launch_repair_parent_matches(matched, [true; 4]));
    }
    for index in 0..4 {
        let mut cleared = [true; 4];
        cleared[index] = false;
        assert!(!launch_repair_parent_matches([true; 9], cleared));
    }
}
