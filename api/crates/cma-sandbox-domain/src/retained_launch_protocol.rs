use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchInputProtocol {
    schema_version: u16,
    launch_id: crate::LaunchId,
    command_fingerprint: String,
    created_at: String,
    initiation_sha256: String,
}
