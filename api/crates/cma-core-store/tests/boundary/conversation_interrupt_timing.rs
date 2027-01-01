use cma_core_store::conversation_interrupt_timing::{classify_write_admission, rules::*};
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{agent_io::CommandClaim, AgentLogKind, AgentOperationDelivery, AgentOperationKind},
    AgentId,
};

#[test]
fn only_a_claimed_first_interrupt_fence_selects_interrupt_admission() {
    let claim = CommandClaim {
        agent_id: AgentId("admission-agent".into()),
        command_id: AgentCommandId::generate(),
        holder: "fixture-holder".into(),
        fence: 1,
    };
    let fence = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 8,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::DispatchFenced,
    };
    let other = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 8,
        operation: AgentOperationKind::UpdateSettings,
        state: AgentOperationDelivery::DispatchFenced,
    };
    assert_eq!(
        classify_write_admission(Some(&claim), Some(&fence)).0,
        "agent_interrupt"
    );
    assert_eq!(
        classify_write_admission(None, Some(&fence)).0,
        "agent_conversation"
    );
    assert_eq!(
        classify_write_admission(Some(&claim), None).0,
        "agent_conversation"
    );
    assert_eq!(
        classify_write_admission(Some(&claim), Some(&other)).0,
        "agent_conversation"
    );
}

#[test]
fn only_backoff_to_member_admission_counts_an_attempt() {
    assert!(retry_attempt(Stage::Backoff, Stage::MemberAdmission));
    assert!(!retry_attempt(Stage::Adoption, Stage::MemberAdmission));
    assert!(!retry_attempt(Stage::Backoff, Stage::Transaction));
}

#[test]
fn only_write_conflict_counts_as_contention() {
    assert!(write_conflict(Some(112)));
    assert!(!write_conflict(Some(50)));
    assert!(!write_conflict(None));
}

#[test]
fn only_retryable_write_conflict_is_reported_as_aborted() {
    assert!(reports_aborted_write(true, Some(112)));
    assert!(!reports_aborted_write(false, Some(112)));
    assert!(!reports_aborted_write(true, Some(50)));
    assert!(!reports_aborted_write(true, None));
}

#[test]
fn fast_success_is_silent_and_failures_are_recorded() {
    assert_eq!(record(true, 99), Record::Skip);
    assert_eq!(record(true, 100), Record::Committed);
    assert_eq!(record(false, 0), Record::Uncommitted);
    assert_eq!(record(false, 100), Record::Uncommitted);
}

#[tokio::test(start_paused = true)]
async fn an_unfinished_interrupt_reports_its_outcome_and_stage_times() {
    use cma_core_store::conversation_interrupt_timing::Timing;
    use layer2_core::sandbox::store::SandboxStoreError;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tracing::{
        field::{Field, Visit},
        span::{Attributes, Id, Record as SpanRecord},
        Event, Metadata, Subscriber,
    };

    #[derive(Default)]
    struct Fields(BTreeMap<&'static str, String>);
    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0.insert(field.name(), format!("{value:?}"));
        }
    }
    #[derive(Clone, Default)]
    struct Events(Arc<Mutex<Vec<BTreeMap<&'static str, String>>>>);
    impl Subscriber for Events {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.target() == layer2_core::sandbox::agent_io::INTERRUPT_TIMING_TARGET
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &SpanRecord<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    let events = Events::default();
    let _subscriber = tracing::subscriber::set_default(events.clone());
    // With a single subscriber, tracing asks only the thread that reaches an event first. Another
    // test can be first and switch the event off, so a second subscriber stays registered.
    let _second = tracing::Dispatch::new(Events::default());
    let claim = CommandClaim {
        agent_id: AgentId("timed-agent".into()),
        command_id: AgentCommandId("timed-command".into()),
        holder: "fixture-holder".into(),
        fence: 1,
    };
    for (result, outcome) in [
        (None, "cancelled"),
        (Some(Ok(())), "committed"),
        (Some(Err(SandboxStoreError::Conflict)), "conflict"),
        (
            Some(Err(SandboxStoreError::SequenceConflict)),
            "sequence_conflict",
        ),
        (
            Some(Err(SandboxStoreError::Unavailable("fixture".into()))),
            "unavailable",
        ),
        (Some(Err(SandboxStoreError::NotFound)), "failed"),
    ] {
        let mut timing = Timing::new(Some(&claim));
        tokio::time::advance(Duration::from_millis(40)).await;
        timing.enter(Stage::Backoff);
        tokio::time::advance(Duration::from_millis(60)).await;
        timing.enter(Stage::MemberAdmission);
        tokio::time::advance(Duration::from_millis(5)).await;
        if let Some(result) = &result {
            timing.finish(result);
        }
        drop(timing);
        let recorded = std::mem::take(&mut *events.0.lock().unwrap());
        let [event] = recorded.as_slice() else {
            panic!("one record for each timed claim, got {}", recorded.len());
        };
        for (field, value) in [
            ("command_id", "timed-command"),
            ("outcome", &format!("{outcome:?}")),
            ("last_stage", "MemberAdmission"),
            ("total_us", "105000"),
            ("prepare_fleet_log_us", "40000"),
            ("backoff_us", "60000"),
            ("member_admission_us", "5000"),
            ("transaction_us", "0"),
            ("attempts", "1"),
            ("write_conflicts", "0"),
        ] {
            assert_eq!(event[field], value, "{outcome} {field}");
        }
    }

    // An ordinary write has no claim and leaves no record.
    let mut untimed = Timing::new(None);
    untimed.enter(Stage::Transaction);
    tokio::time::advance(Duration::from_secs(1)).await;
    untimed.finish(&Err::<(), _>(SandboxStoreError::Conflict));
    drop(untimed);
    assert!(events.0.lock().unwrap().is_empty());
}
