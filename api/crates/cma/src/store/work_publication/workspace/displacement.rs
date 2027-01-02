//! Settle a pinned initialization once its original Runtime is proved stopped.

use super::*;
use crate::store::agent_receiver_pause::RevivePauseProof;
use crate::store::sandbox_transactions::ApplyError as LifecycleError;
use crate::store::work_claim_authority::workspace_claim;
use crate::store::workspace_admission::commit::WORKSPACE_PREDECESSOR_POD;
use cma_operation_runner::workspace::displacement::{
    interruption_readback, workspace_capture_matches, workspace_displacement,
    workspace_displacement_claim, workspace_interruption_write,
    workspace_pause_stop, workspace_pin_candidate, workspace_pinned_capture,
    workspace_needs_loss, workspace_reconcile, workspace_recorded_pause, workspace_recorded_runtime_loss,
    WorkspaceReconcile,
    workspace_runtime_loss_source, workspace_stop_claim_matches,
    workspace_stop_source, workspace_replacement_match, workspace_replacement_probe,
    workspace_replay_step, workspace_observation, workspace_physical_action, workspace_stop_action,
    WorkspaceReplayStep, WorkspaceObservation, WorkspacePhysicalAction, WorkspacePhysicalEvidence,
    WorkspaceStopAction, WorkspaceStopObservation,
    WorkspaceCapturedPod, WorkspaceDisplacement, WorkspaceDisplacementClaim,
    WorkspaceInterruptionWrite, WorkspaceObservedParent, WorkspacePinCandidate, WorkspacePinnedCapture,
    WorkspacePinnedStop, WorkspacePredecessorCapture, WorkspacePredecessorIdentity,
    WorkspaceReplacementMatch, WorkspaceReplacementObservation, WorkspaceReplacementProbe,
    WorkspaceRuntimeLossSource, WorkspaceRuntimePin, WorkspaceStopClaim, WorkspaceSuccessor,
    WorkspaceSuccessorBinding,
    WorkspaceStopSource,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::WorkAuthority;
use mongodb::{
    bson::{self, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};

const EFFECT_TARGET: &str = "workspace_effect_target";
const STOP: &str = "workspace_initialization_stop_v1";
const INTERRUPTED: &str = "workspace_initialization_interrupted_v1";
const FAILURE: &str = "workspace_initialization_interrupted";

#[derive(Serialize, Deserialize)]
struct RuntimeIdentity {
    runtime: String,
    generation: u64,
    boot: String,
    home: String,
}

impl RuntimeIdentity {
    // formal: no decision — Borrow the exact Runtime fields for the Runner decision.
    fn borrow<'a>(&'a self, sandbox: &'a str) -> WorkspaceRuntimePin<'a> {
        WorkspaceRuntimePin {
            sandbox_id: sandbox,
            runtime_id: &self.runtime,
            generation: self.generation,
            boot_id: &self.boot,
            home_identity: &self.home,
        }
    }
}

#[derive(Deserialize)]
struct EffectTarget {
    operation: String,
    #[serde(flatten)]
    runtime: RuntimeIdentity,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeStop {
    sandbox: String,
    runtime: RuntimeIdentity,
    physical: PhysicalStop,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PhysicalStop {
    Pause(RevivePauseProof),
    Replacement {
        captured: layer3_adapter::RetainedRuntimePod,
        observed: layer3_adapter::RetainedRuntimeReplacement,
    },
    RuntimeLoss {
        revive_operation: String,
        revive_originating_fence: u64,
        resume: layer3_adapter::RuntimeTransitionPermit,
        predecessor: layer3_adapter::RetainedStartupPolicyPredecessor,
        captured: layer3_adapter::RetainedRuntimePod,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredStop {
    workspace: String,
    owner: String,
    target: Document,
    originating_fence: u64,
    stop: RuntimeStop,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapturedPredecessorPod {
    operation: String,
    pod: layer3_adapter::RetainedRuntimePod,
}

// formal: blocked — Read the Pod attached to the exact Workspace operation and Runtime pin. | BSON | Decode the literal capture and pass its actual operation and identity to workspace_capture_matches. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::native_initialization_pins_the_pod_before_sending
fn read_captured_pod(
    row: &Document,
    operation: &str,
    pinned: WorkspaceRuntimePin<'_>,
    parent: &Sandbox,
) -> Result<Option<layer3_adapter::RetainedRuntimePod>, SandboxStoreError> {
    let Some(raw) = row.get(WORKSPACE_PREDECESSOR_POD) else {
        return Ok(None);
    };
    let envelope = raw
        .as_document()
        .ok_or_else(|| corrupt("Workspace predecessor Pod envelope is not a document"))?;
    envelope.get_document("pod").map_err(corrupt)?;
    let captured: CapturedPredecessorPod =
        bson::deserialize_from_document(envelope.clone()).map_err(corrupt)?;
    let pod = captured.pod;
    if !captured_pod_matches(parent, operation, pinned, &captured.operation, &pod) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(pod))
}

// formal: blocked — Decode the exact effect target before checking the stored Pod. | BSON | Forward the original operation and Runtime pin to read_captured_pod. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::native_initialization_pins_the_pod_before_sending
pub(in crate::store) fn read_capture_for_effect(
    row: &Document,
    parent: &Sandbox,
    target: &Document,
    operation: &str,
) -> Result<Option<layer3_adapter::RetainedRuntimePod>, SandboxStoreError> {
    let target: EffectTarget = bson::deserialize_from_document(target.clone()).map_err(corrupt)?;
    read_captured_pod(row, operation, target.runtime.borrow(parent.id.as_str()), parent)
}

// formal: blocked — Compare the exact saved pin against the observed Pod before writing the capture. | BSON | Decode the Runtime target and pass it with the provider observation to workspace_capture_matches. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::native_initialization_pins_the_pod_before_sending
pub(in crate::store) fn workspace_pod_for_effect(
    parent: &Sandbox,
    target: &Document,
    operation: &str,
    pod: &layer3_adapter::RetainedRuntimePod,
) -> Result<bool, SandboxStoreError> {
    let target: EffectTarget = bson::deserialize_from_document(target.clone()).map_err(corrupt)?;
    Ok(captured_pod_matches(
        parent,
        operation,
        target.runtime.borrow(parent.id.as_str()),
        &target.operation,
        pod,
    ))
}

// formal: blocked — Supply the exact retained member from the parent, then the operation and Runtime from the pin and Pod. | Store aggregate | Project the persisted retained Home member and literal Pod fields. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn captured_pod_matches(
    parent: &Sandbox,
    operation: &str,
    pin: WorkspaceRuntimePin<'_>,
    recorded_operation: &str,
    pod: &layer3_adapter::RetainedRuntimePod,
) -> bool {
    let member = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref());
    workspace_capture_matches(
        operation,
        pin,
        member.map_or("", |native| native.sandbox_uid.as_str()),
        project_captured_pod(recorded_operation, pod),
    )
}

// formal: no decision — Forward the original operation and physical Pod coordinates.
pub(in crate::store) fn project_captured_pod<'a>(
    operation: &'a str,
    pod: &'a layer3_adapter::RetainedRuntimePod,
) -> WorkspaceCapturedPod<'a> {
    WorkspaceCapturedPod {
        operation,
        runtime: WorkspaceRuntimePin {
            sandbox_id: &pod.sandbox_id,
            runtime_id: &pod.runtime_id,
            generation: pod.generation,
            boot_id: &pod.boot_id,
            home_identity: &pod.home_identity,
        },
        member_uid: &pod.member_uid,
        pod_uid: &pod.pod_uid,
        request_digest: &pod.request_sha256,
    }
}

// formal: blocked — Project the original binding and Home from the validated Pause receipt. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
fn paused_runtime(parent: &Sandbox, proof: RevivePauseProof) -> Option<RuntimeStop> {
    let binding = proof.stop_binding(parent)?;
    Some(RuntimeStop {
        sandbox: proof.runtime.sandbox_id.to_string(),
        runtime: RuntimeIdentity {
            runtime: binding.runtime_id.clone(),
            generation: proof.runtime.generation,
            boot: proof.runtime.boot_id.clone(),
            home: proof.runtime.home_identity.clone(),
        },
        physical: PhysicalStop::Pause(proof),
    })
}

// formal: blocked — Read the verified binding and project all original Runtime fields. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::recorded_pause_for_another_boot_cannot_settle_the_workspace
fn recorded_pause_runtime(proof: &RevivePauseProof) -> Option<WorkspaceRuntimePin<'_>> {
    let binding = proof.recorded_stop_binding()?;
    Some(WorkspaceRuntimePin {
        sandbox_id: proof.runtime.sandbox_id.as_str(),
        runtime_id: &binding.runtime_id,
        generation: proof.runtime.generation,
        boot_id: &proof.runtime.boot_id,
        home_identity: &proof.runtime.home_identity,
    })
}

// formal: no decision — Read the literal Runtime and status of the parent.
fn replacement_parent(parent: &Sandbox) -> WorkspaceSuccessor<'_> {
    WorkspaceSuccessor {
        status: parent.status,
        sandbox_id: parent.id.as_str(),
        binding: parent.runtime.as_ref().map(|binding| WorkspaceSuccessorBinding {
            runtime_id: &binding.runtime_id,
            generation: binding.provision_generation,
            boot_id: binding.boot_id.as_deref(),
        }),
        native_member: None,
        home_identity: None,
    }
}

// formal: blocked — Resolve the retained Home identity only on the workspace_replacement_match route. | Home and runtime aggregates | The rule checks the exact provider witness against the Active successor. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::recorded_replacement_for_another_boot_cannot_settle_the_workspace
fn recorded_replacement_matches(
    pinned: WorkspaceRuntimePin<'_>,
    parent: &Sandbox,
    captured: &layer3_adapter::RetainedRuntimePod,
    observed: &layer3_adapter::RetainedRuntimeReplacement,
) -> Result<bool, SandboxStoreError> {
    let home = parent.lifecycle.home.as_ref().and_then(|home| home.attachment());
    let mut successor = replacement_parent(parent);
    successor.native_member = home.as_ref().and_then(|home| {
        home.receipt.native_authority.as_ref().map(|native| native.sandbox_uid.as_str())
    });
    let predecessor = (captured.member_uid.as_str(), captured.pod_uid.as_str());
    let observed = WorkspaceReplacementObservation {
        member_uid: &observed.member_uid,
        provider_version: &observed.resource_version,
        pod_uid: &observed.pod_uid,
        generation: observed.generation,
        boot_id: &observed.boot_id,
        home_identity: &observed.home_identity,
    };
    match workspace_replacement_match(pinned, successor, predecessor, observed) {
        WorkspaceReplacementMatch::Refuse => Ok(false),
        WorkspaceReplacementMatch::Matched => Ok(true),
        WorkspaceReplacementMatch::ReadIdentity => {
            let home = home.as_ref().expect("the replacement requires an attached native Home");
            let home_identity = home.identity().map_err(corrupt)?;
            successor.home_identity = Some(&home_identity);
            Ok(matches!(
                workspace_replacement_match(pinned, successor, predecessor, observed),
                WorkspaceReplacementMatch::Matched,
            ))
        }
    }
}

// formal: blocked — Preserve the committed physical Pause on matching pinned creations. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
pub(in crate::store) async fn retain_pause(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
    proof: RevivePauseProof,
) -> Result<(), LifecycleError> {
    let stop =
        paused_runtime(parent, proof).ok_or(LifecycleError::Domain(SandboxStoreError::Conflict))?;
    retain_stop(store, session, parent, stop).await
}

// formal: blocked — Read every pinned Workspace before deciding whether fresh Runtime loss evidence is needed. | MongoDB cursor and BSON replay | workspace_replay_step selects the single decode and workspace_needs_loss checks the entire scan. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
pub(in crate::store) async fn needs_runtime_loss_evidence(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
    replay: Option<(
        &ActiveOpLease,
        &layer3_adapter::RuntimeTransitionPermit,
        Option<&bson::Bson>,
    )>,
) -> Result<bool, LifecycleError> {
    let conflict = || LifecycleError::Domain(SandboxStoreError::Conflict);
    let binding = parent.retained_runtime_binding().ok_or_else(conflict)?;
    let home = parent.retained_home_recovery().ok_or_else(conflict)?;
    let pinned = WorkspaceRuntimePin {
        sandbox_id: parent.id.as_str(),
        runtime_id: &binding.runtime_id,
        generation: binding.provision_generation.ok_or_else(conflict)?,
        boot_id: binding.boot_id.as_deref().ok_or_else(conflict)?,
        home_identity: &home.home_identity,
    };
    let mut expected_stop = None;
    let mut stops = Vec::new();
    let mut rows = store
        .workspaces
        .find(pinned_initializations(parent, pinned)?)
        .projection(pinned_initialization_projection())
        .session(&mut *session)
        .await
        .map_err(LifecycleError::Driver)?;
    while let Some(row) = rows
        .next(&mut *session)
        .await
        .transpose()
        .map_err(LifecycleError::Driver)?
    {
        check_pinned_initialization(&row, parent, pinned).map_err(LifecycleError::Domain)?;
        let recorded_pause = pinned_pause_is_recorded(&row, pinned);
        let replay = replay.and_then(|(lease, permit, raw)| raw.map(|raw| (lease, permit, raw)));
        let recorded_runtime_loss = loop {
            let cached = expected_stop.as_ref().map(Option::is_some);
            match workspace_replay_step(recorded_pause, replay.is_some(), cached) {
                WorkspaceReplayStep::CoveredByPause | WorkspaceReplayStep::Missing => break false,
                WorkspaceReplayStep::Decode => {
                    let (lease, permit, raw) = replay.expect("decoding requires a reserved receipt");
                    expected_stop = Some(decode_reserved_runtime_stop(parent, lease, permit, raw)?);
                }
                WorkspaceReplayStep::CheckLoss => {
                    let (captured, physical) = expected_stop.as_ref().and_then(Option::as_ref)
                        .expect("checking requires the decoded stop");
                    break pinned_runtime_loss_matches(&row, parent, pinned, captured, physical)
                        .map_err(LifecycleError::Domain)?;
                }
            }
        };
        stops.push(WorkspacePinnedStop {
            recorded_pause,
            recorded_runtime_loss,
        });
    }
    Ok(workspace_needs_loss(&stops))
}

// formal: blocked — Read every unresolved pin against the same retained Runtime and require one common captured Pod. | MongoDB cursor and BSON | The complete set reaches workspace_pinned_capture after checking every selected row. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
pub(in crate::store) async fn runtime_loss_predecessor_pod(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
) -> Result<Option<layer3_adapter::RetainedRuntimePod>, LifecycleError> {
    let conflict = || LifecycleError::Domain(SandboxStoreError::Conflict);
    let binding = parent.retained_runtime_binding().ok_or_else(conflict)?;
    let home = parent.retained_home_recovery().ok_or_else(conflict)?;
    let pinned = WorkspaceRuntimePin {
        sandbox_id: parent.id.as_str(),
        runtime_id: &binding.runtime_id,
        generation: binding.provision_generation.ok_or_else(conflict)?,
        boot_id: binding.boot_id.as_deref().ok_or_else(conflict)?,
        home_identity: &home.home_identity,
    };
    let mut claims = Vec::new();
    let mut rows = store
        .workspaces
        .find(pinned_initializations(parent, pinned)?)
        .projection(pinned_initialization_projection())
        .session(&mut *session)
        .await
        .map_err(LifecycleError::Driver)?;
    while let Some(row) = rows
        .next(&mut *session)
        .await
        .transpose()
        .map_err(LifecycleError::Driver)?
    {
        check_pinned_initialization(&row, parent, pinned).map_err(LifecycleError::Domain)?;
        let recorded_pause = pinned_pause_is_recorded(&row, pinned);
        let capture = if recorded_pause {
            Ok(None)
        } else {
            read_pinned_capture(&row, pinned, parent)
        };
        claims.push((recorded_pause, capture));
    }
    let pins: Vec<_> = claims
        .iter()
        .map(|(recorded_pause, capture)| WorkspacePinnedCapture {
            recorded_pause: *recorded_pause,
            capture: capture.as_ref().ok().and_then(Option::as_ref).map(|pod| {
                (
                    pod.member_uid.as_str(),
                    pod.pod_uid.as_str(),
                    pod.request_sha256.as_str(),
                )
            }),
        })
        .collect();
    let selection = workspace_pinned_capture(&pins);
    match selection {
        WorkspacePredecessorCapture::Absent => Ok(None),
        WorkspacePredecessorCapture::Conflict => Err(conflict()),
        WorkspacePredecessorCapture::Use(index) => claims
            .into_iter()
            .nth(index)
            .ok_or_else(conflict)?
            .1
            .map_err(LifecycleError::Domain),
        WorkspacePredecessorCapture::Unconfirmed(index) => {
            claims
                .into_iter()
                .nth(index)
                .ok_or_else(conflict)?
                .1
                .map_err(LifecycleError::Domain)?;
            Err(LifecycleError::Domain(SandboxStoreError::Unavailable(
                "Workspace predecessor Pod is unconfirmed".into(),
            )))
        }
    }
}

// formal: blocked — Read one exact capture without mistaking a malformed pin for an absent capture. | BSON | Pass the persisted operation and previously selected Runtime into the capture qualification. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn read_pinned_capture(
    row: &Document,
    pinned: WorkspaceRuntimePin<'_>,
    parent: &Sandbox,
) -> Result<Option<layer3_adapter::RetainedRuntimePod>, SandboxStoreError> {
    let operation = row
        .get_document(EFFECT_TARGET)
        .ok()
        .and_then(|target| target.get_str("operation").ok())
        .ok_or(SandboxStoreError::Conflict)?;
    read_captured_pod(row, operation, pinned, parent)
}

impl MongoSandboxStore {
    // formal: blocked — Capture all matching Workspace pins in one read-only transaction before provider observation. | MongoDB transaction | Forward the original parent and every selected pin before aborting the read-only transaction. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
    pub(crate) async fn observe_workspace_predecessor_pod(
        &self,
        parent: &Sandbox,
    ) -> Result<Option<layer3_adapter::RetainedRuntimePod>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let captured = runtime_loss_predecessor_pod(self, &mut session, parent).await;
        let _ = session.abort_guarded().await;
        captured.map_err(|error| match error {
            LifecycleError::Domain(error) => error,
            LifecycleError::Driver(error) => unavailable(error),
        })
    }
}

// formal: blocked — Store the qualified stopped predecessor before reserving the Resume permit. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
pub(in crate::store) async fn retain_runtime_loss(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    predecessor: &layer3_adapter::RetainedStartupPolicyPredecessor,
    permit: &layer3_adapter::RuntimeTransitionPermit,
    captured: &layer3_adapter::RetainedRuntimePod,
) -> Result<(), LifecycleError> {
    let stop = runtime_loss_stop(parent, lease, predecessor, permit, captured)?;
    if runtime_loss_predecessor_pod(store, session, parent)
        .await?
        .as_ref()
        != Some(captured)
    {
        return Err(LifecycleError::Domain(SandboxStoreError::Conflict));
    }
    retain_stop(store, session, parent, stop).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReservedRuntimeStop {
    predecessor: layer3_adapter::RetainedStartupPolicyPredecessor,
    pod: layer3_adapter::RetainedRuntimePod,
}

// formal: blocked — Decode the exact single reserved Runtime stop and preserve the actual permit and predecessor. | BSON | Supply the literal stored receipt to the qualified physical-stop check. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn decode_reserved_runtime_stop(
    parent: &Sandbox,
    lease: &ActiveOpLease,
    permit: &layer3_adapter::RuntimeTransitionPermit,
    raw: &bson::Bson,
) -> Result<Option<(layer3_adapter::RetainedRuntimePod, Document)>, LifecycleError> {
    let Some(raw) = raw.as_document() else {
        return Ok(None);
    };
    let Ok(stopped) = bson::deserialize_from_document::<ReservedRuntimeStop>(raw.clone()) else {
        return Ok(None);
    };
    let expected = doc! {
        "predecessor": bson::serialize_to_bson(&stopped.predecessor).map_err(|error| LifecycleError::Domain(corrupt(error)))?,
        "pod": bson::serialize_to_bson(&stopped.pod).map_err(|error| LifecycleError::Domain(corrupt(error)))?,
    };
    if raw != &expected {
        return Ok(None);
    }
    let stop = runtime_loss_stop(parent, lease, &stopped.predecessor, permit, &stopped.pod)?;
    let encoded = bson::serialize_to_document(&stop)
        .map_err(|error| LifecycleError::Domain(corrupt(error)))?;
    Ok(Some((stopped.pod, encoded)))
}

// formal: blocked — Bind the stopped provider and Pod to the admitting Revive and retained Runtime. | Store aggregates | Supply the actual predecessor, member and permit to the original qualification before constructing stop evidence. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn runtime_loss_stop(
    parent: &Sandbox,
    lease: &ActiveOpLease,
    predecessor: &layer3_adapter::RetainedStartupPolicyPredecessor,
    permit: &layer3_adapter::RuntimeTransitionPermit,
    captured: &layer3_adapter::RetainedRuntimePod,
) -> Result<RuntimeStop, LifecycleError> {
    let conflict = || LifecycleError::Domain(SandboxStoreError::Conflict);
    let binding = parent.retained_runtime_binding().ok_or_else(conflict)?;
    let home = parent.retained_home_recovery().ok_or_else(conflict)?;
    let retained_member = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .ok_or_else(conflict)?;
    let boot = binding.boot_id.as_deref().unwrap_or_default();
    if !workspace_runtime_loss_source(
        parent.is_runtime_loss_revive(lease),
        WorkspaceRuntimeLossSource {
            binding_generation: binding.provision_generation,
            binding_image: &binding.runtime_version,
            home_identity: &home.home_identity,
            boot_id: boot,
            stopped_image: &predecessor.image,
            permit_member: &permit.controller_uid,
        },
        WorkspacePredecessorIdentity {
            member_uid: &predecessor.uid,
            generation: predecessor.generation,
            home_identity: &predecessor.home_identity,
            request_sha256: &predecessor.request_sha256,
        },
        WorkspacePredecessorIdentity {
            member_uid: &captured.member_uid,
            generation: captured.generation,
            home_identity: &captured.home_identity,
            request_sha256: &captured.request_sha256,
        },
        &retained_member.sandbox_uid,
        &predecessor.resource_version,
        &permit.resource_version,
    ) {
        return Err(conflict());
    }
    Ok(RuntimeStop {
        sandbox: parent.id.to_string(),
        runtime: RuntimeIdentity {
            runtime: binding.runtime_id.clone(),
            generation: predecessor.generation,
            boot: boot.to_owned(),
            home: predecessor.home_identity.clone(),
        },
        physical: PhysicalStop::RuntimeLoss {
            revive_operation: lease.op_id.clone(),
            revive_originating_fence: lease.originating_fence(),
            resume: permit.clone(),
            predecessor: predecessor.clone(),
            captured: captured.clone(),
        },
    })
}

// formal: blocked — Render the same exact pinned-Workspace selector for Resume admission and the stop write. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn pinned_initializations(
    parent: &Sandbox,
    predecessor: WorkspaceRuntimePin<'_>,
) -> Result<Document, LifecycleError> {
    let generation = signed(predecessor.generation, "stopped Runtime generation")
        .map_err(|error| LifecycleError::Domain(SandboxStoreError::Corrupt(error)))?;
    Ok(doc! {
        "sandbox_id": predecessor.sandbox_id,
        "status": "preparing",
        "$expr": {"$and": [
            {"$eq": ["$sandbox_id", {"$literal": predecessor.sandbox_id}]},
            {"$eq": ["$record.sandbox_id", "$sandbox_id"]},
            {"$eq": ["$owner", {"$literal": parent.owner.as_str()}]},
            {"$eq": ["$record.owner", "$owner"]},
            {"$eq": ["$status", "preparing"]},
            {"$eq": ["$op_lease.op_kind", "create_workspace"]},
            {"$eq": ["$workspace_effect_target.operation", "$op_lease.op_id"]},
            {"$eq": ["$workspace_effect_target.runtime", {"$literal": predecessor.runtime_id}]},
            {"$eq": ["$workspace_effect_target.generation", generation]},
            {"$eq": ["$workspace_effect_target.boot", {"$literal": predecessor.boot_id}]},
            {"$eq": ["$workspace_effect_target.home", {"$literal": predecessor.home_identity}]},
            {"$in": [{"$type": "$workspace_operation_claim.originating_fence"}, ["int", "long"]]},
        ]},
    })
}

// formal: no decision — Read the same explicit columns in every pinned Workspace scan.
fn pinned_initialization_projection() -> Document {
    doc! {
        "_id": 1, "sandbox_id": 1, "record.sandbox_id": 1,
        "owner": 1, "record.owner": 1, "status": 1,
        "op_lease.op_kind": 1, "op_lease.op_id": 1,
        "workspace_operation_claim.originating_fence": 1,
        (EFFECT_TARGET): 1, (STOP): 1, (WORKSPACE_PREDECESSOR_POD): 1,
    }
}

// formal: blocked — Decode each selected Workspace and bind it to the exact predecessor target. | BSON | Pass actual scalar values to the Workspace pin rule. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn check_pinned_initialization(
    row: &Document,
    parent: &Sandbox,
    predecessor: WorkspaceRuntimePin<'_>,
) -> Result<(), SandboxStoreError> {
    let record = row.get_document("record").map_err(corrupt)?;
    let lease = row.get_document("op_lease").map_err(corrupt)?;
    let target: EffectTarget = bson::deserialize_from_document(
        row.get_document(EFFECT_TARGET).map_err(corrupt)?.clone(),
    ).map_err(corrupt)?;
    let sandbox = row.get_str("sandbox_id").map_err(corrupt)?;
    let origin = row.get_document("workspace_operation_claim").map_err(corrupt)?;
    let candidate = WorkspacePinCandidate {
        sandbox,
        record_sandbox: record.get_str("sandbox_id").map_err(corrupt)?,
        owner: row.get_str("owner").map_err(corrupt)?,
        record_owner: record.get_str("owner").map_err(corrupt)?,
        status: row.get_str("status").map_err(corrupt)?,
        kind: lease.get_str("op_kind").map_err(corrupt)?,
        operation: lease.get_str("op_id").map_err(corrupt)?,
        target_operation: &target.operation,
        has_originating_fence: matches!(origin.get("originating_fence"), Some(bson::Bson::Int32(_) | bson::Bson::Int64(_))),
        runtime: target.runtime.borrow(sandbox),
    };
    workspace_pin_candidate(candidate, predecessor, parent.owner.as_str())
        .then_some(())
        .ok_or(SandboxStoreError::Conflict)
}

// formal: blocked — Match the recorded physical Pause and the envelope to this exact Workspace pin. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn pinned_pause_is_recorded(row: &Document, pinned: WorkspaceRuntimePin<'_>) -> bool {
    let Some(proof) = row
        .get_document(STOP)
        .ok()
        .and_then(|stored| bson::deserialize_from_document::<StoredStop>(stored.clone()).ok())
    else {
        return false;
    };
    let physical = match &proof.stop.physical {
        PhysicalStop::Pause(pause) => recorded_pause_runtime(pause),
        PhysicalStop::Replacement { .. } | PhysicalStop::RuntimeLoss { .. } => None,
    };
    workspace_recorded_pause(
        workspace_row_stop_claim(row),
        WorkspaceStopClaim {
            workspace: &proof.workspace,
            owner: &proof.owner,
            originating_fence: proof.originating_fence,
        },
        row.get_document(EFFECT_TARGET).ok() == Some(&proof.target),
        pinned,
        proof.stop.runtime.borrow(&proof.stop.sandbox),
        physical,
    )
}

// formal: blocked — Read one complete Workspace, owner and originating fence from the stored row. | BSON | Preserve absent and ill-typed values before claim comparison. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn workspace_row_stop_claim(row: &Document) -> Option<WorkspaceStopClaim<'_>> {
    let origin = row
        .get_document("workspace_operation_claim")
        .ok()
        .and_then(|claim| match claim.get("originating_fence")? {
            bson::Bson::Int32(fence) => u64::try_from(*fence).ok(),
            bson::Bson::Int64(fence) => u64::try_from(*fence).ok(),
            _ => None,
        });
    row.get_str("_id")
        .ok()
        .zip(row.get_str("owner").ok())
        .zip(origin)
        .map(|((workspace, owner), originating_fence)| WorkspaceStopClaim {
            workspace,
            owner,
            originating_fence,
        })
}

// formal: blocked — Match the Workspace's original capture and the exact previously staged runtime-loss evidence. | BSON | Supply the actual claim, literal Runtime target and persisted proof. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
fn pinned_runtime_loss_matches(
    row: &Document,
    parent: &Sandbox,
    pinned: WorkspaceRuntimePin<'_>,
    captured: &layer3_adapter::RetainedRuntimePod,
    physical: &Document,
) -> Result<bool, SandboxStoreError> {
    let Ok(receipt) = row.get_document(STOP) else {
        return Ok(false);
    };
    let Ok(proof) = bson::deserialize_from_document::<StoredStop>(receipt.clone()) else {
        return Ok(false);
    };
    let target = row.get_document(EFFECT_TARGET).map_err(corrupt)?;
    let operation = target.get_str("operation").map_err(corrupt)?;
    let stored = read_captured_pod(row, operation, pinned, parent)?;
    Ok(workspace_recorded_runtime_loss(
        workspace_row_stop_claim(row),
        WorkspaceStopClaim {
            workspace: &proof.workspace,
            owner: &proof.owner,
            originating_fence: proof.originating_fence,
        },
        target == &proof.target,
        receipt.get_document("stop").ok() == Some(physical),
        project_captured_pod(operation, captured),
        stored.as_ref().map(|pod| project_captured_pod(operation, pod)),
    ))
}

// formal: blocked — Copy the matched Workspace, owner and pin beside the qualified physical stop. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
async fn retain_stop(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
    stop: RuntimeStop,
) -> Result<(), LifecycleError> {
    let encoded =
        bson::serialize_to_bson(&stop).map_err(|error| LifecycleError::Domain(corrupt(error)))?;
    let pin = stop.runtime.borrow(&stop.sandbox);
    let filter = pinned_initializations(parent, pin)?;
    let mut rows = store
        .workspaces
        .find(filter.clone())
        .projection(pinned_initialization_projection())
        .session(&mut *session)
        .await
        .map_err(LifecycleError::Driver)?;
    while let Some(row) = rows
        .next(&mut *session)
        .await
        .transpose()
        .map_err(LifecycleError::Driver)?
    {
        check_pinned_initialization(&row, parent, pin).map_err(LifecycleError::Domain)?;
        if pinned_pause_is_recorded(&row, pin) {
            continue;
        }
        let id = row
            .get_str("_id")
            .map_err(|error| LifecycleError::Domain(corrupt(error)))?;
        let updated = store
            .workspaces
            .update_one(
                doc! {"$and": [filter.clone(), doc! {"_id": id}]},
                vec![doc! {"$set": {(STOP): {
                "workspace": "$_id",
                "owner": "$owner",
                "target": "$workspace_effect_target",
                "originating_fence": "$workspace_operation_claim.originating_fence",
                "stop": {"$literal": encoded.clone()},
                }}}],
            )
            .session(&mut *session)
            .await
            .map_err(LifecycleError::Driver)?;
        if updated.matched_count != 1 {
            return Err(LifecycleError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}

// formal: blocked — Use the original Workspace's ordinary and numbered custody for the read and terminal write. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
fn claimed_effect(
    claimed: &Workspace,
    lease: &ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let signed = |value, field| signed(value, field).map_err(SandboxStoreError::Corrupt);
    let phase = bson::serialize_to_bson(&lease.phase).map_err(corrupt)?;
    lifecycle_admission_filter(
        claimed.id.as_str(),
        Some(lease.op_fence),
        "preparing",
        doc! {"$and": [workspace_claim(claimed)?, {
            "revision": signed(claimed.revision, "Workspace claim revision")?,
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": "create_workspace",
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": phase,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "workspace_operation_claim.originating_fence": signed(lease.originating_fence(), "Workspace originating fence")?,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "$expr": live_workspace_operation_claim(),
        }]},
    )
    .map_err(|error| match guard_error(error) {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
    })
}

// formal: blocked — Read the ordinary and numbered claim fields from the exact selected Workspace row. | BSON | Only documents with decoded scalar claim fields reach the displacement rule. The Mongo filter independently checks server-clock liveness. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
fn check_displacement_claim(
    row: &Document,
    claimed: &Workspace,
    lease: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    let ordinary = claimed.work.lease.as_ref().ok_or(SandboxStoreError::Conflict)?;
    let phase = match lease.phase {
        OpExecPhase::Executing => "executing",
        OpExecPhase::FencingRollback => "fencing_rollback",
    };
    let expected = WorkspaceDisplacementClaim {
        stored_claim: WorkspaceStopClaim {
            workspace: claimed.id.as_str(),
            owner: claimed.owner.as_str(),
            originating_fence: lease.originating_fence(),
        },
        owner_member: &lease.owner_member,
        ordinary_holder: &ordinary.holder,
        ordinary_fence: ordinary.fence,
        operation: &lease.op_id,
        phase,
        fence: lease.op_fence,
        deadline: lease.deadline_at_ms,
        revision: claimed.revision,
    };
    let observed = (|| {
        let raw_lease = row.get_document("op_lease").ok()?;
        let ordinary = row
            .get_document("record").ok()?
            .get_document("work").ok()?
            .get_document("lease").ok()?;
        let integer = |document: &Document, field: &str| {
            document.get_i64(field).ok().or_else(|| document.get_i32(field).ok().map(i64::from))
        };
        Some(WorkspaceDisplacementClaim {
            stored_claim: workspace_row_stop_claim(row)?,
            owner_member: raw_lease.get_str("owner_member").ok()?,
            ordinary_holder: ordinary.get_str("holder").ok()?,
            ordinary_fence: u64::try_from(integer(ordinary, "fence")?).ok()?,
            operation: raw_lease.get_str("op_id").ok()?,
            phase: raw_lease.get_str("phase").ok()?,
            fence: u64::try_from(integer(raw_lease, "op_fence")?).ok()?,
            deadline: integer(raw_lease, "deadline_at_ms")?,
            revision: u64::try_from(integer(row, "revision")?).ok()?,
        })
    })();
    workspace_displacement_claim(
        expected,
        observed,
        row.contains_key("channel_reuse_cleanup_execution"),
        row.contains_key("owned_workspace_cleanup_admission_v1"),
    ).then_some(()).ok_or(SandboxStoreError::Conflict)
}

// formal: no decision — Preserve the driver diagnostic for the caller's retry path.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: no decision — Keep the failed BSON operation in the corruption diagnostic.
fn corrupt(error: impl ToString) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

// formal: blocked — Decode the claimed target and stop, apply workspace_observation and workspace_physical_action, then decide displacement. | MongoDB BSON and parent binding | A missing native member on Runtime loss returns Conflict before a malformed Pod can return Corrupt. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
fn observe(
    row: &Document,
    workspace: &Workspace,
    lease: &ActiveOpLease,
    parent: &Sandbox,
) -> Result<WorkspaceDisplacement, SandboxStoreError> {
    let claim_parent = (workspace.sandbox_id.as_str(), workspace.owner.as_str());
    let actual_parent = (parent.id.as_str(), parent.owner.as_str());
    let target_state = if row.contains_key(EFFECT_TARGET) { Some(None) } else { None };
    match workspace_observation(claim_parent, actual_parent, parent.status, target_state, &lease.op_id) {
        WorkspaceObservation::Conflict => return Err(SandboxStoreError::Conflict),
        WorkspaceObservation::Continue => return Ok(WorkspaceDisplacement::Continue),
        WorkspaceObservation::Decode => {}
        WorkspaceObservation::CheckStop => unreachable!("the target has not been decoded"),
    }
    let raw = row.get_document(EFFECT_TARGET).map_err(corrupt)?;
    let target: EffectTarget = bson::deserialize_from_document(raw.clone()).map_err(corrupt)?;
    if !matches!(
        workspace_observation(claim_parent, actual_parent, parent.status, Some(Some(&target.operation)), &lease.op_id),
        WorkspaceObservation::CheckStop,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let current =
        match crate::store::workspace_admission::commit::effect_runtime_target(lease, parent) {
            Ok(current) => {
                Some(bson::deserialize_from_document::<EffectTarget>(current).map_err(corrupt)?)
            }
            Err(SandboxStoreError::SandboxNotReady) => None,
            Err(error) => return Err(error),
        };
    let stopped = row
        .get(STOP)
        .map(|stored| {
            let stored = stored
                .as_document()
                .ok_or_else(|| corrupt("Workspace Runtime stop is not a document"))?;
            let proof: StoredStop =
                bson::deserialize_from_document(stored.clone()).map_err(corrupt)?;
            let pinned = target.runtime.borrow(workspace.sandbox_id.as_str());
            if !workspace_stop_claim_matches(
                Some(WorkspaceStopClaim {
                    workspace: workspace.id.as_str(),
                    owner: workspace.owner.as_str(),
                    originating_fence: lease.originating_fence(),
                }),
                WorkspaceStopClaim {
                    workspace: &proof.workspace,
                    owner: &proof.owner,
                    originating_fence: proof.originating_fence,
                },
                raw == &proof.target,
            ) {
                return Err(SandboxStoreError::Conflict);
            }
            let accepted = match &proof.stop.physical {
                PhysicalStop::Pause(pause) => workspace_physical_action(
                    pinned,
                    WorkspacePhysicalEvidence::Pause(recorded_pause_runtime(pause)),
                ),
                PhysicalStop::Replacement { captured, observed } => {
                    let actual = read_captured_pod(row, &target.operation, pinned, parent)?;
                    let captured_pod = project_captured_pod(&target.operation, captured);
                    let stored = actual.as_ref().map(|pod| project_captured_pod(&target.operation, pod));
                    let first = workspace_physical_action(
                        pinned,
                        WorkspacePhysicalEvidence::Replacement { captured: captured_pod, stored, verified: None },
                    );
                    if matches!(first, WorkspacePhysicalAction::CheckReplacement) {
                        let verified = recorded_replacement_matches(pinned, parent, captured, observed)?;
                        workspace_physical_action(
                            pinned,
                            WorkspacePhysicalEvidence::Replacement { captured: captured_pod, stored, verified: Some(verified) },
                        )
                    } else {
                        first
                    }
                }
                PhysicalStop::RuntimeLoss {
                    revive_operation,
                    revive_originating_fence,
                    resume,
                    predecessor,
                    captured,
                } => {
                    use cma_core_store::retained_provider_readback::{
                        check_provider_permit, permit_action, ExpectedProviderPermit,
                    };
                    let member = parent.lifecycle.home.as_ref()
                        .and_then(|home| home.receipt.as_ref())
                        .and_then(|receipt| receipt.native_authority.as_ref())
                        .ok_or(SandboxStoreError::Conflict)?;
                    let key = layer2_core::DeterministicKeyTree::new(
                        pinned.sandbox_id,
                        revive_operation.as_str(),
                        *revive_originating_fence,
                    ).supervisor_operation_key("revive.resume");
                    let actual = read_captured_pod(row, &target.operation, pinned, parent)?;
                    let stored = actual.as_ref().map(|pod| project_captured_pod(&target.operation, pod));
                    let evidence = |permit| WorkspacePhysicalEvidence::Loss {
                        captured: project_captured_pod(&target.operation, captured),
                        stored,
                        revive_operation,
                        originating_fence: *revive_originating_fence,
                        member: Some(&member.sandbox_uid),
                        predecessor: WorkspacePredecessorIdentity {
                            member_uid: &predecessor.uid,
                            generation: predecessor.generation,
                            home_identity: &predecessor.home_identity,
                            request_sha256: &predecessor.request_sha256,
                        },
                        stopped_version: &predecessor.resource_version,
                        permit_version: &resume.resource_version,
                        permit,
                    };
                    let first = workspace_physical_action(pinned, evidence(None));
                    if matches!(first, WorkspacePhysicalAction::CheckPermit) {
                        let checked = check_provider_permit(
                            resume,
                            &ExpectedProviderPermit {
                                operation_id: key.as_str(),
                                action: permit_action(layer3_adapter::RuntimeTransitionAction::Resume),
                                runtime_id: pinned.runtime_id,
                                generation: Some(pinned.generation),
                                controller_uid: &captured.member_uid,
                            },
                        );
                        workspace_physical_action(pinned, evidence(Some(checked.is_ok())))
                    } else {
                        first
                    }
                }
            };
            if !matches!(accepted, WorkspacePhysicalAction::Accept) {
                return Err(SandboxStoreError::Conflict);
            }
            Ok(proof.stop)
        })
        .transpose()?;
    Ok(workspace_displacement(
        Some(target.runtime.borrow(workspace.sandbox_id.as_str())),
        current
            .as_ref()
            .map(|current| current.runtime.borrow(parent.id.as_str())),
        stopped
            .as_ref()
            .map(|stop| stop.runtime.borrow(&stop.sandbox)),
    ))
}

// formal: blocked — Read the pinned target and ask the native provider for a replacement. | BSON, Home identity and asynchronous provider observation | workspace_replacement_probe selects the successor boot and workspace_replacement_match checks the returned witness. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
async fn observe_replacement(
    row: &Document,
    parent: &Sandbox,
    adapter: &dyn layer3_adapter::SandboxAdapter,
    deployment: &str,
) -> Result<Option<RuntimeStop>, SandboxStoreError> {
    let policy = adapter.retained_startup_policy();
    let mut successor = replacement_parent(parent);
    if !matches!(
        workspace_replacement_probe(policy.is_some(), successor, None),
        WorkspaceReplacementProbe::ReadTarget,
    ) {
        return Ok(None);
    }
    let policy = policy.expect("the replacement probe requires a native provider");
    let pin = row.get_document(EFFECT_TARGET).map_err(corrupt)?;
    let target: EffectTarget = bson::deserialize_from_document(pin.clone()).map_err(corrupt)?;
    let pinned = target.runtime.borrow(parent.id.as_str());
    let captured = read_captured_pod(row, &target.operation, pinned, parent)?;
    let home = parent.lifecycle.home.as_ref().and_then(|home| home.attachment());
    successor.native_member = home.as_ref().and_then(|home| {
        home.receipt.native_authority.as_ref().map(|native| native.sandbox_uid.as_str())
    });
    let evidence = Some((pinned, captured.is_some()));
    if !matches!(
        workspace_replacement_probe(true, successor, evidence),
        WorkspaceReplacementProbe::ReadIdentity,
    ) {
        return Ok(None);
    }
    let home = home.as_ref().expect("the replacement probe requires an attached native Home");
    let home_identity = home.identity().map_err(corrupt)?;
    successor.home_identity = Some(&home_identity);
    let WorkspaceReplacementProbe::Query(boot) = workspace_replacement_probe(true, successor, evidence) else {
        return Ok(None);
    };
    let binding = parent.runtime.as_ref().expect("the replacement query requires the successor binding");
    let captured = captured.expect("the replacement query requires the predecessor Pod");
    let request =
        crate::sandbox::runtime_attachment::retained_runtime_request(parent, binding, deployment)
            .map_err(corrupt)?;
    let observed = match policy
        .observe_retained_replacement(&request, &captured, boot)
        .await
    {
        Ok(observed) => observed,
        Err(error) => {
            tracing::debug!(sandbox_id = %parent.id, %error, "Retained replacement observation unavailable");
            return Ok(None);
        }
    };
    if !recorded_replacement_matches(
        target.runtime.borrow(parent.id.as_str()),
        parent,
        &captured,
        &observed,
    )? {
        return Ok(None);
    }
    Ok(Some(RuntimeStop {
        sandbox: parent.id.to_string(),
        runtime: target.runtime,
        physical: PhysicalStop::Replacement { captured, observed },
    }))
}

// formal: blocked — Recover a Workspace's older physical Pause from the exact committed same-Home Revive. | BSON and receipt serialization | The existing receiver readback supplies the committed replacement, and historical_pause_custody checks the exact Pause, original binding and Workspace pin. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::legacy_initialization_uses_the_pause_retained_by_revive
fn historical_pause_stop(
    row: &Document,
    parent_row: &Document,
    parent: &Sandbox,
) -> Result<Option<RuntimeStop>, SandboxStoreError> {
    use crate::store::agent_receiver_pause::committed_replacement;
    use crate::store::agent_stop_runtime::PAUSE_PROOF;
    use layer3_adapter::owner_protocol::ReceiverReplacement;

    let Some(revive) = parent.operation_lease() else {
        return Ok(None);
    };
    let Some((original, ReceiverReplacement::Revive(successor))) =
        committed_replacement(parent_row, parent, revive)
    else {
        return Ok(None);
    };
    let Some(pause) = parent_row.get_document(PAUSE_PROOF).ok() else {
        return Ok(None);
    };
    let pause: RevivePauseProof = bson::deserialize_from_document(pause.clone()).map_err(corrupt)?;
    let Some(previous) = parent_row.get_document("op_revive_predecessor_operation").ok() else {
        return Ok(None);
    };
    let previous: ActiveOpLease = bson::deserialize_from_document(previous.clone()).map_err(corrupt)?;
    let Some(paused) = recorded_pause_runtime(&pause) else {
        return Ok(None);
    };
    let target: EffectTarget = bson::deserialize_from_document(
        row.get_document(EFFECT_TARGET).map_err(corrupt)?.clone(),
    ).map_err(corrupt)?;
    if !pause.settles_historical_workspace(
        &previous,
        &original,
        target.runtime.borrow(parent.id.as_str()),
        paused,
        &successor.home_identity,
        revive,
    ) {
        return Ok(None);
    }
    Ok(Some(RuntimeStop {
        sandbox: parent.id.to_string(),
        runtime: target.runtime,
        physical: PhysicalStop::Pause(pause),
    }))
}

// formal: blocked — Read the claim and parent and publish the chosen stop under the transaction fence. | MongoDB reads, provider observation and publication | workspace_reconcile selects the next read and workspace_stop_action preserves current Pause priority over historical Pause and replacement. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
pub(in crate::store) async fn reconcile(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    at: &str,
    adapter: &dyn layer3_adapter::SandboxAdapter,
    deployment: &str,
) -> Result<WorkspaceDisplacement, SandboxStoreError> {
    WorkAuthority::current()?;
    let filter = claimed_effect(claimed, lease)?;
    let row = store
        .workspaces
        .find_one(filter.clone())
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::Conflict)?;
    check_displacement_claim(&row, claimed, lease)?;
    let pinned = row.contains_key(EFFECT_TARGET);
    if !matches!(workspace_reconcile(pinned, None), WorkspaceReconcile::ReadParent) {
        return Ok(WorkspaceDisplacement::Continue);
    }
    let parent_row = store
        .sandboxes
        .find_one(doc! {"_id": claimed.sandbox_id.as_str()})
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::Conflict)?;
    let parent = crate::store::sandboxes::read_sandbox(&parent_row)?;
    let disposition = observe(&row, claimed, lease, &parent)?;
    match workspace_reconcile(pinned, Some(disposition)) {
        WorkspaceReconcile::ReadParent => unreachable!("the parent has been observed"),
        WorkspaceReconcile::Continue => Ok(disposition),
        WorkspaceReconcile::PublishStored => {
            publish(store, claimed, lease, filter, at, None).await?;
            Ok(disposition)
        }
        WorkspaceReconcile::ReadPause => {
            let current = RevivePauseProof::capture(&parent_row, &parent)
                .map(|proof| paused_runtime(&parent, proof));
            let mut action = workspace_stop_action(WorkspaceStopObservation::Current(current));
            let stopped = loop {
                action = match action {
                    WorkspaceStopAction::ReadHistorical => workspace_stop_action(
                        WorkspaceStopObservation::Historical(historical_pause_stop(&row, &parent_row, &parent)?),
                    ),
                    WorkspaceStopAction::ObserveReplacement => workspace_stop_action(
                        WorkspaceStopObservation::Replacement(observe_replacement(&row, &parent, adapter, deployment).await?),
                    ),
                    WorkspaceStopAction::Wait => return Ok(disposition),
                    WorkspaceStopAction::Publish(stopped) => break stopped,
                };
            };
            let proof = doc! {
                "workspace": claimed.id.as_str(),
                "owner": claimed.owner.as_str(),
                "target": row.get_document(EFFECT_TARGET).map_err(corrupt)?.clone(),
                "originating_fence": signed(lease.originating_fence(), "Workspace originating fence").map_err(SandboxStoreError::Corrupt)?,
                "stop": bson::serialize_to_bson(&stopped).map_err(corrupt)?,
            };
            publish(store, claimed, lease, filter, at, Some((&parent, proof))).await?;
            Ok(WorkspaceDisplacement::SettleInterrupted)
        }
    }
}

// formal: blocked — Commit the fenced Workspace and event and read back the exact interruption at the original commit time. | MongoDB session and BSON | cma_kit_mongo::guarded::read_after_unknown_commit anchors the receipt read. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::unknown_displacement_commit_reads_the_interruption_at_the_original_time
async fn publish(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    filter: Document,
    at: &str,
    fresh_stop: Option<(&Sandbox, Document)>,
) -> Result<(), SandboxStoreError> {
    #[cfg(test)]
    if let Ok(gate) = crate::store::WORKSPACE_PUBLICATION_GATE.try_with(Clone::clone) {
        gate.entered.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(15), gate.released.notified())
            .await
            .expect("displacement publication gate must be released");
    }
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut session).await.map_err(|error| {
        error
            .get_custom::<SandboxStoreError>()
            .cloned()
            .unwrap_or_else(|| unavailable(error))
    })?;
    let (workspace, receipt) =
        match stage(store, &mut session, claimed, lease, filter, at, fresh_stop).await {
            Ok(staged) => staged,
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(match error {
                    ApplyError::Domain(error) => error,
                    ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
                });
            }
        };
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Unknown(error) => {
            let row = cma_kit_mongo::guarded::read_after_unknown_commit(
                &store.client,
                &store.workspaces,
                session.operation_time(),
                interruption_filter(&workspace),
                std::time::Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
            )
            .await
            .map_err(unavailable)?;
            if interruption_matches(row.as_ref(), &workspace, &receipt)? {
                Ok(())
            } else {
                Err(unavailable(error))
            }
        }
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

fn interruption_filter(expected: &Workspace) -> Document {
    doc! {"_id": expected.id.as_str(), "status": "failed"}
}

#[cfg(test)]
pub(in crate::store) async fn read_interruption(
    store: &MongoSandboxStore,
    expected: &Workspace,
    receipt: &Document,
) -> Result<bool, SandboxStoreError> {
    let row = store
        .workspaces
        .find_one(interruption_filter(expected))
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .map_err(unavailable)?;
    interruption_matches(row.as_ref(), expected, receipt)
}

fn interruption_matches(
    row: Option<&Document>,
    expected: &Workspace,
    receipt: &Document,
) -> Result<bool, SandboxStoreError> {
    let Some(row) = row else {
        return Ok(false);
    };
    let current = crate::store::workspaces::read_workspace(row)?;
    Ok(interruption_readback(
        row.get_document(INTERRUPTED).ok() == Some(receipt),
        &current == expected,
    ))
}

// formal: blocked — Under the live Workspace claim, re-read the locked parent, the original pin and the exact physical stop. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::freshly_observed_replacement_settles_only_against_the_locked_parent
async fn stage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    filter: Document,
    at: &str,
    fresh_stop: Option<(&Sandbox, Document)>,
) -> Result<(Workspace, Document), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    lock_sandbox(store, claimed.sandbox_id.as_str(), session).await?;
    let parent = store
        .sandboxes
        .find_one(doc! {"_id": claimed.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let parent = crate::store::sandboxes::read_sandbox(&parent).map_err(ApplyError::Domain)?;
    let mut row = store
        .workspaces
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    check_displacement_claim(&row, claimed, lease).map_err(ApplyError::Domain)?;
    let persisted_stop = row.get(STOP).cloned();
    let observed_parent = fresh_stop
        .as_ref()
        .map(|(observed, _)| WorkspaceObservedParent {
            revision: observed.revision,
            same_runtime: parent.runtime == observed.runtime,
            same_home: parent.lifecycle.home == observed.lifecycle.home,
            same_status: parent.status == observed.status,
        });
    match (
        workspace_stop_source(parent.revision, persisted_stop.is_some(), observed_parent),
        fresh_stop,
    ) {
        (WorkspaceStopSource::Recorded, _) => {}
        (WorkspaceStopSource::Observed, Some((_, proof))) => {
            row.insert(STOP, proof);
        }
        _ => return Err(conflict()),
    }
    let current = crate::store::workspaces::read_workspace(&row).map_err(ApplyError::Domain)?;
    let current_matches = crate::store::work_lease_update::workspace_matches(Some(&current), claimed);
    if workspace_interruption_write(current_matches, None) != WorkspaceInterruptionWrite::CheckStop {
        return Err(conflict());
    }
    let disposition = observe(&row, claimed, lease, &parent).map_err(ApplyError::Domain)?;
    if workspace_interruption_write(current_matches, Some(disposition)) != WorkspaceInterruptionWrite::Publish {
        return Err(conflict());
    }
    let stop = row
        .get_document(STOP)
        .map_err(|error| ApplyError::Domain(corrupt(error)))?;
    let original_lease = row
        .get_document("op_lease")
        .map_err(|error| ApplyError::Domain(corrupt(error)))?;
    let receipt = doc! {"stop": stop.clone(), "lease": original_lease.clone()};
    let failure = TypedFailure {
        class: FAILURE.into(),
        detail: "The Sandbox Runtime stopped during Workspace initialization".into(),
    };
    let mut failed = current;
    failed.work.reset_schedule(at.to_owned());
    failed.hydrate_operation_lease(None);
    failed.settle_prepare_recovery(&lease.op_id, Some(&failure));
    failed
        .transition(
            WorkspaceStatus::Failed,
            at.to_owned(),
            Some(failure.clone()),
        )
        .map_err(|error| ApplyError::Domain(corrupt(error)))?;
    let mut fields = crate::store::workspaces::workspace_replacement_fields(&failed)
        .map_err(ApplyError::Domain)?;
    fields.insert(INTERRUPTED, receipt.clone());
    let target = row
        .get_document(EFFECT_TARGET)
        .map_err(|error| ApplyError::Domain(corrupt(error)))?;
    let mut guarded_pin = doc! {(EFFECT_TARGET): target.clone()};
    guarded_pin.insert(
        STOP,
        persisted_stop.unwrap_or_else(|| doc! {"$exists": false}.into()),
    );
    let guard = doc! {"$and": [filter, guarded_pin]};
    let updated = store.workspaces.update_one(guard, doc! {
        "$set": fields,
        "$unset": {"op_lease": "", "workspace_operation_claim": "", (EFFECT_TARGET): "", (STOP): "", (WORKSPACE_PREDECESSOR_POD): ""},
    }).session(&mut *session).await.map_err(ApplyError::Driver)?;
    if updated.matched_count != 1 {
        return Err(conflict());
    }
    crate::store::sandbox_events::append_in_transaction(
        store,
        session,
        &claimed.sandbox_id,
        at.to_owned(),
        SandboxEventKind::WorkspaceFailed {
            workspace_id: claimed.id.clone(),
            failure,
        },
    )
    .await?;
    Ok((failed, receipt))
}
