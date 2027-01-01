use cma_ops::{catalog_snapshot_rules::*, catalog_snapshot_wire_rules::*};

#[tokio::test]
async fn default_page_observer_completes_without_an_effect() {
    use cma_ops::catalog_snapshot::PageHook;

    let observer: &dyn PageHook = &();
    assert_eq!(observer.after_page("agent_profiles", 1).await, Ok(()));
    assert_eq!(observer.after_page("sandbox_profiles", 2).await, Ok(()));
}

#[test]
fn catalog_snapshot_limits_count_final_pages_and_actual_bytes() {
    let start = catalog_snapshot_initial();
    assert_eq!(
        (
            start.pages,
            start.charges.rows,
            start.charges.source_bytes,
            start.charges.output_bytes
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(start.predecessor, None);
    assert_eq!(
        catalog_snapshot_page_size(0),
        Err("catalog_export_invalid_limits")
    );
    assert_eq!(catalog_snapshot_page_size(1), Ok(1));
    assert_eq!(catalog_snapshot_page_size(128), Ok(128));
    assert_eq!(
        catalog_snapshot_page_size(129),
        Err("catalog_export_invalid_limits")
    );
    assert_eq!(catalog_snapshot_page_charge(5, 2, 6), Ok((6, 3)));
    assert_eq!(
        catalog_snapshot_page_charge(6, 3, 6),
        Err("catalog_export_limit_exhausted")
    );
    let current = CatalogSnapshotBudget {
        rows: 7,
        source_bytes: 18,
        output_bytes: 13,
    };
    let limits = CatalogSnapshotBudget {
        rows: 8,
        source_bytes: 20,
        output_bytes: 16,
    };
    assert_eq!(
        catalog_snapshot_row_charge(current, limits, 2, 3),
        Ok(limits)
    );
    assert_eq!(
        catalog_snapshot_row_charge(current, limits, 3, 3),
        Err("catalog_export_limit_exhausted")
    );
    assert_eq!(
        catalog_snapshot_row_charge(current, limits, 2, 4),
        Err("catalog_export_limit_exhausted")
    );
    assert_eq!(
        catalog_snapshot_row_charge(limits, limits, 0, 0),
        Err("catalog_export_limit_exhausted")
    );
    assert_eq!(catalog_snapshot_size(16, 16), Ok(()));
    assert_eq!(
        catalog_snapshot_size(17, 16),
        Err("catalog_export_limit_exhausted")
    );
    let default = catalog_snapshot_defaults();
    assert_eq!(
        (
            default.page_size,
            default.pages,
            default.rows,
            default.source_bytes,
            default.output_bytes,
            default.timeout_seconds
        ),
        (128, 4096, 100_000, 67_108_864, 16_777_216, 60)
    );
}

#[test]
fn catalog_snapshot_scope_keeps_the_original_collection_identity() {
    assert_eq!(catalog_snapshot_schema_reply(Some(7u8)), Ok(7));
    assert_eq!(
        catalog_snapshot_schema_reply(None::<u8>),
        Err("catalog_export_schema_unprepared")
    );
    assert_eq!(catalog_snapshot_index(Some(true)), Ok(()));
    assert_eq!(
        catalog_snapshot_index(Some(false)),
        Err("catalog_export_schema_unprepared")
    );
    assert_eq!(
        catalog_snapshot_index(None),
        Err("catalog_export_schema_unprepared")
    );
    let uuid = [1, 2, 3];
    assert_eq!(
        catalog_snapshot_collection(
            "sandboxes",
            1,
            Some("sandboxes"),
            Some("collection"),
            Some(&uuid)
        ),
        Ok(&uuid)
    );
    for (count, name, kind, found) in [
        (2, Some("sandboxes"), Some("collection"), Some(&uuid)),
        (1, Some("sandboxes"), Some("view"), Some(&uuid)),
        (1, Some("other"), Some("collection"), Some(&uuid)),
        (1, None, Some("collection"), Some(&uuid)),
        (1, Some("sandboxes"), Some("collection"), None),
    ] {
        assert_eq!(
            catalog_snapshot_collection("sandboxes", count, name, kind, found),
            Err("catalog_export_schema_unprepared")
        );
    }
    assert_eq!(catalog_snapshot_same_scope("same", "same"), Ok(()));
    assert_eq!(
        catalog_snapshot_same_scope("same", "replacement"),
        Err("catalog_export_scope_changed")
    );
}

#[test]
fn catalog_snapshot_ids_keep_strict_binary_order() {
    assert_eq!(catalog_snapshot_row_id(None, Some("a")), Ok("a"));
    assert_eq!(catalog_snapshot_row_id(Some("a"), Some("aa")), Ok("aa"));
    assert_eq!(catalog_snapshot_row_id(Some("z"), Some("é")), Ok("é"));
    for (prior, next) in [
        (Some("a"), "a"),
        (Some("aa"), "a"),
        (Some("é"), "z"),
        (None, ""),
    ] {
        assert_eq!(
            catalog_snapshot_row_id(prior, Some(next)),
            Err("catalog_export_duplicate_or_unordered_identity")
        );
    }
    assert_eq!(
        catalog_snapshot_row_id(Some("a"), None),
        Err("catalog_export_invalid_identity")
    );
}

#[test]
fn catalog_snapshot_cursor_remains_bound_to_the_original_index() {
    let plan = catalog_snapshot_cursor();
    assert!(plan.snapshot_session);
    assert_eq!(
        (plan.key, plan.direction, plan.locale, plan.hint),
        ("_id", 1, "simple", "_id_")
    );
    assert_eq!(
        (
            plan.cursor_seconds,
            plan.metadata_batch,
            plan.metadata_milliseconds
        ),
        (5, 2, 5000)
    );
}

#[test]
fn catalog_snapshot_keeps_original_wire_fields() {
    use CatalogJsonField::{Literal, Observed};
    let describe = |(key, value): (&'static str, CatalogJsonField<u32>)| {
        (
            key,
            match value {
                Literal(value) => Err(value),
                Observed(value) => Ok(value),
            },
        )
    };
    assert_eq!(
        catalog_snapshot_identity(1, 2).map(describe),
        [
            ("source_revision_claim", Ok(1)),
            ("executable_sha256", Ok(2))
        ]
    );
    assert_eq!(
        catalog_snapshot_stamp(1, 2, 3, 4).map(describe),
        [
            ("time", Ok(1)),
            ("increment", Ok(2)),
            ("session_sha256", Ok(3)),
            ("scope_sha256", Ok(4)),
        ]
    );
    assert_eq!(
        catalog_snapshot_collection_fields(1, 2, 3, 4).map(describe),
        [
            ("rows", Ok(1)),
            ("count", Ok(2)),
            ("pages", Ok(3)),
            ("eof", Ok(4)),
        ]
    );
    assert_eq!(
        catalog_snapshot_payload(1, 2, 3, 4, 5, 6, 7).map(describe),
        [
            ("format", Err("home-backup-catalog-payload-v1")),
            ("source_kind", Err("mongo_snapshot")),
            ("run_id", Ok(1)),
            ("identity", Ok(2)),
            (
                "provenance",
                Err("operator_claim_requires_external_verification")
            ),
            ("observed_start", Ok(3)),
            ("observed_end", Ok(4)),
            ("snapshot", Ok(5)),
            ("scope", Err("all_records_in_three_collections")),
            ("page_size", Ok(6)),
            ("collections", Ok(7)),
        ]
    );
    assert_eq!(
        catalog_snapshot_envelope(1, 2).map(describe),
        [
            ("format", Err("home-backup-catalog-export-v1")),
            ("payload_sha256", Ok(1)),
            ("payload_json", Ok(2)),
        ]
    );
}

#[test]
fn catalog_snapshot_distinguishes_cursor_end_from_failure() {
    assert_eq!(
        catalog_snapshot_cursor_item(Some(Ok::<u8, u8>(3))),
        Ok(Some(3))
    );
    assert_eq!(
        catalog_snapshot_cursor_item(None::<Result<u8, u8>>),
        Ok(None)
    );
    assert_eq!(
        catalog_snapshot_cursor_item(Some(Err::<u8, u8>(3))),
        Err("catalog_export_read_failed")
    );
    assert_eq!(catalog_snapshot_cut(Some((3, 4))), Ok((3, 4)));
    assert_eq!(
        catalog_snapshot_cut(None::<(u8, u8)>),
        Err("catalog_export_snapshot_unavailable")
    );
}
