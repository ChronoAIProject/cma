use cma_core_store::agent_log_segments::writer_plan::link::head_link;
use vstd::prelude::*;

verus! {
    fn publisher_links_the_returned_seal_and_keeps_append_custody<Digest>(
        last_seq: i64,
        previous: Option<Digest>,
        published: Digest,
    ) {
        let rollover = head_link(last_seq, previous, Some(published));
        assert(rollover.previous_seal == Some(published)); // checks writer_head_link_rule with publisher_links_the_returned_seal_and_keeps_append_custody in writer_link::publisher_links_the_returned_seal_and_keeps_append_custody
        assert(rollover.lifetime_count == last_seq && rollover.projection_through == last_seq);
    }

    fn publisher_links_literal_values() {
        let rollover = head_link(10002, Some(7u8), Some(9u8));
        assert(rollover.previous_seal == Some(9u8));
        assert((rollover.lifetime_count, rollover.projection_through) == (10002, 10002));
        let append = head_link(10003, Some(9u8), None);
        assert(append.previous_seal == Some(9u8));
        assert((append.lifetime_count, append.projection_through) == (10003, 10003));
        let first = head_link::<u8>(1, None, None);
        assert(first.previous_seal is None);
    }
}
