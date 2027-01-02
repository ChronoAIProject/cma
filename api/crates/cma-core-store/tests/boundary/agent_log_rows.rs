use cma_core_store::{
    agent_log_codec::turn::LogEvent,
    agent_log_segments::output_record_rules::{
        output_fold_step, output_record_row, output_row_fits, output_rows, FoldStep, OutputKey,
        OutputRecordRow, RecordCase,
    },
    agent_log_storage::publication_admission::rules::counters_signed,
    conversation_interrupt_timing::rules::finished_outcome,
    store_error_name::store_error_name,
    work_schema::active_receiver_renewal::{
        renewal_update,
        rules::{expiry_terms, ExpiryTerm},
    },
};
use mongodb::bson::doc;

#[test]
fn each_store_error_has_its_own_name_and_interrupt_outcome() {
    assert_eq!(finished_outcome(Ok(())), "committed");
    let errors = super::store_errors::every_store_error();
    assert_eq!(errors.len(), 36);
    for (name, error) in errors {
        let named = store_error_name(&error);
        assert_eq!(format!("{named:?}"), name);
        let outcome = match name {
            "Conflict" => "conflict",
            "SequenceConflict" => "sequence_conflict",
            "Unavailable" => "unavailable",
            _ => "failed",
        };
        assert_eq!(finished_outcome(Err(named)), outcome, "{name}");
    }
}

#[test]
fn an_admission_needs_three_signed_counters() {
    for bits in 0..8_u8 {
        let signed = counters_signed(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        assert_eq!(signed, bits == 7, "{bits}");
    }
}

#[test]
fn the_new_expiry_has_three_terms() {
    assert_eq!(
        expiry_terms(70),
        (
            ExpiryTerm::Stored,
            ExpiryTerm::Requested(70),
            ExpiryTerm::ServerNowPlus(3_000)
        )
    );
    assert_eq!(
        renewal_update(70),
        vec![
            doc! { "$set": { "active_credential_receiver.expires_at_ms": { "$max": [
                "$active_credential_receiver.expires_at_ms",
                70_i64,
                { "$add": [{ "$toLong": "$$NOW" }, 3_000_i64] },
            ] } } }
        ]
    );
}

#[test]
fn an_output_row_keeps_its_kind_key_position_and_budget() {
    let last = i64::MAX as u64;
    let row = |kind, key, position| {
        Some(OutputRecordRow {
            kind,
            key,
            position,
        })
    };
    assert_eq!(
        output_record_row(RecordCase::TurnOutput(u64::MAX)),
        row("turn_output", OutputKey::Turn(u64::MAX), None)
    );
    let change = OutputKey::Change {
        turn: last,
        ordinal: 2,
    };
    assert_eq!(
        output_record_row(RecordCase::OutputChange((last, 2))),
        row("output_change", change, Some((i64::MAX, 2)))
    );
    assert_eq!(
        output_record_row(RecordCase::OutputChange((last + 1, 2))),
        None
    );
    assert_eq!(
        output_record_row(RecordCase::OutputChange((2, last + 1))),
        None
    );
    let tool = OutputKey::Tool {
        turn: 4,
        call: "call",
    };
    assert_eq!(
        output_record_row(RecordCase::ToolOutput((4, "call"))),
        row("tool_output", tool, None)
    );
    for other in [
        RecordCase::Turn,
        RecordCase::Message,
        RecordCase::Queued,
        RecordCase::Approval,
        RecordCase::Operation,
    ] {
        assert_eq!(output_record_row(other), None, "{other:?}");
    }
    assert!(output_row_fits(0) && output_row_fits(262_144) && !output_row_fits(262_145));
}

#[test]
fn an_entry_starts_skips_or_advances_the_index() {
    for index in [None, Some(7)] {
        let start = output_fold_step(LogEvent::TurnStarted(4), index);
        assert_eq!(start, FoldStep::Start);
        for event in [
            LogEvent::TurnCompleted(4),
            LogEvent::TurnFailed(4),
            LogEvent::TurnInterrupted(4),
            LogEvent::Stopped,
            LogEvent::Deleted,
            LogEvent::Other,
        ] {
            let next = index.map_or(FoldStep::Skip, FoldStep::Advance);
            assert_eq!(output_fold_step(event, index), next, "{event:?}");
        }
    }
    assert_eq!(output_rows(1, Some(2), Some(3)), [1, 2, 3]);
    assert_eq!(output_rows(1, Some(2), None), [1, 2]);
    assert_eq!(output_rows(1, None, Some(3)), [1, 3]);
    assert_eq!(output_rows(1, None, None), [1]);
}
