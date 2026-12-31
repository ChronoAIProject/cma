use vstd::prelude::proof;

verus! {

pub open spec fn checkpoint_action_rule(
    revision: i64, expected: i64, finished: bool, action: CheckpointAction,
) -> bool {
    let reusable = finished || expected < revision;
    &&& (action is Reuse) == reusable
    &&& (action is Advance) == (!reusable && expected == revision)
}

pub open spec fn nonnegative_from(counts: Seq<i64>, start: int) -> bool {
    forall|i: int| start <= i < counts.len() ==> #[trigger] counts[i] >= 0
}

pub open spec fn count_sum_from(counts: Seq<i64>, start: int) -> nat
    decreases counts.len() - start,
{
    if 0 <= start < counts.len() {
        (if counts[start] < 0 { 0nat } else { counts[start] as nat })
            + count_sum_from(counts, start + 1)
    } else {
        0
    }
}

pub open spec fn checkpoint_counts_rule(counts: &[i64], total: i64, valid: bool) -> bool {
    valid == (nonnegative_from(counts@, 0) && count_sum_from(counts@, 0) == total)
}

pub open spec fn checkpoint_completion_rule(
    finished: bool, pending: i64, errors: i64, unobserved: i64,
    prerequisite: Option<bool>, complete: bool,
) -> bool {
    (!finished || pending != 0 || errors != 0 || unobserved != 0
        || prerequisite == Some(false)) == !complete
}

} // verus!
