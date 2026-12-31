use vstd::std_specs::iter::IteratorSpec;

verus! {

pub open spec fn bounded_scalar_count_rule(text: &str, limit: usize, count: usize) -> bool {
    &&& count <= limit && count <= text@.len()
    &&& count == limit || count == text@.len()
}

}
