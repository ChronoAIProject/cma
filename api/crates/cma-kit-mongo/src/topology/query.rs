#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("query_spec.rs");

/// Projection — Send the hello command with its BSON Int32 argument equal to one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures topology_hello_command_rule(result)))]
pub fn hello_command() -> (&'static str, i32) {
    ("hello", 1)
}

/// Rule — Return the original query error, or check the original reply and forward that verdict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires hello_reply_checker_ready(reply, check), ensures hello_reply_result(reply, check, result)))]
pub fn check_hello_reply<D, E, V>(
    reply: Result<D, E>,
    check: impl FnOnce(D) -> Result<(), V>,
) -> Result<Result<(), V>, E> {
    match reply {
        Ok(reply) => Ok(check(reply)),
        Err(error) => Err(error),
    }
}
