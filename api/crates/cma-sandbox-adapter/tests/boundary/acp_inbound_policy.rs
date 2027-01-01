use cma_runtime_wire::hosted::acp_inbound::permission_id;
use cma_runtime_wire::PermissionLocator;
use cma_sandbox_adapter::{hosted_acp_inbound as inbound, hosted_acp_inbound_policy::*};
use serde_json::json;

#[test]
fn inbound_frames_use_actual_json_headers() {
    assert_eq!(inbound::method(&json!({"method":"cma/codex/credentials"})), InboundMethod::Subscription);
    assert_eq!(inbound::method(&json!({"method":"session/update"})), InboundMethod::Update);
    assert_eq!(inbound::method(&json!({"method":"session/request_permission"})), InboundMethod::Permission);
    assert_eq!(inbound::method(&json!({"method":"elicitation/create"})), InboundMethod::SignIn);
    assert_eq!(inbound::method(&json!({"method":"other"})), InboundMethod::Unknown);
    assert_eq!(inbound::method(&json!({"method":null})), InboundMethod::None);
    assert!(inbound::response_id(&json!({"id":null})).is_some());
    assert!(inbound::response_id(&json!({"id":"x","method":null})).is_none());
    assert!(inbound::response_id(&json!({"result":{}})).is_none());
    assert!(inbound::is_prompt_outcome(&json!({"error":null})));
    assert!(inbound::is_prompt_outcome(&json!({"result":{"stopReason":null}})));
    assert!(!inbound::is_prompt_outcome(&json!({"result":{}})));
    assert!(passive_terminal(false,Some(true),Some(true)));
    assert!(!passive_terminal(true,Some(true),Some(true)));
    assert!(!passive_terminal(false,None,Some(true)));
    assert!(inbound_scope_activity(true,false));
    assert!(!inbound_scope_activity(true,true));
}

#[test]
fn retained_locator_keeps_exact_original_refusals() {
    use inbound::LocatorRefusal::*;
    let malformed = PermissionLocator::new("{");
    assert_eq!(inbound::restore_locator("wrong", &malformed, "session").err(),Some(Request));
    assert_eq!(inbound::restore_locator(&permission_id(&malformed), &malformed, "session").err(),Some(Encoding));
    let locator = |version,call| PermissionLocator::new(json!({
        "version":version, "session":"session", "call":call,
        "options":[{"id":"first","kind":"allow_once"},{"id":"second","kind":"reject_always"}]
    }).to_string());
    let original = locator(1,json!("call"));
    let id = permission_id(&original);
    let restored = inbound::restore_locator(&id,&original,"session").unwrap();
    assert_eq!(restored.call,json!("call"));
    assert_eq!(restored.options[0].option_id.0.as_ref(),"first");
    assert_eq!(restored.options[1].option_id.0.as_ref(),"second");
    assert_eq!(inbound::restore_locator(&id,&original,"other").err(),Some(Scope));
    let other_version = locator(2,json!("call"));
    assert_eq!(inbound::restore_locator(&permission_id(&other_version),&other_version,"session").err(),Some(Scope));
    let other_call = locator(1,json!({}));
    assert_eq!(inbound::restore_locator(&permission_id(&other_call),&other_call,"session").err(),Some(Scope));
}

#[test]
fn legacy_permission_reply_preserves_first_preferred_original_option() {
    use agent_client_protocol_schema::v1::{PermissionOption, PermissionOptionId, PermissionOptionKind::*};
    use cma_sandbox_contract::conversation::PermissionDecision::*;
    let option = |id: &str, kind| PermissionOption::new(PermissionOptionId::new(id), String::new(), kind);
    let options = [
        option("always",AllowAlways), option("denied",RejectAlways),
        option("first-once",AllowOnce), option("second-once",AllowOnce),
        option("first-deny",RejectOnce), option("second-deny",RejectOnce),
    ];
    assert_eq!(inbound::outcome_for(Allow,&options),json!({"outcome":"selected","optionId":"first-once"}));
    assert_eq!(inbound::outcome_for(Deny,&options),json!({"outcome":"selected","optionId":"first-deny"}));
    assert_eq!(inbound::outcome_for(Abort,&options),json!({"outcome":"cancelled"}));
    assert_eq!(inbound::outcome_for(Allow,&options[..2]),json!({"outcome":"selected","optionId":"always"}));
    assert_eq!(inbound::outcome_for(Deny,&options[..2]),json!({"outcome":"selected","optionId":"denied"}));
    assert_eq!(inbound::outcome_for(Allow,&options[4..]),json!({"outcome":"cancelled"}));
    let mut many=vec![option("other",RejectOnce);129];
    many.extend([option("fallback",AllowAlways),option("late-preferred",AllowOnce)]);
    assert_eq!(inbound::outcome_for(Allow,&many),json!({"outcome":"selected","optionId":"late-preferred"}));
}
