use crate::enforcement::same_bytes;

verus! {

pub open spec fn workspace_receipt_path_rule(
    home: &[&[u8]], name: &[u8], actual: &[&[u8]], result: bool,
) -> bool {
    result <==> {
        &&& actual@.len() == home@.len() + 1
        &&& same_bytes(actual@[home@.len() as int]@, name@)
        &&& forall |i: int| 0 <= i < home@.len() ==> same_bytes(#[trigger] actual@[i]@, home@[i]@)
    }
}

pub open spec fn workspace_receipt_source_rule(
    source: WorkspaceReceiptSource<'_>, result: SourceCommit<'_>,
) -> bool {
    &&& result is Absent <==> (source is Init || source is Clone)
    &&& result is Snapshot <==> source is RepositorySnapshot
    &&& result is Public <==> source is PublicRepositorySnapshot
    &&& result matches SourceCommit::Public(commit)
        ==> source == WorkspaceReceiptSource::PublicRepositorySnapshot(commit)
}

}
