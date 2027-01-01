//! Exact writer and operation comparisons for live Workspace removal evidence.

use crate::runtime_startup_policy::image_matching::image_bytes_match_at;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

/// Only these original runtime observations identify the removal writer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemovalWriter<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
    pub boot_id: &'a str,
    pub installation_ready: bool,
    pub credential_ready: bool,
    pub restore_pending: bool,
}

// Rule — Match every original writer coordinate and readiness flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == workspace_writer_rule(left, right)))]
pub fn same_workspace_writer(left: RemovalWriter<'_>, right: RemovalWriter<'_>) -> bool {
    left.sandbox_id == right.sandbox_id
        && left.generation == right.generation
        && left.home_identity == right.home_identity
        && left.boot_id == right.boot_id
        && left.installation_ready == right.installation_ready
        && left.credential_ready == right.credential_ready
        && left.restore_pending == right.restore_pending
}

// Rule — Accept only the Workspace removal protocol version understood by this reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == removal_protocol_rule(version)))]
pub fn supports_removal_protocol(version: u8) -> bool {
    version == super::WORKSPACE_REMOVAL_PROTOCOL
}

// Rule — Require both readiness flags, no restore, the actual retained hash result and the exact canonical operation name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires removal_digest_has_one_answer(installation_ready, credential_ready, restore_pending, digest_current),
    ensures removal_request_rule(
        installation_ready, credential_ready, restore_pending, operation, workspace, digest_current, result,
    ),
))]
pub fn accepts_removal_request<F: FnOnce() -> bool>(
    installation_ready: bool,
    credential_ready: bool,
    restore_pending: bool,
    operation: &[u8],
    workspace: &[u8],
    digest_current: F,
) -> bool {
    if !installation_ready || !credential_ready || restore_pending || !digest_current() {
        return false;
    }
    let prefix = [b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b':'];
    let suffix = [b':', b'r', b'e', b'm', b'o', b'v', b'e', b':', b'v', b'1'];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= seq![119u8, 111, 114, 107, 115, 112, 97, 99, 101, 58]);
        assert(suffix@ =~= seq![58u8, 114, 101, 109, 111, 118, 101, 58, 118, 49]);
    }
    operation.len() >= prefix.len() + suffix.len()
        && workspace.len() == operation.len() - prefix.len() - suffix.len()
        && image_bytes_match_at(operation, 0, &prefix)
        && image_bytes_match_at(operation, prefix.len(), workspace)
        && image_bytes_match_at(operation, operation.len() - suffix.len(), &suffix)
}

// Rule — Correlate the original removal operation, retained digest and Workspace identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == removal_receipt_rule(observed, expected)))]
pub fn same_removal_receipt(observed: (&str, &str, &str), expected: (&str, &str, &str)) -> bool {
    observed.0 == expected.0 && observed.1 == expected.1 && observed.2 == expected.2
}

// Rule — Require the exact live writer and all three receipt fields to agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == removal_observation_rule(observed_writer, expected_writer, observed_receipt, expected_receipt)))]
pub fn matches_removal_observation(
    observed_writer: RemovalWriter<'_>,
    expected_writer: RemovalWriter<'_>,
    observed_receipt: (&str, &str, &str),
    expected_receipt: (&str, &str, &str),
) -> bool {
    same_workspace_writer(observed_writer, expected_writer)
        && same_removal_receipt(observed_receipt, expected_receipt)
}
