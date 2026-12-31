use cma_core_store::sandbox_storage::admission_replay::{
    origin_filter,
    rules::{decode_unique_replay, replay_fingerprint, AmbiguousOrigin, ReplayDecodeError},
    unique_origin_replay,
};
use layer2_core::sandbox::{store::SandboxStoreError, SandboxOrigin};
use mongodb::bson::doc;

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
