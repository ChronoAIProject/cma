verus! {

pub open spec fn child_custody_rule(lease: &LeaseObservation<'_>, result: bool) -> bool {
    result <==> {
        &&& lease.id@.len() > 0
        &&& lease.owner@.len() > 0
        &&& 0 < lease.origin <= lease.fence
    }
}

pub open spec fn removal_child_rule(child: &ChildPosition, removal: &LeaseObservation<'_>, result: bool) -> bool {
    result <==> {
        &&& child.current == child.expected
        &&& child.workspace is Removing
        &&& removal.kind is RemoveWorkspace && removal.phase is Executing
        &&& child_custody_rule(removal, true)
    }
}

#[verifier::prophetic]
pub open spec fn stored_operation_rule<L, F: FnOnce(&L, &L) -> bool>(
    stored: Option<&L>, given: &L, same: F, result: bool,
) -> bool {
    match stored {
        Some(stored) => same.ensures((stored, given), result),
        None => !result,
    }
}

pub open spec fn child_action_rule(kind: ControlKind, stop_reason: Option<&str>, result: Option<ControlKind>) -> bool {
    match kind {
        ControlKind::Delete => result == Some(ControlKind::Delete),
        ControlKind::Stop => if stop_reason is Some && stop_reason->0@ == "owner"@ {
            result == Some(ControlKind::Stop)
        } else {
            result is None
        },
    }
}

pub open spec fn child_step_rule(
    sandbox: SandboxStatus, agent: AgentStatus, action: Option<ControlKind>, result: ChildStep,
) -> bool {
    let stop = action == Some(ControlKind::Stop);
    let delete = action == Some(ControlKind::Delete);
    let active = sandbox is Active;
    let paused = sandbox is Paused;
    &&& result is Pending <==> (stop || delete) && active && (agent is Stopping || agent is Deleting)
    &&& result is Settle <==> delete && paused && agent is Deleting
    &&& result is Settled <==> delete && (active || paused) && agent is Deleted
    &&& result is Supersede <==> delete && paused && agent is Stopping
    &&& result is Admit <==> {
        ||| stop && active && cma_sandbox_domain::status::agent_live(agent, true)
        ||| delete && active && (agent is Stopped || agent is Failed)
        ||| delete && paused && !(agent is Stopping || agent is Deleting || agent is Deleted)
    }
}

pub open spec fn pending_control_rule(status: AgentStatus, requested: Option<&str>, result: Option<ControlKind>) -> bool {
    match result {
        Some(kind) => (kind is Stop && status is Stopping && requested is Some)
            || (kind is Delete && status is Deleting && requested is None),
        None => !(status is Stopping && requested is Some) && !(status is Deleting && requested is None),
    }
}

pub open spec fn pending_custody_rule(lease: &LeaseObservation<'_>, kind: ControlKind, result: bool) -> bool {
    result <==> {
        &&& lease.kind is StopAgent && kind is Stop || lease.kind is DeleteAgent && kind is Delete
        &&& lease.phase is Executing
        &&& child_custody_rule(lease, true)
    }
}

#[verifier::prophetic]
pub open spec fn child_pending_rule<L, F: FnOnce(&L, &L) -> bool>(
    lease: &LeaseObservation<'_>, kind: ControlKind, held: Option<&L>, stored: &L, same: F, result: bool,
) -> bool {
    result <==> {
        &&& pending_custody_rule(lease, kind, true)
        &&& held is Some
        &&& same.ensures((held->0, stored), true)
    }
}

pub open spec fn offline_delete_rule<R, H>(
    workspace_control: bool, runtime: Option<&R>, home: Option<&H>, result: bool,
) -> bool {
    result <==> (workspace_control ==> runtime is None && home is Some)
}

pub open spec fn offline_failure_rule(failure: StorageFailure, workspace_control: bool, result: FailureRoute) -> bool {
    if !workspace_control {
        result is Storage
    } else {
        match failure {
            StorageFailure::Conflict => result is Conflict,
            StorageFailure::SandboxNotReady => result is Conflict,
            StorageFailure::Unavailable => result is Unavailable,
            StorageFailure::Other => result is Storage,
        }
    }
}

pub open spec fn child_effect_rule(kind: ControlKind, result: &str) -> bool {
    match kind {
        ControlKind::Stop => result@ == "workspace_child_stop"@,
        ControlKind::Delete => result@ == "workspace_child_delete"@,
    }
}

} // verus!
