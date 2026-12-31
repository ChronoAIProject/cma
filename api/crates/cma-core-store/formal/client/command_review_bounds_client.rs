use cma_core_store::agent_commands::command_review_bounds::review_page_bounds;
use vstd::prelude::*;

verus! {
    pub fn command_review_admits_exact_bounds(after: u64, requested: usize, maximum: usize) {
        let last = review_page_bounds(i64::MAX as u64, 4, 4);
        assert(last == Some((i64::MAX, 5))); // checks command_review_page_bounds_rule with command_review_bounds_client::command_review_admits_exact_bounds in command_review_bounds::review_bounds_preserve_cursor_and_lookahead

        let first = review_page_bounds(0, 1, 4);
        let empty = review_page_bounds(0, 0, 4);
        let oversized = review_page_bounds(0, 5, 4);
        let beyond_cursor = review_page_bounds(i64::MAX as u64 + 1, 1, 4);
        assert(first == Some((0, 2)));
        assert(empty.is_none() && oversized.is_none() && beyond_cursor.is_none());

        let bounds = review_page_bounds(after, requested, maximum);
        match bounds {
            Some((cursor, lookahead)) => {
                assert(requested > 0 && requested <= maximum);
                assert(cursor as int == after as int);
                assert(lookahead as int == requested as int + 1);
            }
            None => {
                assert(requested == 0 || requested > maximum
                    || requested as int + 1 > i64::MAX as int
                    || after as int > i64::MAX as int);
            }
        }
    }
}
