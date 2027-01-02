verus! {

#[verifier::prophetic]
pub open spec fn wake_identity_single_answer<T, F: FnOnce(T, T) -> bool>(same: F, inputs: (T, T)) -> bool {
    forall |first: bool, second: bool|
        same.ensures(inputs, first) && same.ensures(inputs, second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn retained_wake_completion_rule<T, F: FnOnce(T, T) -> bool>(
    armed: Option<T>, timer: T, waiting: bool, same: F, completion: RetainedWakeCompletion,
) -> bool {
    match armed {
        None => completion is KeepPending,
        Some(current) => {
            let exact = exists |identity: bool| same.ensures((current, timer), identity) && identity;
            &&& (completion is KeepPending) == !exact
            &&& (completion is Consume) == (exact && !waiting)
            &&& (completion is ConsumeAndRequest) == (exact && waiting)
        },
    }
}

}
