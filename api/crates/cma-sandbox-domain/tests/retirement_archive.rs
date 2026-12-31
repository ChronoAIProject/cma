use cma_sandbox_domain::retirement_archive_record::{
    retirement_archive_preserved, retirement_archive_save_allowed,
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

#[test]
fn ordinary_save_retains_complete_archive_authority() {
    let held = RetirementArchiveRequirement {
        format: 1,
        operation_id: "de98646f-1234-4234-8234-0123456789ab".into(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    };
    let mut archived = held.clone();
    archived.verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "d".repeat(64),
        custody_sha256: "e".repeat(64),
        verification_sha256: "f".repeat(64),
    });
    assert!(retirement_archive_preserved(None, None));
    assert!(retirement_archive_preserved(
        Some(&archived),
        Some(&archived)
    ));
    assert!(!retirement_archive_preserved(None, Some(&archived)));
    assert!(!retirement_archive_preserved(Some(&archived), None));
    assert!(!retirement_archive_preserved(Some(&held), Some(&held)));
    assert!(!retirement_archive_preserved(Some(&held), Some(&archived)));

    let variants: [fn(&mut RetirementArchiveRequirement); 8] = [
        |record: &mut RetirementArchiveRequirement| record.format = 2,
        |record| record.operation_id.push('x'),
        |record| record.plan_sha256.push('x'),
        |record| record.source_sha256.push('x'),
        |record| record.exclusion_sha256.push('x'),
        |record| record.verified.as_mut().unwrap().manifest_sha256.push('x'),
        |record| record.verified.as_mut().unwrap().custody_sha256.push('x'),
        |record| {
            record
                .verified
                .as_mut()
                .unwrap()
                .verification_sha256
                .push('x')
        },
    ];
    for change in variants {
        let mut candidate = archived.clone();
        change(&mut candidate);
        assert!(!retirement_archive_preserved(
            Some(&archived),
            Some(&candidate)
        ));
    }
}

#[test]
fn ordinary_save_keeps_exact_qualified_archive() {
    let held = RetirementArchiveRequirement {
        format: 1,
        operation_id: "de98646f-1234-4234-8234-0123456789ab".into(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    };
    let mut archived = held.clone();
    archived.verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "d".repeat(64),
        custody_sha256: "e".repeat(64),
        verification_sha256: "f".repeat(64),
    });
    assert!(retirement_archive_save_allowed(
        None,
        None,
        SandboxStatus::Active
    ));
    assert!(!retirement_archive_save_allowed(
        Some(&held),
        Some(&held),
        SandboxStatus::Retiring
    ));
    assert!(!retirement_archive_save_allowed(
        None,
        Some(&archived),
        SandboxStatus::Retired
    ));
    assert!(!retirement_archive_save_allowed(
        Some(&archived),
        Some(&archived),
        SandboxStatus::Active
    ));
    assert!(retirement_archive_save_allowed(
        Some(&archived),
        Some(&archived),
        SandboxStatus::Retiring
    ));
    assert!(retirement_archive_save_allowed(
        Some(&archived),
        Some(&archived),
        SandboxStatus::Retired
    ));
    archived.operation_id.make_ascii_uppercase();
    assert!(!retirement_archive_save_allowed(
        Some(&archived),
        Some(&archived),
        SandboxStatus::Retired
    ));
}

#[test]
fn retained_archive_state_preserves_verified_status() {
    use cma_sandbox_domain::retirement_archive_record::retirement_archive_state_allowed;

    let mut held = RetirementArchiveRequirement {
        format: 1,
        operation_id: "00112233-4455-6677-8899-aabbccddeeff".into(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    };
    assert!(retirement_archive_state_allowed(None, SandboxStatus::Active));
    assert!(retirement_archive_state_allowed(Some(&held), SandboxStatus::Retiring));
    assert!(!retirement_archive_state_allowed(Some(&held), SandboxStatus::Retired));
    assert!(!retirement_archive_state_allowed(Some(&held), SandboxStatus::Active));
    held.verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "d".repeat(64),
        custody_sha256: "e".repeat(64),
        verification_sha256: "f".repeat(64),
    });
    assert!(retirement_archive_state_allowed(Some(&held), SandboxStatus::Retired));
    assert!(!retirement_archive_state_allowed(Some(&held), SandboxStatus::Active));
    held.format = 2;
    assert!(!retirement_archive_state_allowed(Some(&held), SandboxStatus::Retired));
}
