use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use retained_attachment_producer::reopen_rules::{native_reopen_choices, reopen_action};
use vstd::prelude::*;

verus! {
fn check_reopen_action() {
    proof {
        reveal_strlit("revive.restore_reopen_batch");
        reveal_strlit("update.target.restore_reopen_batch");
        reveal_strlit("update.rollback.restore_reopen_batch");
    }
    let revive = reopen_action(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, Some((4, 4)));
    let target = reopen_action(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, Some((4, 4)));
    let rollback = reopen_action(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, Some((4, 4)));
    let planned = reopen_action(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, None);
    let stale = reopen_action(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, Some((4, 3)));
    let revive_rollback = reopen_action(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, Some((4, 4)));
    let pause = reopen_action(MajorOpKind::PauseSandbox, OpExecPhase::Executing, Some((4, 4)));
    assert(revive is Some && revive->Some_0@ == "revive.restore_reopen_batch"@ && target is Some && target->Some_0@ == "update.target.restore_reopen_batch"@ && rollback is Some && rollback->Some_0@ == "update.rollback.restore_reopen_batch"@ && planned is Some && planned->Some_0@ == "update.rollback.restore_reopen_batch"@ && stale is None && revive_rollback is None && pause is None); // checks reopen_action_rule with check_reopen_action in sandbox::agent_worker_tests::lifecycle_connection_tests::native_revive_applies_saved_choices_on_first_attach
}

fn check_native_reopen_choice(expected: &str, different: &str, fence: u64) {
    let candidate = Some((fence, expected));
    let usable = native_reopen_choices(candidate, expected, fence, None, None);
    let foreign = native_reopen_choices(candidate, different, fence, None, None);
    let absent = native_reopen_choices(None, expected, fence, None, None);
    let stale = native_reopen_choices(Some((4u64, expected)), expected, 3, None, None);
    let applied = native_reopen_choices(candidate, expected, fence, Some(0), None);
    let busy = native_reopen_choices(candidate, expected, fence, None, Some(0));
    assert(usable && foreign == (different@ == expected@) && !absent && !stale && !applied && !busy); // checks native_reopen_choice_rule with check_native_reopen_choice in sandbox::agent_worker_tests::lifecycle_connection_tests::native_revive_rejoin_uses_the_existing_attachment_choices
}
}
