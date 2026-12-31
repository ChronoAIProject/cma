use super::*;
use crate::store::sandboxes::sandbox_replacement_fields;
use layer2_core::sandbox::{SandboxBackgroundCheckpointPlan, SandboxHome};
use layer3_adapter::{
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
    HomeSnapshotExportReceipt, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest,
    HomeSnapshotViewObservation, HomeSnapshotViewReceipt, HomeVolumePolicy, HomeVolumeReceipt,
};

const AT: &str = "2026-09-05T00:00:00Z";
const EXPIRES: &str = "2026-09-05T00:01:00Z";
const HOLDER: &str = "historical-publication-fixture";

pub(super) fn checkpoint_publication_sandbox(id: &str) -> Sandbox {
    let mut sandbox = active_sandbox(id);
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 8,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-home-generation".into(),
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox
}

fn claim(sandbox: &mut Sandbox) -> u64 {
    sandbox
        .claim_background_checkpoint(HOLDER.into(), AT.into(), EXPIRES.into())
        .unwrap();
    sandbox
        .lifecycle
        .background_checkpoint
        .as_ref()
        .unwrap()
        .work
        .lease
        .as_ref()
        .unwrap()
        .fence
}

/// Reconstruct the persisted state of an already verified predecessor capture
/// so the test enters the retained publication transaction with exact custody.
pub(super) async fn prepare(
    store: &MongoSandboxStore,
    current: &Sandbox,
    checkpoint: SandboxCheckpointRef,
) -> SandboxCheckpointMutation {
    let mut frozen = current.clone();
    let epoch = checkpoint.epoch;
    if frozen.lifecycle.background_checkpoint.is_some() {
        let fence = claim(&mut frozen);
        frozen
            .complete_background_checkpoint_cleanup(HOLDER, fence, AT.into())
            .unwrap();
    }
    let snapshot = HomeSnapshotRequest {
        capture_id: format!("{}-checkpoint-{epoch}", current.id),
        epoch,
        home: current
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap(),
        snapshot_class: "fixture-snapshot-class".into(),
    };
    frozen
        .begin_background_checkpoint(
            SandboxBackgroundCheckpointPlan {
                snapshot: snapshot.clone(),
                runtime: current.runtime.clone().unwrap(),
                conversations: Vec::new(),
                image: format!("fixture/runtime@sha256:{}", "a".repeat(64)),
            },
            AT.into(),
        )
        .unwrap();
    let capture = frozen.lifecycle.background_checkpoint.as_mut().unwrap();
    capture.progress.snapshot = Some(HomeSnapshotObservation {
        receipt: HomeSnapshotReceipt {
            capture_id: snapshot.capture_id.clone(),
            request_sha256: snapshot.computed_sha256(),
            snapshot_reference: "fixture-snapshot".into(),
            snapshot_generation: "fixture-snapshot-generation".into(),
        },
        captured_at: Some(AT.into()),
        ready: true,
    });
    let request = capture.export_request().unwrap();
    let request_sha256 = request.computed_sha256().unwrap();
    let mut view = HomeSnapshotViewObservation {
        receipt: HomeSnapshotViewReceipt {
            request_sha256: request_sha256.clone(),
            volume_reference: format!("cma-view-{}", &request_sha256[..52]),
            volume_generation: "fixture-view-generation".into(),
        },
        bound_volume: None,
    };
    capture.progress.view = Some(view.clone());
    let job_sha256 = capture.job_request().unwrap().computed_sha256().unwrap();
    view.bound_volume = Some("fixture-derived-volume".into());
    capture.progress.job = Some(HomeSnapshotExportJobObservation {
        receipt: HomeSnapshotExportJobReceipt {
            request_sha256: job_sha256.clone(),
            pod_reference: format!("cma-export-{}", &job_sha256[..48]),
            pod_generation: "fixture-pod-generation".into(),
        },
        view,
        phase: HomeSnapshotExportJobPhase::Ready,
    });
    let manifest = super::super::model::find_manifest(
        &store.checkpoint_objects.manifests,
        current.id.as_str(),
        &checkpoint.object_reference,
    )
    .await
    .unwrap()
    .unwrap();
    capture.progress.uploaded = Some(HomeSnapshotExportReceipt {
        request_sha256,
        checkpoint: CheckpointReceipt {
            epoch,
            object_reference: checkpoint.object_reference.clone(),
            sha256: checkpoint.sha256.clone(),
            writers: WriterState::Resumed,
        },
        archive_bytes: manifest.size_bytes.try_into().unwrap(),
        conversations: Vec::new(),
    });
    let fence = claim(&mut frozen);
    let fields = sandbox_replacement_fields(&frozen).unwrap();
    let written = store
        .sandboxes
        .update_one(
            doc! { "_id": current.id.as_str(), "revision": i64::try_from(current.revision).unwrap() },
            doc! { "$set": fields },
        )
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    assert_eq!(
        store.get_sandbox(&frozen.id).await.unwrap().unwrap(),
        frozen
    );

    let mut next = frozen.clone();
    next.publish_background_checkpoint(checkpoint.clone(), HOLDER, fence, AT.into())
        .unwrap();
    SandboxCheckpointMutation {
        guard: SandboxMutationGuard::capture(&frozen),
        agents: Vec::new(),
        nonblocking: true,
        checkpoint,
        sandbox: next,
        appended_at: AT.into(),
    }
}
