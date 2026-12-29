pub use claim_order::check_completion_for_claim;

verus! {

pub open spec fn claim_order_rule(completed: bool, followup: bool, result: crate::Result<()>) -> bool {
    if completed == followup {
        result == Ok(())
    } else if followup {
        result == Err("migration completion is required before follow-up preparation")
    } else {
        result == Err("migration already completed; rerun status")
    }
}

}
