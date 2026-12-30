//! What the rounds do about work that cannot go on as it was taken: the
//! Agent's owner took the Agent up first, the workspace was stopped, or
//! the workspace said the work has moved.
use super::*;
use crate::guild_shares::work::{
    registration::{GuildRegistrationStep, GuildRegistrationStore, GuildTold},
    GuildAvailability, COOL_SECONDS,
};

impl World {
    /// The workspace was told that the share takes work, and its open
    /// work was looked for since.
    async fn listed(&self) {
        let rows = &self.roster;
        rows.enroll(&self.share, WORKSPACE).await.unwrap();
        let claimed = rows.claim().await.unwrap().unwrap();
        let told = GuildTold::Listed {
            availability: GuildAvailability::Active,
        };
        assert!(rows.intend(&claimed, &told).await.unwrap());
        let confirmed = GuildRegistrationStep::Confirmed {
            agent_ref: AGENT_REF.into(),
            look_again: None,
        };
        assert!(rows.settle(&claimed, &confirmed).await.unwrap());
        assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(WORKSPACE));
        rows.swept(WORKSPACE).await.unwrap();
    }

    /// How long the share still waits before it takes work again.
    fn cooling(&self) -> Option<Duration> {
        self.roster.rows()[0].cooling
    }

    fn stops(&self) -> Vec<GuildLaunchStopReason> {
        self.launches.stops.lock().unwrap().clone()
    }

    /// Whether the workspace's open work is due to be looked for.
    async fn looked_for(&self) -> bool {
        self.roster.sweep().await.unwrap().is_some()
    }
}

#[tokio::test]
async fn work_kept_waiting_by_another_turn_for_a_minute_is_given_back() {
    let world = World::started().await;
    world.listed().await;
    // The Agent's owner took the Agent up before the work got its turn.
    world.launches.change(|outcome| outcome.held_up = true);
    world.pass(55).await;
    assert!(world.stops().is_empty());
    world.pass(5).await;
    assert_eq!(world.stops(), [GuildLaunchStopReason::Unstarted]);
    // Asked for once, however many rounds follow.
    world.pass(15).await;
    assert_eq!(world.stops().len(), 1);
    assert_eq!(world.cooling(), None);

    // The command is refused where it waited, and the workspace has the
    // work back at no cost to it. The share takes none for a while, and
    // what the workspace has open is looked for once it does.
    world.launches.refused("authority_revoked", world.now());
    world.pass(5).await;
    let heard = world.desk.heard();
    let told = given_back(ending::NOT_STARTED, false);
    assert_eq!(heard.last(), Some(&told));
    assert!(world.rows.is_empty());
    assert_eq!(world.cooling(), Some(Duration::from_secs(COOL_SECONDS)));
    assert_eq!(world.roster.due_in(&world.share), Some(0));
    assert!(world.looked_for().await);
}

#[tokio::test]
async fn work_that_got_its_turn_within_the_minute_or_just_after_is_left_to_run() {
    // Another turn runs, and the work is not behind it for a minute.
    let world = World::started().await;
    world.listed().await;
    world.launches.change(|outcome| outcome.held_up = true);
    world.pass(55).await;
    world.launches.begins();
    world.launches.change(|outcome| outcome.held_up = false);
    world.pass(60).await;
    assert!(world.stops().is_empty());

    // It began just as it was to be refused. Such a stop reaches no turn
    // that has begun, and the work is done and handed in.
    let world = World::started().await;
    world.listed().await;
    world.launches.change(|outcome| outcome.held_up = true);
    world.pass(60).await;
    assert_eq!(world.stops(), [GuildLaunchStopReason::Unstarted]);
    world.launches.begins();
    world.launches.change(|outcome| outcome.held_up = false);
    world.pass(KEEP_SECONDS).await;
    assert_eq!(world.desk.heard().last().unwrap(), "keep working");
    world.finished();
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
    assert_eq!(world.cooling(), None);
}

#[tokio::test]
async fn a_share_waits_only_after_work_that_cost_the_work_nothing() {
    // (why the command never took its turn, whether the share then waits)
    let cases = [
        ("queue_timeout", true),
        ("sandbox_revive_timeout", true),
        // Only a person can mend it, and the attempt is held against
        // the work: the workspace gives it to a person in the end.
        ("owner_budget_exhausted", false),
        ("execution_failed", false),
    ];
    for (code, waits) in cases {
        let world = World::started().await;
        world.listed().await;
        world.launches.refused(code, world.now());
        world.pass(5).await;
        assert!(world.rows.is_empty(), "{code}");
        assert_eq!(world.cooling().is_some(), waits, "{code}");
    }

    // Work the workspace took back before it began costs the share no
    // wait either.
    let world = World::started().await;
    world.listed().await;
    world.desk.keeps(GuildKeepAnswer::Over);
    world.pass(KEEP_SECONDS).await;
    assert_eq!(world.stops(), [GuildLaunchStopReason::Withdrawn]);
    world.launches.refused("authority_revoked", world.now());
    world.pass(5).await;
    assert!(world.rows.is_empty());
    assert_eq!(world.cooling(), None);
}

#[tokio::test]
async fn work_the_agent_began_ends_a_row_of_work_it_could_not_start() {
    let world = World::working().await;
    world.listed().await;
    // Twice in a row before this work, the share could start none.
    for earlier in ["run_x", "run_y"] {
        world.roster.cool(&world.share, earlier).await.unwrap();
    }
    world.roster.advance(2 * COOL_SECONDS);
    world.finished();
    world.pass(5).await;
    assert!(world.rows.is_empty());
    // The next it cannot start costs the shortest wait again.
    world.roster.cool(&world.share, "run_z").await.unwrap();
    assert_eq!(world.cooling(), Some(Duration::from_secs(COOL_SECONDS)));
}

#[tokio::test]
async fn work_of_a_stopped_workspace_is_stopped_and_given_back_with_what_it_used() {
    let world = World::working().await;
    world.listed().await;
    world.rows.halt(WORKSPACE).await.unwrap();
    world.round().await;
    assert_eq!(world.stops(), [GuildLaunchStopReason::Withdrawn]);
    // The workspace is not told meanwhile that the work is held: told
    // so, a stopped workspace ends the work before what it used is known.
    world.pass(KEEP_SECONDS + 10).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert_eq!(world.stops().len(), 1);

    world.launches.interrupted(world.now());
    world.turns.leave(GuildTurnAnswer::Broken, Some((7, 2)));
    world.pass(5).await;
    let told = given_back(ending::WORKSPACE_STOPPED, false);
    assert_eq!(world.desk.heard(), [told]);
    let used = Some(GuildTokens {
        input: 7,
        output: 2,
    });
    assert_eq!(*world.desk.used.lock().unwrap(), [used]);
    assert!(world.rows.is_empty());
    // That was no fault of the share's, which does not wait for it.
    assert_eq!(world.cooling(), None);
}

#[tokio::test]
async fn work_that_finished_before_its_workspace_was_stopped_is_still_handed_in() {
    let world = World::working().await;
    world.finished();
    world.rows.halt(WORKSPACE).await.unwrap();
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
    assert!(world.stops().is_empty() && world.rows.is_empty());
}

#[tokio::test]
async fn a_stopped_workspace_that_has_not_taken_the_ending_is_not_told_the_work_is_held() {
    let world = World::working().await;
    world.rows.halt(WORKSPACE).await.unwrap();
    world.round().await;
    world.launches.interrupted(world.now());
    world.turns.leave(GuildTurnAnswer::Broken, Some((7, 2)));
    world.desk.always_ends(Some(GuildEndAnswer::Later(None)));
    world.pass(KEEP_SECONDS + 20).await;
    let heard = world.desk.heard();
    let told = given_back(ending::WORKSPACE_STOPPED, false);
    assert!(heard.len() > 1 && heard.iter().all(|said| said == &told));
    // Every telling is the same telling, under one key.
    let keys = world.desk.keys();
    assert!(keys[1..].iter().all(|key| key == &keys[1]));
    world.desk.always_ends(None);
    world.pass(60).await;
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn work_of_a_stopped_workspace_that_never_began_is_not_started() {
    // Put to the Agent and still waiting for its turn.
    let world = World::started().await;
    world.listed().await;
    world.rows.halt(WORKSPACE).await.unwrap();
    world.round().await;
    assert_eq!(world.stops(), [GuildLaunchStopReason::Withdrawn]);
    world.launches.refused("authority_revoked", world.now());
    world.pass(5).await;
    let told = given_back(ending::WORKSPACE_STOPPED, false);
    assert_eq!(world.desk.heard(), [told.as_str()]);
    assert_eq!(world.cooling(), None);

    // Given by the workspace and not yet put to the Agent.
    let world = World::new();
    world.offer().await.unwrap();
    let unknown = GuildLaunchStartError::Unavailable;
    world.launches.refusing.lock().unwrap().push_back(unknown);
    assert_eq!(world.round().await.taken, 1);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));
    world.rows.halt(WORKSPACE).await.unwrap();
    world.pass(10).await;
    assert!(world.launches.commands.lock().unwrap().is_empty());
    assert_eq!(world.desk.heard(), ["take".to_owned(), told]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn work_the_workspace_says_has_moved_is_asked_about_at_once() {
    let world = World::working().await;
    world.pass(10).await;
    assert_eq!(world.desk.heard(), [""; 0]);

    // Word of other work changes nothing.
    world.rows.hasten("run_other").await.unwrap();
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);

    // The workspace is asked, and what it answers decides. It still
    // counts this work as held: the work goes on.
    world.rows.hasten(RUN).await.unwrap();
    world.round().await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));
    assert!(world.stops().is_empty());

    // It no longer does: the work is stopped.
    world.rows.hasten(RUN).await.unwrap();
    world.desk.keeps(GuildKeepAnswer::Over);
    world.round().await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Lost));
    assert_eq!(world.stops(), [GuildLaunchStopReason::Withdrawn]);
}

#[tokio::test]
async fn word_that_work_moved_does_not_touch_work_that_is_past_being_held() {
    // The Agent finished, and the workspace has yet to take the ending:
    // it may well have moved the work on because of it.
    let world = World::working().await;
    world.finished();
    world.desk.always_ends(Some(GuildEndAnswer::Later(None)));
    world.pass(5).await;
    assert_eq!(world.phase().await, Some(GuildRunPhase::Finishing));
    world.desk.heard();
    let before = world.rows.get(&world.share).await.unwrap();
    world.rows.hasten(RUN).await.unwrap();
    assert_eq!(world.rows.get(&world.share).await.unwrap(), before);
    assert!(world.stops().is_empty());

    // Work that is only being asked for has no id of the workspace's yet.
    let world = World::new();
    world.offer().await.unwrap();
    let before = world.rows.get(&world.share).await.unwrap();
    world.rows.hasten(RUN).await.unwrap();
    world.rows.halt(WORKSPACE).await.unwrap();
    assert_eq!(world.rows.get(&world.share).await.unwrap(), before);
}

#[tokio::test]
async fn a_share_that_gave_work_up_has_its_listing_and_the_open_work_looked_at() {
    let world = World::working().await;
    world.listed().await;
    assert!(!world.looked_for().await);
    assert!(world.roster.due_in(&world.share).unwrap() > 0);
    world.finished();
    world.pass(5).await;
    assert!(world.rows.is_empty());
    assert_eq!(world.roster.due_in(&world.share), Some(0));
    assert!(world.looked_for().await);

    // Work the workspace never gave leaves nothing to look for.
    let world = World::new();
    world.listed().await;
    world.offer().await.unwrap();
    let not_offered = GuildTakeRefusal::NotOffered;
    world.desk.takes(GuildTakeAnswer::Refused(not_offered));
    world.round().await;
    assert!(world.rows.is_empty());
    assert!(!world.looked_for().await);
}
