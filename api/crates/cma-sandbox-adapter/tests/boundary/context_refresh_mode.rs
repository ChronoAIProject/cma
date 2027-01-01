use cma_sandbox_adapter::hosted_context_refresh_mode::admitted_goal_allows_refresh;

#[test]
fn requires_actual_goal_absence() {
    assert!(admitted_goal_allows_refresh(true));
    assert!(!admitted_goal_allows_refresh(false));
}
