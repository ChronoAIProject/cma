use cma_core_store::sandbox_storage::exclusive_sessions::rules::{
    exclusive_admission, exclusive_epoch_bson, exclusive_observed_epoch, exclusive_parent_fence,
    exclusive_renewal, exclusive_retained_reclaim, exclusive_stamp_millis, ExclusiveAdmission,
    ExclusiveReclaim, ParentFence,
};

#[test]
fn exclusive_authority_uses_the_legacy_signed_epoch() {
    assert_eq!(exclusive_epoch_bson(19), 19);
    assert_eq!(exclusive_epoch_bson(9_223_372_036_854_775_807), i64::MAX);
    assert_eq!(exclusive_epoch_bson(9_223_372_036_854_775_808), i64::MIN);
    assert_eq!(exclusive_epoch_bson(u64::MAX), -1);
}

#[test]
fn desktop_time_projection_keeps_the_original_epoch_floor() {
    assert_eq!(exclusive_stamp_millis(i64::MIN), 0);
    assert_eq!(exclusive_stamp_millis(0), 0);
    assert_eq!(exclusive_stamp_millis(15_009), 15_009);
    assert_eq!(exclusive_stamp_millis(i64::MAX), 9_223_372_036_854_775_807);
}

#[test]
fn exclusive_parent_fence_preserves_the_previous_epoch() {
    assert_eq!(exclusive_parent_fence(None), ParentFence::Advance);
    assert_eq!(exclusive_parent_fence(Some(27)), ParentFence::Keep(27));
    assert_eq!(
        exclusive_parent_fence(Some(u64::MAX)),
        ParentFence::Keep(-1)
    );
}

#[test]
fn only_the_updated_parent_supplies_epoch_and_clock() {
    use cma_core_store::sandbox_storage::exclusive_sessions::rules::{
        exclusive_parent_result, ExclusiveParentError,
    };
    use mongodb::bson::doc;

    let row = doc! { "desktop_session_epoch": 7_i64, "authority_now": "clock" };
    assert_eq!(
        exclusive_parent_result(Ok::<_, &str>(Some(row.clone()))),
        Ok(row)
    );
    assert_eq!(
        exclusive_parent_result::<u64, &str>(Ok(None)),
        Err(ExclusiveParentError::Missing)
    );
    assert_eq!(
        exclusive_parent_result::<u64, &str>(Err("read failed")),
        Err(ExclusiveParentError::Driver("read failed"))
    );
}

#[test]
fn exclusive_observed_epoch_requires_a_nonnegative_signed_value() {
    assert_eq!(exclusive_observed_epoch(None), None);
    assert_eq!(exclusive_observed_epoch(Some(-1)), None);
    assert_eq!(exclusive_observed_epoch(Some(0)), Some(0));
    assert_eq!(
        exclusive_observed_epoch(Some(i64::MAX)),
        Some(9_223_372_036_854_775_807)
    );
}

#[test]
fn exclusive_upsert_must_confirm_the_original_session() {
    use ExclusiveAdmission::{Inserted, InspectRetained, Unavailable};

    assert_eq!(
        exclusive_admission("desktop-a", Some(Some("desktop-a")), 0, 0),
        Inserted
    );
    assert_eq!(
        exclusive_admission("desktop-a", Some(Some("desktop-b")), 1, 0),
        Unavailable
    );
    assert_eq!(
        exclusive_admission("desktop-a", Some(None), 1, 0),
        Unavailable
    );
    assert_eq!(
        exclusive_admission("desktop-a", None, 1, 0),
        InspectRetained
    );
    assert_eq!(exclusive_admission("desktop-a", None, 1, 1), Unavailable);
    assert_eq!(exclusive_admission("desktop-a", None, 0, 0), Unavailable);
}

#[test]
fn exclusive_renewal_needs_exactly_one_lease() {
    assert!(exclusive_renewal(1));
    assert!(!exclusive_renewal(0));
    assert!(!exclusive_renewal(2));
}

#[test]
fn exclusive_reclaim_requires_valid_nonfuture_retained_text() {
    use ExclusiveReclaim::{Expired, Live, Unknown};

    let now = b"2026-11-06T00:01:30Z";
    assert_eq!(exclusive_retained_reclaim("not a date", now), Unknown);
    assert_eq!(
        exclusive_retained_reclaim("2026-11-06T00:01:31Z", now),
        Live
    );
    assert_eq!(
        exclusive_retained_reclaim("2026-11-06T00:01:30Z", now),
        Expired
    );
    assert_eq!(
        exclusive_retained_reclaim("2026-11-06T00:01:29Z", now),
        Expired
    );
}

#[test]
fn the_live_release_filter_binds_every_authority_field() {
    use cma_core_store::sandbox_storage::exclusive_sessions::exact;
    use layer3_adapter::DesktopOwnership;
    use mongodb::bson::{doc, Bson};

    let mut authority = DesktopOwnership {
        sandbox_id: "sandbox".into(),
        session_id: "connection".into(),
        runtime_id: "runtime".into(),
        boot_id: Some("boot".into()),
        epoch: 27,
        issued_at_ms: 80_000,
        expires_at_ms: 90_000,
    };
    assert_eq!(
        exact(&authority),
        doc! {
            "_id": "connection", "sandbox_id": "sandbox", "document_schema_version": 1_i64,
            "epoch": 27_i64, "runtime_id": "runtime", "boot_id": "boot",
        }
    );
    authority.boot_id = None;
    authority.epoch = u64::MAX;
    assert_eq!(
        exact(&authority),
        doc! {
            "_id": "connection", "sandbox_id": "sandbox", "document_schema_version": 1_i64,
            "epoch": -1_i64, "runtime_id": "runtime", "boot_id": Bson::Null,
        }
    );
}

#[test]
fn release_ignores_delete_count_and_routes_driver_failures() {
    use cma_core_store::sandbox_storage::exclusive_sessions::rules::exclusive_release_result;

    for deleted in [0, 1, u64::MAX] {
        assert_eq!(
            exclusive_release_result::<_, &str, &str>(Ok(deleted), || panic!("reported failure")),
            Ok(())
        );
    }
    assert_eq!(
        exclusive_release_result(Err::<u64, _>("driver error"), || "unavailable"),
        Err("unavailable")
    );
}

#[test]
fn claim_and_renewal_write_the_exact_active_runtime_parent() {
    use cma_core_store::sandbox_storage::exclusive_sessions::parent_claim_documents;
    use mongodb::bson::{doc, Bson};

    let runtime = Bson::Document(doc! { "runtime_id": "runtime", "boot_id": "boot" });
    let mut filter = doc! {
        "_id": "sandbox", "status": "active", "document_schema_version": 1_i64,
        "record.runtime": runtime.clone(),
    };
    let projection = doc! { "desktop_session_epoch": 1, "authority_now": "$$NOW" };
    let (claim_filter, claim_write, claim_projection) =
        parent_claim_documents("sandbox", runtime.clone(), None);
    assert_eq!(claim_filter, filter);
    assert_eq!(
        claim_write,
        doc! { "$inc": { "desktop_activity_fence": 1_i64, "desktop_session_epoch": 1_i64 } }
    );
    assert_eq!(claim_projection, projection);

    let (renew_filter, renew_write, renew_projection) =
        parent_claim_documents("sandbox", runtime, Some(19));
    filter.insert("desktop_session_epoch", 19_i64);
    assert_eq!(renew_filter, filter);
    assert_eq!(
        renew_write,
        doc! { "$inc": { "desktop_activity_fence": 1_i64 } }
    );
    assert_eq!(renew_projection, projection);
}

#[test]
fn desktop_expiry_refuses_the_first_unrepresentable_millisecond() {
    use cma_core_store::sandbox_storage::exclusive_sessions::rules::exclusive_expiry_clock;

    assert_eq!(
        exclusive_expiry_clock(9_223_372_036_854_760_999),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(exclusive_expiry_clock(9_223_372_036_854_761_000), None);
    assert_eq!(exclusive_expiry_clock(i64::MAX), None);
    assert_eq!(exclusive_expiry_clock(15_999), Some(30_000));
    assert_eq!(exclusive_expiry_clock(-1), Some(15_000));
}

#[test]
fn desktop_claim_rejects_the_epoch_before_observing_the_clock() {
    use cma_core_store::sandbox_storage::exclusive_sessions::rules::{
        exclusive_claim_evidence, ExclusiveClaimEvidence, ExclusiveClaimEvidenceError,
    };

    for missing in [None, Some(-1), Some(i64::MIN)] {
        assert_eq!(
            exclusive_claim_evidence(missing, || panic!("invalid epoch observed clock")),
            Err(ExclusiveClaimEvidenceError::Epoch),
        );
    }
    assert_eq!(
        exclusive_claim_evidence(Some(0), || None),
        Err(ExclusiveClaimEvidenceError::Clock),
    );
    assert_eq!(
        exclusive_claim_evidence(Some(19), || Some(9_223_372_036_854_761_000)),
        Err(ExclusiveClaimEvidenceError::Clock),
    );
    assert_eq!(
        exclusive_claim_evidence(Some(0), || Some(15_999)),
        Ok(ExclusiveClaimEvidence {
            epoch: 0,
            issued_at_ms: 15_999,
            expires_at_ms: 30_000
        }),
    );
}

#[test]
fn desktop_authority_preserves_request_fields_and_parent_evidence() {
    use cma_core_store::sandbox_storage::exclusive_sessions::{
        claim_authority, rules::ExclusiveClaimEvidence,
    };
    use layer2_core::sandbox::{store::DesktopSessionRequest, RuntimeBinding};
    use layer2_core::SandboxId;

    let request = DesktopSessionRequest {
        sandbox_id: SandboxId("sandbox".into()),
        session_id: "session".into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "version".into(),
            provision_generation: Some(4),
            bound_at: "1970-01-01T00:00:00Z".into(),
        },
    };
    let authority = claim_authority(
        &request,
        ExclusiveClaimEvidence {
            epoch: 7,
            issued_at_ms: 80_019,
            expires_at_ms: 95_000,
        },
    );
    assert_eq!(authority.sandbox_id, "sandbox");
    assert_eq!(authority.session_id, "session");
    assert_eq!(authority.runtime_id, "runtime");
    assert_eq!(authority.boot_id.as_deref(), Some("boot"));
    assert_eq!(
        (
            authority.epoch,
            authority.issued_at_ms,
            authority.expires_at_ms
        ),
        (7, 80_019, 95_000)
    );
}

#[test]
fn renewal_filters_by_original_expiry_and_writes_the_new_clock() {
    use cma_core_store::sandbox_storage::exclusive_sessions::renewal_documents;
    use layer3_adapter::DesktopOwnership;
    use mongodb::bson::doc;

    let previous = DesktopOwnership {
        sandbox_id: "sandbox".into(),
        session_id: "previous".into(),
        runtime_id: "runtime".into(),
        boot_id: Some("boot".into()),
        epoch: 19,
        issued_at_ms: 90_000,
        expires_at_ms: 105_000,
    };
    let (filter, update) = renewal_documents(
        &previous,
        "1970-01-01T00:01:40Z",
        100_001,
        115_000,
        "1970-01-01T00:01:55Z",
    );
    assert_eq!(
        filter,
        doc! {
            "_id": "previous", "sandbox_id": "sandbox", "document_schema_version": 1_i64,
            "epoch": 19_i64, "runtime_id": "runtime", "boot_id": "boot",
            "expires_at_ms": 105_000_i64,
            "lease_expires_at": { "$gt": "1970-01-01T00:01:40Z" },
        }
    );
    assert_eq!(
        update,
        doc! { "$set": {
            "issued_at_ms": 100_001_i64,
            "expires_at_ms": 115_000_i64,
            "lease_expires_at": "1970-01-01T00:01:55Z",
        } }
    );
}

#[test]
fn reclaim_reads_the_latest_lease_and_deletes_only_through_the_cutoff() {
    use cma_core_store::sandbox_storage::exclusive_sessions::reclaim_documents;
    use mongodb::bson::doc;

    let (filter, sort, projection, reclaim) = reclaim_documents("sandbox", "1970-01-01T00:01:40Z");
    assert_eq!(filter, doc! { "sandbox_id": "sandbox" });
    assert_eq!(sort, doc! { "lease_expires_at": -1 });
    assert_eq!(projection, doc! { "_id": 0, "lease_expires_at": 1 });
    assert_eq!(
        reclaim,
        doc! {
            "sandbox_id": "sandbox", "lease_expires_at": { "$lte": "1970-01-01T00:01:40Z" },
        }
    );
}

#[test]
fn fresh_claim_inserts_the_same_exact_authority_used_after_reclaim() {
    use cma_core_store::sandbox_storage::exclusive_sessions::{fresh_claim_documents, stamp};
    use layer3_adapter::DesktopOwnership;
    use mongodb::bson::{doc, Bson};

    let authority = DesktopOwnership {
        sandbox_id: "fresh-sandbox".into(),
        session_id: "new-desktop".into(),
        runtime_id: "runtime".into(),
        boot_id: None,
        epoch: 19,
        issued_at_ms: 90_017,
        expires_at_ms: 105_000,
    };
    let (filter, update, reclaimed_insert) =
        fresh_claim_documents(&authority, &stamp(authority.expires_at_ms));
    let expected = doc! {
        "_id": "new-desktop", "sandbox_id": "fresh-sandbox", "document_schema_version": 1_i64,
        "epoch": 19_i64, "runtime_id": "runtime", "boot_id": Bson::Null,
        "issued_at_ms": 90_017_i64, "expires_at_ms": 105_000_i64,
        "lease_expires_at": "1970-01-01T00:01:45Z",
    };
    assert_eq!(filter, doc! { "sandbox_id": "fresh-sandbox" });
    assert_eq!(update, doc! { "$setOnInsert": &expected });
    assert_eq!(reclaimed_insert, expected);
}

#[test]
fn missing_or_malformed_retained_expiry_is_unavailable() {
    use cma_core_store::sandbox_storage::exclusive_sessions::retained_reclaim;
    use mongodb::bson::doc;

    let now = "1970-01-01T00:01:40Z";
    assert_eq!(retained_reclaim(None, now), ExclusiveReclaim::Unknown);
    for row in [
        doc! {},
        doc! { "lease_expires_at": 100_000_i64 },
        doc! { "lease_expires_at": "invalid" },
    ] {
        assert_eq!(retained_reclaim(Some(&row), now), ExclusiveReclaim::Unknown);
    }
    assert_eq!(
        retained_reclaim(
            Some(&doc! { "lease_expires_at": "1970-01-01T00:01:41Z" }),
            now
        ),
        ExclusiveReclaim::Live
    );
    assert_eq!(
        retained_reclaim(
            Some(&doc! { "lease_expires_at": "1970-01-01T00:01:40Z" }),
            now
        ),
        ExclusiveReclaim::Expired
    );
}

#[test]
fn a_zero_parent_epoch_is_refused_before_either_session_write() {
    use cma_core_store::sandbox_storage::exclusive_sessions::{
        parent_claim_authority, ExclusiveSessionError,
    };
    use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
    use layer2_core::sandbox::RuntimeBinding;
    use mongodb::bson::{doc, DateTime, Document};

    let request = DesktopSessionRequest {
        sandbox_id: layer2_core::SandboxId("sbx_1".into()),
        session_id: "desk_1".into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot-1".into()),
            runtime_id: "runtime-1".into(),
            runtime_version: "v1".into(),
            provision_generation: Some(1),
            bound_at: "2026-09-05T00:00:00Z".into(),
        },
    };
    let clock = DateTime::from_millis(15_999);
    let refusal = |row: Document| match parent_claim_authority(&row, &request) {
        Ok(authority) => panic!("epoch {} reached a session write", authority.epoch),
        Err(ExclusiveSessionError::Domain(error)) => error,
        Err(ExclusiveSessionError::Driver(error)) => panic!("{error}"),
    };
    // Renewal and fresh insertion both write the authority returned here.
    // Storage reads a zero epoch, and the Wire validator then refuses it.
    for epoch in [0_i64, -1, i64::MIN] {
        let row = doc! {"desktop_session_epoch": epoch, "authority_now": clock};
        assert!(matches!(refusal(row), SandboxStoreError::Conflict));
    }
    let row = doc! {"authority_now": clock};
    assert!(matches!(refusal(row), SandboxStoreError::Conflict));
    let row = doc! {"desktop_session_epoch": 1_i64};
    assert!(matches!(refusal(row), SandboxStoreError::Unavailable(_)));

    let row = doc! {"desktop_session_epoch": 1_i64, "authority_now": clock};
    let Ok(authority) = parent_claim_authority(&row, &request) else {
        panic!("the first epoch was refused");
    };
    assert_eq!(authority.epoch, 1);
    assert_eq!(
        (authority.issued_at_ms, authority.expires_at_ms),
        (15_999, 30_000)
    );
    assert_eq!(
        (authority.sandbox_id.as_str(), authority.session_id.as_str()),
        ("sbx_1", "desk_1")
    );
}
