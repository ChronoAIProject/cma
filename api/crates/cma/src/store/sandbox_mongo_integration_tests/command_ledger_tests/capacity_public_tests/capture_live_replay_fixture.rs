use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;

pub(super) struct ReplayFixture {
    pub(super) client: Client,
    pub(super) name: String,
    connection: String,
    store: Arc<MongoSandboxStore>,
    pub(super) agent: Agent,
    execution: Arc<crate::commands::ResourceCommandExecution>,
    sends: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) submitter: Router,
    pub(super) reader: Router,
    pub(super) source: Arc<ReplayCapture>,
    pub(super) failures: Arc<TraceMutex<Vec<ReplayReadFailure>>>,
}

impl ReplayFixture {
    pub(super) async fn open(indexed: bool, allow_advance: bool) -> Self {
        let failures = Arc::new(TraceMutex::new(Vec::new()));
        let (client, name) = database("live_indexed_replay").await;
        let (store, agent, _, execution, authority, sends) = composed_with_history(
            &client,
            &name,
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            active_sandbox("sbx_commands"),
            Some((100, true)),
        )
        .await;
        let connection = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let (submitter, _) = Self::open_router(
            &connection,
            &name,
            &authority,
            &failures,
            indexed,
            allow_advance,
        )
        .await;
        let (reader, source) = Self::open_router(
            &connection,
            &name,
            &authority,
            &failures,
            indexed,
            allow_advance,
        )
        .await;
        Self {
            client,
            name,
            connection,
            store,
            agent,
            execution,
            sends,
            submitter,
            reader,
            source,
            failures,
        }
    }

    async fn open_router(
        connection: &str,
        name: &str,
        authority: &Arc<Authority>,
        failures: &Arc<TraceMutex<Vec<ReplayReadFailure>>>,
        indexed: bool,
        allow_advance: bool,
    ) -> (Router, Arc<ReplayCapture>) {
        let client = Client::with_uri_str(connection).await.unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, name)
                .await
                .unwrap()
                .with_fleet_log_percentage(100)
                .with_bounded_response_reads(true),
        );
        let source = Arc::new(ReplayCapture {
            gate: CaptureBarrier {
                store: store.clone(),
                indexed,
                gate: Mutex::new(None),
            },
            allow_advance,
        });
        (
            router(store, authority.clone(), source.clone(), failures.clone()),
            source,
        )
    }

    pub(super) async fn dispatch(&self, command: &AgentCommandId) -> Arc<MongoSandboxStore> {
        let client = Client::with_uri_str(&self.connection).await.unwrap();
        let writer = Arc::new(
            MongoSandboxStore::open(&client, &self.name)
                .await
                .unwrap()
                .prepare_bounded_admission(std::slice::from_ref(&self.agent.id))
                .await
                .unwrap(),
        );
        AgentCommandWorker::new(
            self.store.clone(),
            self.execution.clone(),
            "live-replay-worker".into(),
        )
        .unwrap()
        .run_one(command)
        .await
        .unwrap();
        if self.source.gate.indexed {
            let active = self.store.get_agent(&self.agent.id).await.unwrap().unwrap();
            super::super::super::super::runtime_loss_budget::adopt(
                &self.store,
                &active,
                AgentLogKind::ModeChanged {
                    mode: "fixture-mode".into(),
                },
            )
            .await;
        }
        writer
    }

    pub(super) async fn assert_settled(
        &self,
        writer: &MongoSandboxStore,
        before: &Agent,
        expected: &str,
    ) {
        let durable = writer
            .agent_log(
                &self.agent.id,
                before.conversation.last_seq,
                layer2_core::sandbox::store::MAX_PAGE_SIZE,
            )
            .await
            .unwrap();
        let final_messages: Vec<_> = durable
            .iter()
            .filter_map(|row| match &row.kind {
                AgentLogKind::AgentMessage { content } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(final_messages, [expected]);
        assert_eq!(
            durable
                .iter()
                .filter_map(|row| match row.kind {
                    AgentLogKind::TurnCompleted { turn_sequence } => Some(turn_sequence),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [before.conversation.active_turn.unwrap()]
        );
        let after = writer.get_agent(&self.agent.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Ready);
        assert_eq!(after.conversation.active_turn, None);
        assert_eq!(self.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
