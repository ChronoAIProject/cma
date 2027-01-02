use cma_sandbox_domain::home_restore_custody::SandboxHomeRestoreEvidenceKind;
use cma_sandbox_domain::retained_home_callers::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn archive_preserves_header_receipt_and_retirement_order() {
    let digest = "a".repeat(64);
    let bad = "A".repeat(64);
    for (value, expected) in [
        (digest.as_str(), Ok(Some(19))),
        (bad.as_str(), Err("archive")),
    ] {
        let header = RetirementArchiveHeader {
            format: 1,
            operation_is_nil: false,
            operation: "uuid",
            canonical_operation: "uuid",
            digests: [&digest, &digest, value],
        };
        assert_eq!(checked_archive_receipt(header, Some(19), "archive"), expected);
    }
    assert_eq!(checked_archive_status(SandboxStatus::Active, None, "phase"), Ok(()));
    assert_eq!(checked_archive_status(SandboxStatus::Active, Some((Err("header"), true)), "phase"), Err("header"));
    assert_eq!(checked_archive_status(SandboxStatus::Retiring, Some((Ok(()), false)), "phase"), Ok(()));
    assert_eq!(checked_archive_status(SandboxStatus::Retired, Some((Ok(()), false)), "phase"), Err("phase"));
    assert_eq!(checked_archive_status(SandboxStatus::Retired, Some((Ok(()), true)), "phase"), Ok(()));
}

#[test]
fn restore_keeps_original_evidence_and_all_six_rosters() {
    let digest = "b".repeat(64);
    for (attested, expected) in [
        (Some("storage"), Ok(Some(19))),
        (Some("wrong"), Err("restore")),
        (None, Err("restore")),
    ] {
        let data = RestoredHomeRecord {
            restore: "restore",
            backup: "backup",
            operation: "operation",
            requester: "owner",
            key: &digest,
            requested_at: Some(1),
            observed_at: Some(2),
            observed: Some("storage"),
            attested,
            evidence: SandboxHomeRestoreEvidenceKind::Present,
        };
        assert_eq!(checked_restore_receipt(data, Some(19), "restore"), expected);
    }
    for (completed_at, expected) in [(Some(3), Ok(19)), (None, Err("header"))] {
        let data = RestoreReceiptHeader { inventory: &digest, home: "home", generation: 1, restored_to: Some(2), completed_at };
        assert_eq!(checked_restore_receipt_header(data, 19, "header"), expected);
    }

    let covered = ["agent"];
    let uncovered = ["other"];
    let duplicate = ["worktree", "worktree"];
    for (agents, worktrees, expected) in [
        (&uncovered[..], &["worktree"][..], true),
        (&uncovered[..], &duplicate[..], false),
        (&covered[..], &[][..], false),
    ] {
        let lists = RestoreReceiptRosters {
            covered_agents: &covered,
            uncovered_agents: agents,
            missing_workspaces: &[],
            missing_worktrees: &[],
            removed_agent_homes: &[],
            removed_worktrees: worktrees,
        };
        assert_eq!(restore_receipt_rosters_valid(lists), expected);
    }
}

#[test]
fn old_home_failure_precedes_its_missing_receipt() {
    assert_eq!(checked_retained_pair::<(), _, _>(Err("Home"), None::<u8>, "missing"), Err("Home"));
    assert_eq!(checked_retained_pair(Ok(()), None::<u8>, "missing"), Err("missing"));
    assert_eq!(checked_retained_pair(Ok(()), Some(19u8), "missing"), Ok(((), 19)));
}
