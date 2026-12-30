use super::context::context_renews_result;

verus! {

pub closed spec fn confirmed_revive_context<T>(receipt: &ConfirmedReviveStop<T>) -> &OperationContext {
    &receipt.context
}

pub closed spec fn confirmed_revive_target<T>(receipt: &ConfirmedReviveStop<T>) -> &T {
    &receipt.target
}

pub open spec fn confirmed_revive_target_result<T>(
    receipt: &ConfirmedReviveStop<T>, current: &OperationContext, target: Option<&T>,
) -> bool {
    &&& context_renews_result(current, confirmed_revive_context(receipt), target is Some)
    &&& target is Some ==> target->Some_0 == confirmed_revive_target(receipt)
}

}
