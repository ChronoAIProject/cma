//! The rounds that end launch grants and finish their endings, on the
//! in-memory stores. Interrupting a running turn goes through the command
//! store's transactions and is proved against a real database; these tests
//! cover what a round decides around them.
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::guild_shares::launch::{
    GuildArchiveTodo, GuildLaunchEndPhase, GuildLaunchEnding, GuildLaunchEndingRound,
    GuildLaunchUseStore, InMemoryGuildLaunchEndingStore, REFUSALS_KEPT, REFUSAL_KEPT_SECONDS,
    ROUND_ROWS,
};
use crate::guild_shares::GuildShareError;
use GuildLaunchEndPhase::{Done, Stopping};
use GuildLaunchEndReason::{Exhausted, Expired, Revoked, ShareChanged};

/// After the grant's `expires_at`.
const LAPSED: &str = "2026-12-31T00:00:00Z";
/// Thirty days after `LAPSED`.
const FORGOTTEN: &str = "2027-01-30T00:00:00Z";

struct Rounds {
    ending: GuildLaunchEnding,
    store: Arc<InMemoryGuildLaunchEndingStore>,
}

fn rounds_for(launches: &Launches, policy: GuildLaunchPolicy) -> Rounds {
    rounds_within(launches, policy, None)
}

/// The rounds when a turn begun under a grant may wait `approval_wait` for
/// one approval.
fn rounds_within(
    launches: &Launches,
    policy: GuildLaunchPolicy,
    approval_wait: Option<Duration>,
) -> Rounds {
    let store = Arc::new(InMemoryGuildLaunchEndingStore::over(
        launches.grants.clone(),
        launches.uses.clone(),
    ));
    let service = launches.service(policy, Arc::new(AvailableAccounts));
    let queue = launches.store.clone();
    Rounds {
        ending: GuildLaunchEnding::new(service, store.clone(), queue, approval_wait),
        store,
    }
}

fn round(uses: usize, active: usize, stopping: usize) -> GuildLaunchEndingRound {
    GuildLaunchEndingRound {
        uses,
        active,
        stopping,
        ..GuildLaunchEndingRound::default()
    }
}

impl Launches {
    async fn stored(&self) -> GuildLaunchGrant {
        self.grants
            .get(&self.grant.grant_id)
            .await
            .unwrap()
            .unwrap()
    }

    /// How the grant ended, and how far its ending has come.
    async fn ending(&self) -> Option<(GuildLaunchEndReason, GuildLaunchEndPhase)> {
        self.stored().await.end.map(|end| (end.reason, end.phase))
    }

    /// The one notice the grant leaves, owed from `at`.
    fn notice(&self, at: &str) -> GuildArchiveTodo {
        GuildArchiveTodo::owed(&self.grant, at).unwrap()
    }

    /// A use of the grant waiting on a command of the Agent's queue.
    async fn waiting(&self, key: &str) -> (GuildLaunchUse, AdmittedAgentCommand) {
        let command = queue(&self.store, &self.agent, "owner", key).await;
        let waiting = GuildLaunchUse::admitted(
            GuildLaunchUseId::generate(),
            &self.grant,
            key,
            command.receipt.envelope.command_id.clone(),
            command.receipt.response_id.clone().unwrap(),
            GRANTED,
        );
        self.uses.put(waiting.clone());
        (waiting, command)
    }

    /// A use of the grant whose command began turn `turn`.
    async fn running(&self, key: &str, turn: u64) -> (GuildLaunchUse, AdmittedAgentCommand) {
        let (mut running, command) = self.waiting(key).await;
        running.state = GuildLaunchUseState::Started;
        running.turn_sequence = Some(turn);
        running.started_at = Some(SOON.into());
        running.validate().unwrap();
        self.uses.put(running.clone());
        (running, command)
    }

    fn finished(&self, running: &GuildLaunchUse) {
        let mut finished = running.clone();
        finished.state = GuildLaunchUseState::Ended;
        finished.settled_at = Some(SOON.into());
        finished.validate().unwrap();
        self.uses.put(finished);
    }
}

#[tokio::test]
async fn a_round_with_nothing_to_end_makes_three_reads_and_changes_nothing() {
    let empty = Launches::new().await;
    let quiet = rounds_for(&empty, policy());
    assert_eq!(quiet.ending.round().await, round(0, 0, 0));
    assert_eq!(quiet.store.scans(), 3);

    // A grant in force is read and left as it is.
    let launches = Launches::granted().await;
    let rounds = rounds_for(&launches, policy());
    assert_eq!(rounds.ending.round().await, round(0, 1, 0));
    assert_eq!(launches.stored().await, launches.grant);
    assert_eq!(rounds.store.todos(), vec![]);
    assert_eq!(rounds.store.scans(), 3);
}

#[tokio::test]
async fn an_active_grant_ends_once_it_ran_out_or_no_longer_speaks_for_its_share() {
    // Its time is up. The switch and the limits have no say in an ending.
    let launches = Launches::granted().await;
    let rounds_of = |launches: &Launches| rounds_for(launches, GuildLaunchPolicy::default());
    let rounds = rounds_of(&launches);
    launches.grants.set_now(LAPSED);
    assert_eq!(rounds.ending.round().await, round(0, 1, 1));
    assert_eq!(launches.ending().await, Some((Expired, Done)));
    let notice = launches.notice(LAPSED);
    assert_eq!(notice.expires_at, FORGOTTEN);
    assert_eq!(rounds.store.todos(), vec![notice.clone()]);
    // An ended grant whose ending is complete is in no scan again.
    assert_eq!(rounds.ending.round().await, round(0, 0, 0));
    assert_eq!(rounds.store.todos(), vec![notice]);

    // The owner changed the share after granting.
    for state in [GuildShareState::Cancelled, GuildShareState::Closed] {
        let launches = Launches::granted().await;
        launches.share_moved_on(state).await;
        let rounds = rounds_of(&launches);
        assert_eq!(rounds.ending.round().await, round(0, 1, 1));
        assert_eq!(launches.ending().await, Some((ShareChanged, Done)));
        assert_eq!(rounds.store.todos(), vec![launches.notice(SOON)]);
    }
    // The share is gone.
    let mut launches = Launches::new().await;
    launches.grant.share_id = GuildShareId::generate();
    launches.grants.insert(&launches.grant).await.unwrap();
    let rounds = rounds_of(&launches);
    assert_eq!(rounds.ending.round().await, round(0, 1, 1));
    assert_eq!(launches.ending().await, Some((ShareChanged, Done)));

    // A share read at an earlier version than the grant was bound to says
    // nothing about the grant.
    let mut launches = Launches::new().await;
    launches.grant.mapping_version = 2;
    launches.grants.insert(&launches.grant).await.unwrap();
    let rounds = rounds_of(&launches);
    assert_eq!(rounds.ending.round().await, round(0, 1, 0));
    assert_eq!(launches.stored().await, launches.grant);
    assert_eq!(rounds.store.todos(), vec![]);
}

#[tokio::test]
async fn a_grant_that_took_every_start_ends_after_its_last_run_and_stops_nothing() {
    let launches = Launches::used(3, 20).await;
    let (running, command) = launches.running("run-20", 7).await;
    let rounds_of = |launches: &Launches, total| {
        let policy = GuildLaunchPolicy {
            total_limit: NonZeroU32::new(total),
            ..policy()
        };
        rounds_for(launches, policy)
    };
    let rounds = rounds_of(&launches, 20);

    // The last run is still going: the grant stays as it is.
    assert_eq!(rounds.ending.round().await, round(1, 1, 0));
    assert_eq!(launches.stored().await, launches.grant);
    assert_eq!(rounds.store.todos(), vec![]);

    // It finishes by itself, and only then does the grant end.
    launches.finished(&running);
    assert_eq!(rounds.ending.round().await, round(0, 1, 1));
    assert_eq!(launches.ending().await, Some((Exhausted, Done)));
    assert_eq!(rounds.store.todos(), vec![launches.notice(SOON)]);
    // Nothing was asked of the Agent on the way.
    let id = &command.receipt.envelope.command_id;
    let kept = launches.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(kept.status, AgentResponseStatus::Queued);

    // A total lowered below what was already used ends it the same way.
    let launches = Launches::used(3, 20).await;
    let rounds = rounds_of(&launches, 5);
    assert_eq!(rounds.ending.round().await, round(0, 1, 1));
    assert_eq!(launches.ending().await, Some((Exhausted, Done)));

    // Short of the total, or with no total to compare with, it stands.
    for policy in [
        policy(),
        GuildLaunchPolicy {
            total_limit: None,
            ..policy()
        },
    ] {
        let launches = Launches::used(3, 19).await;
        let rounds = rounds_for(&launches, policy);
        assert_eq!(rounds.ending.round().await, round(0, 1, 0));
        assert_eq!(launches.stored().await, launches.grant);
    }
}

#[tokio::test]
async fn an_ended_grants_waiting_command_is_refused_and_its_ending_completes() {
    let launches = Launches::granted().await;
    let (waiting, command) = launches.waiting("run-1").await;
    let id = &launches.grant.grant_id;
    launches.grants.end(id, Revoked).await.unwrap();
    let rounds = rounds_for(&launches, GuildLaunchPolicy::default());

    assert_eq!(rounds.ending.round().await, round(1, 0, 1));
    let refused = launches
        .store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.unwrap().code,
        CommandFailureCode::AuthorityRevoked
    );
    assert_eq!(refused.work.dispatch, None);
    let settled = launches.uses.rows();
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].use_id, waiting.use_id);
    assert_eq!(settled[0].state, GuildLaunchUseState::Refused);
    assert_eq!(settled[0].refusal.as_deref(), Some("authority_revoked"));
    assert_eq!(launches.ending().await, Some((Revoked, Done)));
    assert_eq!(rounds.store.todos(), vec![launches.notice(SOON)]);
}

#[tokio::test]
async fn an_ending_stays_open_until_the_run_it_started_has_really_finished() {
    let launches = Launches::granted().await;
    let (running, _) = launches.running("run-1", 7).await;
    let id = &launches.grant.grant_id;
    launches.grants.end(id, Revoked).await.unwrap();
    let rounds = rounds_for(&launches, GuildLaunchPolicy::default());

    // However many rounds pass, the grant reads as stopping while its run
    // has not settled, and it leaves one notice.
    for _ in 0..3 {
        let met = rounds.ending.round().await;
        assert_eq!((met.uses, met.active, met.stopping), (1, 0, 1));
        assert_eq!(launches.ending().await, Some((Revoked, Stopping)));
        assert!(rounds.store.todos().len() <= 1);
        assert_eq!(launches.uses.rows(), vec![running.clone()]);
    }
    launches.finished(&running);
    assert_eq!(rounds.ending.round().await, round(0, 0, 1));
    assert_eq!(launches.ending().await, Some((Revoked, Done)));
    assert_eq!(rounds.store.todos(), vec![launches.notice(SOON)]);
}

#[tokio::test]
async fn a_round_takes_a_bounded_number_of_records_and_later_rounds_take_the_rest() {
    let launches = Launches::new().await;
    let lapsed = ROUND_ROWS + 3;
    for _ in 0..lapsed {
        let mut grant = launches.grant.clone();
        grant.grant_id = GuildLaunchGrantId::generate();
        grant.share_id = GuildShareId::generate();
        launches.grants.insert(&grant).await.unwrap();
    }
    launches.grants.set_now(LAPSED);
    let rounds = rounds_for(&launches, policy());
    let done = || {
        let rows = launches.grants.rows();
        let done = |row: &&GuildLaunchGrant| row.end.as_ref().is_some_and(|end| end.phase == Done);
        rows.iter().filter(done).count()
    };

    let first = rounds.ending.round().await;
    assert_eq!((first.active, first.stopping), (ROUND_ROWS, ROUND_ROWS));
    assert_eq!(done(), ROUND_ROWS);
    // The scans go on where they stopped and then start over, so within
    // two more rounds nothing is left.
    let second = rounds.ending.round().await;
    assert_eq!(second.active, 3);
    let third = rounds.ending.round().await;
    assert_eq!(third.active, 0);
    assert_eq!(second.stopping + third.stopping, 3);
    assert_eq!(done(), lapsed);
    assert_eq!(rounds.store.todos().len(), lapsed);
    assert_eq!(rounds.ending.round().await, round(0, 0, 0));
}

/// The queued command an ended grant leaves to interrupt turn `turn`.
fn stop(
    launches: &Launches,
    queued: &AdmittedAgentCommand,
    turn: Option<u64>,
) -> AdmittedAgentCommand {
    let mut stop = queued.clone();
    let envelope = &mut stop.receipt.envelope;
    envelope.command = AgentCommand::Interrupt;
    envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    envelope.authorization = launches.grant.command_authority();
    stop.target_turn = turn;
    stop
}

#[tokio::test]
async fn a_grants_stop_reaches_only_the_turn_its_own_use_started() {
    let launches = Launches::granted().await;
    let (running, queued) = launches.running("run-1", 7).await;
    let id = launches.grant.grant_id.clone();
    // Neither the switch nor a limit is asked: what began stays stoppable.
    let service = launches.service(GuildLaunchPolicy::default(), Arc::new(AvailableAccounts));
    let (authorizer, others) = launches.authorizer(service);
    let judged = |command: AdmittedAgentCommand| {
        let authorizer = &authorizer;
        let access = &launches.access;
        async move { authorizer.authorize_queued_command(access, &command).await }
    };
    let aimed = stop(&launches, &queued, Some(7));

    // A grant in force stops nothing.
    assert!(revoked(judged(aimed.clone()).await));
    launches.grants.end(&id, Revoked).await.unwrap();
    let execution = match judged(aimed.clone()).await {
        Ok(QueuedCommandAuthorization::Execute(execution)) => execution,
        other => panic!("an ended grant stops its own turn: {:?}", other.is_ok()),
    };
    assert!(!execution
        .caller()
        .authorization
        .allows(Capability::UseOwnSandboxes));
    assert_eq!(others.0.load(Ordering::SeqCst), 0);

    // Any other turn, or none, is not its to stop.
    assert!(revoked(judged(stop(&launches, &queued, Some(8))).await));
    assert!(revoked(judged(stop(&launches, &queued, None)).await));
    // Nor is anything but an interrupt in the owner's name through the API.
    let mut steer = aimed.clone();
    steer.receipt.envelope.command = AgentCommand::Steer {
        input: AgentInput::text("Do something else."),
    };
    assert!(revoked(judged(steer).await));
    let mut human = aimed.clone();
    human.receipt.envelope.actor = AgentActor::Human {
        subject: SubjectId::new("owner"),
    };
    assert!(revoked(judged(human).await));

    // A use that has not started a turn, one that belongs to another
    // grant, and one that has settled are no target either.
    let mut waiting = running.clone();
    waiting.state = GuildLaunchUseState::Admitted;
    waiting.turn_sequence = None;
    waiting.started_at = None;
    launches.uses.put(waiting);
    assert!(revoked(judged(aimed.clone()).await));
    let mut foreign = running.clone();
    foreign.grant_id = Some(GuildLaunchGrantId::generate());
    launches.uses.put(foreign);
    assert!(revoked(judged(aimed.clone()).await));
    launches.finished(&running);
    assert!(revoked(judged(aimed.clone()).await));

    // A grant that used up its total lets its last turn finish.
    let launches = Launches::granted().await;
    let (_, queued) = launches.running("run-1", 7).await;
    let id = launches.grant.grant_id.clone();
    launches.grants.end(&id, Exhausted).await.unwrap();
    let (authorizer, _) = launches.authorizer(launches.serving());
    assert!(revoked(
        authorizer
            .authorize_queued_command(&launches.access, &stop(&launches, &queued, Some(7)))
            .await
    ));
}

#[tokio::test]
async fn a_share_keeps_a_bounded_number_of_bare_refusals_and_none_younger_than_a_day() {
    let launches = Launches::granted().await;
    let at = |seconds: u64| {
        layer2_core::rfc3339_at(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
    };
    let start = layer2_core::seconds_from_rfc3339(GRANTED).unwrap();
    let refusal = |key: String, seconds: u64| {
        let at = at(start + seconds);
        let mut refused = GuildLaunchUse::admitted(
            GuildLaunchUseId::generate(),
            &launches.grant,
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
    // A refusal that stands for a command is never counted or dropped.
    let (_, command) = launches.waiting("commanded").await;
    let mut commanded = launches.uses.rows().remove(0);
    commanded.state = GuildLaunchUseState::Refused;
    commanded.refusal = Some("queue_timeout".into());
    commanded.settled_at = Some(GRANTED.into());
    launches.uses.put(commanded.clone());
    assert_eq!(
        commanded.command_id.as_ref(),
        Some(&command.receipt.envelope.command_id)
    );

    for index in 0..REFUSALS_KEPT {
        let refused = refusal(format!("run-{index}"), index as u64);
        assert_eq!(launches.uses.refuse(&refused).await, Ok(refused));
    }
    let share = &launches.share.share_id;
    let uses = &launches.uses;
    let kept = |key: &str| {
        let key = key.to_owned();
        async move { uses.for_key(share, &key).await.unwrap() }
    };
    assert_eq!(launches.uses.rows().len(), REFUSALS_KEPT + 1);

    // Full, and the oldest has not stood for a day: the new key gets no
    // answer and no record, and every key keeps the answer it had.
    let early = refusal("early".into(), REFUSAL_KEPT_SECONDS - 1);
    assert_eq!(
        launches.uses.refuse(&early).await,
        Err(GuildShareError::Unavailable)
    );
    assert_eq!(kept("early").await, None);
    assert!(kept("run-0").await.is_some());
    // A key that already has its answer still gets it back.
    let again = refusal("run-7".into(), REFUSAL_KEPT_SECONDS - 1);
    assert_eq!(
        launches.uses.refuse(&again).await.unwrap().use_id,
        kept("run-7").await.unwrap().use_id
    );

    // Once the oldest has stood for a day it makes room, and only it.
    let late = refusal("late".into(), REFUSAL_KEPT_SECONDS + 1);
    assert_eq!(launches.uses.refuse(&late).await, Ok(late));
    assert_eq!(kept("run-0").await, None);
    assert!(kept("run-1").await.is_some());
    assert_eq!(kept("commanded").await, Some(commanded));
    assert_eq!(launches.uses.rows().len(), REFUSALS_KEPT + 1);
}

#[path = "guild_launch_marks_tests.rs"]
mod marks;
#[path = "guild_launch_outcome_tests.rs"]
mod outcome;

async fn exhausted_start() -> (Launches, GuildLaunchUse) {
    let l = Launches::used(3, 20).await;
    let (running, _) = l.running("run_1", 3).await;
    l.finished(&running);
    rounds_for(&l, policy()).ending.round().await;
    assert_eq!(l.ending().await, Some((Exhausted, Done)));
    let finished = l.uses.rows().pop().unwrap();
    assert_eq!(finished.state, GuildLaunchUseState::Ended);
    (l, finished)
}

#[tokio::test]
async fn guild_question_exhausted_grant_keeps_the_last_result_once() {
    let (l, finished) = exhausted_start().await;
    crate::guild_shares::work::GuildRunner::check_exhausted_start(l.serving(), finished, None)
        .await;
}

#[tokio::test]
async fn guild_question_exhausted_grant_still_pauses_on_the_last_start() {
    use crate::guild_shares::work::{GuildQuestionState, GuildRunner};
    let (l, finished) = exhausted_start().await;
    let service = l.serving();
    for question in [
        GuildQuestionState::Posted("ask_one".into()),
        GuildQuestionState::Pending("Which?".into()),
    ] {
        GuildRunner::check_exhausted_start(service.clone(), finished.clone(), Some(question)).await;
    }
    assert!(service
        .question_granted(&finished, WORKSPACE)
        .await
        .unwrap());
    assert!(!l.stored().await.open_at(&l.share, SOON));
    l.grants.set_now(EXPIRES);
    assert!(!service
        .question_granted(&finished, WORKSPACE)
        .await
        .unwrap());
    l.grants.set_now(SOON);
    l.share_moved_on(GuildShareState::Active).await;
    assert!(!service
        .question_granted(&finished, WORKSPACE)
        .await
        .unwrap());
}

#[tokio::test]
async fn guild_question_other_grant_end_reasons_deny_delivery() {
    for reason in [
        Revoked,
        Expired,
        ShareChanged,
        GuildLaunchEndReason::RemovedFromWorkspace,
    ] {
        let l = Launches::granted().await;
        let (record, _) = l.running("run_1", 3).await;
        if reason == Expired {
            l.grants.set_now(EXPIRES);
        }
        l.grants.end(&l.grant.grant_id, reason).await.unwrap();
        assert_eq!(l.stored().await.end.unwrap().reason, reason);
        assert!(
            !l.serving()
                .question_granted(&record, WORKSPACE)
                .await
                .unwrap(),
            "{reason:?}"
        );
    }
}
