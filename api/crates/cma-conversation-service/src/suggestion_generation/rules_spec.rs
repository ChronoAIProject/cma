verus! {

pub open spec fn suggestion_result_rule<T, U, F>(reply: SuggestionReply<T, U, F>, result: SuggestionPlan<T, U, F>) -> bool {
    match result {
        SuggestionPlan::Ready { usage, items } => items@.len() > 0
            && reply == SuggestionReply::Response { usage, candidates: Some(items) },
        SuggestionPlan::Empty(usage) => match reply {
            SuggestionReply::Response { usage: measured, candidates: Some(items) } =>
                measured == usage && items@.len() == 0,
            _ => false,
        },
        SuggestionPlan::Invalid(usage) => reply == SuggestionReply::Response { usage, candidates: None },
        SuggestionPlan::Failed(reason) => reply == SuggestionReply::Failure(reason),
        SuggestionPlan::TimedOut => reply is Timeout,
    }
}

pub open spec fn suggestion_rank_rule(position: usize, result: u32) -> bool {
    result as int == position as int % 4294967296int
}

pub open spec fn suggestion_elapsed_rule(millis: u128, result: u64) -> bool {
    result as int == millis as int % 18446744073709551616int
}

}
