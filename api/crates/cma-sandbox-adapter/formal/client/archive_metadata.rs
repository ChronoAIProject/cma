use cma_sandbox_adapter::archive_source::{metadata_policy::archive_metadata_matches, SourceMetadata};
use vstd::prelude::*;

verus! {

pub fn check_archive_metadata(expected: &SourceMetadata, observed: &SourceMetadata) {
    let matches = archive_metadata_matches(expected, observed);
    let ghost different =
        expected.device != observed.device
            || expected.inode != observed.inode
            || expected.mode != observed.mode
            || expected.uid != observed.uid
            || expected.gid != observed.gid
            || expected.length != observed.length
            || expected.links != observed.links
            || expected.modified_seconds != observed.modified_seconds
            || expected.modified_nanos != observed.modified_nanos
            || expected.changed_seconds != observed.changed_seconds
            || expected.changed_nanos != observed.changed_nanos;
    assert(!matches == different); // checks archive_metadata_rule with check_archive_metadata in archive_metadata_preserves_every_observed_field
    let first = SourceMetadata {
        device: 1,
        inode: 2,
        mode: 3,
        uid: 4,
        gid: 5,
        length: 6,
        links: 7,
        modified_seconds: 8,
        modified_nanos: 9,
        changed_seconds: 10,
        changed_nanos: 11,
    };
    let changed = SourceMetadata {
        device: 1, inode: 2, mode: 3, uid: 4, gid: 5, length: 6, links: 7,
        modified_seconds: 8, modified_nanos: 9, changed_seconds: 10, changed_nanos: 12,
    };
    let same = archive_metadata_matches(&first, &first);
    let altered = archive_metadata_matches(&first, &changed);
    assert(same && !altered);
}

}
