use cma_operation_runner::fenced_timeout::restart_custody_rules::restart_source_result;

verus! {

pub open spec fn predecessor_stop_result(
    agent: ControlIdentity<'_>, agent_revision: u64, restart_revision: i64,
    receipt: Option<PredecessorReceipt<'_>>, result: bool,
) -> bool {
    result <==> (receipt matches Some(stop) ==> {
        &&& stop.owner_stop
        &&& (stop.target.agent@, stop.target.owner@, stop.target.worktree@,
            stop.target.workspace@, stop.target.sandbox@)
            == (agent.agent@, agent.owner@, agent.worktree@, agent.workspace@, agent.sandbox@)
        &&& 0 <= stop.revision as int <= agent_revision as int
        &&& stop.revision < restart_revision
    })
}

pub open spec fn consumed_stop_result(
    agent: ControlIdentity<'_>, generation: u64, receipt_operation: Option<&str>,
    close: PredecessorClose<'_>, source: ConsumedStop<'_>, result: Option<&str>,
) -> bool {
    match source {
        ConsumedStop::Numbered { stop, stopped_seconds, completed_seconds } => {
            let valid = {
                &&& close.operation is None && close.digest is None
                &&& (stop.agent@, stop.workspace@, stop.runtime.sandbox@) == (agent.agent@, agent.workspace@, agent.sandbox@)
                &&& stop.runtime.generation == generation
                &&& stop.runtime.home@.len() > 0 && stop.runtime.boot@.len() > 0
                &&& stop.fence > 0 && stop.operation@.len() > 0
                &&& (receipt_operation matches Some(operation) ==> operation@ == stop.operation@)
                &&& ((stopped_seconds, completed_seconds) matches (Some(stopped), Some(completed)) && completed <= stopped)
            };
            &&& (result is Some <==> valid)
            &&& (result matches Some(operation) ==> operation@ == stop.operation@)
        }
        ConsumedStop::Historical { operation, digest } => {
            let exact = (close.operation matches Some(stored) && stored@ == operation@)
                && (close.digest matches Some(stored) && stored@ == digest@);
            &&& (result is Some <==> exact && receipt_operation is Some)
            &&& (result is Some ==> result == receipt_operation)
        }
    }
}

pub open spec fn follows_predecessor(
    row: PredecessorRow<'_>, consumed: &str, receipt: Option<LaterReceipt<'_>>,
) -> bool {
    receipt matches Some(receipt) ==> receipt.revision as int > row.revision as int
        && receipt.operation@ != consumed@
}

pub open spec fn predecessor_position_result(
    row: PredecessorRow<'_>, agent_revision: u64, agent_conversation: Option<&str>,
    status: AgentStatus, consumed: &str, stop: Option<LaterReceipt<'_>>,
    delete: Option<LaterReceipt<'_>>, result: PredecessorStanding,
) -> bool {
    let fits = {
        &&& row.revision <= agent_revision
        &&& agent_conversation matches Some(id) && id@ == row.conversation@
        &&& row.trimmed_conversation@.len() > 0
        &&& row.generation > 0
        &&& row.closed_incarnation > 0
        &&& row.restart_incarnation as int == row.closed_incarnation as int + 1
        &&& follows_predecessor(row, consumed, stop)
        &&& follows_predecessor(row, consumed, delete)
    };
    let current = row.revision == agent_revision;
    &&& (result is Present <==> fits && current && row.numbered)
    &&& (result is Consistent <==> fits && (!current || !row.numbered && status is Starting))
    &&& (result is Refused <==> !fits || current && !row.numbered && !(status is Starting))
}

pub open spec fn accepted_predecessor_result(
    row: ActivePredecessor<'_>, accepted: AcceptedPredecessor<'_>, result: bool,
) -> bool {
    let source = accepted.source;
    let runtime = source.stopped_runtime;
    result <==> {
        &&& row.row.revision == source.revision
        &&& row.row.conversation@ == source.conversation@
        &&& row.row.generation == runtime.generation
        &&& (row.row.closed_incarnation as int + 1 == source.next_incarnation as int)
        &&& row.row.restart_incarnation == source.next_incarnation
        &&& row.close.operation is None && row.close.digest is None
        &&& row.evidence matches Some(stop) && {
            &&& (stop.agent@, stop.workspace@, stop.operation@, stop.fence, stop.completed_at@)
                == (source.stop_agent@, source.stop_workspace@, source.stop_operation@, source.stop_fence, accepted.completed_at@)
            &&& (stop.runtime.sandbox@, stop.runtime.generation, stop.runtime.home@, stop.runtime.boot@)
                == (runtime.sandbox@, runtime.generation, runtime.home@, runtime.boot@)
        }
        &&& source.stop_agent@ == source.agent@
        &&& source.stop_operation@ == source.predecessor@
        &&& (row.receipt_operation matches Some(operation) ==> operation@ == source.predecessor@)
        &&& (row.stopped_seconds, accepted.completed_seconds, accepted.accepted_seconds)
            matches (Some(stopped), Some(completed), Some(admitted)) && completed <= stopped <= admitted
    }
}

pub open spec fn active_predecessor_result(
    row: ActivePredecessor<'_>, status: AgentStatus, kind: MajorOpKind,
    current: RestartSource<'_>, accepted: AcceptedPredecessor<'_>, result: bool,
) -> bool {
    result <==> status is Restarting && kind is RestartAgent
        && restart_source_result(current, accepted.source, true)
        && accepted.trimmed_conversation@.len() > 0
        && accepted_predecessor_result(row, accepted, true)
}

}
