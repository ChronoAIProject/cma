use cma_conversation_service::suggestion_generation::rules::{
    suggestion_elapsed, suggestion_rank, suggestion_result, SuggestionPlan, SuggestionReply,
};

verus! {

pub fn check_suggestion_result(reply: SuggestionReply<u16, u64, u8>) {
    let invalid = suggestion_result(SuggestionReply::<u16, u64, u8>::Response { usage: 52, candidates: None });
    assert(invalid == SuggestionPlan::Invalid(52)); // checks suggestion_result_rule with check_suggestion_result in suggestion_generation_preserves_usage_and_order
    let empty = suggestion_result(SuggestionReply::<u16, u64, u8>::Response { usage: 11, candidates: Some(Vec::new()) });
    assert(empty == SuggestionPlan::<u16, u64, u8>::Empty(11));
    let failed = suggestion_result(SuggestionReply::<u16, u64, u8>::Failure(2));
    assert(failed == SuggestionPlan::Failed(2));
    let result = suggestion_result(reply);
    match result {
        SuggestionPlan::Ready { usage, items } => {
            assert(items@.len() > 0);
            assert(reply == SuggestionReply::Response { usage, candidates: Some(items) });
        }
        SuggestionPlan::Invalid(usage) => assert(reply == SuggestionReply::Response { usage, candidates: None }),
        SuggestionPlan::Failed(reason) => assert(reply == SuggestionReply::Failure(reason)),
        SuggestionPlan::TimedOut => assert(reply is Timeout),
        SuggestionPlan::Empty(_) => assert(reply is Response),
    }
}

pub fn check_suggestion_rank(position: usize) {
    let first = suggestion_rank(0);
    assert(first == 0); // checks suggestion_rank_rule with check_suggestion_rank in suggestion_generation_preserves_usage_and_order
    let third = suggestion_rank(2);
    assert(third == 2);
    let rank = suggestion_rank(position);
    assert(position <= u32::MAX as usize ==> rank as usize == position);
}

pub fn check_suggestion_elapsed(millis: u128) {
    let exact = suggestion_elapsed(123);
    assert(exact == 123); // checks suggestion_elapsed_rule with check_suggestion_elapsed in suggestion_generation_preserves_usage_and_order
    let result = suggestion_elapsed(millis);
    assert(millis <= u64::MAX as u128 ==> result as u128 == millis);
}

}
