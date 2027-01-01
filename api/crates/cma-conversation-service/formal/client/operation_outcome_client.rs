use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;
use cma_conversation_service::operation_outcome::rules::*;

verus! {

pub fn settlement_preserves_the_original_error_and_origin(
    origin: SettlementOrigin,
    observed: ObservedSettlementError<u32>,
) {
    let capacity = settlement_error_route(SettlementOrigin::Operation, ObservedSettlementError::LogCapacity(73u32));
    assert(capacity == Ok(73)); // checks settlement_error_route_rule with operation_outcome_client::settlement_preserves_the_original_error_and_origin in operation_outcome::settlement_error_preserves_ordinary_log_capacity
    let first = settlement_error_route(SettlementOrigin::FirstMessage, ObservedSettlementError::LogCapacity(73u32));
    assert(first == Err(73));
    let corrupt = settlement_error_route(SettlementOrigin::FirstMessage, ObservedSettlementError::MissingOrCorrupt(41u32));
    assert(corrupt == Ok(41));
    let temporary = settlement_error_route(SettlementOrigin::Operation, ObservedSettlementError::Other(29u32));
    assert(temporary == Err(29));
    if let Ok(error) = settlement_error_route(origin, observed) {
        assert(observed == ObservedSettlementError::MissingOrCorrupt(error) || origin is Operation && observed == ObservedSettlementError::LogCapacity(error));
    }
}

pub fn check_operation_failure_detail(detail: &str) {
    proof {
        reveal_strlit("failed");
        assert(encode_utf8("failed"@).len() == 6) by (compute);
    }
    let short = operation_failure_detail("failed");
    assert(encode_utf8(short@) == "failed".spec_bytes());

    let observed = operation_failure_detail(detail);
    let ghost actual = encode_utf8(observed@);
    let ghost bytes = detail.spec_bytes();
    assert(actual.len() <= 4096 && actual.len() <= bytes.len());
    assert(bytes.take(bytes.len() as int) =~= bytes);
    assert(actual == bytes.take(actual.len() as int));
    assert(bytes.len() <= 4096 ==> actual == bytes);
    assert(bytes.len() > 4096 && !(128 <= bytes[4096] < 192) ==> actual.len() == 4096); // checks operation_failure_detail_rule with operation_outcome_client::check_operation_failure_detail in operation_outcome::failure_detail_stops_at_the_last_complete_character
}

pub fn check_reconnect_after_dispatch(completion: DispatchCompletion) {
    let ambiguous = reconnect_after_dispatch(DispatchCompletion::DeliveryAmbiguous);
    assert(ambiguous); // checks reconnect_after_dispatch_rule with operation_outcome_client::check_reconnect_after_dispatch in operation_outcome::reconnect_only_after_uncertain_dispatch
    let unavailable = reconnect_after_dispatch(DispatchCompletion::OutcomeUnavailable);
    assert(unavailable);
    let complete = reconnect_after_dispatch(DispatchCompletion::Complete);
    assert(!complete);
    let failed = reconnect_after_dispatch(DispatchCompletion::Failed);
    assert(!failed);
    let reconnect = reconnect_after_dispatch(completion);
    assert(reconnect <==> completion is DeliveryAmbiguous || completion is OutcomeUnavailable);
}

pub fn check_runtime_refusal<D>(detail: D, funded: bool) {
    let local = runtime_refusal(false, 21u64);
    assert(local == RuntimeRefusal::PreWrite(21u64)); // checks runtime_refusal_rule with operation_outcome_client::check_runtime_refusal in operation_outcome::runtime_refusal_preserves_the_funding_and_detail
    let resolve = runtime_refusal(true, 32u64);
    assert(resolve == RuntimeRefusal::ResolveFunded(32u64));
    let observed = runtime_refusal(funded, &detail);
    assert(match observed { RuntimeRefusal::ResolveFunded(value) => funded && value == &detail,
        RuntimeRefusal::PreWrite(value) => !funded && value == &detail });
}

pub fn check_retain_reconnect_writer(input: WriterInput) {
    let settings = retain_reconnect_writer(WriterInput::Configure);
    assert(settings); // checks retain_reconnect_writer_rule with operation_outcome_client::check_retain_reconnect_writer in operation_outcome::reconnect_writer_is_retained_only_for_settings_and_context
    let context = retain_reconnect_writer(WriterInput::RefreshContext);
    assert(context);
    let unrelated = retain_reconnect_writer(WriterInput::Other);
    assert(!unrelated);
    let observed = retain_reconnect_writer(input);
    assert(observed <==> input is Configure || input is RefreshContext);
}

pub fn check_dispatch_writer<C, T>(command: C, trigger: T) {
    let scoped = dispatch_writer(WriterInput::Other, false, Some(&command), Some(&trigger));
    assert(match scoped { DispatchWriter::Command(authority) => authority == &command, _ => false }); // checks dispatch_writer_rule with operation_outcome_client::check_dispatch_writer in operation_outcome::dispatch_writer_preserves_authority_order
    let funded = dispatch_writer(WriterInput::Configure, true, Some(&command), Some(&trigger));
    assert(funded is Funded);
    let settings = dispatch_writer(WriterInput::Configure, false, Some(&command), Some(&trigger));
    assert(settings is Settings);
    let unscoped = dispatch_writer(WriterInput::Other, false, None::<u64>, None::<u64>);
    assert(unscoped is Default);
}

pub fn check_settlement_effect(revision: u64, reason: u64) {
    let ambiguous = SendClassification::Ambiguous(reason);
    let uncertain = settlement_effect(&ambiguous, SettlementIntent::ManagedContext(revision));
    assert(match uncertain { SettlementEffect::RequireRecovery(detail) => *detail == reason, _ => false }); // checks settlement_effect_rule with operation_outcome_client::check_settlement_effect in operation_outcome::settlement_preserves_exact_receipt_and_failure
    let confirmed = SendClassification::<u64>::Confirmed;
    let context = settlement_effect(&confirmed, SettlementIntent::ManagedContext(revision));
    assert(context == SettlementEffect::ObserveContext(revision));
    let settings = settlement_effect(&confirmed, SettlementIntent::Settings);
    assert(settings is ObserveSettings);
    let ordinary = settlement_effect(&confirmed, SettlementIntent::Other);
    assert(ordinary is ConfirmWrite);
    let refused = SendClassification::SourceDeferred(reason);
    let unwritten = settlement_effect(&refused, SettlementIntent::Settings);
    assert(match unwritten { SettlementEffect::FailBeforeWrite(detail) => *detail == reason, _ => false });
}

pub fn check_adapter_reply(detail: u64, error: u64) {
    let configured = classify_adapter_reply(WriterInput::Configure, AdapterReply::<u64, u64>::Unsupported(detail));
    assert(match configured { SendClassification::Rejected(SendDetail::Message(value)) => value == detail, _ => false }); // checks classify_adapter_reply_rule with operation_outcome_client::check_adapter_reply in operation_outcome::writer_reply_preserves_rejection_and_deferral
    let ordinary = classify_adapter_reply(WriterInput::Other, AdapterReply::<u64, u64>::Unsupported(detail));
    assert(match ordinary { SendClassification::PreWrite(SendDetail::Unsupported(value)) => value == detail, _ => false });
    let uncertain = classify_adapter_reply(WriterInput::RefreshContext, AdapterReply::<u64, u64>::Ambiguous(error));
    assert(match uncertain { SendClassification::Ambiguous(SendDetail::Adapter(value)) => value == error, _ => false });
    let deferred = classify_adapter_reply(WriterInput::Other, AdapterReply::<u64, u64>::AuthorityUnavailable(detail));
    assert(match deferred { SendClassification::SourceDeferred(SendDetail::Message(value)) => value == detail, _ => false });
}

pub fn check_settlement_plan(reason: u64) {
    let source = SendClassification::SourceDeferred(reason);
    let deferred = settlement_plan(&source);
    assert(deferred.rollback is Deferred); // checks settlement_plan_rule with operation_outcome_client::check_settlement_plan in operation_outcome::settlement_preserves_exact_receipt_and_failure
    assert(deferred.reply is Unwritten);
    assert(deferred.result == Err(SettledFailure::Unavailable));
    assert(match deferred.detail { Some(value) => *value == reason, None => false });
    let source = SendClassification::Ambiguous(reason);
    let ambiguous = settlement_plan(&source);
    assert(ambiguous.rollback == Rollback::None && ambiguous.reply is Ambiguous && ambiguous.result == Err(SettledFailure::Ambiguous));
    let source = SendClassification::Rejected(reason);
    let invalid = settlement_plan(&source);
    assert(invalid.rollback is PreWrite && invalid.result == Err(SettledFailure::InvalidRequest));
    let source = SendClassification::<u64>::Confirmed;
    let confirmed = settlement_plan(&source);
    assert(confirmed.reply is Confirmed && confirmed.detail is None && confirmed.result is Ok);
}

pub fn check_durable_outcome(sequence: u64, stored: Option<StoredOutcome<'_>>, reply: WriteReply) {
    let recovery = StoredOutcome { sequence: 7, delivery: AgentOperationDelivery::RecoveryRequired, detail: Some("held") };
    let exact = durable_outcome(7, Some(recovery), WriteReply::Confirmed);
    assert(exact is ApplyReply); // checks durable_outcome_rule with operation_outcome_client::check_durable_outcome in operation_outcome::operation_outcome_requires_exact_sequence
    let separate = durable_outcome(8, Some(recovery), WriteReply::Confirmed);
    assert(separate is Replaced);
    let held = durable_outcome(7, Some(recovery), WriteReply::Unwritten);
    assert(match held { Outcome::Recovering(Some(detail)) => detail@ == "held"@, _ => false });
    let outcome = durable_outcome(sequence, stored, reply);
    assert(outcome is Replaced <==> stored is None || stored->Some_0.sequence != sequence);
    assert(outcome is ApplyReply && stored->Some_0.delivery is RecoveryRequired ==> reply is Confirmed);
}

pub fn check_settled_receipt_fields(operation: u64, turn: u64, delivery: AgentOperationDelivery) {
    let observed = settled_receipt_fields(operation, Some((turn, delivery)));
    assert(observed == Some((operation, turn, delivery))); // checks settled_receipt_fields_rule with operation_outcome_client::check_settled_receipt_fields in operation_outcome::settlement_receipt_keeps_requested_sequence_and_retained_coordinates
    let exact = settled_receipt_fields(71, Some((19, AgentOperationDelivery::ExecutionObserved)));
    assert(exact == Some((71, 19, AgentOperationDelivery::ExecutionObserved)));
    let missing = settled_receipt_fields(71, None);
    assert(missing is None);
}

}
