use cma_sandbox_adapter::home_port_rules::{
    HomePreparationPlan, HomePreparationStep, home_preparation_route, home_scope_matches,
    home_scope_observed, native_finality_scope, selected_home_route,
};

#[test]
fn home_port_rules_keep_original_provider_and_scope() {
    assert!(matches!(
        home_preparation_route(HomePreparationPlan::<_, u32>::Existing(19), false),
        HomePreparationStep::Return(19)
    ));
    assert!(matches!(
        home_preparation_route(HomePreparationPlan::<u32, _>::Create(23), true),
        HomePreparationStep::Poll(23)
    ));
    assert!(matches!(
        home_preparation_route(HomePreparationPlan::<u32, _>::Create(29), false),
        HomePreparationStep::Withhold
    ));
    assert_eq!(selected_home_route(false, Some(19), Some(23)), Some(19));
    assert_eq!(selected_home_route(true, Some(19), Some(23)), Some(23));
    assert_eq!(selected_home_route(true, Some(19), None), None);
    assert_eq!(selected_home_route(false, None, Some(23)), None);
    assert_eq!(native_finality_scope(true, Some(19)), Some(19));
    assert_eq!(native_finality_scope(true, None::<u32>), None);
    assert_eq!(native_finality_scope(false, Some(19)), None);
    assert!(home_scope_matches(Some("original"), "original"));
    assert!(!home_scope_matches(Some("original"), "foreign"));
    assert!(!home_scope_matches(None, "original"));
    assert!(home_scope_observed(Some(true)));
    assert!(!home_scope_observed(Some(false)));
    assert!(!home_scope_observed(None));
}
