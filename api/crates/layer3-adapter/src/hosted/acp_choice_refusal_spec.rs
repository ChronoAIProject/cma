verus! {

pub(super) open spec fn retained_choice_refusal(
    method: ChoiceCall,
    code: Option<i64>,
    detail: RefusalDetail,
    retry_available: bool,
    result: RefusalAction,
) -> bool {
    let catalogue_ambiguous = method is Model && code == Some(-32603i64) && detail is UnknownModel;
    let unsupported_effort = code == Some(-32602i64)
        && ((method is Model && detail is UnsupportedModelEffort)
            || (method is Effort && detail is UnsupportedConfigEffort));
    &&& (result is RetryOnce) == (catalogue_ambiguous && retry_available)
    &&& (result is KeepCurrent) == (unsupported_effort || (catalogue_ambiguous && !retry_available))
    &&& (result is AwaitConfirmation) == (!unsupported_effort && !catalogue_ambiguous)
}

}
