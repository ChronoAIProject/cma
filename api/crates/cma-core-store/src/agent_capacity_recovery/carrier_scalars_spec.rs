verus! {

pub open spec fn recovery_carrier_text_rule(length: usize, min: usize, max: usize, allowed: bool) -> bool {
    allowed == (min <= length <= max)
}

pub open spec fn recovery_carrier_long_rule(value: Option<i64>, min: i64, max: i64, allowed: bool) -> bool {
    allowed == (value matches Some(number) && min <= number <= max)
}

}
