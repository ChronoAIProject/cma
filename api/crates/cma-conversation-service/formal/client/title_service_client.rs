use cma_conversation_service::title_service::rules::{
    title_completion, title_holder, title_plan, title_preparation, title_replaced, title_retry,
    title_step, title_transcript, AgentTitleOutcome, TitleAttempt, TitleEvidence, TitleMode, TitleOrigin, TitlePlan,
    TitlePrepared, TitlePublication, TitleRetry, TitleStage, TitleStep,
};
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_title_transcript<T>(observed: Option<T>) {
    let found = title_transcript(Some(31u64));
    assert(found == Ok(31u64)); // checks title_transcript_rule with check_title_transcript in title_transcript_requires_the_original_store_evidence
    let missing = title_transcript::<u64>(None);
    assert(missing is Err);
    let actual = title_transcript(observed);
    assert(match actual { Ok(transcript) => observed == Some(transcript), Err(()) => observed is None });
}

pub fn check_title_holder(holder: &str) {
    proof! { reveal_strlit(""); reveal_strlit("a"); is_ascii_spec_bytes("a"); }
    let blank = title_holder("");
    assert(!blank);
    let valid = title_holder("a");
    assert(valid); // checks title_holder_rule with check_title_holder in title_service_checks_holder_and_retained_authority
    let result = title_holder(holder);
    assert(result ==> holder.spec_bytes().len() <= 256);
}

pub fn check_title_plan(mode: TitleMode, evidence: TitleEvidence<'_, u64>, context: Option<&u32>, generator: Option<&u16>) {
    let stopped = title_plan(TitleMode::Generate, TitleEvidence::<u64>::Retained(None), Some(&3u32), Some(&4u16));
    assert(stopped == TitlePlan::Refuse); // checks title_plan_rule with check_title_plan in title_service_checks_holder_and_retained_authority
    let accepted = title_plan(TitleMode::FallbackOnly, TitleEvidence::Retained(Some(&7u64)), None::<&u32>, None::<&u16>);
    assert(accepted == TitlePlan::Publish(&7u64));
    let result = title_plan(mode, evidence, context, generator);
    assert(result is Custody ==> mode is Generate && evidence is Ready && context is Some && generator is Some);
    assert(result is Legacy ==> mode is Generate && evidence is Legacy);
    match result {
        TitlePlan::Publish(title) => assert(evidence == TitleEvidence::Retained(Some(title))),
        TitlePlan::Fallback { settle } => assert(settle == (mode is FallbackOnly)),
        TitlePlan::Refuse => assert(mode is Generate && (evidence is Unknown || evidence == TitleEvidence::Retained(None))),
        TitlePlan::Legacy(c, g) => assert(context == Some(c) && generator == Some(g)),
        TitlePlan::Custody(c, g) => assert(context == Some(c) && generator == Some(g)),
    }
}

pub fn check_title_retry(attempt: TitleAttempt<u64, u16>, attempts: u32) {
    let denied = title_retry(TitleAttempt::<u64, u16>::Failed { budget: Some(9), permanent: true }, 3);
    assert(denied == TitleRetry::Budget(9)); // checks title_retry_rule with check_title_retry in title_service_checks_retry_and_dispatch_order
    let settled = title_retry(TitleAttempt::<u64, u16>::TimedOut, 3);
    assert(settled == TitleRetry::Settle);
    let accepted = title_retry(TitleAttempt::<u64, u16>::Received(Some(11)), 3);
    assert(accepted == TitleRetry::Publish(11));
    let result = title_retry(attempt, attempts);
    assert(result is Readback ==> attempts < 3);
    match result {
        TitleRetry::Publish(title) => assert(attempt == TitleAttempt::Received(Some(title))),
        TitleRetry::Budget(error) => match attempt {
            TitleAttempt::Failed { budget, .. } => assert(budget == Some(error)),
            _ => assert(false),
        },
        TitleRetry::Readback => match attempt {
            TitleAttempt::Failed { budget, permanent } => assert(budget is None && !permanent),
            _ => {},
        },
        TitleRetry::Settle => assert(attempts >= 3 || match attempt {
            TitleAttempt::Failed { permanent, .. } => permanent,
            _ => false,
        }),
    }
}

pub fn check_title_preparation(prepared: Result<u64, Option<u16>>) {
    let denied = title_preparation(Err::<u64, _>(Some(13u16)));
    assert(denied == TitlePrepared::Budget(13)); // checks title_preparation_rule with check_title_preparation in title_service_checks_retry_and_dispatch_order
    let ready = title_preparation(Ok::<_, Option<u16>>(23u64));
    assert(ready == TitlePrepared::Ready(23));
    let result = title_preparation(prepared);
    if let TitlePrepared::Ready(capability) = result {
        assert(prepared == Ok(capability));
    }
    assert(result is Unavailable ==> prepared == Err(None));
}

pub fn check_title_replaced(source: Option<TitleOrigin>) {
    let fallback = title_replaced(Some(TitleOrigin::Fallback));
    assert(!fallback); // checks title_replaced_rule with check_title_replaced in title_service_checks_retry_and_dispatch_order
    let result = title_replaced(source);
    assert(result ==> source is Some && (source->Some_0 is User || source->Some_0 is Generated));
}

pub fn check_title_step(stage: TitleStage, acknowledged: bool) {
    let denied = title_step(TitleStage::Validate, false);
    assert(denied == TitleStep::Stop); // checks title_step_rule with check_title_step in title_service_checks_retry_and_dispatch_order
    let prepared = title_step(TitleStage::Begin, true);
    assert(prepared == TitleStep::Validate);
    let result = title_step(stage, acknowledged);
    assert(result is Dispatch ==> stage is Validate && acknowledged);
    assert(result is Publish ==> stage is Accept && acknowledged);
}

pub fn check_title_completion(source: TitlePublication, completed: bool) {
    let fenced = title_completion(TitlePublication::Generated, false);
    assert(fenced == AgentTitleOutcome::Skipped); // checks title_completion_rule with check_title_completion in title_service_checks_retry_and_dispatch_order
    let saved = title_completion(TitlePublication::Fallback, true);
    assert(saved == AgentTitleOutcome::Fallback);
    let result = title_completion(source, completed);
    assert(result is Skipped <==> !completed);
    assert(result is Generated <==> completed && source is Generated);
}

}
