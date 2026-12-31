//! Durable receipt for an exact native pool Claim. The request retains the
//! caller's policy type, so Kubernetes types do not enter the wire dependency graph.
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolClaim<Request> {
    pub request: Request,
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub sandbox_name: Option<String>,
}
