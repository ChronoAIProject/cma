verus! {

pub open spec fn guarded_error_view_rule<I, M>(
    payload: GuardedErrorPayload<I, M>,
    result: GuardedErrorView<I, M>,
) -> bool {
    result.displayed == payload
        && match payload {
            GuardedErrorPayload::Invalid(_) => result.source is None,
            GuardedErrorPayload::Mongo(error) => result.source == Some(error),
        }
}

} // verus!
