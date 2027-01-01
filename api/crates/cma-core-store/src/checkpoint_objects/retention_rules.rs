//! Which stored checkpoint archive may be read or retired.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retention_rules_spec.rs");

/// Identity read from the published manifest.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointArchiveEvidence<'a> {
    pub id: &'a str,
    pub sandbox_id: &'a str,
    pub object_reference: &'a str,
    pub sha256: &'a str,
}

/// The single state change that hands an archive to external deletion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointArchiveRetirement<'a> {
    pub id: &'a str,
    pub from: &'static str,
    pub to: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointArchiveEviction<'a> {
    Absent,
    Foreign,
    Retire(CheckpointArchiveRetirement<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_scope_rule(stored_sandbox, stored_reference, sandbox, reference, valid)
))]
pub fn checkpoint_archive_scope_matches(
    stored_sandbox: &str,
    stored_reference: &str,
    sandbox: &str,
    reference: &str,
) -> bool {
    stored_sandbox == sandbox && stored_reference == reference
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures checkpoint_archive_eviction_rule(stored, sandbox, reference, sha256, decision)
))]
pub fn checkpoint_archive_eviction<'a>(
    stored: Option<CheckpointArchiveEvidence<'a>>,
    sandbox: &str,
    reference: &str,
    sha256: &str,
) -> CheckpointArchiveEviction<'a> {
    let Some(stored) = stored else {
        return CheckpointArchiveEviction::Absent;
    };
    if !checkpoint_archive_scope_matches(
        stored.sandbox_id,
        stored.object_reference,
        sandbox,
        reference,
    ) || stored.sha256 != sha256
    {
        return CheckpointArchiveEviction::Foreign;
    }
    CheckpointArchiveEviction::Retire(CheckpointArchiveRetirement {
        id: stored.id,
        from: "published",
        to: "deleting",
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_retired_rule(matched, valid)
))]
pub fn checkpoint_archive_retired(matched: u64) -> bool {
    matched == 1
}
