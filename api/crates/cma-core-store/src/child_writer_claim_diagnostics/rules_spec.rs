verus! {

pub open spec fn parent_contention_rule(previous: bool, phase: &str, code: Option<i32>, result: bool) -> bool {
    result <==> previous && phase@ == "parent_fence"@ && code == Some(112i32)
}

pub open spec fn claim_elapsed_rule(millis: u128, result: u64) -> bool {
    result as int == (millis as int) % (u64::MAX as int + 1)
}

}
