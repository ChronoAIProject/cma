use cma_core_store::{agent_log_segments::writer_plan::capacity::AppendCapacity, agent_worker_capacity::rules::CapacityLog, agent_worker_transaction::publication_write::rules::*};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn a_staged_log_is_adopted() {
    let adopted = published_log(Some(3u8), true);
    let first = published_log(Some(4u8), false);
    let segmented = published_log(None::<u8>, true);
    let legacy = published_log(None::<u8>, false);
    assert(adopted == PublishedLog::Adopted(3u8) && first == PublishedLog::Adopted(4u8) && segmented is Segmented && legacy is Legacy); // checks published_log_rule with publication_write_client::a_staged_log_is_adopted in publication_write::a_staged_log_is_adopted
}

fn only_the_first_entry_interrupts_a_turn() {
    let interrupts = interrupted_turn(Some(CapacityLog::TurnInterrupted));
    let other = interrupted_turn(Some(CapacityLog::Other));
    let deleted = interrupted_turn(Some(CapacityLog::Deleted));
    let none = interrupted_turn(None);
    assert(interrupts && !other && !deleted && !none); // checks interrupted_turn_rule with publication_write_client::only_the_first_entry_interrupts_a_turn in publication_write::only_the_first_entry_interrupts_a_turn
}

fn a_write_needs_its_live_lease() {
    let effect_free = live_lease(false, AgentStatus::Restarting, true);
    let restart = live_lease(true, AgentStatus::Restarting, false);
    let interrupted = live_lease(true, AgentStatus::Working, false);
    let ordinary = live_lease(false, AgentStatus::Ready, false);
    assert(effect_free == Some(LiveLease::Work) && restart == Some(LiveLease::Restart) && interrupted == Some(LiveLease::Work) && ordinary is None); // checks write_lease_rule with publication_write_client::a_write_needs_its_live_lease in publication_write::a_write_needs_its_live_lease
}

fn a_full_log_gives_a_stop_the_delete_reserve() {
    let uses = uses_delete_reserve(true, true);
    let refused = uses_delete_reserve(true, false);
    let free = uses_delete_reserve(false, true);
    assert(uses && !refused && !free); // checks delete_reserve_rule with publication_write_client::a_full_log_gives_a_stop_the_delete_reserve in publication_write::a_full_log_gives_a_stop_the_delete_reserve
}

fn a_failed_startup_uses_the_stop_reserve() {
    let failed = startup_space(AgentStatus::Failed);
    let ready = startup_space(AgentStatus::Ready);
    let stopped = startup_space(AgentStatus::Stopped);
    assert(failed is StopOrFailure && ready is Normal && stopped is Normal); // checks startup_space_rule with publication_write_client::a_failed_startup_uses_the_stop_reserve in startup_write::a_failed_startup_uses_the_stop_reserve
}

}
