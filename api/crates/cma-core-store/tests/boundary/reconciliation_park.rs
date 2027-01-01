use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER;
use cma_core_store::agent_commands::reconciliation_filter::{active, blocks_discovery};
use cma_core_store::agent_commands::reconciliation_park::{
    retry_plan::*, unchecked_predecessor_park, write_plan::*,
};
use cma_core_store::agent_commands::reconciliation_reason::Reason;
use mongodb::bson::doc;

#[test]
fn legacy_park_requires_the_original_unchecked_reason() {
    let reason = "stop_response_turn_changed";
    let mut command = doc! {
        "revision": 7_i64,
        RECONCILIATION_MARKER: {
            "version": 1_i32,
            "command_revision": 7_i64,
            "reason": reason,
            "parked": true,
        },
    };
    assert!(unchecked_predecessor_park(&command));

    {
        let marker = command.get_document_mut(RECONCILIATION_MARKER).unwrap();
        marker.insert("stop_response_failure_checked", true);
        marker.insert(
            "stop_response_recheck_reason",
            "stop_response_source_settled",
        );
    }
    assert!(unchecked_predecessor_park(&command));

    command
        .get_document_mut(RECONCILIATION_MARKER)
        .unwrap()
        .insert("stop_response_recheck_reason", reason);
    assert!(!unchecked_predecessor_park(&command));

    {
        let marker = command.get_document_mut(RECONCILIATION_MARKER).unwrap();
        marker.insert("parked", false);
        marker.remove("stop_response_failure_checked");
    }
    assert!(!unchecked_predecessor_park(&command));

    let marker = command.get_document_mut(RECONCILIATION_MARKER).unwrap();
    marker.insert("parked", true);
    marker.insert("command_revision", 6_i64);
    assert!(!unchecked_predecessor_park(&command));
}

#[test]
fn reconciliation_selection_keeps_reason_priority_across_both_fields() {
    use cma_core_store::agent_commands::reconciliation_park::stop_response_recheck;

    for (current, retained, result) in [
        (
            "stop_response_turn_changed",
            "stop_response_runtime_replaced",
            Some("stop_response_runtime_replaced"),
        ),
        (
            "stop_response_source_settled",
            "stop_response_turn_changed",
            Some("stop_response_turn_changed"),
        ),
        (
            "invalid_evidence",
            "stop_response_source_settled",
            Some("stop_response_source_settled"),
        ),
        ("invalid_evidence", "missing_evidence", None),
    ] {
        let command = doc! {
            "revision": 7_i64,
            RECONCILIATION_MARKER: {
                "version": 1_i32,
                "command_revision": 7_i64,
                "reason": current,
                "stop_response_recheck_reason": retained,
            },
        };
        assert_eq!(
            stop_response_recheck(&command).map(|reason| reason.code()),
            result
        );
    }
}

#[test]
fn stored_park_disposition_keeps_current_marker_and_typed_retry() {
    use cma_core_store::agent_commands::reconciliation_park::{blocked, parked, requires_review};
    use mongodb::bson::{Bson, DateTime};

    for (revision, permanent, reason, expiry, expect_blocked, expect_parked, expect_review) in [
        (
            7,
            true,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MIN)),
            true,
            true,
            true,
        ),
        (7, true, "missing_evidence", Bson::Null, true, true, false),
        (
            7,
            false,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MAX)),
            true,
            false,
            false,
        ),
        (
            7,
            false,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MIN)),
            false,
            false,
            false,
        ),
        (
            7,
            false,
            "invalid_evidence",
            Bson::Int64(i64::MAX),
            false,
            false,
            false,
        ),
        (
            6,
            true,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MAX)),
            false,
            false,
            false,
        ),
    ] {
        let row = doc! {
            "revision": 7_i64,
            RECONCILIATION_MARKER: {
                "version": 1_i32,
                "command_revision": revision as i64,
                "parked": permanent,
                "reason": reason,
                "retry_after": expiry,
            },
        };
        assert_eq!(
            (blocked(&row), parked(&row), requires_review(&row)),
            (expect_blocked, expect_parked, expect_review)
        );
    }
}

#[test]
fn marker_keeps_exact_bson_revision_and_dispatch() {
    use cma_core_store::agent_commands::reconciliation_park::parked;
    use mongodb::bson::Bson;

    let mut row = doc! {
        "revision": 7_i64,
        "record": { "work": { "dispatch": { "operation_sequence": 3_i64 } } },
        RECONCILIATION_MARKER: {
            "version": 1_i32,
            "command_revision": 7_i64,
            "operation_sequence": 3_i64,
            "parked": true,
        },
    };
    assert!(parked(&row));
    for version in [Bson::Int64(1), Bson::Int32(2), Bson::Null] {
        let mut copy = row.clone();
        copy.get_document_mut(RECONCILIATION_MARKER)
            .unwrap()
            .insert("version", version);
        assert!(!parked(&copy));
    }
    let marker = row.get_document_mut(RECONCILIATION_MARKER).unwrap();
    marker.insert("operation_sequence", 3_i32);
    assert!(!parked(&row));
    row.remove("record");
    assert!(!parked(&row));
    let marker = row.get_document_mut(RECONCILIATION_MARKER).unwrap();
    marker.remove("operation_sequence");
    marker.insert("command_revision", Bson::Null);
    assert!(!parked(&row));
    row.remove("revision");
    assert!(parked(&row));
    row.get_document_mut(RECONCILIATION_MARKER)
        .unwrap()
        .remove("command_revision");
    assert!(!parked(&row));
}

#[test]
fn marker_preserves_original_custody() {
    use mongodb::bson::Bson;
    let revision = Bson::Int64(12);
    let sequence = Bson::Int32(4);
    let retained = Reason::StopResponseSourceSettled;
    let make = |reason, command, revision, sequence| {
        park_marker(ParkMarkerInput {
            id: "park-8",
            reason,
            command,
            agent: Some("agt-current"),
            revision,
            fallback_revision: &Bson::Null,
            sequence,
            source: "fixture",
            retained_target_loss: Some(retained),
        })
    };
    let checked = make(
        Reason::StopResponseTurnChanged,
        Some("command"),
        Some(&revision),
        Some(&sequence),
    );
    assert_eq!(
        (
            checked.version,
            checked.id,
            checked.command,
            checked.agent,
            checked.source
        ),
        (1_i32, "park-8", "command", Some("agt-current"), "fixture")
    );
    assert_eq!(checked.revision, &Bson::Int64(12));
    assert_eq!(checked.sequence, Some(&Bson::Int32(4)));
    assert!(checked.checked && checked.parked);
    assert!(matches!(
        checked.recheck,
        Some(Reason::StopResponseTurnChanged)
    ));
    let deferred = make(Reason::EvidenceRead, None, None, None);
    assert_eq!(
        (deferred.command, deferred.revision, deferred.sequence),
        ("", &Bson::Null, None)
    );
    assert!(!deferred.checked && !deferred.parked);
    assert!(matches!(
        deferred.recheck,
        Some(Reason::StopResponseSourceSettled)
    ));
}

#[test]
fn park_update_uses_server_time_and_one_minute() {
    let stored = doc! {"reason":"evidence_read", "parked":false};
    let deferred = park_clock_update(Reason::EvidenceRead, &stored);
    assert_eq!(
        deferred.marker,
        &doc! {"reason":"evidence_read", "parked":false}
    );
    assert_eq!(deferred.server_time, "$$NOW");
    assert_eq!(deferred.retry_minutes, Some(1_i32));
    assert_eq!(
        park_clock_update(Reason::InvalidEvidence, &stored).retry_minutes,
        None
    );
}

#[test]
fn park_snapshot_and_dispatch_keep_exact_storage_inputs() {
    use mongodb::bson::Bson;
    let row = doc! {"_id":"command", "revision":8_i64};
    let dispatch = doc! {"operation_sequence":5_i64};
    let snapshot = park_exact_snapshot(&row, row.get("_id")).unwrap();
    assert_eq!(snapshot.row, &doc! {"_id":"command", "revision":8_i64});
    assert_eq!(snapshot.id, &Bson::String("command".into()));
    assert!(park_exact_snapshot::<_, Bson>(&row, None).is_none());
    assert_eq!(park_dispatch_path(), ("record", "work", "dispatch"));
    let select =
        park_dispatch_write(row.get("_id"), Some(8_i64), Some("claimed"), &dispatch).unwrap();
    assert_eq!(
        (
            select.command,
            select.revision,
            select.status,
            select.dispatch
        ),
        (
            &Bson::String("command".into()),
            8_i64,
            "claimed",
            &doc! {"operation_sequence":5_i64}
        )
    );
    assert!(park_dispatch_write(row.get("_id"), None, Some("claimed"), &dispatch).is_none());
}

#[test]
fn park_exact_filter_keeps_only_the_unchecked_exception() {
    assert_eq!(park_filter_mode(None), ParkFilterMode::CurrentDispatch);
    assert_eq!(
        park_filter_mode(Some(Reason::StopResponseTurnChanged)),
        ParkFilterMode::ExactRetainedRow
    );
    assert!(park_exclude_active(None));
    assert!(!park_exclude_active(Some(Reason::StopResponseTurnChanged)));
}

#[test]
fn park_write_requires_exactly_one_modification() {
    assert_eq!(
        park_dependency_increment(),
        ("command_reconciliation_fence", 1_i64)
    );
    assert!(!park_modified_once(0));
    assert!(park_modified_once(1));
    assert!(!park_modified_once(2));
    assert!(!park_modified_once(u64::MAX));
}

#[test]
fn permanent_park_fences_agent_then_lane_then_command() {
    let permanent = park_write_order(Reason::InvalidEvidence, &7, Some(&8), Some(&9));
    assert!(matches!(
        permanent,
        [
            Some(ParkWrite::FenceAgent(&8)),
            Some(ParkWrite::FenceLane(&9)),
            Some(ParkWrite::WriteCommand(&7))
        ]
    ));
    let missing_lane = park_write_order(Reason::StopResponseRuntimeReplaced, &7, Some(&8), None);
    assert!(matches!(
        missing_lane,
        [
            Some(ParkWrite::FenceAgent(&8)),
            None,
            Some(ParkWrite::WriteCommand(&7))
        ]
    ));
    let deferred = park_write_order(Reason::EvidenceRead, &7, Some(&8), Some(&9));
    assert!(matches!(
        deferred,
        [None, None, Some(ParkWrite::WriteCommand(&7))]
    ));
}

#[test]
fn park_evidence_restores_only_after_fencing_the_exact_row() {
    let record = doc! {"_id":"agent:42", "seq":42_i64, "kind":"snapshot"};
    let steps = park_evidence_write_order(&record, "agent:42");
    assert!(matches!(steps, [
        ParkEvidenceWrite::Fence { row, field: "command_reconciliation_evidence_fence" },
        ParkEvidenceWrite::Restore { id: "agent:42", field: "command_reconciliation_evidence_fence" },
    ] if row == &doc! {"_id":"agent:42", "seq":42_i64, "kind":"snapshot"}));
}

#[test]
fn park_keeps_the_retained_reason_on_malformed_rows() {
    assert!(matches!(
        park_malformed_reason(None),
        Reason::MalformedEnvelope
    ));
    assert!(matches!(
        park_malformed_reason(Some(Reason::StopResponseRuntimeReplaced)),
        Reason::InvalidEvidence
    ));
    assert!(park_confirmation(None).is_none());
    let checked = park_confirmation(Some(Reason::StopResponseSourceSettled)).unwrap();
    assert!(checked.checked);
    assert!(matches!(
        checked.retained_reason,
        Reason::StopResponseSourceSettled
    ));
}

#[test]
fn park_readback_binds_both_ids_and_the_causal_limit() {
    let result = park_readback("command-1", "park-2");
    assert_eq!(
        (result.command, result.park_id, result.seconds),
        ("command-1", "park-2", 2)
    );
}

#[test]
fn retry_eligibility_and_reporting_preserve_original_dispositions() {
    assert!(park_retry_eligible(true, false));
    assert!(!park_retry_eligible(true, true));
    assert!(!park_retry_eligible(false, false));
    let receipt = doc! {"park_id":"park-2", "reason":"invalid_evidence", "parked":true};
    assert!(
        matches!(park_retry_without_authority(None, Some(&receipt)), ParkRetryRead::Display(r)
        if r == &doc! {"park_id":"park-2", "reason":"invalid_evidence", "parked":true})
    );
    assert!(matches!(
        park_retry_without_authority::<i32>(None, None),
        ParkRetryRead::Missing
    ));
    assert!(matches!(
        park_retry_without_authority(Some("token"), Some(&receipt)),
        ParkRetryRead::Unchanged
    ));
    assert!(matches!(
        park_retry_without_authority::<i32>(Some("token"), None),
        ParkRetryRead::Unchanged
    ));
}

#[test]
fn retry_binds_the_exact_displayed_command_and_agent() {
    let evidence = ParkRetryEvidence {
        marker: "park-2",
        command: &"command-1",
        command_revision: 7,
        dispatch: &Some("dispatch-6"),
        agent: &"agent-3",
        agent_revision: 10,
        runtime_generation: Some(11),
    };
    assert_eq!(
        serde_json::to_string(&park_retry_identity(evidence)).unwrap(),
        r#"["park-2","command-1",7,"dispatch-6","agent-3",10,11]"#
    );
}

#[test]
fn retry_removes_or_retains_only_after_fencing_the_agent() {
    assert!(matches!(
        park_retry_action("token", None, &42, &7, None),
        ParkRetryAction::ShowToken("token")
    ));
    assert!(matches!(
        park_retry_action("token", Some("stale"), &42, &7, None),
        ParkRetryAction::Refuse
    ));
    assert!(matches!(
        park_retry_action("token", Some("token"), &42, &7, None),
        ParkRetryAction::Requeue {
            effects: [
                ParkRetryEffect::FenceAgent(&42),
                ParkRetryEffect::UpdateCommand {
                    row: &7,
                    update: ParkRetryUpdate::RemoveMarker
                },
            ]
        }
    ));
    assert!(matches!(
        park_retry_action(
            "token",
            Some("token"),
            &42,
            &7,
            Some(Reason::StopResponseTurnChanged)
        ),
        ParkRetryAction::Requeue {
            effects: [
                ParkRetryEffect::FenceAgent(&42),
                ParkRetryEffect::UpdateCommand {
                    row: &7,
                    update: ParkRetryUpdate::RetainRecheck(Reason::StopResponseTurnChanged)
                },
            ]
        }
    ));
}

#[test]
fn active_marker_expression_keeps_every_condition() {
    assert_eq!(
        active(),
        doc! {"$and": [
            {"$eq": ["$command_reconciliation_block_v1.version", 1_i32]},
            {"$eq": [
                {"$ifNull": ["$command_reconciliation_block_v1.command_revision", null]},
                {"$ifNull": ["$revision", null]},
            ]},
            {"$or": [
                {"$eq": [{"$type": "$command_reconciliation_block_v1.operation_sequence"}, "missing"]},
                {"$eq": [
                    "$command_reconciliation_block_v1.operation_sequence",
                    "$record.work.dispatch.operation_sequence",
                ]},
            ]},
            {"$or": [
                {"$eq": ["$command_reconciliation_block_v1.parked", true]},
                {"$gt": ["$command_reconciliation_block_v1.retry_after", "$$NOW"]},
            ]},
        ]}
    );
}

#[test]
fn discovery_expression_excludes_only_the_unchecked_target_loss_park() {
    assert_eq!(
        blocks_discovery(),
        doc! {"$and": [active(), {"$not": [{"$and": [
            {"$eq": ["$command_reconciliation_block_v1.parked", true]},
            {"$in": ["$command_reconciliation_block_v1.reason", [
                "stop_response_runtime_replaced",
                "stop_response_turn_changed",
                "stop_response_source_settled",
            ]]},
            {"$or": [
                {"$ne": [
                    {"$ifNull": ["$command_reconciliation_block_v1.stop_response_failure_checked", false]},
                    true,
                ]},
                {"$ne": [
                    {"$ifNull": ["$command_reconciliation_block_v1.stop_response_recheck_reason", null]},
                    "$command_reconciliation_block_v1.reason",
                ]},
            ]},
        ]}]}]}
    );
}

#[test]
fn retry_needs_an_eligible_park_and_then_its_valid_cancellation() {
    assert!(park_retry_admitted(true, false, || Ok::<(), ()>(())));
    assert!(!park_retry_admitted(true, false, || Err(())));
    for (parked, terminal) in [(true, true), (false, false), (false, true)] {
        assert!(!park_retry_admitted(
            parked,
            terminal,
            || -> Result<(), ()> { panic!("the cancellation is read only for an eligible park") }
        ));
    }
}
