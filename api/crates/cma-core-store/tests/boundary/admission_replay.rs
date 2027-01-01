use cma_core_store::sandbox_storage::admission_replay::{
    origin_filter,
    rules::{decode_unique_replay, replay_fingerprint, AmbiguousOrigin, ReplayDecodeError},
    unique_origin_replay,
};
use layer2_core::sandbox::{store::SandboxStoreError, SandboxOrigin};
use mongodb::bson::doc;

#[test]
fn workspace_profile_readback_requires_the_original_revision_and_digest() {
    use cma_core_store::sandbox_storage::admission_replay::rules::{
        admitted_workspace_profile_digest, admitted_workspace_profile_identity,
    };

    assert!(admitted_workspace_profile_identity("profile-one", 7, None));
    assert!(admitted_workspace_profile_identity(
        "profile-one",
        7,
        Some(("profile-one", 7))
    ));
    assert!(!admitted_workspace_profile_identity(
        "profile-two",
        7,
        Some(("profile-one", 7))
    ));
    assert!(!admitted_workspace_profile_identity(
        "profile-one",
        7,
        Some(("profile-one", 8))
    ));
    assert!(!admitted_workspace_profile_identity("profile-one", 0, None));
    assert!(!admitted_workspace_profile_identity("", 7, None));
    assert!(admitted_workspace_profile_digest(
        "original",
        Some("original")
    ));
    assert!(!admitted_workspace_profile_digest(
        "original",
        Some("changed")
    ));
    assert!(!admitted_workspace_profile_digest("original", None));
}

#[test]
fn stored_admission_metadata_keeps_missing_null_and_value_distinct() {
    use cma_core_store::sandbox_storage::admission_replay::rules::{
        stored_admission_metadata, AdmissionMetadata, ReplayOrigin, StoredAdmissionFingerprint,
        StoredAdmissionName,
    };

    for field in [
        StoredAdmissionName::Missing,
        StoredAdmissionName::Value("name"),
    ] {
        assert_eq!(
            stored_admission_metadata(
                ReplayOrigin::Manual,
                field,
                StoredAdmissionFingerprint::Null
            ),
            AdmissionMetadata::Disagreement
        );
    }
    assert_eq!(
        stored_admission_metadata(
            ReplayOrigin::Manual,
            StoredAdmissionName::Null("null"),
            StoredAdmissionFingerprint::Null
        ),
        AdmissionMetadata::Manual
    );
    assert_eq!(
        stored_admission_metadata(
            ReplayOrigin::Trigger("launch"),
            StoredAdmissionName::Value("name"),
            StoredAdmissionFingerprint::Text("original")
        ),
        AdmissionMetadata::Durable {
            name: "name",
            fingerprint: "original"
        }
    );
    assert_eq!(
        stored_admission_metadata(
            ReplayOrigin::Lifecycle("operation"),
            StoredAdmissionName::Null("null"),
            StoredAdmissionFingerprint::Text("fingerprint")
        ),
        AdmissionMetadata::Durable {
            name: "null",
            fingerprint: "fingerprint"
        }
    );
    assert_eq!(
        stored_admission_metadata::<&str>(
            ReplayOrigin::Trigger("launch"),
            StoredAdmissionName::Missing,
            StoredAdmissionFingerprint::Text("original")
        ),
        AdmissionMetadata::Disagreement
    );
    assert_eq!(
        stored_admission_metadata(
            ReplayOrigin::Trigger("launch"),
            StoredAdmissionName::Null("null"),
            StoredAdmissionFingerprint::Other
        ),
        AdmissionMetadata::Disagreement
    );
}

#[test]
fn sandbox_admission_retry_stops_before_a_thirty_third_attempt() {
    use cma_core_store::sandbox_storage::admission_replay::rules::sandbox_admission_attempt_available;

    assert!(sandbox_admission_attempt_available(0));
    assert!(sandbox_admission_attempt_available(31));
    assert!(!sandbox_admission_attempt_available(32));
    assert!(!sandbox_admission_attempt_available(usize::MAX));
}

#[test]
fn sandbox_admission_backoff_keeps_capped_delay_and_jitter() {
    use cma_core_store::sandbox_storage::admission_replay::rules::sandbox_admission_retry_ms;

    assert_eq!(
        (0..=8)
            .map(|attempt| sandbox_admission_retry_ms(attempt, 0))
            .collect::<Vec<_>>(),
        [1, 1, 2, 4, 8, 16, 32, 32, 32]
    );
    assert_eq!(sandbox_admission_retry_ms(0, 32), 1);
    assert_eq!(sandbox_admission_retry_ms(5, 64), 16);
    assert_eq!(sandbox_admission_retry_ms(6, 31), 63);
    assert_eq!(sandbox_admission_retry_ms(usize::MAX, u64::MAX), 63);
}

#[test]
fn prepared_refill_keeps_the_lifecycle_operation_and_sandbox() {
    use cma_core_store::sandbox_storage::admission_replay::rules::{
        prepared_refill_identity, PreparedRefillIdentity,
    };

    assert_eq!(
        prepared_refill_identity(Some("op-one"), "sbx-two", "hit"),
        Some(PreparedRefillIdentity {
            operation_id: "op-one",
            reservation_id: "sbx-two",
            sandbox_id: "sbx-two",
        })
    );
    assert_eq!(prepared_refill_identity(None, "sbx-two", "hit"), None);
    assert_eq!(
        prepared_refill_identity(Some("op-one"), "sbx-two", "miss"),
        None
    );
    assert_eq!(
        prepared_refill_identity(Some("op-one"), "sbx-two", "Hit"),
        None
    );
}

#[test]
fn prepared_refill_machine_flag_uses_exact_key_and_value() {
    use cma_core_store::sandbox_storage::admission_replay::rules::prepared_machine_entry;

    assert!(prepared_machine_entry("CMA_MACHINE_INCLUDED", "1"));
    assert!(!prepared_machine_entry("CMA_MACHINE_INCLUDED", "0"));
    assert!(!prepared_machine_entry("CMA_MACHINE_INCLUDED", "01"));
    assert!(!prepared_machine_entry("CMA_MACHINE_INCLUDED ", "1"));
    assert!(!prepared_machine_entry("OTHER", "1"));
}

#[test]
fn unknown_admission_replay_checks_only_its_own_event() {
    use cma_core_store::sandbox_storage::admission_replay::rules::{
        admission_replay_event, confirm_admission_event,
    };

    assert_eq!(
        admission_replay_event("sandbox-one", Some(("sandbox-one", 51))),
        Some(51)
    );
    assert_eq!(
        admission_replay_event("sandbox-two", Some(("sandbox-one", 51))),
        None
    );
    assert_eq!(admission_replay_event::<u32>("sandbox-one", None), None);
    assert!(confirm_admission_event(
        Some(&(51, "created")),
        &(51, "created"),
        PartialEq::eq
    ));
    assert!(!confirm_admission_event(
        Some(&(51, "changed")),
        &(51, "created"),
        PartialEq::eq
    ));
    assert!(!confirm_admission_event(
        None,
        &(51, "created"),
        |_, _| panic!("no stored event")
    ));
}

#[test]
fn unknown_admission_without_replay_requires_both_original_rows() {
    use cma_core_store::sandbox_storage::admission_replay::rules::confirm_admission_rows;

    let sandbox = ("sandbox-one", "owner-one");
    let event = (51, "created");
    assert!(confirm_admission_rows(
        Some(&sandbox),
        &sandbox,
        PartialEq::eq,
        Some(&event),
        &event,
        PartialEq::eq
    ));
    assert!(!confirm_admission_rows(
        Some(&("sandbox-one", "owner-two")),
        &sandbox,
        PartialEq::eq,
        Some(&event),
        &event,
        |_, _| panic!("mismatched Sandbox")
    ));
    assert!(!confirm_admission_rows(
        None,
        &sandbox,
        |_, _| panic!("no stored Sandbox"),
        Some(&event),
        &event,
        |_, _| panic!("no stored Sandbox")
    ));
    assert!(!confirm_admission_rows(
        Some(&sandbox),
        &sandbox,
        PartialEq::eq,
        Some(&(51, "changed")),
        &event,
        PartialEq::eq
    ));
    assert!(!confirm_admission_rows(
        Some(&sandbox),
        &sandbox,
        PartialEq::eq,
        None,
        &event,
        |_, _| panic!("no stored event")
    ));
}

#[test]
fn admission_write_failures_keep_distinct_duplicate_outcomes() {
    use cma_core_store::sandbox_storage::admission_replay::rules::{
        admission_insert_failure, admission_settings_failure, AdmissionSettingsFailure,
    };

    let duplicate = |error: &str| error == "duplicate";
    assert_eq!(
        admission_insert_failure("duplicate", |error| duplicate(error)),
        Ok(())
    );
    assert_eq!(
        admission_insert_failure("primary unavailable", |error| duplicate(error)),
        Err("primary unavailable")
    );
    assert!(matches!(
        admission_settings_failure(Some("duplicate"), |error| duplicate(error)),
        AdmissionSettingsFailure::Retry("duplicate")
    ));
    assert!(matches!(
        admission_settings_failure(Some("primary unavailable"), |error| duplicate(error)),
        AdmissionSettingsFailure::Driver("primary unavailable")
    ));
    assert!(matches!(
        admission_settings_failure::<&str>(None, |_| panic!(
            "unreadable settings has no driver error"
        )),
        AdmissionSettingsFailure::Unreadable
    ));
}

#[test]
fn replay_filter_keeps_owner_and_both_stored_origin_paths() {
    assert_eq!(origin_filter("owner", &SandboxOrigin::Manual), None);
    assert_eq!(
        origin_filter(
            "owner",
            &SandboxOrigin::Trigger {
                launch_id: "launch-01".into()
            },
        ),
        Some(doc! {
            "$or": [
                { "owner": "owner", "origin_type": "trigger", "origin_launch_id": "launch-01" },
                { "record.owner": "owner", "record.origin.type": "trigger", "record.origin.launch_id": "launch-01" },
            ],
        })
    );
    assert_eq!(
        origin_filter(
            "owner",
            &SandboxOrigin::Lifecycle {
                operation_id: "operation-02".into()
            },
        ),
        Some(doc! {
            "$or": [
                { "owner": "owner", "origin_type": "lifecycle", "origin_operation_id": "operation-02" },
                { "record.owner": "owner", "record.origin.type": "lifecycle", "record.origin.operation_id": "operation-02" },
            ],
        })
    );
    assert_eq!(
        origin_filter(
            "second-owner",
            &SandboxOrigin::Trigger {
                launch_id: "launch-01".into()
            },
        ),
        Some(doc! {
            "$or": [
                { "owner": "second-owner", "origin_type": "trigger", "origin_launch_id": "launch-01" },
                { "record.owner": "second-owner", "record.origin.type": "trigger", "record.origin.launch_id": "launch-01" },
            ],
        })
    );
}

#[test]
fn replay_refuses_ambiguity_before_decoding() {
    assert_eq!(
        unique_origin_replay(vec![], |_| panic!("no row to decode")).unwrap(),
        None
    );
    let one = unique_origin_replay(vec![doc! { "_id": "only" }], |record| {
        assert_eq!(record, &doc! { "_id": "only" });
        Err(SandboxStoreError::Corrupt(
            "decoder received the only row".into(),
        ))
    });
    assert!(
        matches!(one, Err(SandboxStoreError::Corrupt(ref error)) if error == "decoder received the only row")
    );
    let two = unique_origin_replay(vec![doc! {}, doc! {}], |_| panic!("ambiguous rows"));
    assert!(
        matches!(two, Err(SandboxStoreError::Corrupt(ref error)) if error == "multiple sandboxes claim one admission origin")
    );
}

#[test]
fn replay_accepts_only_the_exact_fingerprint_and_keeps_the_original_row() {
    assert_eq!(
        replay_fingerprint("same", "same", "retained"),
        Some("retained")
    );
    assert_eq!(replay_fingerprint("same", "Same", "retained"), None);
    assert_eq!(replay_fingerprint("same", "same ", "retained"), None);
}

#[test]
fn replay_decoder_preserves_selected_success_and_error() {
    assert_eq!(
        decode_unique_replay(Ok(Some(37)), Ok::<u32, u32>),
        Ok(Some(37))
    );
    assert_eq!(
        decode_unique_replay(Ok(Some(37)), Err::<u32, u32>),
        Err(ReplayDecodeError::Decode(37)),
    );
    assert_eq!(
        decode_unique_replay::<u32, u32, u32>(Ok(None), |_| panic!("missing candidate")),
        Ok(None),
    );
    assert_eq!(
        decode_unique_replay::<u32, u32, u32>(Err(AmbiguousOrigin), |_| panic!("ambiguous origin")),
        Err(ReplayDecodeError::Ambiguous),
    );
}

#[test]
fn cursor_keeps_the_exact_filter_and_allows_duplicate_detection() {
    use cma_core_store::sandbox_storage::admission_replay::rules::replay_lookup_plan;
    let filter = doc! { "owner": "owner", "origin_launch_id": "launch" };
    assert_eq!(replay_lookup_plan(filter.clone()), (filter, 2));
}

#[test]
fn only_a_durable_origin_has_an_explicit_replay_filter() {
    use cma_core_store::sandbox_storage::admission_replay::rules::required_replay_filter;
    let filter = doc! { "owner": "owner", "origin_operation_id": "command" };
    assert_eq!(required_replay_filter(Some(filter.clone())), Ok(filter));
    assert_eq!(
        required_replay_filter::<u32>(None),
        Err("manual origin has no replay identity")
    );
}
