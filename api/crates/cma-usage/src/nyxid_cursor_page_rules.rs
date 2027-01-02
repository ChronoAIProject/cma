//! Response projection and page admission before the existing cursor validation.

use crate::allocated_transport_rules::{allocated_wire_integer, MissingRange, TransportError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("nyxid_cursor_page_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    nyxid_cursor_page_rule(validated, head, next_page_bytes, allowed)
))]
pub fn nyxid_cursor_page(
    validated: u64,
    head: Option<&str>,
    next_page_bytes: Option<usize>,
) -> bool {
    let token_in_range = match next_page_bytes {
        None => true,
        Some(bytes) => 0 < bytes && bytes <= 4096,
    };
    head.is_none() == (validated == 0) && token_in_range
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    nyxid_page_input_rule(validated, head, token, result)
))]
pub fn nyxid_page_input(
    validated: &str,
    head: Option<&str>,
    token: Option<&str>,
) -> Result<(), TransportError> {
    let sequence = allocated_wire_integer(validated)?;
    let token_bytes = match token {
        Some(text) => Some(text.as_bytes().len()),
        None => None,
    };
    if !nyxid_cursor_page(sequence, head, token_bytes) {
        return Err(TransportError::Invalid);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    nyxid_decode_rule(decoded, result)
))]
pub fn nyxid_decode<T, E>(decoded: Result<T, E>) -> Result<T, TransportError> {
    match decoded {
        Ok(value) => Ok(value),
        Err(_) => Err(TransportError::Invalid),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(range => ensures
    nyxid_missing_range_rule(first, last, &range)
))]
pub fn nyxid_missing_range(first: String, last: String) -> MissingRange {
    MissingRange {
        from: first,
        through: last,
    }
}
