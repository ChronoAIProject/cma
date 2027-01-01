verus! {

pub open spec fn request_kind_rule<S, D>(request: &ControlRequest<S, D>, result: ControlKind) -> bool {
    match request {
        ControlRequest::Stop(_) => result is Stop,
        ControlRequest::Delete(_) => result is Delete,
    }
}

#[verifier::prophetic]
pub open spec fn request_choice_rule<'a, S, D, T, F: FnOnce(&'a S) -> T, G: FnOnce(&'a D) -> T>(
    request: &'a ControlRequest<S, D>, stop: F, delete: G, result: (ControlKind, T),
) -> bool {
    match request {
        ControlRequest::Stop(request) => result.0 is Stop && stop.ensures((request,), result.1),
        ControlRequest::Delete(request) => result.0 is Delete && delete.ensures((request,), result.1),
    }
}

pub open spec fn receipt_field_rule(kind: ControlKind, result: &str) -> bool {
    match kind {
        ControlKind::Stop => result@ == "control_stop_receipt"@,
        ControlKind::Delete => result@ == "control_delete_receipt"@,
    }
}

pub open spec fn owner_action_rule(stop_reason: Option<&str>, result: Seq<char>) -> bool {
    match stop_reason {
        Some(reason) => result == "stop-agent-"@ + reason@,
        None => result == "delete-agent"@,
    }
}

pub open spec fn control_id_rule(id: Seq<u8>, valid: bool) -> bool {
    valid == ((id.len() == 36 || id.len() == 68)
        && id[0] == 99 && id[1] == 116 && id[2] == 108 && id[3] == 95
        && forall |i: int| 4 <= i < id.len() ==> crate::rules::lower_hex_digit(id[i]))
}

pub open spec fn same_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn stop_workflow_rule(state: &WorkflowState, reason: &str, result: bool) -> bool {
    result <==> if state.status is Stopping {
        same_text(state.requested, Some(reason)) && state.reason is None && state.stopped_at is None && state.deleted_at is None
    } else {
        &&& state.status is Stopped || state.status is Deleting || state.status is Deleted
        &&& state.requested is None
        &&& same_text(state.reason, Some(reason))
        &&& state.stopped_at is Some
        &&& state.deleted_at is Some <==> state.status is Deleted
    }
}

pub open spec fn delete_workflow_rule(state: &WorkflowState, scheduled_from: AgentStatus, result: bool) -> bool {
    result <==> {
        &&& state.status is Deleting || state.status is Deleted
        &&& state.requested is None
        &&& state.deleted_at is Some <==> state.status is Deleted
        &&& !(scheduled_from is Deleting || scheduled_from is Deleted)
    }
}

#[verifier::prophetic]
pub open spec fn stop_outcome_rule<'a, F, E: FnOnce(&'a F, &'a F) -> bool>(
    current: StopOutcome<'a, F>, scheduled: StopOutcome<'a, F>, same: E, result: bool,
) -> bool {
    if !same_text(current.reason, scheduled.reason) || !same_text(current.stopped_at, scheduled.stopped_at) {
        !result
    } else {
        match (current.failure, scheduled.failure) {
            (Some(left), Some(right)) => same.ensures((left, right), result),
            (None, None) => result,
            _ => !result,
        }
    }
}

#[verifier::prophetic]
pub open spec fn delete_replay_rule<'a, F, E: FnOnce(&'a F, &'a F) -> bool>(
    state: &WorkflowState, scheduled_from: AgentStatus, current: StopOutcome<'a, F>, scheduled: StopOutcome<'a, F>, same: E, result: bool,
) -> bool {
    if delete_workflow_rule(state, scheduled_from, true) {
        stop_outcome_rule(current, scheduled, same, result)
    } else {
        !result
    }
}

pub open spec fn receipt_subject_rule(
    target: &ControlSubject, agent: &ControlSubject, scheduled: i64, revision: u64, result: bool,
) -> bool {
    result <==> {
        &&& target.agent@ == agent.agent@
        &&& target.worktree@ == agent.worktree@
        &&& target.workspace@ == agent.workspace@
        &&& target.sandbox@ == agent.sandbox@
        &&& target.owner@ == agent.owner@
        &&& 0 <= scheduled <= revision
    }
}

pub open spec fn stored_receipts_subject_rule(
    stop: Option<(ControlSubject<'_>, i64)>, delete: Option<(ControlSubject<'_>, i64)>, agent: &ControlSubject, revision: u64, result: bool,
) -> bool {
    let belongs = |stored: Option<(ControlSubject<'_>, i64)>| match stored {
        Some((target, scheduled)) => receipt_subject_rule(&target, agent, scheduled, revision, true),
        None => true,
    };
    result <==> belongs(stop) && belongs(delete)
}

pub open spec fn stored_receipts_workflow_rule(
    state: &WorkflowState, stop: Option<ControlRequest<&str, AgentStatus>>, delete: Option<ControlRequest<&str, AgentStatus>>, result: bool,
) -> bool {
    let continues = |stored: Option<ControlRequest<&str, AgentStatus>>| match stored {
        Some(ControlRequest::Stop(reason)) => stop_workflow_rule(state, reason, true),
        Some(ControlRequest::Delete(from)) => delete_workflow_rule(state, from, true),
        None => true,
    };
    result <==> continues(stop) && continues(delete)
}

pub open spec fn receipt_consistent_rule(receipt: &ReceiptFacts, field: ControlKind, result: bool) -> bool {
    result <==> {
        &&& receipt.version == 1
        &&& control_id_rule(receipt.operation@, true)
        &&& receipt.scheduled == receipt.expected_revision + 1
        &&& receipt.kind == field
        &&& match receipt.kind {
            ControlKind::Stop => cma_sandbox_domain::status::agent_live(receipt.expected_status, true),
            ControlKind::Delete => !(receipt.expected_status is Deleting || receipt.expected_status is Deleted),
        }
    }
}

pub open spec fn receipt_order_rule(stop: Option<(i64, &str)>, delete: Option<(i64, &str)>, result: bool) -> bool {
    match (stop, delete) {
        (Some(stop), Some(delete)) => result <==> delete.0 > stop.0 && delete.1@ != stop.1@,
        _ => result,
    }
}

#[verifier::prophetic]
pub open spec fn receipt_replay_rule<'a, R, E: FnOnce(&'a R, &'a R) -> bool>(
    stored: Option<(&'a str, i64, &'a R)>, given: (&'a str, u64, &'a R), same: E, result: bool,
) -> bool {
    match stored {
        Some(stored) => if stored.0@ == given.0@ && stored.1 == given.1 {
            same.ensures((stored.2, given.2), result)
        } else {
            !result
        },
        None => !result,
    }
}

}
