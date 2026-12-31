verus! {

pub open spec fn open_notice_identity_rule(expected: &str, observed: &str, result: bool) -> bool {
    result == (expected@ == observed@)
}

}
