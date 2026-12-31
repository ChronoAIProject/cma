verus! {

pub open spec fn export_turn_rule(turn: ExportTurn<'_>, retained: Option<bool>, result: ExportTurnMetadata<'_>) -> bool {
    &&& (result.additional_output_retained <==> retained == Some(true))
    &&& (result.finished_at.is_none() <==> turn is Active)
    &&& (turn is Active ==> result.outcome == "active")
    &&& (match turn { ExportTurn::Completed(at) => result.outcome == "completed" && result.finished_at == Some(at), _ => true })
    &&& (match turn { ExportTurn::Failed {at, ..} => result.outcome == "failed" && result.finished_at == Some(at), _ => true })
    &&& (match turn { ExportTurn::Interrupted(at) => result.outcome == "interrupted" && result.finished_at == Some(at), _ => true })
    &&& (result.known_output_gap <==> match turn { ExportTurn::Failed {class, ..} => class@ == "conversation_output_gap"@, _ => false })
}

pub open spec fn export_role_rule(role: ExportRole, result: &'static str) -> bool {
    &&& (role is Owner ==> result == "user")
    &&& (role is Agent ==> result == "assistant")
}

pub open spec fn export_record_failure_rule(io_error: bool, result: RecordWriteError) -> bool {
    (result == RecordWriteError::DeliveryLimit <==> io_error)
}

pub open spec fn export_record_count_rule(count: usize, result: usize) -> bool {
    result as int == count as int + 1
}

pub open spec fn export_deadline_rule<T,E,D>(observed: Result<Result<T,E>,D>, timeout: E, result: Result<T,E>) -> bool {
    &&& (observed is Ok ==> result == observed->Ok_0)
    &&& (observed is Err ==> result == Err(timeout))
}

pub open spec fn export_refusal_status<E>(reason: ExportRefusal<E>) -> u16 {
    use ExportRefusal::*;
    match reason {
        Invalid => 400,
        TooLarge => 413,
        OwnerSessionRequired | Erasing => 403,
        SourceChanged => 409,
        SourceUnavailable | Unavailable => 503,
        Read(_) => 0,
    }
}

pub open spec fn export_refusal_text<E>(reason: ExportRefusal<E>) -> (&'static str,&'static str) {
    use ExportRefusal::*;
    match reason {
        Invalid => ("privacy_export_invalid_page","The export page is invalid."),
        TooLarge => ("privacy_export_page_too_large","The export page exceeds its delivery limit. Try a smaller page."),
        OwnerSessionRequired => ("privacy_export_owner_session_required","Sign in as the personal owner to export account data."),
        Erasing => ("account_deletion_in_progress","Account deletion is in progress."),
        SourceChanged => ("privacy_export_source_changed","The export source changed. Start a fresh export."),
        SourceUnavailable => ("privacy_export_source_unavailable","This history cannot currently be exported within the source limits."),
        Unavailable => ("privacy_export_unavailable","The export could not be prepared."),
        Read(_) => ("",""),
    }
}

pub open spec fn export_refusal_rule<E>(reason: ExportRefusal<E>, result: Result<(u16,&'static str,&'static str),E>) -> bool {
    &&& (match reason { ExportRefusal::Read(error) => result == Err(error), _ => true })
    &&& (!(reason is Read) ==> result is Ok)
    &&& (result is Ok ==> result->Ok_0.0 == export_refusal_status(reason))
    &&& (result is Ok ==> (result->Ok_0.1,result->Ok_0.2) == export_refusal_text(reason))
}

}
