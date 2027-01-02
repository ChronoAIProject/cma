use super::super::{model, workspace_proof, NativePreparedWorkspaceProof};
use super::*;
use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

fn prepared_record() -> Record {
    let plan = plan();
    ready(Record {
        payload: WarmSandbox::new(plan.warm.clone(), NOW.into()).unwrap(),
        plan,
        ownership: None,
    })
}

fn proof(record: &Record) -> NativePreparedWorkspaceProof {
    let (prepare, setup) = workspace_proof::requests(&record.payload).unwrap();
    let mut partial = record.payload.clone();
    partial.workspaces[0].setup_ready = false;
    let mut envelope = serde_json::json!({
        "contract_version": 1,
        "plan_sha256": model::digest(&record.payload.plan).unwrap(),
        "runtime": record.payload.runtime.as_ref().unwrap(),
        "home": record.payload.home.as_ref().unwrap(),
        "prepare": layer3_adapter::WorkspaceReceipt {
            operation_id: prepare.operation_id,
            request_sha256: prepare.request_sha256,
            workspace_id: prepare.workspace_id,
            name: prepare.name,
            path: "/home/cma/workspace".into(),
            resolved_commit: partial.workspaces[0].resolved_commit.clone().unwrap(),
            source_commit: None,
        },
        "setup": null,
    });
    let prepared: NativePreparedWorkspaceProof = serde_json::from_value(envelope.clone()).unwrap();
    prepared.validate(&partial).unwrap();
    envelope["setup"] = serde_json::to_value(layer3_adapter::SetupReceipt {
        operation_id: setup.operation_id,
        request_sha256: setup.request_sha256,
        workspace_id: setup.workspace_id,
        commands: vec![],
    })
    .unwrap();
    let completed: NativePreparedWorkspaceProof = serde_json::from_value(envelope).unwrap();
    completed.validate(&record.payload).unwrap();
    completed
}

#[test]
fn workspace_completion_envelope_is_optional_and_old_reader_compatible() {
    let record = prepared_record();
    let old = document(&record).unwrap();
    assert!(workspace_proof::read(&old, &record.payload)
        .unwrap()
        .is_none());
    let proof = proof(&record);
    let value = workspace_proof::document(&record, Some(&proof)).unwrap();
    let old_reader: Record = super::super::super::sandbox_mongo::read_record(&value).unwrap();
    assert_eq!(old_reader, record);
    assert_eq!(
        workspace_proof::read(&value, &record.payload).unwrap(),
        Some(proof)
    );
    // An old replace writer drops the optional field; it never synthesizes a receipt.
    assert!(
        workspace_proof::read(&document(&old_reader).unwrap(), &record.payload)
            .unwrap()
            .is_none()
    );
}

#[test]
fn workspace_completion_rejects_each_changed_receipt_and_contract_identity() {
    let record = prepared_record();
    let proof = proof(&record);
    for path in [
        "contract_version",
        "plan_sha256",
        "runtime.boot_id",
        "runtime.runtime_id",
        "runtime.runtime_version",
        "prepare.operation_id",
        "prepare.request_sha256",
        "prepare.workspace_id",
        "prepare.name",
        "prepare.path",
        "prepare.resolved_commit",
        "setup.operation_id",
        "setup.request_sha256",
        "setup.workspace_id",
    ] {
        let mut value = serde_json::to_value(&proof).unwrap();
        let parts: Vec<_> = path.split('.').collect();
        let mut field = &mut value;
        for part in parts {
            field = &mut field[part];
        }
        *field = if path == "contract_version" {
            serde_json::json!(2)
        } else {
            serde_json::json!("changed")
        };
        let changed: NativePreparedWorkspaceProof = serde_json::from_value(value).unwrap();
        assert!(changed.validate(&record.payload).is_err(), "{path}");
    }
    for case in 0..5 {
        let mut changed = record.payload.clone();
        match case {
            0 => changed.plan.execution.clone_depth += 1,
            1 => changed.plan.execution.command_timeout_seconds += 1,
            2 => {
                changed
                    .home
                    .as_mut()
                    .unwrap()
                    .receipt
                    .as_mut()
                    .unwrap()
                    .storage_generation = "different-pvc".into()
            }
            3 => changed.workspaces[0].resolved_commit = Some("b".repeat(40)),
            _ => changed.workspaces[0].setup_ready = false,
        }
        assert!(proof.validate(&changed).is_err(), "case {case}");
    }
}

pub(super) fn prepared_claim(parent: &Sandbox, holder: &str) -> ActiveOpLease {
    assert!(matches!(&parent.origin, SandboxOrigin::Lifecycle { .. }));
    ActiveOpLease::successor(
        None,
        format!("create:{}", parent.id),
        MajorOpKind::ClaimPreparedSandbox,
        holder.into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap()
}

fn owned(record: &mut Record) -> (Sandbox, Workspace) {
    let (sandbox_profile, workspace_profile) = actual_profiles(&record.plan);
    let mut parent = crate::store::agent_access_fixtures::sandbox("workspace-proof");
    parent.id = record.payload.id.clone();
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "workspace-proof-operation".into(),
    };
    parent.profile = sandbox_profile.clone();
    parent.runtime = record.payload.runtime.clone();
    parent.lifecycle.home = record.payload.home.clone();
    parent.status = SandboxStatus::Provisioning;
    let lease = prepared_claim(&parent, "proof-worker");
    parent.hydrate_operation_lease(Some(lease));
    parent.credential.delivered = true;
    record.payload.state = WarmSandboxState::Claimed;
    record.ownership = Some(super::super::model::Ownership {
        owner: parent.owner.clone(),
        operation_id: "workspace-proof-operation".into(),
        sandbox: sandbox_profile,
        workspace: workspace_profile.clone(),
        agent_content: record.plan.warm.workspaces[0].agents[0].content.clone(),
        agent: None,
    });
    let mut workspace = crate::store::agent_access_fixtures::workspace(&parent, "proof");
    workspace.id = record.payload.workspaces[0].id.clone();
    workspace.profile = workspace_profile;
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    workspace.name = "workspace".into();
    workspace.path = "/home/cma/workspace".into();
    workspace.status = WorkspaceStatus::Preparing;
    workspace.source = WorkspaceSource::Empty;
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace.work = WorkspaceWorkState::new(NOW.into());
    workspace.work.execution = Some(record.payload.plan.execution);
    workspace.work.next_fence = 2;
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: LATER.into(),
    });
    (parent, workspace)
}

#[test]
fn workspace_completion_requires_exact_owned_admission_and_parent() {
    let mut record = prepared_record();
    let proof = proof(&record);
    let (parent, workspace) = owned(&mut record);
    assert!(
        super::super::adoption::workspace_completion(&record, &proof, &parent, &workspace)
            .unwrap()
            .is_some()
    );
    for case in 0..17 {
        let (mut parent, mut workspace) = (parent.clone(), workspace.clone());
        match case {
            0 => parent.owner = SubjectId("another".into()),
            1 => {
                parent.origin = SandboxOrigin::Lifecycle {
                    operation_id: "another".into(),
                }
            }
            2 => parent.runtime.as_mut().unwrap().boot_id = Some("c".repeat(32)),
            3 => {
                parent
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .receipt
                    .as_mut()
                    .unwrap()
                    .storage_generation = "replacement-pvc".into()
            }
            4 => parent.credential.delivered = false,
            5 => parent.status = SandboxStatus::Retiring,
            6 => workspace.owner = SubjectId("another".into()),
            7 => workspace.origin = WorkspaceOrigin::Manual,
            8 => workspace.id = layer2_core::WorkspaceId("another".into()),
            9 => workspace.name = "another".into(),
            10 => workspace.path = "/home/cma/another".into(),
            11 => workspace.profile.revision += 1,
            12 => workspace.work.execution.as_mut().unwrap().clone_depth += 1,
            13 => workspace.work.lease = None,
            14 => {
                let mut lease = parent.operation_lease().unwrap().clone();
                lease.phase = OpExecPhase::FencingRollback;
                parent.hydrate_operation_lease(Some(lease));
            }
            15 => workspace.resolved_commit = Some("b".repeat(40)),
            _ => parent.hydrate_operation_lease(None),
        }
        assert!(
            super::super::adoption::workspace_completion(&record, &proof, &parent, &workspace)
                .unwrap()
                .is_none(),
            "case {case}"
        );
    }
}

#[test]
fn workspace_completion_reads_every_origin_and_source() {
    let mut record = prepared_record();
    let proof = proof(&record);
    let (parent, workspace) = owned(&mut record);
    let completes = |parent: &Sandbox, workspace: &Workspace| {
        super::super::adoption::workspace_completion(&record, &proof, parent, workspace)
            .unwrap()
            .is_some()
    };
    for (origin, expected) in [
        (WorkspaceOrigin::SandboxProfile { index: 0 }, true),
        (WorkspaceOrigin::SandboxProfile { index: 1 }, false),
        (WorkspaceOrigin::Manual, false),
        (
            WorkspaceOrigin::Trigger {
                launch_id: "launch".into(),
            },
            false,
        ),
        (
            WorkspaceOrigin::Lifecycle {
                operation_id: "workspace-proof-operation".into(),
            },
            false,
        ),
    ] {
        let mut workspace = workspace.clone();
        workspace.origin = origin;
        assert_eq!(
            completes(&parent, &workspace),
            expected,
            "{:?}",
            workspace.origin
        );
    }
    let url = || "https://github.com/fixture-owner/fixture-repository".to_owned();
    for (source, expected) in [
        (WorkspaceSource::Empty, true),
        (
            WorkspaceSource::RepositorySnapshot {
                url: url(),
                reference: None,
                source_commit: None,
            },
            false,
        ),
        (
            WorkspaceSource::PublicRepositorySnapshot {
                url: url(),
                commit: "b".repeat(40),
                source_commit: None,
            },
            false,
        ),
        (
            WorkspaceSource::GitRepository {
                url: url(),
                reference: None,
            },
            false,
        ),
    ] {
        let mut workspace = workspace.clone();
        workspace.source = source;
        assert_eq!(
            completes(&parent, &workspace),
            expected,
            "{:?}",
            workspace.source
        );
    }
    for origin in [
        SandboxOrigin::Manual,
        SandboxOrigin::Trigger {
            launch_id: "workspace-proof-operation".into(),
        },
    ] {
        let mut parent = parent.clone();
        parent.origin = origin;
        assert!(!completes(&parent, &workspace), "{:?}", parent.origin);
    }
    // The Create of another Sandbox with an ID of the same length, in the right kind and phase.
    let own = format!("create:{}", parent.id);
    let mut other = parent.id.to_string();
    let last = if other.ends_with('a') { 'b' } else { 'a' };
    other.pop();
    other.push(last);
    for (operation, expected) in [
        (own.clone(), true),
        (format!("create:{other}"), false),
        (format!("delete:{}", parent.id), false),
        (parent.id.to_string(), false),
        (format!("{own}-"), false),
    ] {
        let mut parent = parent.clone();
        let mut lease = parent.operation_lease().unwrap().clone();
        lease.op_id.clone_from(&operation);
        parent.hydrate_operation_lease(Some(lease));
        assert_eq!(completes(&parent, &workspace), expected, "{operation}");
    }
}

async fn publish_after_health(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
) -> (Record, NativePreparedWorkspaceProof) {
    store
        .reconcile_native_prepared_target(Some(plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(store).await;
    let completion = proof(&record);
    let mut value = workspace_proof::document(&record, Some(&completion)).unwrap();
    value.insert("lease_until", NOW);
    value.insert("check_after", NOW);
    store
        .native_prepared
        .replace_one(doc! {"_id":record.payload.id.as_str()}, value)
        .await
        .unwrap();
    let claim = store
        .claim_native_prepared_work(NOW, &lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert!(claim.workspace_proof.is_some());
    store
        .finish_native_prepared_work(&claim, claim.record.clone(), NOW, LATER)
        .await
        .unwrap();
    (record, completion)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn workspace_completion_survives_production_prepared_admission_after_health() {
    let (client, name, store) = database().await;
    let plan = plan();
    let (record, completion) = publish_after_health(&store, &plan).await;
    open_ready_fixture::install_admission_routing(&store);
    let request = admission(&store, &plan, "proof-owner", "proof-claim").await;
    let SandboxAdmissionResult::Created(parent) = admit_at(&store, request, NOW)
        .await
        .expect("production admission must accept the post-health Prepared request")
    else {
        panic!("post-health Prepared request must create a fresh Sandbox");
    };
    assert_eq!(parent.id, record.payload.id);
    let value = store
        .native_prepared
        .find_one(doc! {"_id":parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let owned = read(&value).unwrap();
    assert_eq!(
        workspace_proof::read(&value, &owned.payload).unwrap(),
        Some(completion)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn workspace_completion_survives_health_and_claim_with_old_record_fallback() {
    let (client, name, store) = database().await;
    let plan = plan();
    let (record, _) = publish_after_health(&store, &plan).await;
    open_ready_fixture::install_admission_routing(&store);
    let admission = admission(&store, &plan, "proof-owner", "proof-claim").await;
    let parent = super::adoption_tests::admit_retained_prepared_parent(&store, admission).await;
    assert_eq!(parent.id, record.payload.id);
    let value = store
        .native_prepared
        .find_one(doc! {"_id":parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let owned = read(&value).unwrap();
    assert!(workspace_proof::read(&value, &owned.payload)
        .unwrap()
        .is_some());
    let mut parent = parent;
    let previous = parent.revision;
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    parent.credential = crate::store::agent_access_fixtures::sandbox("proof").credential;
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    let lease = parent.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_id, format!("create:{}", parent.id));
    let mut candidate = crate::store::agent_access_fixtures::workspace(&parent, "proof");
    candidate.profile = actual_profiles(&plan).1;
    candidate.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    candidate.name = "workspace".into();
    candidate.path = "/home/cma/workspace".into();
    candidate.source = WorkspaceSource::Empty;
    candidate.status = WorkspaceStatus::Preparing;
    candidate.resolved_commit = None;
    candidate.ready_at = None;
    candidate.work = WorkspaceWorkState::new(NOW.into());
    let WorkspaceAdmissionResult::Created(workspace) = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: candidate,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: NOW.into(),
        })
        .await
        .unwrap()
    else {
        panic!("fresh workspace");
    };
    let claimed = store
        .claim_workspace_work(
            &workspace.id,
            "proof-worker",
            NOW.into(),
            work_lease_deadline(),
        )
        .await
        .unwrap()
        .unwrap();
    let completed = store
        .prepared_workspace_completion(&parent, &claimed)
        .await
        .unwrap()
        .unwrap();
    let independent_client =
        mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
    let independent = MongoSandboxStore::open(&independent_client, &name)
        .await
        .unwrap();
    let now = std::time::SystemTime::now();
    independent
        .renew_workspace_work(
            &claimed,
            &layer2_core::rfc3339_at(now),
            &layer2_core::rfc3339_at(now + std::time::Duration::from_secs(120)),
        )
        .await
        .unwrap()
        .unwrap();
    // The claimant's in-flight snapshot predates renewal. It must still use
    // the original prepared receipt, without replaying preparation or setup.
    assert_eq!(
        store
            .prepared_workspace_completion(&parent, &claimed)
            .await
            .unwrap(),
        Some(completed.clone())
    );
    let mut stale = claimed.clone();
    stale.revision += 1;
    assert!(store
        .prepared_workspace_completion(&parent, &stale)
        .await
        .unwrap()
        .is_none());
    store
        .native_prepared
        .update_one(
            doc! {"_id":parent.id.as_str()},
            doc! {"$unset":{"workspace_completion_v1":""}},
        )
        .await
        .unwrap();
    assert!(store
        .prepared_workspace_completion(&parent, &claimed)
        .await
        .unwrap()
        .is_none());
    let expected = claimed.revision;
    let mut next = claimed.clone();
    let fence = next.work.lease.as_ref().unwrap().fence;
    assert!(next.work.owns("proof-worker", fence));
    next.work.reset_schedule(NOW.into());
    next.record_resolved_commit(completed.prepare.resolved_commit.clone())
        .unwrap();
    next.transition(WorkspaceStatus::Ready, NOW.into(), None)
        .unwrap();
    let transaction = SandboxTransaction::SaveWorkspaceAndAppend {
        repository_runtime: None,
        expected_revision: expected,
        workspace: Box::new(next),
        event_at: NOW.into(),
        event: SandboxEventKind::WorkspaceReady {
            workspace_id: claimed.id.clone(),
            resolved_commit: completed.prepare.resolved_commit,
        },
    };
    let wake = store.agent_admitted.notified();
    store.commit(transaction.clone()).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), wake)
        .await
        .unwrap();
    assert_eq!(
        store.commit(transaction).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store
            .sandbox_events(&parent.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::WorkspaceReady { .. }))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}
