use crate::gateway_config_decision::gateway_origin_end_rule;
use crate::process_endpoint_decision::process_https_endpoint_rule;

verus! {

pub open spec fn relay_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn canonical_relay_binding(id: Seq<u8>) -> bool {
    id.len() == 36 && id.take(4) =~= seq![98u8, 110, 100, 95]
        && forall|i: int| 4 <= i < 36 ==> relay_hex(#[trigger] id[i])
}

pub open spec fn relay_binding_id_rule(id: Seq<u8>, valid: bool) -> bool {
    valid == canonical_relay_binding(id)
}

pub open spec fn relay_bindings_rule(bindings: Seq<String>, valid: bool) -> bool {
    valid == (1 <= bindings.len() <= 32 && forall|i: int| 0 <= i < bindings.len()
        ==> canonical_relay_binding(vstd::utf8::encode_utf8((#[trigger] bindings[i])@)))
}

pub open spec fn relay_suffix() -> Seq<u8> {
    seq![47u8, 101, 118, 101, 110, 116, 45, 103, 97, 116, 101, 119, 97, 121, 47, 109, 99, 112]
}

pub open spec fn relay_endpoint_rule(
    source: &str, canonical: &str, upstream: &str, public_origin: Seq<u8>, valid: bool,
) -> bool {
    valid == (source@ == canonical@ && source@ != upstream@
        && vstd::utf8::encode_utf8(upstream@) =~= public_origin + relay_suffix())
}

pub open spec fn relay_target_rule(
    parts: &EndpointParts<'_>, source: &str, canonical: &str, upstream: &str,
    origin: Seq<u8>, bindings: Seq<String>, valid: bool,
) -> bool {
    valid == (process_https_endpoint_rule(parts, true)
        && (exists|end: usize| #[trigger] gateway_origin_end_rule(origin, end)
            && relay_endpoint_rule(source, canonical, upstream, origin.take(end as int), true))
        && relay_bindings_rule(bindings, true))
}
}
