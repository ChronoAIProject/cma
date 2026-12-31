verus! {

pub open spec fn snapshot_retains_evidence_rule(previous: Option<&str>, current: Option<&str>, result: bool) -> bool {
    result <==> match (previous, current) {
        (None, _) => true,
        (Some(previous), Some(current)) => previous@ == current@,
        (Some(_), None) => false,
    }
}

pub open spec fn snapshot_ready_progress_rule(previous: bool, current: bool, result: bool) -> bool {
    result <==> (previous ==> current)
}

pub open spec fn snapshot_requires_source_rule(creation_time: Option<&str>, result: bool) -> bool {
    result <==> creation_time.is_none()
}

pub open spec fn snapshot_content_lookup_rule(
    content: Option<&str>, ready: bool, result: SnapshotContentLookup,
) -> bool {
    match (content, result) {
        (Some(name), SnapshotContentLookup::Named(actual)) => name@ == actual@,
        (None, SnapshotContentLookup::MissingReadyContent) => ready,
        (None, SnapshotContentLookup::Pending) => !ready,
        _ => false,
    }
}

pub open spec fn snapshot_has_ready_handle_rule(ready: bool, handle: Option<&str>, result: bool) -> bool {
    result <==> (ready ==> handle.is_some())
}

}
