#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("diagnostic_context_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_context_rule(observed, result)))]
pub fn scoped_context<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}
