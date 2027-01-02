verus! {

pub open spec fn rollback_guard_fields_rule(guard: RollbackGuard, fields: GuardFields) -> bool {
    &&& fields.expiry@ == "$op_lease.lease_until_ms"@
    &&& fields.deadline@ == "$op_lease.deadline_at_ms"@
    &&& fields.clock@ == "$$NOW"@
    &&& fields.conversion@ == "$toLong"@
    &&& fields.live@ == "$gt"@
    &&& (fields.deadline_alternative is Some <==> guard is Deadline)
    &&& (fields.deadline_alternative matches Some(op) ==> op@ == "$gte"@)
    &&& (fields.cutoff is Some <==> guard is Deadline)
    &&& (fields.cutoff matches Some((op, calculation, headroom)) ==>
        op@ == "$lte"@ && calculation@ == "$subtract"@ && headroom == 4_000)
}

pub open spec fn rollback_reservation_update_rule(
    initial: bool, expiry: i64, server: Option<i64>, plan: ReservationUpdate,
) -> bool {
    &&& (plan is ReadClock <==> initial && server is None)
    &&& (plan matches ReservationUpdate::Write { phase, until, extend } ==> {
        &&& phase@ == "fencing_rollback"@
        &&& extend == initial
        &&& (!initial ==> until == expiry)
        &&& (initial && server is Some ==> {
            &&& until >= expiry
            &&& until as int >= server->Some_0 as int + 5_000 || until == i64::MAX
            &&& until == expiry || until as int == server->Some_0 as int + 5_000
                || until == i64::MAX && server->Some_0 as int + 5_000 > i64::MAX as int
        })
    })
}

pub open spec fn rollback_stopped_row_rule(
    revision: u64, authority: u64, at: &str, row: Option<StoppedRow<'_>>,
) -> bool {
    &&& (row is None <==> revision == u64::MAX)
    &&& (row matches Some(stopped) ==> {
        &&& stopped.status@ == "stopped"@
        &&& stopped.reason@ == "owner"@
        &&& stopped.requested is None
        &&& stopped.stopped_at@ == at@ && stopped.updated_at@ == at@
        &&& stopped.authority == authority
        &&& stopped.revision as int == revision as int + 1
        &&& stopped.clear_debt
        &&& stopped.unset@[0]@ == "control_restart_active_v1"@
        &&& stopped.unset@[1]@ == "control_restart_dispatch_v1"@
        &&& stopped.unset@[2]@ == "agent_restart_dispatch"@
        &&& stopped.unset@[3]@ == "restart_rollback_reservation"@
        &&& stopped.unset@[4]@ == "control_restart_stream_v1"@
        &&& stopped.unset@[5]@ == "control_restart_relay_predecessor"@
    })
}

pub open spec fn rollback_check_rule(
    reserved: bool, acceptance: Option<Result<(), bool>>, source: Option<bool>,
    stopped: Option<bool>, step: RollbackCheck,
) -> bool {
    let accepted = reserved && (acceptance matches Some(Ok(_)));
    let eligible = accepted && (source matches Some(answer) && answer);
    &&& (step is ReadAcceptance <==> reserved && acceptance is None)
    &&& (step is Corrupt <==> reserved && (acceptance matches Some(Err(corrupt)) && corrupt))
    &&& (step is Conflict <==> !reserved || reserved && (acceptance matches Some(Err(corrupt)) && !corrupt)
        || accepted && (source matches Some(answer) && !answer) || eligible && (stopped matches Some(answer) && !answer))
    &&& (step is CheckSource <==> accepted && source is None)
    &&& (step is CheckStop <==> eligible && stopped is None)
    &&& (step is Confirmed <==> eligible && (stopped matches Some(answer) && answer))
}

pub open spec fn rollback_read_rule<T>(
    agent: &str, authority: i64, operation: &T, finality: &T, found: Option<bool>, step: RollbackRead<'_, T>,
) -> bool {
    &&& (step is Read <==> found is None)
    &&& (step is Unconfirmed <==> (found matches Some(answer) && !answer))
    &&& (step is Applied <==> (found matches Some(answer) && answer))
    &&& (step matches RollbackRead::Read { agent: id, fence, status, operation: settled, finality: receipt } ==>
        id@ == agent@ && fence == authority && status@ == "stopped"@
        && settled == operation && receipt == finality)
}

#[verifier::prophetic]
pub open spec fn rollback_reservation_comparison<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    reservation: &'a T, observed: Option<Option<&'a T>>, same: F,
) -> bool {
    observed matches Some(Some(stored)) ==> {
        &&& same.requires((stored, reservation))
        &&& forall |left: bool, right: bool| #[trigger] same.ensures((stored, reservation), left)
            && #[trigger] same.ensures((stored, reservation), right) ==> left == right
    }
}

#[verifier::prophetic]
pub open spec fn rollback_reservation_read_rule<'a, T, L, F: FnOnce(&'a T, &'a T) -> bool>(
    agent: &'a str, fence: i64, operation: &'a str, reservation: &'a T,
    observed: Option<Option<&'a T>>, same: F, lease: Option<&'a L>,
    step: ReservationRead<'_, T, L>,
) -> bool {
    match observed {
        None => step matches ReservationRead::Read {
            agent: id, fence: writer, operation: op, phase, reservation: value,
        } && id@ == agent@ && writer == fence && op@ == operation@
            && phase@ == "fencing_rollback"@ && value == reservation,
        Some(None) => step is Unconfirmed,
        Some(Some(stored)) => (
            exists |matched: bool| #[trigger] same.ensures((stored, reservation), matched)
                && step == if !matched { ReservationRead::Unconfirmed } else {
                    match lease {
                        None => ReservationRead::DecodeLease,
                        Some(held) => ReservationRead::Applied(held),
                    }
                }
        ),
    }
}

pub open spec fn rollback_evidence_rule(
    expected: RollbackIdentity<'_>, observed: RollbackEvidence<'_>, valid: bool,
) -> bool {
    let coordinates =
        observed.active_operation@ == expected.operation@
        && (observed.reserved_operation matches Some(op) && op@ == expected.operation@)
        && (observed.reserved_effect matches Some(key) && key@ == expected.effect@)
        && observed.reserved_writer == Some(expected.signed_writer)
        && observed.reserved_authority == Some(expected.signed_authority)
        && observed.live == 0
        && observed.slot@ == expected.agent@ && observed.effect@ == expected.effect@
        && observed.original == expected.original
        && (observed.workspace matches Some(id) && id@ == expected.workspace@)
        && observed.runtime.sandbox@ == expected.runtime.sandbox@
        && observed.runtime.generation == expected.runtime.generation
        && observed.runtime.boot@ == expected.runtime.boot@
        && observed.runtime.home@ == expected.runtime.home@
        && observed.retained_runtime && observed.worktree == expected.worktree
        && (observed.conversation matches Some(id) && id@ == expected.conversation@);
    valid <==> coordinates && observed.authority > expected.writer
}

}
