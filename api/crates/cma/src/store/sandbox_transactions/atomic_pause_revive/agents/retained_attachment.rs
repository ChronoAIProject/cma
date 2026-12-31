use crate::store::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{lifecycle_admission_filter, FenceCheck, TransitionOutcome};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};

use super::{conflict, corrupt, guarded_error};

fn retained_attachment_filter(after: &Agent, child_fence: u64) -> Result<Document, ApplyError> {
    lifecycle_admission_filter(
        after.id.as_str(),
        Some(child_fence),
        after.status.name(),
        doc! {
            "sandbox_id": after.sandbox_id.as_str(),
            "owner": after.owner.as_str(),
            "revision": signed(after.revision, "Agent revision").map_err(corrupt)?,
        },
    )
    .map_err(guarded_error)
}

impl MongoSandboxStore {
    /// Clear the old receiver only under the exact child fence and the
    /// already-published Agent revision in the caller's transaction.
    pub(super) async fn clear_retained_agent_attachment_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        after: &Agent,
        child_fence: u64,
    ) -> Result<(), ApplyError> {
        let outcome = self
            .transition_retained_agent_attachment(scope, after, child_fence)
            .await?;
        match outcome {
            TransitionOutcome::Applied => Ok(()),
            TransitionOutcome::StaleFence | TransitionOutcome::Superseded => Err(conflict()),
        }
    }

    async fn transition_retained_agent_attachment(
        &self,
        scope: &mut TransactionScope<'_>,
        after: &Agent,
        child_fence: u64,
    ) -> Result<TransitionOutcome, ApplyError> {
        let filter = retained_attachment_filter(after, child_fence)?;
        let result = scope
            .update_one(
                &self.agents,
                filter,
                doc! {"$unset": {"runtime_attachment": ""}},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if result.matched_count == 1 {
            return Ok(TransitionOutcome::Applied);
        }
        match scope
            .check_lifecycle_fence(&self.agents, after.id.as_str(), child_fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::StaleFence => Ok(TransitionOutcome::StaleFence),
            FenceCheck::Current | FenceCheck::Superseded => Ok(TransitionOutcome::Superseded),
        }
    }
}

#[cfg(test)]
pub(in crate::store) async fn verify_retained_attachment_guard() {
    use super::RetainedAgentPublication;
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::agent_log_segments::read_format;
    use crate::store::agents::read_agent;
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::{
        AgentLogStore, AgentStore, SandboxLifecycleAgentMutation, SandboxStore, SandboxStoreError,
    };
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, TypedFailure};
    use mongodb::bson::Bson;

    let (client, name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (parent, agents) = store.admit_retained_reopen_slots(&at, &target, None).await;
    let ctx = store
        .read_admitted_sandbox_operation(
            &parent.id,
            layer2_core::sandbox_shard_id(parent.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let id = &agents[0].id;
    let filter = doc! {"_id": id.as_str()};
    let row = store
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(read_format(&row).unwrap().is_some());
    let current = read_agent(&row).unwrap();
    let child_fence = current.operation_lease().unwrap().op_fence;
    let origin = current.operation_lease().unwrap().op_id.clone();
    let child_fence_bson = signed(child_fence, "fixture fence").unwrap();
    let prior_attachment = doc! {
        "version": 1_i64,
        "runtime_id": &parent.retained_runtime_binding().unwrap().runtime_id,
        "provision_generation": 1_i64,
        "boot_id": "a".repeat(32),
        "rt_op_id": "fixture-previous-reopen",
        "authority_fence": child_fence_bson,
        "conversation_id": current.conversation.conversation_id.as_deref().unwrap(),
        "conversation_generation": 1_i64,
        "stream_id": Bson::Null,
    };
    assert_eq!(
        store
            .agents
            .update_one(
                filter.clone(),
                doc! {"$set": {"runtime_attachment": &prior_attachment}}
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    let mut after = current.clone();
    after.status = AgentStatus::Failed;
    after.failure = Some(TypedFailure {
        class: "conversation_unavailable".into(),
        detail: "fixture non-Ready retained Revive".into(),
    });
    after.revision += 1;
    after.updated_at = at.clone();
    after.conversation.last_seq += 1;
    after.validate_conversation().unwrap();
    let change = SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent: after.clone(),
        logs: vec![AgentLogKind::StatusChanged {
            from: current.status,
            to: after.status,
        }],
    };

    // Positive control exercises the same segmented child publication and
    // clears the original attachment under its current durable child fence.
    let original_log = store.agent_log(id, 0, 100).await.unwrap();
    let parent_row = store
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let predecessor: Option<layer2_core::sandbox::lifecycle::ActiveOpLease> =
        mongodb::bson::deserialize_from_bson(parent_row["op_revive_predecessor_operation"].clone())
            .unwrap();
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    store
        .publish_retained_agent_in_scope(
            &mut scope,
            &ctx.lease,
            &current,
            &change,
            &at,
            RetainedAgentPublication::Revive(None, &ctx.lease.op_id, predecessor.as_ref()),
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(scope.release()).await,
        CommitOutcome::Committed
    ));
    let published = store
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(!published.contains_key("runtime_attachment"));
    let after = read_agent(&published).unwrap();
    assert_eq!(after.status, AgentStatus::Failed);
    assert_eq!(after.revision, change.agent.revision);
    let log = store.agent_log(id, 0, 100).await.unwrap();
    assert_eq!(&log[..original_log.len()], original_log.as_slice());
    assert_eq!(log.len(), original_log.len() + 1);
    assert_eq!(store.get_agent(id).await.unwrap(), Some(after.clone()));

    // Inspect the actual production selector constructor, including the
    // scalar fence/status guards in guarded.rs and the caller's identity.
    let selector = retained_attachment_filter(&after, child_fence).unwrap();
    assert_eq!(selector.get_str("_id").unwrap(), id.as_str());
    assert_eq!(
        selector.get_i64("op_lease.op_fence").unwrap(),
        child_fence_bson
    );
    assert_eq!(
        selector.get_array("$and").unwrap(),
        &[
            Bson::Document(doc! {"status": "failed"}),
            Bson::Document(doc! {"status": {"$nin": ["retired", "deleted", "removed"]}}),
            Bson::Document(
                doc! {"sandbox_id": parent.id.as_str(), "owner": after.owner.as_str(), "revision": signed(after.revision, "revision").unwrap()}
            ),
        ]
    );
    assert_eq!(
        selector.get_document("$expr").unwrap(),
        &doc! {
            "$and": [
                {"$eq": [{"$type": "$status"}, "string"]},
                {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
            ]
        }
    );

    // The new receiver attachment is independently persisted under a higher
    // child fence. Keep the parent current and its operation identity stable.
    let successor_fence = child_fence + 1;
    let mut successor_attachment = prior_attachment.clone();
    successor_attachment.insert("rt_op_id", "fixture-successor-reopen");
    successor_attachment.insert(
        "authority_fence",
        signed(successor_fence, "successor fence").unwrap(),
    );
    assert_eq!(
        store
            .agents
            .update_one(
                filter.clone(),
                doc! {"$set": {
                    "op_lease.op_fence": signed(successor_fence, "successor fence").unwrap(),
                    "runtime_attachment": &successor_attachment,
                }}
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    let successor_row = store
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let successor = read_agent(&successor_row).unwrap();
    assert_eq!(successor.operation_lease().unwrap().op_id, origin);
    assert_eq!(
        successor.operation_lease().unwrap().op_fence,
        successor_fence
    );
    assert_eq!(successor.revision, after.revision);
    assert_eq!(successor.status, after.status);
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );

    let durable = snapshot_retained_fixture(&client, &name).await;
    // Model an outer transaction which has staged parent terminal publication.
    // The stale child boundary must refuse while all companion writes are
    // still in that same transaction, and the root aborts the entire attempt.
    let phases = store.sandbox_phases("reviving");
    let terminal = phases
        .prepare_phase_c(
            &ctx,
            doc! {"$set": {"status": "active"}},
            doc! {"fixture": "retained attachment"},
        )
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    assert_eq!(
        scope
            .publish_sandbox_terminal(&phases, &terminal)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .transition_retained_agent_attachment(&mut scope, &after, child_fence)
            .await
            .unwrap(),
        TransitionOutcome::StaleFence
    );
    assert!(matches!(
        store
            .clear_retained_agent_attachment_in_scope(&mut scope, &after, child_fence)
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        scope.find_one(&store.agents, filter.clone()).await.unwrap(),
        Some(successor_row.clone())
    );
    scope.release().abort_guarded().await.unwrap();
    assert_eq!(snapshot_retained_fixture(&client, &name).await, durable);

    // With the current fence but a mismatched revision or status, the
    // independent publication predicate gives Superseded.
    for expected in [
        {
            let mut different = successor.clone();
            different.revision += 1;
            different
        },
        {
            let mut different = successor.clone();
            different.status = AgentStatus::Paused;
            different
        },
    ] {
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        assert_eq!(
            store
                .transition_retained_agent_attachment(&mut scope, &expected, successor_fence)
                .await
                .unwrap(),
            TransitionOutcome::Superseded
        );
        assert_eq!(
            scope.find_one(&store.agents, filter.clone()).await.unwrap(),
            Some(successor_row.clone())
        );
        scope.release().abort_guarded().await.unwrap();
        assert_eq!(snapshot_retained_fixture(&client, &name).await, durable);
    }
    client.database(&name).drop().await.unwrap();
}

#[cfg(test)]
async fn snapshot_retained_fixture(
    client: &mongodb::Client,
    name: &str,
) -> std::collections::BTreeMap<String, Vec<Document>> {
    let db = client.database(name);
    let mut session = client.start_session().await.unwrap();
    let mut snapshot = std::collections::BTreeMap::new();
    for collection in db.list_collection_names().await.unwrap() {
        if collection.starts_with("system.") {
            continue;
        }
        let mut cursor = db
            .collection::<Document>(&collection)
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .session(&mut session)
            .await
            .unwrap();
        let mut rows = Vec::new();
        while let Some(row) = cursor.next(&mut session).await {
            rows.push(row.unwrap());
        }
        snapshot.insert(collection, rows);
    }
    snapshot
}
