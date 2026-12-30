//! What is recorded against a use while its grant stands, on the in-memory
//! stores: whether a share can take a run now, the stop that is asked for
//! while the grant is in force, and the wait for an approval. The
//! transactions that begin a turn and take an answer are proved against a
//! real database; `InMemoryGuildLaunchMarkStore::answered` stands in for
//! the second here.
use super::*;
use crate::guild_shares::launch::{
    GuildLaunchMarkStore, GuildLaunchReadiness, GuildLaunchStop, GuildLaunchStopReason,
};
use GuildLaunchReadiness::{Ready, Refused};
use GuildLaunchStartError::{AgentBusy, Busy, HandoverPending};
use GuildLaunchStopReason::{ApprovalOverdue, Unreachable, Unstarted, Withdrawn};

/// How long these rounds let a turn wait for one approval.
const WAIT: Duration = Duration::from_secs(1800);

impl Launches {
    /// The Agent's record as it stands in `status`, with `turn` running.
    pub(super) async fn agent_is(&self, status: AgentStatus, turn: Option<u64>) {
        let mut agent = self.store.get_agent(&self.agent.id).await.unwrap().unwrap();
        let revision = agent.revision;
        agent.status = status;
        agent.conversation.active_turn = turn;
        agent.revision += 1;
        self.store.save_agent(revision, agent).await.unwrap();
    }

    async fn ready(&self) -> Result<GuildLaunchReadiness, GuildLaunchStartError> {
        let share = &self.share.share_id;
        self.serving().ready(share, WORKSPACE).await
    }

    async fn stop(&self, key: &str, reason: GuildLaunchStopReason) -> Option<GuildLaunchStop> {
        let share = &self.share.share_id;
        let answer = self.serving().request_stop(share, key, reason).await;
        answer.unwrap().unwrap().stop
    }

    /// The stop recorded against `record`, and since when it is recorded
    /// as waiting for an approval.
    async fn marked(
        &self,
        record: &GuildLaunchUse,
    ) -> (Option<GuildLaunchStopReason>, Option<String>) {
        match self.marks.get(&record.use_id).await.unwrap() {
            Some(mark) => (mark.stop.map(|stop| stop.reason), mark.waiting_since),
            None => (None, None),
        }
    }
}

#[tokio::test]
async fn a_share_is_ready_only_when_a_run_would_begin_its_turn_at_once() {
    let launches = Launches::granted().await;
    assert_eq!(launches.ready().await, Ok(Ready));
    // Asking records nothing and queues nothing.
    assert_eq!(launches.uses.rows(), vec![]);
    assert_eq!(launches.marks.rows(), vec![]);
    launches.nothing_was_queued().await;

    // The owner's turn is running, or waits for the owner's approval.
    for (status, turn) in [
        (AgentStatus::Working, Some(3)),
        (AgentStatus::WaitingApproval, Some(3)),
        (AgentStatus::Working, None),
    ] {
        launches.agent_is(status, turn).await;
        assert_eq!(
            launches.ready().await,
            Err(AgentBusy),
            "{status:?} {turn:?}"
        );
    }
    launches.agent_is(AgentStatus::Ready, None).await;
    assert_eq!(launches.ready().await, Ok(Ready));
    // A message of the owner's waits in the Agent's queue.
    let waiting = Launches::granted().await;
    queue(&waiting.store, &waiting.agent, "owner", "own-message").await;
    assert_eq!(waiting.ready().await, Err(AgentBusy));

    // What `admit_run` would wait for, it waits for here, and says the same.
    let busy = Launches::granted().await;
    busy.waiting("run-0").await;
    assert_eq!(busy.ready().await, Err(Busy));
    let handover = Launches::granted().await;
    handover.previous_agent_is_working().await;
    assert_eq!(handover.ready().await, Err(HandoverPending));
    let spent = Launches::used(5, 5).await;
    assert_eq!(
        spent.ready().await,
        Err(GuildLaunchStartError::DailyLimitReached {
            retry_at: "2026-12-24T00:00:00Z".into()
        })
    );
    let share = &launches.share.share_id;
    for (policy, expected) in [
        (
            GuildLaunchPolicy::default(),
            GuildLaunchStartError::Disabled,
        ),
        (
            GuildLaunchPolicy {
                total_limit: None,
                ..policy()
            },
            GuildLaunchStartError::LimitsUnconfigured,
        ),
    ] {
        let service = launches.service(policy, Arc::new(AvailableAccounts));
        assert_eq!(service.ready(share, WORKSPACE).await, Err(expected));
    }
    let unknown = GuildShareId::generate();
    assert_eq!(
        launches.serving().ready(&unknown, WORKSPACE).await,
        Err(GuildLaunchStartError::ShareNotFound)
    );

    // What `admit_run` would refuse for good is named, and still not recorded.
    let serving = launches.serving();
    assert_eq!(
        serving.ready(share, "gws_other").await,
        Ok(Refused(refusal::WORKSPACE_MISMATCH))
    );
    let erasing = launches.service(policy(), Arc::new(Erasing));
    assert_eq!(
        erasing.ready(share, WORKSPACE).await,
        Ok(Refused(refusal::ACCOUNT_DELETION))
    );
    let ungranted = Launches::new().await;
    assert_eq!(ungranted.ready().await, Ok(Refused(refusal::NOT_GRANTED)));
    let exhausted = Launches::used(0, 20).await;
    assert_eq!(
        exhausted.ready().await,
        Ok(Refused(refusal::TOTAL_LIMIT_REACHED))
    );
    launches.grants.set_now(EXPIRES);
    assert_eq!(launches.ready().await, Ok(Refused(refusal::GRANT_EXPIRED)));
    launches.grants.set_now(SOON);
    launches.share_moved_on(GuildShareState::Cancelled).await;
    assert_eq!(
        launches.ready().await,
        Ok(Refused(refusal::SHARE_NOT_ACTIVE))
    );
    for launches in [&launches, &ungranted, &exhausted, &spent, &handover] {
        assert_eq!(launches.uses.rows(), vec![]);
    }
}

#[tokio::test]
async fn a_stop_recorded_against_a_waiting_use_refuses_its_command_and_the_grant_stands() {
    for reason in [Withdrawn, Unreachable, Unstarted] {
        let launches = Launches::granted().await;
        let (waiting, command) = launches.waiting("run-1").await;
        let rounds = rounds_for(&launches, policy());
        let share = &launches.share.share_id;
        let service = launches.serving();
        // A use nothing is recorded against is left to wait.
        assert_eq!(rounds.ending.round().await, round(1, 1, 0));
        assert_eq!(launches.uses.rows(), vec![waiting.clone()]);
        let answer = service.recorded(share, "run-1").await.unwrap().unwrap();
        assert_eq!((answer.record, answer.stop), (waiting.clone(), None));

        let stop = launches.stop("run-1", reason).await.unwrap();
        assert_eq!((stop.reason, stop.at.as_str()), (reason, SOON));
        assert_eq!(rounds.ending.round().await, round(1, 1, 0));
        let id = &command.receipt.envelope.command_id;
        let refused = launches.store.get_command(id).await.unwrap().unwrap();
        assert_eq!(refused.status, AgentResponseStatus::Failed, "{reason:?}");
        assert_eq!(
            refused.work.failure.unwrap().code,
            CommandFailureCode::AuthorityRevoked
        );
        assert_eq!(refused.work.dispatch, None);
        let answer = service.recorded(share, "run-1").await.unwrap().unwrap();
        assert_eq!(answer.record.use_id, waiting.use_id);
        assert_eq!(answer.record.state, GuildLaunchUseState::Refused);
        assert_eq!(answer.record.refusal.as_deref(), Some("authority_revoked"));
        assert_eq!(answer.stop, Some(stop.clone()));
        // The grant stands, leaves no notice, and the share is free again.
        assert_eq!(launches.stored().await, launches.grant);
        assert_eq!(rounds.store.todos(), vec![]);
        assert_eq!(rounds.ending.round().await, round(0, 1, 0));
        assert_eq!(launches.ready().await, Ok(Ready));
        // Work that has settled takes no further stop.
        assert_eq!(launches.stop("run-1", Withdrawn).await, Some(stop));
    }

    // A key that has no answer has nothing to stop, and only the rounds
    // decide that an approval was left too long.
    let launches = Launches::granted().await;
    let (share, service) = (&launches.share.share_id, launches.serving());
    assert_eq!(service.recorded(share, "run-9").await, Ok(None));
    assert_eq!(
        service.request_stop(share, "run-9", Withdrawn).await,
        Ok(None)
    );
    launches.waiting("run-1").await;
    assert_eq!(
        service.request_stop(share, "run-1", ApprovalOverdue).await,
        Err(GuildLaunchStartError::Invalid("invalid stop reason"))
    );
    assert_eq!(launches.marks.rows(), vec![]);
}

#[tokio::test]
async fn a_waiting_command_with_a_stop_against_its_use_is_refused_where_it_is_judged() {
    for reason in [Withdrawn, Unreachable, Unstarted] {
        let launches = Launches::granted().await;
        let command = launches.queued().await;
        let waiting = GuildLaunchUse::admitted(
            GuildLaunchUseId::generate(),
            &launches.grant,
            "run-1",
            command.receipt.envelope.command_id.clone(),
            command.receipt.response_id.clone().unwrap(),
            GRANTED,
        );
        launches.uses.put(waiting.clone());
        let (authorizer, _) = launches.authorizer(launches.serving());
        let judged = || authorizer.authorize_queued_command(&launches.access, &command);
        assert!(matches!(
            judged().await,
            Ok(QueuedCommandAuthorization::Execute(_))
        ));
        // A stop against another use of the share says nothing about this
        // command.
        let mut other = waiting.clone();
        other.use_id = GuildLaunchUseId::generate();
        launches.marks.stop(&other, reason).await.unwrap();
        assert!(judged().await.is_ok(), "{reason:?}");

        launches.stop("run-1", reason).await.unwrap();
        assert!(revoked(judged().await), "{reason:?}");
        let envelope = &command.receipt.envelope;
        assert!(revoked(
            authorizer
                .authorize_resource_command(&launches.access, envelope)
                .await
        ));
    }
}

#[tokio::test]
async fn a_recorded_stop_reaches_the_turn_its_use_began_only_if_its_reason_interrupts() {
    for reason in [Withdrawn, Unreachable] {
        let launches = Launches::granted().await;
        let (running, queued) = launches.running("run-1", 7).await;
        // Neither the switch nor a limit is asked: what began stays stoppable.
        let service = launches.service(GuildLaunchPolicy::default(), Arc::new(AvailableAccounts));
        let (authorizer, _) = launches.authorizer(service);
        let judged = |command: AdmittedAgentCommand| {
            let (authorizer, access) = (&authorizer, &launches.access);
            async move { authorizer.authorize_queued_command(access, &command).await }
        };
        let aimed = stop(&launches, &queued, Some(7));
        let rounds = rounds_for(&launches, GuildLaunchPolicy::default());
        let passed = || async {
            let met = rounds.ending.round().await;
            (met.uses, met.active, met.stopping)
        };

        // A grant in force stops nothing, and the rounds ask for nothing.
        assert!(revoked(judged(aimed.clone()).await));
        assert_eq!(rounds.ending.round().await, round(1, 1, 0));
        // Nor does a stop meant for a command that never began. The rounds
        // take it away and the turn goes on.
        assert_eq!(
            launches.stop("run-1", Unstarted).await.unwrap().reason,
            Unstarted
        );
        assert!(revoked(judged(aimed.clone()).await));
        assert_eq!(rounds.ending.round().await, round(1, 1, 0));
        assert_eq!(launches.marked(&running).await, (None, None));
        assert_eq!(launches.uses.rows(), vec![running.clone()]);

        // One that interrupts does, for exactly that turn, and it stands
        // whatever is asked afterwards.
        assert_eq!(launches.stop("run-1", reason).await.unwrap().reason, reason);
        for again in [Withdrawn, Unreachable, Unstarted] {
            assert_eq!(launches.stop("run-1", again).await.unwrap().reason, reason);
        }
        assert!(matches!(
            judged(aimed.clone()).await,
            Ok(QueuedCommandAuthorization::Execute(_))
        ));
        assert!(revoked(judged(stop(&launches, &queued, Some(8))).await));
        assert!(revoked(judged(stop(&launches, &queued, None)).await));
        // Asking is not stopping: the use holds its share until its turn
        // ends, and the grant stands throughout.
        for _ in 0..2 {
            assert_eq!(passed().await, (1, 1, 0));
            assert_eq!(launches.uses.rows(), vec![running.clone()]);
        }
        assert_eq!(launches.stored().await, launches.grant);
        assert_eq!(rounds.store.todos(), vec![]);
        // Once the turn has ended nothing is left to stop.
        launches.finished(&running);
        assert!(revoked(judged(aimed).await));
        assert_eq!(rounds.ending.round().await, round(0, 1, 0));
    }
}

#[tokio::test]
async fn each_approval_is_timed_from_its_own_beginning_and_one_left_too_long_stops_the_turn() {
    let launches = Launches::granted().await;
    let (running, queued) = launches.running("run-1", 7).await;
    let rounds = rounds_within(&launches, policy(), Some(WAIT));
    let at = |clock: &str| {
        let now = format!("2026-12-23T{clock}Z");
        launches.grants.set_now(&now);
        now
    };
    let passed = || async {
        let met = rounds.ending.round().await;
        (met.uses, met.active, met.stopping)
    };
    let waits = AgentStatus::WaitingApproval;

    // A turn that waits for nothing is not timed, nor is a wait of another
    // turn of the Agent's, and without a configured wait nothing is timed.
    launches.agent_is(AgentStatus::Working, Some(7)).await;
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    launches.agent_is(waits, Some(8)).await;
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    launches.agent_is(waits, Some(7)).await;
    let untimed = rounds_for(&launches, policy());
    assert_eq!(untimed.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.marks.rows(), vec![]);

    // The wait is recorded when it is first seen, once.
    let asked = at("12:00:00");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    at("12:10:00");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.marked(&running).await, (None, Some(asked.clone())));
    // A request the runtime took back ends the wait without an answer.
    launches.agent_is(AgentStatus::Working, Some(7)).await;
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.marked(&running).await, (None, None));

    // Asked again, the owner answers twenty-nine minutes in. Taking the
    // answer ends the wait at once, before any round looks.
    launches.agent_is(waits, Some(7)).await;
    let asked = at("12:10:05");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    at("12:39:05");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.marked(&running).await, (None, Some(asked)));
    assert!(launches.marks.answered(&running.use_id));
    assert_eq!(launches.marked(&running).await, (None, None));

    // The turn asks again at once: no round saw it not waiting. This wait
    // begins now, so the minute that completes half an hour since the
    // first one does not stop a turn whose owner was just there.
    let again = at("12:39:10");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.marked(&running).await, (None, Some(again.clone())));
    at("12:40:05");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    at("13:09:09");
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.marked(&running).await, (None, Some(again.clone())));

    // Half an hour of this one approval: the turn is to be stopped.
    let overdue = at("13:09:10");
    assert_eq!(passed().await, (1, 1, 0));
    let standing = GuildLaunchStop {
        reason: ApprovalOverdue,
        at: overdue,
    };
    let mark = launches.marks.get(&running.use_id).await.unwrap().unwrap();
    assert_eq!(
        (mark.stop.as_ref(), mark.waiting_since),
        (Some(&standing), Some(again))
    );
    // No answer is taken from now on, and the stop is the grant's own
    // interrupt of that turn although the grant stands.
    assert!(!launches.marks.answered(&running.use_id));
    let (authorizer, _) = launches.authorizer(launches.serving());
    let aimed = stop(&launches, &queued, Some(7));
    assert!(matches!(
        authorizer
            .authorize_queued_command(&launches.access, &aimed)
            .await,
        Ok(QueuedCommandAuthorization::Execute(_))
    ));
    // Later rounds, and a stop asked for another reason, leave it as it is.
    at("14:00:00");
    assert_eq!(passed().await, (1, 1, 0));
    assert_eq!(
        launches.stop("run-1", Withdrawn).await,
        Some(standing.clone())
    );
    assert_eq!(launches.stored().await, launches.grant);
    assert_eq!(launches.uses.rows(), vec![running.clone()]);
    launches.finished(&running);
    assert_eq!(rounds.ending.round().await, round(0, 1, 0));
    assert_eq!(launches.stop("run-1", Withdrawn).await, Some(standing));
}

#[tokio::test]
async fn a_stop_that_interrupts_takes_the_place_of_one_that_does_not() {
    let launches = Launches::granted().await;
    let (waiting, _) = launches.waiting("run-1").await;
    let first = launches.stop("run-1", Unstarted).await.unwrap();
    assert_eq!(launches.stop("run-1", Unstarted).await, Some(first.clone()));
    launches.grants.set_now("2026-12-23T12:00:30Z");
    // The run was lost on Guild's side meanwhile: that is the stronger reason.
    let second = launches.stop("run-1", Unreachable).await.unwrap();
    assert_eq!(second.reason, Unreachable);
    assert_eq!(second.at, "2026-12-23T12:00:30Z");
    assert_eq!(
        launches.stop("run-1", Unstarted).await,
        Some(second.clone())
    );
    assert_eq!(launches.stop("run-1", Withdrawn).await, Some(second));
    let mark = launches.marks.get(&waiting.use_id).await.unwrap().unwrap();
    assert_eq!(mark.owner, launches.agent.owner);
    assert_eq!(launches.marks.rows().len(), 1);
}
