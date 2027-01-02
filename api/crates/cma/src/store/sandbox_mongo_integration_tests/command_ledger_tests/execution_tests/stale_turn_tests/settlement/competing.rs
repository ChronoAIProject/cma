use super::*;
use crate::store::stale_turns::TurnReading;
use layer2_core::agent_ownership::{Authority, OwnershipStore};
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use layer3_adapter::{PromptResponse, TurnStopReason};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Race {
    Canonical,
    Checkpoint,
    Interrupt,
    ConfirmedStop { plain: bool },
    Successor,
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_partial_seal_loses_to_canonical_and_checkpoint_writers() {
    for race in [Race::Canonical, Race::Checkpoint] {
        Box::pin(exercise_settlement(
            true,
            EARLIER_ROWS,
            None,
            Some(race),
            true,
        ))
        .await;
    }
}

pub(super) struct Competition<'a> {
    pub client: &'a Client,
    pub peer: &'a Arc<MongoSandboxStore>,
    pub name: &'a str,
    pub scan: &'a StaleTurnStore,
    pub owner: &'a Arc<Authority>,
    pub proof: &'a StaleTurnSettlement,
    pub source: RuntimeOutputSource,
    pub budget_before: &'a mongodb::bson::Document,
}

impl Competition<'_> {
    pub(super) async fn run(self, race: Race, reading: &TurnReading) {
        let agent = &self.proof.snapshot().agent;
        let command = self.proof.command();
        let id = &command.receipt.envelope.command_id;
        let (store, owner) = match race {
            Race::Successor => {
                let store = Arc::new(
                    MongoSandboxStore::open(self.client, self.name)
                        .await
                        .unwrap()
                        .enable_agent_ownership("test-successor".into())
                        .await
                        .unwrap(),
                );
                let ownership = store.agent_ownership.as_ref().unwrap();
                let manager = OwnershipCoordinator::register(
                    ownership.clone(),
                    Member {
                        instance_id: "test-successor".into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://127.0.0.1:1".into(),
                        expires_at_ms: 0,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    },
                )
                .await
                .unwrap();
                ownership
                    .heartbeat(&self.owner.token.instance_id, true)
                    .await
                    .unwrap();
                ownership.release(&self.owner.token).await.unwrap();
                let successor = manager.acquire(&agent.id).await.unwrap().unwrap();
                assert!(successor.token.epoch > self.owner.token.epoch);
                assert!(self.owner.is_current());
                (store, successor)
            }
            _ => (self.peer.clone(), self.owner.clone()),
        };
        if race == Race::Canonical {
            self.complete(&store, &owner, TurnStopReason::EndTurn).await;
        }
        if race == Race::Checkpoint {
            let before = self.peer.get_agent(&agent.id).await.unwrap().unwrap();
            let (ack, _receiver) = tokio::sync::mpsc::channel(1);
            owner
                .run(
                    DurableAgentUpdateRecorder::new(store.clone()).record_update(
                        &agent.id,
                        self.proof.checkpoint().runtime_generation,
                        &mut AgentMessageAssembly::default(),
                        &ConversationUpdate::RuntimeOutput {
                            receipt: RuntimeOutputReceipt::new(self.source.clone(), ack),
                            update: None,
                        },
                        layer2_core::now_rfc3339(),
                    ),
                )
                .await
                .unwrap()
                .unwrap();
            let checkpoint = self
                .peer
                .agent_message_checkpoint(&agent.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(checkpoint.output.as_ref(), Some(&self.source));
            assert!(checkpoint.matches(&before));
            assert_eq!(
                self.peer.get_agent(&agent.id).await.unwrap().unwrap(),
                before
            );
        }
        if race == Race::Interrupt {
            let parent = self.proof.parent();
            let mut command_request = live_request(agent, parent, "stale-turn-interrupt");
            command_request.envelope.command = AgentCommand::Interrupt;
            command_request.envelope.request_fingerprint =
                AgentCommand::Interrupt.fingerprint().unwrap();
            command_request.response_id = None;
            command_request.queue_capacity = 8;
            let mut audit = super::super::super::super::audit_tests::personal_audit(agent, parent);
            audit.capability = layer2_core::resource_access::ResourceCapability::OperateAgent;
            audit.observations[0].capabilities = vec![audit.capability];
            command_request.admission_audit = Some(audit);
            let admitted = self
                .peer
                .reserve_targeted_control(TargetedControlReservation {
                    command: command_request,
                    target: TargetedResponse {
                        response_id: command.receipt.response_id.clone().unwrap(),
                        turn_sequence: agent.conversation.active_turn.unwrap(),
                    },
                    observed_agent_revision: agent.revision,
                    revision_policy: Default::default(),
                    agent_created_at: agent.created_at.clone(),
                    retry_deadline: None,
                })
                .await
                .unwrap();
            assert_eq!(admitted.record.status, AgentResponseStatus::Queued);
        }
        let result = self
            .owner
            .run(self.scan.settle(self.proof, reading))
            .await
            .unwrap();
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        let row = self
            .peer
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("stale_turn_publication"));
        if race == Race::Checkpoint {
            assert_eq!(
                self.peer.get_command(id).await.unwrap().unwrap().status,
                AgentResponseStatus::InProgress
            );
            return;
        }
        let after_refusal = self
            .peer
            .agent_log(&agent.id, agent.conversation.last_seq, 100)
            .await
            .unwrap();
        let (expected, stop_reason) = match race {
            Race::Canonical => (AgentResponseStatus::Completed, None),
            Race::Interrupt => (
                AgentResponseStatus::Cancelled,
                Some(TurnStopReason::Cancelled),
            ),
            Race::Successor => (
                AgentResponseStatus::Completed,
                Some(TurnStopReason::EndTurn),
            ),
            Race::Checkpoint | Race::ConfirmedStop { .. } => unreachable!(),
        };
        if let Some(stop_reason) = stop_reason {
            assert!(after_refusal.is_empty());
            assert_eq!(&budget_turn(self.peer, agent).await, self.budget_before);
            self.complete(&store, &owner, stop_reason).await;
        }
        owner
            .run(async {
                assert_eq!(store.reconcile_command(id).await.unwrap().status, expected);
            })
            .await
            .unwrap();
        let events = self
            .peer
            .agent_log(&agent.id, agent.conversation.last_seq, 100)
            .await
            .unwrap();
        let terminals: Vec<_> = events
            .iter()
            .filter_map(|entry| match entry.kind {
                AgentLogKind::TurnCompleted { .. } => Some(AgentResponseStatus::Completed),
                AgentLogKind::TurnInterrupted { .. } => Some(AgentResponseStatus::Cancelled),
                AgentLogKind::TurnFailed { .. } => Some(AgentResponseStatus::Failed),
                _ => None,
            })
            .collect();
        assert_eq!(terminals, [expected]);
        let mut settled = self.budget_before.clone();
        settled
            .get_document_mut("reservation")
            .unwrap()
            .insert("settled", true);
        assert_eq!(budget_turn(self.peer, agent).await, settled);
    }

    async fn complete(
        &self,
        store: &Arc<MongoSandboxStore>,
        owner: &Arc<Authority>,
        stop: TurnStopReason,
    ) {
        let agent = &self.proof.snapshot().agent;
        let (acks, _unused) = tokio::sync::mpsc::channel(1);
        owner
            .run(async {
                let recorder = DurableAgentUpdateRecorder::new(store.clone());
                let update = ConversationUpdate::RuntimeOutput {
                    receipt: RuntimeOutputReceipt::new(self.source.clone(), acks),
                    update: Some(
                        Box::new(ConversationUpdate::TurnEnded(PromptResponse::new(stop))).into(),
                    ),
                };
                assert!(
                    recorder
                        .record_update(
                            &agent.id,
                            1,
                            &mut AgentMessageAssembly::default(),
                            &update,
                            layer2_core::now_rfc3339(),
                        )
                        .await
                        .unwrap()
                        .turn_closed
                );
            })
            .await
            .unwrap();
    }
}

pub(super) async fn settle_with_unknown_commit(
    client: &Client,
    application: &str,
    scan: &StaleTurnStore,
    proof: &StaleTurnSettlement,
    reading: &TurnReading,
) {
    let admin = client.database("admin");
    let entries = |reply: mongodb::bson::Document| {
        reply
            .get_i64("count")
            .or_else(|_| reply.get_i32("count").map(i64::from))
            .unwrap()
    };
    let before = admin
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":5_i32},
            "data":{"failCommands":["commitTransaction"],"appName":application,
            "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired",
            "errmsg":"injected stale-turn commit ambiguity"}}
        })
        .await
        .unwrap();
    let result = scan.settle(proof, reading).await;
    let after = admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert_eq!(entries(after) - entries(before), 5);
    result.unwrap();
}

pub(super) async fn budget_turn(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> mongodb::bson::Document {
    let key = crate::store::budget::turn_key(agent, agent.conversation.active_turn.unwrap());
    store
        .model_budget
        .find_one(doc! {"_id": key})
        .await
        .unwrap()
        .unwrap()
        .get_document("record")
        .unwrap()
        .clone()
}
