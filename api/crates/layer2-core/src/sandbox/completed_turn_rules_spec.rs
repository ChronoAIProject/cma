verus! {

#[verifier::prophetic]
pub open spec fn one_completion_observation<'a, T, F: Fn(&'a T) -> Option<(&'a str, u64)>>(
    observe: F, entry: &'a T,
) -> bool {
    &&& observe.requires((entry,))
    &&& forall |one: Option<(&'a str, u64)>, other: Option<(&'a str, u64)>|
        #[trigger] observe.ensures((entry,), one) && #[trigger] observe.ensures((entry,), other)
            ==> one == other
}

#[verifier::prophetic]
pub open spec fn completed_turn_observations<'a, T, F: Fn(&'a T) -> Option<(&'a str, u64)>>(
    entries: &'a [T], observe: F,
) -> bool {
    forall |index: int| 0 <= index < entries@.len()
        ==> #[trigger] one_completion_observation(observe, &entries@[index])
}

pub open spec fn names_completion(evidence: Option<(&str, u64)>, agent: &str, turn: u64) -> bool {
    match evidence {
        Some((owner, sequence)) => owner@ == agent@ && sequence == turn,
        None => false,
    }
}

#[verifier::prophetic]
pub open spec fn completion_at<'a, T, F: Fn(&'a T) -> Option<(&'a str, u64)>>(
    entries: &'a [T], observe: F, agent: &str, turn: u64, index: int,
) -> bool {
    exists |evidence: Option<(&'a str, u64)>|
        #[trigger] observe.ensures((&entries@[index],), evidence) && names_completion(evidence, agent, turn)
}

#[verifier::prophetic]
pub open spec fn completed_turn_rule<'a, T, F: Fn(&'a T) -> Option<(&'a str, u64)>>(
    active_turn: Option<u64>, closed: bool, agent: &str, entries: &'a [T], observe: F, result: Option<u64>,
) -> bool {
    match active_turn {
        Some(turn) => {
            let recorded = exists |index: int| 0 <= index < entries@.len()
                && #[trigger] completion_at(entries, observe, agent, turn, index);
            result == if closed && recorded { Some(turn) } else { None }
        },
        None => result is None,
    }
}

} // verus!
