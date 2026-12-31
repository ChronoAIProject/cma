use cma_runtime::slot_tree_plan::*;

#[test]
fn tree_candidate_contract() {
    let next = tree_candidate(7, None);
    let prior = tree_candidate(7, Some(7));
    let init = tree_candidate(1, None);
    assert!(next && !prior && !init);
}

#[test]
fn tree_member_contract() {
    let direct = tree_member(7, 100, 5, Some((5, None)));
    let child = tree_member(8, 103, 7, Some((7, Some(103))));
    let recycled = tree_member(8, 103, 7, Some((7, Some(104))));
    let foreign = tree_member(8, 103, 7, Some((5, Some(100))));
    assert!(
        direct
            == Some(Member {
                pid: 7,
                started: 100,
                parent: 5,
                parent_started: None
            })
            && child
                == Some(Member {
                    pid: 8,
                    started: 103,
                    parent: 7,
                    parent_started: Some(103)
                })
            && recycled.is_none()
            && foreign.is_none()
    );
}

#[test]
fn tree_complete_contract() {
    let stable = tree_complete(7, 7);
    let grew = tree_complete(7, 8);
    assert!(stable && !grew);
}

#[test]
fn tree_pinned_start_contract() {
    let live = tree_pinned_start(7, Some(7));
    let reused = tree_pinned_start(7, Some(9));
    let gone = tree_pinned_start(7, None);
    assert!(live && !reused && !gone);
}

#[test]
fn tree_parent_contract() {
    let direct = Member {
        pid: 7,
        started: 100,
        parent: 5,
        parent_started: None,
    };
    let indirect = Member {
        pid: 8,
        started: 103,
        parent: 7,
        parent_started: Some(100),
    };
    let kept = tree_parent(&direct, Some(5));
    let child = tree_parent(&indirect, Some(7));
    let foreign = tree_parent(&indirect, Some(5));
    assert!(
        kept == TreeParent::Retain
            && child == TreeParent::Observe(7)
            && foreign == TreeParent::Exclude
    );
}

#[test]
fn tree_parent_confirmed_contract() {
    let live = tree_parent_confirmed::<u64>(Some(7), Ok(Some(7)));
    let foreign = tree_parent_confirmed::<u64>(Some(7), Ok(Some(9)));
    let missing = tree_parent_confirmed(Some(7), Err(9u64));
    assert!(live && !foreign && !missing);
}

#[test]
fn tree_signal_succeeded_contract() {
    let sent = tree_signal_succeeded::<u64>(Ok(true));
    let gone = tree_signal_succeeded::<u64>(Ok(false));
    let refused = tree_signal_succeeded(Err(9u64));
    assert!(sent && !gone && !refused);
}

#[test]
fn tree_signal_count_contract() {
    let sent = tree_signal_count(7, true);
    let gone = tree_signal_count(7, false);
    let over = tree_signal_count(usize::MAX, true);
    assert!(sent == Some(8usize) && gone == Some(7usize) && over.is_none());
}

#[test]
fn tree_grace_signals_contract() {
    let graceful = tree_grace_signals(true, 18, 15);
    let force = tree_grace_signals(false, 18, 15);
    assert!(graceful == Some([18, 15]) && force.is_none());
}

#[test]
fn tree_grace_step_contract() {
    let empty = tree_grace_step(true, Some(Some(7u64)));
    let next = tree_grace_step::<u64>(false, None);
    let timed_out = tree_grace_step::<u64>(false, Some(None));
    let pause = tree_grace_step(false, Some(Some(7u64)));
    assert!(
        empty == TreeClose::Exited(0)
            && next == TreeClose::CheckDeadline
            && timed_out == TreeClose::Escalate
            && pause == TreeClose::Pause(7u64)
    );
}

#[test]
fn tree_grace_pause_contract() {
    let limit = tree_grace_pause(0, 0);
    let remains = tree_grace_pause(0, 1);
    assert!(limit.is_none() && remains == Some((0u64, 1u32)));
}

#[test]
fn tree_kill_signal_contract() {
    let signal = tree_kill_signal(9);
    assert!(signal == [9]);
}

#[test]
fn tree_kill_step_contract() {
    let empty = tree_kill_step(true, None, 7u64);
    let expired = tree_kill_step(false, Some(Some((0, 0))), 7u64);
    let pause = tree_kill_step(false, Some(Some((0, 1))), 7u64);
    let next = tree_kill_step(false, None, 7u64);
    assert!(
        empty == TreeClose::Exited(0)
            && expired == TreeClose::Exited(70)
            && pause == TreeClose::Pause(7u64)
            && next == TreeClose::CheckDeadline
    );
}

#[test]
fn tree_pin_if_current_contract() {
    let owned = tree_pin_if_current(7u64, 9, Some(9));
    let foreign = tree_pin_if_current(7u64, 9, Some(10));
    assert!(owned == Some(7u64) && foreign.is_none());
}

#[test]
fn tree_grace_wake_contract() {
    let interrupted = tree_grace_wake(true);
    let idle = tree_grace_wake(false);
    assert!(interrupted == TreeGraceWake::Escalate && idle == TreeGraceWake::Continue);
}
