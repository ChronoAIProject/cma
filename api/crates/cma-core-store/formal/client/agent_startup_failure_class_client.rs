use cma_core_store::agent_log_segments::startup_failure::projection::classification::rules::*;
use cma_operation_runner::fenced_timeout::RollbackCause;
use vstd::prelude::*;

verus! {

pub fn a_skill_refusal_explains_only_a_refused_start() {
    let kept = failure_of(RollbackCause::EffectRefused, Some(7u8));
    let late = failure_of(RollbackCause::Deadline, None::<u8>);
    let mixed = failure_of(RollbackCause::Deadline, Some(7u8));
    let expired = failure_of(RollbackCause::CreateCredentialExpiry, None::<u8>);
    proof { reveal_strlit("agent_startup_deadline"); reveal_strlit("agent_startup_refused"); }
    let ghost named = late matches Ok(StartupFailure::Named(class, _)) && class@ != "agent_startup_refused"@;
    assert(kept == Ok::<_, &'static str>(StartupFailure::Skill(7u8)) && mixed is Err && expired is Err && named); // checks startup_failure_rule with agent_startup_failure_class_client::a_skill_refusal_explains_only_a_refused_start in agent_startup_failure_class::a_cause_and_a_skill_refusal_name_one_failure
}

pub fn only_an_overtaken_settlement_may_be_tried_again() {
    let stale = settlement_overtaken(CommandRefusal::StaleClaim);
    let conflict = settlement_overtaken(CommandRefusal::Conflict);
    let other = settlement_overtaken(CommandRefusal::Other);
    assert(stale && conflict && !other); // checks startup_settlement_rule with agent_startup_failure_class_client::only_an_overtaken_settlement_may_be_tried_again in agent_startup_failure_class::only_an_overtaken_settlement_is_a_conflict
}

}
