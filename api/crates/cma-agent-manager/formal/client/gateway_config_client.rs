use cma_agent_manager::{gateway_address_plan, gateway_api_path_valid, GatewayAddressPlan};
use vstd::prelude::*;

verus! {

pub fn check_gateway_address_plan(
    base: Option<String>, public: Option<String>, api: bool, aliases: usize,
    binding: bool, reset: bool,
) {
    let ghost input_base = base;
    let ghost input_public = public;
    let actual = gateway_address_plan(base, public, api, aliases, binding, reset);
    let ghost output = actual;
    let disabled = gateway_address_plan(Some("".to_owned()), None, false, 0, false, false);
    let flag = gateway_address_plan(None, None, false, 0, true, false);
    let paired = gateway_address_plan(Some("base".to_owned()), Some("public".to_owned()), true, 8, true, true);
    let ghost has_base = input_base is Some && input_base->0@.len() > 0;
    let ghost has_public = input_public is Some && input_public->0@.len() > 0;
    let ghost may_be_disabled = !has_base && !has_public && !api && aliases == 0 && !binding && !reset;
    let ghost correct = match output {
        GatewayAddressPlan::Disabled => may_be_disabled,
        GatewayAddressPlan::Configured { base, public } =>
            has_base && has_public && base@ == input_base->0@ && public@ == input_public->0@,
        GatewayAddressPlan::Refused => !may_be_disabled && !(has_base && has_public),
    };
    proof { reveal_strlit(""); reveal_strlit("base"); reveal_strlit("public"); }
    assert(correct); // checks gateway_address_plan_rule as gateway_address_plan_rule with gateway_config_client::check_gateway_address_plan in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(disabled is Disabled && flag is Refused && paired is Configured);
}

pub fn check_gateway_path(path: &[u8]) {
    let valid = gateway_api_path_valid(path);
    let root = gateway_api_path_valid(&[47]);
    let clean = gateway_api_path_valid(&[47, 65, 95, 45, 47, 49]);
    let repeated = gateway_api_path_valid(&[47, 65, 47, 47, 66]);
    let trailing = gateway_api_path_valid(&[47, 65, 47]);
    let ghost correct = path.len() > 0 && path@[0] == 47 && (path.len() == 1 || (
        path@[path.len() - 1] != 47 && forall|i: int| 1 <= i < path.len() ==> {
            let byte = #[trigger] path@[i];
            48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95 || byte == 45
                || (byte == 47 && path@[i-1] != 47)
        }
    ));
    assert(valid == correct); // checks gateway_api_path_rule as gateway_api_path_rule with gateway_config_client::check_gateway_path in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(root && clean && !repeated && !trailing);
}
}
