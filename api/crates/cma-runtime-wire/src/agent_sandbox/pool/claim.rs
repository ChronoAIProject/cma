//! Durable receipt for an exact native pool Claim. The request retains the
//! caller's policy type, so Kubernetes types do not enter the wire dependency graph.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolClaim<Request> {
    pub request: Request,
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub sandbox_name: Option<String>,
}
