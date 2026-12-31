use cma_agent_manager::{
    gateway_address_plan, gateway_api_path_valid, gateway_origin_end, gateway_public_api_base_valid,
    gateway_serialized_base_matches, EndpointParts, GatewayAddressPlan,
};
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

pub fn check_serialized_base(raw: &[u8], serialized: &[u8]) {
    let valid = gateway_serialized_base_matches(raw, serialized);
    let accepted = gateway_serialized_base_matches(&[120], &[120, 47, 47]);
    let trailing = gateway_serialized_base_matches(&[120, 47], &[120, 47]);
    let wrong_tail = gateway_serialized_base_matches(&[120], &[120, 47, 121]);
    let ghost exact = 0 < raw.len() <= serialized.len() && raw@[raw.len() - 1] != 47
        && (forall|i: int| 0 <= i < raw.len() ==> #[trigger] serialized@[i] == raw@[i])
        && (forall|i: int| raw.len() <= i < serialized.len() ==> #[trigger] serialized@[i] == 47);
    assert(valid == exact); // checks gateway_serialized_base_rule as gateway_serialized_base_rule with gateway_config_client::check_serialized_base in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(accepted && !trailing && !wrong_tail);
}

pub fn check_public_api_base(
    raw: &[u8], serialized: &[u8], parts: &EndpointParts<'_>,
    host: Option<cma_agent_manager::GatewayHost<'_>>, path: &[u8],
) {
    use cma_agent_manager::GatewayHost;
    let valid = gateway_public_api_base_valid(raw, serialized, parts, host, path);
    let example = EndpointParts {
        scheme: "http", host: Some("localhost"), username: "",
        password_present: false, query_present: false, fragment_present: false,
    };
    let local = Some(GatewayHost::Domain("localhost"));
    let accepted = gateway_public_api_base_valid(&[120], &[120, 47], &example, local, &[47]);
    let foreign = gateway_public_api_base_valid(&[120], &[120, 47], &example, Some(GatewayHost::Domain("example.com")), &[47]);
    let trailing = gateway_public_api_base_valid(&[120, 47], &[120, 47], &example, local, &[47]);
    let loopback = EndpointParts {
        scheme: "http", host: Some("127.0.0.2"), username: "",
        password_present: false, query_present: false, fragment_present: false,
    };
    let ipv4 = gateway_public_api_base_valid(&[120], &[120, 47], &loopback, Some(GatewayHost::V4(0x7f00_0002)), &[47]);
    let outside = gateway_public_api_base_valid(&[120], &[120, 47], &loopback, Some(GatewayHost::V4(0x8000_0000)), &[47]);
    let ipv6 = gateway_public_api_base_valid(&[120], &[120, 47], &loopback, Some(GatewayHost::V6(1)), &[47]);
    let mapped = gateway_public_api_base_valid(&[120], &[120, 47], &loopback, Some(GatewayHost::V6(0x0000_0000_0000_0000_0000_ffff_7f00_0001)), &[47]);
    let ghost loopback = match host {
        Some(GatewayHost::Domain(name)) => name@ == "localhost"@,
        Some(GatewayHost::V4(bits)) => (bits as int) / 16_777_216 == 127,
        Some(GatewayHost::V6(bits)) => bits == 1,
        None => false,
    };
    let ghost endpoint = host is Some && (parts.scheme@ == "https"@
        || (parts.scheme@ == "http"@ && loopback))
        && parts.username@.len() == 0 && !parts.password_present
        && !parts.query_present && !parts.fragment_present;
    let ghost canonical = 0 < raw.len() <= serialized.len() && raw@[raw.len() - 1] != 47
        && (forall|i: int| 0 <= i < raw.len() ==> #[trigger] serialized@[i] == raw@[i])
        && (forall|i: int| raw.len() <= i < serialized.len() ==> #[trigger] serialized@[i] == 47);
    let ghost clean_path = path.len() > 0 && path@[0] == 47 && (path.len() == 1 || (
        path@[path.len() - 1] != 47 && forall|i: int| 1 <= i < path.len() ==> {
            let byte = #[trigger] path@[i];
            48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95 || byte == 45
                || (byte == 47 && path@[i-1] != 47)
        }
    ));
    assert(valid == (endpoint && raw.len() <= 2_048 && canonical && clean_path)); // checks gateway_public_api_base_rule as gateway_public_api_base_rule with gateway_config_client::check_public_api_base in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    proof { reveal_strlit(""); reveal_strlit("http"); reveal_strlit("localhost"); reveal_strlit("127.0.0.2"); reveal_strlit("example.com"); }
    assert(accepted && !foreign && !trailing);
    assert(ipv4 && !outside && ipv6 && !mapped);
}

pub fn check_fallback_end(origin: &[u8]) {
    let end = gateway_origin_end(origin);
    let unchanged = gateway_origin_end(&[120, 47, 121]);
    let stripped = gateway_origin_end(&[120, 47, 47]);
    let all_slashes = gateway_origin_end(&[47, 47]);
    let empty = gateway_origin_end(&[]);
    assert(end <= origin.len() && (end == 0 || origin@[end as int - 1] != 47) && (forall|i: int| end <= i < origin.len() ==> #[trigger] origin@[i] == 47)); // checks gateway_origin_end_rule as gateway_origin_end_rule with gateway_config_client::check_fallback_end in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(unchanged == 3 && stripped == 1 && all_slashes == 0 && empty == 0);
}
}
