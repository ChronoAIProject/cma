verus! {

pub(super) open spec fn retained_choice_refusal(
    has_error: bool, retry_available: bool, result: RefusalAction,
) -> bool {
    &&& (result is RetryOnce) == (has_error && retry_available)
    &&& (result is KeepCurrent) == (has_error && !retry_available)
    &&& (result is AwaitConfirmation) == !has_error
}

}
