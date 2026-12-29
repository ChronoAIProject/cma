//! Launch grants held to their owners' accounts, on the in-memory stores:
//! the question asked before a run is taken, the notices that an owner can
//! no longer sign in, and the pass over every owner. What follows an ended
//! grant is the ending rounds' work and is tested with them.
use super::*;
use crate::guild_shares::launch::{
    GuildLaunchEndPhase, GuildLaunchNoticeRound, GuildLaunchOwnerPass, GuildLaunchOwners,
    GuildLaunchReadiness, GuildLaunchWithdrawal, InMemoryGuildLaunchEndingStore,
};
use layer2_core::account_presence::{
    AccountAnswer, AccountDisableNotice, AccountNoticeStore, AccountPresence,
    AccountPresenceUnknown, InMemoryAccountNoticeStore,
};
use GuildLaunchReadiness::{Ready, Refused};

/// Five minutes after `GRANTED`, the grace a notice allows.
const GRACE_OVER: &str = "2026-12-23T10:05:00Z";
/// After `SOON`.
const LATER: &str = "2026-12-23T12:30:00Z";
/// 2026-12-22T08:00:00Z in milliseconds since the Unix epoch: a time the
/// source of identities may name as when a person was last disabled.
const DISABLED_ONCE: i64 = 1_797_926_400_000;
/// The next instant that can be told from it.
const DISABLED_AGAIN: i64 = DISABLED_ONCE + 1;

struct Owners {
    owners: GuildLaunchOwners,
    notices: Arc<InMemoryAccountNoticeStore>,
}

fn owners_of(launches: &Launches) -> Owners {
    let scan = Arc::new(InMemoryGuildLaunchEndingStore::over(
        launches.grants.clone(),
        launches.uses.clone(),
    ));
    let notices = Arc::new(InMemoryAccountNoticeStore::default());
    notices.set_now(SOON);
    Owners {
        owners: GuildLaunchOwners::new(launches.serving(), notices.clone(), scan),
        notices,
    }
}

fn notice(id: &str, subject: &SubjectId, disabled_at: &str) -> AccountDisableNotice {
    AccountDisableNotice {
        notice_id: id.into(),
        subject: subject.clone(),
        disabled_at: disabled_at.into(),
    }
}

impl Launches {
    fn owner(&self) -> &SubjectId {
        &self.share.owner
    }

    async fn ready_now(&self) -> Result<GuildLaunchReadiness, GuildLaunchStartError> {
        self.serving().ready(&self.share.share_id, WORKSPACE).await
    }

    /// The grant ended as its owner's own revocation would end it, at `at`.
    async fn revoked_at(&self, at: &str) -> bool {
        let end = self.grants.get(&self.grant.grant_id).await.unwrap();
        let end = end.unwrap().end;
        end.is_some_and(|end| {
            end.reason == GuildLaunchEndReason::Revoked
                && end.phase == GuildLaunchEndPhase::Stopping
                && end.at == at
        })
    }

    async fn stands(&self) -> bool {
        let grant = self.grants.get(&self.grant.grant_id).await.unwrap();
        grant.unwrap().state == GuildLaunchGrantState::Active
    }

    /// An active grant of another share, given by `owner` at `granted_at`.
    async fn another_grant(&self, owner: &str, granted_at: &str) -> GuildLaunchGrant {
        let grant = GuildLaunchGrant {
            grant_id: GuildLaunchGrantId::generate(),
            owner: SubjectId::new(owner),
            share_id: GuildShareId::generate(),
            granted_at: granted_at.into(),
            key_sha256: layer2_core::document_artifacts::digest(granted_at.as_bytes()),
            ..self.grant.clone()
        };
        self.grants.insert(&grant).await.unwrap();
        grant
    }

    async fn active(&self, grant: &GuildLaunchGrant) -> bool {
        let grant = self.grants.get(&grant.grant_id).await.unwrap().unwrap();
        grant.state == GuildLaunchGrantState::Active
    }

    /// Records `grant` as given while the source named `at` as when its
    /// owner was last disabled, or named no such time.
    fn given_knowing(&self, grant: &GuildLaunchGrant, at: Option<i64>) {
        let keep = |grant: &mut GuildLaunchGrant| grant.owner_last_disabled_ms = at;
        self.grants.amend(&grant.grant_id, keep);
    }

    /// From now on the source names `at` as when `owner` was last disabled.
    fn back_since(&self, owner: &str, at: Option<i64>) {
        let owner = SubjectId::new(owner);
        self.accounts.set_last_disabled(&owner, at);
    }
}

#[tokio::test]
async fn a_run_is_taken_only_once_its_owner_is_known_to_sign_in() {
    // The owner can sign in: the share is ready, and the one question
    // named them alone.
    let launches = Launches::granted().await;
    assert_eq!(launches.ready_now().await, Ok(Ready));
    assert_eq!(launches.accounts.asked(), [vec![launches.owner().clone()]]);
    assert!(launches.stands().await);

    // They no longer can: their grant is ended as if they had revoked it.
    // Asked again, the share is refused from the records, as for any grant
    // its owner took back, and nobody is asked a second time.
    let launches = Launches::granted().await;
    launches.accounts.set_present(launches.owner(), false);
    let unavailable = Err(GuildLaunchStartError::Unavailable);
    assert_eq!(launches.ready_now().await, unavailable);
    assert!(launches.revoked_at(SOON).await);
    assert_eq!(
        launches.ready_now().await,
        Ok(Refused(refusal::NOT_GRANTED))
    );
    assert_eq!(launches.accounts.asked().len(), 1);
    assert_eq!(launches.uses.rows(), vec![]);

    // A run asked for outright ends the grant too, and is refused for good
    // in the same call: judged again, it found no grant to ask about.
    let launches = Launches::granted().await;
    launches.accounts.set_present(launches.owner(), false);
    let refused = launches.admit_run("run-1").await.unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused);
    assert_eq!(refused.refusal.as_deref(), Some(refusal::NOT_GRANTED));
    assert_eq!((&refused.command_id, refused.turn_sequence), (&None, None));
    assert!(launches.revoked_at(SOON).await);
    assert_eq!(launches.uses.rows(), vec![refused.clone()]);
    // The key keeps that answer when the owner is let back in.
    launches.accounts.set_present(launches.owner(), true);
    assert_eq!(launches.admit_run("run-1").await, Ok(refused));
    assert_eq!(launches.accounts.asked().len(), 1);
}

#[tokio::test]
async fn a_run_is_not_taken_on_a_grant_its_owner_was_disabled_after_giving() {
    let unavailable = Err(GuildLaunchStartError::Unavailable);

    // The owner can sign in, but the source names a time they were
    // disabled and the grant was given when it named none: they were
    // disabled since. The grant is ended as if they had revoked it, and
    // asked again the share is refused from the records.
    let launches = Launches::granted().await;
    launches.back_since("owner", Some(DISABLED_ONCE));
    assert_eq!(launches.ready_now().await, unavailable);
    assert!(launches.revoked_at(SOON).await);
    assert_eq!(
        launches.ready_now().await,
        Ok(Refused(refusal::NOT_GRANTED))
    );
    assert_eq!(launches.accounts.asked().len(), 1);
    assert_eq!(launches.uses.rows(), vec![]);

    // Disabled once before the grant and again after it: the time named
    // is another one, a millisecond apart or more. A run asked for
    // outright is refused for good in the same call.
    let launches = Launches::granted().await;
    launches.given_knowing(&launches.grant, Some(DISABLED_ONCE));
    launches.back_since("owner", Some(DISABLED_AGAIN));
    let refused = launches.admit_run("run-1").await.unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused);
    assert_eq!(refused.refusal.as_deref(), Some(refusal::NOT_GRANTED));
    assert_eq!((&refused.command_id, refused.turn_sequence), (&None, None));
    assert!(launches.revoked_at(SOON).await);

    // Only the grant asked about is ended. What the owner gave after they
    // came back was given knowing that time, and stands.
    let launches = Launches::granted().await;
    let since = launches.another_grant("owner", GRANTED).await;
    launches.given_knowing(&since, Some(DISABLED_ONCE));
    launches.back_since("owner", Some(DISABLED_ONCE));
    assert_eq!(launches.ready_now().await, unavailable);
    assert!(launches.revoked_at(SOON).await);
    assert!(launches.active(&since).await);
}

#[tokio::test]
async fn a_grant_stands_while_the_source_names_the_time_kept_with_it_or_none() {
    // The same time as when the grant was given: nothing happened since.
    let launches = Launches::granted().await;
    launches.given_knowing(&launches.grant, Some(DISABLED_ONCE));
    launches.back_since("owner", Some(DISABLED_ONCE));
    assert_eq!(launches.ready_now().await, Ok(Ready));
    assert!(launches.stands().await);

    // No time at all, where one was kept. Being disabled does not take
    // the time away, so this is the source answering as an earlier
    // version of itself, and nobody's grant is ended for that.
    let launches = Launches::granted().await;
    launches.given_knowing(&launches.grant, Some(DISABLED_ONCE));
    launches.back_since("owner", None);
    assert_eq!(launches.ready_now().await, Ok(Ready));
    assert!(launches.stands().await);
    assert_eq!(launches.accounts.asked().len(), 1);
}

#[tokio::test]
async fn without_an_answer_a_run_waits_and_nothing_is_ended_or_recorded() {
    let launches = Launches::granted().await;
    launches.accounts.fall_silent(true);
    let unavailable = GuildLaunchStartError::Unavailable;
    assert_eq!(launches.ready_now().await, Err(unavailable.clone()));
    assert_eq!(launches.admit_run("run-1").await, Err(unavailable.clone()));
    assert_eq!(launches.accounts.asked().len(), 2);
    // The grant stands, the key has no answer and may be presented again.
    assert!(launches.stands().await);
    assert_eq!(launches.uses.rows(), vec![]);
    assert_eq!(launches.marks.rows(), vec![]);
    launches.nothing_was_queued().await;

    // An answer that is not exactly one for the one person asked about is
    // no answer either.
    struct Garbled(usize);
    #[async_trait]
    impl AccountPresence for Garbled {
        async fn present(
            &self,
            _: &[SubjectId],
        ) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
            Ok(vec![AccountAnswer::ABSENT; self.0])
        }
    }
    for answers in [0, 2] {
        let launches = Launches::granted().await;
        let service = GuildLaunchService::new(
            Arc::new(GuildShareService::new(
                launches.shares.clone(),
                Arc::new(StoredAgents(launches.store.clone())),
                Arc::new(AvailableAccounts),
                true,
            )),
            launches.grants.clone(),
            launches.uses.clone(),
            launches.marks.clone(),
            Arc::new(AvailableAccounts),
            Arc::new(Garbled(answers)),
            launches.commands.clone(),
            launches.store.clone(),
            policy(),
        );
        let ready = service.ready(&launches.share.share_id, WORKSPACE).await;
        assert_eq!(ready, Err(unavailable.clone()), "{answers} answers");
        assert!(launches.stands().await);
    }
}

#[tokio::test]
async fn nobody_is_asked_about_for_a_run_that_would_not_begin_anyway() {
    // Today's starts are used up.
    let spent = Launches::used(5, 5).await;
    assert!(matches!(
        spent.admit_run("run-1").await,
        Err(GuildLaunchStartError::DailyLimitReached { .. })
    ));
    // Another workspace's run is refused for good.
    let other = Launches::granted().await;
    let service = other.serving();
    let refused = service.admit_run(&other.share.share_id, "gws_other", "run-1", "Run it.");
    assert_eq!(
        refused.await.unwrap().refusal.as_deref(),
        Some(refusal::WORKSPACE_MISMATCH)
    );
    // The Agent has a turn running.
    let busy = Launches::granted().await;
    let mut agent = busy.store.get_agent(&busy.agent.id).await.unwrap().unwrap();
    let revision = agent.revision;
    agent.conversation.active_turn = Some(7);
    agent.revision += 1;
    busy.store.save_agent(revision, agent).await.unwrap();
    assert_eq!(
        busy.ready_now().await,
        Err(GuildLaunchStartError::AgentBusy)
    );
    for launches in [&spent, &other, &busy] {
        assert_eq!(launches.accounts.asked(), Vec::<Vec<SubjectId>>::new());
    }
}

/// Says the owner cannot sign in, but not before they were let back in
/// and gave a new grant.
struct LetBackIn {
    grants: Arc<InMemoryGuildLaunchGrantStore>,
    old: GuildLaunchGrant,
}

#[async_trait]
impl AccountPresence for LetBackIn {
    async fn present(&self, _: &[SubjectId]) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
        let revoked = GuildLaunchEndReason::Revoked;
        self.grants.end(&self.old.grant_id, revoked).await.unwrap();
        self.grants.set_now(LATER);
        let renewed = GuildLaunchGrant {
            grant_id: GuildLaunchGrantId::generate(),
            granted_at: LATER.into(),
            key_sha256: layer2_core::document_artifacts::digest(b"renewed"),
            ..self.old.clone()
        };
        self.grants.insert(&renewed).await.unwrap();
        Ok(vec![AccountAnswer::ABSENT])
    }
}

impl Launches {
    /// The service asking a source whose answer comes only after the owner
    /// was let back in.
    fn asking_late(&self) -> Arc<GuildLaunchService> {
        Arc::new(GuildLaunchService::new(
            Arc::new(GuildShareService::new(
                self.shares.clone(),
                Arc::new(StoredAgents(self.store.clone())),
                Arc::new(AvailableAccounts),
                true,
            )),
            self.grants.clone(),
            self.uses.clone(),
            self.marks.clone(),
            Arc::new(AvailableAccounts),
            Arc::new(LetBackIn {
                grants: self.grants.clone(),
                old: self.grant.clone(),
            }),
            self.commands.clone(),
            self.store.clone(),
            policy(),
        ))
    }
}

#[tokio::test]
async fn a_grant_given_while_the_answer_was_on_its_way_is_left_standing() {
    let launches = Launches::granted().await;
    let service = launches.asking_late();
    let ready = service.ready(&launches.share.share_id, WORKSPACE).await;
    assert_eq!(ready, Err(GuildLaunchStartError::Unavailable));
    // The store's clock had moved on by the time the answer came. Only
    // what was given up to the moment of asking was this answer's to end.
    let renewed = launches.grants.active(&launches.share.share_id).await;
    assert_eq!(renewed.unwrap().unwrap().granted_at, LATER);
}

#[tokio::test]
async fn a_pass_leaves_standing_a_grant_given_while_its_answer_was_on_its_way() {
    let launches = Launches::granted().await;
    let scan = InMemoryGuildLaunchEndingStore::over(launches.grants.clone(), launches.uses.clone());
    let notices = Arc::new(InMemoryAccountNoticeStore::default());
    let owners = GuildLaunchOwners::new(launches.asking_late(), notices, Arc::new(scan));

    // The pass reads the store's clock before each question, as the
    // question asked before a run does.
    let pass = owners.pass().await;
    assert_eq!((pass.asked, pass.absent, pass.ended), (1, 1, 0));
    assert!(pass.complete);
    let renewed = launches.grants.active(&launches.share.share_id).await;
    assert_eq!(renewed.unwrap().unwrap().granted_at, LATER);
}

#[tokio::test]
async fn withdrawing_ends_only_what_that_owner_gave_up_to_then() {
    let launches = Launches::granted().await;
    let service = launches.serving();
    let learned = GuildLaunchWithdrawal::Notice;
    let later = launches.another_grant("owner", LATER).await;
    let theirs = launches.another_grant("someone-else", GRANTED).await;

    // Before anything of theirs was given.
    let ended = service.withdraw(launches.owner(), "2026-12-23T09:59:59Z", learned);
    assert_eq!(ended.await, Ok(0));
    assert!(launches.stands().await);

    // Up to the very second the first was given.
    let ended = service.withdraw(launches.owner(), GRANTED, learned);
    assert_eq!(ended.await, Ok(1));
    assert!(launches.revoked_at(SOON).await);
    assert!(launches.active(&later).await);
    assert!(launches.active(&theirs).await);

    // Repeating it ends nothing more.
    let ended = service.withdraw(launches.owner(), GRANTED, learned);
    assert_eq!(ended.await, Ok(0));
    let ended = service.withdraw(launches.owner(), LATER, learned);
    assert_eq!(ended.await, Ok(1));
    assert!(!launches.active(&later).await);
    assert!(launches.active(&theirs).await);
}

#[tokio::test]
async fn a_notice_ends_the_grants_given_before_it_and_is_finished_after_its_grace() {
    let launches = Launches::granted().await;
    let rounds = owners_of(&launches);
    let theirs = launches.another_grant("someone-else", GRANTED).await;
    // The store's clock stands two minutes after the moment the notice names.
    launches.grants.set_now("2026-12-23T10:02:00Z");
    rounds.notices.set_now("2026-12-23T10:02:00Z");
    let disabled = notice("notice-1", launches.owner(), GRANTED);
    assert_eq!(rounds.notices.record(&disabled).await, Ok(true));

    let first = rounds.owners.round().await;
    let met = |ended, finished| GuildLaunchNoticeRound {
        notices: 1,
        ended,
        finished,
        deferred: 0,
    };
    assert_eq!(first, met(1, 0));
    assert!(launches.revoked_at("2026-12-23T10:02:00Z").await);
    assert!(launches.active(&theirs).await);
    // Put off until the grace is over: it still names its person, and a
    // round before then finds nothing due.
    assert_eq!(rounds.notices.rows()[0].due_at, GRACE_OVER);
    assert!(rounds.notices.rows()[0].subject.is_some());
    assert_eq!(
        rounds.owners.round().await,
        GuildLaunchNoticeRound::default()
    );

    // A grant whose request was already under way lands in between. The
    // last application, once the grace is over, ends it too.
    let landed = launches
        .another_grant("owner", "2026-12-23T10:01:00Z")
        .await;
    launches.grants.set_now(GRACE_OVER);
    rounds.notices.set_now(GRACE_OVER);
    assert_eq!(rounds.owners.round().await, met(1, 1));
    assert!(!launches.active(&landed).await);
    let row = &rounds.notices.rows()[0];
    assert!(row.finished && row.subject.is_none());
    assert_eq!(
        rounds.owners.round().await,
        GuildLaunchNoticeRound::default()
    );

    // Delivered again, it is not taken up again.
    assert_eq!(rounds.notices.record(&disabled).await, Ok(false));
    assert_eq!(
        rounds.owners.round().await,
        GuildLaunchNoticeRound::default()
    );
}

#[tokio::test]
async fn a_late_notice_leaves_alone_what_was_given_after_the_owner_was_let_back_in() {
    // The grant was given at `GRANTED`. The notice names a moment an hour
    // earlier and arrives two hours later.
    let launches = Launches::granted().await;
    let rounds = owners_of(&launches);
    let early = notice("notice-1", launches.owner(), "2026-12-23T09:00:00Z");
    rounds.notices.record(&early).await.unwrap();
    let round = rounds.owners.round().await;
    assert_eq!((round.notices, round.ended, round.finished), (1, 0, 1));
    assert!(launches.stands().await);

    // One dated far ahead counts from its arrival, so it reaches only
    // what was given up to five minutes after that.
    let after = launches
        .another_grant("owner", "2026-12-23T12:05:01Z")
        .await;
    let ahead = notice("notice-2", launches.owner(), "2027-01-01T00:00:00Z");
    rounds.notices.record(&ahead).await.unwrap();
    let round = rounds.owners.round().await;
    assert_eq!((round.notices, round.ended, round.finished), (1, 1, 0));
    assert!(launches.revoked_at(SOON).await);
    assert!(launches.active(&after).await);
    assert_eq!(rounds.notices.rows()[1].due_at, "2026-12-23T12:05:00Z");
}

#[tokio::test]
async fn a_notice_that_cannot_be_acted_on_waits_for_a_later_round() {
    let launches = Launches::granted().await;
    let rounds = owners_of(&launches);
    rounds.notices.fail(true);
    let failed = GuildLaunchNoticeRound {
        deferred: 1,
        ..GuildLaunchNoticeRound::default()
    };
    assert_eq!(rounds.owners.round().await, failed);
    rounds.notices.fail(false);

    // A stamp that cannot be read ends nothing and stays recorded.
    let unreadable = notice("notice-1", launches.owner(), "yesterday");
    rounds.notices.record(&unreadable).await.unwrap();
    let round = rounds.owners.round().await;
    assert_eq!((round.notices, round.ended, round.deferred), (1, 0, 1));
    assert!(launches.stands().await);
    assert!(!rounds.notices.rows()[0].finished);
}

#[tokio::test]
async fn a_pass_asks_about_every_owner_once_and_ends_the_grants_of_the_absent() {
    let launches = Launches::granted().await;
    let rounds = owners_of(&launches);
    let second = launches.another_grant("owner", GRANTED).await;
    let theirs = launches.another_grant("someone-else", GRANTED).await;
    let gone = launches.another_grant("gone", GRANTED).await;
    launches
        .accounts
        .set_present(&SubjectId::new("gone"), false);

    let pass = rounds.owners.pass().await;
    assert_eq!(
        pass,
        GuildLaunchOwnerPass {
            asked: 3,
            absent: 1,
            returned: 0,
            ended: 1,
            unreadable: 0,
            complete: true,
        }
    );
    // One question named each owner once, however many grants they have.
    let asked = launches.accounts.asked();
    assert_eq!(asked.len(), 1);
    let mut named: Vec<_> = asked[0].iter().map(SubjectId::as_str).collect();
    named.sort_unstable();
    assert_eq!(named, ["gone", "owner", "someone-else"]);
    assert!(!launches.active(&gone).await);
    for standing in [&launches.grant, &second, &theirs] {
        assert!(launches.active(standing).await);
    }

    // With nobody left to end, a pass ends nothing.
    let pass = rounds.owners.pass().await;
    assert_eq!((pass.asked, pass.absent, pass.ended), (2, 0, 0));
    assert!(pass.complete);
}

#[tokio::test]
async fn a_pass_ends_the_grants_given_before_their_owner_was_last_disabled() {
    let launches = Launches::granted().await;
    let rounds = owners_of(&launches);
    // The owner was disabled and let back in. One grant they gave before,
    // when the source named no such time, and one after.
    let since = launches.another_grant("owner", GRANTED).await;
    launches.given_knowing(&since, Some(DISABLED_ONCE));
    launches.back_since("owner", Some(DISABLED_ONCE));
    // Disabled a second time since their grant.
    let twice = launches.another_grant("twice", GRANTED).await;
    launches.given_knowing(&twice, Some(DISABLED_ONCE));
    launches.back_since("twice", Some(DISABLED_AGAIN));
    // The source names no time where one was kept: not a change.
    let unnamed = launches.another_grant("unnamed", GRANTED).await;
    launches.given_knowing(&unnamed, Some(DISABLED_ONCE));
    // Never disabled, and cannot sign in.
    let steady = launches.another_grant("steady", GRANTED).await;
    let gone = launches.another_grant("gone", GRANTED).await;
    launches
        .accounts
        .set_present(&SubjectId::new("gone"), false);
    // Given after the question was asked, by this store's clock: not this
    // answer's to end, whatever time it names.
    let late = launches.another_grant("late", LATER).await;
    launches.back_since("late", Some(DISABLED_ONCE));

    let pass = rounds.owners.pass().await;
    assert_eq!(
        pass,
        GuildLaunchOwnerPass {
            asked: 6,
            absent: 1,
            returned: 3,
            ended: 3,
            unreadable: 0,
            complete: true,
        }
    );
    assert_eq!(launches.accounts.asked().len(), 1);
    assert!(launches.revoked_at(SOON).await);
    for ended in [&twice, &gone] {
        assert!(!launches.active(ended).await);
    }
    for standing in [&since, &unnamed, &steady, &late] {
        assert!(launches.active(standing).await);
    }

    // What was ended stays ended and nothing else follows it.
    let pass = rounds.owners.pass().await;
    assert_eq!((pass.asked, pass.absent, pass.ended), (4, 0, 0));
    assert!(pass.complete);
}

#[tokio::test]
async fn a_pass_that_gets_no_answer_ends_nothing_and_says_it_is_incomplete() {
    let launches = Launches::granted().await;
    let rounds = owners_of(&launches);
    launches.accounts.set_present(launches.owner(), false);
    launches.accounts.fall_silent(true);
    assert_eq!(rounds.owners.pass().await, GuildLaunchOwnerPass::default());
    assert!(launches.stands().await);

    // Answered, the same pass ends the grant.
    launches.accounts.fall_silent(false);
    let pass = rounds.owners.pass().await;
    assert_eq!((pass.absent, pass.ended, pass.complete), (1, 1, true));
    assert!(launches.revoked_at(SOON).await);

    // No grant is active: nobody is asked about, and the pass is complete.
    let asked = launches.accounts.asked().len();
    let pass = rounds.owners.pass().await;
    assert_eq!((pass.asked, pass.complete), (0, true));
    assert_eq!(launches.accounts.asked().len(), asked);
}

#[tokio::test(start_paused = true)]
async fn the_rounds_pass_at_once_act_on_a_notice_when_woken_and_stop_when_told() {
    use std::time::Duration;
    let launches = Launches::granted().await;
    let Owners { owners, notices } = owners_of(&launches);
    let another = launches.another_grant("someone-else", GRANTED).await;
    let kept = launches.another_grant("a-third", GRANTED).await;
    let recorded = Arc::new(tokio::sync::Notify::new());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let woken = recorded.clone();
    let hour = Duration::from_secs(3600);
    let running = tokio::spawn(async move {
        let stopped = async { drop(stopped.await) };
        owners.run(hour, 2 * hour, &woken, stopped).await;
    });
    // Everything that can run does, and the clock moves by this much only.
    let idle = || tokio::time::sleep(Duration::from_millis(1));

    // The first pass is made straight away, about all three owners.
    idle().await;
    let asked = launches.accounts.asked();
    assert_eq!((asked.len(), asked[0].len()), (1, 3));
    assert!(launches.stands().await);

    // A notice recorded here is acted on without waiting out the pause,
    // and no pass is made for it.
    let disabled = notice("notice-1", launches.owner(), GRANTED);
    assert_eq!(notices.record(&disabled).await, Ok(true));
    recorded.notify_one();
    idle().await;
    assert!(launches.revoked_at(SOON).await);
    assert!(launches.active(&another).await);
    assert_eq!(launches.accounts.asked().len(), 1);

    // One recorded at another replica is met a pause later.
    let elsewhere = notice("notice-2", &SubjectId::new("someone-else"), GRANTED);
    assert_eq!(notices.record(&elsewhere).await, Ok(true));
    idle().await;
    assert!(launches.active(&another).await);
    tokio::time::sleep(hour).await;
    assert!(!launches.active(&another).await);
    assert_eq!(launches.accounts.asked().len(), 1);

    // The next pass comes when its time has, not with every round, and
    // asks about the one owner who still holds a grant.
    tokio::time::sleep(hour).await;
    idle().await;
    let asked = launches.accounts.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].as_slice(), std::slice::from_ref(&kept.owner));
    assert!(launches.active(&kept).await);

    stop.send(()).unwrap();
    running.await.unwrap();
}
