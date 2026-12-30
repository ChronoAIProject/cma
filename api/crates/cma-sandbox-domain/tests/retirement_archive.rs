use cma_sandbox_domain::retirement_archive_record::{
    retirement_archive_status_allowed, RetirementArchiveReceipt, RetirementArchiveRequirement,
};
use cma_sandbox_domain::{status::SandboxStatus, SandboxModelError};
use serde_json::json;

#[test]
fn retained_custody_requires_each_exact_digest() {
    let old = json!({
        "format": 1,
        "operation_id": "de98646f-1234-4234-8234-0123456789ab",
        "plan_sha256": "a".repeat(64),
        "source_sha256": "b".repeat(64),
        "exclusion_sha256": "c".repeat(64),
        "verified": null
    });
    let original: RetirementArchiveRequirement = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(original.validate(), Ok(()));
    assert_eq!(serde_json::to_value(&original).unwrap(), old);
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "permanent retirement archive requirement is invalid or held",
    });
    for operation in [
        "00000000-0000-0000-0000-000000000000",
        "DE98646F-1234-4234-8234-0123456789AB",
        "de98646f1234423482340123456789ab",
        "invalid",
    ] {
        let mut changed = original.clone();
        changed.operation_id = operation.into();
        assert_eq!(changed.validate(), invalid, "{operation}");
    }
    let mut changed = original.clone();
    changed.format = 2;
    assert_eq!(changed.validate(), invalid);
    let mut changed = original.clone();
    changed.source_sha256 = "B".repeat(64);
    assert_eq!(changed.validate(), invalid);
    changed = original;
    changed.verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "d".repeat(64),
        custody_sha256: "e".repeat(64),
        verification_sha256: "f".repeat(63),
    });
    assert_eq!(changed.validate(), invalid);
    changed
        .verified
        .as_mut()
        .unwrap()
        .verification_sha256
        .push('f');
    assert_eq!(changed.validate(), Ok(()));
    assert!(retirement_archive_status_allowed(
        SandboxStatus::Active,
        None
    ));
    assert!(!retirement_archive_status_allowed(
        SandboxStatus::Active,
        Some(true)
    ));
    assert!(retirement_archive_status_allowed(
        SandboxStatus::Retiring,
        Some(false)
    ));
    assert!(!retirement_archive_status_allowed(
        SandboxStatus::Retired,
        Some(false)
    ));
    assert!(retirement_archive_status_allowed(
        SandboxStatus::Retired,
        Some(true)
    ));
}
