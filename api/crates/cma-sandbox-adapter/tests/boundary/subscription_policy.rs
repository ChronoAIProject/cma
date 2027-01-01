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

#[test]
fn subscription_deferred_login_boundaries() {
    assert!(subscription_deferred_login(true,true)); assert!(!subscription_deferred_login(true,false)); assert!(!subscription_deferred_login(false,true));
}

#[test]
fn subscription_login_credential_allowed_boundaries() {
    assert!(subscription_login_credential_allowed(Some((1,1)))); assert!(!subscription_login_credential_allowed(None)); assert!(!subscription_login_credential_allowed(Some((1,0)))); assert!(!subscription_login_credential_allowed(Some((0,1))));
}

#[test]
fn subscription_login_reply_allowed_boundaries() {
    assert!(subscription_login_reply_allowed(false,Some(true))); assert!(!subscription_login_reply_allowed(true,Some(true))); assert!(!subscription_login_reply_allowed(false,None));
}

#[test]
fn subscription_binding_owned_boundaries() {
    assert!(subscription_binding_owned(true,Some(true))); assert!(!subscription_binding_owned(true,Some(false))); assert!(!subscription_binding_owned(false,Some(true)));
}

#[test]
fn subscription_request_allowed_boundaries() {
    assert!(subscription_request_allowed(true,Some(true))); assert!(!subscription_request_allowed(true,Some(false))); assert!(!subscription_request_allowed(false,Some(true)));
}
