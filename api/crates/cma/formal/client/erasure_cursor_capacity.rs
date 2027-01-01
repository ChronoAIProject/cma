use cma::store::account_erasure::record_rules::{
    cursor_has_preferred_subject, cursor_largest_member, cursor_matches_preferred,
    cursor_members_within_limit, erasure_cursor_capacity, ErasureCursorCapacity,
    MAX_CURSOR_BYTES, MAX_MEMBER_BYTES,
};
use vstd::prelude::*;

verus! {

fn cursor_capacity_gives_member_limit_then_current_attribution_priority() {
    let ranked: &[(&str, usize)] = &[("a", MAX_MEMBER_BYTES), ("b", MAX_MEMBER_BYTES - 1)];
    let tied: &[(&str, usize)] = &[("a", 0), ("b", 0)];
    let too_large: &[(&str, usize)] = &[("a", MAX_MEMBER_BYTES + 1), ("b", MAX_MEMBER_BYTES + 2)];
    proof! {
        assert(ranked@.len() == 2 && tied@.len() == 2 && too_large@.len() == 2);
        assert(cursor_members_within_limit(ranked@)) by {
            assert forall |i: int| 0 <= i < ranked@.len() implies (#[trigger] ranked@[i]).1 <= MAX_MEMBER_BYTES by {
                assert(i == 0 || i == 1);
            }
        }
        assert(cursor_has_preferred_subject(ranked@, 2, Some("b"))) by {
            assert(cursor_matches_preferred(Some("b"), ranked@[1].0));
        }
        assert(!cursor_has_preferred_subject(tied@, 2, Some("foreign"))) by {
            assert forall |i: int| 0 <= i < 2 implies !cursor_matches_preferred(Some("foreign"), (#[trigger] tied@[i]).0) by {
                assert(i == 0 || i == 1);
            }
        }
        assert forall |i: int| #[trigger] cursor_largest_member(tied@, 2, i) implies i == 1 by {
            assert(i == 0 || i == 1);
            if i == 0 {
                assert(tied@[1].1 < tied@[i].1);
            }
        }
        assert(!cursor_members_within_limit(too_large@)) by {
            assert(too_large@[0].1 > MAX_MEMBER_BYTES);
        }
    }
    let member = erasure_cursor_capacity(too_large, 0, Some("b"));
    let within = erasure_cursor_capacity(ranked, MAX_CURSOR_BYTES, Some("b"));
    let preferred = erasure_cursor_capacity(ranked, MAX_CURSOR_BYTES + 1, Some("b"));
    let fallback = erasure_cursor_capacity(tied, MAX_CURSOR_BYTES + 1, Some("foreign"));
    let metadata = erasure_cursor_capacity(&[], MAX_CURSOR_BYTES + 1, Some("foreign"));
    let ghost first_member = member matches ErasureCursorCapacity::Member(subject) && subject@ == "a"@;
    let ghost known_preference = preferred matches ErasureCursorCapacity::Cohort(subject) && subject@ == "b"@;
    let ghost last_fallback = fallback matches ErasureCursorCapacity::Cohort(subject) && subject@ == "b"@;
    assert(first_member && within is Within && known_preference && last_fallback && metadata is MetadataTooLarge); // checks erasure_cursor_capacity_rule with cursor_capacity_gives_member_limit_then_current_attribution_priority in store::account_erasure::round2_capacity_tests::oversized_serialized_cohort_is_attributed_and_releases_cached_state
}

}
