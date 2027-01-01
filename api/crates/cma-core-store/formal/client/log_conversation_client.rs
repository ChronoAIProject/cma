use cma_core_store::agent_log_segments::conversation::rules::*;
use cma_core_store::agent_log_segments::writer_reconcile::rules::Outcome;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn each_source_has_its_own_plan() {
    let conversation = source_plan(&Source::<u8>::Conversation);
    let checkpoint = source_plan(&Source::<u8>::Checkpoint);
    let live = source_plan(&Source::Live(1u8));
    let stale = source_plan(&Source::<u8>::StaleTurn);
    let policy = source_plan(&Source::<u8>::TurnPolicy);
    assert(conversation.conversation && !conversation.during_restart && conversation.ordinary && conversation.installs is Carried && !checkpoint.conversation && checkpoint.during_restart && checkpoint.installs is Carried && live.installs is Live && !live.during_restart && stale.installs is Settlement && stale.ordinary && policy.installs is Settlement && !policy.ordinary); // checks conversation_source_rule as log-conversation-source with log_conversation_client::each_source_has_its_own_plan in agent_log_conversation::each_source_has_its_own_plan
}

pub fn a_restarting_agent_takes_only_a_checkpoint() {
    let checkpoint = publication_open(true, AgentStatus::Restarting);
    let running = publication_open(false, AgentStatus::Working);
    let restarting = publication_open(false, AgentStatus::Restarting);
    assert(checkpoint && running && !restarting); // checks conversation_open_rule as log-conversation-open with log_conversation_client::a_restarting_agent_takes_only_a_checkpoint in agent_log_conversation::a_restarting_agent_takes_only_a_checkpoint
}

pub fn the_format_or_an_adoption_selects_the_writer() {
    let segmented = uses_segments(true, false);
    let adopted = uses_segments(false, true);
    let legacy = uses_segments(false, false);
    assert(segmented && adopted && !legacy); // checks conversation_writer_rule as log-conversation-writer with log_conversation_client::the_format_or_an_adoption_selects_the_writer in agent_log_conversation::the_format_or_an_adoption_selects_the_writer
}

pub fn only_a_full_segment_settles_capacity() {
    let fits = capacity_answer(CapacityProbe::Fits);
    let exceeded = capacity_answer(CapacityProbe::Exceeded);
    let failed = capacity_answer(CapacityProbe::Failed);
    assert(fits is Conflict && exceeded is Settle && failed is Failed); // checks conversation_capacity_rule as log-conversation-capacity with log_conversation_client::only_a_full_segment_settles_capacity in agent_log_conversation::only_a_full_segment_settles_capacity
}

pub fn only_a_settlement_or_finished_text_uses_the_reserve() {
    let normal = batch_capacity(false, false);
    let settlement = batch_capacity(true, false);
    let finished = batch_capacity(false, true);
    assert(normal is Normal && settlement is StopOrFailure && finished is StopOrFailure); // checks conversation_reserve_rule as log-conversation-reserve with log_conversation_client::only_a_settlement_or_finished_text_uses_the_reserve in agent_log_conversation::only_a_settlement_or_finished_text_uses_the_reserve
}

pub fn only_added_entries_change_the_mutation() {
    let added = text_was_finished(2, 3);
    let same = text_was_finished(2, 2);
    assert(added && !same); // checks conversation_splice_rule as log-conversation-splice with log_conversation_client::only_added_entries_change_the_mutation in agent_log_conversation::only_added_entries_change_the_mutation
}

pub fn a_checkpoint_needs_the_token_of_its_agent(agent: &str, other: &str)
    requires agent@ != other@,
{
    let unowned = writer_fence(false, None, agent);
    let held = writer_fence(true, Some(agent), agent);
    let foreign = writer_fence(true, Some(other), agent);
    let missing = writer_fence(true, None, agent);
    assert(unowned is Unowned && held is Held && foreign is Conflict && missing is Conflict); // checks conversation_owner_rule as log-conversation-owner with log_conversation_client::a_checkpoint_needs_the_token_of_its_agent in agent_log_conversation::a_checkpoint_needs_the_token_of_its_agent
}

pub fn only_the_same_update_answers_a_replay(update: &str, other: &str)
    requires update@ != other@,
{
    let same = answers_replay(true, Some(update), update);
    let changed = answers_replay(true, Some(other), update);
    let missing = answers_replay(true, None, update);
    let refused = answers_replay(false, Some(update), update);
    assert(same && !changed && !missing && !refused); // checks conversation_replay_rule as log-conversation-replay with log_conversation_client::only_the_same_update_answers_a_replay in agent_log_conversation::only_the_same_update_answers_a_replay
}

pub fn a_segmented_replay_needs_its_receipt() {
    let quiet = replay_proof(&ReplayFacts::<u8> { mutation: false, segmented: None, outcome: None });
    let unread = replay_proof(&ReplayFacts::<u8> { mutation: true, segmented: None, outcome: None });
    let legacy = replay_proof(&ReplayFacts::<u8> { mutation: true, segmented: Some(false), outcome: None });
    let segmented = replay_proof(&ReplayFacts::<u8> { mutation: true, segmented: Some(true), outcome: None });
    let recorded = replay_proof(&ReplayFacts { mutation: true, segmented: Some(true), outcome: Some(&Outcome::Recorded(1u8)) });
    let missing = replay_proof(&ReplayFacts { mutation: true, segmented: Some(true), outcome: Some(&Outcome::<u8>::Unknown) });
    assert(quiet is Proved && unread is Open && legacy is Proved && segmented is Open && recorded is Proved && missing is Unproved); // checks conversation_receipt_rule as log-conversation-receipt with log_conversation_client::a_segmented_replay_needs_its_receipt in agent_log_conversation::a_segmented_replay_needs_its_receipt
}

pub fn a_publication_is_named_by_everything_it_asks_for(revision: u64, last_seq: u64, generation: u64, agent: u8, logs: u16, claim: u32, next: u8, at: &str)
    requires revision != last_seq,
{
    let (key, fields) = publication_request(PublicationRequest { agent: &agent, logs: &logs, claim: &claim, revision, last_seq, generation, appended_at: at, capacity: true, checkpoint: Some(&next) });
    let (_, plain) = publication_request(PublicationRequest { agent: &agent, logs: &logs, claim: &claim, revision, last_seq, generation, appended_at: at, capacity: false, checkpoint: None::<&u8> });
    assert(key.0 == revision && key.1 == last_seq && *fields.0 == agent && *fields.1 == logs && *fields.2 == claim && fields.3 == revision && fields.4 == last_seq && fields.5 == generation && fields.6@ == at@ && fields.7 && fields.8 == Some(&next) && !plain.7 && plain.8 is None); // checks publication_request_rule as publication-request with log_conversation_client::a_publication_is_named_by_everything_it_asks_for in agent_log_conversation::a_publication_is_named_by_its_whole_request
}

pub fn the_installed_writer_port_gets_its_token() {
    let held = writer_fence_port(Some(3u8), 9u16);
    let unowned = writer_fence_port(None::<u8>, 9u16);
    assert(held == Some((3u8, 9u16)) && unowned is None); // checks writer_fence_port_rule with log_conversation_client::the_installed_writer_port_gets_its_token in agent_log_conversation::the_installed_writer_port_gets_its_token
}

pub fn retained_choice_is_first_in_the_output_order() {
    let effects = passed_output_order();
    assert(effects@[0] is ConfirmChoice && effects@[1] is CancelRevisions); // checks passed_output_order_rule with log_conversation_client::retained_choice_is_first_in_the_output_order in agent_log_conversation::retained_choice_is_first_in_the_output_order
}

}
