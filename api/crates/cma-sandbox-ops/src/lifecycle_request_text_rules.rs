//! Validate the Agent name and supplied first-message text.

use crate::outbox_claim_metadata::outbox_identity_text_valid;
use cma_sandbox_domain::first_message_shape::valid_first_message_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_request_text_rules_spec.rs");

// Rule — The original name is nonempty, at most 80 UTF-8 bytes and 64 Unicode scalars, with neither edge whitespace nor control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_request_name_rule(name, result)))]
pub fn lifecycle_request_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 80 || !outbox_identity_text_valid(name) {
        return false;
    }
    let mut edges = name.chars();
    let Some(first) = edges.next() else {
        return false;
    };
    let last = edges.next_back().unwrap_or(first);
    if first.is_whitespace() || last.is_whitespace() {
        return false;
    }
    let mut scalars = name.chars();
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        count <= 64,
        0 < name.spec_bytes().len() <= 80,
        !crate::outbox_claim_metadata::outbox_claim_member_rule(name, false),
        count + scalars.remaining().len() == name@.len(),
        0 < name@.len(),
        !name@[0].is_whitespace(),
        !name@.last().is_whitespace(),
        decreases scalars.remaining().len(),
    ))]
    loop {
        match scalars.next() {
            None => return true,
            Some(_) if count == 64 => return false,
            Some(_) => count += 1,
        }
    }
}

// Rule — An absent first message is accepted and any supplied text must be nonblank within its original byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_request_message_rule(message, bound, result)))]
pub fn lifecycle_request_message(message: Option<&str>, bound: usize) -> bool {
    match message {
        None => true,
        Some(text) => valid_first_message_text(text, bound),
    }
}
