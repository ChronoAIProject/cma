use layer2_core::sandbox::store::AgentMessageCheckpoint;
use layer2_core::sandbox::AgentUpdateOutcome;

use super::*;

#[async_trait::async_trait]
impl AgentConversationStore for MongoSandboxStore {
    async fn commit_turn_timeout(
        &self,
        settlement: &layer2_core::sandbox::turn_timeout::TurnTimeoutSettlement,
    ) -> Result<(), SandboxStoreError> {
        super::super::turn_timeouts::settle(self, settlement).await
    }
    async fn commit_agent_capacity_update(
        &self,
        settlement: layer2_core::sandbox::store::AgentConversationCapacitySettlement,
    ) -> Result<AgentUpdateOutcome, SandboxStoreError> {
        let mut proposal = settlement;
        loop {
            let result = checkpoint::commit(
                self,
                proposal.current().clone(),
                proposal.previous().cloned(),
                proposal.checkpoint().clone(),
                Some(proposal.mutation().clone()),
                checkpoint::Authority::Capacity(Box::new(proposal.clone())),
            )
            .await;
            match result {
                Err(SandboxStoreError::AgentLogCapacityExceeded) => {
                    let Some(compact) = proposal.compact_failure()? else {
                        return result;
                    };
                    proposal = compact;
                }
                _ => return result,
            }
        }
    }

    async fn commit_agent_conversation(
        &self,
        mutation: AgentConversationMutation,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        commit_conversation(self, mutation).await
    }

    async fn pending_agent_approvals(
        &self,
        id: &AgentId,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        pending_approvals(self, id).await
    }

    async fn agent_message_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
        checkpoint::load_snapshot(self, id).await
    }

    async fn agent_message_checkpoint(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
        checkpoint::load(self, id).await
    }

    async fn commit_agent_reopen_update(
        &self,
        current: Agent,
        previous: Option<AgentMessageCheckpoint>,
        next: AgentMessageCheckpoint,
        mutation: Option<AgentConversationMutation>,
        guard: layer2_core::sandbox::store::AgentReopenGuard,
    ) -> Result<AgentUpdateOutcome, SandboxStoreError> {
        checkpoint::commit(
            self,
            current,
            previous,
            next,
            mutation,
            checkpoint::Authority::Reopen(Box::new(guard)),
        )
        .await
    }

    async fn commit_agent_message_update(
        &self,
        current: Agent,
        previous: Option<AgentMessageCheckpoint>,
        next: AgentMessageCheckpoint,
        mutation: Option<AgentConversationMutation>,
    ) -> Result<AgentUpdateOutcome, SandboxStoreError> {
        checkpoint::commit(
            self,
            current,
            previous,
            next,
            mutation,
            checkpoint::Authority::Live,
        )
        .await
    }
}

pub(in crate::store) fn validate_mutation(
    current: &Agent,
    actual_last_seq: u64,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let count = u64::try_from(mutation.agent_logs.len())
        .map_err(|_| SandboxStoreError::SequenceConflict)?;
    let next_revision = mutation
        .expected_agent_revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let next_last_seq = mutation
        .expected_last_seq
        .checked_add(count)
        .ok_or(SandboxStoreError::SequenceConflict)?;

    if seconds_from_rfc3339(&mutation.appended_at).is_none()
        || mutation.runtime_generation == 0
        || mutation.agent_logs.is_empty()
        || !current.status.is_live()
        || !mutation.agent.status.is_live()
        || current.revision != mutation.expected_agent_revision
        || mutation.agent.revision != next_revision
        || current.conversation.last_seq != mutation.expected_last_seq
        || actual_last_seq != mutation.expected_last_seq
        || mutation.agent.conversation.last_seq != next_last_seq
        || current.conversation.conversation_id != mutation.agent.conversation.conversation_id
        || current.conversation.runtime_generation != Some(mutation.runtime_generation)
        || mutation.agent.conversation.runtime_generation != Some(mutation.runtime_generation)
        || immutable_fields_changed(current, &mutation.agent)
        || mutation.agent.validate_conversation().is_err()
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

fn immutable_fields_changed(current: &Agent, next: &Agent) -> bool {
    current.id != next.id
        || current.worktree_id != next.worktree_id
        || current.workspace_id != next.workspace_id
        || current.sandbox_id != next.sandbox_id
        || current.owner != next.owner
        || current.creation_key != next.creation_key
        || current.creation_fingerprint != next.creation_fingerprint
        || current.profile != next.profile
        || current.capabilities != next.capabilities
        || (current.work != next.work
            && !layer2_core::sandbox::agent_live_skills::is_install_admission(current, next))
        || current.failure != next.failure
        || current.title != next.title
        || current.created_at != next.created_at
        || current.ready_at != next.ready_at
        || current.stopped_at != next.stopped_at
        || current.requested_stop_reason != next.requested_stop_reason
        || current.stop_reason != next.stop_reason
        || current.deleted_at != next.deleted_at
        || current.origin != next.origin
}

#[cfg(test)]
pub(super) mod mongo_cases {
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{database, fixture};
    use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxMutationGuard};
    use layer2_core::sandbox::{AgentMessageAssembly, AgentStatus, Sandbox};
    use mongodb::{options::ClientOptions, Client};
    use std::sync::Arc;

    async fn start(store: &MongoSandboxStore, parent: &Sandbox, current: &Agent) -> Agent {
        let at = layer2_core::now_rfc3339();
        let turn_sequence = current.conversation.last_seq + 1;
        let mut next = current.clone();
        next.transition(AgentStatus::Working, at.clone(), None)
            .unwrap();
        next.conversation.active_turn = Some(turn_sequence);
        store
            .commit_agent_conversation(mutation(
                current,
                next.clone(),
                &at,
                Some(SandboxMutationGuard::capture(parent)),
                vec![
                    AgentLogKind::TurnStarted {
                        turn_sequence,
                        origin_key: None,
                        model: None,
                    },
                    AgentLogKind::OwnerMessage {
                        content: "fixture input".into(),
                    },
                ],
            ))
            .await
            .unwrap();
        store.get_agent(&next.id).await.unwrap().unwrap()
    }

    fn mutation(
        source: &Agent,
        mut next: Agent,
        at: &str,
        admission_guard: Option<SandboxMutationGuard>,
        agent_logs: Vec<AgentLogKind>,
    ) -> AgentConversationMutation {
        next.revision = source.revision + 1;
        next.conversation.last_seq = source.conversation.last_seq + agent_logs.len() as u64;
        next.updated_at = at.into();
        AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard,
            expected_agent_revision: source.revision,
            expected_last_seq: source.conversation.last_seq,
            runtime_generation: source.conversation.runtime_generation.unwrap(),
            agent: next,
            appended_at: at.into(),
            agent_logs,
        }
    }

    pub(in crate::store::agent_conversation_store) async fn unknown_commit() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("disposable failpoint replica set required");
        let name = format!("cma_c6_unknown_{}", uuid::Uuid::new_v4().simple());
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (parent, ready) = fixture(&store, "c6-unknown-commit").await;
        let current = start(&store, &parent, &ready).await;
        let mutation = mutation(
            &current,
            current.clone(),
            &layer2_core::now_rfc3339(),
            None,
            vec![AgentLogKind::AgentMessage {
                content: "once Ω".into(),
            }],
        );
        let output = layer3_adapter::RuntimeOutputSource {
            stream_id: "00000000-0000-4000-8000-000000000061".into(),
            cursor: 1,
            native_conversation_id: current.conversation.conversation_id.clone().unwrap(),
            payload_sha256: format!("{:x}", Sha256::digest("once Ω")),
        };
        let next = AgentMessageCheckpoint {
            version: 1,
            update_id: "00000000-0000-4000-8000-000000000062".into(),
            update_fingerprint: output.payload_sha256.clone(),
            output: Some(output),
            native_conversation_id: current.conversation.conversation_id.clone().unwrap(),
            runtime_generation: mutation.runtime_generation,
            active_turn: current.conversation.active_turn,
            after_seq: mutation.agent.conversation.last_seq,
            assembly: AgentMessageAssembly::default(),
            outcome: AgentUpdateOutcome {
                appended: conversation_logs(&mutation).unwrap(),
                turn_closed: false,
            },
        };
        let before = store.agent_log(&current.id, 0, 100).await.unwrap();
        admin.database("admin").run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":5_i32},
            "data":{"failCommands":["commitTransaction"], "appName":&name,
                "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"fixture lost commit acknowledgement"}},
        }).await.unwrap();
        let result = store
            .commit_agent_message_update(
                current.clone(),
                None,
                next.clone(),
                Some(mutation.clone()),
            )
            .await;
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"off",
            })
            .await
            .unwrap();
        assert_eq!(result.unwrap(), next.outcome);
        let replica = MongoSandboxStore::open(&admin, &name).await.unwrap();
        assert_eq!(
            replica
                .commit_agent_message_update(
                    current.clone(),
                    None,
                    next.clone(),
                    Some(mutation.clone()),
                )
                .await
                .unwrap(),
            next.outcome,
        );
        let mut changed = next.clone();
        changed.update_fingerprint = "f".repeat(64);
        assert_eq!(
            replica
                .commit_agent_message_update(current.clone(), None, changed, Some(mutation))
                .await,
            Err(SandboxStoreError::Conflict),
        );
        let mut expected = before;
        expected.extend_from_slice(&next.outcome.appended);
        assert_eq!(
            replica.agent_log(&current.id, 0, 100).await.unwrap(),
            expected
        );
        assert_eq!(
            replica.agent_message_checkpoint(&current.id).await.unwrap(),
            Some(next)
        );
        client.database(&name).drop().await.unwrap();
    }

    fn router(store: Arc<MongoSandboxStore>) -> axum::Router {
        use layer2_core::sandbox::{
            AgentContextService, AgentOperationService, AgentReadService, AgentService,
            FixedSandboxCredentialPrerequisite, SandboxPolicy, SandboxService, WorkspaceService,
        };
        let profiles = Arc::new(layer2_core::profiles::InMemoryProfileStore::default());
        let runtimes = Arc::new(crate::sandbox::LiveAgentRegistry::default());
        let agents = AgentService::new(
            store.clone(),
            profiles.clone(),
            runtimes.clone(),
            layer2_core::RuntimeCapabilities::new([layer2_core::RuntimeCapability::Conversation]),
        );
        let context = AgentContextService::new(
            SandboxService::new(
                store.clone(),
                profiles.clone(),
                SandboxPolicy::default(),
                Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            ),
            WorkspaceService::new(store.clone(), profiles.clone()),
            agents,
            profiles,
            Arc::new(layer2_core::PlatformDefaults::default()),
        );
        let state = layer1_public::AgentConversationState::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            AgentReadService::new(store.clone(), store.clone()),
            AgentOperationService::new(store, runtimes),
            context,
        )
        .with_bounded_replay(true);
        layer1_public::agui::router(state)
    }

    async fn replay_frames(
        store: MongoSandboxStore,
        agent: &Agent,
        after: u64,
        turn: Option<u64>,
    ) -> Vec<(u64, String)> {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;
        let cursor = match turn {
            Some(turn) => format!("turn_id={turn}&last_seq_no={}", after - (turn - 1)),
            None => format!("starting_after={after}"),
        };
        let mut request = Request::get(format!(
            "/api/v1/agui/events?thread_id={}&{cursor}&follow=false",
            agent.id,
        ))
        .body(Body::empty())
        .unwrap();
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(agent.owner.clone()));
        request
            .extensions_mut()
            .insert(layer2_core::Authorization::new([
                layer2_core::Capability::UseOwnSandboxes,
            ]));
        let response = router(Arc::new(store)).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let wire = std::str::from_utf8(&bytes).unwrap();
        assert!(!wire.contains("history_unavailable"), "{wire}");
        wire.split_inclusive("\n\n")
            .filter_map(|frame| {
                let id = frame.lines().find_map(|line| line.strip_prefix("id: "))?;
                Some((id.parse().unwrap(), frame.to_owned()))
            })
            .collect()
    }

    pub(in crate::store::agent_conversation_store) async fn reconnect() {
        let (client, name, writer) = database().await;
        let (parent, ready) = fixture(&writer, "c6-resume").await;
        let mut current = start(&writer, &parent, &ready).await;
        let turn_sequence = current.conversation.active_turn.unwrap();
        let at = layer2_core::now_rfc3339();
        let mut received = Vec::new();
        let mut after = turn_sequence - 1;
        for connection in 0..=5 {
            let output = AgentLogKind::AgentMessage {
                content: format!("fixture output Ω {connection}"),
            };
            let mut next = current.clone();
            let mut logs = vec![output];
            if connection == 5 {
                next.transition(AgentStatus::Ready, at.clone(), None)
                    .unwrap();
                next.conversation.active_turn = None;
                logs.push(AgentLogKind::TurnCompleted { turn_sequence });
            }
            let update = mutation(&current, next, &at, None, logs);
            writer
                .commit_agent_conversation(update.clone())
                .await
                .unwrap();
            current = update.agent;
            let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
            let frames = replay_frames(reader, &current, after, Some(turn_sequence)).await;
            assert!(!frames.is_empty());
            assert!(frames[0].0 > after);
            after = frames.last().unwrap().0;
            received.extend(frames);
        }
        assert_eq!(after, current.conversation.last_seq);
        let complete = replay_frames(writer.clone(), &current, 0, None).await;
        let complete: Vec<_> = complete
            .into_iter()
            .filter(|(seq, _)| *seq >= turn_sequence)
            .collect();
        assert_eq!(received, complete);
        assert_eq!(
            complete
                .iter()
                .filter(|(_, frame)| frame.contains("RUN_FINISHED"))
                .count(),
            1,
        );
        let next = start(&writer, &parent, &current).await;
        let next_turn = next.conversation.active_turn.unwrap();
        for turn in [turn_sequence, next_turn] {
            let row = writer
                .agent_log
                .find_one(doc! {
                    "agent_id": current.id.as_str(), "turn_id": turn.to_string(), "seq_no": 1_i64,
                })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.get_i64("seq").unwrap(), i64::try_from(turn).unwrap());
        }
        client.database(&name).drop().await.unwrap();
    }
}
