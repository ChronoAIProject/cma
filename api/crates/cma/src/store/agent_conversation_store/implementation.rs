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
        || InterruptBindReject::RuntimeGeneration.when(
            current.conversation.runtime_generation != Some(mutation.runtime_generation)
                || mutation.agent.conversation.runtime_generation
                    != Some(mutation.runtime_generation),
        )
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
    use crate::store::sandbox_maintenance::mongo_integration_tests::fixture;
    use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxMutationGuard};
    use layer2_core::sandbox::{AgentMessageAssembly, AgentStatus, Sandbox};
    use mongodb::{options::ClientOptions, Client};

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
        let armed = admin.database("admin").run_command(doc! {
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
        let disarmed = admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"off",
            })
            .await
            .unwrap();
        assert!(disarmed.get_i32("count").unwrap() > armed.get_i32("count").unwrap());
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
            Some(next.clone())
        );
        let running = replica.get_agent(&current.id).await.unwrap().unwrap();
        let mut only = next.clone();
        only.update_id = "00000000-0000-4000-8000-000000000063".into();
        only.outcome.appended.clear();
        for _ in 0..2 {
            assert_eq!(
                replica
                    .commit_agent_message_update(
                        running.clone(),
                        Some(next.clone()),
                        only.clone(),
                        None
                    )
                    .await
                    .unwrap(),
                only.outcome
            );
        }
        let filter = doc! {"_id":running.id.as_str()};
        let advanced = replica
            .agents
            .update_one(
                filter.clone(),
                doc! {"$set":{"op_lease":{"op_fence":7_i64}}},
            )
            .await
            .unwrap();
        assert_eq!(advanced.modified_count, 1);
        assert_eq!(
            replica
                .commit_agent_message_update(
                    running.clone(),
                    Some(next.clone()),
                    only.clone(),
                    None
                )
                .await,
            Err(SandboxStoreError::Conflict),
        );
        replica
            .agents
            .update_one(filter, doc! {"$unset":{"op_lease":""}})
            .await
            .unwrap();
        super::super::checkpoint_authority_tests::anchor_and_historical(&replica, &running, &only)
            .await;
        let at = layer2_core::now_rfc3339();
        let mut ready = running.clone();
        ready
            .transition(AgentStatus::Ready, at.clone(), None)
            .unwrap();
        ready.conversation.active_turn = None;
        let turn_sequence = running.conversation.active_turn.unwrap();
        let close = self::mutation(
            &running,
            ready,
            &at,
            None,
            vec![AgentLogKind::TurnCompleted { turn_sequence }],
        );
        replica.commit_agent_conversation(close).await.unwrap();
        assert_eq!(
            replica
                .commit_agent_message_update(running.clone(), Some(next), only.clone(), None)
                .await,
            Err(SandboxStoreError::Conflict)
        );
        let terminal = replica.get_agent(&running.id).await.unwrap().unwrap();
        super::super::checkpoint_authority_tests::capacity_and_owner(replica, terminal, only).await;
        client.database(&name).drop().await.unwrap();
    }

    pub(in crate::store::agent_conversation_store) async fn reconnect(segmented: bool) {
        use crate::store::agent_log_store::{replay_fixture::replay_frames, seek_turn};
        use crate::store::sandbox_mongo_integration_tests::resource_access_tests;
        use crate::store::skill_result_test_support::{assert_format, enable_segments};
        use layer2_core::resource_access::ResourceTarget;
        use layer2_core::sandbox::store::SandboxStore;

        let (client, name) =
            crate::store::agent_log_segments::mongo_tests::fixtures::database("c6_resume").await;
        let (writer, target) = resource_access_tests::fixture(&client, &name).await;
        let ResourceTarget::Agent { agent_id } = target else {
            panic!("expected an Agent fixture");
        };
        let ready = writer.get_agent(&agent_id).await.unwrap().unwrap();
        let parent = writer
            .get_sandbox(&ready.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let other_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let successor = MongoSandboxStore::open(&other_client, &name).await.unwrap();
        let writer = writer.with_segment_adoption_enabled(segmented);
        if segmented {
            enable_segments(&writer, &ready).await;
        }
        let mut current = start(&writer, &parent, &ready).await;
        assert_format(&writer, &current.id, segmented).await;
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
            let publisher = if connection < 3 { &writer } else { &successor };
            publisher
                .commit_agent_conversation(update.clone())
                .await
                .unwrap();
            current = publisher.get_agent(&current.id).await.unwrap().unwrap();
            let frames =
                replay_frames(publisher.clone(), &current, after, Some(turn_sequence)).await;
            assert!(!frames.is_empty());
            assert!(frames
                .iter()
                .enumerate()
                .all(|(offset, (seq, _))| *seq == after + offset as u64 + 1));
            after = frames.last().unwrap().0;
            received.extend(frames);
        }
        assert_eq!(after, current.conversation.last_seq);
        let mut complete = replay_frames(writer.clone(), &current, 0, None).await;
        complete.retain(|(seq, _)| *seq >= turn_sequence);
        assert_eq!(received, complete);
        assert!(complete
            .iter()
            .any(|(_, unit)| unit.contains("fixture output Ω")));
        assert_eq!(
            complete
                .iter()
                .filter(|(_, frame)| frame.contains("RUN_FINISHED"))
                .count(),
            1,
        );
        let next = start(&writer, &parent, &current).await;
        let next_turn = next.conversation.active_turn.unwrap();
        for (turn, seq) in [(turn_sequence, after), (next_turn, next_turn)] {
            let row = seek_turn(&writer, &next, turn, seq - turn + 1)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.seq, seq);
        }
        if segmented {
            writer
                .agent_log
                .update_one(
                    doc! {"agent_id":next.id.as_str(), "seq":turn_sequence as i64},
                    doc! {"$set":{"record.kind.model":"altered-start"}},
                )
                .await
                .unwrap();
            assert!(matches!(
                seek_turn(&writer, &next, turn_sequence, after - turn_sequence + 1).await,
                Err(SandboxStoreError::SequenceConflict | SandboxStoreError::Corrupt(_))
            ));
        }
        client.database(&name).drop().await.unwrap();
    }
}
