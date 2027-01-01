use cma_sandbox_adapter::provider_relay_policy::{
    provider_relay_admission, provider_relay_envelope, provider_relay_envelope_rule,
    provider_relay_identity, provider_relay_origin, relay_envelope_byte, RelayIdentity, RelayOrigin,
};
use vstd::prelude::*;

verus! {

pub fn check_provider_relay_origin(origin: RelayOrigin<'_>) {
    let ghost refused = origin.scheme@ != "https"@
        || origin.host is None
        || origin.username@.len() > 0
        || origin.password is Some
        || origin.query is Some
        || origin.fragment is Some
        || (origin.path@.len() != 0 && origin.path@ != "/"@);
    let result = provider_relay_origin(origin);
    assert(result == !refused); // checks provider_relay_origin_rule with check_provider_relay_origin in hosted_provider_relay::relay_preserves_the_original_origin_and_endpoint
}

spec fn literal_envelope_byte(value: Seq<u8>, provenance: Seq<u8>, position: int) -> bool {
    let byte = value[position];
    let scope_end = 7 + provenance.len();
    if position < 7 {
        byte == (b"cma_pt_"@)[position]
    } else if position < scope_end {
        byte == provenance[position - 7] && byte != b'_'
    } else if position == scope_end {
        byte == b'_'
    } else {
        (b'0' <= byte && byte <= b'9') || (b'a' <= byte && byte <= b'f')
    }
}

pub fn check_provider_relay_envelope(value: &[u8], provenance: &[u8]) {
    let result = provider_relay_envelope(value, provenance);
    let ghost expected = value@.len() == 72 + provenance@.len()
        && forall |position: int| 0 <= position < value@.len() ==>
            #[trigger] literal_envelope_byte(value@, provenance@, position);
    proof {
        if value@.len() == 72 + provenance@.len() {
            assert forall |position: int| 0 <= position < value@.len() implies
                #[trigger] relay_envelope_byte(value@, provenance@, position)
                    == literal_envelope_byte(value@, provenance@, position) by {};
            assert forall |position: int| 0 <= position < value@.len() implies
                #[trigger] literal_envelope_byte(value@, provenance@, position)
                    == relay_envelope_byte(value@, provenance@, position) by {};
        }
    }
    assert(result == expected); // checks provider_relay_envelope_rule with check_provider_relay_envelope in hosted_provider_relay::relay_envelope_accepts_only_the_original_scope_and_lowercase_spelling
}

pub fn check_provider_relay_admission(origin: RelayOrigin<'_>, value: &[u8], provenance: &[u8]) {
    let ghost rejected_origin = origin.scheme@ != "https"@
        || origin.host is None
        || origin.username@.len() > 0
        || origin.password is Some
        || origin.query is Some
        || origin.fragment is Some
        || (origin.path@.len() != 0 && origin.path@ != "/"@);
    let ghost accepted_envelope = provider_relay_envelope_rule(value@, provenance@, true);
    let result = provider_relay_admission(origin, value, provenance);
    assert(!result == (rejected_origin || !accepted_envelope)); // checks provider_relay_admission_rule with check_provider_relay_admission in hosted_provider_relay::relay_preserves_the_original_origin_and_endpoint
}

pub fn check_provider_relay_identity(left: Option<RelayIdentity<'_>>, right: Option<RelayIdentity<'_>>) {
    let ghost expected = (left is None && right is None)
        || (left is Some && right is Some
            && left->Some_0.origin@ == right->Some_0.origin@
            && left->Some_0.endpoint@ == right->Some_0.endpoint@
            && left->Some_0.credential@ == right->Some_0.credential@);
    let result = provider_relay_identity(left, right);
    assert(result == expected); // checks provider_relay_identity_rule with check_provider_relay_identity in hosted_provider_relay::relay_identity_includes_every_retained_transport_field
}

}
