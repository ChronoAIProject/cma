verus! {

pub open spec fn next_attempt_rule(spent: Attempts, limit: usize, cause: AttemptCause, next: AttemptNext) -> bool {
    &&& cause is Contention && spent.contended + 1 < limit ==> next == (AttemptNext::Run {
        spent: Attempts { contended: (spent.contended + 1) as usize, refreshed: spent.refreshed },
        delay_ms: Some(contention_delay(spent.contended)),
    })
    &&& cause is Members && spent.refreshed < limit ==> next == (AttemptNext::Run {
        spent: Attempts { contended: spent.contended, refreshed: (spent.refreshed + 1) as usize },
        delay_ms: None,
    })
    &&& cause is Contention && spent.contended + 1 >= limit ==> next is Stop
    &&& cause is Members && spent.refreshed >= limit ==> next is Stop
}

pub open spec fn contention_delay(contended: usize) -> u64 {
    if contended == 0 { 10 } else if contended == 1 { 20 } else if contended == 2 { 40 } else { 80 }
}

pub open spec fn checkpoint_fence_order_rule<R>(segmented: Option<R>, after: bool) -> bool {
    after <==> segmented is None
}

pub open spec fn unsegmented_change_rule<R>(recorded: Option<R>, here: bool) -> bool {
    here <==> recorded is None
}

pub open spec fn active_turn_change_rule(stored: Option<u64>, next: Option<u64>, changes: bool) -> bool {
    changes <==> stored != next
}

/// Every event of this change has at most one name.
#[verifier::prophetic]
pub open spec fn one_name<E, F: Fn(&E) -> LifecycleEvent>(events: &[E], named: F) -> bool {
    forall|i: int| 0 <= i < events@.len() ==>
        !(named.ensures((&#[trigger] events@[i],), LifecycleEvent::RecoveryQuiesced) && named.ensures((&events@[i],), LifecycleEvent::Other))
}

/// One of the events ends the source.
#[verifier::prophetic]
pub open spec fn says_ended<E, F: Fn(&E) -> LifecycleEvent>(events: &[E], named: F) -> bool {
    exists|i: int| 0 <= i < events@.len() && named.ensures((&#[trigger] events@[i],), LifecycleEvent::RecoveryQuiesced)
}

#[verifier::prophetic]
pub open spec fn source_ended_rule<E, F: Fn(&E) -> LifecycleEvent>(events: &[E], named: F, ended: bool) -> bool {
    ended <==> says_ended(events, named)
}

#[verifier::prophetic]
pub open spec fn lifecycle_guard_rule<E, F: Fn(&E) -> LifecycleEvent>(
    events: &[E], named: F, operation: bool, transition: bool, guard: LifecycleGuard,
) -> bool {
    &&& says_ended(events, named) && operation ==> guard is Recovery
    &&& says_ended(events, named) != operation ==> guard is Refuse
    &&& !says_ended(events, named) && !operation && transition ==> guard is Claim
    &&& !says_ended(events, named) && !operation && !transition ==> guard is Revision
}

} // verus!
