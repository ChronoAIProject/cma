verus! {

pub open spec fn equal_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> left[i] == right[i]
}

pub open spec fn lexicographically_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    (exists |index: int| 0 <= index < left.len() && index < right.len()
        && left[index] < right[index] && equal_prefix(left, right, index))
        || (left.len() < right.len() && equal_prefix(left, right, left.len() as int))
}

pub proof fn lexicographic_pivot(left: Seq<u8>, right: Seq<u8>, index: int)
    requires
        0 <= index < left.len(),
        index < right.len(),
        equal_prefix(left, right, index),
        left[index] != right[index],
    ensures
        lexicographically_before(left, right) == (left[index] < right[index]),
{
    if left[index] < right[index] {
        assert(0 <= index < left.len() && index < right.len()
            && left[index] < right[index] && equal_prefix(left, right, index));
    } else {
        assert forall |pivot: int| 0 <= pivot < left.len() && pivot < right.len()
            && left[pivot] < right[pivot] implies !equal_prefix(left, right, pivot) by {
            if pivot < index {
                assert(left[pivot] == right[pivot]);
            } else if pivot == index {
                assert(left[pivot] > right[pivot]);
            } else if equal_prefix(left, right, pivot) {
                assert(left[index] == right[index]);
            }
        }
        assert(!equal_prefix(left, right, left.len() as int)) by {
            if equal_prefix(left, right, left.len() as int) {
                assert(left[index] == right[index]);
            }
        }
    }
}

pub open spec fn recovery_lineage_cursor_rule(previous: Option<&[u8]>, current: &[u8], valid: bool) -> bool {
    valid == match previous {
        None => true,
        Some(previous) => lexicographically_before(previous@, current@),
    }
}

}
