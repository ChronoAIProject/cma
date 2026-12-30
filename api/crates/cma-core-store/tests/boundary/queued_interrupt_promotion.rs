use cma_core_store::queued_interrupt_promotion::{competing_filter, retained, rules::*};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Bson};

#[test]
fn promotion_requires_matching_sidecar_presence() {
    assert_eq!(sidecar(Some(7), Some(11)), Sidecar::Check(7, 11));
    assert_eq!(sidecar(None::<u64>, Some(11)), Sidecar::Conflict);
    assert_eq!(sidecar(Some(7), None::<u64>), Sidecar::Conflict);
    assert!(retained(&doc! {}, None).unwrap().is_none());
    assert!(matches!(
        retained(&doc! {"queued_interrupt": Bson::Null}, None),
        Err(CommandLedgerError::IdempotencyConflict)
    ));
}

#[test]
fn retained_promotion_requires_the_exact_source_coordinates() {
    let source = Source {
        response: "res",
        command: "cmd",
        revision: 7,
    };
    assert!(source_identity(
        ExpectedSource(source),
        RetainedSource(source)
    ));
    for changed in [
        Source {
            response: "different",
            ..source
        },
        Source {
            command: "different",
            ..source
        },
        Source {
            revision: 8,
            ..source
        },
    ] {
        assert!(!source_identity(
            ExpectedSource(source),
            RetainedSource(changed)
        ));
    }
}

#[test]
fn missing_retained_source_is_distinct_from_missing_fresh_source() {
    assert_eq!(source_read(None::<u64>, true), SourceRead::MissingRetained);
    assert_eq!(source_read(None::<u64>, false), SourceRead::MissingFresh);
    assert_eq!(source_read(Some(7), true), SourceRead::Retained(7));
    assert_eq!(source_read(Some(7), false), SourceRead::Fresh(7));
}

#[test]
fn competing_filter_pins_the_agent_incarnation_and_signed_turn() {
    let filter = competing_filter("agt", "created", 8).unwrap();
    assert_eq!(
        filter,
        doc! {
            "agent_id": "agt",
            "status": {"$in": ["admitted", "pending_startup", "queued", "running", "in_progress", "waiting_action"]},
            "record.receipt.admitted_at": {"$gte": "created"},
            "record.receipt.envelope.command.type": "message",
            "record.receipt.envelope.command.order.type": "interrupt_after_turn",
            "record.receipt.envelope.command.order.turn_sequence": Bson::Int64(8),
        }
    );
    assert!(matches!(
        competing_filter("agt", "created", i64::MAX as u64 + 1),
        Err(CommandLedgerError::Corrupt)
    ));
}
