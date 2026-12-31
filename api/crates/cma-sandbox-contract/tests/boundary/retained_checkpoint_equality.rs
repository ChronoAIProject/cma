use cma_sandbox_contract::home_snapshot_equality::{same_snapshot_job, same_snapshot_view};
use cma_sandbox_contract::home_snapshot_job::{
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
};
use cma_sandbox_contract::home_snapshot_view::{HomeSnapshotViewObservation, HomeSnapshotViewReceipt};

fn view() -> HomeSnapshotViewObservation {
    HomeSnapshotViewObservation {
        receipt: HomeSnapshotViewReceipt {
            request_sha256: "1".repeat(64),
            volume_reference: "disk".into(),
            volume_generation: "0001".into(),
        },
        bound_volume: None,
    }
}

#[test]
fn view_matches_only_the_original_observation() {
    let original = view();
    assert!(same_snapshot_view(&original, &original.clone()));
    let edits: [fn(&mut HomeSnapshotViewObservation); 4] = [
        |v| v.receipt.request_sha256 = "2".repeat(64),
        |v| v.receipt.volume_reference.push('2'),
        |v| v.receipt.volume_generation = "1".into(),
        |v| v.bound_volume = Some(String::new()),
    ];
    for edit in edits {
        let mut changed = original.clone();
        edit(&mut changed);
        assert!(!same_snapshot_view(&original, &changed));
        assert!(!same_snapshot_view(&changed, &original));
    }
    let mut a = original.clone();
    a.bound_volume = Some("pv-a".into());
    let mut b = a.clone();
    assert!(same_snapshot_view(&a, &b));
    b.bound_volume = Some("pv-b".into());
    assert!(!same_snapshot_view(&a, &b));
}

#[test]
fn job_matches_only_the_original_observation() {
    use HomeSnapshotExportJobPhase::{Exporting, Failed, Pending, Ready};

    let request = |phase| HomeSnapshotExportJobObservation {
        receipt: HomeSnapshotExportJobReceipt {
            request_sha256: "3".repeat(64),
            pod_reference: "export".into(),
            pod_generation: "001".into(),
        },
        view: view(),
        phase,
    };
    for left in [Pending, Exporting, Ready, Failed] {
        for right in [Pending, Exporting, Ready, Failed] {
            assert_eq!(same_snapshot_job(&request(left), &request(right)), left == right);
        }
    }
    let original = request(Ready);
    let edits: [fn(&mut HomeSnapshotExportJobObservation); 5] = [
        |v| v.receipt.request_sha256 = "4".repeat(64),
        |v| v.receipt.pod_reference.push('2'),
        |v| v.receipt.pod_generation = "1".into(),
        |v| v.view.receipt.request_sha256 = "5".repeat(64),
        |v| v.view.bound_volume = Some("pv".into()),
    ];
    for edit in edits {
        let mut changed = original.clone();
        edit(&mut changed);
        assert!(!same_snapshot_job(&original, &changed));
        assert!(!same_snapshot_job(&changed, &original));
    }
}
