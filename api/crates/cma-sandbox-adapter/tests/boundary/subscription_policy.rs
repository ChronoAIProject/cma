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

#[test]
fn delivery_preserves_the_reply_or_fixed_credential_refusal() {
    let captured = String::from("owned fixture");
    let original = captured.as_ptr();
    let sent = subscription_delivery(Some(captured)).unwrap();
    assert_eq!(sent.as_ptr(), original);
    assert_eq!(sent, "owned fixture");
    assert_eq!(
        subscription_delivery::<String>(None),
        Err((-32001, "Re-login with Codex subscription to continue")),
    );
}

#[test]
fn lanes_keep_the_original_source_and_refuse_otherwise() {
    assert_eq!(subscription_legacy_lane(Ok::<_, u64>(7u64)), Ok(7));
    assert_eq!(
        subscription_legacy_lane(Err::<u64, _>(9u64)),
        Err("admitted subscription binding requires an ownership policy")
    );
    assert_eq!(subscription_admitted_lane(Err::<u64, _>(9u64)), Ok(9));
    assert_eq!(
        subscription_admitted_lane(Ok::<_, u64>(7u64)),
        Err("subscription binding ownership")
    );
}

#[test]
fn custody_refuses_at_the_original_phase() {
    assert_eq!(subscription_custody_refusal(SubscriptionCustody::Source, true), None);
    assert_eq!(subscription_custody_refusal(SubscriptionCustody::Credential, true), None);
    assert_eq!(
        subscription_custody_refusal(SubscriptionCustody::Source, false),
        Some("subscription source ownership")
    );
    assert_eq!(
        subscription_custody_refusal(SubscriptionCustody::Credential, false),
        Some("subscription result ownership")
    );
}

#[test]
fn inputs_and_refresh_keep_actual_observed_values() {
    assert_eq!(subscription_inputs(Some(7u64), Some(9u32)), Some((7, 9)));
    assert_eq!(subscription_inputs(None::<u64>, Some(9u32)), None);
    assert_eq!(subscription_inputs(Some(7u64), None::<u32>), None);
    assert_eq!(subscription_inputs(None::<u64>, None::<u32>), None);
    assert!(subscription_refresh(Some(true)));
    assert!(!subscription_refresh(Some(false)));
    assert!(!subscription_refresh(None));
}
