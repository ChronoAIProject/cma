use cma_runtime::admission::SourceCommit;
use cma_runtime::workspace_receipt_path::{
    workspace_receipt_path, workspace_receipt_source, WorkspaceReceiptSource,
};
use vstd::prelude::*;

verus! {

pub fn check_workspace_receipt_path(home: &[&[u8]], actual: &[&[u8]], name: &[u8]) {
    let requested = [b'c'];
    let parents: [&[u8]; 0] = [];
    let matching: [&[u8]; 1] = [&requested];
    proof! {
        assert(parents@.len() == 0 && matching@.len() == 1);
        assert(matching@[0]@ =~= seq![b'c']);
        assert(requested@ =~= seq![b'c']);
        assert(cma_runtime::enforcement::same_bytes(matching@[0]@, requested@));
    }
    let exact = workspace_receipt_path(&parents, &requested, &matching);
    let other = workspace_receipt_path(&parents, &requested, &parents);
    assert(exact && !other); // checks workspace_receipt_path_rule as workspace-receipt-path with workspace_receipt_path_client::check_workspace_receipt_path in workspace_receipt_path_contract
    let observed = workspace_receipt_path(home, name, actual);
    assert(observed ==> actual@.len() == home@.len() + 1);
}

pub fn check_workspace_receipt_source(commit: &[u8]) {
    let public = workspace_receipt_source(WorkspaceReceiptSource::PublicRepositorySnapshot(commit));
    let snapshot = workspace_receipt_source(WorkspaceReceiptSource::RepositorySnapshot);
    let clone = workspace_receipt_source(WorkspaceReceiptSource::Clone);
    assert(public == SourceCommit::Public(commit) && snapshot is Snapshot && clone is Absent); // checks workspace_receipt_source_rule as workspace-receipt-source with workspace_receipt_path_client::check_workspace_receipt_source in workspace_receipt_source_contract
    let init = workspace_receipt_source(WorkspaceReceiptSource::Init);
    assert(init is Absent);
}

}
