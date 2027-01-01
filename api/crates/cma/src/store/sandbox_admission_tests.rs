use std::time::Duration;

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

use super::{admission_retry_delay, origin_filter, unique_origin_replay};

#[test]
fn retry_delay_is_exponential_and_bounded() {
    let delays = (1..=8).map(admission_retry_delay).collect::<Vec<_>>();
    assert_eq!(
        delays,
        [1, 2, 4, 8, 16, 32, 32, 32].map(Duration::from_millis)
    );
    assert_eq!(admission_retry_delay(usize::MAX), Duration::from_millis(32));
}

#[test]
fn replay_discovery_covers_query_and_embedded_origin_fields() {
    assert_eq!(
        origin_filter(
            "owner",
            &layer2_core::sandbox::SandboxOrigin::Trigger {
                launch_id: "launch-one".into()
            }
        )
        .unwrap(),
        doc! {
            "$or": [
                {
                    "owner": "owner",
                    "origin_type": "trigger",
                    "origin_launch_id": "launch-one",
                },
                {
                    "record.owner": "owner",
                    "record.origin.type": "trigger",
                    "record.origin.launch_id": "launch-one",
                },
            ],
        }
    );
}

#[test]
fn replay_discovery_rejects_multiple_candidates_before_decoding() {
    assert!(matches!(
        unique_origin_replay(vec![doc! {}, doc! {}]),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn replay_filter_keeps_manual_absent_and_lifecycle_fields_exact() {
    use layer2_core::sandbox::SandboxOrigin;

    assert_eq!(origin_filter("owner", &SandboxOrigin::Manual), None);
    assert_eq!(
        origin_filter(
            "owner",
            &SandboxOrigin::Lifecycle {
                operation_id: "operation-one".into(),
            },
        ),
        Some(doc! {
            "$or": [
                {
                    "owner": "owner",
                    "origin_type": "lifecycle",
                    "origin_operation_id": "operation-one",
                },
                {
                    "record.owner": "owner",
                    "record.origin.type": "lifecycle",
                    "record.origin.operation_id": "operation-one",
                },
            ],
        })
    );
}

#[test]
fn replay_discovery_reports_the_exact_error_for_duplicate_candidates() {
    match unique_origin_replay(vec![doc! {}, doc! {}]) {
        Err(SandboxStoreError::Corrupt(error)) => {
            assert_eq!(error, "multiple sandboxes claim one admission origin");
        }
        other => panic!("expected duplicate origin corruption, got {other:?}"),
    }
}

#[test]
fn admission_metadata_refuses_wrong_fingerprints_before_decoding_names() {
    use crate::store::sandbox_admission_mongo_integration_tests::sandbox;
    use crate::store::sandboxes::{admitted_sandbox_document, read_sandbox};
    use layer2_core::sandbox::{
        store::SandboxAdmission, store::SandboxAdmissionName, SandboxOrigin,
    };
    use mongodb::bson::Bson;

    let aggregate = sandbox("sbx_metadata", "launch-metadata");
    let admission = SandboxAdmission::new(
        aggregate.clone(),
        SandboxAdmissionName::Exact(aggregate.name.clone()),
        1,
        aggregate.created_at.clone(),
    )
    .unwrap();
    let valid = admitted_sandbox_document(
        &aggregate,
        1,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    assert_eq!(read_sandbox(&valid).unwrap(), aggregate);

    let mut malformed = valid.clone();
    malformed.insert("admission_name", Bson::Null);
    assert!(
        matches!(read_sandbox(&malformed), Err(SandboxStoreError::Corrupt(ref message))
        if message.starts_with("sandbox admission name is invalid: "))
    );
    for fingerprint in [None, Some(Bson::Null), Some(Bson::Int32(17))] {
        match fingerprint {
            Some(fingerprint) => {
                malformed.insert("admission_fingerprint", fingerprint);
            }
            None => {
                malformed.remove("admission_fingerprint");
            }
        }
        assert_eq!(
            read_sandbox(&malformed).unwrap_err(),
            SandboxStoreError::Corrupt(
                "sandbox admission metadata disagrees with its origin".into()
            )
        );
    }

    let mut manual = aggregate;
    manual.origin = SandboxOrigin::Manual;
    let mut row = admitted_sandbox_document(
        &manual,
        1,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    assert_eq!(read_sandbox(&row).unwrap(), manual);
    row.remove("admission_name");
    assert_eq!(
        read_sandbox(&row).unwrap_err(),
        SandboxStoreError::Corrupt("sandbox admission metadata disagrees with its origin".into())
    );
}
