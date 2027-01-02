#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_spec.rs");

// Rule — Accept one to 63 lowercase ASCII label bytes with alphanumeric ends and interior hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == dns_label_rule(value.spec_bytes())))]
pub fn dns_label(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 63
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == (lower_alphanumeric(*byte) || *byte == 45)))]
            |byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-',
        )
        && bytes[0].is_ascii_alphanumeric()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
}

// Rule — Every native home identifier must be a DNS label.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures dns_label_list_rule(values@, accepted)))]
pub fn dns_label_list(values: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(),
            forall |i: int| 0 <= i < index ==> dns_label_rule((#[trigger] values@[i]).spec_bytes()),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        if !dns_label(values[index]) {
            return false;
        }
        index += 1;
    }
    true
}
