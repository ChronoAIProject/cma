use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{
    encode_utf8, encode_utf8_valid_utf8, is_char_boundary_iff_not_is_continuation_byte,
    is_char_boundary_start_end_of_seq,
};

verus! {

pub open spec fn settlement_error_route_rule<E>(
    origin: SettlementOrigin,
    observed: ObservedSettlementError<E>,
    result: Result<E, E>,
) -> bool {
    match result {
        Ok(error) => observed == ObservedSettlementError::MissingOrCorrupt(error)
            || origin is Operation && observed == ObservedSettlementError::LogCapacity(error),
        Err(error) => observed == ObservedSettlementError::Other(error)
            || origin is FirstMessage && observed == ObservedSettlementError::LogCapacity(error),
    }
}

pub open spec fn detail_character_boundary(bytes: Seq<u8>, index: int) -> bool {
    index == 0 || index == bytes.len() || (0 < index < bytes.len() && !(128 <= bytes[index] < 192))
}

pub open spec fn operation_failure_detail_rule(detail: &str, result: String) -> bool {
    let original = detail.spec_bytes();
    let prefix = encode_utf8(result@);
    if original.len() <= 4096 {
        prefix == original
    } else {
        &&& prefix.len() <= 4096
        &&& prefix == original.take(prefix.len() as int)
        &&& detail_character_boundary(original, prefix.len() as int)
        &&& forall|index: int| prefix.len() < index <= 4096
            ==> 128 <= #[trigger] original[index] < 192
    }
}

pub open spec fn reconnect_after_dispatch_rule(completion: DispatchCompletion, result: bool) -> bool {
    result <==> !(completion is Complete || completion is Failed)
}

pub open spec fn retain_reconnect_writer_rule(input: WriterInput, result: bool) -> bool {
    result <==> !(input is Other)
}

pub open spec fn dispatch_writer_rule<C, T>(input: WriterInput, funded: bool, command: Option<C>, trigger: Option<T>, result: DispatchWriter<C, T>) -> bool {
    if funded {
        result is Funded
    } else if input is RefreshContext {
        result is ManagedContext
    } else if input is Configure {
        result is Settings
    } else if command is Some {
        result == DispatchWriter::Command(command->Some_0)
    } else if trigger is Some {
        result == DispatchWriter::Trigger(trigger->Some_0)
    } else {
        result is Default
    }
}

pub open spec fn runtime_refusal_rule<D>(funded: bool, detail: D, result: RuntimeRefusal<D>) -> bool {
    &&& (result == RuntimeRefusal::ResolveFunded(detail)) <==> funded
    &&& (result == RuntimeRefusal::PreWrite(detail)) <==> !funded
}

pub open spec fn classify_adapter_reply_rule<D, E>(input: WriterInput, reply: AdapterReply<D, E>, result: SendClassification<SendDetail<D, E>>) -> bool {
    match result {
        SendClassification::Rejected(SendDetail::Message(detail)) => !(input is Other) && reply == AdapterReply::Unsupported(detail),
        SendClassification::PreWrite(SendDetail::Unsupported(detail)) => input is Other && reply == AdapterReply::Unsupported(detail),
        SendClassification::SourceDeferred(SendDetail::Message(detail)) => reply == AdapterReply::AuthorityUnavailable(detail),
        SendClassification::PreWrite(SendDetail::Adapter(error)) => reply == AdapterReply::PreWrite(error),
        SendClassification::Confirmed => reply is Confirmed,
        SendClassification::Ambiguous(SendDetail::Adapter(error)) => reply == AdapterReply::Ambiguous(error),
        _ => false,
    }
}

pub open spec fn settlement_effect_rule<D>(reply: &SendClassification<D>, intent: SettlementIntent, result: SettlementEffect<'_, D>) -> bool {
    match result {
        SettlementEffect::ConfirmWrite => reply is Confirmed && intent is Other,
        SettlementEffect::ObserveSettings => reply is Confirmed && intent is Settings,
        SettlementEffect::ObserveContext(revision) => reply is Confirmed && intent == SettlementIntent::ManagedContext(revision),
        SettlementEffect::FailBeforeWrite(detail) => match reply {
            SendClassification::SourceDeferred(reason) | SendClassification::Rejected(reason)
                | SendClassification::PreWrite(reason) => detail == reason,
            _ => false,
        },
        SettlementEffect::RequireRecovery(detail) => reply is Ambiguous && *reply == SendClassification::Ambiguous(*detail),
    }
}

pub open spec fn settlement_plan_rule<D>(send: &SendClassification<D>, result: SettlementPlan<'_, D>) -> bool {
    &&& (result.reply is Confirmed) <==> send is Confirmed
    &&& (result.reply is Ambiguous) <==> send is Ambiguous
    &&& result.rollback is Deferred <==> send is SourceDeferred
    &&& result.rollback is PreWrite <==> (send is PreWrite || send is Rejected)
    &&& result.result is Ok <==> send is Confirmed
    &&& result.result == Err(SettledFailure::InvalidRequest) <==> send is Rejected
    &&& result.result == Err(SettledFailure::Ambiguous) <==> send is Ambiguous
    &&& result.result == Err(SettledFailure::Unavailable) <==> (send is PreWrite || send is SourceDeferred)
    &&& match send {
        SendClassification::Confirmed => result.detail is None,
        SendClassification::Ambiguous(detail) | SendClassification::Rejected(detail)
        | SendClassification::PreWrite(detail) | SendClassification::SourceDeferred(detail) => result.detail == Some(detail),
    }
}

pub open spec fn durable_outcome_rule<'a>(sequence: u64, stored: Option<StoredOutcome<'a>>, reply: WriteReply, result: Outcome<'a>) -> bool {
    let record = stored->Some_0;
    let original = stored is Some && record.sequence == sequence;
    let written = record.delivery is WriteConfirmed || record.delivery is ExecutionObserved;
    let uncertain = record.delivery is RecoveryRequired;
    let unwritten = record.delivery is PreWriteFailed;
    match result {
        Outcome::Replaced => !original,
        Outcome::AlreadyWritten => original && written,
        Outcome::Recovering(detail) => original && uncertain && !(reply is Confirmed) && detail == record.detail,
        Outcome::Unwritten(detail) => original && unwritten && detail == record.detail,
        Outcome::ApplyReply => original && !written && !unwritten && (!uncertain || reply is Confirmed),
    }
}

pub open spec fn settled_receipt_fields_rule(
    operation_sequence: u64,
    retained: Option<(u64, AgentOperationDelivery)>,
    result: Option<(u64, u64, AgentOperationDelivery)>,
) -> bool {
    match result {
        Some((sequence, turn, delivery)) => {
            sequence == operation_sequence && retained == Some((turn, delivery))
        },
        None => retained is None,
    }
}

}
