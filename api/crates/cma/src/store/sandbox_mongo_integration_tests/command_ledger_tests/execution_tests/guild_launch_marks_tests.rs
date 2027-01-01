//! What is recorded against a use while its grant stands, on a real replica
//! set: a stop that keeps a waiting command from beginning its turn, a stop
//! that interrupts the turn a use began, and the wait for an approval,
//! which the answer and the rounds decide on one document.
use super::*;
use crate::store::{budget_test_fixture::OwnerStopBudgetFixture, guild_launch::MARKS};
use cma_trigger::guild_shares::launch::{
    GuildLaunchAnswer, GuildLaunchMarkStore, GuildLaunchReadiness, GuildLaunchStopReason,
};
use GuildLaunchStopReason::{ApprovalOverdue, Unreachable, Unstarted, Withdrawn};

/// How long these worlds let a turn wait for one approval.
const WAIT: Duration = Duration::from_secs(1800);

fn allow(approval: &str) -> AgentCommand {
    AgentCommand::AnswerApproval {
        approval_id: approval.into(),
        decision: AgentApprovalDecision::Allow,
    }
}

impl World {
    async fn stop(&self, key: &str, reason: GuildLaunchStopReason) -> GuildLaunchAnswer {
        let launches = &self.process.launches;
        let asked = launches.request_stop(&self.share.share_id, key, reason);
        asked.await.unwrap().unwrap()
    }

    async fn recorded(&self, key: &str) -> GuildLaunchAnswer {
        let launches = &self.process.launches;
        let answer = launches.recorded(&self.share.share_id, key);
        answer.await.unwrap().unwrap()
    }

    /// Every mark of this world, as stored.
    async fn marks(&self) -> Vec<Document> {
        use futures_util::TryStreamExt;
        let rows = self.database.collection::<Document>(MARKS);
        let found = rows.find(doc! {}).sort(doc! {"_id": 1}).await.unwrap();
        found.try_collect().await.unwrap()
    }

    /// The one mark of this world.
    async fn mark(&self) -> Document {
        let mut marks = self.marks().await;
        assert_eq!(marks.len(), 1, "{marks:?}");
        marks.remove(0)
    }

    /// The reason of the stop recorded against the one marked use.
    async fn stopped_for(&self) -> Option<String> {
        let mark = self.mark().await;
        let stop = mark.get_document("stop").ok()?;
        Some(stop.get_str("reason").unwrap().to_owned())
    }

    /// Since when the one marked use is recorded as waiting.
    async fn waiting_since(&self) -> Option<String> {
        let mark = self.mark().await;
        mark.get_str("waiting_since").ok().map(str::to_owned)
    }

    /// The mark as if what `field` stamps had happened `seconds` ago.
    async fn ago(&self, record: &GuildLaunchUse, field: &str, seconds: i64) {
        let set = doc! {"$set": {field: at(-seconds)}};
        self.write(MARKS, record.use_id.as_str(), set).await;
    }

    /// The owner's answer to `approval`, reserved and not yet worked.
    async fn answer(
        &self,
        key: &str,
        approval: &str,
        turn: &AdmittedAgentCommand,
    ) -> AdmittedAgentCommand {
        let answer = self.control(key, allow(approval), turn, None).await;
        let store = &self.process.store;
        store.reserve_targeted_control(answer).await.unwrap().record
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_stop_recorded_after_a_command_was_judged_keeps_its_turn_from_beginning() {
    for reason in [Withdrawn, Unreachable, Unstarted] {
        let world = World::new("guild_mark_gate", limits(5, 20)).await;
        let admitted = world.admit("run-1").await.unwrap();
        let (claimed, authority) = world.process.judged(&world.agent_now().await).await;
        let agent = world.agent_now().await;

        let answer = world.stop("run-1", reason).await;
        assert_eq!(answer.record, admitted, "{reason:?}");
        assert_eq!(answer.stop.map(|stop| stop.reason), Some(reason));
        let grant = world.grant_row().await;
        // The authority judged before the stop was still in hand, so this
        // refusal is the dispatch transaction's own.
        let execution = &world.process.execution;
        let attempt = execution.execute_with_authority(&claimed, Some(authority));
        assert_eq!(attempt.await, CommandAttempt::Retry, "{reason:?}");
        world.nothing_started(&admitted, (0, 0), &agent).await;
        assert_eq!(world.grant_row().await, grant, "{reason:?}");
        // Judged again from the records, the command is refused for good,
        // by any process, and the grant is as it was.
        let replica = world.restarted(world.policy).await;
        assert_eq!(
            replica.execution.check_queued(&claimed).await,
            CommandReadiness::Reject(CommandFailureCode::AuthorityRevoked),
            "{reason:?}"
        );
        assert_eq!(world.ended().await, None);
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_rounds_refuse_a_waiting_command_with_a_stop_against_it_and_the_grant_stands() {
    for reason in [Withdrawn, Unreachable, Unstarted] {
        let world = World::new("guild_mark_waiting", limits(5, 20)).await;
        let admitted = world.admit("run-1").await.unwrap();
        let ending = world.process.ending();
        // A use nothing is recorded against is left to wait.
        assert_eq!(ending.round().await, met(1, 1, 0));
        assert!(world.marks().await.is_empty());
        assert_eq!(world.recorded("run-1").await.record, admitted);

        world.stop("run-1", reason).await;
        assert_eq!(ending.round().await, met(1, 1, 0));
        let refused = world.command(&admitted).await;
        assert_eq!(refused.status, AgentResponseStatus::Failed, "{reason:?}");
        assert_eq!(
            refused.work.failure.map(|failure| failure.code),
            Some(CommandFailureCode::AuthorityRevoked)
        );
        assert_eq!(refused.work.dispatch, None);
        let answer = world.recorded("run-1").await;
        assert_eq!(answer.record.state, GuildLaunchUseState::Refused);
        assert_eq!(answer.record.refusal.as_deref(), Some("authority_revoked"));
        assert_eq!(answer.stop.map(|stop| stop.reason), Some(reason));
        // Nothing began and nothing was counted. The grant stands, and the
        // share takes its next run under it.
        assert_eq!(world.process.sent(), 0);
        assert_eq!(world.counted().await, (0, 0));
        assert_eq!(world.ended().await, None);
        assert!(world.stops().await.is_empty());
        let next = world.admit("run-2").await.unwrap();
        assert_eq!(next.state, GuildLaunchUseState::Admitted, "{reason:?}");
        // A stop asked for work that has settled records nothing more.
        let late = world.stop("run-1", Withdrawn).await;
        assert_eq!(late.stop.map(|stop| stop.reason), Some(reason));
        assert_eq!(world.marks().await.len(), 1);
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_recorded_stop_interrupts_the_turn_its_use_began_while_the_grant_stands() {
    for reason in [Withdrawn, Unreachable] {
        let (world, heard) = hearing("guild_mark_stop", limits(5, 20)).await;
        let (_, command, turn) = world.run("run-1").await;
        let ending = world.process.ending();
        // A grant in force stops nothing by itself.
        assert_eq!(ending.round().await, met(1, 1, 0));
        assert!(world.stops().await.is_empty());

        world.stop("run-1", reason).await;
        // Asking again, for whatever reason, leaves the first stop standing.
        for again in [Withdrawn, Unreachable, Unstarted] {
            let answer = world.stop("run-1", again).await;
            assert_eq!(answer.stop.map(|stop| stop.reason), Some(reason));
        }
        for _ in 0..2 {
            assert_eq!(ending.round().await, met(1, 1, 0));
        }
        let stops = world.stops().await;
        assert_eq!(stops.len(), 1, "{reason:?}");
        assert_eq!(stops[0].target_turn, Some(turn));
        // The worker judges the request by the records: the stop stands.
        world.process.work("replica-one", &stops[0]).await;
        assert_eq!(heard.all(), ["prompt", "cancel"]);
        // Asking is not stopping. Until the turn ends, the use holds the share.
        assert_eq!(
            world.recorded("run-1").await.record.state,
            GuildLaunchUseState::Started
        );
        assert_eq!(
            world.turn_ends(&command, TurnStopReason::Cancelled).await,
            AgentResponseStatus::Cancelled
        );
        assert_eq!(ending.round().await, met(1, 1, 0));
        let answer = world.recorded("run-1").await;
        assert_eq!(answer.record.state, GuildLaunchUseState::Stopped);
        assert_eq!(answer.stop.map(|stop| stop.reason), Some(reason));
        // The start stays counted and the grant stands.
        assert_eq!(world.counted().await, (1, 1));
        assert_eq!(world.ended().await, None);
        assert!(world.todos().await.is_empty());
        assert_eq!(ending.round().await, met(0, 1, 0));
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_stop_for_a_command_that_never_began_leaves_a_turn_that_did_begin_alone() {
    let (world, heard) = hearing("guild_mark_unstarted", limits(5, 20)).await;
    let store = &world.process.store;
    let (_, command, turn) = world.run("run-1").await;
    let ending = world.process.ending();
    let answer = world.stop("run-1", Unstarted).await;
    assert_eq!(answer.stop.map(|stop| stop.reason), Some(Unstarted));

    // A request in the grant's name to interrupt the turn is refused where
    // it is judged: neither the grant's end nor a stop asks for it.
    let grant = Some(&world.grant);
    let forged = world.control("forged-stop", AgentCommand::Interrupt, &command, grant);
    let forged = store.reserve_targeted_control(forged.await).await.unwrap();
    world.process.work("replica-one", &forged.record).await;
    let id = &forged.record.receipt.envelope.command_id;
    let judged = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(judged.status, AgentResponseStatus::Failed);
    assert_eq!(
        judged.work.failure.map(|failure| failure.code),
        Some(CommandFailureCode::AuthorityRevoked)
    );
    assert_eq!(heard.all(), ["prompt"]);

    // The rounds take the stop away and ask for nothing.
    for _ in 0..2 {
        assert_eq!(ending.round().await, met(1, 1, 0));
    }
    assert_eq!(world.stops().await.len(), 1, "only the forged request");
    assert_eq!(world.stopped_for().await, None);
    let answer = world.recorded("run-1").await;
    assert_eq!(answer.record.state, GuildLaunchUseState::Started);
    assert_eq!(answer.record.turn_sequence, Some(turn));
    assert_eq!(answer.stop, None);
    assert_eq!(heard.all(), ["prompt"]);
    // The turn ends by itself, and a stop that does interrupt would still
    // have been taken after the one that did not.
    assert_eq!(
        world.stop("run-1", Withdrawn).await.stop.unwrap().reason,
        Withdrawn
    );
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn replicas_recording_a_stop_at_once_leave_one_mark_and_one_stop() {
    let world = World::new("guild_mark_race", limits(5, 20)).await;
    let admitted = world.admit("run-1").await.unwrap();
    let replica = world.restarted(world.policy).await;
    let share = &world.share.share_id;
    let ask = |process: &Process, reason: GuildLaunchStopReason| {
        let launches = process.launches.clone();
        async move { launches.request_stop(share, "run-1", reason).await }
    };
    let (one, two, three) = tokio::join!(
        ask(&world.process, Withdrawn),
        ask(&replica, Unreachable),
        ask(&replica, Withdrawn),
    );
    let stops: Vec<_> = [one, two, three]
        .into_iter()
        .map(|answer| answer.unwrap().unwrap().stop.unwrap())
        .collect();
    let mark = world.mark().await;
    assert_eq!(mark.get_str("_id").unwrap(), admitted.use_id.as_str());
    assert_eq!(mark.get_str("owner").unwrap(), world.agent.owner.as_str());
    let stored = world.process.store.guild_launch_marks();
    let stored = stored.get(&admitted.use_id).await.unwrap().unwrap();
    let standing = stored.stop.unwrap();
    assert!([Withdrawn, Unreachable].contains(&standing.reason));
    // Whoever wrote later was told of the stop that stands, not its own.
    assert!(stops.iter().all(|stop| *stop == standing), "{stops:?}");
    assert_eq!(world.recorded("run-1").await.stop, Some(standing));
    // The mark outlives no grant: it is removed thirty days after it was made.
    let expiry = mark.get_datetime("expire_at").unwrap().timestamp_millis();
    let kept = expiry - mongodb::bson::DateTime::now().timestamp_millis();
    let month = 30 * 86_400_000;
    assert!((month - 600_000..=month).contains(&kept), "{kept}");
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_turn_stopped_for_two_reasons_keeps_the_windows_it_began_with() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum First {
        Mark,
        GrantEnd,
    }
    for first in [First::Mark, First::GrantEnd] {
        let (world, heard) = hearing("guild_mark_origin", limits(5, 20)).await;
        let store = &world.process.store;
        let (admitted, command, turn) = world.run("run-1").await;
        let ending = world.process.ending();
        let records = &world;
        let marked_ago = |seconds: i64| records.ago(&admitted, "stop.at", seconds);
        let ended_ago =
            |seconds: i64| async move { records.write_grant(doc! {"end.at": at(-seconds)}).await };

        // The first reason, stamped as still to come so that it counts as
        // just now however slowly this test runs.
        match first {
            First::Mark => {
                world.stop("run-1", Withdrawn).await;
                marked_ago(-3600).await;
            }
            First::GrantEnd => {
                world.revoke().await;
                ended_ago(-3600).await;
            }
        }
        ending.round().await;
        let asked = world.stops().await;
        assert_eq!(asked.len(), 1, "{first:?}");
        // The request is lost before a worker takes it.
        layer2_core::sandbox::agent_io::AgentCommandWorkerStore::reject_unclaimed_command(
            store.as_ref(),
            &asked[0].receipt.envelope.command_id,
            asked[0].revision,
            CommandFailureCode::QueueTimeout,
            at(3600),
        )
        .await
        .unwrap();
        for _ in 0..2 {
            ending.round().await;
            assert_eq!(world.stops().await.len(), 1, "{first:?}");
        }

        // A while later the second reason arrives, itself just now. Counted
        // from it the turn would be back in its first window, where a
        // request was already made, and the lost one would not be made again.
        match first {
            First::Mark => {
                marked_ago(100).await;
                world.revoke().await;
                ended_ago(-3600).await;
            }
            First::GrantEnd => {
                ended_ago(100).await;
                world.stop("run-1", Unreachable).await;
                marked_ago(-3600).await;
            }
        }
        for _ in 0..2 {
            assert_eq!(ending.round().await.deferred, 0);
        }
        let stops = world.stops().await;
        assert_eq!(stops.len(), 2, "{first:?}: {stops:?}");
        assert_eq!(stops[1].target_turn, Some(turn));
        world.process.work("replica-one", &stops[1]).await;
        assert_eq!(heard.all(), ["prompt", "cancel"]);
        // Delivered, it is not repeated, whichever stamp is looked at.
        marked_ago(7200).await;
        ended_ago(7200).await;
        for _ in 0..2 {
            ending.round().await;
            assert_eq!(world.stops().await.len(), 2, "{first:?}");
        }
        world.turn_ends(&command, TurnStopReason::Cancelled).await;
        ending.round().await;
        assert_eq!(world.ended().await, done("revoked"));
        assert_eq!(
            world.recorded("run-1").await.record.state,
            GuildLaunchUseState::Stopped
        );
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn each_approval_a_launched_turn_asks_for_is_timed_by_itself_and_one_left_too_long_stops_it()
{
    let (world, heard) = hearing("guild_mark_wait", limits(5, 20)).await;
    let store = &world.process.store;
    let (admitted, command, turn) = world.run("run-1").await;
    let ending = world.process.ending_within(Some(WAIT));
    let waited = |seconds: i64| world.ago(&admitted, "waiting_since", seconds);
    let seconds = |stamp: &str| layer2_core::seconds_from_rfc3339(stamp).unwrap();

    // A turn that waits for nothing is not timed.
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert!(world.marks().await.is_empty());
    // Without a configured wait nothing is timed either.
    world.asks("approval-1").await;
    assert_eq!(world.process.ending().round().await, met(1, 1, 0));
    assert!(world.marks().await.is_empty());

    assert_eq!(ending.round().await, met(1, 1, 0));
    let began = world.waiting_since().await.unwrap();
    assert!(seconds(&began) + 60 >= seconds(&at(0)));
    // The wait is recorded once, however many rounds see it.
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert_eq!(world.waiting_since().await, Some(began));

    // Twenty-nine minutes in, the owner answers. The answer is taken, and
    // it ends the wait in its own transaction, before any round looks.
    waited(1740).await;
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert_eq!(world.stopped_for().await, None);
    let answer = world.answer("owner-answer-1", "approval-1", &command).await;
    world.process.work("replica-one", &answer).await;
    assert_eq!(heard.all(), ["prompt", "answer"]);
    assert_eq!(world.waiting_since().await, None);

    // The turn asks again at once. This wait begins now: one more minute
    // does not stop a turn whose owner has just been there.
    world.asks("approval-2").await;
    assert_eq!(ending.round().await, met(1, 1, 0));
    let again = world.waiting_since().await.unwrap();
    assert!(seconds(&again) + 60 >= seconds(&at(0)));
    waited(60).await;
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert_eq!(world.stopped_for().await, None);
    assert!(world.stops().await.is_empty());
    waited(1700).await;
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert_eq!(world.stopped_for().await, None);

    // Nobody answers for the whole wait: the turn is to be stopped.
    waited(1801).await;
    assert_eq!(ending.round().await, met(1, 1, 0));
    assert_eq!(
        world.stopped_for().await.as_deref(),
        Some("approval_overdue")
    );
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].target_turn, Some(turn));
    // An answer that comes now is admitted behind the request to stop and
    // waits there: nothing is sent for it.
    let late = world.answer("owner-answer-2", "approval-2", &command).await;

    // The turn is stopped. Only its own end says so.
    world.process.work("replica-one", &stops[0]).await;
    assert_eq!(heard.all(), ["prompt", "answer", "cancel"]);
    assert_eq!(
        world.recorded("run-1").await.record.state,
        GuildLaunchUseState::Started
    );
    // The late answer still waits behind the stop: it is bound to nothing
    // and the call it would have allowed still waits.
    let waiting = || async {
        let id = &late.receipt.envelope.command_id;
        store.get_command(id).await.unwrap().unwrap()
    };
    assert_eq!(waiting().await.work.dispatch, None);
    assert_eq!(world.pending().await, vec!["approval-2".to_owned()]);

    assert_eq!(
        world.turn_ends(&command, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(ending.round().await, met(1, 1, 0));
    let answer = world.recorded("run-1").await;
    assert_eq!(answer.record.state, GuildLaunchUseState::Stopped);
    assert_eq!(answer.stop.map(|stop| stop.reason), Some(ApprovalOverdue));
    // The grant stands and the start stays counted.
    assert_eq!(world.ended().await, None);
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(world.stops().await.len(), 1);
    // A worker that reaches the late answer once the turn is over sends
    // nothing for it either.
    world.process.work("replica-one", &late).await;
    let left = waiting().await;
    assert_ne!(left.status, AgentResponseStatus::Completed);
    assert_eq!(left.work.dispatch, None);
    assert_eq!(heard.all(), ["prompt", "answer", "cancel"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_answer_that_came_after_the_wait_ran_out_holds_up_nothing_that_follows() {
    let (world, heard) = hearing("guild_mark_after", limits(5, 20)).await;
    let store = &world.process.store;
    let ending = world.process.ending_within(Some(WAIT));
    let now = |command: &AdmittedAgentCommand| {
        let id = command.receipt.envelope.command_id.clone();
        async move { store.get_command(&id).await.unwrap().unwrap() }
    };
    // How many commands of the Agent still wait for a worker.
    let waiting = || async {
        let statuses = doc! {"$in": ["queued", "waiting_action"]};
        let queued = doc! {"agent_id": world.agent.id.as_str(), "status": statuses};
        let commands = &store.agent_commands;
        commands.count_documents(queued).await.unwrap()
    };

    // The first run waits too long for an approval. The owner answers only
    // after the rounds asked for the turn to be stopped.
    let (first, command, turn) = world.run("run-1").await;
    world.asks("approval-1").await;
    ending.round().await;
    world.ago(&first, "waiting_since", 1801).await;
    ending.round().await;
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1);
    let late = world.answer("late-answer", "approval-1", &command).await;
    world.process.work("replica-one", &stops[0]).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(ending.round().await, met(1, 1, 0));
    let stopped = world.recorded("run-1").await.record;
    assert_eq!(stopped.state, GuildLaunchUseState::Stopped);

    // The turn is over and no worker has come back for the late answer: it
    // still waits, bound to nothing, and the approval it answered is gone.
    let left = now(&late).await;
    assert_eq!(left.status, AgentResponseStatus::Queued);
    assert_eq!((left.work.dispatch, left.work.lease), (None, None));
    assert_eq!(world.pending().await, Vec::<String>::new());
    assert_eq!(waiting().await, 1);

    // The share can take its next run already. The answer is ahead of that
    // run in the Agent's queue, as any earlier command would be, so a
    // worker sent for the run begins nothing before the answer's own
    // worker has dealt with it.
    let launches = &world.process.launches;
    let ready = launches.ready(&world.share.share_id, WORKSPACE).await;
    assert_eq!(ready, Ok(GuildLaunchReadiness::Ready));
    let next = world.admit("run-2").await.unwrap();
    let second = world.command(&next).await;
    world.process.work("replica-two", &second).await;
    assert_eq!(world.command(&next).await.work.dispatch, None);
    assert_eq!(world.counted().await, (1, 1));

    // That worker refuses the answer for good, at once: its turn is over.
    // Nothing is sent for it and nothing of it stays in the queue.
    world.process.work("replica-one", &late).await;
    let refused = now(&late).await;
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.map(|failure| failure.code),
        Some(CommandFailureCode::TargetTurnChanged)
    );
    assert_eq!(refused.work.dispatch, None);
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(waiting().await, 1);

    // The next run begins a turn of its own, counted where it begins.
    world.process.work("replica-two", &second).await;
    let second = world.command(&next).await;
    let began = world.agent_now().await.conversation.active_turn.unwrap();
    assert_ne!(began, turn);
    assert_eq!(second.work.dispatch.as_ref().unwrap().turn_sequence, began);
    assert_eq!(world.counted().await, (2, 2));
    assert_eq!(heard.all(), ["prompt", "cancel", "prompt"]);
    assert_eq!(waiting().await, 0);

    // That turn asks, and the owner's answer reaches it.
    world.asks("approval-2").await;
    let answer = world.answer("owner-answer", "approval-2", &second).await;
    world.process.work("replica-one", &answer).await;
    assert_eq!(heard.all(), ["prompt", "cancel", "prompt", "answer"]);
    assert_eq!(world.pending().await, Vec::<String>::new());

    // A stop recorded against the run reaches its turn too.
    world.stop("run-2", Withdrawn).await;
    ending.round().await;
    let stops = world.stops().await;
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[1].target_turn, Some(began));
    world.process.work("replica-one", &stops[1]).await;
    assert_eq!(
        heard.all(),
        ["prompt", "cancel", "prompt", "answer", "cancel"]
    );
    assert_eq!(
        world.turn_ends(&second, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );
    ending.round().await;
    let withdrawn = world.recorded("run-2").await;
    assert_eq!(withdrawn.record.state, GuildLaunchUseState::Stopped);
    assert_eq!(withdrawn.stop.map(|stop| stop.reason), Some(Withdrawn));
    assert_eq!(world.ended().await, None);

    // And a message of the owner's own begins after all of it.
    let own = world.owner_request("own-message", AgentCommand::message("Mine."));
    let own = record(store.reserve_command(own.await).await.unwrap());
    world.process.work("replica-one", &own).await;
    let mine = world.agent_now().await.conversation.active_turn.unwrap();
    assert!(mine != turn && mine != began);
    let dispatch = now(&own).await.work.dispatch.unwrap();
    assert_eq!(dispatch.turn_sequence, mine);
    assert_eq!(
        heard.all(),
        ["prompt", "cancel", "prompt", "answer", "cancel", "prompt"]
    );
    assert_eq!(waiting().await, 0);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_answer_and_the_stop_for_its_overdue_approval_never_both_stand() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Order {
        AnswerFirst,
        StopFirst,
        Together,
    }
    use Order::{AnswerFirst, StopFirst, Together};
    for order in [
        AnswerFirst,
        StopFirst,
        Together,
        Together,
        Together,
        Together,
    ] {
        let (world, heard) = hearing("guild_mark_answer", limits(5, 20)).await;
        let store = &world.process.store;
        let (admitted, command, _) = world.run("run-1").await;
        let ending = world.process.ending_within(Some(WAIT));
        world.asks("approval-1").await;
        ending.round().await;
        world.ago(&admitted, "waiting_since", 1801).await;
        let answer = world.answer("owner-answer", "approval-1", &command).await;
        let work = world.process.work("replica-one", &answer);
        match order {
            AnswerFirst => {
                work.await;
                ending.round().await;
            }
            StopFirst => {
                ending.round().await;
                work.await;
            }
            Together => {
                tokio::join!(work, ending.round());
            }
        }
        // A worker sent again for the answer and later rounds change nothing
        // about which of the two stood.
        world.process.work("replica-one", &answer).await;
        ending.round().await;

        let taken = heard.all().contains(&"answer");
        let stopped = world.stopped_for().await;
        let id = &answer.receipt.envelope.command_id;
        let answered = store.get_command(id).await.unwrap().unwrap();
        if taken {
            assert_eq!(stopped, None, "{order:?}");
            assert_ne!(answered.status, AgentResponseStatus::Failed);
            assert_eq!(world.pending().await, Vec::<String>::new());
            assert!(world.stops().await.is_empty(), "{order:?}");
        } else {
            assert_eq!(stopped.as_deref(), Some("approval_overdue"), "{order:?}");
            assert_eq!(answered.status, AgentResponseStatus::Failed);
            assert_eq!(
                answered.work.failure.map(|failure| failure.code),
                Some(CommandFailureCode::AuthorityRevoked)
            );
            assert_eq!(world.pending().await, vec!["approval-1".to_owned()]);
            assert_eq!(world.stops().await.len(), 1, "{order:?}");
        }
        match order {
            AnswerFirst => assert!(taken),
            StopFirst => assert!(!taken),
            Together => {}
        }
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_answer_that_is_no_longer_accepted_writes_nothing() {
    for accepted in [false, true] {
        let (world, heard) = hearing("guild_mark_unwritten", limits(5, 20)).await;
        let store = &world.process.store;
        let (_, command, turn) = world.run("run-1").await;
        world.asks("approval-1").await;
        // Nine of ten units are used, so the write of an answer stages one more before it asks the grant.
        let money = OwnerStopBudgetFixture::reserve_observed(store, &world.agent, turn, 9).await;
        let answer = world.answer("owner-answer", "approval-1", &command).await;
        if !accepted {
            world.stop("run-1", Withdrawn).await;
        }
        // What the write of an answer changes before and after it asks the grant.
        let written = || async {
            let sandbox = world.row("sandboxes", world.parent.id.as_str()).await;
            let fence = sandbox.get("agent_conversation_admission_fence").cloned();
            let agent = world.agent_now().await;
            (
                fence,
                agent.conversation.last_seq,
                agent.conversation.operation,
            )
        };
        let before = written().await;
        world.process.work("replica-one", &answer).await;

        let id = &answer.receipt.envelope.command_id;
        let answered = store.get_command(id).await.unwrap().unwrap();
        let after = written().await;
        if accepted {
            money.assert_held_with(store, 1).await;
            assert_ne!(after.0, before.0);
            assert!(after.1 > before.1);
            assert_eq!(heard.all(), ["prompt", "answer"]);
        } else {
            // The grant refused the answer after the Sandbox was fenced and the unit was staged. Both are
            // gone with the transaction, and the command has failed for good.
            money.assert_held(store).await;
            assert_eq!(after, before);
            assert_eq!(answered.status, AgentResponseStatus::Failed);
            assert_eq!(
                answered.work.failure.map(|failure| failure.code),
                Some(CommandFailureCode::AuthorityRevoked)
            );
            assert_eq!(answered.work.dispatch, None);
            assert_eq!(world.pending().await, vec!["approval-1".to_owned()]);
            assert_eq!(heard.all(), ["prompt"]);
        }
        world.discard().await;
    }
}

/// A process over a world's records that keeps every command it sends the
/// database about the marks collection.
async fn watching(world: &World) -> (Process, Arc<Mutex<Vec<String>>>) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = sent.clone();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        let named = event.command.get_str(&event.command_name);
        if named.is_ok_and(|collection| collection == MARKS) {
            seen.lock().unwrap().push(event.command_name);
        }
    }));
    let client = Client::with_options(options).unwrap();
    let input = world.input.clone();
    let process = Process::heard(&client, &world.name, &world.agent, world.policy, input).await;
    (process, sent)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_approval_of_the_owners_own_turn_never_touches_a_mark() {
    let (world, heard) = hearing("guild_mark_ordinary", limits(5, 20)).await;
    let (watched, sent) = watching(&world).await;
    let store = &watched.store;
    let taken = || std::mem::take(&mut *sent.lock().unwrap());
    // Read at least once, and never written.
    let only_read = |sent: Vec<String>| !sent.is_empty() && sent.iter().all(|name| name == "find");

    // The owner's own turn asks for an approval and the owner answers it.
    let own = world.owner_request("own-message", AgentCommand::message("Mine."));
    let own = record(store.reserve_command(own.await).await.unwrap());
    watched.work("replica-one", &own).await;
    let id = &own.receipt.envelope.command_id;
    let own = store.get_command(id).await.unwrap().unwrap();
    world.asks("approval-1").await;
    let answer = world.answer("owner-answer-1", "approval-1", &own).await;
    watched.work("replica-one", &answer).await;
    assert_eq!(heard.all(), ["prompt", "answer"]);
    // The rounds meet no use, so they read no mark either.
    let ending = watched.ending_within(Some(WAIT));
    assert_eq!(ending.round().await, met(0, 1, 0));
    assert_eq!(taken(), Vec::<String>::new());
    assert!(world.marks().await.is_empty());
    world.turn_ends(&own, TurnStopReason::EndTurn).await;

    // A turn begun under the grant is different. Judging and beginning it
    // read the mark of its use, and so does its answer, which writes the
    // mark only when a wait was recorded.
    let admitted = world.admit("run-1").await.unwrap();
    let waiting = world.command(&admitted).await;
    watched.work("replica-one", &waiting).await;
    let command = world.command(&admitted).await;
    assert!(only_read(taken()));
    world.asks("approval-2").await;
    let answer = world.answer("owner-answer-2", "approval-2", &command).await;
    watched.work("replica-one", &answer).await;
    assert_eq!(heard.all(), ["prompt", "answer", "prompt", "answer"]);
    assert!(only_read(taken()));
    assert!(world.marks().await.is_empty());
    world.discard().await;
}

#[path = "guild_launch_owner_tests.rs"]
mod owners;
