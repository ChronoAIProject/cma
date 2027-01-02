use cma_kit_mongo::guarded::unknown_commit_rules::{unknown_commit_read, UnknownCommitRead};
use vstd::prelude::*;

verus! {
    pub fn check_unknown_commit_read() {
        let read = unknown_commit_read(Some(7u64), None::<Option<u8>>);
        let found = unknown_commit_read(Some(7u64), Some(Some(4u8)));
        let missing = unknown_commit_read(Some(7u64), Some(None::<u8>));
        let unanchored = unknown_commit_read(None::<u64>, Some(Some(4u8)));
        let idle = unknown_commit_read(None::<u64>, None::<Option<u8>>);
        assert(read == UnknownCommitRead::ReadAt(7u64)
            && found == UnknownCommitRead::Observed(4u8)
            && missing == UnknownCommitRead::Unclear
            && unanchored == UnknownCommitRead::Unclear
            && idle == UnknownCommitRead::Unclear); // checks unknown_commit_read_rule with unknown_commit_readback_client::check_unknown_commit_read in unknown_commit_readback::unknown_commit_requires_an_anchored_read
    }
}
