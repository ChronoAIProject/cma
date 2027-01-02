use cma_kit_mongo::guarded::unknown_commit_rules::{unknown_commit_read, UnknownCommitRead};

#[test]
fn unknown_commit_requires_an_anchored_read() {
    use UnknownCommitRead::{Observed, ReadAt, Unclear};

    assert_eq!(unknown_commit_read(Some(7), None::<Option<u8>>), ReadAt(7));
    assert_eq!(unknown_commit_read(Some(7), Some(Some(4))), Observed(4));
    assert_eq!(unknown_commit_read(Some(7), Some(None::<u8>)), Unclear);
    assert_eq!(unknown_commit_read(None::<u64>, Some(Some(4))), Unclear);
    assert_eq!(unknown_commit_read(None::<u64>, Some(None::<u8>)), Unclear);
    assert_eq!(
        unknown_commit_read(None::<u64>, None::<Option<u8>>),
        Unclear
    );
}
