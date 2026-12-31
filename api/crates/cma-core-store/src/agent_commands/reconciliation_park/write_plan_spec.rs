verus! {

use super::super::reconciliation_reason::{reconciliation_parked_result, reconciliation_target_loss_result};

pub open spec fn park_marker_result<T>(input: &ParkMarkerInput<'_, T>, result: &ParkMarker<'_, T>) -> bool {
    let command = match input.command {
        Some(command) => command@,
        None => ""@,
    };
    &&& result.version == 1
    &&& (result.id@, result.command@, result.source@) == (input.id@, command, input.source@)
    &&& result.agent == input.agent
    &&& result.sequence == input.sequence
    &&& result.revision == match input.revision { Some(revision) => revision, None => input.fallback_revision }
    &&& result.reason == input.reason
    &&& reconciliation_parked_result(input.reason, result.parked)
    &&& reconciliation_target_loss_result(input.reason, result.checked)
    &&& (result.checked ==> result.recheck == Some(input.reason))
    &&& (!result.checked ==> result.recheck == input.retained_target_loss)
}

pub open spec fn park_clock_update_result<T>(reason: Reason, marker: &T, result: &ParkClockUpdate<'_, T>) -> bool {
    &&& result.marker == marker
    &&& result.server_time@ == "$$NOW"@
    &&& reconciliation_parked_result(reason, result.retry_minutes.is_none())
    &&& (result.retry_minutes.is_some() ==> result.retry_minutes == Some(1))
}

pub open spec fn park_exact_snapshot_result<D, T>(
    row: &D, id: Option<&T>, result: Option<ParkExactSnapshot<'_, D, T>>,
) -> bool {
    match result {
        None => id.is_none(),
        Some(snapshot) => id == Some(snapshot.id) && snapshot.row == row,
    }
}

pub open spec fn park_dispatch_path_result(result: (&str, &str, &str)) -> bool {
    (result.0@, result.1@, result.2@) == ("record"@, "work"@, "dispatch"@)
}

pub open spec fn park_filter_mode_result(retained_target_loss: Option<Reason>, result: ParkFilterMode) -> bool {
    (result is ExactRetainedRow) <==> retained_target_loss.is_some()
}

pub open spec fn park_exclude_active_result(unchecked: Option<Reason>, result: bool) -> bool {
    result <==> unchecked.is_none()
}

pub open spec fn park_modified_once_result(modified: u64, result: bool) -> bool {
    (modified == 0 || modified >= 2) <==> !result
}

pub open spec fn park_write_order_result<D>(
    reason: Reason, command: &D, agent: Option<&D>, lane: Option<&D>, result: [Option<ParkWrite<'_, D>>; 3],
) -> bool {
    let permanent = reconciliation_parked_result(reason, true);
    &&& (result@[0] matches Some(ParkWrite::FenceAgent(row)) && agent == Some(row)
        <==> permanent && agent.is_some())
    &&& (result@[1] matches Some(ParkWrite::FenceLane(row)) && lane == Some(row)
        <==> permanent && lane.is_some())
    &&& (result@[0].is_none() <==> !permanent || agent.is_none())
    &&& (result@[1].is_none() <==> !permanent || lane.is_none())
    &&& (result@[2] matches Some(ParkWrite::WriteCommand(row)) && row == command)
}

pub open spec fn park_evidence_write_order_result<D>(row: &D, id: &str, result: [ParkEvidenceWrite<'_, D>; 2]) -> bool {
    &&& result@[0] matches ParkEvidenceWrite::Fence { row: observed, field }
        && observed == row && field@ == "command_reconciliation_evidence_fence"@
    &&& result@[1] matches ParkEvidenceWrite::Restore { id: observed, field }
        && observed@ == id@ && field@ == "command_reconciliation_evidence_fence"@
}

pub open spec fn park_dispatch_write_result<D, T>(
    command: Option<&T>, revision: Option<i64>, status: Option<&str>,
    dispatch: &D, result: Option<ParkDispatchWrite<'_, D, T>>,
) -> bool {
    match result {
        None => command.is_none() || revision.is_none() || status.is_none(),
        Some(fields) => command == Some(fields.command) && revision == Some(fields.revision)
            && (status matches Some(actual) && fields.status@ == actual@)
            && fields.dispatch == dispatch,
    }
}

pub open spec fn park_dependency_increment_result(result: (&str, i64)) -> bool {
    result.0@ == "command_reconciliation_fence"@ && result.1 == 1
}

pub open spec fn park_malformed_reason_result(retained_target_loss: Option<Reason>, result: Reason) -> bool {
    &&& (retained_target_loss.is_some() ==> result == Reason::InvalidEvidence)
    &&& (retained_target_loss.is_none() ==> result == Reason::MalformedEnvelope)
}

pub open spec fn park_confirmation_result(unchecked: Option<Reason>, result: Option<ParkConfirmation>) -> bool {
    match result {
        Some(confirmation) => unchecked == Some(confirmation.retained_reason) && confirmation.checked,
        None => unchecked.is_none(),
    }
}

pub open spec fn park_readback_result(command: &str, park_id: &str, result: &ParkReadback<'_>) -> bool {
    (result.command@, result.park_id@, result.seconds) == (command@, park_id@, 2u64)
}
}
