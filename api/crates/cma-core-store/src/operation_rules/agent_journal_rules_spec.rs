verus! {

pub open spec fn journal_length<E>(observed: Result<usize, E>) -> Option<usize> {
    match observed {
        Ok(count) => Some(count),
        Err(_) => None,
    }
}

pub open spec fn agent_journal_observation_result<E>(
    model: [bool; 4], retained: [bool; 6], work: Result<[Result<usize, E>; 2], E>,
    observation: ([bool; 10], [Option<usize>; 2]),
) -> bool {
    &&& forall |i: int| 0 <= i < 4 ==> #[trigger] observation.0@[i] == model@[i]
    &&& forall |i: int| 4 <= i < 10 ==> #[trigger] observation.0@[i] == retained@[i - 4]
    &&& match work {
        Err(_) => observation.1@[0] is None && observation.1@[1] is None,
        Ok(arrays) => {
            &&& observation.1@[0] == journal_length(arrays@[0])
            &&& observation.1@[1] == journal_length(arrays@[1])
        },
    }
}

}
