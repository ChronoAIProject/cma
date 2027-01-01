verus! {

pub open spec fn archive_metadata_rule(
    expected: &SourceMetadata,
    observed: &SourceMetadata,
    matches: bool,
) -> bool {
    matches == (*observed == SourceMetadata {
        device: expected.device,
        inode: expected.inode,
        mode: expected.mode,
        uid: expected.uid,
        gid: expected.gid,
        length: expected.length,
        links: expected.links,
        modified_seconds: expected.modified_seconds,
        modified_nanos: expected.modified_nanos,
        changed_seconds: expected.changed_seconds,
        changed_nanos: expected.changed_nanos,
    })
}

}
