use cma_sandbox_adapter::hosted_subscription_policy::*;

#[test]
fn exact_account_and_warm_boundaries() {
    assert!(subscription_account_allowed(None));
    assert!(subscription_account_allowed(Some(1)));
    assert!(subscription_account_allowed(Some(256)));
    assert!(!subscription_account_allowed(Some(0)));
    assert!(!subscription_account_allowed(Some(257)));
    assert!(subscription_warm_allowed(false,false));
    assert!(!subscription_warm_allowed(true,false));
    assert!(!subscription_warm_allowed(false,true));
    assert!(!subscription_warm_allowed(true,true));
}
