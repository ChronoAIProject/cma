verus! {

pub open spec fn archive_attribute_name_rule(
    names: Seq<u8>, from: usize, result: Option<(usize, usize)>,
) -> bool {
    match result {
        None => forall |i: int| from <= i < names.len() ==> #[trigger] names[i] == 0,
        Some((start, end)) => {
            &&& from <= start < end <= names.len()
            &&& forall |i: int| from <= i < start ==> #[trigger] names[i] == 0
            &&& forall |i: int| start <= i < end ==> #[trigger] names[i] != 0
            &&& (end == names.len() || names[end as int] == 0)
        },
    }
}

pub open spec fn archive_attribute_bytes_rule(
    used: usize, observed: isize, result: Option<(usize, usize)>,
) -> bool {
    let total = used as int + observed as int;
    match result {
        Some((bytes, accumulated)) => observed >= 0 && total <= 1_048_576
            && bytes as int == observed as int && accumulated as int == total,
        None => observed < 0 || total > 1_048_576,
    }
}

pub open spec fn archive_attribute_count_rule(count: usize, available: bool) -> bool {
    available == (count < 128)
}

pub open spec fn archive_attribute_read_rule(expected: usize, actual: isize, exact: bool) -> bool {
    exact == (actual as int == expected as int)
}

pub open spec fn archive_bytes_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    let common = if left.len() <= right.len() { left.len() } else { right.len() };
    (exists |difference: int| 0 <= difference < common && #[trigger] left[difference] < right[difference]
        && forall |same: int| 0 <= same < difference ==> #[trigger] left[same] == right[same])
    || (left.len() < right.len()
        && forall |same: int| 0 <= same < common ==> #[trigger] left[same] == right[same])
}

pub open spec fn archive_byte_order_rule(left: Seq<u8>, right: Seq<u8>, order: Ordering) -> bool {
    match order {
        Ordering::Less => archive_bytes_before(left, right),
        Ordering::Equal => left == right,
        Ordering::Greater => archive_bytes_before(right, left),
    }
}

pub open spec fn archive_attribute_order_rule(
    left_name: Seq<u8>, left_value: Seq<u8>, right_name: Seq<u8>, right_value: Seq<u8>,
    order: Ordering,
) -> bool {
    if left_name == right_name {
        archive_byte_order_rule(left_value, right_value, order)
    } else {
        archive_byte_order_rule(left_name, right_name, order)
    }
}

}
