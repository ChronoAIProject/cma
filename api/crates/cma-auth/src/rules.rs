//! Rules over the parsed inputs used at authentication boundaries.

use std::collections::HashSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::std_specs::hash::hash_set_inv;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The next authentication counter must fit in a signed BSON integer.
// Rule — Increment the custody counter exactly once when the resulting value fits in signed BSON.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures auth_counter_rule(value, next)))]
pub fn increment_auth_counter(value: u64) -> Option<u64> {
    if value < i64::MAX as u64 {
        Some(value + 1)
    } else {
        None
    }
}

/// A login is live only while the expiry is strictly in the future.
// Rule — A stored browser login is live precisely while its expiry is in the future.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures browser_expiry_rule(remaining_nanos, live)))]
pub fn browser_expiry_is_live(remaining_nanos: Option<u128>) -> bool {
    match remaining_nanos {
        Some(nanos) => nanos != 0,
        None => false,
    }
}

// Rule — Credit the observed admission wait in full only up to the existing allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures browser_admission_wait_rule(waited_nanos, allowance_nanos, fits)))]
pub fn browser_admission_wait_fits(waited_nanos: u128, allowance_nanos: u128) -> bool {
    waited_nanos <= allowance_nanos
}

/// Provider key identifiers have one through 256 bytes in the key alphabet.
// Rule — Provider key identifiers use one through 256 bytes of the documented ASCII alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == provider_key_id_rule(value.spec_bytes())))]
pub fn valid_provider_key_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty() && bytes.len() <= 256 && valid_identifier_bytes(value)
}

// Rule — A key scope has at most 1000 distinct provider IDs and every ID is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == scope_key_ids_rule(ids@)))]
pub fn scope_key_ids_valid(ids: &[String]) -> bool {
    if ids.len() > 1000 {
        return false;
    }
    let mut seen = HashSet::<String>::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ids.len(), ids.len() <= 1000,
            hash_set_inv(&seen),
            forall |key: Seq<char>| #[trigger] seen.deep_view().contains(key)
                <==> exists |i: int| 0 <= i < index && (#[trigger] ids@[i])@ == key,
            forall |i: int| 0 <= i < index ==> provider_key_id_rule(vstd::utf8::encode_utf8((#[trigger] ids@[i])@)),
            forall |i: int, j: int| #![trigger ids@[i], ids@[j]]
                0 <= i < j < index ==> ids@[i]@ != ids@[j]@,
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        let id = ids[index].as_str();
        if !valid_provider_key_id(id) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!provider_key_id_rule(vstd::utf8::encode_utf8(ids@[index as int]@)));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous_keys = seen.deep_view(); }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(vstd::laws_eq::obeys_deep_eq::<String>()) by {
                reveal(vstd::laws_eq::obeys_deep_eq);
            }
        }
        let inserted = seen.insert(ids[index].clone());
        if !inserted {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(previous_keys.contains(id@));
                let earlier = choose |i: int| 0 <= i < index && (#[trigger] ids@[i])@ == id@;
                assert(ids@[earlier]@ == ids@[index as int]@);
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |key: Seq<char>| #[trigger] seen.deep_view().contains(key)
                == (exists |i: int| 0 <= i <= index && (#[trigger] ids@[i])@ == key) by {
                if key == id@ {
                    assert(ids@[index as int]@ == key);
                } else if seen.deep_view().contains(key) {
                    assert(previous_keys.contains(key));
                } else if exists |i: int| 0 <= i <= index && (#[trigger] ids@[i])@ == key {
                    let i = choose |i: int| 0 <= i <= index && (#[trigger] ids@[i])@ == key;
                    assert(i < index);
                    assert(previous_keys.contains(key));
                }
            }
            assert forall |i: int, j: int| 0 <= i < j <= index implies ids@[i]@ != ids@[j]@ by {
                if j == index {
                    if ids@[i]@ == id@ {
                        assert(previous_keys.contains(id@));
                    }
                }
            }
        }
        index += 1;
    }
    true
}

/// Check the identifier alphabet independently of its use's length limit.
// Rule — Every identifier byte is an ASCII letter, digit, hyphen, underscore or period.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == identifier_bytes_rule(value.spec_bytes())))]
pub fn valid_identifier_bytes(value: &str) -> bool {
    value.as_bytes().iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == identifier_byte_rule(*byte)))]
        |byte| {
            byte.is_ascii_uppercase()
                || byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(*byte, b'-' | b'_' | b'.')
        },
    )
}

/// Lexical gate used before looking up an opaque login token.
// Rule — An issued opaque browser token takes exactly 64 ASCII hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == issued_token_rule(value.spec_bytes())))]
pub fn is_issued_token_format(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == token_byte_rule(*byte)))]
        |byte| {
            byte.is_ascii_digit() || matches!(*byte, b'A'..=b'F' | b'a'..=b'f')
        },
    )
}

/// A redirect path component is a single nonempty opaque identifier.
// Rule — A redirect identifier is nonempty and uses the permitted URI alphabet without navigation segments.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == redirect_segment_rule(value.spec_bytes())))]
pub fn opaque_path_segment(value: &str) -> bool {
    let bytes = value.as_bytes();
    let dot_segment = match bytes.len() {
        1 => bytes[0] == b'.',
        2 => bytes[0] == b'.' && bytes[1] == b'.',
        _ => false,
    };
    !bytes.is_empty()
        && !dot_segment
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == redirect_byte_rule(*byte)))]
            |byte| {
                byte.is_ascii_uppercase()
                    || byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(*byte, b'-' | b'_' | b'.' | b'~')
            },
        )
}

/// An unconfirmed link gets five failed confirmation attempts.
// Rule — Refuse a new confirmation attempt after five recorded failures.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures confirmation_budget_rule(failures, available)))]
pub fn confirmation_budget_available(failures: u8) -> bool {
    failures < 5
}

/// Gateway workers need both workflow capabilities. Audit writes also need
/// the named audit permission.
// Rule — Require both Gateway capabilities and also the separate audit-write permission for an audit request.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_permission_rule(audit, audit_write, manage_bindings, manage_records, allowed)))]
pub fn worker_permissions_allow(
    audit: bool,
    audit_write: bool,
    manage_bindings: bool,
    manage_records: bool,
) -> bool {
    manage_bindings && manage_records && (!audit || audit_write)
}

/// Only one textual Origin header may name an explicitly configured origin.
// Rule — Accept exactly one textual Origin matching a configured origin byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == browser_origin_rule(origin, extra_header, configured)))]
pub fn browser_origin_is_allowed(
    origin: Option<&str>,
    extra_header: bool,
    configured: &[String],
) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    !extra_header
        && configured.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == origin_name_rule(origin, candidate)))]
            |candidate| candidate.as_str() == origin,
        )
}

/// Independent bearer custody stores expiry to the second. A missing expiry
/// represents a non-expiring credential. Exact Unix epoch is reserved.
// Rule — An optional bearer expiry must be positive whole seconds representable in BSON milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == bearer_expiry_rule(expiry)))]
pub fn bearer_expiry_is_storable(expiry: Option<(u64, u32)>) -> bool {
    match expiry {
        Some((seconds, subsecond_nanos)) => {
            seconds > 0 && subsecond_nanos == 0 && seconds <= i64::MAX as u64 / 1000
        }
        None => true,
    }
}

/// Verify the byte lengths of the fields retained with a proxy admission.
// Rule — A retained proxy grant requires a nonempty issuer of at most 2048 bytes and four nonempty authority fields of at most 256 bytes each.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == proxy_grant_length_rule(issuer, service, assertion, subject, incarnation)))]
pub fn proxy_grant_lengths_are_valid(
    issuer: usize,
    service: usize,
    assertion: usize,
    subject: usize,
    incarnation: usize,
) -> bool {
    issuer > 0
        && issuer <= 2048
        && service > 0
        && service <= 256
        && assertion > 0
        && assertion <= 256
        && subject > 0
        && subject <= 256
        && incarnation > 0
        && incarnation <= 256
}

/// Classify the established agent-key namespaces before provider verification.
// Rule — Only the two registered byte prefixes classify a presented credential as an agent key.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures allowed == agent_key_prefix_rule(value.spec_bytes())))]
pub fn is_agent_key(value: &str) -> bool {
    let original = [b'n', b'y', b'x', b'_'];
    let versioned = [b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    value.as_bytes().starts_with(&original) || value.as_bytes().starts_with(&versioned)
}

#[doc(hidden)]
#[path = "sandbox_prerequisite_rules.rs"]
pub mod sandbox_prerequisite_rules;
