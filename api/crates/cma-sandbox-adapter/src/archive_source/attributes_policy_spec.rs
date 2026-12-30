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

}
