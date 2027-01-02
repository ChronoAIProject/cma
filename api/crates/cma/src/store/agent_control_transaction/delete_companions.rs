//! Complete the sibling writes in the caller's Delete publication transaction.

use super::*;
use crate::store::{
    workspace_removal::{IncarnationPath, TombstoneParent},
    worktrees::worktree_replacement_fields,
};
use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
use cma_core_store::delete_publication::{
    checkout::CheckoutIdentity,
    offline_path::{offline_delete_paths, OfflineDeletePaths},
    removed_checkout::{
        pending_removed_checkout, removed_checkout_identity, removed_checkout_opened,
        removed_checkout_provenance_matches, removed_checkout_startup_read, CheckoutStage,
        OpenedProcess, OpeningEntry, PendingCheckoutAction, PendingCheckoutIdentity,
        RemovedCheckout, RemovedCheckoutIdentity, RemovedCheckoutIdentityAction,
        RemovedCheckoutProvenance, RemovedCheckoutStartupRead, StartupReceipt,
    },
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::OriginalOpenReceipt, store::AgentStartupReady,
    SandboxEventKind, Worktree,
};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload};

pub(super) fn offline_paths(
    snapshot: &ControlSnapshot,
    worktree_key: Option<&str>,
) -> Result<Vec<IncarnationPath>, SandboxStoreError> {
    let slot = snapshot.agent.id.as_str();
    let expected_path = format!(
        "{}/.worktrees/{}",
        snapshot.workspace.path, snapshot.worktree.name,
    );
    let plan = offline_delete_paths(
        slot.as_bytes(),
        snapshot.worktree.status,
        worktree_key.map(|key| (key.as_bytes(), key)),
        &snapshot.worktree.path,
        &expected_path,
    );
    let home = || IncarnationPath {
        incarnation_id: slot.into(),
        path: format!("/home/cma/.cma/agents/{slot}/home"),
    };
    match plan {
        OfflineDeletePaths::InvalidAgentSlot => {
            Err(SandboxStoreError::Corrupt("invalid Agent home slot".into()))
        }
        OfflineDeletePaths::CheckRemovedCheckout(key) => {
            qualify_removed_checkout(snapshot, key, &expected_path)
                .ok_or(SandboxStoreError::Conflict)?;
            Ok(vec![home()])
        }
        OfflineDeletePaths::InvalidWorktreeIdentity => Err(SandboxStoreError::Corrupt(
            "invalid retained Worktree identity".into(),
        )),
        OfflineDeletePaths::MissingReadyWorktree => Err(SandboxStoreError::Conflict),
        OfflineDeletePaths::AgentHome => Ok(vec![home()]),
        OfflineDeletePaths::AgentHomeAndWorktree { key, path } => Ok(vec![
            home(),
            IncarnationPath {
                incarnation_id: key.into(),
                path: path.into(),
            },
        ]),
    }
}

// Boundary case: store::agent_control_transaction::delete_companions::tests::removed_ready_checkout_requires_consistent_original_conversation
// formal: open — Decode and join the retained startup evidence, worktree and original Home.
fn qualify_removed_checkout(
    snapshot: &ControlSnapshot,
    key: Option<&str>,
    expected_path: &str,
) -> Option<()> {
    let tree = &snapshot.worktree;
    let workspace = &snapshot.workspace;
    let original_branch = format!("cma/{}", tree.name);
    let key = match removed_checkout_identity(RemovedCheckoutIdentity {
        slot_number: tree
            .name
            .strip_prefix("wt-")
            .and_then(|number| number.parse::<u64>().ok()),
        path: &tree.path,
        expected_path,
        branch: &tree.branch,
        original_branch: &original_branch,
        key: key.map(|key| (key.as_bytes(), key)),
        runtime_attachment: snapshot.row.contains_key("runtime_attachment"),
        base_commit: &tree.base_commit,
        workspace_commit: workspace.resolved_commit.as_deref(),
    }) {
        RemovedCheckoutIdentityAction::Refuse => return None,
        RemovedCheckoutIdentityAction::VerifyNoOpen => {
            return super::super::undispatched::no_open_record(&snapshot.row, &snapshot.agent)
                .then_some(());
        }
        RemovedCheckoutIdentityAction::ReadStartup(key) => key,
    };
    let materialized_branch = format!("{original_branch}-{key}");
    // Startup admission creates the first numbered operation. Later claims
    // and control preemption preserve its deterministic effect identity.
    let startup_operation = crate::store::agents::startup_operation_id(
        &snapshot.agent.origin,
        &snapshot.agent.owner,
        &snapshot.agent.creation_key,
    );
    let startup_key =
        layer2_core::DeterministicKeyTree::new(snapshot.agent.id.as_str(), &startup_operation, 1)
            .supervisor_operation_key("open_agent_complete");
    let source = removed_checkout_startup_read(
        &startup_operation,
        startup_key.as_str(),
        key,
        snapshot.row.contains_key("startup_ready_receipt"),
    );
    if source == RemovedCheckoutStartupRead::Refuse {
        return None;
    }
    let provenance: MutationProvenance = if source == RemovedCheckoutStartupRead::ReadyReceipt {
        let witness = snapshot.row.get_document("startup_ready_receipt").ok()?;
        let proof: AgentStartupReady =
            mongodb::bson::deserialize_from_document(witness.get_document("proof").ok()?.clone())
                .ok()?;
        let source: Worktree = mongodb::bson::deserialize_from_document(
            witness.get_document("worktree_source").ok()?.clone(),
        )
        .ok()?;
        let ready: Worktree = mongodb::bson::deserialize_from_document(
            witness.get_document("worktree").ok()?.clone(),
        )
        .ok()?;
        let provenance: MutationProvenance = mongodb::bson::deserialize_from_document(
            witness.get_document("open_provenance").ok()?.clone(),
        )
        .ok()?;
        let operation = witness.get_str("operation_id").ok()?;
        let opened: AgentLogEntry =
            mongodb::bson::deserialize_from_bson(witness.get_array("logs").ok()?.first()?.clone())
                .ok()?;
        let receipt = OriginalOpenReceipt::from_startup(
            startup_operation.clone(),
            provenance.originating_fence,
            &proof,
            opened.appended_at.clone(),
        )?;
        let proved = removed_checkout_opened(
            &RemovedCheckout {
                agent: snapshot.agent.id.as_str(),
                created_at: &snapshot.agent.created_at,
                operation: &startup_operation,
                key,
                original_branch: &original_branch,
                opened_branch: &materialized_branch,
                branch: &tree.branch,
                base_commit: &tree.base_commit,
                identity: checkout_identity(tree),
            },
            &StartupReceipt {
                operation,
                fence: witness
                    .get_i64("originating_fence")
                    .ok()
                    .and_then(|fence| u64::try_from(fence).ok()),
                provenance_fence: provenance.originating_fence,
                created_at: witness.get_str("agent_created_at").ok(),
                request: witness.get_str("open_request_sha256").ok(),
                kept_open: snapshot
                    .agent
                    .work
                    .original_open
                    .as_ref()
                    .map(|stored| *stored == receipt),
            },
            &OpenedProcess {
                agent: proof.agent_id.as_str(),
                key: proof.effect_key.as_str(),
                path: &proof.worktree_path,
                branch: &proof.worktree_branch,
                base_commit: &proof.worktree_base_commit,
                request: &proof.open_request_sha256,
                conversation: &proof.conversation_id,
                generation: proof.runtime_generation,
            },
            &OpeningEntry {
                agent: opened.agent_id.as_str(),
                opened: match &opened.kind {
                    AgentLogKind::ConversationOpened {
                        conversation_id,
                        runtime_generation,
                    } => Some((conversation_id.as_str(), *runtime_generation)),
                    _ => None,
                },
            },
            &checkout_stage(&source),
            &checkout_stage(&ready),
        );
        if !proved {
            return None;
        }
        provenance
    } else {
        let payload: OpenAgentCompletePayload = mongodb::bson::deserialize_from_document(
            snapshot
                .row
                .get_document("startup_open_payload")
                .ok()?
                .clone(),
        )
        .ok()?;
        match pending_removed_checkout(
            PendingCheckoutIdentity {
                effect: &payload.rt_op_id,
                agent: payload.resources.agent_id.as_str(),
                workspace: &payload.resources.worktree.workspace,
                worktree: &payload.resources.worktree.name,
                commit: &payload.resources.base,
            },
            PendingCheckoutIdentity {
                effect: key,
                agent: snapshot.agent.id.as_str(),
                workspace: &workspace.name,
                worktree: &tree.name,
                commit: &tree.base_commit,
            },
            &tree.branch,
            &original_branch,
            &materialized_branch,
            snapshot.agent.work.original_open.as_ref().map(|receipt| {
                (
                    receipt.operation_id.as_str(),
                    receipt.request_sha256.as_str(),
                )
            }),
        ) {
            PendingCheckoutAction::Refuse => return None,
            PendingCheckoutAction::ReadProvenance => {}
            PendingCheckoutAction::VerifyStoredDigest(expected) => {
                if !layer2_core::profiles::content_digest(&payload)
                    .is_ok_and(|digest| digest == expected)
                {
                    return None;
                }
            }
        }
        mongodb::bson::deserialize_from_document(
            snapshot
                .row
                .get_document("startup_open_provenance")
                .ok()?
                .clone(),
        )
        .ok()?
    };
    let home_identity = snapshot
        .sandbox
        .lifecycle
        .home
        .as_ref()?
        .attachment()?
        .identity()
        .ok()?;
    removed_checkout_provenance_matches(
        RemovedCheckoutProvenance {
            origin_fence: provenance.originating_fence,
            sandbox: &provenance.runtime.sandbox_id,
            generation: provenance.runtime.generation,
            boot: &provenance.runtime.boot_id,
            home: &provenance.runtime.home_identity,
            workspace: provenance.workspace_id.as_deref(),
        },
        snapshot.sandbox.id.as_str(),
        workspace.id.as_str(),
        &home_identity,
    )
    .then_some(())
}

// formal: no decision — Borrow precisely the seven original retained checkout fields.
fn checkout_identity(tree: &Worktree) -> CheckoutIdentity<'_> {
    CheckoutIdentity {
        worktree: tree.id.as_str(),
        workspace: tree.workspace_id.as_str(),
        sandbox: tree.sandbox_id.as_str(),
        owner: tree.owner.as_str(),
        name: &tree.name,
        path: &tree.path,
        agent: tree.agent_id.as_ref().map(|agent| agent.as_str()),
    }
}

// formal: no decision — Borrow the status, branch, commit and identity of one stored checkout.
fn checkout_stage(tree: &Worktree) -> CheckoutStage<'_> {
    CheckoutStage {
        status: tree.status,
        branch: &tree.branch,
        base_commit: &tree.base_commit,
        identity: checkout_identity(tree),
    }
}

pub(in crate::store) async fn settle_delete_companions(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
    tombstones: Option<(u64, Vec<IncarnationPath>)>,
    at: &str,
    lineage: AgentDeleteLineage,
) -> Result<(), SandboxStoreError> {
    let current = &snapshot.agent;
    match lineage {
        AgentDeleteLineage::Admission => {
            fence_control_lineage(store, snapshot, &lease.op_id, tx).await
        }
        AgentDeleteLineage::Claimed => {
            crate::store::agent_control_lineage::fence_claimed_control_lineage(
                store,
                snapshot,
                &lease.op_id,
                tx,
            )
            .await
        }
    }
    .map_err(lineage_error)?;
    if let Some((sandbox_fence, paths)) = tombstones {
        store
            .append_dir_tombstones(
                tx,
                &TombstoneParent {
                    sandbox: &snapshot.sandbox,
                    op_fence: sandbox_fence,
                },
                &paths,
            )
            .await
            .map_err(|error| match error {
                crate::store::workspace_admission::ApplyError::Domain(error) => error,
                crate::store::workspace_admission::ApplyError::Retry(error)
                | crate::store::workspace_admission::ApplyError::Driver(error) => {
                    unavailable_store(error)
                }
            })?;
    }
    use cma_operation_runner::fenced_timeout::delete_agent_rules::terminal::{
        delete_worktree_publication, DeleteWorktreePublication,
    };

    let tree_event =
        match delete_worktree_publication(snapshot.worktree.status, snapshot.worktree.revision) {
            DeleteWorktreePublication::AlreadyRemoved => None,
            DeleteWorktreePublication::RevisionExhausted => {
                return Err(SandboxStoreError::Conflict)
            }
            DeleteWorktreePublication::Remove { revision } => {
                settle_removed_worktree(store, tx, snapshot, lease, revision).await?;
                Some(SandboxEventKind::WorktreeRemoved {
                    workspace_id: current.workspace_id.clone(),
                    worktree_id: current.worktree_id.clone(),
                })
            }
        };
    for event in [
        tree_event,
        Some(SandboxEventKind::AgentDeleted {
            agent_id: current.id.clone(),
        }),
    ]
    .into_iter()
    .flatten()
    {
        crate::store::sandbox_events::append_in_transaction(
            store,
            tx,
            &current.sandbox_id,
            at.into(),
            event,
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
            crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                unavailable_store(error)
            }
        })?;
    }
    Ok(())
}

async fn settle_removed_worktree(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
    revision: u64,
) -> Result<(), SandboxStoreError> {
    let mut removed = snapshot.worktree.clone();
    removed.status = WorktreeStatus::Removed;
    removed.revision = revision;
    let lease = mongodb::bson::serialize_to_document(lease).map_err(unavailable_store)?;
    match preempt_with_fence(
        &store.worktrees,
        tx,
        removed.id.as_str(),
        lease,
        doc! {"$set": worktree_replacement_fields(&removed)?},
    )
    .await
    .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { .. } => Ok(()),
        _ => Err(SandboxStoreError::Conflict),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        agent_control_receipt::read_control_receipts,
        agent_log_segments::mongo_tests::fixtures,
        sandbox_mongo_integration_tests::{ready_workspace, sandbox},
    };
    use layer2_core::sandbox::{AgentStopReason, SandboxHome};
    use layer3_adapter::{wire::v4::RuntimeIdentity, HomeVolumePolicy, HomeVolumeReceipt};
    use mongodb::bson::Bson;

    #[test]
    fn removed_ready_checkout_requires_consistent_original_conversation() {
        let mut agent = fixtures::agent();
        let at = agent.created_at.clone();
        let mut parent = sandbox(agent.sandbox_id.as_str());
        parent.owner = agent.owner.clone();
        parent.status = SandboxStatus::Paused;
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 64,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "retained-home".into(),
            storage_generation: "retained-generation".into(),
        })
        .unwrap();
        let home_identity = home.attachment().unwrap().identity().unwrap();
        parent.lifecycle.home = Some(Box::new(home));
        let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "fixture");
        let operation = crate::store::agents::startup_operation_id(
            &agent.origin,
            &agent.owner,
            &agent.creation_key,
        );
        let key = layer2_core::DeterministicKeyTree::new(agent.id.as_str(), &operation, 1)
            .supervisor_operation_key("open_agent_complete")
            .to_string();
        let source = Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: parent.id.clone(),
            owner: agent.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", workspace.path),
            branch: "cma/wt-1".into(),
            base_commit: workspace.resolved_commit.clone().unwrap(),
            status: WorktreeStatus::Creating,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        };
        let mut ready = source.clone();
        ready.status = WorktreeStatus::Ready;
        ready.branch = format!("{}-{key}", source.branch);
        ready.revision += 1;
        let mut removed = ready.clone();
        removed.status = WorktreeStatus::Removed;
        removed.revision += 1;
        let proof = AgentStartupReady {
            agent_id: agent.id.clone(),
            effect_key: key.clone(),
            open_request_sha256: "a".repeat(64),
            authority_fence: 1,
            runtime_generation: 1,
            conversation_id: "fixture-conversation".into(),
            worktree_path: ready.path.clone(),
            worktree_branch: ready.branch.clone(),
            worktree_base_commit: ready.base_commit.clone(),
        };
        agent.status = AgentStatus::Stopped;
        agent.stop_reason = Some(AgentStopReason::Owner);
        agent.stopped_at = Some(at.clone());
        agent.ready_at = Some(at.clone());
        agent.conversation.conversation_id = Some(proof.conversation_id.clone());
        agent.conversation.runtime_generation = Some(proof.runtime_generation);
        agent.work.original_open =
            OriginalOpenReceipt::from_startup(operation.clone(), 1, &proof, at.clone());
        assert!(agent.work.original_open.is_some());
        let provenance = MutationProvenance {
            originating_fence: 1,
            runtime: RuntimeIdentity {
                sandbox_id: parent.id.to_string(),
                generation: 1,
                home_identity,
                boot_id: "a".repeat(32),
            },
            workspace_id: Some(workspace.id.to_string()),
        };
        let witness = |proof: &AgentStartupReady| {
            let opened = AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: 2,
                appended_at: at.clone(),
                kind: AgentLogKind::ConversationOpened {
                    conversation_id: proof.conversation_id.clone(),
                    runtime_generation: proof.runtime_generation,
                },
            };
            doc! {
                "operation_id": &operation, "originating_fence": 1_i64,
                "agent_created_at": &at, "open_request_sha256": &proof.open_request_sha256,
                "proof": record_bson(proof).unwrap(), "logs": [record_bson(&opened).unwrap()],
                "worktree_source": record_bson(&source).unwrap(),
                "worktree": record_bson(&ready).unwrap(),
                "open_provenance": record_bson(&provenance).unwrap(),
            }
        };
        let row = doc! {"startup_ready_receipt": witness(&proof)};
        let mut snapshot = ControlSnapshot {
            receipts: read_control_receipts(&row, &agent).unwrap(),
            row,
            agent: agent.clone(),
            workspace,
            worktree: removed,
            sandbox: parent,
        };
        let expected = vec![IncarnationPath {
            incarnation_id: agent.id.to_string(),
            path: format!("/home/cma/.cma/agents/{}/home", agent.id),
        }];
        assert_eq!(offline_paths(&snapshot, Some(&key)).unwrap(), expected);

        let mut incomplete = proof.clone();
        incomplete.runtime_generation = 0;
        snapshot
            .row
            .insert("startup_ready_receipt", witness(&incomplete));
        assert_eq!(
            offline_paths(&snapshot, Some(&key)),
            Err(SandboxStoreError::Conflict)
        );

        let mut inconsistent = proof.clone();
        inconsistent.conversation_id = "another-conversation".into();
        snapshot
            .row
            .insert("startup_ready_receipt", witness(&inconsistent));
        assert_eq!(
            offline_paths(&snapshot, Some(&key)),
            Err(SandboxStoreError::Conflict)
        );

        // One foreign part of the stored receipt refuses the removed checkout.
        for (part, field, value) in [
            (None, "operation_id", Bson::from("another-operation")),
            (None, "originating_fence", Bson::from(2_i64)),
            (None, "originating_fence", Bson::from(-1_i64)),
            (None, "agent_created_at", Bson::from("2020-01-01T00:00:00Z")),
            (None, "open_request_sha256", Bson::from("b".repeat(64))),
            (Some("worktree_source"), "status", Bson::from("ready")),
            (Some("worktree_source"), "branch", Bson::from("cma/wt-2")),
            (
                Some("worktree_source"),
                "base_commit",
                Bson::from("another-commit"),
            ),
            (Some("worktree_source"), "name", Bson::from("wt-2")),
            (Some("worktree"), "status", Bson::from("creating")),
            (Some("worktree"), "branch", Bson::from("cma/wt-1")),
            (
                Some("worktree"),
                "base_commit",
                Bson::from("another-commit"),
            ),
            (Some("worktree"), "path", Bson::from("/another/path")),
        ] {
            let mut foreign = witness(&proof);
            let changed = match part {
                Some(part) => foreign.get_document_mut(part).unwrap(),
                None => &mut foreign,
            };
            assert!(changed.insert(field, value).is_some(), "{part:?} {field}");
            snapshot.row.insert("startup_ready_receipt", foreign);
            assert_eq!(
                offline_paths(&snapshot, Some(&key)),
                Err(SandboxStoreError::Conflict),
                "{part:?} {field}"
            );
        }

        snapshot
            .row
            .insert("startup_ready_receipt", witness(&proof));
        assert_eq!(offline_paths(&snapshot, Some(&key)).unwrap(), expected);
    }
}
