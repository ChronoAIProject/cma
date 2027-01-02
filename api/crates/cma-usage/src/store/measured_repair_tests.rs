use super::*;

#[test]
fn measured_repair_preserves_the_legacy_request_key() {
    let request = MeasuredRepair {
        source_stream: "00000000-0000-4000-e000-000000000002".into(),
        minute: 120,
        evidence_digest: "a".repeat(64),
        predecessor_event: "00000000-0000-4000-e000-000000000003".into(),
    };
    let literal = concat!(
        r#"{"source_stream":"00000000-0000-4000-e000-000000000002","minute":120,"evidence_digest":""#,
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        r#"","predecessor_event":"00000000-0000-4000-e000-000000000003"}"#,
    );
    assert_eq!(serde_json::to_vec(&request).unwrap(), literal.as_bytes());
    assert_eq!(
        request.key::<()>("ns").ok(),
        Some(format!("repair/6e73/{}", hash(literal.as_bytes())))
    );
}

#[test]
fn repair_passes_only_original_driver_errors_to_the_retry_policy() {
    let direct = MongoError::custom("fixture driver error");
    let nested = MongoError::custom("fixture completeness driver error");
    assert!(matches!(
        publication_body_error::<()>(MeasuredPublicationError::Driver(direct)),
        MeasuredTransactionBodyError::Driver(_)
    ));
    assert!(matches!(
        publication_body_error::<()>(MeasuredPublicationError::Completeness(
            ProjectError::Driver(nested)
        )),
        MeasuredTransactionBodyError::Driver(_)
    ));
    assert!(matches!(
        publication_body_error::<()>(MeasuredPublicationError::Conflict),
        MeasuredTransactionBodyError::Domain(MeasuredRepairError::Publication(
            MeasuredPublicationError::Conflict
        ))
    ));
    assert!(matches!(
        publication_body_error::<()>(MeasuredPublicationError::Completeness(
            ProjectError::Corrupt
        )),
        MeasuredTransactionBodyError::Domain(MeasuredRepairError::Publication(
            MeasuredPublicationError::Completeness(ProjectError::Corrupt)
        ))
    ));
}
