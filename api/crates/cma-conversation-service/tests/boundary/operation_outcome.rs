use cma_conversation_service::operation_outcome::rules::*;

#[test]
fn settlement_error_preserves_ordinary_log_capacity() {
    for origin in [SettlementOrigin::Operation, SettlementOrigin::FirstMessage] {
        assert_eq!(
            settlement_error_route(origin, ObservedSettlementError::MissingOrCorrupt("retained")),
            Ok("retained")
        );
        assert_eq!(
            settlement_error_route(origin, ObservedSettlementError::Other("unavailable")),
            Err("unavailable")
        );
    }
    let capacity = ObservedSettlementError::LogCapacity("log is full");
    assert_eq!(settlement_error_route(SettlementOrigin::Operation, capacity), Ok("log is full"));
    assert_eq!(settlement_error_route(SettlementOrigin::FirstMessage, capacity), Err("log is full"));
}

#[test]
fn reconnect_writer_is_retained_only_for_settings_and_context() {
    assert!(retain_reconnect_writer(WriterInput::Configure));
    assert!(retain_reconnect_writer(WriterInput::RefreshContext));
    assert!(!retain_reconnect_writer(WriterInput::Other));
}

#[test]
fn failure_detail_stops_at_the_last_complete_character() {
    assert_eq!(operation_failure_detail(""), "");
    assert_eq!(operation_failure_detail(" failed "), " failed ");

    let exact = format!("{}é", "a".repeat(4094));
    let longer = format!("{exact}!");
    assert_eq!(operation_failure_detail(&exact), exact);
    assert_eq!(operation_failure_detail(&longer), exact);

    let prefix = "a".repeat(4095);
    let split_character = format!("{prefix}🦀");
    assert_eq!(operation_failure_detail(&split_character), prefix);
}

#[test]
fn writer_reply_preserves_rejection_and_deferral() {
    for input in [WriterInput::Configure, WriterInput::RefreshContext] {
        assert!(matches!(
            classify_adapter_reply(input, AdapterReply::<&str, u64>::Unsupported("settings")),
            SendClassification::Rejected(SendDetail::Message("settings"))
        ));
    }
    assert!(matches!(
        classify_adapter_reply(WriterInput::Other, AdapterReply::<&str, u64>::Unsupported("input")),
        SendClassification::PreWrite(SendDetail::Unsupported("input"))
    ));
    assert!(matches!(
        classify_adapter_reply(WriterInput::Other, AdapterReply::<&str, u64>::AuthorityUnavailable("source")),
        SendClassification::SourceDeferred(SendDetail::Message("source"))
    ));
    assert!(matches!(
        classify_adapter_reply(WriterInput::Configure, AdapterReply::<&str, u64>::PreWrite(5)),
        SendClassification::PreWrite(SendDetail::Adapter(5))
    ));
    assert!(matches!(
        classify_adapter_reply(WriterInput::Other, AdapterReply::<&str, u64>::Ambiguous(7)),
        SendClassification::Ambiguous(SendDetail::Adapter(7))
    ));
    assert!(matches!(
        classify_adapter_reply(WriterInput::Other, AdapterReply::<&str, u64>::Confirmed),
        SendClassification::Confirmed
    ));
}

#[test]
fn settlement_preserves_exact_receipt_and_failure() {
    use SettlementEffect::*;
    use SettlementIntent::*;

    let confirmed = SendClassification::<&str>::Confirmed;
    assert_eq!(settlement_effect(&confirmed, Other), ConfirmWrite);
    assert_eq!(settlement_effect(&confirmed, Settings), ObserveSettings);
    assert_eq!(settlement_effect(&confirmed, ManagedContext(11)), ObserveContext(11));
    let ambiguous = SendClassification::Ambiguous("receipt unavailable");
    assert_eq!(
        settlement_effect(&ambiguous, ManagedContext(11)),
        RequireRecovery(&"receipt unavailable")
    );
    for (refusal, expected) in [
        (SendClassification::SourceDeferred("deferred"), "deferred"),
        (SendClassification::Rejected("rejected"), "rejected"),
        (SendClassification::PreWrite("unwritten"), "unwritten"),
    ] {
        assert_eq!(settlement_effect(&refusal, Settings), FailBeforeWrite(&expected));
    }
    let source = SendClassification::SourceDeferred("source unavailable");
    let deferred = settlement_plan(&source);
    assert_eq!(deferred.reply, WriteReply::Unwritten);
    assert_eq!(deferred.rollback, Rollback::Deferred);
    assert_eq!(deferred.detail, Some(&"source unavailable"));
    assert_eq!(deferred.result, Err(SettledFailure::Unavailable));
    let ambiguous = settlement_plan(&ambiguous);
    assert_eq!(ambiguous.rollback, Rollback::None);
    assert_eq!(ambiguous.result, Err(SettledFailure::Ambiguous));
    let confirmed = settlement_plan(&confirmed);
    assert_eq!(confirmed.reply, WriteReply::Confirmed);
    assert_eq!(confirmed.rollback, Rollback::None);
    assert_eq!(confirmed.detail, None);
    assert_eq!(confirmed.result, Ok(()));
}

#[test]
fn dispatch_writer_preserves_authority_order() {
    let command = Some("command proof");
    let trigger = Some("trigger proof");
    assert_eq!(dispatch_writer(WriterInput::Configure, true, command, trigger), DispatchWriter::Funded);
    assert_eq!(dispatch_writer(WriterInput::Configure, false, command, trigger), DispatchWriter::Settings);
    assert_eq!(dispatch_writer(WriterInput::RefreshContext, false, command, trigger), DispatchWriter::ManagedContext);
    assert_eq!(dispatch_writer(WriterInput::Other, false, command, trigger), DispatchWriter::Command("command proof"));
    assert_eq!(dispatch_writer(WriterInput::Other, false, None::<&str>, trigger), DispatchWriter::Trigger("trigger proof"));
    assert_eq!(dispatch_writer(WriterInput::Other, false, None::<&str>, None::<&str>), DispatchWriter::Default);
}

#[test]
fn operation_outcome_requires_exact_sequence() {
    let recovery = StoredOutcome {
        sequence: 7,
        delivery: AgentOperationDelivery::RecoveryRequired,
        detail: Some("held"),
    };
    assert_eq!(durable_outcome(7, None, WriteReply::Confirmed), Outcome::Replaced);
    assert_eq!(durable_outcome(8, Some(recovery), WriteReply::Confirmed), Outcome::Replaced);
    assert_eq!(durable_outcome(7, Some(recovery), WriteReply::Confirmed), Outcome::ApplyReply);
    assert_eq!(durable_outcome(7, Some(recovery), WriteReply::Ambiguous), Outcome::Recovering(Some("held")));
    let unwritten = StoredOutcome { delivery: AgentOperationDelivery::PreWriteFailed, ..recovery };
    assert_eq!(durable_outcome(7, Some(unwritten), WriteReply::Confirmed), Outcome::Unwritten(Some("held")));
    let observed = StoredOutcome { delivery: AgentOperationDelivery::ExecutionObserved, ..recovery };
    assert_eq!(durable_outcome(7, Some(observed), WriteReply::Unwritten), Outcome::AlreadyWritten);
    let lost = StoredOutcome { delivery: AgentOperationDelivery::RuntimeLost, ..recovery };
    assert_eq!(durable_outcome(7, Some(lost), WriteReply::Ambiguous), Outcome::ApplyReply);
}

#[test]
fn reconnect_only_after_uncertain_dispatch() {
    use cma_conversation_service::operation_outcome::rules::{
        reconnect_after_dispatch, DispatchCompletion,
    };

    assert!(reconnect_after_dispatch(DispatchCompletion::DeliveryAmbiguous));
    assert!(reconnect_after_dispatch(DispatchCompletion::OutcomeUnavailable));
    assert!(!reconnect_after_dispatch(DispatchCompletion::Complete));
    assert!(!reconnect_after_dispatch(DispatchCompletion::Failed));
}

#[test]
fn runtime_refusal_preserves_the_funding_and_detail() {
    use cma_conversation_service::operation_outcome::rules::{runtime_refusal, RuntimeRefusal};

    assert_eq!(
        runtime_refusal(false, String::from("no current writer")),
        RuntimeRefusal::PreWrite(String::from("no current writer")),
    );
    assert_eq!(
        runtime_refusal(true, String::from("runtime capability changed")),
        RuntimeRefusal::ResolveFunded(String::from("runtime capability changed")),
    );
}

#[test]
fn settlement_receipt_keeps_requested_sequence_and_retained_coordinates() {
    let observed = Some((19, AgentOperationDelivery::ExecutionObserved));
    assert_eq!(
        settled_receipt_fields(71, observed),
        Some((71, 19, AgentOperationDelivery::ExecutionObserved)),
    );
    let confirmed = Some((13, AgentOperationDelivery::WriteConfirmed));
    assert_eq!(
        settled_receipt_fields(u64::MAX, confirmed),
        Some((u64::MAX, 13, AgentOperationDelivery::WriteConfirmed)),
    );
    assert_eq!(settled_receipt_fields(71, None), None);
}
