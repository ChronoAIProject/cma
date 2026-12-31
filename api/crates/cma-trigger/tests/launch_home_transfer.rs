use cma_trigger::launch_home_transfer_rules::{
    classify_launch_home, launch_home_transfer, pending_launch_home_count,
    require_launch_home_write, LaunchHomeReservation,
};

#[test]
fn launch_home_rules_preserve_owner_and_transfer_order() {
    use LaunchHomeReservation::*;

    for (owner, state) in [
        (Some("other"), Some("reserved")),
        (Some("other"), Some("reused")),
        (Some("owner"), Some("consumed")),
        (Some("owner"), None),
        (None, Some("reserved")),
    ] {
        assert!(classify_launch_home("launch-a", "owner", owner, state).is_none());
    }
    let reserved =
        classify_launch_home("launch-a", "owner", Some("owner"), Some("reserved")).unwrap();
    assert!(matches!(reserved, Reserved("launch-a")));
    assert!(!reserved.checks_operator());
    assert!(reserved.counts_pending());
    let write = launch_home_transfer(&reserved).unwrap();
    assert_eq!(
        (*write.launch, write.state, write.decrement),
        ("launch-a", "reserved", true)
    );

    let reused = classify_launch_home("launch-a", "owner", Some("owner"), Some("reused")).unwrap();
    assert!(matches!(reused, Reused("launch-a")));
    assert!(reused.checks_operator());
    assert!(reused.counts_pending());
    let write = launch_home_transfer(&reused).unwrap();
    assert_eq!(
        (*write.launch, write.state, write.decrement),
        ("launch-a", "reused", false)
    );

    assert!(launch_home_transfer(&Legacy::<&str>).is_none());
    assert!(!Legacy::<&str>.counts_pending());
    assert!(!Legacy::<&str>.checks_operator());
    assert_eq!(require_launch_home_write(0, "capacity"), Err("capacity"));
    assert_eq!(require_launch_home_write(1, "capacity"), Ok(()));
    assert_eq!(require_launch_home_write(2, "capacity"), Err("capacity"));
    assert_eq!(
        pending_launch_home_count(Ok::<_, &str>(8), "capacity"),
        Ok(8)
    );
    assert_eq!(
        pending_launch_home_count(Err("decode"), "capacity"),
        Err("capacity")
    );
}
