use cma_operation::outcome::{startup_ready_action, AgentStartupPublication};
use cma_operation::outcome::{classify, construction_input, initialization_publication, Evidence, Outcome, Publication};

verus! {

pub fn check_effect_outcomes() {
    let unconfirmed = classify(Evidence::Discard { confirmed: false });
    assert(unconfirmed is Unavailable); // checks outcome_result with check_effect_outcomes in outcome_cases::partitions_effect_outcomes
    let discard = classify(Evidence::Discard { confirmed: true });
    assert(discard is Discarded);
    let invalid = classify(Evidence::Receipt { valid: false });
    assert(invalid is InvalidReceipt);
    let complete = classify(Evidence::Receipt { valid: true });
    assert(complete is Complete);
    let stale = classify(Evidence::Stale);
    assert(stale is Stale);
}

pub fn check_initialization_publication() {
    let refused = initialization_publication::<u8, u8>(Outcome::Complete, Ok(None));
    assert(refused is RetryInvalidReceipt); // checks publication_result with check_initialization_publication in outcome_cases::initialization_publication_requires_a_constructed_workspace

    let ready = initialization_publication::<u8, u8>(Outcome::Complete, Ok(Some(9)));
    assert(ready == Publication::Ready(9u8));
    let invalid = initialization_publication::<u8, u8>(Outcome::InvalidReceipt, Ok(Some(9)));
    assert(invalid is RetryInvalidReceipt);
    let discard = initialization_publication::<u8, u8>(Outcome::Discarded, Err(7));
    assert(discard == Publication::Discard(7u8));
    let unavailable = initialization_publication::<u8, u8>(Outcome::Unavailable, Err(7));
    assert(unavailable == Publication::RetryUnavailable(7u8));
    let stale = initialization_publication::<u8, u8>(Outcome::Stale, Err(7));
    assert(stale is Conflict);
}

pub fn check_initialization_construction_input() {
    let invalid = construction_input::<u8, u8>(Outcome::InvalidReceipt, Ok(9));
    assert(invalid == Ok(None)); // checks construction_input_result with check_initialization_construction_input in outcome_cases::initialization_construction_input_preserves_the_accepted_response

    let valid = construction_input::<u8, u8>(Outcome::Complete, Ok(9));
    assert(valid == Ok(Some(9u8)));
    let error = construction_input::<u8, u8>(Outcome::Discarded, Err(7));
    assert(error == Err(7u8));
}

pub fn check_startup_ready_action(receipt: AgentStartupPublication) {
    let committed = startup_ready_action(AgentStartupPublication::Committed);
    let replay = startup_ready_action(AgentStartupPublication::Replayed);
    let actual = startup_ready_action(receipt);
    let ghost activation = (actual is ActivateThenNotify <==> receipt is Committed)
        && (actual is Activate <==> receipt is Replayed);
    let ghost refusal = (actual is ReportAborted <==> receipt is KnownAborted)
        && (actual is ReportUnresolved <==> receipt is Unresolved)
        && (actual is StaleFence <==> receipt is StaleFence)
        && (actual is Superseded <==> receipt is Superseded);
    assert(committed is ActivateThenNotify && replay is Activate && activation && refusal); // checks startup_ready_action_result with check_startup_ready_action in outcome_cases::startup_ready_action_distinguishes_first_commit_replay_and_refusals
}

}
