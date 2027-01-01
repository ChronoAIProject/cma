#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_relay_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RelayOrigin<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub path: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_relay_origin_rule(origin, result)))]
pub fn provider_relay_origin(origin: RelayOrigin<'_>) -> bool {
    origin.scheme == "https"
        && origin.host.is_some()
        && origin.username.is_empty()
        && origin.password.is_none()
        && origin.query.is_none()
        && origin.fragment.is_none()
        && (origin.path.is_empty() || origin.path == "/")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_relay_envelope_rule(value@, provenance@, result)))]
pub fn provider_relay_envelope(value: &[u8], provenance: &[u8]) -> bool {
    if value.len() < 72 || value.len() - 72 != provenance.len() {
        return false;
    }
    let prefix: &[u8] = b"cma_pt_";
    let separator = value.len() - 65;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant value.len() >= 72,
            value.len() - 72 == provenance.len(),
            separator == value.len() - 65,
            prefix.len() == 7,
            prefix@ =~= b"cma_pt_"@,
            forall |pos: int| 0 <= pos < index ==>
                #[trigger] relay_envelope_byte(value@, provenance@, pos),
    ))]
    for index in 0..value.len() {
        let byte = value[index];
        if index < prefix.len() {
            if byte != prefix[index] {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!relay_envelope_byte(value@, provenance@, index as int));
                }
                return false;
            }
        } else if index < separator {
            if byte == b'_' || byte != provenance[index - prefix.len()] {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!relay_envelope_byte(value@, provenance@, index as int));
                }
                return false;
            }
        } else if index == separator {
            if byte != b'_' {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!relay_envelope_byte(value@, provenance@, index as int));
                }
                return false;
            }
        } else if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!relay_envelope_byte(value@, provenance@, index as int));
            }
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_relay_admission_rule(origin, value@, provenance@, result)))]
pub fn provider_relay_admission(origin: RelayOrigin<'_>, value: &[u8], provenance: &[u8]) -> bool {
    provider_relay_origin(origin) && provider_relay_envelope(value, provenance)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RelayIdentity<'a> {
    pub origin: &'a str,
    pub endpoint: &'a str,
    pub credential: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_relay_identity_rule(left, right, result)))]
pub fn provider_relay_identity(
    left: Option<RelayIdentity<'_>>,
    right: Option<RelayIdentity<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.origin == right.origin
                && left.endpoint == right.endpoint
                && left.credential == right.credential
        }
        _ => false,
    }
}
