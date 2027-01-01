use cma_usage::registration_capacity_rules::*;

#[cfg(feature = "reporting")]
#[test]
fn unknown_commit_cannot_retry_or_return_success() {
    use cma_kit_mongo::transactions::CommitResolution;

    assert!(matches!(
        registration_commit::<u64>(CommitResolution::Committed),
        RegistrationCommit::Return
    ));
    assert!(matches!(
        registration_commit(CommitResolution::Retry(1u64)),
        RegistrationCommit::Retry
    ));
    assert!(matches!(
        registration_commit(CommitResolution::Unknown(2u64)),
        RegistrationCommit::Unknown(2)
    ));
    assert!(matches!(
        registration_commit(CommitResolution::Failed(3u64)),
        RegistrationCommit::Failed(3)
    ));
}

#[test]
fn retained_registration_or_first_observation_stops_the_ordered_search() {
    assert!(matches!(
        registration_evidence_next(true, 0),
        RegistrationEvidence::Known
    ));
    assert!(matches!(
        registration_evidence_next(true, 14),
        RegistrationEvidence::Known
    ));
    for expected in 0..14 {
        assert!(
            matches!(registration_evidence_next(false, expected), RegistrationEvidence::Find { index } if index == expected)
        );
    }
    assert!(matches!(
        registration_evidence_next(false, 14),
        RegistrationEvidence::Unknown
    ));
}

#[test]
fn unreadable_activation_keeps_the_cohort_and_quarantines_writes() {
    use RegistrationMarker::{Missing, Readable, Unreadable};

    assert!(matches!(
        registration_open(true, Missing),
        RegistrationOpen::MissingActivation
    ));
    assert!(matches!(
        registration_open(false, Missing),
        RegistrationOpen::Open {
            activated: false,
            quarantine: false
        }
    ));
    assert!(matches!(
        registration_open(true, Readable),
        RegistrationOpen::Open {
            activated: true,
            quarantine: false
        }
    ));
    assert!(matches!(
        registration_open(true, Unreadable),
        RegistrationOpen::Open {
            activated: true,
            quarantine: true
        }
    ));
}

#[test]
fn registration_count_checks_activation_before_the_actual_count() {
    assert!(matches!(
        registration_retained_count(Some(-1), Some(-1)),
        Err(RegistrationCountError::Activation)
    ));
    assert!(matches!(
        registration_retained_count(None, Some(4)),
        Err(RegistrationCountError::Activation)
    ));
    assert!(matches!(
        registration_retained_count(Some(10), None),
        Err(RegistrationCountError::Count)
    ));
    assert!(matches!(
        registration_retained_count(Some(10), Some(-1)),
        Err(RegistrationCountError::Count)
    ));
    assert!(matches!(
        registration_retained_count(Some(0), Some(42)),
        Ok(42)
    ));
}

#[test]
fn unset_public_ceiling_still_bounds_the_signed_counter() {
    assert_eq!(registration_upper_bound(None), i64::MAX);
    assert_eq!(registration_upper_bound(Some(0)), 0);
    assert_eq!(
        registration_upper_bound(Some(u32::MAX)),
        i64::from(u32::MAX)
    );
}

#[test]
fn legacy_can_admit_only_before_any_activation() {
    assert!(registration_unactivated(None, false, false));
    assert!(!registration_unactivated(None, false, true));
    assert!(!registration_unactivated(None, true, false));
    assert!(!registration_unactivated(Some(0), false, false));
}

#[test]
fn availability_reads_only_when_settings_and_activation_require_it() {
    assert!(matches!(
        registration_availability_read(Err(()), false),
        RegistrationAvailability::Refuse
    ));
    assert!(matches!(
        registration_availability_read(Ok(None), false),
        RegistrationAvailability::CheckObservation { upper } if upper == i64::MAX as u64
    ));
    assert!(matches!(
        registration_availability_read(Ok(None), true),
        RegistrationAvailability::ReadCount { upper } if upper == i64::MAX as u64
    ));
    assert!(matches!(
        registration_availability_read(Ok(Some(0)), false),
        RegistrationAvailability::ReadCount { upper: 0 }
    ));
}

#[test]
fn availability_requires_a_readable_count_strictly_below_the_ceiling() {
    assert!(!registration_available_count(Ok(4), 4));
    assert!(registration_available_count(Ok(3), 4));
    assert!(!registration_available_count(
        Err(RegistrationCountError::Count),
        4
    ));
}

#[test]
fn unreadable_and_driver_body_failures_remain_distinct_after_abort() {
    assert!(matches!(
        registration_body_failure::<u64>(RegistrationBodyFailure::Unreadable),
        RegistrationBodyDisposition::Refuse
    ));
    assert!(matches!(
        registration_body_failure(RegistrationBodyFailure::Driver {
            error: 11u64,
            retry: true
        }),
        RegistrationBodyDisposition::Retry
    ));
    assert!(matches!(
        registration_body_failure(RegistrationBodyFailure::Driver {
            error: 12u64,
            retry: false
        }),
        RegistrationBodyDisposition::Driver(12)
    ));
}

#[test]
fn activation_retries_only_the_authorized_driver_failure() {
    assert!(!registration_activation_retry(None));
    assert!(!registration_activation_retry(Some(false)));
    assert!(registration_activation_retry(Some(true)));
}

#[cfg(feature = "reporting")]
#[test]
fn registration_keys_preserve_the_retained_bson() {
    use cma_types::SubjectId;
    use cma_usage::registration_capacity_reads::{capacity_key, registration_key};
    use mongodb::bson::doc;

    assert_eq!(
        capacity_key(),
        doc! {"_id": {"scope": "registration_capacity"}}
    );
    assert_eq!(
        registration_key(&SubjectId::new("owner")),
        doc! {"_id": {"scope": "registration", "subject": "owner"}},
    );
}

#[cfg(feature = "reporting")]
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable server"]
async fn public_lookup_uses_only_receipt_presence() {
    use cma_types::SubjectId;
    use cma_usage::registration_capacity_reads::is_public;
    use mongodb::{
        bson::{doc, Document},
        Client,
    };

    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("usage_registration_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let admissions = database.collection::<Document>("sandbox_admissions");
    let owner = SubjectId::new("owner");
    assert!(!is_public(&admissions, &owner, None).await.unwrap());
    admissions
        .insert_one(doc! {
            "_id": {"scope": "registration", "subject": "owner"},
            "document_schema_version": "unreadable",
        })
        .await
        .unwrap();
    assert!(is_public(&admissions, &owner, None).await.unwrap());
    assert!(!is_public(&admissions, &SubjectId::new("other"), None)
        .await
        .unwrap());
    database.drop().await.unwrap();
}

#[cfg(feature = "reporting")]
#[test]
fn registration_activation_error_keeps_the_original_kind() {
    use cma_types::StoreError;
    use cma_usage::registration_activation::activation_store_error;
    use cma_usage::registration_capacity_reads::RegistrationActivationError;

    let malformed =
        RegistrationActivationError::Unreadable(StoreError::Malformed("fixture marker".into()));
    assert!(
        matches!(activation_store_error(malformed), StoreError::Malformed(text) if text == "fixture marker")
    );
    let error = mongodb::error::Error::custom("fixture driver");
    let expected = format!("read capacity activation: {error}");
    assert!(
        matches!(activation_store_error(RegistrationActivationError::Driver(error)), StoreError::Unavailable(text) if text == expected)
    );
}
