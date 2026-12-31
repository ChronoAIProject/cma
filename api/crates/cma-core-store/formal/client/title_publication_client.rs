use cma_core_store::agent_titles::publication::rules::*;
use vstd::prelude::*;

verus! {
    fn step(revision: u64, last_seq: u64) {
        let next = title_publication_step(5, 9);
        assert(next == TitlePublicationStep::Next { revision: 6, sequence: 10 }); // checks title_publication_step_rule with title_publication_client::step in title_publication::a_title_takes_the_next_revision_and_sequence
        let both = title_publication_step(u64::MAX, u64::MAX);
        assert(both is NoRevision);
        let sequence = title_publication_step(5, u64::MAX);
        assert(sequence is NoSequence);
        let step = title_publication_step(revision, last_seq);
        assert(step is Next ==> revision < u64::MAX && last_seq < u64::MAX);
    }

    fn generation(value: i64) {
        let bound = title_guard_generation(StoredGeneration::Int64(7));
        assert(bound == GuardGeneration::Bound(7)); // checks title_guard_generation_rule with title_publication_client::generation in title_publication::only_a_positive_generation_guards_a_title
        let zero = title_guard_generation(StoredGeneration::Int64(0));
        assert(zero is Corrupt);
        let absent = title_guard_generation(StoredGeneration::Null);
        assert(absent is Absent);
        let malformed = title_guard_generation(StoredGeneration::Malformed);
        assert(malformed is Corrupt);
        let guard = title_guard_generation(StoredGeneration::Int64(value));
        assert(!(guard is Absent));
    }
}
