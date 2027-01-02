//! Access projections of the installed credential scope and its legacy fallback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_scope_spec.rs");

// Rule — An installed scope supplies its connection, including explicit absence. Only a missing scope reads the initial connection.
#[cfg_attr(verus_keep_ghost, verus_spec(connection =>
    requires scope.is_none() ==> one_scope_fallback_answer(initial),
    ensures selected_scope_connection_result(scope, initial, connection),
))]
pub fn selected_scope_connection<'a, Connection>(
    scope: Option<Option<&'a Connection>>,
    initial: impl FnOnce(()) -> Option<&'a Connection>,
) -> Option<&'a Connection> {
    match scope {
        Some(connection) => connection,
        None => initial(()),
    }
}

// Rule — An installed scope supplies its generation floor. Otherwise use the original last grant or zero when there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(floor =>
    requires scope.is_none() ==> one_scope_fallback_answer(last_grant),
    ensures scope_generation_floor_result(scope, last_grant, floor),
))]
pub fn scope_generation_floor(
    scope: Option<u64>,
    last_grant: impl FnOnce(()) -> Option<u64>,
) -> u64 {
    match scope {
        Some(floor) => floor,
        None => last_grant(()).unwrap_or(0),
    }
}
