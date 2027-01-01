use cma_agent_manager::{
    gateway_origin_end_rule, process_https_endpoint_rule, relay_binding_id_valid,
    relay_bindings_rule, relay_bindings_valid, relay_endpoint_rule, relay_endpoints_valid,
    relay_target_valid, EndpointParts,
};
use vstd::prelude::*;

verus! {

pub fn check_binding_id(id: &[u8]) {
    let valid = relay_binding_id_valid(id);
    let exact: &[u8] = &[98, 110, 100, 95, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100,
        101, 102, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100, 101, 102];
    let accepted = relay_binding_id_valid(exact);
    let refused = relay_binding_id_valid(&[98, 110, 100, 95]);
    let ghost expected = id.len() == 36 && id@[0] == 98 && id@[1] == 110
        && id@[2] == 100 && id@[3] == 95
        && forall|i: int| 4 <= i < 36 ==> 48 <= #[trigger] id@[i] <= 57 || 97 <= id@[i] <= 102;
    proof {
        if expected {
            assert(id@.take(4) =~= seq![98u8, 110, 100, 95]);
        }
        assert(exact@.take(4) =~= seq![98u8, 110, 100, 95]);
        assert forall|i: int| 4 <= i < 36 implies
            48 <= #[trigger] exact@[i] <= 57 || 97 <= exact@[i] <= 102 by {
            assert(exact@[i] == seq![98u8, 110, 100, 95, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100,
                101, 102, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100, 101, 102][i]);
        };
    }
    assert(valid == expected); // checks relay_binding_id_rule as relay_binding_id_rule with provider_relay_client::check_binding_id in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(accepted && !refused);
}

pub fn check_binding_list(values: &[String]) {
    let valid = relay_bindings_valid(values);
    let empty = relay_bindings_valid(&[]);
    let selected = ["bnd_0123456789abcdef0123456789abcdef".to_owned()];
    let accepted = relay_bindings_valid(&selected);
    let bad = ["".to_owned()];
    let rejected = relay_bindings_valid(&bad);
    let ghost expected = 1 <= values.len() <= 32 && forall|i: int| 0 <= i < values.len() ==> {
        let id = vstd::utf8::encode_utf8((#[trigger] values@[i])@);
        id.len() == 36 && id[0] == 98 && id[1] == 110 && id[2] == 100 && id[3] == 95
            && forall|j: int| 4 <= j < 36 ==> 48 <= #[trigger] id[j] <= 57 || 97 <= id[j] <= 102
    };
    proof {
        reveal_strlit("");
        reveal_strlit("bnd_0123456789abcdef0123456789abcdef");
    }
    assert(valid == expected); // checks relay_bindings_rule as relay_bindings_rule with provider_relay_client::check_binding_list in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    proof {
        let text = "bnd_0123456789abcdef0123456789abcdef";
        assert(vstd::utf8::is_ascii_chars(text@));
        vstd::utf8::is_ascii_chars_encode_utf8(text@);
        let bytes = vstd::utf8::encode_utf8(text@);
        assert(bytes.take(4) =~= seq![98u8, 110, 100, 95]);
        assert forall|i: int| 4 <= i < 36 implies
            48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102 by {
            assert(text@[i] == seq!['b', 'n', 'd', '_', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
                'a', 'b', 'c', 'd', 'e', 'f', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
                'a', 'b', 'c', 'd', 'e', 'f'][i]);
        };
        assert(vstd::utf8::is_ascii_chars(""@));
        vstd::utf8::is_ascii_chars_encode_utf8(""@);
    }
    assert(!empty && accepted && !rejected);
}

pub fn check_endpoint(source: &str, canonical: &str, upstream: &str, origin: &[u8]) {
    let valid = relay_endpoints_valid(source, canonical, upstream, origin);
    let exact = relay_endpoints_valid("from", "from", "/event-gateway/mcp", &[]);
    let self_relay = relay_endpoints_valid("/event-gateway/mcp", "/event-gateway/mcp", "/event-gateway/mcp", &[]);
    let ghost target = origin@ + seq![47u8, 101, 118, 101, 110, 116, 45, 103, 97, 116, 101, 119, 97, 121, 47, 109, 99, 112];
    let ghost expected = source@ == canonical@ && source@ != upstream@
        && vstd::utf8::encode_utf8(upstream@) =~= target;
    assert(valid == expected); // checks relay_endpoint_rule as relay_endpoint_rule with provider_relay_client::check_endpoint in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    proof {
        reveal_strlit("from");
        reveal_strlit("/event-gateway/mcp");
        assert(vstd::utf8::is_ascii_chars("/event-gateway/mcp"@));
        vstd::utf8::is_ascii_chars_encode_utf8("/event-gateway/mcp"@);
        assert(vstd::utf8::encode_utf8("/event-gateway/mcp"@) =~= seq![47u8, 101, 118, 101, 110, 116, 45, 103,
            97, 116, 101, 119, 97, 121, 47, 109, 99, 112]);
    }
    assert(exact && !self_relay);
}

pub fn check_relay_target(
    parts: &EndpointParts<'_>, source: &str, canonical: &str, upstream: &str,
    origin: &[u8], bindings: &[String],
) {
    let accepted = relay_target_valid(parts, source, canonical, upstream, origin, bindings);
    let ghost route_matches = exists|end: usize| #[trigger] gateway_origin_end_rule(origin@, end)
        && relay_endpoint_rule(source, canonical, upstream, origin@.take(end as int), true);
    let ghost expected =
        process_https_endpoint_rule(parts, true) && route_matches && relay_bindings_rule(bindings@, true);
    assert(accepted == expected); // checks relay_target_rule as relay_target_rule with provider_relay_client::check_relay_target in process_config_boundary::gateway_and_relay_keep_exact_route_policies
}
}
