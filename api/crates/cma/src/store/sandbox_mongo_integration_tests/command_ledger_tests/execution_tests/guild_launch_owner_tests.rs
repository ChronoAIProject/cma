//! Launch grants held to their owners' accounts, on a real replica set: a
//! notice that an owner can no longer sign in, the question asked before a
//! run is taken, and the pass over every owner. Each ends a grant with the
//! write its owner's own revocation makes. What follows is the ending the
//! rounds already run, and these tests follow it to its end.
use super::*;
use crate::store::account_notices::COLLECTION as NOTICES;
use layer2_core::account_presence::{AccountDisableNotice, AccountNoticeStore};
use layer2_core::guild_shares::launch::{
    GuildLaunchNoticeRound, GuildLaunchOwnerPass, GuildLaunchOwners,
};
use layer2_core::guild_shares::GuildShareId;

/// A world whose runtime can be interrupted and tells what it was sent,
/// with the schema for notices in place.
async fn owned(prefix: &str) -> (World, Heard) {
    let (world, heard) = hearing(prefix, limits(5, 20)).await;
    crate::store::prepare_account_notices_for_test(&world.database).await;
    (world, heard)
}

impl Process {
    /// The rounds and the pass as this process runs them.
    fn owners(&self) -> GuildLaunchOwners {
        GuildLaunchOwners::new(
            self.launches.clone(),
            Arc::new(self.store.account_notices()),
            Arc::new(self.store.guild_launch_ending()),
        )
    }
}

impl World {
    /// A notice arrives that the owner was disabled `seconds` ago.
    async fn disabled(&self, id: &str, seconds: i64) {
        let notice = AccountDisableNotice {
            notice_id: id.into(),
            subject: self.agent.owner.clone(),
            disabled_at: at(-seconds),
        };
        let notices = self.process.store.account_notices();
        assert_eq!(notices.record(&notice).await, Ok(true));
    }

    async fn ready(&self) -> Result<GuildLaunchReadiness, GuildLaunchStartError> {
        let launches = &self.process.launches;
        launches.ready(&self.share.share_id, WORKSPACE).await
    }

    /// The run of `started` as the owner reads it.
    async fn run_of(&self, started: &GuildLaunchUse) -> GuildLaunchUse {
        let uses = self.uses().await;
        let found = uses.into_iter().find(|run| run.use_id == started.use_id);
        found.unwrap()
    }

    /// A grant of another share, given an hour ago by `owner`.
    async fn another_grant(&self, owner: &str) -> GuildLaunchGrant {
        let grant = GuildLaunchGrant {
            grant_id: GuildLaunchGrantId::generate(),
            owner: SubjectId::new(owner),
            share_id: GuildShareId::generate(),
            granted_at: at(-3600),
            key_sha256: layer2_core::document_artifacts::digest(owner.as_bytes()),
            ..self.grant.clone()
        };
        let grants = self.process.store.guild_launch_grants();
        grants.insert(&grant).await.unwrap();
        grant
    }

    /// A grant of another share, given an hour ago by `owner` while the
    /// source named `disabled` as when they were last disabled.
    async fn grant_given_knowing(&self, owner: &str, disabled: i64) -> GuildLaunchGrant {
        let grant = GuildLaunchGrant {
            grant_id: GuildLaunchGrantId::generate(),
            owner: SubjectId::new(owner),
            share_id: GuildShareId::generate(),
            granted_at: at(-3600),
            key_sha256: layer2_core::document_artifacts::digest(owner.as_bytes()),
            owner_last_disabled_ms: Some(disabled),
            ..self.grant.clone()
        };
        let grants = self.process.store.guild_launch_grants();
        grants.insert(&grant).await.unwrap();
        grant
    }

    async fn state_of(&self, grant: &GuildLaunchGrant) -> String {
        let row = self.row(GRANTS, grant.grant_id.as_str()).await;
        row.get_str("state").unwrap().to_owned()
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_notice_that_the_owner_was_disabled_ends_their_grant_and_stops_the_turn_it_started() {
    let (world, heard) = owned("guild_owner_notice").await;
    let store = &world.process.store;
    let (started, command, turn) = world.run("run-1").await;
    world.asks("approval-1").await;
    let replica = world.restarted(world.policy).await;
    let (owners, others) = (world.process.owners(), replica.owners());
    let ending = world.process.ending();
    let before = world.grant_row().await;

    // With no notice the rounds find nothing, and the grant stands.
    assert_eq!(owners.round().await, GuildLaunchNoticeRound::default());
    assert_eq!(world.ended().await, None);

    // The notice arrives. Two replicas take it up at once and the grant is
    // ended once, exactly as its owner's own revocation would end it.
    world.disabled("notice-1", 2).await;
    let (one, two) = tokio::join!(owners.round(), others.round());
    assert!(one.notices + two.notices >= 1);
    assert_eq!(one.ended + two.ended, 1);
    assert_eq!((one.deferred, two.deferred), (0, 0));
    assert_eq!(world.ended().await, stopping("revoked"));
    // The record gained its end and nothing else: a process that knows
    // nothing of notices reads it as any grant its owner took back.
    let after = world.grant_row().await;
    let mut fields: Vec<_> = after.keys().map(String::as_str).collect();
    fields.retain(|field| !before.contains_key(*field));
    assert_eq!(fields, ["end"]);
    let end = after.get_document("end").unwrap();
    let mut said: Vec<_> = end.keys().map(String::as_str).collect();
    said.sort_unstable();
    assert_eq!(said, ["at", "phase", "reason"]);
    // The notice waits for its grace to be over and still names its person.
    let notice = world.row(NOTICES, "notice-1").await;
    assert_eq!(notice.get_str("state").unwrap(), "pending");
    let named = notice.get_str("subject").unwrap();
    assert_eq!(named, world.agent.owner.as_str());
    assert_eq!((one.finished, two.finished), (0, 0));

    // Ending the grant stopped nothing by itself. An answer to the turn's
    // approval, from a session of the owner's that is still open, is
    // refused for good and never reaches the runtime.
    assert_eq!(heard.all(), ["prompt"]);
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
    let answer = world.answer("owner-answer", "approval-1", &command).await;
    world.process.work("replica-one", &answer).await;
    let id = &answer.receipt.envelope.command_id;
    let refused = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.map(|failure| failure.code),
        Some(CommandFailureCode::AuthorityRevoked)
    );
    assert_eq!(heard.all(), ["prompt"]);
    assert_eq!(world.pending().await, vec!["approval-1".to_owned()]);

    // The rounds that end any grant ask for the turn to stop, once.
    ending.round().await;
    replica.ending().round().await;
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].target_turn, Some(turn));
    replica.work("replica-two", &stops[0]).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    // Delivered is not stopped: the ending waits for the turn itself.
    ending.round().await;
    assert_eq!(world.ended().await, stopping("revoked"));
    assert_eq!(
        world.run_of(&started).await.state,
        GuildLaunchUseState::Started
    );

    // A run asked for meanwhile is refused for good. There is no grant to
    // hold to anybody's account, so nobody is asked about again.
    let asked = world.process.accounts.asked().len();
    let next = world.admit("run-2").await.unwrap();
    assert_eq!(next.state, GuildLaunchUseState::Refused);
    assert_eq!(next.refusal.as_deref(), Some(refusal::NOT_GRANTED));
    assert_eq!(world.process.accounts.asked().len(), asked);

    // The runtime reports the turn cancelled. Only now is the run stopped
    // and the ending complete, with its one notice to archive.
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::Cancelled).await,
        AgentResponseStatus::Cancelled
    );
    ending.round().await;
    assert_eq!(
        world.run_of(&started).await.state,
        GuildLaunchUseState::Stopped
    );
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await.len(), 1);
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    assert_eq!(world.stops().await.len(), 1);

    // Let back in, the owner gives a new grant. The old one stays ended.
    let request = GuildLaunchGrantRequest {
        expected_version: world.share.mapping_version,
        access: "owner".into(),
        expires_at: at(3600),
    };
    let share = &world.share.share_id;
    let renewed = world
        .grants
        .grant(&world.owner, share, &request, "grant-key-2");
    let (renewed, created) = renewed.await.unwrap();
    assert!(created);
    assert_eq!(world.ended().await, done("revoked"));

    // Once its grace is over the notice is applied a last time, finished,
    // and forgets its person. It covers what was given up to five minutes
    // after the moment it names, so the new grant is not its to end.
    let past = doc! {"$set": {"disabled_at": at(-900), "received_at": at(-898), "due_at": at(-1)}};
    world.write(NOTICES, "notice-1", past).await;
    let round = others.round().await;
    assert_eq!((round.notices, round.ended, round.finished), (1, 0, 1));
    let notice = world.row(NOTICES, "notice-1").await;
    assert_eq!(notice.get_str("state").unwrap(), "finished");
    assert!(!notice.contains_key("subject"));
    assert_eq!(world.state_of(&renewed.grant).await, "active");
    assert_eq!(owners.round().await, GuildLaunchNoticeRound::default());
    // A run under the new grant is taken as any other.
    let taken = world.admit("run-3").await.unwrap();
    assert_eq!(taken.state, GuildLaunchUseState::Admitted);
    assert_eq!(taken.grant_id.as_ref(), Some(&renewed.grant.grant_id));
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn while_nobody_answers_for_an_owner_no_run_is_taken_and_nothing_running_is_touched() {
    let (world, heard) = owned("guild_owner_silent").await;
    let store = &world.process.store;
    let (started, command, _) = world.run("run-1").await;
    world.asks("approval-1").await;
    let (owners, ending) = (world.process.owners(), world.process.ending());

    // The source stops answering, although it would say the owner is gone.
    world
        .process
        .accounts
        .set_present(&world.agent.owner, false);
    world.process.accounts.fall_silent(true);
    assert_eq!(owners.pass().await, GuildLaunchOwnerPass::default());
    assert_eq!(world.ended().await, None);

    // The turn that runs is left alone: nothing asks it to stop, its
    // approval is answered, and it ends by itself.
    ending.round().await;
    assert!(world.stops().await.is_empty());
    let answer = world.answer("owner-answer", "approval-1", &command).await;
    world.process.work("replica-one", &answer).await;
    assert_eq!(heard.all(), ["prompt", "answer"]);
    assert_eq!(
        world.turn_ends(&command, TurnStopReason::EndTurn).await,
        AgentResponseStatus::Completed
    );
    ending.round().await;
    assert_eq!(
        world.run_of(&started).await.state,
        GuildLaunchUseState::Ended
    );
    assert_eq!(world.ended().await, None);
    assert!(world.todos().await.is_empty());

    // A new run is not taken. It is told to come back later: its key has
    // no answer, no command was queued and nothing was counted.
    let (uses, commands) = (world.use_rows().await.len(), world.commands().await);
    let unavailable = GuildLaunchStartError::Unavailable;
    assert_eq!(world.ready().await, Err(unavailable.clone()));
    assert_eq!(world.admit("run-2").await, Err(unavailable));
    assert_eq!(world.use_rows().await.len(), uses);
    assert_eq!(world.commands().await, commands);
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(world.ended().await, None);

    // The owner's own message is not held to the source at all.
    let own = world.owner_request("own-message", AgentCommand::message("Mine."));
    let own = record(store.reserve_command(own.await).await.unwrap());
    world.process.work("replica-one", &own).await;
    assert_eq!(heard.all(), ["prompt", "answer", "prompt"]);
    let id = &own.receipt.envelope.command_id;
    let own = store.get_command(id).await.unwrap().unwrap();
    world.turn_ends(&own, TurnStopReason::EndTurn).await;

    // Answered again, and with the owner there after all, the same key is
    // taken and begins its turn.
    world.process.accounts.fall_silent(false);
    world.process.accounts.set_present(&world.agent.owner, true);
    assert_eq!(world.ready().await, Ok(GuildLaunchReadiness::Ready));
    world.run("run-2").await;
    assert_eq!(world.counted().await, (2, 2));
    assert_eq!(heard.all(), ["prompt", "answer", "prompt", "prompt"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_run_for_an_owner_who_can_no_longer_sign_in_ends_their_grant_and_is_refused() {
    let (world, heard) = owned("guild_owner_door").await;
    world
        .process
        .accounts
        .set_present(&world.agent.owner, false);

    // Asking whether the share can take a run ends the grant, and says to
    // come back. Asked again, the records answer.
    let unavailable = GuildLaunchStartError::Unavailable;
    assert_eq!(world.ready().await, Err(unavailable));
    assert_eq!(world.ended().await, stopping("revoked"));
    let refused = GuildLaunchReadiness::Refused(refusal::NOT_GRANTED);
    assert_eq!(world.ready().await, Ok(refused));
    assert_eq!(world.process.accounts.asked().len(), 1);
    world.discard().await;

    // A run that is asked for outright ends it too, and is refused for
    // good in the same call. No command exists and nothing was sent.
    let (world, heard_second) = owned("guild_owner_door_run").await;
    world
        .process
        .accounts
        .set_present(&world.agent.owner, false);
    let refused = world.admit("run-1").await.unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused);
    assert_eq!(refused.refusal.as_deref(), Some(refusal::NOT_GRANTED));
    assert_eq!(refused.command_id, None);
    assert_eq!(world.ended().await, stopping("revoked"));
    assert_eq!(world.commands().await, 0);
    assert_eq!(world.counted().await, (0, 0));
    assert_eq!(world.process.accounts.asked().len(), 1);
    // With no turn to stop, one round completes the ending.
    world.process.ending().round().await;
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await.len(), 1);
    // The key keeps its answer when the owner is let back in.
    world.process.accounts.set_present(&world.agent.owner, true);
    assert_eq!(world.admit("run-1").await, Ok(refused));
    assert_eq!(heard.all(), Vec::<&str>::new());
    assert_eq!(heard_second.all(), Vec::<&str>::new());
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_pass_ends_the_grants_of_the_owners_the_source_says_are_gone_and_no_others() {
    let (world, heard) = owned("guild_owner_pass").await;
    let (_, command, turn) = world.run("run-1").await;
    let theirs = world.another_grant("owner-b").await;
    let gone = world.another_grant("owner-gone").await;
    let owners = world.process.owners();

    // Everyone can sign in: three owners are asked about in one question,
    // and nothing is ended.
    let asked = world.process.accounts.asked().len();
    let pass = owners.pass().await;
    let met = |absent, ended| GuildLaunchOwnerPass {
        asked: 3,
        absent,
        returned: 0,
        ended,
        unreadable: 0,
        complete: true,
    };
    assert_eq!(pass, met(0, 0));
    assert_eq!(world.process.accounts.asked().len(), asked + 1);
    assert_eq!(world.process.accounts.asked()[asked].len(), 3);

    // One of them no longer can. Only their grant is ended.
    world.process.accounts.set_present(&gone.owner, false);
    assert_eq!(owners.pass().await, met(1, 1));
    assert_eq!(world.state_of(&gone).await, "ended");
    assert_eq!(world.state_of(&theirs).await, "active");
    assert_eq!(world.ended().await, None);

    // Then the owner whose turn is running: the pass ends their grant.
    world
        .process
        .accounts
        .set_present(&world.agent.owner, false);
    let pass = owners.pass().await;
    assert_eq!((pass.asked, pass.absent, pass.ended), (2, 1, 1));
    assert_eq!(world.ended().await, stopping("revoked"));
    assert_eq!(world.state_of(&theirs).await, "active");
    // With one owner left holding a grant, only they are asked about.
    let pass = owners.pass().await;
    assert_eq!((pass.asked, pass.absent, pass.ended), (1, 0, 0));
    assert!(pass.complete);

    // The rounds stop the turn as for any grant its owner took back.
    let ending = world.process.ending();
    ending.round().await;
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].target_turn, Some(turn));
    world.process.work("replica-one", &stops[0]).await;
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    world.turn_ends(&command, TurnStopReason::Cancelled).await;
    ending.round().await;
    assert_eq!(world.ended().await, done("revoked"));
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_grant_its_owner_was_disabled_after_giving_is_ended_by_the_pass_and_at_the_door() {
    /// 2026-12-22T08:00:00Z in milliseconds since the Unix epoch.
    const DISABLED_ONCE: i64 = 1_797_926_400_000;
    let (world, heard) = owned("guild_owner_returned").await;
    let accounts = &world.process.accounts;
    let owners = world.process.owners();
    // The share's own grant was given while the source named no time the
    // owner was disabled, and is stored without one.
    let own = world.grant_row().await;
    assert!(!own.contains_key("owner_last_disabled_at"));
    // Three more owners, each back after being disabled before their grant.
    let since = world.grant_given_knowing("owner-b", DISABLED_ONCE).await;
    let twice = world.grant_given_knowing("owner-c", DISABLED_ONCE).await;
    let unnamed = world.grant_given_knowing("owner-d", DISABLED_ONCE).await;
    // One was not disabled again, one was, and of one the source names no
    // time any more.
    accounts.set_last_disabled(&since.owner, Some(DISABLED_ONCE));
    accounts.set_last_disabled(&twice.owner, Some(DISABLED_ONCE + 1));

    // Everyone can sign in. The pass ends the one grant whose owner was
    // disabled after giving it, as their own revocation would.
    let pass = owners.pass().await;
    let met = GuildLaunchOwnerPass {
        asked: 4,
        absent: 0,
        returned: 1,
        ended: 1,
        unreadable: 0,
        complete: true,
    };
    assert_eq!(pass, met);
    let ended = world.row(GRANTS, twice.grant_id.as_str()).await;
    let end = ended.get_document("end").unwrap();
    assert_eq!(end.get_str("reason").unwrap(), "revoked");
    assert_eq!(end.get_str("phase").unwrap(), "stopping");
    for standing in [&since, &unnamed] {
        assert_eq!(world.state_of(standing).await, "active");
    }
    assert_eq!(world.ended().await, None);
    let pass = owners.pass().await;
    assert_eq!((pass.asked, pass.returned, pass.ended), (3, 0, 0));

    // The share's owner comes back after being disabled. A run is not
    // taken: the grant is ended, and asked again the records answer.
    accounts.set_last_disabled(&world.agent.owner, Some(DISABLED_ONCE));
    let unavailable = GuildLaunchStartError::Unavailable;
    assert_eq!(world.ready().await, Err(unavailable));
    assert_eq!(world.ended().await, stopping("revoked"));
    let refused = GuildLaunchReadiness::Refused(refusal::NOT_GRANTED);
    assert_eq!(world.ready().await, Ok(refused));
    for standing in [&since, &unnamed] {
        assert_eq!(world.state_of(standing).await, "active");
    }
    // With no turn to stop, one round completes the ending.
    world.process.ending().round().await;
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(heard.all(), Vec::<&str>::new());
    world.discard().await;
}

#[path = "guild_launch_registration_tests.rs"]
mod registration;
