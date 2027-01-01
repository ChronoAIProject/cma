use cma_runtime_wire::hosted::permission_state::{
    permission_option_bytes_fit, permission_option_length_answers, permission_option_lengths_allowed,
    permission_option_lengths_rule, MAX_OPTION_BYTES, MAX_OPTIONS,
};
use vstd::prelude::*;

verus! {

pub fn check_permission_option_lengths(full: &[usize], crowded: &[usize])
    requires
        full@.len() == MAX_OPTIONS,
        forall |i: int| 0 <= i < full@.len() ==> #[trigger] full@[i] == MAX_OPTION_BYTES,
        crowded@.len() == MAX_OPTIONS + 1,
{
    let byte_length = |length: &usize| -> (size: usize) ensures size == *length { *length };
    let empty: &[usize] = &[];
    let head_too_wide: &[usize] = &[257, 256];
    let tail_too_wide: &[usize] = &[256, 257];
    let none = permission_option_lengths_allowed(empty, byte_length);
    let limit = permission_option_lengths_allowed(full, byte_length);
    let over_count = permission_option_lengths_allowed(crowded, byte_length);
    let bad_head = permission_option_lengths_allowed(head_too_wide, byte_length);
    let bad_tail = permission_option_lengths_allowed(tail_too_wide, byte_length);
    proof {
        assert forall |i: int| 0 <= i < full@.len()
            implies #[trigger] permission_option_bytes_fit(&full@[i], byte_length) by {
            assert(byte_length.ensures((&full@[i],), MAX_OPTION_BYTES));
        }
        assert(!permission_option_bytes_fit(&head_too_wide@[0], byte_length));
        assert(!permission_option_bytes_fit(&tail_too_wide@[1], byte_length));
    }
    assert(none && limit && !over_count && !bad_head && !bad_tail); // checks permission_option_lengths_rule with permission_state_client::check_permission_option_lengths in permission_state::permission_roster_checks_count_then_each_original_identifier
}

proof fn a_permission_roster_has_one_answer<'a, T, F: Fn(&'a T) -> usize>(
    options: &'a [T], byte_length: F, one: bool, other: bool,
)
    requires
        permission_option_length_answers(options, byte_length),
        permission_option_lengths_rule(options, byte_length, one),
        permission_option_lengths_rule(options, byte_length, other),
    ensures one == other,
{}

}
