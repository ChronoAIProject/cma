use cma_core_store::operation_rules::startup_failure_rules::*;

#[test]
fn startup_failure_proof_follows_the_actual_rollback_source() {
    use TerminalProofSource as Source;
    use TerminalProofWrite as Write;
    for (source, purge, checkout, write) in [
        (Source::Purged, Some(true), None, Write::GuardPurge),
        (Source::Purged, Some(false), None, Write::Refuse),
        (Source::Purged, None, Some(true), Write::Refuse),
        (Source::Purged, Some(true), Some(false), Write::Refuse),
        (
            Source::CheckoutObservedOnPurge("marker"),
            Some(true),
            None,
            Write::GuardPurgeAndKeepCheckout("marker"),
        ),
        (
            Source::CheckoutObservedOnPurge("marker"),
            None,
            Some(true),
            Write::Refuse,
        ),
        (
            Source::RetainedCheckout("marker"),
            None,
            Some(true),
            Write::GuardRetainedCheckout("marker"),
        ),
        (
            Source::RetainedCheckout("marker"),
            Some(false),
            Some(true),
            Write::Refuse,
        ),
        (
            Source::RetainedCheckout("marker"),
            None,
            Some(false),
            Write::Refuse,
        ),
        (
            Source::RetainedCheckout("marker"),
            None,
            None,
            Write::Refuse,
        ),
    ] {
        assert_eq!(startup_terminal_proof_write(source, purge, checkout), write);
    }
}

#[test]
fn startup_failure_keeps_the_fence_and_event_order() {
    use FailureAuthority::{Current, StaleFence, Superseded};
    use StartupFailureStep as Step;
    let row = 10u16;
    let bound = 20u16;
    let agent = 30u16;
    let projection = 40u16;
    let event = "failed once";
    let mut facts = StartupFailure {
        scope_current: false,
        fence: None,
        row: None,
        proof: None,
        agent: None,
        parents_pinned: None,
        command_checked: false,
        projection: None,
        guarded: None,
        agent_written: false,
        worktree_written: false,
        event: None,
        command_settled: false,
        ended: None,
    };
    assert_eq!(startup_failure_step(&facts), Step::Answer(Superseded));
    facts.scope_current = true;
    assert_eq!(startup_failure_step(&facts), Step::CheckFence);
    facts.fence = Some(StaleFence);
    assert_eq!(startup_failure_step(&facts), Step::Answer(StaleFence));
    facts.fence = Some(Current);
    assert_eq!(startup_failure_step(&facts), Step::ReadRow);
    facts.row = Some(Some(&row));
    assert_eq!(startup_failure_step(&facts), Step::BindProof(&row));
    facts.proof = Some(None);
    assert_eq!(startup_failure_step(&facts), Step::Answer(Superseded));
    facts.proof = Some(Some(&bound));
    assert_eq!(startup_failure_step(&facts), Step::CheckAgent(&bound));
    facts.agent = Some(Some(&agent));
    assert_eq!(startup_failure_step(&facts), Step::PinParents(&agent));
    facts.parents_pinned = Some(true);
    assert_eq!(startup_failure_step(&facts), Step::CheckCommand(&agent));
    facts.command_checked = true;
    assert_eq!(startup_failure_step(&facts), Step::BuildProjection(&agent));
    facts.projection = Some(&projection);
    assert_eq!(startup_failure_step(&facts), Step::GuardWrite(&projection));
    facts.guarded = Some(Superseded);
    assert_eq!(startup_failure_step(&facts), Step::Answer(Superseded));
    facts.guarded = Some(Current);
    assert_eq!(startup_failure_step(&facts), Step::WriteAgent(&projection));
    facts.agent_written = true;
    assert_eq!(
        startup_failure_step(&facts),
        Step::WriteWorktree(&projection)
    );
    facts.worktree_written = true;
    assert_eq!(startup_failure_step(&facts), Step::AppendEvent(&projection));
    facts.event = Some(&event);
    assert_eq!(
        startup_failure_step(&facts),
        Step::SettleCommand(&projection)
    );
    facts.command_settled = true;
    assert_eq!(
        startup_failure_step(&facts),
        Step::EndLease(&projection, &event)
    );
    facts.ended = Some(Current);
    assert_eq!(startup_failure_step(&facts), Step::Answer(Current));
}
