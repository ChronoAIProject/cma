//! Shared service membership and connection identifier rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_scope_spec.rs");

/// A name uses 1 to 128 ASCII alphanumerics, hyphens or underscores.
/// When a service is selected, it must belong to the supplied scope.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures connection_scope_rule(name@, selection, valid)))]
pub fn connection_value_is_valid(name: &[u8], selection: Option<(&str, &[&str])>) -> bool {
    if let Some((service, services)) = selection {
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
    }
    !name.is_empty()
        && name.len() <= 128
        && name.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == connection_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        )
}
