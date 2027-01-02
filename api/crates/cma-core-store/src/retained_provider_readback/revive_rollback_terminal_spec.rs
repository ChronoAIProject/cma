verus! {

pub open spec fn revive_rollback_cause_matches(
    expected: ReviveRollbackEvidence<'_>, observed: Option<ReviveRollbackEvidence<'_>>,
) -> bool {
    expected.cause matches Some(cause)
        && observed matches Some(row)
        && row.cause matches Some(stored)
        && cause@ == stored@
}

pub open spec fn revive_rollback_proof_matches(
    expected: ReviveRollbackEvidence<'_>, observed: Option<ReviveRollbackEvidence<'_>>,
) -> bool {
    expected.proof_sha256 matches Some(proof)
        && observed matches Some(row)
        && row.proof_sha256 matches Some(stored)
        && proof@ == stored@
}

pub open spec fn revive_rollback_replay_result(
    expected: ReviveRollbackEvidence<'_>, observed: Option<ReviveRollbackEvidence<'_>>,
    outcome: Confirmed<()>,
) -> bool {
    let exact = revive_rollback_cause_matches(expected, observed)
        && revive_rollback_proof_matches(expected, observed);
    outcome == if exact { Confirmed::Replayed(()) } else { Confirmed::Superseded }
}

}

verus! {

pub open spec fn revive_rollback_start_result(
    resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase, start: bool,
) -> bool {
    start <==> resource is Sandbox && kind is ReviveSandbox && phase is FencingRollback
}

pub open spec fn revive_rollback_action_result<T>(
    observed: ReviveRollbackObservation<T>, action: ReviveRollbackAction<T>,
) -> bool {
    use ReviveRollbackAction as Action;
    use ReviveRollbackObservation as Seen;

    match observed {
        Seen::Fence(fence) => action == match fence {
            ReviveRollbackFence::Current => Action::ReadCurrent,
            ReviveRollbackFence::Stale => Action::Return(Confirmed::StaleFence),
            ReviveRollbackFence::Superseded => Action::Return(Confirmed::Superseded),
        },
        Seen::Phase(row) => match row {
            Some(row) => action == Action::Current(row),
            None => action is ReadReplay,
        },
        Seen::RestorePin(pinned) =>
            action == if pinned { Action::Return(Confirmed::Superseded) } else { Action::Prepare },
        Seen::Renewal(admitted) => match admitted {
            Some(generation) => action == Action::ReadIssuance(generation),
            None => action is ReadUnpausedAgent,
        },
        Seen::UnpausedAgent(row) =>
            action == if row is Some { Action::Conflict } else { Action::ReadPausedRoster },
    }
}

pub open spec fn revive_rollback_revocation_result(
    generation: u64, issuance: ReviveIssuanceDisposition, target: Option<(u64, ReviveRollbackRevocation)>,
) -> bool {
    match issuance {
        ReviveIssuanceDisposition::NoDispatch => target is None,
        ReviveIssuanceDisposition::Accepted { provider_identity, provider_key_id } =>
            target == Some((generation, ReviveRollbackRevocation::Key {
                provider_identity, provider_key_id,
            })),
        ReviveIssuanceDisposition::Unknown { mint_op_id, provider_identity, request_digest } =>
            target == Some((generation, ReviveRollbackRevocation::Mint {
                mint_op_id, provider_identity, request_digest,
            })),
    }
}

pub open spec fn revive_rollback_first_agent<D>(target: Option<D>) -> int {
    if target is Some { 2 } else { 1 }
}

pub open spec fn revive_rollback_companion_prefix<'a, D, A, E>(
    target: Option<D>, agents: &'a [A], plan: Seq<ReviveRollbackCompanion<'a, D, A, E>>, count: int,
) -> bool {
    let first = revive_rollback_first_agent(target);
    &&& (target matches Some(debt) ==> plan[0] == ReviveRollbackCompanion::Revoke(debt))
    &&& plan[first - 1] is SettleTrigger
    &&& forall |position: int| first <= position < first + count ==>
        #[trigger] plan[position] == ReviveRollbackCompanion::SettleAgent(&agents@[position - first])
}

pub open spec fn revive_rollback_companions_result<'a, D, A, E>(
    outcome: Confirmed<()>, target: Option<D>, agents: &'a [A], event: E,
    plan: Result<Vec<ReviveRollbackCompanion<'a, D, A, E>>, Confirmed<()>>,
) -> bool {
    if outcome is Applied {
        let usage = revive_rollback_first_agent(target) + agents.len() as int;
        plan matches Ok(steps)
            && steps@.len() == usage + 2
            && revive_rollback_companion_prefix(target, agents, steps@, agents.len() as int)
            && steps@[usage] is RecordUsage
            && steps@[usage + 1] == ReviveRollbackCompanion::AppendEvent(event)
    } else {
        plan == Err(outcome)
    }
}

}
