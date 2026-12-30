verus! {

pub open spec fn activity_count_rule(rows: usize, result: bool) -> bool {
    result == (rows <= 512)
}

pub open spec fn activity_row_available_rule(rows: usize, result: bool) -> bool {
    result == (rows as int + 1 <= 512)
}

pub open spec fn capture_log_count_rule(rows: usize, published: usize, result: bool) -> bool {
    result == (published <= 4_096 && rows == published)
}

pub open spec fn equal_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
}

pub open spec fn activity_order_rule(left: &[u8], right: &[u8], result: bool) -> bool {
    let shorter = left@.len() < right@.len() && equal_prefix(left@, right@, left@.len() as int);
    let earlier = exists|i: int| 0 <= i < left@.len() && i < right@.len()
        && equal_prefix(left@, right@, i) && #[trigger] left@[i] < right@[i];
    result == (shorter || earlier)
}

proof fn first_difference(left: Seq<u8>, right: Seq<u8>, index: int)
    requires 0 <= index < left.len(), index < right.len(), equal_prefix(left, right, index),
        left[index] != right[index],
    ensures
        !(left.len() < right.len() && equal_prefix(left, right, left.len() as int)),
        forall|i: int| 0 <= i < left.len() && i < right.len()
            && equal_prefix(left, right, i) && #[trigger] left[i] < right[i] ==> i == index,
{
    assert forall|i: int| 0 <= i < left.len() && i < right.len()
        && equal_prefix(left, right, i) && #[trigger] left[i] < right[i] implies i == index by {
        if i < index {
            assert(left[i] == right[i]);
        }
        if i > index {
            assert(left[index] == right[index]);
        }
    }
}

}
