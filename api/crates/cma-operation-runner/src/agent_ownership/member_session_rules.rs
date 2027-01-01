//! Decide how a refused or conflicting member write is reported.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("member_session_rules_spec.rs");

pub const MEMBER_WRITE_TIMEOUT: &str = "member write admission deadline exceeded";

// MongoDB v8.0 src/mongo/base/error_codes.yml names code 112 WriteConflict.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MONGO_WRITE_CONFLICT: i32 = 112;

/// How the caller reports a wait that reached its deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenWait {
    Unavailable,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenRefusal {
    Conflict,
    TimedOut,
    Driver(String),
}

/// Rule — A driver failure keeps its own text. An elapsed wait is a conflict only for a caller that asked for one.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures open_refusal_result(wait, driver, refusal)))]
pub fn open_refusal(wait: OpenWait, driver: Option<String>) -> OpenRefusal {
    match (driver, wait) {
        (Some(reason), _) => OpenRefusal::Driver(reason),
        (None, OpenWait::Conflict) => OpenRefusal::Conflict,
        (None, OpenWait::Unavailable) => OpenRefusal::TimedOut,
    }
}

/// Rule — Only a confirmed write conflict repeats the member update.
#[cfg_attr(verus_keep_ghost, verus_spec(retries => ensures member_update_retry_result(code, retries)))]
pub fn member_update_retries(code: Option<i32>) -> bool {
    match code {
        Some(code) => code == MONGO_WRITE_CONFLICT,
        None => false,
    }
}

/// Rule — A session is admitted, and its checkout bounded, only while at least one permit is held.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures session_admitted_result(permits, admitted)))]
pub fn session_is_admitted(permits: usize) -> bool {
    permits > 0
}

/// Rule — Report a missing permit only for a member write that requires admission and whose session lacks that permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_member_permit_result(needed, admitted, result)))]
pub fn missing_member_permit(needed: bool, admitted: bool) -> bool {
    needed && !admitted
}
