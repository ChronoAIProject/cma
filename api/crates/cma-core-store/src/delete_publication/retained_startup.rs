//! Validate the retained startup provenance for an offline Agent Delete.

use super::PurgeProvenance;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_startup_spec.rs");

/// Bind the original startup operation to the current offline parents and retained Home.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures offline_startup_provenance_rule(provenance, sandbox, workspace, home, valid)))]
pub fn offline_startup_provenance_matches(
    provenance: PurgeProvenance<'_>,
    sandbox: &str,
    workspace: &str,
    home: &str,
) -> bool {
    provenance.origin_fence == 1
        && provenance.sandbox == sandbox
        && provenance.generation > 0
        && !provenance.boot.is_empty()
        && provenance.home == home
        && matches!(provenance.workspace, Some(bound) if bound == workspace)
}
