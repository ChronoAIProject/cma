use cma_core_store::retirement_archive::seal_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};

#[test]
fn original_source_requires_its_owner_and_exact_lease_shape() {
    let same = (Some(&4), Some(&4));
    let different = (Some(&3), Some(&4));
    let select = |id, owners, lease| {
        archive_original_route::<u8, u8, u8>(id, "sandbox", owners, lease, |first, second| {
            first == second
        })
    };
    assert_eq!(
        select(Ok("sandbox"), same, ArchiveLeaseField::Stored(8)),
        OriginalArchiveLease::Numbered(8)
    );
    assert_eq!(
        select(Ok("sandbox"), same, ArchiveLeaseField::Null),
        OriginalArchiveLease::Historical
    );
    assert_eq!(
        select(Ok("sandbox"), same, ArchiveLeaseField::Missing),
        OriginalArchiveLease::Historical
    );
    assert_eq!(
        select(Ok("sandbox"), different, ArchiveLeaseField::Stored(8)),
        OriginalArchiveLease::Refused
    );
    assert_eq!(
        archive_original_route::<u8, u8, u8>(
            Err(4),
            "sandbox",
            same,
            ArchiveLeaseField::Null,
            |_, _| panic!()
        ),
        OriginalArchiveLease::Refused
    );
    assert!(archive_evidence_text_matches::<u8>(
        Ok("original"),
        "original"
    ));
    assert!(!archive_evidence_text_matches::<u8>(
        Ok("foreign"),
        "original"
    ));
    assert!(!archive_evidence_text_matches(Err(7u8), "original"));
}

#[test]
fn historical_receipt_binds_original_retiring_parent_and_event() {
    use SandboxStatus::*;
    let parent = |status, revision| {
        historical_archive_seal(HistoricalArchiveSeal::Parent {
            status,
            revision,
            expected: 8,
        })
    };
    assert!(parent(Retiring, 8));
    assert!(!parent(Retired, 8));
    assert!(!parent(Retiring, 9));
    let intent = |digest, sandbox, transition| {
        historical_archive_seal(HistoricalArchiveSeal::Intent {
            digest,
            expected_digest: "digest",
            sandbox,
            expected_sandbox: "parent",
            transition,
        })
    };
    assert!(intent("digest", "parent", Some(Retiring)));
    assert!(!intent("other", "parent", Some(Retiring)));
    assert!(!intent("digest", "other", Some(Retiring)));
    assert!(!intent("digest", "parent", Some(Retired)));
    assert!(!intent("digest", "parent", None));
}

#[test]
fn numbered_receipt_keeps_the_lease_and_original_fence() {
    use MajorOpKind::*;
    use OpExecPhase::*;
    assert_eq!(
        archive_original_fence::<u8>(RetireSandbox, Executing, 7, Ok(true)),
        Some(7)
    );
    assert_eq!(
        archive_original_fence::<u8>(RetireSandbox, FencingRollback, 7, Ok(true)),
        None
    );
    assert_eq!(
        archive_original_fence::<u8>(ProvisionSandbox, Executing, 7, Ok(true)),
        None
    );
    assert_eq!(
        archive_original_fence::<u8>(RetireSandbox, Executing, 0, Ok(true)),
        None
    );
    assert_eq!(
        archive_original_fence::<u8>(RetireSandbox, Executing, 7, Ok(false)),
        None
    );
    assert_eq!(
        archive_original_fence(RetireSandbox, Executing, 7, Err(4u8)),
        None
    );
    let prefix = |original, current_id| {
        archive_numbered_seal(NumberedArchiveSeal::Lease {
            original,
            admitted_id: "original",
            current_id,
        })
    };
    assert!(prefix(Ok::<u64, u8>(7), "original"));
    assert!(!prefix(Ok(7), "other"));
    assert!(!prefix(Err(4), "original"));
    assert!(archive_numbered_seal::<u8>(NumberedArchiveSeal::Fences {
        admitted: 4,
        current: 4
    }));
    assert!(!archive_numbered_seal::<u8>(NumberedArchiveSeal::Fences {
        admitted: 4,
        current: 6
    }));
}
