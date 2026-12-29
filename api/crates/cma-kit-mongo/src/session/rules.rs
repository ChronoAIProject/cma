#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures barrier_database_rule(name, result)))]
pub(crate) fn barrier_database(name: &str) -> bool {
    name != "admin" && name != "local" && name != "config"
}
