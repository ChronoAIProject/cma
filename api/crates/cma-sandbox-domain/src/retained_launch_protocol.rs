use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchInputProtocol {
    schema_version: u16,
    launch_id: cma_types::LaunchId,
    command_fingerprint: String,
    created_at: String,
    initiation_sha256: String,
}

impl LaunchInputProtocol {
    // formal: no decision — Retain the supplied launch identity and the fixed stored version.
    pub fn from_retained_fields(
        launch_id: cma_types::LaunchId,
        command_fingerprint: String,
        created_at: String,
        initiation_sha256: String,
    ) -> Self {
        Self {
            schema_version: 1,
            launch_id,
            command_fingerprint,
            created_at,
            initiation_sha256,
        }
    }

    // formal: no decision — Borrow the recorded initiation digest unchanged.
    pub fn initiation_sha256(&self) -> &str {
        &self.initiation_sha256
    }

    // formal: open — Prove exact version and all three launch field comparisons.
    pub fn binds_launch(
        &self,
        launch_id: &cma_types::LaunchId,
        command_fingerprint: &str,
        created_at: &str,
    ) -> bool {
        self.schema_version == 1
            && &self.launch_id == launch_id
            && self.command_fingerprint == command_fingerprint
            && self.created_at == created_at
    }
}
