//! Shared service membership and connection identifier rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_scope_spec.rs");

/// A selected connection must name a service in scope and use 1 to 128
/// ASCII alphanumerics, hyphens or underscores in its identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures connection_scope_rule(service, name@, services@, valid)))]
pub fn connection_matches_scope(service: &str, name: &[u8], services: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= services.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] services@[i]@ != service@,
        decreases services.len() - index
    ))]
    while index < services.len() && services[index] != service {
        index += 1;
    }
    if index == services.len() {
        return false;
    }
    !name.is_empty()
        && name.len() <= 128
        && name.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == connection_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        )
}
