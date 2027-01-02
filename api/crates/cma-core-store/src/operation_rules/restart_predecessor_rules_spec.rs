verus! {

pub open spec fn times_rule(earlier: Option<u64>, later: Option<u64>, result: bool) -> bool {
    result <==> earlier is Some && later is Some && earlier->0 <= later->0
}

pub open spec fn stop_consumed_rule(stop: &ConsumedStop<'_>, agent: &RestartAgent<'_>, revision: i64, result: bool) -> bool {
    result <==> {
        &&& super::control_context_rules::lineage_text_rule(stop.reason, "owner", true)
        &&& super::control_context_rules::receipt_names(&stop.subject, &agent.subject, stop.revision, agent.revision)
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
        &&& record.stop is Some
        &&& close matches Some(close) && {
            &&& super::control_context_rules::lineage_text_rule(record.close.0, close.0, true)
            &&& super::control_context_rules::lineage_text_rule(record.close.1, close.1, true)
        }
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
        &&& super::control_context_rules::lineage_text_rule(agent.conversation, record.conversation, true)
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

}
