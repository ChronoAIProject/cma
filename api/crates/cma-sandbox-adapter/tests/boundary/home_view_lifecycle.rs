use cma_sandbox_adapter::home_view_lifecycle_policy::{
    home_view_source_check, HomeViewSourceCheck,
};

#[test]
fn restored_view_rechecks_until_the_original_binding() {
    assert!(matches!(
        home_view_source_check(None, Some("first")),
        HomeViewSourceCheck::ConfirmSource
    ));
    assert!(matches!(
        home_view_source_check(Some("first"), Some("first")),
        HomeViewSourceCheck::SameBinding
    ));
    for observed in [None, Some("different"), Some("")] {
        assert!(matches!(
            home_view_source_check(Some("first"), observed),
            HomeViewSourceCheck::ChangedBinding
        ));
    }
}
