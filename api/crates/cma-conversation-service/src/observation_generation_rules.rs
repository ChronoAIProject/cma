//! First exact Agent selection for the output generation waiters.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_generation_rules_spec.rs");

// Rule — An exact Agent joins the first matching generation cohort in queue order.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires cohort_match_has_one_answer(count, matches),
    ensures first_generation_cohort_rule(count, matches, out),
))]
pub fn first_generation_cohort(count: usize, matches: impl Fn(usize) -> bool) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            cohort_match_has_one_answer(count, matches),
            forall |earlier: usize| earlier < index ==> #[trigger] matches.ensures((earlier,), false),
        decreases count - index,
    ))]
    while index < count {
        if matches(index) {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Room remains for a new reader exactly when the surviving reply total is below the cap.
#[cfg_attr(verus_keep_ghost, verus_spec(room =>
    requires cohort_sizes_have_one_answer(count, size),
    ensures observation_cohort_room_rule(count, size, limit, room),
))]
pub fn observation_cohort_room(count: usize, size: impl Fn(usize) -> usize, limit: usize) -> bool {
    let mut index = 0;
    let mut queued = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            queued <= limit,
            cohort_sizes_have_one_answer(count, size),
            queued as int == bounded_reply_count(index, size, limit),
        decreases count - index,
    ))]
    while index < count {
        let next = size(index);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(size.ensures((index,), next));
            assert(size.ensures((index,), cohort_size(index, size)));
            assert(cohort_size(index, size) == next);
            assert(reply_count((index + 1) as usize, size) == reply_count(index, size) + next);
        }
        if next > limit - queued {
            queued = limit;
        } else {
            queued += next;
        }
        index += 1;
    }
    queued < limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenerationCohortJoin {
    Full,
    Existing(usize),
    New,
}

// Rule — A full queue refuses a join without comparing Agents. Otherwise keep the first exact cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires room ==> cohort_match_has_one_answer(count, matches),
    ensures generation_cohort_join_rule(count, room, matches, out),
))]
pub fn generation_cohort_join(
    count: usize,
    room: bool,
    matches: impl Fn(usize) -> bool,
) -> GenerationCohortJoin {
    if !room {
        return GenerationCohortJoin::Full;
    }
    match first_generation_cohort(count, matches) {
        Some(index) => GenerationCohortJoin::Existing(index),
        None => GenerationCohortJoin::New,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationOutputLane<Lane> {
    Absent,
    Inspect,
    Held(Lane),
}

// Rule — A durable fallback skips lane lookup; an ordinary read uses the exact discovered lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_output_lane_rule(fallback, &observed, &result)
))]
pub fn observation_output_lane<Lane>(
    fallback: bool,
    observed: Option<Option<Lane>>,
) -> ObservationOutputLane<Lane> {
    if fallback {
        return ObservationOutputLane::Absent;
    }
    match observed {
        None => ObservationOutputLane::Inspect,
        Some(None) => ObservationOutputLane::Absent,
        Some(Some(lane)) => ObservationOutputLane::Held(lane),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationGenerationSource<Generation> {
    Retained(Generation),
    ReadStore,
}

// Rule — Use the exact waiting reader's generation when supplied, otherwise read it from the Store.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures observation_generation_source_rule(&received, &source)
))]
pub fn observation_generation_source<Generation, ReceiveError>(
    received: Result<Generation, ReceiveError>,
) -> ObservationGenerationSource<Generation> {
    match received {
        Ok(retained) => ObservationGenerationSource::Retained(retained),
        Err(_) => ObservationGenerationSource::ReadStore,
    }
}

// Rule — Only an opening includes the exact cohort in its output cache key.
#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures observation_opening_cohort_rule(opening, &cohort, &key)
))]
pub fn observation_opening_cohort<Cohort>(opening: bool, cohort: Cohort) -> Option<Cohort> {
    if opening {
        Some(cohort)
    } else {
        None
    }
}
