verus! {

pub open spec fn reconciliation_skips_result(skipped: u32, allowed: bool) -> bool {
    !allowed <==> skipped > 0
}

}
