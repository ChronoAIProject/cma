use cma_conversation_service::observation_generation_rules::*;
use vstd::prelude::*;

verus! {

pub proof fn one_generation_cohort_answer<F: Fn(usize) -> bool>(
    count: usize, matches: F, index: usize, a: bool, b: bool,
)
    requires
        cohort_match_has_one_answer(count, matches),
        index < count,
        matches.ensures((index,), a),
        matches.ensures((index,), b),
    ensures a == b,
{
    if a != b {
        assert(matches.ensures((index,), false));
        assert(matches.ensures((index,), true));
    }
}

pub fn observation_cohort_selects_the_first_full_match() {
    let matching_later = |index: usize| -> (out: bool)
        ensures out == (index == 1 || index == 3)
    { index == 1 || index == 3 };
    assert(matching_later.ensures((0usize,), false));
    assert(matching_later.ensures((1usize,), true));
    assert(matching_later.ensures((2usize,), false));
    assert(matching_later.ensures((3usize,), true));
    let absent = first_generation_cohort(1, matching_later);
    let found = first_generation_cohort(4, matching_later);
    if let Some(index) = absent {
        assert(index == 0);
        assert(matching_later.ensures((index,), true));
    }
    if let Some(index) = found {
        if index > 1 {
            assert(matching_later.ensures((1usize,), false)); // checks first_generation_cohort_rule with observation_generation_rules_client::observation_cohort_selects_the_first_full_match in observation_generation_rules::observation_cohort_selects_the_first_full_match
        }
        if index == 0 {
            assert(matching_later.ensures((index,), true));
        }
    } else {
        assert(matching_later.ensures((1usize,), false));
    }
    assert(absent == None && found == Some(1));
}

pub proof fn one_cohort_size_answer<F: Fn(usize) -> usize>(
    count: usize, size: F, index: usize, a: usize, b: usize,
)
    requires
        cohort_sizes_have_one_answer(count, size),
        index < count,
        size.ensures((index,), a),
        size.ensures((index,), b),
    ensures a == b,
{
}

pub fn observation_cohort_counts_all_surviving_replies() {
    let counts = |index: usize| -> (n: usize)
        ensures n == if index == 0 { 60usize } else { 40usize }
    { if index == 0 { 60 } else { 40 } };
    assert forall |i: usize| i < 2 implies counts.ensures((i,), cohort_size(i, counts)) by {
        assert(counts.ensures((i,), if i == 0 { 60 } else { 40 }));
    }
    assert(cohort_size(0, counts) == 60);
    assert(cohort_size(1, counts) == 40);
    reveal_with_fuel(reply_count, 3);
    assert(reply_count(1, counts) == 60 && reply_count(2, counts) == 100);
    let first_only = observation_cohort_room(1, counts, 100);
    let full = observation_cohort_room(2, counts, 100);
    let one_more = observation_cohort_room(2, counts, 101);
    assert(first_only && !full && one_more); // checks observation_cohort_room_rule with observation_generation_rules_client::observation_cohort_counts_all_surviving_replies in observation_generation_rules::observation_cohort_counts_all_surviving_replies
}

pub fn observation_generation_join_refuses_full_and_keeps_the_first_exact_cohort() {
    let matching_later = |index: usize| -> (out: bool)
        ensures out == (index == 1 || index == 3)
    { index == 1 || index == 3 };
    assert(matching_later.ensures((0usize,), false));
    assert(matching_later.ensures((1usize,), true));
    let full = generation_cohort_join(4, false, matching_later);
    let unmatched = generation_cohort_join(1, true, matching_later);
    let matched = generation_cohort_join(2, true, matching_later);
    if let GenerationCohortJoin::Existing(index) = matched {
        if index == 0 {
            assert(matching_later.ensures((index,), true));
        }
    }
    if let GenerationCohortJoin::Existing(index) = unmatched {
        assert(index == 0);
        assert(matching_later.ensures((0usize,), true));
    }
    if let GenerationCohortJoin::New = matched {
        assert(matching_later.ensures((1usize,), false)); // checks generation_cohort_join_rule with observation_generation_rules_client::observation_generation_join_refuses_full_and_keeps_the_first_exact_cohort in observation_generation_rules::observation_generation_join_refuses_full_and_keeps_the_first_exact_cohort
    }
    assert(full is Full && unmatched is New && matched == GenerationCohortJoin::Existing(1));
}

pub fn observation_output_lane_uses_only_the_discovered_ordinary_lane() {
    let skip = observation_output_lane::<u64>(true, None);
    let inspect = observation_output_lane::<u64>(false, None);
    let absent = observation_output_lane::<u64>(false, Some(None));
    let held = observation_output_lane(false, Some(Some(7u64)));
    let cached_but_skipped = observation_output_lane(true, Some(Some(9u64)));
    assert(skip is Absent && inspect is Inspect && absent is Absent && cached_but_skipped is Absent && (held matches ObservationOutputLane::Held(actual) && actual == 7)); // checks observation_output_lane_rule with observation_generation_rules_client::observation_output_lane_uses_only_the_discovered_ordinary_lane in observation_generation_rules::observation_output_lane_uses_only_the_discovered_ordinary_lane
}

pub fn observation_generation_source_carries_the_exact_generation_and_cohort() {
    let cached = observation_generation_source::<(u64, u64), u8>(Ok((7, 2)));
    let incomplete = observation_generation_source::<(u64, u64), u8>(Err(5));
    assert(incomplete is ReadStore && (cached matches ObservationGenerationSource::Retained(retained) && retained.0 == 7 && retained.1 == 2)); // checks observation_generation_source_rule with observation_generation_rules_client::observation_generation_source_carries_the_exact_generation_and_cohort in observation_generation_rules::observation_generation_source_carries_the_exact_generation_and_cohort
}

pub fn observation_opening_cohort_partitions_the_opening_cache_key() {
    let opening = observation_opening_cohort(true, 19u64);
    let ordinary = observation_opening_cohort(false, 19u64);
    assert(opening == Some(19) && ordinary == None); // checks observation_opening_cohort_rule with observation_generation_rules_client::observation_opening_cohort_partitions_the_opening_cache_key in observation_generation_rules::observation_opening_cohort_partitions_the_opening_cache_key
}

}
