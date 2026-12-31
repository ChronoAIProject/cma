use cma_core_store::agent_log_codec::{log_event, read_entry, turn_log_document};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::Bson;

fn log_entry(seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_turn".into()),
        seq,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind,
    }
}

#[test]
fn writing_turn_coordinates_keeps_cursor_error_and_closing_order() {
    let mut active = Some(5);
    let wrong_start = log_entry(
        7,
        AgentLogKind::TurnStarted {
            turn_sequence: 8,
            model: None,
            origin_key: None,
        },
    );
    assert_eq!(
        turn_log_document(&wrong_start, &mut active),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(active, Some(5));

    let valid_start = log_entry(
        7,
        AgentLogKind::TurnStarted {
            turn_sequence: 7,
            model: None,
            origin_key: None,
        },
    );
    let mut previous = Some(5);
    let start_row = turn_log_document(&valid_start, &mut previous).unwrap();
    assert_eq!(start_row.get_str("turn_id").unwrap(), "7");
    assert_eq!(start_row.get_i64("seq_no").unwrap(), 1);
    assert_eq!(read_entry(&start_row).unwrap(), valid_start);
    assert_eq!(previous, Some(7));

    let too_early = log_entry(4, AgentLogKind::Deleted);
    assert_eq!(
        turn_log_document(&too_early, &mut active),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(active, Some(5));

    let close = log_entry(7, AgentLogKind::TurnCompleted { turn_sequence: 5 });
    let row = turn_log_document(&close, &mut active).unwrap();
    assert_eq!(row.get_str("turn_id").unwrap(), "5");
    assert_eq!(row.get_i64("seq_no").unwrap(), 3);
    assert_eq!(read_entry(&row).unwrap(), close);
    assert_eq!(active, None);

    active = Some(0);
    let above_signed_ordinal = log_entry(i64::MAX as u64, AgentLogKind::Deleted);
    assert_eq!(
        turn_log_document(&above_signed_ordinal, &mut active),
        Err(SandboxStoreError::Corrupt(
            "turn log sequence exceeds the BSON integer range".into(),
        ))
    );
    assert_eq!(active, Some(0));

    active = Some(u64::MAX);
    let signed_sequence_refusal = log_entry(u64::MAX, AgentLogKind::Deleted);
    assert_eq!(
        turn_log_document(&signed_sequence_refusal, &mut active),
        Err(SandboxStoreError::Corrupt(
            "agent log sequence exceeds the BSON integer range".into(),
        ))
    );
    assert_eq!(active, Some(u64::MAX));
}

#[test]
fn reading_turn_coordinates_keeps_the_unindexed_legacy_path() {
    let entry = log_entry(7, AgentLogKind::TurnCompleted { turn_sequence: 5 });
    let mut active = Some(5);
    let row = turn_log_document(&entry, &mut active).unwrap();

    let mut narrow_ordinal = row.clone();
    narrow_ordinal.insert("seq_no", 3_i32);
    assert_eq!(read_entry(&narrow_ordinal).unwrap(), entry);

    let mut wrong_terminal = row.clone();
    wrong_terminal.insert("turn_id", "4");
    wrong_terminal.insert("seq_no", 4_i64);
    assert_eq!(
        read_entry(&wrong_terminal),
        Err(SandboxStoreError::SequenceConflict)
    );

    for malformed in ["05", "+5", "0", "18446744073709551616"] {
        let mut indexed = row.clone();
        indexed.insert("turn_id", malformed);
        assert_eq!(
            read_entry(&indexed),
            Err(SandboxStoreError::SequenceConflict)
        );
        indexed.insert("seq_no", Bson::Null);
        assert_eq!(read_entry(&indexed).unwrap(), entry);
        indexed.remove("seq_no");
        assert_eq!(read_entry(&indexed).unwrap(), entry);
    }

    let mut first_without_start = row;
    first_without_start.insert("turn_id", "7");
    first_without_start.insert("seq_no", 1_i64);
    assert_eq!(
        read_entry(&first_without_start),
        Err(SandboxStoreError::SequenceConflict)
    );
}

#[test]
fn each_stored_event_keeps_its_turn_meaning() {
    use layer2_core::sandbox::TypedFailure;

    // A turn ending closes the cursor and is readable only in its own turn. Stop and Delete end any turn.
    for (kind, own_turn_only, next) in [
        (AgentLogKind::TurnCompleted { turn_sequence: 5 }, true, None),
        (
            AgentLogKind::TurnFailed {
                turn_sequence: 5,
                failure: TypedFailure {
                    class: "fixture".into(),
                    detail: "fixture".into(),
                },
            },
            true,
            None,
        ),
        (
            AgentLogKind::TurnInterrupted { turn_sequence: 5 },
            true,
            None,
        ),
        (
            AgentLogKind::Stopped {
                reason: "owner".into(),
            },
            false,
            None,
        ),
        (AgentLogKind::Deleted, false, None),
    ] {
        let entry = log_entry(8, kind);
        for (turn, ordinal, readable) in [(5, 4, true), (4, 5, !own_turn_only)] {
            let mut active = Some(turn);
            let row = turn_log_document(&entry, &mut active).unwrap();
            assert_eq!(active, next);
            assert_eq!(row.get_str("turn_id").unwrap(), turn.to_string());
            assert_eq!(row.get_i64("seq_no").unwrap(), ordinal);
            let expected = if readable {
                Ok(entry.clone())
            } else {
                Err(SandboxStoreError::SequenceConflict)
            };
            assert_eq!(read_entry(&row), expected);
        }
    }
}

#[test]
fn every_stored_event_kind_keeps_its_own_name_and_turn() {
    super::agent_log_events::assert_names(
        |event| format!("{:?}", log_event(event)),
        &[
            ("TurnStarted", "TurnStarted(11)"),
            ("TurnCompleted", "TurnCompleted(13)"),
            ("TurnFailed", "TurnFailed(14)"),
            ("TurnInterrupted", "TurnInterrupted(15)"),
            ("Stopped", "Stopped"),
            ("Deleted", "Deleted"),
        ],
        "Other",
    );
}
