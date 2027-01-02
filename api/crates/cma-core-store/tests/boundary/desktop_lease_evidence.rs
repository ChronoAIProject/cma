use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::{
    desktop_lease_expiry, desktop_lease_identity, desktop_lease_milliseconds, desktop_lease_shape,
    desktop_scan_row, LeaseShape, ObservedVersion,
};

#[test]
fn retained_authority_requires_all_five_fields() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::desktop_lease_authority;

    let fields = desktop_lease_authority(
        Some("runtime-a"),
        Some(Some("boot-b")),
        Some(i64::MAX),
        Some(3),
        Some(5),
    )
    .unwrap();
    assert_eq!(fields.runtime, "runtime-a");
    assert_eq!(fields.boot, Some("boot-b"));
    assert_eq!(fields.epoch, 9_223_372_036_854_775_807);
    assert_eq!((fields.issued, fields.expires), (3, 5));
    let runtime = Some("runtime-a");
    let boot = Some(None);
    let epoch = Some(1);
    let issued = Some(3);
    let expires = Some(5);
    assert!(desktop_lease_authority(runtime, boot, Some(-1), issued, expires).is_none());
    assert!(desktop_lease_authority(None, boot, epoch, issued, expires).is_none());
    assert!(desktop_lease_authority(runtime, None, epoch, issued, expires).is_none());
    assert!(desktop_lease_authority(runtime, boot, None, issued, expires).is_none());
    assert!(desktop_lease_authority(runtime, boot, epoch, None, expires).is_none());
    assert!(desktop_lease_authority(runtime, boot, epoch, issued, None).is_none());
}

#[test]
fn desktop_evidence_distinguishes_null_boot_from_missing_or_malformed_fields() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::expired;
    use layer2_core::SandboxId;
    use mongodb::bson::{doc, Bson, DateTime};

    let sandbox = SandboxId("sbx_a".into());
    let mut row = doc! {
        "_id": "session-a", "sandbox_id": "sbx_a", "document_schema_version": 1_i64,
        "lease_expires_at": "1970-01-01T00:00:15Z", "runtime_id": "runtime-a",
        "boot_id": Bson::Null, "epoch": 1_i64, "issued_at_ms": 1_i64,
        "expires_at_ms": 15_000_i64, "database_now": DateTime::from_millis(15_000),
    };
    assert_eq!(expired(&row, &sandbox, 15_000), Some(true));
    row.insert("boot_id", "boot-a");
    assert_eq!(expired(&row, &sandbox, 15_000), Some(true));
    for field in [
        "boot_id",
        "runtime_id",
        "epoch",
        "issued_at_ms",
        "expires_at_ms",
    ] {
        let mut missing = row.clone();
        missing.remove(field);
        assert_eq!(expired(&missing, &sandbox, 15_000), None, "{field}");
    }
    for (field, value) in [
        ("boot_id", Bson::Boolean(false)),
        ("epoch", Bson::Int32(1)),
        ("epoch", Bson::Int64(-1)),
        ("epoch", Bson::Int64(0)),
        ("issued_at_ms", Bson::Int32(1)),
        ("expires_at_ms", Bson::Int32(15_000)),
    ] {
        let mut invalid = row.clone();
        invalid.insert(field, value);
        assert_eq!(expired(&invalid, &sandbox, 15_000), None, "{field}");
    }
}

#[test]
fn preserves_legacy_shape_and_current_version() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::desktop_lease_shape_from_fields;
    for fields in [&[true, false, false][..], &[false, false, true][..]] {
        assert!(matches!(
            desktop_lease_shape_from_fields(ObservedVersion::Missing, 1, Some(3), fields),
            LeaseShape::Invalid
        ));
        assert!(matches!(
            desktop_lease_shape_from_fields(ObservedVersion::Integer(1), 1, None, fields),
            LeaseShape::Exclusive
        ));
    }
    assert!(matches!(
        desktop_lease_shape(ObservedVersion::Missing, 1, Some(3), false),
        LeaseShape::Legacy
    ));
    for count in [None, Some(-1), Some(2), Some(4)] {
        assert!(matches!(
            desktop_lease_shape(ObservedVersion::Missing, 1, count, false),
            LeaseShape::Invalid
        ));
    }
    assert!(matches!(
        desktop_lease_shape(ObservedVersion::Missing, 1, Some(3), true),
        LeaseShape::Invalid
    ));
    assert!(matches!(
        desktop_lease_shape(ObservedVersion::Integer(1), 1, None, true),
        LeaseShape::Exclusive
    ));
    assert!(matches!(
        desktop_lease_shape(ObservedVersion::Integer(1), 1, None, false),
        LeaseShape::Legacy
    ));
    for version in [ObservedVersion::Integer(2), ObservedVersion::Other] {
        assert!(matches!(
            desktop_lease_shape(version, 1, Some(3), false),
            LeaseShape::Invalid
        ));
    }
}

#[test]
fn requires_both_clocks_before_retirement_or_pause() {
    assert_eq!(desktop_lease_expiry(5, 5, 5, None), Some(true));
    assert_eq!(desktop_lease_expiry(5, 4, 6, None), Some(false));
    assert_eq!(desktop_lease_expiry(5, 6, 4, None), Some(false));
    assert_eq!(desktop_lease_expiry(5, 5, 5, Some((3, 5))), Some(true));
    assert_eq!(desktop_lease_expiry(5, 5, 5, Some((3, 6))), None);
    assert_eq!(desktop_lease_expiry(5, 5, 5, Some((6, 5))), None);
}

#[test]
fn keeps_the_signed_millisecond_limit() {
    assert_eq!(desktop_lease_milliseconds(0), Some(0));
    assert_eq!(
        desktop_lease_milliseconds(9_223_372_036_854_775),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(desktop_lease_milliseconds(9_223_372_036_854_776), None);
    assert_eq!(desktop_lease_milliseconds(u64::MAX), None);
}

#[test]
fn stops_before_decoding_the_first_excess_row() {
    assert_eq!(desktop_scan_row(0), Some(1));
    assert_eq!(desktop_scan_row(63), Some(64));
    assert_eq!(desktop_scan_row(64), None);
    assert_eq!(desktop_scan_row(i64::MAX), None);
}

#[test]
fn requires_exact_parent_and_bounded_nonblank_session() {
    let name = "é".repeat(64);
    assert!(desktop_lease_identity(
        "sandbox",
        Some("sandbox"),
        Some(&name)
    ));
    assert!(!desktop_lease_identity(
        "sandbox",
        Some("sandbox"),
        Some(&format!("{name}a"))
    ));
    assert!(!desktop_lease_identity(
        "sandbox",
        Some("other"),
        Some("desktop")
    ));
    assert!(!desktop_lease_identity(
        "sandbox",
        Some("sandbox"),
        Some("\u{2002} ")
    ));
    assert!(!desktop_lease_identity("sandbox", None, Some("desktop")));
}

#[test]
fn desktop_evidence_clears_only_without_a_refusal() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::desktop_lease_clear;

    assert!(desktop_lease_clear::<&str>(None));
    assert!(!desktop_lease_clear(Some("open session")));
    assert!(!desktop_lease_clear(Some("unclear evidence")));
}

#[test]
fn source_clock_validates_utc_and_preserves_exact_milliseconds() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::desktop_evidence_clock;

    assert_eq!(desktop_evidence_clock("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        desktop_evidence_clock("2000-02-29T00:00:00Z"),
        Some(951_782_400_000)
    );
    assert_eq!(
        desktop_evidence_clock("9999-12-31T23:59:59Z"),
        Some(253_402_300_799_000)
    );
    for invalid in [
        "",
        "1900-02-29T00:00:00Z",
        "2001-02-29T00:00:00Z",
        "2026-01-01T00:00:00+00:00",
    ] {
        assert_eq!(desktop_evidence_clock(invalid), None);
    }
}

#[test]
fn rejects_an_invalid_clock_before_observing_local_sessions() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::desktop_query_readiness;

    assert_eq!(
        desktop_query_readiness(
            None,
            || panic!("invalid clock observed session"),
            "clock",
            "open"
        ),
        Err("clock")
    );
    assert_eq!(
        desktop_query_readiness(Some(29), || true, "clock", "open"),
        Err("open")
    );
    assert_eq!(
        desktop_query_readiness(Some(29), || false, "clock", "open"),
        Ok(29)
    );
}

#[test]
fn only_an_expired_row_allows_the_scan_to_continue() {
    use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::desktop_row_refusal;

    assert_eq!(desktop_row_refusal(Some(true), "live", "unclear"), None);
    assert_eq!(
        desktop_row_refusal(Some(false), "live", "unclear"),
        Some("live")
    );
    assert_eq!(
        desktop_row_refusal(None, "live", "unclear"),
        Some("unclear")
    );
}

#[test]
fn the_lease_projection_counts_the_stored_fields() {
    use mongodb::bson::doc;

    assert_eq!(
        cma_core_store::sandbox_storage::desktop_lease_evidence::projection(),
        doc! {
            "sandbox_id": 1, "document_schema_version": 1, "lease_expires_at": 1,
            "issued_at_ms": 1, "expires_at_ms": 1, "epoch": 1, "runtime_id": 1, "boot_id": 1,
            "database_now": "$$NOW",
            "stored_field_count": {"$size": {"$objectToArray": "$$ROOT"}},
        }
    );
}

#[tokio::test]
async fn an_invalid_clock_blocks_without_reading_a_lease() {
    use layer2_core::{sandbox::InactivityPauseRefusal, SandboxId};

    let database = super::sandbox_records::silent_database().await;
    let mut session = database.client().start_session().await.unwrap();
    let store = cma_core_store::CoreStore::new(database);
    let sandbox = SandboxId("sbx-desktop".into());
    assert_eq!(
        store
            .desktop_lease_refusal(&sandbox, "not a time", &mut session)
            .await
            .unwrap(),
        Some(InactivityPauseRefusal::InvalidActivityTime)
    );
    assert!(!store
        .desktop_leases_clear(&sandbox, "not a time", &mut session)
        .await
        .unwrap());
    // A valid clock needs the server, and its silence is an error.
    assert!(store
        .desktop_leases_clear(&sandbox, "2026-01-01T00:00:00Z", &mut session)
        .await
        .is_err());
}
