//! The stored poll target and its optional connection request.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WaitingRow<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub status: &'a str,
    pub connection: Option<WaitingConnection<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WaitingConnection<'a> {
    pub services: &'a [String],
    pub repository_access: bool,
    pub repository_scope_repair: bool,
}
