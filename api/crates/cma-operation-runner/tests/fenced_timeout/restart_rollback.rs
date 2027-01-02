use cma_operation_runner::fenced_timeout::restart_rollback_rules::*;

#[test]
fn rollback_requires_physical_stop_before_terminal_event() {
    let mut facts = RollbackFacts::<u8, u8> {
        fence: None,
        owner_fenced: false,
        current: None,
        confirmed: None,
        lineage_fenced: false,
        stopped: None,
        written: None,
        event_written: false,
    };
    assert_eq!(rollback_step(&facts), RollbackStep::Fence);
    facts.fence = Some(RollbackFence::Stale);
    assert_eq!(rollback_step(&facts), RollbackStep::Stale);
    facts.fence = Some(RollbackFence::Superseded);
    assert_eq!(rollback_step(&facts), RollbackStep::Superseded);
    facts.fence = Some(RollbackFence::Current);
    assert_eq!(rollback_step(&facts), RollbackStep::FenceOwner);
    facts.owner_fenced = true;
    assert_eq!(rollback_step(&facts), RollbackStep::ReadAgent);
    facts.current = Some(false);
    assert_eq!(rollback_step(&facts), RollbackStep::Superseded);
    facts.current = Some(true);
    assert_eq!(rollback_step(&facts), RollbackStep::ConfirmStop);
    facts.confirmed = Some(&1);
    assert_eq!(rollback_step(&facts), RollbackStep::FenceParents);
    facts.lineage_fenced = true;
    assert_eq!(rollback_step(&facts), RollbackStep::Prepare(&1));
    facts.stopped = Some(&2);
    assert_eq!(rollback_step(&facts), RollbackStep::Write(&2));
    facts.written = Some(false);
    assert_eq!(rollback_step(&facts), RollbackStep::Superseded);
    facts.written = Some(true);
    assert_eq!(rollback_step(&facts), RollbackStep::AppendEvent);
    facts.event_written = true;
    assert_eq!(rollback_step(&facts), RollbackStep::Settled(&2));
}

#[test]
fn rollback_resume_cannot_take_a_new_cause() {
    use RollbackCause::*;
    use RollbackPhase::*;
    for (restart, phase, cause, expected) in [
        (
            true,
            Executing,
            Some(Deadline),
            RollbackReservation::Deadline,
        ),
        (
            true,
            Executing,
            Some(EffectRefused),
            RollbackReservation::Live,
        ),
        (true, FencingRollback, None, RollbackReservation::Resume),
        (false, FencingRollback, None, RollbackReservation::Refuse),
        (
            true,
            FencingRollback,
            Some(Deadline),
            RollbackReservation::Refuse,
        ),
        (true, Executing, None, RollbackReservation::Refuse),
        (true, Executing, Some(Other), RollbackReservation::Refuse),
    ] {
        assert_eq!(rollback_reservation(restart, phase, cause), expected);
    }
}
