use cma_core_store::segment_source_points::rules::*;
use vstd::prelude::*;

verus! {
    fn page(turn: u64, through: u64, after: u64, limit: u16, maximum: usize) {
        let prefix = point_page(5, 13, 4, 3, 32);
        assert(prefix == PointPage::Read {first: 5, last: 7}); // checks source_point_page_rule with segment_source_points_client::page in segment_source_points::source_pages_follow_the_cursor_and_stop_at_the_captured_head
        let too_early = point_page(5, 13, 3, 3, 32);
        assert(too_early == PointPage::Invalid);
        let final_page = point_page(5, 13, 11, 3, 32);
        assert(final_page == PointPage::Read {first: 12, last: 13});
        let planned = point_page(turn, through, after, limit, maximum);
        if let PointPage::Read {first, last} = planned {
            assert(first as int == after as int + 1);
            assert(first >= turn && last <= through && last as int - first as int + 1 <= limit as int);
        }
    }
}
