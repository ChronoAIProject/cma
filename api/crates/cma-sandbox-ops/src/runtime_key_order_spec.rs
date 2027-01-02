use cma_types::content_digest::order::ordered_permutation;

verus! {

pub open spec fn latest_key_run_rule<T>(
    entries: Seq<(&str, (usize, T))>, start: usize, result: (usize, usize),
) -> bool {
    let (selected, next) = result;
    &&& start <= selected < next <= entries.len()
    &&& (next < entries.len() ==> entries[next as int].0@ != entries[start as int].0@)
    &&& forall |i: int| start <= i < next ==> {
        &&& #[trigger] entries[i].0@ == entries[start as int].0@
        &&& entries[i].1.0 <= entries[selected as int].1.0
        &&& (i < selected ==> entries[i].1.0 < entries[selected as int].1.0)
    }
}

pub open spec fn latest_prefix<T>(
    sorted: Seq<(&str, (usize, T))>, output: Seq<(&str, T)>, end: nat,
) -> bool {
    exists|runs: Seq<(usize, usize)>| #[trigger] run_witness(sorted, output, end, runs)
}

#[verifier::opaque]
pub open spec fn run_witness<T>(
    sorted: Seq<(&str, (usize, T))>, output: Seq<(&str, T)>, end: nat, runs: Seq<(usize, usize)>,
) -> bool {
    &&& runs.len() == output.len()
    &&& end <= sorted.len()
    &&& (runs.len() == 0 ==> end == 0)
    &&& (runs.len() > 0 ==> runs.last().1 == end)
    &&& forall|i: int| 0 <= i < runs.len() ==> {
        let run = #[trigger] runs[i];
        let start = if i == 0 { 0usize } else { runs[i - 1].1 };
        &&& latest_key_run_rule(sorted, start, run)
        &&& output[i] == (sorted[run.0 as int].0, sorted[run.0 as int].1.1)
    }
}

pub open spec fn ordered_latest_values_rule<T>(
    input: Seq<(&str, (usize, T))>, output: Seq<(&str, T)>,
) -> bool {
    exists|sorted: Seq<(&str, (usize, T))>|
        #[trigger] ordered_permutation(input, sorted) && latest_prefix(sorted, output, sorted.len())
}

proof fn no_runs<T>(entries: Seq<(&str, (usize, T))>)
    ensures run_witness(entries, Seq::empty(), 0, Seq::empty()),
{
    reveal(run_witness);
}

proof fn finish_runs<T>(
    original: Seq<(&str, (usize, T))>, sorted: Seq<(&str, (usize, T))>,
    output: Seq<(&str, T)>, runs: Seq<(usize, usize)>,
)
    requires
        ordered_permutation(original, sorted),
        run_witness(sorted, output, sorted.len(), runs),
    ensures ordered_latest_values_rule(original, output),
{
    assert(latest_prefix(sorted, output, sorted.len()));
    assert(ordered_latest_values_rule(original, output));
}

proof fn append_run<T>(
    entries: Seq<(&str, (usize, T))>, output: Seq<(&str, T)>, runs: Seq<(usize, usize)>,
    start: usize, run: (usize, usize),
)
    requires
        run_witness(entries, output, start as nat, runs),
        latest_key_run_rule(entries, start, run),
    ensures
        run_witness(entries, output.push((entries[run.0 as int].0, entries[run.0 as int].1.1)),
            run.1 as nat, runs.push(run)),
{
    reveal(run_witness);
    let after = runs.push(run);
    let selected = output.push((entries[run.0 as int].0, entries[run.0 as int].1.1));
    assert(after.last() == run);
    assert forall|i: int| 0 <= i < after.len() implies {
        let item = #[trigger] after[i];
        let offset = if i == 0 { 0usize } else { after[i - 1].1 };
        &&& latest_key_run_rule(entries, offset, item)
        &&& selected[i] == (entries[item.0 as int].0, entries[item.0 as int].1.1)
    } by {
        if i < runs.len() {
            assert(after[i] == runs[i]);
            assert(selected[i] == output[i]);
        } else {
            assert(i == runs.len());
            assert(after[i] == run);
            if i == 0 {
                assert(start == 0);
            } else {
                assert(runs.last() == runs[i - 1]);
                assert(after[i - 1].1 == start);
            }
        }
    }
}

}
