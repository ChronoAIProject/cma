#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Forward successful BSON unchanged. Render only the original serialization error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires record_error_renderer_ready(serialized, render), ensures record_serialization_result(serialized, render, result)))]
pub fn finish_record_serialization<T, E>(
    serialized: Result<T, E>,
    render: impl FnOnce(E) -> String,
) -> Result<T, String> {
    match serialized {
        Ok(value) => Ok(value),
        Err(error) => Err(render(error)),
    }
}
