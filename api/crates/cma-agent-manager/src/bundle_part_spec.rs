verus! {

pub open spec fn part_value(suffix: Seq<u8>, count: int) -> int
    decreases count
{
    if count <= 0 { 0 } else { 10 * part_value(suffix, count - 1) + suffix[count - 1] as int - 48 }
}

pub open spec fn decimal_scale(count: int) -> int
    decreases count
{
    if count <= 0 { 1 } else { 10 * decimal_scale(count - 1) }
}

pub open spec fn bundle_part_rule(suffix: Seq<u8>, part: Option<u64>) -> bool {
    let value = part_value(suffix, suffix.len() as int);
    let valid = 1 <= suffix.len() <= 20 && suffix[0] != 48
        && (forall|i: int| 0 <= i < suffix.len() ==> 48 <= #[trigger] suffix[i] <= 57)
        && 1 <= value <= u64::MAX;
    match part {
        Some(number) => valid && number as int == value,
        None => !valid,
    }
}

}
