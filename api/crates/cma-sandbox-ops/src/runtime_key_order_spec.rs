verus! {

pub open spec fn latest_key_run_rule<T>(
    entries: &[(&str, (usize, T))], start: usize, result: (usize, usize),
) -> bool {
    let (selected, next) = result;
    &&& start <= selected < next <= entries@.len()
    &&& (next < entries@.len() ==> entries@[next as int].0@ != entries@[start as int].0@)
    &&& forall |i: int| start <= i < next ==> {
        &&& #[trigger] entries@[i].0@ == entries@[start as int].0@
        &&& entries@[i].1.0 <= entries@[selected as int].1.0
    }
}

}
