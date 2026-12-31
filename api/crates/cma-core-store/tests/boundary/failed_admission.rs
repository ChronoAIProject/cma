use cma_core_store::sandbox_storage::failed_admission::rules::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn failed_admission_reads_the_latest_three_boundaries() {
    use cma_core_store::sandbox_storage::failed_admission::history_documents;
    use mongodb::bson::doc;

    let query = failed_admission_history("sbx_fixture");
    assert_eq!(query.sandbox, "sbx_fixture");
    assert_eq!(
        query.boundaries,
        [
            "status_changed",
            "runtime_recovery_admitted",
            "revived",
            "rotated"
        ]
    );
    assert_eq!(query.sequence_order, -1);
    assert_eq!(query.limit, 3);
    let (filter, sort, limit) = history_documents("sbx_fixture");
    assert_eq!(
        filter,
        doc! {
            "sandbox_id": "sbx_fixture",
            "record.kind.type": {
                "$in": ["status_changed", "runtime_recovery_admitted", "revived", "rotated"]
            },
        }
    );
    assert_eq!(sort, doc! { "seq": -1 });
    assert_eq!(limit, 3);
}

#[test]
fn applied_receipt_is_bound_to_its_sandbox_command_and_time() {
    use cma_core_store::sandbox_storage::failed_admission::applied_receipt_document;
    use mongodb::bson::doc;

    for (status, command) in [
        (SandboxStatus::Pausing, "pause"),
        (SandboxStatus::Reviving, "revive"),
        (SandboxStatus::Retiring, "retire"),
    ] {
        let query =
            applied_admission_receipt("sbx_fixture", status, "2026-12-31T00:00:00Z").unwrap();
        assert_eq!(
            (query.sandbox, query.command, query.at, query.limit),
            ("sbx_fixture", command, "2026-12-31T00:00:00Z", 2)
        );
        assert!(!query.queued);
        assert_eq!(query.status, "applied");
        assert_eq!(query.disposition, "scheduled");
        let (filter, limit) =
            applied_receipt_document("sbx_fixture", status, "2026-12-31T00:00:00Z").unwrap();
        assert_eq!(
            filter,
            doc! {
                "sandbox_id": "sbx_fixture",
                "queued": false,
                "record.envelope.command": command,
                "record.status.status": "applied",
                "record.status.disposition": "scheduled",
                "record.status.at": "2026-12-31T00:00:00Z",
            }
        );
        assert_eq!(limit, 2);
    }
    assert!(applied_admission_receipt("sbx_fixture", SandboxStatus::Rotating, "now").is_none());
    assert!(applied_receipt_document("sbx_fixture", SandboxStatus::Rotating, "now").is_none());
}

#[test]
fn executing_receipt_lookup_preserves_order_and_page_allowance() {
    assert!(executing_receipt_lookup(vec![], 200).is_none());
    let lookup = executing_receipt_lookup(vec!["scmd_b", "scmd_a", "scmd_b"], 200).unwrap();
    assert_eq!(lookup.ids, ["scmd_b", "scmd_a", "scmd_b"]);
    assert_eq!((lookup.field, lookup.set_operator), ("_id", "$in"));
    assert_eq!(lookup.batch_size, 201);
    let widest = executing_receipt_lookup(vec!["scmd_test"], u16::MAX).unwrap();
    assert_eq!(widest.batch_size, 65_536);
}

#[test]
fn snapshot_admission_preserves_the_current_row_and_decoder_error() {
    use cma_core_store::sandbox_storage::failed_admission::rules::matches_failed_admission_snapshot;

    for (current, expected) in [(19u32, true), (17, false)] {
        assert_eq!(
            matches_failed_admission_snapshot(
                Some(current),
                &19,
                Ok::<_, &str>,
                |stored, requested| stored == requested,
            ),
            Ok(expected)
        );
    }
    assert_eq!(
        matches_failed_admission_snapshot::<u32, _, &str>(
            None,
            &19,
            |_| panic!("missing snapshot was decoded"),
            |_, _| panic!("missing snapshot was compared"),
        ),
        Ok(false)
    );
    assert_eq!(
        matches_failed_admission_snapshot(
            Some(17u32),
            &19,
            |_| Err("decode failed"),
            |_, _| panic!("invalid snapshot was compared"),
        ),
        Err("decode failed")
    );
}
