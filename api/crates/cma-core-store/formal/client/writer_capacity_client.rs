use cma_core_store::agent_log_segments::writer_plan::{capacity::segment_fits, AppendCapacity};
use vstd::prelude::*;

verus! {
    fn publication_categories_add_the_exact_reserves() {
        let normal = AppendCapacity::Normal.limits();
        let stop = AppendCapacity::StopOrFailure.limits();
        let delete = AppendCapacity::Delete.limits();
        assert(normal == (10_000, 67_108_864) && stop == (10_064, 68_681_728) && delete == (10_128, 69_206_016)); // checks publication_capacity with publication_categories_add_the_exact_reserves in writer_capacity::publication_categories_add_the_exact_reserves
    }

    fn segment_ceiling_includes_equality_and_refuses_overflow() {
        let exact = segment_fits(AppendCapacity::Normal, (9_999, 67_108_863), (1, 1));
        let excess_entries = segment_fits(AppendCapacity::Normal, (10_000, 0), (1, 0));
        let excess_bytes = segment_fits(AppendCapacity::Normal, (0, 67_108_864), (0, 1));
        let count_overflow = segment_fits(AppendCapacity::Delete, (i64::MAX, 0), (1, 0));
        let bytes_underflow = segment_fits(AppendCapacity::Delete, (0, i64::MIN), (0, -1));
        assert(exact && !excess_entries && !excess_bytes && !count_overflow && !bytes_underflow); // checks publication_segment_fits with segment_ceiling_includes_equality_and_refuses_overflow in writer_capacity::segment_ceiling_includes_equality_and_refuses_overflow
        let stop_exact = segment_fits(AppendCapacity::StopOrFailure, (10_063, 68_681_727), (1, 1));
        let stop_excess = segment_fits(AppendCapacity::StopOrFailure, (0, 68_681_728), (0, 1));
        let delete_exact = segment_fits(AppendCapacity::Delete, (10_127, 69_206_015), (1, 1));
        assert(stop_exact && !stop_excess && delete_exact);
    }
}
