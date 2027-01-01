verus! {

pub open spec fn lineage_text_rule(stored: Option<&str>, text: &str, result: bool) -> bool {
    result <==> stored is Some && stored->0@ == text@
}

pub open spec fn lineage_number_rule(stored: Option<i64>, number: u64, result: bool) -> bool {
    result <==> stored is Some && stored->0 == number
}

pub open spec fn deleted_row_rule(
    status: AgentStatus, deleted: Option<u64>, row: &StoredSubject<'_>, agent: &ControlSubject<'_>, result: bool,
) -> bool {
    result <==> {
        &&& status is Deleted && deleted is Some
        &&& lineage_text_rule(row.agent, agent.agent, true)
        &&& lineage_text_rule(row.owner, agent.owner, true)
        &&& lineage_text_rule(row.sandbox, agent.sandbox, true)
        &&& lineage_text_rule(row.workspace, agent.workspace, true)
        &&& lineage_text_rule(row.worktree, agent.worktree, true)
    }
}

pub open spec fn delete_operation_rule(
    lease: &LeaseObservation<'_>, settled: &SettledOperation<'_>, stored_revision: Option<i64>, revision: u64, result: bool,
) -> bool {
    result <==> {
        &&& lease.kind is DeleteAgent && lease.phase is Executing
        &&& lease.id@.len() > 0
        &&& 0 < lease.origin <= lease.fence
        &&& lineage_number_rule(stored_revision, revision, true)
        &&& lineage_text_rule(settled.operation, lease.id, true)
        &&& lineage_number_rule(settled.fence, lease.fence, true)
        &&& lineage_number_rule(settled.generation, revision, true)
    }
}

#[verifier::prophetic]
pub open spec fn finality_proved_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    shape: FinalityShape, unopened: F, purged: G, result: bool,
) -> bool {
    match shape {
        FinalityShape::Undispatched => unopened.ensures((), result),
        FinalityShape::Provider => purged.ensures((), result),
        FinalityShape::Offline => result,
        FinalityShape::Refused => !result,
    }
}

pub open spec fn purge_reply_rule(reply: Option<&PurgeReply<'_>>, fence: u64, agent: &str, key: &str, result: bool) -> bool {
    result <==> {
        &&& reply is Some
        &&& reply->0.fence == fence
        &&& reply->0.slot@ == agent@
        &&& reply->0.operation@ == key@
    }
}

#[verifier::prophetic]
pub open spec fn no_witness_rule<F: Fn(&'static str) -> bool>(names: &[&'static str], stored: F, result: bool) -> bool {
    if result {
        forall |i: int| 0 <= i < names.len() ==> stored.ensures((#[trigger] names@[i],), false)
    } else {
        exists |i: int| 0 <= i < names.len() && stored.ensures((#[trigger] names@[i],), true)
    }
}

pub open spec fn effect_journal_rule<O>(journal: &EffectJournal<'_, O>, result: bool) -> bool {
    result <==> {
        &&& journal.original_open is None && journal.recoveries == 0
        &&& journal.cleanup_not_before is None && journal.restart_order is None
        &&& journal.receipts == Some(0usize) && journal.debts == Some(0usize)
    }
}

#[verifier::prophetic]
pub open spec fn lineage_effect_rule<O, F: Fn(&'static str) -> bool>(
    journal: &EffectJournal<'_, O>, names: &[&'static str], stored: F, result: bool,
) -> bool {
    if result {
        effect_journal_rule(journal, true) && no_witness_rule(names, stored, true)
    } else {
        effect_journal_rule(journal, false) || no_witness_rule(names, stored, false)
    }
}

#[verifier::prophetic]
pub open spec fn lineage_both_rule<F: FnOnce() -> bool>(first: bool, second: F, result: bool) -> bool {
    if first {
        second.ensures((), result)
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn lineage_delete_rule<S: FnOnce() -> FinalityShape, F: FnOnce() -> bool, G: FnOnce() -> bool>(
    operation: &DeleteOperation<'_>, revision: u64, shape: S, unopened: F, purged: G, result: bool,
) -> bool {
    if delete_operation_rule(&operation.lease, &operation.settled, operation.revision, revision, true) {
        exists |found: FinalityShape| #[trigger] shape.ensures((), found) && finality_proved_rule(found, unopened, purged, result)
    } else {
        !result
    }
}

pub open spec fn target_refusal_rule(
    agent: &ControlSubject<'_>, counters: (u64, u64), target: &ControlSubject<'_>, result: Option<TargetRefusal>,
) -> bool {
    let lineage = agent.worktree@ == target.worktree@ && agent.workspace@ == target.workspace@ && agent.sandbox@ == target.sandbox@;
    match result {
        Some(TargetRefusal::Identity) => agent.agent@ != target.agent@,
        Some(TargetRefusal::Owner) => agent.agent@ == target.agent@ && agent.owner@ != target.owner@,
        Some(TargetRefusal::Counters) => agent.agent@ == target.agent@ && agent.owner@ == target.owner@
            && (counters.0 == 0 || counters.1 == 0),
        Some(TargetRefusal::Lineage) => agent.agent@ == target.agent@ && agent.owner@ == target.owner@
            && counters.0 > 0 && counters.1 > 0 && !lineage,
        None => agent.agent@ == target.agent@ && agent.owner@ == target.owner@ && counters.0 > 0 && counters.1 > 0 && lineage,
    }
}

pub open spec fn parent_lineage_rule(agent: &ControlSubject<'_>, parents: &ParentRows<'_>, result: bool) -> bool {
    let tree = parents.worktree;
    result <==> {
        &&& (tree.id@, tree.workspace@, tree.sandbox@, tree.owner@) == (agent.worktree@, agent.workspace@, agent.sandbox@, agent.owner@)
        &&& lineage_text_rule(tree.agent, agent.agent, true)
        &&& (parents.workspace.0@, parents.workspace.1@, parents.workspace.2@) == (agent.workspace@, agent.sandbox@, agent.owner@)
        &&& (parents.sandbox.0@, parents.sandbox.1@) == (agent.sandbox@, agent.owner@)
    }
}

pub open spec fn startup_settled(reservation: &StartupReservation<'_>, previous: u64, settled: Option<&SettledOperation<'_>>) -> bool {
    &&& settled is Some && reservation.operation is Some
    &&& lineage_text_rule(settled->0.operation, reservation.operation->0, true)
    &&& lineage_number_rule(settled->0.fence, previous, true)
}

pub open spec fn startup_authority_rule(
    reservation: Option<&StartupReservation<'_>>, previous: u64, settled: Option<&SettledOperation<'_>>, result: StartupAuthority,
) -> bool {
    match reservation {
        None => result is Absent,
        Some(reservation) => {
            if previous > i64::MAX {
                result is OutOfRange
            } else if !lineage_number_rule(reservation.write_fence, previous, true) {
                result is Absent
            } else if startup_settled(reservation, previous, settled) && reservation.authority is Some && reservation.authority->0 >= 0 {
                result matches StartupAuthority::Held(fence) && fence == reservation.authority->0
            } else {
                result is Conflict
            }
        },
    }
}

pub open spec fn running_stop_rule(lease: Option<&LeaseObservation<'_>>, operation: &str, result: bool) -> bool {
    result <==> lease is Some && lease->0.kind is StopAgent && lease->0.id@ == operation@
}

} // verus!
