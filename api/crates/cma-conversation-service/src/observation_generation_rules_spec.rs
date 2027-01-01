verus! {

#[verifier::prophetic]
pub open spec fn cohort_match_has_one_answer<F: Fn(usize) -> bool>(count: usize, matches: F) -> bool {
    &&& forall |i: usize| i < count ==> #[trigger] matches.requires((i,))
    &&& forall |i: usize| i < count ==>
        (#[trigger] matches.ensures((i,), false) <==> !matches.ensures((i,), true))
}

#[verifier::prophetic]
pub open spec fn first_generation_cohort_rule<F: Fn(usize) -> bool>(
    count: usize,
    matches: F,
    found: Option<usize>,
) -> bool {
    match found {
        Some(index) => index < count && matches.ensures((index,), true)
            && forall |earlier: usize| earlier < index ==> #[trigger] matches.ensures((earlier,), false),
        None => forall |i: usize| i < count ==> #[trigger] matches.ensures((i,), false),
    }
}

#[verifier::prophetic]
pub open spec fn cohort_sizes_have_one_answer<F: Fn(usize) -> usize>(count: usize, size: F) -> bool {
    &&& forall |i: usize| i < count ==> #[trigger] size.requires((i,))
    &&& forall |i: usize| i < count ==> size.ensures((i,), cohort_size(i, size))
    &&& forall |i: usize, a: usize, b: usize|
        #![trigger size.ensures((i,), a), size.ensures((i,), b)]
        i < count && size.ensures((i,), a) && size.ensures((i,), b) ==> a == b
}

#[verifier::prophetic]
pub open spec fn cohort_size<F: Fn(usize) -> usize>(index: usize, size: F) -> usize {
    choose |n: usize| size.ensures((index,), n)
}

#[verifier::prophetic]
pub open spec fn reply_count<F: Fn(usize) -> usize>(count: usize, size: F) -> int
    decreases count
{
    if count == 0 {
        0
    } else {
        reply_count((count - 1) as usize, size) + cohort_size((count - 1) as usize, size)
    }
}

#[verifier::prophetic]
pub open spec fn bounded_reply_count<F: Fn(usize) -> usize>(count: usize, size: F, limit: usize) -> int {
    let actual = reply_count(count, size);
    if actual < limit { actual } else { limit as int }
}

#[verifier::prophetic]
pub open spec fn observation_cohort_room_rule<F: Fn(usize) -> usize>(
    count: usize, size: F, limit: usize, room: bool,
) -> bool {
    room <==> reply_count(count, size) < limit
}

#[verifier::prophetic]
pub open spec fn generation_cohort_join_rule<F: Fn(usize) -> bool>(
    count: usize, room: bool, matches: F, out: GenerationCohortJoin,
) -> bool {
    match out {
        GenerationCohortJoin::Full => !room,
        GenerationCohortJoin::Existing(index) => room
            && first_generation_cohort_rule(count, matches, Some(index)),
        GenerationCohortJoin::New => room && first_generation_cohort_rule(count, matches, None),
    }
}

}
