use cma_core_store::sandbox_storage::failed_admission::rules::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn failed_admission_reads_the_latest_three_boundaries() {
    let query = failed_admission_history("sbx_fixture");
    assert_eq!(query.sandbox, "sbx_fixture");
    assert_eq!(
        query.boundaries,
        [
            "status_changed",
            "runtime_recovery_admitted",
            "revived",
            "rotated"
        ]
    );
    assert_eq!(query.sequence_order, -1);
    assert_eq!(query.limit, 3);
}

#[test]
fn applied_receipt_is_bound_to_its_sandbox_command_and_time() {
    for (status, command) in [
        (SandboxStatus::Pausing, "pause"),
        (SandboxStatus::Reviving, "revive"),
        (SandboxStatus::Retiring, "retire"),
    ] {
        let query =
            applied_admission_receipt("sbx_fixture", status, "2026-12-31T00:00:00Z").unwrap();
        assert_eq!(
            (query.sandbox, query.command, query.at, query.limit),
            ("sbx_fixture", command, "2026-12-31T00:00:00Z", 2)
        );
    }
    assert!(applied_admission_receipt("sbx_fixture", SandboxStatus::Rotating, "now").is_none());
}
