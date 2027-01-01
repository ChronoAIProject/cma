use cma_usage::operator_ceilings_rules::*;

#[test]
fn absent_policy_and_malformed_policy_have_distinct_results() {
    assert!(matches!(
        operator_ceilings_field::<u64>(None),
        CeilingsField::Default
    ));
    assert!(matches!(
        operator_ceilings_field::<u64>(Some(Err(()))),
        CeilingsField::Malformed
    ));
    assert!(matches!(
        operator_ceilings_field(Some(Ok(47u64))),
        CeilingsField::Decode(47)
    ));
}

#[test]
fn singleton_write_uses_the_original_revision_and_selected_record() {
    assert!(matches!(
        operator_ceilings_write::<u64>(None, true, 7),
        CeilingsWrite::Unchanged
    ));
    assert!(matches!(
        operator_ceilings_write(Some(5u64), false, 0),
        CeilingsWrite::Update {
            next: 5,
            fence: CeilingsFence::Insert
        }
    ));
    assert!(matches!(
        operator_ceilings_write(Some(6u64), true, 0),
        CeilingsWrite::Update {
            next: 6,
            fence: CeilingsFence::SetInitial
        }
    ));
    assert!(matches!(
        operator_ceilings_write(Some(8u64), true, 7),
        CeilingsWrite::Update {
            next: 8,
            fence: CeilingsFence::SetRevision(7)
        }
    ));
}

#[test]
fn history_requires_the_actual_change_record() {
    assert_eq!(operator_ceilings_evidence::<u64>(None), Err(()));
    assert_eq!(operator_ceilings_evidence(Some(39u64)), Ok(39));
}

#[test]
fn domain_failure_survives_and_only_selected_driver_errors_retry() {
    assert!(matches!(
        operator_ceilings_failure::<u64, u64>(CeilingsFailure::Domain(64)),
        CeilingsFailureAction::Domain(64)
    ));
    assert!(matches!(
        operator_ceilings_failure::<u64, u64>(CeilingsFailure::Driver {
            error: 19,
            retry: false
        }),
        CeilingsFailureAction::Driver(19)
    ));
    assert!(matches!(
        operator_ceilings_failure::<u64, u64>(CeilingsFailure::Driver {
            error: 18,
            retry: true
        }),
        CeilingsFailureAction::Retry
    ));
}

#[cfg(feature = "reporting")]
#[test]
fn bson_requires_schema_then_the_canonical_policy_record() {
    use cma_types::StoreError;
    use cma_usage::{
        admission::AdmissionCeilings,
        operator_ceilings_store::{decode_ceilings, CeilingsChangeRequest, CeilingsRecords},
    };
    use mongodb::bson::doc;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct State {
        revision: u64,
    }

    struct Records;

    impl CeilingsRecords for Records {
        type State = State;
        type Change = AdmissionCeilings;

        fn validate(state: &State) -> Result<(), StoreError> {
            if state.revision > 0 {
                return Err(StoreError::Malformed("fixture revision".into()));
            }
            Ok(())
        }

        fn changed(_: &State, _: &CeilingsChangeRequest<'_>) -> Result<Option<State>, StoreError> {
            unreachable!()
        }
        fn revision(state: &State) -> u64 {
            state.revision
        }
        fn last_change(_: &State) -> Option<&AdmissionCeilings> {
            None
        }
    }

    assert_eq!(
        decode_ceilings::<Records>(&doc! {"document_schema_version": 1_i64}, 1).unwrap(),
        State::default()
    );
    for (document, expected) in [
        (
            doc! {"document_schema_version": 1_i64, "admission_ceilings": "invalid"},
            "stored admission ceilings is not a document",
        ),
        (
            doc! {"document_schema_version": 1_i64, "admission_ceilings": {"revision": "invalid"}},
            "stored admission ceilings is invalid",
        ),
        (
            doc! {"document_schema_version": 1_i64, "admission_ceilings": {"revision": 1_i64}},
            "fixture revision",
        ),
    ] {
        assert!(
            matches!(decode_ceilings::<Records>(&document, 1), Err(StoreError::Malformed(reason)) if reason == expected)
        );
    }
    let wrong_schema = doc! {"document_schema_version": 2_i64, "admission_ceilings": "invalid"};
    let schema_error = cma_kit_mongo::require_version(&wrong_schema, 1).unwrap_err();
    assert!(
        matches!(decode_ceilings::<Records>(&wrong_schema, 1), Err(StoreError::Malformed(reason)) if reason == schema_error)
    );
}
