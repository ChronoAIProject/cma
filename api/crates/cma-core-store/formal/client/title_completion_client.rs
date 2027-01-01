use cma_core_store::agent_title_state::mutation::rules::{Effect, Source, TitleMutationData, TitleOutcomeData};
use cma_core_store::agent_titles::completion::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn check_title_request(timed: bool) {
    let user = title_request_refusal(Some(Source::User), timed);
    assert(user == Some(TitleRequestRefusal::UserSource));
    let generated = title_request_refusal(Some(Source::Generated), timed);
    let chosen = title_request_refusal(None, timed);
    assert(generated is None || generated->0 is UserSource || generated->0 is NoTime);
    assert(chosen is None || chosen->0 is UserSource || chosen->0 is NoTime);
    assert(generated == chosen && (generated is None <==> timed)); // checks title_request_refusal_rule with check_title_request in title_completion::a_title_request_needs_its_own_source_and_a_time
}

fn check_title_claims(
    automatic: &TitleMutationData<u64, u64, u64, u64>, user: &TitleMutationData<u64, u64, u64, u64>, effect: Effect<'_>,
)
    requires *automatic matches TitleMutationData::Automatic { claim, .. } && claim == 7, user is User,
{
    let bound = title_automatic_claim(automatic);
    let free = title_automatic_claim(user);
    assert(bound is Some && *bound->0 == 7 && free is None); // checks title_automatic_claim_rule with check_title_claims in title_completion::only_an_automatic_title_has_a_claim
    let quiet = title_without_agent::<u64, u64, u64, u64, u64>(automatic);
    let named = title_without_agent::<u64, u64, u64, u64, u64>(user);
    assert(quiet == Some(TitleOutcomeData::<u64>::Automatic(false)) && named is None); // checks title_without_agent_rule with check_title_claims in title_completion::a_title_without_its_agent_does_not_complete
    let ended = title_publication_ended(automatic, AgentStatus::Deleted, Effect::Ready);
    let legacy = title_publication_ended(automatic, AgentStatus::Deleted, Effect::Legacy);
    let live = title_publication_ended(automatic, AgentStatus::Ready, effect);
    let chosen = title_publication_ended(user, AgentStatus::Deleted, effect);
    assert(ended && !legacy && !live && !chosen); // checks title_publication_ended_rule with check_title_claims in title_completion::a_deleted_agent_with_retained_effects_takes_no_automatic_title
}

fn check_title_answers(answer: u64) {
    let completed = title_completed(TitleOutcomeData::<u64>::Automatic(true));
    let superseded = title_completed(TitleOutcomeData::<u64>::Automatic(false));
    let foreign = title_completed(TitleOutcomeData::User(answer));
    assert(completed && !superseded && !foreign); // checks title_completed_rule with check_title_answers in title_completion::each_kind_of_title_reports_only_its_own_answer
    let chosen = title_chosen(TitleOutcomeData::User(answer));
    let none = title_chosen(TitleOutcomeData::<u64>::Automatic(true));
    assert(chosen == Some(answer) && none is None); // checks title_chosen_rule with check_title_answers in title_completion::each_kind_of_title_reports_only_its_own_answer
}

fn check_title_evidence(stored: &str, written: &str) {
    let claimed = title_state_stands(true, CompletionMark::Claim { completed: true });
    let changed = title_state_stands(false, CompletionMark::Claim { completed: true });
    let open = title_state_stands(true, CompletionMark::Claim { completed: false });
    let missing = title_state_stands(true, CompletionMark::Token { stored: None, written });
    let token = title_state_stands(true, CompletionMark::Token { stored: Some(stored), written });
    assert(claimed && !changed && !open && !missing && (token <==> stored@ == written@)); // checks title_state_stands_rule with check_title_evidence in title_completion::a_title_stands_with_its_exact_claim_or_token
    let same = title_entry_read(Some(true));
    let other = title_entry_read(Some(false));
    let none = title_entry_read(None);
    assert(same is Written && other is Other && none is Missing); // checks title_entry_read_rule with check_title_evidence in title_completion::another_row_at_the_sequence_is_a_conflict
}

}
