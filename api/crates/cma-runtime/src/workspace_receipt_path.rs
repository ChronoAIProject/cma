//! Decoded workspace receipt path and source evidence.

use crate::admission::SourceCommit;
use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_receipt_path_spec.rs");

/// Compare already decoded native path components of the home and receipt.
/// The caller first accepts the request name as one normal component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receipt_path_rule(home, name, actual, result)))]
pub fn workspace_receipt_path(home: &[&[u8]], name: &[u8], actual: &[&[u8]]) -> bool {
    if actual.len() <= home.len()
        || actual.len() - home.len() != 1
        || !exact_bytes(actual[home.len()], name)
    {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant home@.len() < actual@.len(),
            position <= home@.len(),
            forall |i: int| 0 <= i < position ==> same_bytes(#[trigger] actual@[i]@, home@[i]@),
        decreases home@.len() - position,
    ))]
    while position < home.len() {
        if !exact_bytes(actual[position], home[position]) {
            return false;
        }
        position += 1;
    }
    true
}

/// Source variants of the original prepare request. The public snapshot
/// carries the commit supplied by that very variant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceReceiptSource<'a> {
    Init,
    Clone,
    RepositorySnapshot,
    PublicRepositorySnapshot(&'a [u8]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receipt_source_rule(source, result)))]
pub fn workspace_receipt_source(source: WorkspaceReceiptSource<'_>) -> SourceCommit<'_> {
    match source {
        WorkspaceReceiptSource::Init | WorkspaceReceiptSource::Clone => SourceCommit::Absent,
        WorkspaceReceiptSource::RepositorySnapshot => SourceCommit::Snapshot,
        WorkspaceReceiptSource::PublicRepositorySnapshot(commit) => SourceCommit::Public(commit),
    }
}
