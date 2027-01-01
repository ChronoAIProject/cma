//! What follows the end of a launch grant, on a real replica set: the
//! rounds every replica runs, the interrupt of the turn a grant started,
//! and the answer to an approval that arrives after the grant has ended.
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::store::guild_launch::{MongoGuildLaunchEndingStore, ARCHIVE_TODOS};
use cma_trigger::guild_shares::launch::{
    GuildArchiveTodo, GuildLaunchEnding, GuildLaunchEndingRound, GuildLaunchEndingStore,
    GuildLaunchGrantId, GuildLaunchScan, GuildLaunchUseStore, ARCHIVE_TODO_SECONDS, REFUSALS_KEPT,
    REFUSAL_KEPT_SECONDS, ROUND_ROWS,
};
use layer2_core::guild_shares::GuildShareError;
use layer2_core::sandbox::agent_io::{
    ControlRevisionPolicy, TargetedControlReservation, TargetedResponse,
};
use layer2_core::sandbox::{store::AgentConversationStore, AgentApprovalDecision};
use layer3_adapter::{
    ConversationInput, PermissionLocator, PermissionRequest, RequestPermissionRequest,
    ToolCallUpdate, ToolCallUpdateFields,
};

/// What the runtime was sent, in order.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<&'static str>>>);

impl Heard {
    fn sender(&self) -> ConversationInputSender {
        let heard = self.0.clone();
        ConversationInputSender::spawn(8, move |input| {
            let kind = match input {
                ConversationInput::Cancel => "cancel",
                ConversationInput::PermissionAnswer { .. } => "answer",
                _ => "prompt",
            };
            heard.lock().unwrap().push(kind);
            async { Ok(()) }
        })
    }

    fn all(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
}

/// A world whose runtime can be interrupted and tells what it was sent.
async fn hearing(prefix: &str, policy: GuildLaunchPolicy) -> (World, Heard) {
    let heard = Heard::default();
    let controls = [RuntimeCapability::Interrupt];
    let world = World::heard(prefix, policy, &controls, Some(heard.sender())).await;
    (world, heard)
}

fn met(uses: usize, active: usize, stopping: usize) -> GuildLaunchEndingRound {
    GuildLaunchEndingRound {
        uses,
        active,
        stopping,
        ..GuildLaunchEndingRound::default()
    }
}

impl Process {
    /// The rounds as this process runs them, with no approval wait
    /// configured.
    fn ending(&self) -> GuildLaunchEnding {
        self.ending_within(None)
    }

    /// The rounds as this process runs them when a turn begun under a grant
    /// may wait `approval_wait` for one approval.
    fn ending_within(&self, approval_wait: Option<Duration>) -> GuildLaunchEnding {
        GuildLaunchEnding::new(
            self.launches.clone(),
            Arc::new(self.store.guild_launch_ending()),
            self.store.clone(),
            approval_wait,
        )
    }
}

/// The records as rounds would find them if they looked only at endings
/// already in progress: no active grant is ever read.
struct OnlyStopping(MongoGuildLaunchEndingStore);

#[async_trait::async_trait]
impl GuildLaunchEndingStore for OnlyStopping {
    async fn stopping(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
        self.0.stopping(after, limit).await
    }

    async fn active(
        &self,
        _: Option<&str>,
        _: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
        Ok(GuildLaunchScan {
            rows: Vec::new(),
            unreadable: 0,
            next: None,
        })
    }

    async fn open_uses(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchUse>, GuildShareError> {
        self.0.open_uses(after, limit).await
    }

    async fn exhaust(&self, grant: &GuildLaunchGrant, total: u32) -> Result<(), GuildShareError> {
        self.0.exhaust(grant, total).await
    }

    async fn owe(&self, todo: &GuildArchiveTodo) -> Result<(), GuildShareError> {
        self.0.owe(todo).await
    }

    async fn finish(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError> {
        self.0.finish(id).await
    }
}

impl World {
    /// Admits `key` and lets a worker begin its turn.
    async fn run(&self, key: &str) -> (GuildLaunchUse, AdmittedAgentCommand, u64) {
        let admitted = self.admit(key).await.unwrap();
        let waiting = self.command(&admitted).await;
        self.process.work("replica-one", &waiting).await;
        let command = self.command(&admitted).await;
        let turn = self.agent_now().await.conversation.active_turn.unwrap();
        assert_eq!(command.work.dispatch.as_ref().unwrap().turn_sequence, turn);
        (admitted, command, turn)
    }

    /// The running turn ends as the runtime reports it, and the command
    /// that began it settles.
    async fn turn_ends(
        &self,
        command: &AdmittedAgentCommand,
        reason: TurnStopReason,
    ) -> AgentResponseStatus {
        let store = &self.process.store;
        let generation = self.agent_now().await.conversation.runtime_generation;
        DurableAgentUpdateRecorder::new(store.clone())
            .record_update(
                &self.agent.id,
                generation.unwrap(),
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::TurnEnded(PromptResponse::new(reason)),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        store
            .reconcile_command(&command.receipt.envelope.command_id)
            .await
            .unwrap()
            .status
    }

    /// Every interrupt recorded under the grant's own authority.
    async fn stops(&self) -> Vec<AdmittedAgentCommand> {
        use futures_util::TryStreamExt;
        let authority = self.grant.command_authority().authority_id;
        let rows: Vec<Document> = self
            .process
            .store
            .agent_commands
            .find(doc! {AUTHORITY: authority})
            .sort(doc! {"agent_order": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        rows.iter()
            .map(|row| crate::store::agent_commands::records::read(row).unwrap())
            .filter(|command| command.receipt.envelope.command == AgentCommand::Interrupt)
            .collect()
    }

    async fn todos(&self) -> Vec<Document> {
        use futures_util::TryStreamExt;
        self.database
            .collection::<Document>(ARCHIVE_TODOS)
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    }

    /// How the grant ended and how far its ending has come, as stored.
    async fn ended(&self) -> Option<(String, String)> {
        let row = self.grant_row().await;
        let end = row.get_document("end").ok()?;
        assert_eq!(row.get_str("state").unwrap(), "ended");
        Some((
            end.get_str("reason").unwrap().to_owned(),
            end.get_str("phase").unwrap().to_owned(),
        ))
    }

    /// What the owner reads of the grant's runs.
    async fn uses(&self) -> Vec<GuildLaunchUse> {
        let (share, grant) = (&self.share.share_id, &self.grant.grant_id);
        self.grants
            .uses(&self.owner, share, grant, None, 100)
            .await
            .unwrap()
    }

    async fn revoke(&self) {
        let (share, grant) = (&self.share.share_id, &self.grant.grant_id);
        self.grants.revoke(&self.owner, share, grant).await.unwrap();
        assert_eq!(
            self.ended().await,
            Some(("revoked".into(), "stopping".into()))
        );
    }

    /// A control aimed at the turn `target` began, built against the
    /// records as they stand: the owner's own, or under `grant`'s authority
    /// exactly as the rounds would record it.
    async fn control(
        &self,
        key: &str,
        command: AgentCommand,
        target: &AdmittedAgentCommand,
        grant: Option<&GuildLaunchGrant>,
    ) -> TargetedControlReservation {
        let agent = self.agent_now().await;
        let mut request = self.owner_request(key, command).await;
        request.queue_capacity = MAX_COMMAND_QUEUE_CAPACITY;
        if let Some(grant) = grant {
            request.envelope.actor = AgentActor::Api {
                subject: self.agent.owner.clone(),
                delegation_id: None,
            };
            request.envelope.source.kind = AgentSourceKind::Api;
            request.envelope.authorization = grant.command_authority();
        }
        let interrupt = request.envelope.command == AgentCommand::Interrupt;
        TargetedControlReservation {
            command: request,
            target: TargetedResponse {
                response_id: target.receipt.response_id.clone().unwrap(),
                turn_sequence: target.work.dispatch.as_ref().unwrap().turn_sequence,
            },
            observed_agent_revision: agent.revision,
            revision_policy: if interrupt {
                ControlRevisionPolicy::PublicCancel
            } else {
                ControlRevisionPolicy::Exact
            },
            agent_created_at: agent.created_at.clone(),
            retry_deadline: None,
        }
    }

    /// The running turn asks its owner whether it may go on with a call.
    async fn asks(&self, approval: &str) {
        let generation = self.agent_now().await.conversation.runtime_generation;
        DurableAgentUpdateRecorder::new(self.process.store.clone())
            .record_update(
                &self.agent.id,
                generation.unwrap(),
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::Asked(PermissionRequest {
                    id: approval.into(),
                    locator: Some(PermissionLocator::new("runtime-locator")),
                    request: RequestPermissionRequest::new(
                        "conversation",
                        ToolCallUpdate::new("call", ToolCallUpdateFields::new().title("Run it")),
                        vec![],
                    ),
                }),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        assert_eq!(self.pending().await, vec![approval.to_owned()]);
    }

    /// The approvals the Agent still waits on.
    async fn pending(&self) -> Vec<String> {
        let store = self.process.store.as_ref();
        AgentConversationStore::pending_agent_approvals(store, &self.agent.id)
            .await
            .unwrap()
            .into_iter()
            .filter_map(|entry| match entry.kind {
                AgentLogKind::ApprovalRequested { approval_id, .. } => Some(approval_id),
                _ => None,
            })
            .collect()
    }
}

fn done(reason: &str) -> Option<(String, String)> {
    Some((reason.into(), "done".into()))
}

fn stopping(reason: &str) -> Option<(String, String)> {
    Some((reason.into(), "stopping".into()))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_ended_grant_stops_the_turn_it_started_and_reads_as_stopping_until_that_turn_ends() {
    let (world, heard) = hearing("guild_end_stop", limits(5, 20)).await;
    let (started, command, turn) = world.run("run-1").await;
    assert_eq!(heard.all(), ["prompt"]);
    let replica = world.restarted(world.policy).await;
    let (first, second) = (world.process.ending(), replica.ending());

    // A grant in force is read and left alone, and so is its turn.
    assert_eq!(first.round().await, met(1, 1, 0));
    assert_eq!(world.ended().await, None);
    assert!(world.stops().await.is_empty());
    assert!(world.todos().await.is_empty());

    // The owner revokes. Two replicas take up the ending at once: one
    // request to stop and one notice, whoever wrote them.
    world.revoke().await;
    let (one, two) = tokio::join!(first.round(), second.round());
    assert_eq!((one.stopping, two.stopping), (1, 1));
    second.round().await;
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    let stop = &stops[0];
    assert_eq!(stop.target_turn, Some(turn));
    assert_eq!(
        stop.receipt.envelope.authorization,
        world.grant.command_authority()
    );
    assert_eq!(world.todos().await.len(), 1);
    // The request is on record. The turn has not been told and has not
    // stopped: the grant reads as stopping and its run as started.
    assert_eq!(heard.all(), ["prompt"]);
    assert_eq!(world.ended().await, stopping("revoked"));
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));

    // A worker of either replica delivers it, judged by the grant's records.
    replica.work("replica-two", stop).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    // Delivered is not stopped. However many rounds pass, the grant stays
    // as it is until the turn itself has ended, and nothing is asked twice.
    for _ in 0..2 {
        first.round().await;
        second.round().await;
        assert_eq!(world.ended().await, stopping("revoked"));
        assert_eq!(world.stops().await.len(), 1);
        assert_eq!(world.todos().await.len(), 1);
    }
    // From the grant the owner reaches the run, its command, its response
    // and the turn it began.
    let uses = world.uses().await;
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].use_id, started.use_id);
    assert_eq!(uses[0].state, GuildLaunchUseState::Started);
    assert_eq!(
        uses[0].command_id.as_ref(),
        Some(&command.receipt.envelope.command_id)
    );
    assert_eq!(uses[0].response_id, command.receipt.response_id);
    assert_eq!(uses[0].turn_sequence, Some(turn));

    // The runtime reports the turn cancelled. Only now is the run stopped
    // and the ending complete.
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(second.round().await.deferred, 0);
    let uses = world.uses().await;
    assert_eq!(uses[0].state, GuildLaunchUseState::Stopped);
    assert!(uses[0].settled_at.is_some());
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await.len(), 1);
    // The start stays counted, nothing else began, nothing else was sent.
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(world.agent_now().await.conversation.active_turn, None);
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(world.stops().await.len(), 1);
    assert_eq!(first.round().await, met(0, 0, 0));
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_rounds_end_a_grant_that_still_reads_active_after_its_share_moved_on_and_stop_its_turn()
{
    let (world, heard) = hearing("guild_end_moved", limits(5, 20)).await;
    let (_, command, turn) = world.run("run-1").await;
    // The records no correct writer leaves: the share stands at a later
    // version and the grant was not ended with it. Its turn is running.
    world
        .write(
            SHARES,
            world.share.share_id.as_str(),
            doc! {"$inc": {"mapping_version": 1_i64}},
        )
        .await;
    let share = world.row(SHARES, world.share.share_id.as_str()).await;
    let grant = world.grant_row().await;
    assert_eq!(share.get_i64("mapping_version").unwrap(), 2);
    assert_eq!(grant.get_i64("mapping_version").unwrap(), 1);
    assert_eq!(grant.get_str("state").unwrap(), "active");
    assert!(!grant.contains_key("end"));
    let use_row = &world.use_rows().await[0];
    assert_eq!(use_row.get_str("state").unwrap(), "started");
    assert_eq!(use_row.get_i64("turn_sequence").unwrap(), turn as i64);
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
    // A scan of endings in progress does not contain this grant, and
    // rounds that looked only there leave it and its turn as they are.
    let store = world.process.store.guild_launch_ending();
    let in_progress = store.stopping(None, ROUND_ROWS).await.unwrap();
    assert_eq!((in_progress.rows.len(), in_progress.unreadable), (0, 0));
    let narrow = GuildLaunchEnding::new(
        world.process.launches.clone(),
        Arc::new(OnlyStopping(store)),
        world.process.store.clone(),
        None,
    );
    for _ in 0..2 {
        assert_eq!(narrow.round().await, met(1, 0, 0));
    }
    assert_eq!(world.ended().await, None);
    assert!(world.stops().await.is_empty());
    assert!(world.todos().await.is_empty());
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));

    let ending = world.process.ending();
    let round = ending.round().await;
    assert_eq!((round.active, round.stopping, round.deferred), (1, 1, 0));
    assert_eq!(world.ended().await, stopping("share_changed"));
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].target_turn, Some(turn));
    world.process.work("replica-one", &stops[0]).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );
    ending.round().await;
    let uses = world.uses().await;
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].state, GuildLaunchUseState::Stopped);
    assert_eq!(world.ended().await, done("share_changed"));
    assert_eq!(world.todos().await.len(), 1);
    // The count is as it was and no other turn began.
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(world.agent_now().await.conversation.active_turn, None);
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_grants_authority_never_reaches_a_turn_of_the_owners() {
    // Guild's turn finished by itself and the owner began one of their own
    // before any round ran.
    let (world, heard) = hearing("guild_end_owner_turn", limits(5, 20)).await;
    let store = &world.process.store;
    let (_, command, turn) = world.run("run-1").await;
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::EndTurn).await,
        AgentResponseStatus::Completed
    );
    let own = world.owner_request("own-message", AgentCommand::message("Mine."));
    let own = record(store.reserve_command(own.await).await.unwrap());
    world.process.work("replica-one", &own).await;
    let own = store
        .get_command(&own.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    let mine = world.agent_now().await.conversation.active_turn.unwrap();
    assert_ne!(mine, turn);
    assert_eq!(heard.all(), ["prompt", "prompt"]);

    world.revoke().await;
    let ending = world.process.ending();
    let round = ending.round().await;
    assert_eq!((round.stopping, round.deferred), (1, 0));
    // The run settles as finished; there is nothing of the grant's to stop.
    assert_eq!(world.uses().await[0].state, GuildLaunchUseState::Ended);
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await.len(), 1);
    assert!(world.stops().await.is_empty());
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(mine));
    assert_eq!(heard.all(), ["prompt", "prompt"]);

    // Asked for outright, an interrupt under the grant's authority is not
    // admitted against the owner's turn.
    let before = world.commands().await;
    let grant = Some(&world.grant);
    let aimed = world.control("stop-owner", AgentCommand::Interrupt, &own, grant);
    assert_eq!(
        store
            .reserve_targeted_control(aimed.await)
            .await
            .unwrap_err(),
        CommandLedgerError::NotAdmissible
    );
    assert_eq!(world.commands().await, before);
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(mine));
    world.discard().await;

    // While Guild's own turn runs, the grant's authority still controls
    // one thing only.
    let (world, heard) = hearing("guild_end_reach", limits(5, 20)).await;
    let store = &world.process.store;
    let (_, command, turn) = world.run("run-1").await;
    let before = world.commands().await;
    let grant = Some(&world.grant);
    let mut other = world.grant.clone();
    other.grant_id = layer2_core::guild_shares::launch::GuildLaunchGrantId::generate();
    let steer = AgentCommand::Steer {
        input: AgentInput::text("Do something else."),
    };
    // Not steering, and not an interrupt under another grant's authority.
    for refused in [
        world.control("steer", steer, &command, grant).await,
        world
            .control("foreign", AgentCommand::Interrupt, &command, Some(&other))
            .await,
    ] {
        assert_eq!(
            store.reserve_targeted_control(refused).await.unwrap_err(),
            CommandLedgerError::NotAdmissible
        );
    }
    assert_eq!(world.commands().await, before);
    // A grant in force stops nothing: an interrupt recorded under it is
    // refused where it is judged, and the runtime never hears of it.
    let early = world.control("early", AgentCommand::Interrupt, &command, grant);
    let early = store.reserve_targeted_control(early.await).await.unwrap();
    world.process.work("replica-one", &early.record).await;
    let refused = store
        .get_command(&early.record.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.unwrap().code,
        CommandFailureCode::AuthorityRevoked
    );
    assert_eq!(heard.all(), ["prompt"]);
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
    assert_eq!(world.ended().await, None);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_rounds_end_an_expired_grant_refuse_what_waited_and_leave_one_plain_notice() {
    let (world, heard) = hearing("guild_end_expired", limits(5, 20)).await;
    let waiting = world.admit("run-1").await.unwrap();
    // Its time runs out while the command waits for a worker.
    world
        .write_grant(doc! {"granted_at": at(-7200), "expires_at": at(-1)})
        .await;
    let ending = world.process.ending();
    let round = ending.round().await;
    assert_eq!((round.uses, round.active, round.stopping), (1, 1, 1));
    assert_eq!(round.deferred, 0);

    // The command was refused where it waited: no worker took it, nothing
    // was sent and nothing counted.
    let refused = world.command(&waiting).await;
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.unwrap().code,
        CommandFailureCode::AuthorityRevoked
    );
    assert_eq!(refused.work.dispatch, None);
    assert_eq!(heard.all(), Vec::<&str>::new());
    assert_eq!(world.counted().await, (0, 0));
    let uses = world.uses().await;
    assert_eq!(uses[0].state, GuildLaunchUseState::Refused);
    assert_eq!(uses[0].refusal.as_deref(), Some("authority_revoked"));
    assert_eq!(world.ended().await, done("expired"));
    assert!(world.stops().await.is_empty());

    // The notice says which share of which Guild workspace is to be
    // archived and when it was owed. It names no owner and no Agent, and
    // it is deleted thirty days after it was owed.
    let todos = world.todos().await;
    assert_eq!(todos.len(), 1);
    let todo = &todos[0];
    let mut fields: Vec<_> = todo.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "_id",
            "document_schema_version",
            "expire_at",
            "guild_workspace_id",
            "owed_at",
            "share_id",
            "state"
        ]
    );
    assert_eq!(todo.get_str("_id").unwrap(), world.grant.grant_id.as_str());
    assert_eq!(
        todo.get_str("share_id").unwrap(),
        world.share.share_id.as_str()
    );
    assert_eq!(todo.get_str("guild_workspace_id").unwrap(), WORKSPACE);
    assert_eq!(todo.get_str("state").unwrap(), "archived");
    let owed = layer2_core::seconds_from_rfc3339(todo.get_str("owed_at").unwrap()).unwrap();
    let expires = todo.get_datetime("expire_at").unwrap().timestamp_millis();
    assert_eq!(expires / 1000, (owed + ARCHIVE_TODO_SECONDS) as i64);
    let text = format!("{todo:?}");
    assert!(!text.contains(world.agent.owner.as_str()), "{text}");
    assert!(!text.contains(world.agent.id.as_str()), "{text}");

    // It never reads as active again, and nothing starts under it.
    let late = world.admit("run-2").await.unwrap();
    assert_eq!(late.state, GuildLaunchUseState::Refused);
    assert_eq!(ending.round().await, met(0, 0, 0));
    assert_eq!(world.ended().await, done("expired"));
    assert_eq!(world.todos().await, todos);
    assert_eq!(world.commands().await, 1);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_grant_that_took_every_start_ends_after_its_last_run_and_stops_nothing() {
    let (world, heard) = hearing("guild_end_exhausted", limits(5, 1)).await;
    let (_, command, turn) = world.run("run-1").await;
    assert_eq!(world.counted().await, (1, 1));
    let ending = world.process.ending();

    // The last start is taken and its turn is running: the grant stands,
    // and a round asks nothing of the turn.
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert_eq!(world.ended().await, None);
    assert!(world.stops().await.is_empty());
    assert!(world.todos().await.is_empty());
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
    // Ending it for that reason is refused while anything was admitted
    // since the grant was read.
    let store = world.process.store.guild_launch_ending();
    let mut stale = world
        .process
        .store
        .guild_launch_grants()
        .get(&world.grant.grant_id)
        .await
        .unwrap()
        .unwrap();
    stale.admission_fence -= 1;
    store.exhaust(&stale, 1).await.unwrap();
    assert_eq!(world.ended().await, None);

    // The turn finishes by itself. Only then does the grant end.
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::EndTurn).await,
        AgentResponseStatus::Completed
    );
    let round = ending.round().await;
    assert_eq!((round.uses, round.active, round.stopping), (1, 1, 1));
    assert_eq!(round.deferred, 0);
    assert_eq!(world.uses().await[0].state, GuildLaunchUseState::Ended);
    assert_eq!(world.ended().await, done("exhausted"));
    assert_eq!(world.todos().await.len(), 1);
    assert_eq!(world.todos().await[0].get_str("state").unwrap(), "archived");
    assert!(world.stops().await.is_empty());
    assert_eq!(heard.all(), ["prompt"]);
    assert_eq!(world.counted().await, (1, 1));
    world.discard().await;

    // A total lowered below what was already used ends it the same way.
    let (world, heard) = hearing("guild_end_lowered", limits(5, 20)).await;
    let (_, command, _) = world.run("run-1").await;
    world.turn_ends(&command, TurnStopReason::EndTurn).await;
    assert_eq!(world.process.ending().round().await, met(1, 1, 0));
    assert_eq!(world.ended().await, None);
    let lowered = world.restarted(limits(5, 1)).await;
    let round = lowered.ending().round().await;
    assert_eq!((round.active, round.stopping, round.deferred), (1, 1, 0));
    assert_eq!(world.ended().await, done("exhausted"));
    assert_eq!(world.todos().await.len(), 1);
    assert_eq!(heard.all(), ["prompt"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_approval_answered_after_the_grant_ended_does_not_let_the_call_run() {
    for late in [false, true] {
        let (world, heard) = hearing("guild_end_approval", limits(5, 20)).await;
        let store = &world.process.store;
        let (_, command, turn) = world.run("run-1").await;
        world.asks("approval-1").await;
        let allow = AgentCommand::AnswerApproval {
            approval_id: "approval-1".into(),
            decision: AgentApprovalDecision::Allow,
        };
        // The grant's own authority answers no approval, ever.
        let grant = Some(&world.grant);
        let under_grant = world.control("grant-answer", allow.clone(), &command, grant);
        assert_eq!(
            store
                .reserve_targeted_control(under_grant.await)
                .await
                .unwrap_err(),
            CommandLedgerError::NotAdmissible
        );
        if late {
            world.revoke().await;
        }
        // The owner answers through their own sign-in.
        let answer = world.control("owner-answer", allow, &command, None).await;
        let answer = store.reserve_targeted_control(answer).await.unwrap();
        world.process.work("replica-one", &answer.record).await;
        let answered = || async {
            let id = &answer.record.receipt.envelope.command_id;
            store.get_command(id).await.unwrap().unwrap()
        };
        if !late {
            // While the grant stands the answer reaches the runtime.
            assert_eq!(heard.all(), ["prompt", "answer"]);
            assert_eq!(world.pending().await, Vec::<String>::new());
            world.discard().await;
            continue;
        }
        // After it ended the answer is refused for good. It is not
        // recorded and not sent: the call still waits.
        let refused = answered().await;
        assert_eq!(refused.status, AgentResponseStatus::Failed);
        assert_eq!(
            refused.work.failure.map(|failure| failure.code),
            Some(CommandFailureCode::AuthorityRevoked)
        );
        assert_eq!(refused.work.dispatch, None);
        assert_eq!(heard.all(), ["prompt"]);
        assert_eq!(world.pending().await, vec!["approval-1".to_owned()]);
        assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
        // The turn is stopped instead. The refused answer is not in its way.
        let ending = world.process.ending();
        ending.round().await;
        let stops = world.stops().await;
        assert_eq!(stops.len(), 1);
        world.process.work("replica-one", &stops[0]).await;
        assert_eq!(heard.all(), ["prompt", "cancel"]);
        assert_eq!(
            world.turn_ends(&command, TurnStopReason::Cancelled).await,
            AgentResponseStatus::Cancelled
        );
        ending.round().await;
        assert_eq!(world.uses().await[0].state, GuildLaunchUseState::Stopped);
        assert_eq!(world.ended().await, done("revoked"));
        // Tried again once the turn is gone, the answer still goes nowhere.
        world.process.work("replica-one", &answer.record).await;
        assert_eq!(answered().await.status, AgentResponseStatus::Failed);
        assert_eq!(heard.all(), ["prompt", "cancel"]);
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_stop_that_was_lost_is_asked_again_later_and_one_that_was_delivered_is_not() {
    let (world, heard) = hearing("guild_end_reask", limits(5, 20)).await;
    let store = &world.process.store;
    let (_, command, turn) = world.run("run-1").await;
    world.revoke().await;
    let ending = world.process.ending();
    // The grant as if it had ended `seconds` ago.
    let records = &world;
    let ended_ago =
        |seconds: i64| async move { records.write_grant(doc! {"end.at": at(-seconds)}).await };

    // An end still to come by the clock counts as just now, so the first
    // stretch lasts however slowly this test runs.
    ended_ago(-3600).await;
    ending.round().await;
    let first = world.stops().await;
    assert_eq!(first.len(), 1);
    // The request is lost: no worker took it before its time in the queue
    // ran out.
    cma_core_store::agent_command_worker_store::AgentCommandWorkerStore::reject_unclaimed_command(
        store.as_ref(),
        &first[0].receipt.envelope.command_id,
        first[0].revision,
        CommandFailureCode::QueueTimeout,
        at(3600),
    )
    .await
    .unwrap();
    // Nothing more is asked in the same stretch of time, and the grant
    // goes on reading as stopping.
    for _ in 0..2 {
        ending.round().await;
        assert_eq!(world.stops().await.len(), 1);
        assert_eq!(world.ended().await, stopping("revoked"));
    }
    // A stretch later it is asked again, once, and this one is delivered.
    ended_ago(100).await;
    for _ in 0..2 {
        assert_eq!(ending.round().await.deferred, 0);
    }
    let stops = world.stops().await;
    assert_eq!(stops.len(), 2, "{stops:?}");
    assert_eq!(stops[1].target_turn, Some(turn));
    assert_eq!(heard.all(), ["prompt"]);
    world.process.work("replica-one", &stops[1]).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    // A delivered request is not repeated, however long the turn takes.
    ended_ago(3600).await;
    for _ in 0..2 {
        ending.round().await;
        assert_eq!(world.stops().await.len(), 2);
        assert_eq!(world.ended().await, stopping("revoked"));
    }
    world.turn_ends(&command, TurnStopReason::Cancelled).await;
    ending.round().await;
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await.len(), 1);
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_ending_goes_on_from_the_records_after_any_step() {
    let (world, heard) = hearing("guild_end_resume", limits(5, 20)).await;
    let (_, command, _) = world.run("run-1").await;
    world.revoke().await;
    // Each round is run by a process that knows nothing of the last one.
    let next = || async { world.restarted(world.policy).await.ending().round().await };

    // The request to stop was recorded and the process died before the
    // notice: the next one records the notice and asks nothing again.
    next().await;
    assert_eq!(world.stops().await.len(), 1);
    let notice = world.todos().await;
    assert_eq!(notice.len(), 1);
    let todos = world.database.collection::<Document>(ARCHIVE_TODOS);
    todos.delete_many(doc! {}).await.unwrap();
    next().await;
    assert_eq!(world.stops().await.len(), 1);
    assert_eq!(world.todos().await.len(), 1);
    let notice = world.todos().await;

    // The turn ended and the run was settled, and the process died before
    // marking the ending complete: the next one completes it and leaves
    // the notice it found.
    world
        .process
        .work("replica-one", &world.stops().await[0])
        .await;
    world.turn_ends(&command, TurnStopReason::Cancelled).await;
    next().await;
    assert_eq!(world.ended().await, done("revoked"));
    world.write_grant(doc! {"end.phase": "stopping"}).await;
    next().await;
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await, notice);
    assert_eq!(world.stops().await.len(), 1);
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(world.counted().await, (1, 1));
    world.discard().await;
}

/// Every command a client sent the server since it was last asked, by name
/// and collection.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<(String, String)>>>);

impl Asked {
    /// A process over the world's records whose every request is kept.
    async fn process(&self, world: &World) -> Process {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let seen = self.0.clone();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                let collection = event
                    .command
                    .get_str(&event.command_name)
                    .unwrap_or_default();
                seen.lock()
                    .unwrap()
                    .push((event.command_name.clone(), collection.to_owned()));
            }
        }));
        let client = Client::with_options(options).unwrap();
        let process = Process::open(&client, &world.name, &world.agent, world.policy).await;
        self.taken();
        process
    }

    fn taken(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_round_with_nothing_to_end_asks_the_database_three_things() {
    let world = World::new("guild_end_idle", limits(5, 20)).await;
    let asked = Asked::default();
    let ending = asked.process(&world).await.ending();
    let find = |collection: &str| ("find".to_owned(), collection.to_owned());
    let scans = vec![find(USES), find(GRANTS), find(GRANTS)];

    // A grant in force costs reads only: the three scans, the clock and
    // its share. Nothing is written and no transaction is opened.
    assert_eq!(ending.round().await, met(0, 1, 0));
    let in_force = asked.taken();
    assert_eq!(in_force[..1], scans[..1]);
    let writes = [
        "insert",
        "update",
        "delete",
        "findAndModify",
        "commitTransaction",
    ];
    assert!(
        in_force
            .iter()
            .all(|(name, _)| !writes.contains(&name.as_str())),
        "{in_force:?}"
    );
    assert!(in_force.len() <= 8, "{in_force:?}");

    // With no grant in force and no ending in progress, a round is the
    // three scans, each of an index that holds nothing, and no more.
    world.revoke().await;
    assert_eq!(ending.round().await, met(0, 0, 1));
    assert_eq!(world.ended().await, done("revoked"));
    asked.taken();
    for _ in 0..3 {
        assert_eq!(ending.round().await, met(0, 0, 0));
        assert_eq!(asked.taken(), scans);
    }
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn records_that_cannot_be_read_hold_up_nothing_and_a_round_takes_a_bounded_number() {
    let (world, _) = hearing("guild_end_bounded", limits(5, 20)).await;
    let grants = world.database.collection::<Document>(GRANTS);
    let uses = world.database.collection::<Document>(USES);
    // Records nothing can read, sorting before every readable one: an
    // ending in progress, a grant that reads active, and an unsettled run.
    grants
        .insert_many([
            doc! {"_id": "ggr_!0", "share_id": "gsh_!0", "key_sha256": "0",
            "state": "ended", "end": {"phase": "stopping"}},
            doc! {"_id": "ggr_!1", "share_id": "gsh_!1", "key_sha256": "1", "state": "active"},
        ])
        .await
        .unwrap();
    uses.insert_one(doc! {"_id": "glu_!0", "share_id": "gsh_!0", "use_key": "0", "open": true})
        .await
        .unwrap();
    // More lapsed grants than one round takes, each on a share of its own.
    let lapsed = ROUND_ROWS + 3;
    let model = world.grant_row().await;
    let rows = (0..lapsed).map(|index| {
        let mut row = model.clone();
        row.insert("_id", format!("ggr_{index:032x}"));
        row.insert("share_id", format!("gsh_{index:032x}"));
        row.insert("granted_at", at(-7200));
        row.insert("expires_at", at(-1));
        row
    });
    grants.insert_many(rows).await.unwrap();
    let (_, command, turn) = world.run("run-1").await;
    world.revoke().await;

    let ending = world.process.ending();
    let ended = || async {
        let done = doc! {"end.reason": "expired", "end.phase": "done"};
        grants.count_documents(done).await.unwrap()
    };
    // The first round meets one unreadable record in each scan and takes
    // up the readable ones beside it, up to the round's bound.
    let first = ending.round().await;
    assert_eq!((first.uses, first.active), (1, ROUND_ROWS - 1));
    assert_eq!(first.stopping, ROUND_ROWS - 1);
    assert_eq!(first.unreadable, 3);
    assert_eq!(first.deferred, 0);
    // The unreadable records are passed over and counted every time they
    // are met; everything else is taken up within a few rounds.
    for _ in 0..4 {
        let round = ending.round().await;
        assert!(round.active <= ROUND_ROWS && round.stopping <= ROUND_ROWS);
        assert_eq!(round.deferred, 0);
    }
    assert_eq!(ended().await, lapsed as u64);
    // The real grant's turn was asked to stop in the same rounds.
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].target_turn, Some(turn));
    assert_eq!(world.ended().await, stopping("revoked"));
    world.process.work("replica-one", &stops[0]).await;
    world.turn_ends(&command, TurnStopReason::Cancelled).await;
    ending.round().await;
    assert_eq!(world.ended().await, done("revoked"));
    // One notice for every grant that ended, and none for what was unreadable.
    assert_eq!(world.todos().await.len(), lapsed + 1);
    let quiet = ending.round().await;
    assert_eq!((quiet.uses, quiet.active, quiet.stopping), (0, 0, 0));
    assert_eq!(quiet.unreadable, 3);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_share_keeps_a_bounded_number_of_bare_refusals_and_none_younger_than_a_day() {
    let world = World::new("guild_end_refusals", limits(5, 20)).await;
    let store = world.process.store.guild_launch_uses();
    let share = &world.share.share_id;
    let start = SystemTime::now() - Duration::from_secs(10 * REFUSAL_KEPT_SECONDS);
    let refusal = |key: String, seconds: u64| {
        let at = layer2_core::rfc3339_at(start + Duration::from_secs(seconds));
        let mut refused = GuildLaunchUse::admitted(
            GuildLaunchUseId::generate(),
            &world.grant,
            &key,
            AgentCommandId::generate(),
            AgentResponseId::generate(),
            &at,
        );
        refused.command_id = None;
        refused.response_id = None;
        refused.state = GuildLaunchUseState::Refused;
        refused.refusal = Some("guild_launch_grant_ended".into());
        refused.settled_at = Some(at);
        refused
    };
    // A refusal that stands for a command is neither counted nor dropped.
    let commanded = world.admit("commanded").await.unwrap();
    world.revoke().await;
    world.process.ending().round().await;
    let commanded = world.admit("commanded").await.unwrap_or(commanded);
    assert_eq!(commanded.state, GuildLaunchUseState::Refused);
    assert!(commanded.command_id.is_some());

    for index in 0..REFUSALS_KEPT {
        let refused = refusal(format!("run-{index}"), index as u64);
        assert_eq!(store.refuse(&refused).await, Ok(refused));
    }
    let kept = |key: &'static str| {
        let store = &store;
        async move { store.for_key(share, key).await.unwrap() }
    };
    let rows = || async {
        let uses = world.database.collection::<Document>(USES);
        uses.count_documents(doc! {}).await.unwrap()
    };
    assert_eq!(rows().await, REFUSALS_KEPT as u64 + 1);

    // Full, and the oldest has not stood for a day: the new key gets no
    // answer and no record, and every key keeps the answer it had.
    let early = refusal("early".into(), REFUSAL_KEPT_SECONDS - 1);
    assert_eq!(
        store.refuse(&early).await,
        Err(layer2_core::guild_shares::GuildShareError::Unavailable)
    );
    assert_eq!(kept("early").await, None);
    assert!(kept("run-0").await.is_some());
    let again = refusal("run-7".into(), REFUSAL_KEPT_SECONDS - 1);
    assert_eq!(
        store.refuse(&again).await.unwrap().use_id,
        kept("run-7").await.unwrap().use_id
    );
    assert_eq!(rows().await, REFUSALS_KEPT as u64 + 1);

    // Once the oldest has stood for a day it makes room, and only it.
    let late = refusal("late".into(), REFUSAL_KEPT_SECONDS + 1);
    assert_eq!(store.refuse(&late).await, Ok(late));
    assert_eq!(kept("run-0").await, None);
    assert!(kept("run-1").await.is_some());
    assert_eq!(kept("commanded").await, Some(commanded));
    assert_eq!(rows().await, REFUSALS_KEPT as u64 + 1);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_owners_send_now_message_runs_first_and_the_launch_still_takes_its_own_turn() {
    let (world, heard) = hearing("guild_end_priority", limits(5, 20)).await;
    let store = &world.process.store;
    // The owner's turn is running when the launch arrives and waits.
    let own = world.owner_request("own-message", AgentCommand::message("Mine."));
    let own = record(store.reserve_command(own.await).await.unwrap());
    world.process.work("replica-one", &own).await;
    let own = store
        .get_command(&own.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    let running = world.agent_now().await.conversation.active_turn.unwrap();
    let admitted = world.admit("run-1").await.unwrap();
    let waiting = world.command(&admitted).await;

    // The owner sends a message to go now: it interrupts the owner's own
    // turn and goes ahead of everything that waits.
    let mut control = world
        .control("send-now", AgentCommand::Interrupt, &own, None)
        .await;
    control.revision_policy = ControlRevisionPolicy::PairedInterrupt;
    let mut message = control.command.clone();
    message.envelope.command_id = AgentCommandId::generate();
    message.response_id = Some(AgentResponseId::generate());
    message.envelope.command = AgentCommand::Message {
        input: AgentInput::text("First this."),
        order: AgentInputOrder::InterruptAfterTurn {
            turn_sequence: running,
        },
        metadata: Default::default(),
    };
    message.envelope.request_fingerprint = message.envelope.command.fingerprint().unwrap();
    let pair = InterruptingMessageReservation { control, message };
    pair.validate().unwrap();
    let pair = store.reserve_interrupting_message(pair).await.unwrap();
    assert!(pair.message.queue_priority() < waiting.queue_priority());
    world
        .process
        .work("replica-one", &pair.control.record)
        .await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(
        world.turn_ends(&own, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );

    // The launch is not next: a worker sent for it begins nothing while
    // the owner's message is ahead of it.
    world.process.work("replica-one", &waiting).await;
    assert_eq!(world.command(&admitted).await.work.dispatch, None);
    assert_eq!(world.counted().await, (0, 0));
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    world.process.work("replica-one", &pair.message).await;
    let first = world.agent_now().await.conversation.active_turn.unwrap();
    let urgent = store
        .get_command(&pair.message.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(urgent.work.dispatch.as_ref().unwrap().turn_sequence, first);
    assert_eq!(world.counted().await, (0, 0));

    // Then the launch runs as a turn of its own, counted where it begins.
    assert_eq!(
        world.turn_ends(&urgent, TurnStopReason::EndTurn).await,
        AgentResponseStatus::Completed
    );
    world.process.work("replica-one", &waiting).await;
    let turn = world.agent_now().await.conversation.active_turn.unwrap();
    assert!(turn != first && turn != running);
    let begun = world.command(&admitted).await;
    assert_eq!(begun.work.dispatch.unwrap().turn_sequence, turn);
    let started = world.admit("run-1").await.unwrap();
    assert_eq!(started.state, GuildLaunchUseState::Started);
    assert_eq!(started.turn_sequence, Some(turn));
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(heard.all(), ["prompt", "cancel", "prompt", "prompt"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_owners_interrupt_leaves_the_run_stopped_and_the_grant_standing() {
    let (world, heard) = hearing("guild_end_owner_stop", limits(5, 20)).await;
    let store = &world.process.store;
    let (_, command, turn) = world.run("run-1").await;
    let stop = world.control("owner-stop", AgentCommand::Interrupt, &command, None);
    let stop = store.reserve_targeted_control(stop.await).await.unwrap();
    world.process.work("replica-one", &stop.record).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );

    // A round settles the run as stopped. The start stays counted, the
    // grant stands, and nothing was asked under its authority.
    assert_eq!(world.process.ending().round().await, met(1, 1, 0));
    assert_eq!(world.uses().await[0].state, GuildLaunchUseState::Stopped);
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(world.ended().await, None);
    assert!(world.stops().await.is_empty());
    assert!(world.todos().await.is_empty());
    // The next run takes a turn of its own under the same grant.
    let (_, _, next) = world.run("run-2").await;
    assert_ne!(next, turn);
    assert_eq!(world.counted().await, (2, 2));
    world.discard().await;
}

#[path = "guild_launch_marks_tests.rs"]
mod marks;
