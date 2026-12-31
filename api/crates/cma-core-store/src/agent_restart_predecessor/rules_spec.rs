verus! {

pub open spec fn times_rule(earlier: Option<u64>, later: Option<u64>, result: bool) -> bool {
    result <==> earlier is Some && later is Some && earlier->0 <= later->0
}

pub open spec fn evidence_rule(left: &StopEvidence<'_>, right: &StopEvidence<'_>, result: bool) -> bool {
    result <==> {
        &&& left.agent@ == right.agent@ && left.workspace@ == right.workspace@ && left.sandbox@ == right.sandbox@
        &&& left.generation == right.generation
        &&& left.home@ == right.home@ && left.boot@ == right.boot@
        &&& left.operation@ == right.operation@ && left.fence == right.fence
        &&& left.completed@ == right.completed@
    }
}

pub open spec fn record_admitted_rule(
    accepted: &AcceptedRestart<'_>, stop: Option<&ConsumedStop<'_>>, delete: Option<&ConsumedStop<'_>>, stopped_at: Option<u64>,
    result: Option<(i64, u64)>,
) -> bool {
    let evidence = accepted.origin->0.evidence;
    let requested = stop is Some ==> {
        &&& crate::agent_control_lineage::rules::stored_text_rule(stop->0.reason, "owner", true)
        &&& stop->0.subject.agent@ == evidence.agent@ && stop->0.subject.workspace@ == evidence.workspace@
        &&& stop->0.subject.sandbox@ == evidence.sandbox@ && stop->0.subject.worktree@ == accepted.worktree@
        &&& times_rule(stop->0.requested_at, evidence.completed_at, true)
        &&& stop->0.operation@ == evidence.operation@
    };
    let admitted = {
        &&& accepted.origin is Some && requested && delete is None
        &&& evidence.agent@ == accepted.agent@ && evidence.operation@ == accepted.stop_operation@
        &&& times_rule(evidence.completed_at, stopped_at, true)
        &&& times_rule(stopped_at, accepted.accepted_at, true)
        &&& accepted.revision <= i64::MAX && accepted.incarnation > 1
    };
    match result {
        Some(numbers) => admitted && numbers.0 == accepted.revision && numbers.1 == accepted.incarnation - 1,
        None => !admitted,
    }
}

pub open spec fn record_matches_rule(record: &RestartRecord<'_>, accepted: &AcceptedRestart<'_>, result: bool) -> bool {
    let evidence = accepted.origin->0.evidence;
    result <==> {
        &&& accepted.origin is Some && record.evidence is Some
        &&& record.revision == accepted.revision
        &&& record.conversation@ == accepted.origin->0.conversation@
        &&& record.generation == evidence.generation
        &&& record.closed + 1 == accepted.incarnation && record.restarted == accepted.incarnation
        &&& record.close.0 is None && record.close.1 is None
        &&& evidence_rule(&record.evidence->0, &evidence, true)
        &&& evidence.agent@ == accepted.agent@ && evidence.operation@ == accepted.stop_operation@
        &&& record.stop is Some ==> record.stop->0.operation@ == accepted.stop_operation@
        &&& times_rule(evidence.completed_at, record.stopped_at, true)
        &&& times_rule(record.stopped_at, accepted.accepted_at, true)
    }
}

pub open spec fn stop_consumed_rule(stop: &ConsumedStop<'_>, agent: &RestartAgent<'_>, revision: i64, result: bool) -> bool {
    result <==> {
        &&& crate::agent_control_lineage::rules::stored_text_rule(stop.reason, "owner", true)
        &&& crate::agent_control_receipt::rules::receipt_subject_rule(&stop.subject, &agent.subject, stop.revision, agent.revision, true)
        &&& stop.revision < revision
    }
}

pub open spec fn consumed_operation_rule(
    record: &RestartRecord<'_>, agent: &ControlSubject<'_>, close: Option<(&str, &str)>, result: Option<&str>,
) -> bool {
    let evidence = record.evidence->0;
    let complete = {
        &&& record.close.0 is None && record.close.1 is None
        &&& evidence.agent@ == agent.agent@ && evidence.workspace@ == agent.workspace@ && evidence.sandbox@ == agent.sandbox@
        &&& evidence.generation == record.generation
        &&& evidence.home@.len() > 0 && evidence.boot@.len() > 0 && evidence.operation@.len() > 0
        &&& evidence.fence > 0
        &&& record.stop is Some ==> record.stop->0.operation@ == evidence.operation@
        &&& times_rule(evidence.completed_at, record.stopped_at, true)
    };
    let numbered = {
        &&& record.stop is Some && close is Some
        &&& crate::agent_control_lineage::rules::stored_text_rule(record.close.0, (close->0).0, true)
        &&& crate::agent_control_lineage::rules::stored_text_rule(record.close.1, (close->0).1, true)
    };
    match result {
        Some(operation) => if record.evidence is Some {
            complete && operation@ == evidence.operation@
        } else {
            numbered && operation@ == record.stop->0.operation@
        },
        None => if record.evidence is Some { !complete } else { !numbered },
    }
}

pub open spec fn later_control_rule(control: Option<(i64, &str)>, revision: i64, operation: &str, result: bool) -> bool {
    result <==> (control is Some ==> revision < (control->0).0 && (control->0).1@ != operation@)
}

pub open spec fn record_standing_rule(
    record: &RestartRecord<'_>, agent: &RestartAgent<'_>, operation: &str, stop: Option<(i64, &str)>, delete: Option<(i64, &str)>,
    result: RecordStanding,
) -> bool {
    let consistent = {
        &&& 0 <= record.revision <= agent.revision
        &&& crate::agent_control_lineage::rules::stored_text_rule(agent.conversation, record.conversation, true)
        &&& record.trimmed@.len() > 0
        &&& record.generation > 0
        &&& 0 < record.closed && record.closed + 1 == record.restarted
        &&& later_control_rule(stop, record.revision, operation, true)
        &&& later_control_rule(delete, record.revision, operation, true)
    };
    let present = record.revision == agent.revision;
    match result {
        RecordStanding::Present => consistent && present && record.evidence is Some,
        RecordStanding::Consistent => consistent && (!present || record.evidence is None && agent.status is Starting),
        RecordStanding::Refused => !consistent || present && record.evidence is None && !(agent.status is Starting),
    }
}

pub open spec fn later_runtime_rule(runtime: &Option<LaterRuntime<'_>>, evidence: &StopEvidence<'_>, result: bool) -> bool {
    result <==> (runtime is Some ==> {
        &&& runtime->0.sandbox@ == evidence.sandbox@ && runtime->0.home@ == evidence.home@
        &&& runtime->0.generation > evidence.generation
        &&& runtime->0.boot@.len() > 0 && runtime->0.boot@ != evidence.boot@
    })
}

pub open spec fn restart_runs(agent: &RestartAgent<'_>, lease: &LeaseObservation<'_>, accepted: &AcceptedRestart<'_>) -> bool {
    let origin = accepted.origin->0;
    let evidence = origin.evidence;
    &&& accepted.origin is Some
    &&& agent.status is Restarting && lease.kind is RestartAgent && lease.origin <= lease.fence
    &&& accepted.operation@.len() > 0 && accepted.operation@ == lease.id@
    &&& accepted.agent@ == agent.subject.agent@ && accepted.worktree@ == agent.subject.worktree@
    &&& 0 < accepted.revision <= agent.revision
    &&& accepted.incarnation > 1 && agent.incarnation is Some && agent.incarnation->0 + 1 == accepted.incarnation
    &&& origin.trimmed@.len() > 0
    &&& crate::agent_control_lineage::rules::stored_text_rule(agent.conversation, origin.conversation, true)
    &&& evidence.agent@ == agent.subject.agent@ && evidence.workspace@ == agent.subject.workspace@
    &&& evidence.sandbox@ == agent.subject.sandbox@
    &&& later_runtime_rule(&origin.runtime, &evidence, true)
    &&& evidence.operation@.len() > 0 && evidence.operation@ == accepted.stop_operation@
    &&& 0 < evidence.fence < lease.origin
}

#[verifier::prophetic]
pub open spec fn restart_source_rule<S, F: FnOnce() -> bool>(
    agent: &RestartAgent<'_>, lease: &LeaseObservation<'_>, accepted: &AcceptedRestart<'_>, source: S, recorded: F, result: Option<S>,
) -> bool {
    match result {
        Some(kept) => restart_runs(agent, lease, accepted) && recorded.ensures((), true) && kept == source,
        None => !restart_runs(agent, lease, accepted) || recorded.ensures((), false),
    }
}

}
