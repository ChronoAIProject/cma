use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_launch_protocol_spec.rs");

#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchInputProtocol {
    schema_version: u16,
    launch_id: cma_types::LaunchId,
    command_fingerprint: String,
    created_at: String,
    initiation_sha256: String,
}

impl PartialEq for LaunchInputProtocol {
    // formal: core — Compare the exact retained launch protocol fields. | retained_launch_protocol::same_launch_input_protocol
    fn eq(&self, other: &Self) -> bool {
        same_launch_input_protocol(&self.retained_view(), &other.retained_view())
    }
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

    // formal: core — Bind the borrowed protocol to the exact proposed launch. | retained_launch_protocol::launch_protocol_binds
    pub fn binds_launch(
        &self,
        launch_id: &cma_types::LaunchId,
        command_fingerprint: &str,
        created_at: &str,
    ) -> bool {
        launch_protocol_binds(
            &self.retained_view(),
            launch_id.as_str(),
            command_fingerprint,
            created_at,
        )
    }

    // formal: no decision — Borrow each retained field in its original position.
    fn retained_view(&self) -> LaunchInputProtocolView<'_> {
        LaunchInputProtocolView {
            schema_version: self.schema_version,
            launch_id: self.launch_id.as_str(),
            command_fingerprint: &self.command_fingerprint,
            created_at: &self.created_at,
            initiation_sha256: &self.initiation_sha256,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchInputProtocolView<'a> {
    pub schema_version: u16,
    pub launch_id: &'a str,
    pub command_fingerprint: &'a str,
    pub created_at: &'a str,
    pub initiation_sha256: &'a str,
}

// Rule — Equality requires every retained field, including the original initiation digest.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_launch_protocol_rule(left, right, equal)))]
pub fn same_launch_input_protocol(
    left: &LaunchInputProtocolView<'_>,
    right: &LaunchInputProtocolView<'_>,
) -> bool {
    left.schema_version == right.schema_version
        && left.launch_id == right.launch_id
        && left.command_fingerprint == right.command_fingerprint
        && left.created_at == right.created_at
        && left.initiation_sha256 == right.initiation_sha256
}

// Rule — Only schema 1 with the exact launch identifier, command fingerprint and creation time binds.
#[cfg_attr(verus_keep_ghost, verus_spec(binds => ensures retained_launch_binding_rule(stored, launch_id, command_fingerprint, created_at, binds)))]
pub fn launch_protocol_binds(
    stored: &LaunchInputProtocolView<'_>,
    launch_id: &str,
    command_fingerprint: &str,
    created_at: &str,
) -> bool {
    stored.schema_version == 1
        && stored.launch_id == launch_id
        && stored.command_fingerprint == command_fingerprint
        && stored.created_at == created_at
}
