use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::SandboxStatus};
use cma_sandbox_ops::worker::lifecycle::home_recovery_rules::*;

verus! {
pub fn check_revive_home_authority_rule(generation: u64) {
    let result = revive_home_authority(SandboxStatus::Reviving, "sandbox", "sandbox", 7, 7, generation, false);
    assert(result <==> generation == 7); // checks revive_home_authority_rule with check_revive_home_authority_rule in home_recovery::retained_home_rules_cover_identity_edges
    let active = revive_home_authority(SandboxStatus::Active, "sandbox", "sandbox", 7, 7, 7, false);
    assert(!active);
}

pub fn check_retained_scope_read_rule() {
    let actual = retained_scope_read(true, 7u64, 8u64);
    assert(actual matches RetainedScopeRead::Resume(7)); // checks retained_scope_read_rule with check_retained_scope_read_rule in home_recovery::retained_home_rules_cover_identity_edges
    let other = retained_scope_read(false, 7u64, 8u64);
    assert(other matches RetainedScopeRead::Suspend(8));
}

pub fn check_retained_transition_action_rule() {
    let replay = retained_transition_action(false, Some(41u64));
    assert(replay matches RetainedTransitionAction::Replay(41));
    let resume = retained_transition_action::<u64>(true, None);
    assert(resume is Resume); // checks retained_transition_action_rule with check_retained_transition_action_rule in home_recovery::retained_home_rules_cover_identity_edges
    let suspend = retained_transition_action::<u64>(false, None);
    assert(suspend is Suspend);
}

pub fn check_revive_receiver_eligible_rule(target: &QuiescenceTarget) {
    let result = revive_receiver_eligible(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, target);
    assert(result <==> target is Allocation); // checks revive_receiver_eligible_rule with check_revive_receiver_eligible_rule in home_recovery::retained_home_rules_cover_identity_edges
    let fenced = revive_receiver_eligible(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, target);
    assert(!fenced);
}

pub fn check_revive_receiver_receipt_rule(accepted: &str) {
    let result = revive_receiver_receipt("operation", accepted, Some("boot"), "boot");
    assert(!result); // checks revive_receiver_receipt_rule with check_revive_receiver_receipt_rule in home_recovery::retained_home_rules_cover_identity_edges
    let new = revive_receiver_receipt("operation", accepted, None, "boot");
    assert(new <==> accepted@ == "operation"@);
}

pub fn check_revive_receiver_binding_rule(generation: Option<u64>) {
    let result = revive_receiver_binding("runtime", 7, "boot", "runtime", generation, Some("boot"));
    assert(result <==> generation == Some(7)); // checks revive_receiver_binding_rule with check_revive_receiver_binding_rule in home_recovery::retained_home_rules_cover_identity_edges
    let missing_boot = revive_receiver_binding("runtime", 7, "boot", "runtime", Some(7), None);
    assert(!missing_boot);
}
}
