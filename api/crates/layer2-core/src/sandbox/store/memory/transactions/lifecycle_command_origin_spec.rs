vstd::prelude::verus! {

use cma_sandbox_domain::lease::lease_facts;

pub open spec fn parked_command_origin(origin: LifecycleCommandOrigin<'_>) -> (Seq<char>, Seq<char>, u64, u8) {
    (origin.sandbox@, origin.operation@, origin.fence, origin.kind as u8)
}

pub open spec fn trigger_lease_fields(lease: TriggerLease<'_>) -> (Seq<char>, Seq<char>, Seq<char>, u64, Seq<char>) {
    (lease.agent@, lease.command@, lease.holder@, lease.fence, lease.until@)
}

pub open spec fn matching_trigger_claim(held: TriggerLease<'_>, stored: Option<TriggerLease<'_>>) -> bool {
    match stored {
        Some(stored) => trigger_lease_fields(held) == trigger_lease_fields(stored),
        None => false,
    }
}

pub open spec fn trigger_parking_result(
    command: TriggerCommand<'_>, lane: Option<TriggerLane<'_>>, result: TriggerParking,
) -> bool {
    if command.revision >= i64::MAX as u64 {
        result is RevisionOverflow
    } else {
        match lane {
            Some(lane) if command.order <= lane.last_order => match lane.lease {
                Some(held) if held.command@ == command.id@ => if matching_trigger_claim(held, command.lease) {
                    result == TriggerParking::Park { revision: (command.revision + 1) as u64, clear_lane: true }
                } else {
                    result is Conflict
                },
                _ => result == TriggerParking::Park { revision: (command.revision + 1) as u64, clear_lane: false },
            },
            _ => result is Conflict,
        }
    }
}

pub open spec fn numbered_command_origin(sandbox: &str, lease: &ActiveOpLease) -> (Seq<char>, Seq<char>, u64, u8) {
    let fields = lease_facts(lease);
    let fence = match fields.3 { Some(origin) => origin, None => fields.2 };
    (sandbox@, fields.0, fence, fields.1 as u8)
}

pub open spec fn lifecycle_command_origin_result(
    origin: LifecycleCommandOrigin<'_>, sandbox: &str, lease: &ActiveOpLease, result: bool,
) -> bool {
    result <==> parked_command_origin(origin) == numbered_command_origin(sandbox, lease)
}

pub open spec fn transfer_pause_command_result(
    origin: LifecycleCommandOrigin<'_>, sandbox: &str, pause: &ActiveOpLease, revive: &ActiveOpLease,
    result: Option<LifecycleCommandOrigin<'_>>,
) -> bool {
    let prior = lease_facts(pause);
    let next = lease_facts(revive);
    if parked_command_origin(origin) == numbered_command_origin(sandbox, pause)
        && (prior.1, next.1) == (MajorOpKind::PauseSandbox, MajorOpKind::ReviveSandbox)
        && prior.7 is Executing && next.7 is Executing
        && prior.0 != next.0 && prior.2 < next.2
        && numbered_command_origin(sandbox, revive).2 == next.2
    {
        result is Some && parked_command_origin(result->Some_0) == numbered_command_origin(sandbox, revive)
    } else {
        result is None
    }
}

}
