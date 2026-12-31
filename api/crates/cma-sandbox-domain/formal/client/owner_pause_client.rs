use cma_sandbox_domain::owner_pause::{credit_pause_cause, revive_may_write, OwnerPauseCause};
use cma_sandbox_domain::{status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn check_credit_pause_cause() {
    let missing = credit_pause_cause("person", "service", 1, None);
    let zero = credit_pause_cause("person", "service", 1, Some(0));
    let later = credit_pause_cause("person", "service", 1, Some(2));
    let exact = credit_pause_cause("person", "service", 1, Some(1));
    let same_episode = credit_pause_cause("person", "service", 9, Some(1));
    assert(missing.is_none() && zero.is_none() && later.is_none() && exact.is_some() && same_episode.is_some());
    let OwnerPauseCause::CreditStop(first) = exact.unwrap();
    let OwnerPauseCause::CreditStop(later) = same_episode.unwrap();
    let first = first.key();
    let later = later.key();
    assert(first.2 == 1 && later.2 == 1); // checks credit_pause_cause_rule with owner_pause_client::check_credit_pause_cause in owner_pause::credit_pause_cause_keeps_the_exact_episode
}

fn check_credit_pause_key() {
    let cause = credit_pause_cause("a", "b", 9, Some(5));
    let OwnerPauseCause::CreditStop(episode) = cause.unwrap();
    let key = episode.key();
    assert(key.0@ == "a"@ && key.1@ == "b"@ && key.2 == 5); // checks credit_pause_key_rule with owner_pause_client::check_credit_pause_key in owner_pause::credit_pause_cause_keeps_the_exact_episode
}

fn check_revive_credit_preflight(status: SandboxStatus, phase: Option<OpExecPhase>, runtime: bool, pending: bool) {
    let observed = revive_may_write(status, phase, runtime, pending);
    let active = revive_may_write(SandboxStatus::Active, Some(OpExecPhase::Executing), true, true);
    let paused = revive_may_write(SandboxStatus::Paused, None, false, false);
    let pausing = revive_may_write(SandboxStatus::Pausing, Some(OpExecPhase::Executing), true, false);
    let rollback = revive_may_write(SandboxStatus::Pausing, Some(OpExecPhase::FencingRollback), true, false);
    let pending_pause = revive_may_write(SandboxStatus::Reviving, Some(OpExecPhase::Executing), false, true);
    let replay = revive_may_write(SandboxStatus::Reviving, Some(OpExecPhase::Executing), false, false);
    let expected = if matches!(status, SandboxStatus::Paused) {
        true
    } else if matches!(status, SandboxStatus::Pausing) {
        runtime && matches!(phase, Some(OpExecPhase::Executing))
    } else if matches!(status, SandboxStatus::Reviving) {
        pending && phase.is_some()
    } else {
        false
    };
    assert(observed == expected && !active && paused && pausing && !rollback && pending_pause && !replay); // checks revive_may_write_rule with owner_pause_client::check_revive_credit_preflight in owner_pause::revive_preflight_keeps_read_only_replay_outside_the_gate
}

}
