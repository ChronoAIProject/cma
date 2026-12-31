use cma_core_store::agent_capacity_recovery::lineage_cursor::{
    equal_prefix, lexicographic_pivot, lexicographically_before, recovery_lineage_cursor_advances,
};
use vstd::prelude::*;

verus! {

fn cursor_advances_only_in_strict_order() {
    let a: &[u8] = &[97u8];
    let ab: &[u8] = &[97u8, 98u8];
    let ac: &[u8] = &[97u8, 99u8];
    let first = recovery_lineage_cursor_advances(None, a);
    let equal = recovery_lineage_cursor_advances(Some(a), a);
    let next = recovery_lineage_cursor_advances(Some(a), ab);
    let shorter = recovery_lineage_cursor_advances(Some(ab), a);
    let later = recovery_lineage_cursor_advances(Some(ab), ac);
    let earlier = recovery_lineage_cursor_advances(Some(ac), ab);
    proof {
        assert(a@ =~= seq![97u8]);
        assert(ab@ =~= seq![97u8, 98u8]);
        assert(ac@ =~= seq![97u8, 99u8]);
        assert(!lexicographically_before(a@, a@));
        assert(!lexicographically_before(ab@, a@)) by {
            assert forall |index: int| 0 <= index < a@.len()
                implies ab@[index] == a@[index] by {
                assert(index == 0);
            }
        }
        assert(equal_prefix(a@, ab@, 1));
        assert(lexicographically_before(a@, ab@));
        lexicographic_pivot(ab@, ac@, 1);
        lexicographic_pivot(ac@, ab@, 1);
    }
    assert(first && !equal && next && !shorter && later && !earlier); // checks recovery_lineage_cursor_rule with capacity_lineage_cursor_client::cursor_advances_only_in_strict_order in recovery_lineage_cursor::cursor_matches_rust_string_order
}

}
