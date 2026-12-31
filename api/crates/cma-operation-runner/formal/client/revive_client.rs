use cma_operation_runner::fenced_timeout::revive_rules::forward_publication;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_forward_publication(before: SandboxStatus, after: SandboxStatus) {
    let selected = forward_publication(before, after);
    let pause = forward_publication(SandboxStatus::Pausing, SandboxStatus::Paused);
    let revive = forward_publication(SandboxStatus::Reviving, SandboxStatus::Active);
    let pause_rollback = forward_publication(SandboxStatus::Pausing, SandboxStatus::Active);
    let revive_rollback = forward_publication(SandboxStatus::Reviving, SandboxStatus::Paused);
    let retry = forward_publication(SandboxStatus::Reviving, SandboxStatus::Reviving);
    assert(((selected matches Some(step) && step is Pause) == (before is Pausing && after is Paused)) && ((selected matches Some(step) && step is Revive) == (before is Reviving && after is Active)) && (pause matches Some(step) && step is Pause) && (revive matches Some(step) && step is Revive) && pause_rollback is None && revive_rollback is None && retry is None); // checks forward_publication_result with revive_client::check_forward_publication in fenced_timeout::retained_revive::only_pause_and_revive_completions_need_forward_write_custody
}

}
