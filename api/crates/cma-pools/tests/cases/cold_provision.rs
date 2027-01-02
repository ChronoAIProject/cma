use cma_pools::{
    cold_provision::{cold_provision_owner, cold_target_needs_wake},
    warm_pool::WarmPoolStatus,
};

#[test]
fn cold_provision_keeps_the_router_owner_and_exact_wake() {
    assert_eq!(cold_provision_owner(Some("owner".into()), "member"), "owner");
    assert_eq!(cold_provision_owner(Some(String::new()), "member"), "");
    assert_eq!(cold_provision_owner(None, "member"), "member");
    for (status, wake) in [
        (WarmPoolStatus::Preparing, true),
        (WarmPoolStatus::Active, false),
        (WarmPoolStatus::Draining, true),
        (WarmPoolStatus::Removing, true),
        (WarmPoolStatus::Retired, true),
    ] {
        assert_eq!(cold_target_needs_wake(status), wake);
    }
}
