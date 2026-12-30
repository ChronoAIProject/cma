//! Shared service membership and connection identifier rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_scope_spec.rs");

/// A service or connection name uses 1 to 128 ASCII alphanumerics, hyphens or underscores.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures connection_text_rule(bytes@, valid)))]
pub fn connection_text_is_valid(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == connection_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        )
}

/// A selected connection must name one supplied service and carry a valid connection identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures connection_scope_rule(service, id@, services@, valid)))]
pub fn connection_matches_scope(service: &str, id: &[u8], services: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= services.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] services@[i]@ != service@,
        decreases services.len() - index
    ))]
    while index < services.len() {
        if services[index] == service {
            return connection_text_is_valid(id);
        }
        index += 1;
    }
    false
}
