//! Work whose Agent asked its owner for access: it is not finished by the
//! turn that asked, and it goes on however the owner answers, or when no
//! answer comes.
use super::*;
use crate::guild_shares::work::{
    GuildRunEnd, GuildWaitStore as _, ACCESS_WAIT_SECONDS, MAX_WAITED_REQUESTS,
};
use GuildAccessStanding::{Denied, Expired, Failed, Granted, Open};

const REQUEST: &str = "aar_1";
/// What a turn says that asked for access and ended.
const ASKED: &str = "I have asked for access and wait for approval.";

fn paused(requests: &str) -> String {
    format!("pause {requests} 5/7 {}", ending::said("access_asked"))
}

fn resumed(word: &str) -> String {
    format!("resume {ITEM} {RUN} {}", ending::said(word))
}

/// The turn asked for access, as `standing` says it stands, and ended by
/// itself.
async fn asked(standing: GuildAccessStanding, told: bool) -> World {
    let world = World::started().await;
    world.access.asks(REQUEST, standing, told);
    let answer = GuildTurnAnswer::Whole(ASKED.into());
    world.turns.leave(answer, Some((5, 7)));
    world.launches.ends(GuildLaunchFinish::Completed, t0());
    pass(&world, 5);
    world
}

/// The record of the work as it was last written, which is not claimed.
async fn held(world: &World) -> GuildRun {
    let share = &world.launches.share;
    world.rows.get(share).await.unwrap().unwrap()
}

fn pass(world: &World, seconds: u64) {
    world.rows.advance(seconds);
    world.waits.advance(seconds);
}

/// The same, once the workspace was told to wait.
async fn waiting() -> World {
    let world = asked(Open, false).await;
    world.round().await;
    assert_eq!(world.desk.heard(), [paused(REQUEST)]);
    assert!(world.rows.is_empty());
    assert_eq!(world.waits.waiting().len(), 1);
    world.desk.keys();
    world
}

#[tokio::test]
async fn work_waits_and_its_agent_can_take_other_work_until_the_owner_answers() {
    for answer in [Granted, Denied, Failed] {
        let world = waiting().await;
        assert_eq!(world.offer().await, Ok(GuildOffered::Asking));
        world
            .rows
            .close(&world.rows.claim().await.unwrap().unwrap())
            .await
            .unwrap();
        for _ in 0..3 {
            pass(&world, 10);
            world.round().await;
        }
        assert_eq!(world.desk.heard(), [""; 0]);
        world.access.asks(REQUEST, answer, false);
        pass(&world, 10);
        assert_eq!(world.round().await.closed, 1, "{answer:?}");
        assert_eq!(world.desk.heard(), [resumed("access_answered")]);
        assert!(world.waits.waiting().is_empty());
        pass(&world, 600);
        world.round().await;
        assert_eq!(world.desk.heard(), [""; 0], "it is told once");
    }
}

#[tokio::test]
async fn work_goes_on_without_an_answer_when_the_request_or_the_longest_wait_is_over() {
    let world = waiting().await;
    world.access.asks(REQUEST, Expired, false);
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed("access_unanswered")]);
    assert!(world.waits.waiting().is_empty());

    let world = waiting().await;
    pass(&world, ACCESS_WAIT_SECONDS - 6);
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed("access_unanswered")]);
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn work_is_owed_its_continuation_until_the_workspace_has_taken_it() {
    let world = waiting().await;
    world.access.asks(REQUEST, Denied, false);
    let answers = |answer: &GuildResumeAnswer| {
        world.desk.resumes.lock().unwrap().push_back(*answer);
    };
    // Far longer than an answer is waited for, and with nothing new to
    // begin to wait: the workspace has no end of its own for this.
    world.begin.store(false, Ordering::Relaxed);
    let day = 86_400;
    for (at, answer) in [
        GuildResumeAnswer::Later(None),
        GuildResumeAnswer::Stopped,
        GuildResumeAnswer::Refused,
        GuildResumeAnswer::Later(Some(Duration::from_secs(5 * day))),
    ]
    .iter()
    .enumerate()
    {
        answers(answer);
        pass(&world, 5 * day);
        world.round().await;
        assert_eq!(world.desk.heard(), [resumed("access_answered")], "{at}");
        assert_eq!(world.waits.waiting()[0].run_id, RUN);
    }
    pass(&world, 5 * day);
    assert_eq!(world.round().await.closed, 1);
    assert_eq!(world.desk.heard(), [resumed("access_answered")]);
    assert!(world.waits.waiting().is_empty());
    // The same telling, through a stop of the workspace too, until one was
    // turned away.
    let keys = world.desk.keys();
    assert!(keys[0] == keys[1] && keys[1] == keys[2]);
    assert!(keys[2] != keys[3] && keys[3] == keys[4]);
}

#[tokio::test]
async fn only_the_workspace_says_that_work_does_not_wait_any_more() {
    let world = waiting().await;
    let answers = |answer| world.desk.resumes.lock().unwrap().push_back(answer);
    world.access.asks(REQUEST, Granted, false);
    answers(GuildResumeAnswer::Refused);
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed("access_answered")]);
    // That the Agent may take no work any more is this side's word alone.
    // The workspace is asked again after an hour, not every round.
    world.launches.change(|outcome| outcome.grant_ended = true);
    pass(&world, 3_590);
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    answers(GuildResumeAnswer::Refused);
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed(ending::GRANT_ENDED)]);
    // Nor does it when the record of the launch went with the share.
    world.launches.records.lock().unwrap().clear();
    answers(GuildResumeAnswer::Refused);
    pass(&world, 3_600);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed(ending::GRANT_ENDED)]);
    assert_eq!(world.waits.waiting().len(), 1);

    answers(GuildResumeAnswer::Over);
    pass(&world, 3_600);
    assert_eq!(world.round().await.closed, 1);
    assert_eq!(world.desk.heard(), [resumed(ending::GRANT_ENDED)]);
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn work_waits_exactly_when_its_turn_was_told_that_it_can() {
    let can_wait = "CMA keeps the ticket waiting instead of posting a result";
    let told = |world: &World| world.launches.commands.lock().unwrap()[0].1.clone();
    // The turn began without it: it ends as before, also where new work
    // is told by then.
    let world = World::new();
    world.begin.store(false, Ordering::Relaxed);
    world.offer().await.unwrap();
    assert_eq!(world.round().await.started, 1);
    assert_eq!(world.desk.heard(), ["take"]);
    assert!(!told(&world).contains(can_wait) && !held(&world).await.can_wait);
    world.begin.store(true, Ordering::Relaxed);
    world.access.asks(REQUEST, Open, false);
    let answer = GuildTurnAnswer::Whole(ASKED.into());
    world.turns.leave(answer, Some((5, 7)));
    world.launches.ends(GuildLaunchFinish::Completed, t0());
    pass(&world, 5);
    world.round().await;
    assert_eq!(world.desk.heard(), [done(ASKED, "5/7")]);
    assert!(world.waits.waiting().is_empty());

    // The turn was told, and one that tells no new work so ends it.
    let world = asked(Open, false).await;
    assert!(told(&world).contains(can_wait) && held(&world).await.can_wait);
    world.begin.store(false, Ordering::Relaxed);
    world.round().await;
    assert_eq!(world.desk.heard(), [paused(REQUEST)]);
    assert_eq!(world.waits.waiting().len(), 1);

    // Decided before, and not yet told to the workspace.
    let world = asked(Open, false).await;
    world.waits.set_down(true);
    world.round().await;
    world.waits.set_down(false);
    world.begin.store(false, Ordering::Relaxed);
    pass(&world, 60);
    world.round().await;
    assert_eq!(world.desk.heard(), [paused(REQUEST)]);
    world.access.asks(REQUEST, Denied, false);
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed("access_answered")]);
    assert!(world.rows.is_empty() && world.waits.waiting().is_empty());
}

/// The turn may have begun though nobody heard so. What it was told is
/// what the work is written down as, whoever takes it up again.
#[tokio::test]
async fn a_turn_is_told_that_work_can_wait_only_once_that_is_written_down() {
    let world = World::new();
    world.offer().await.unwrap();
    let unknown = GuildLaunchStartError::Unavailable;
    world.launches.refusing.lock().unwrap().push_back(unknown);
    world.round().await;
    let commands = || world.launches.commands.lock().unwrap().clone();
    assert!(commands().is_empty() && held(&world).await.can_wait);
    world.begin.store(false, Ordering::Relaxed);
    pass(&world, 60);
    assert_eq!(world.round().await.started, 1);
    assert!(commands()[0].1.contains("CMA keeps the ticket waiting"));

    // Not written down, so not told, and nothing begins.
    let world = World::new();
    world.begin.store(false, Ordering::Relaxed);
    world.offer().await.unwrap();
    let unknown = GuildLaunchStartError::Unavailable;
    world.launches.refusing.lock().unwrap().push_back(unknown);
    world.round().await;
    assert!(!held(&world).await.can_wait);
    world.begin.store(true, Ordering::Relaxed);
    *world.desk.breaks.lock().unwrap() = Some(world.rows.clone());
    pass(&world, 10);
    assert_eq!(world.desk.heard(), ["take"]);
    world.round().await;
    assert_eq!(world.desk.heard(), ["take"]);
    assert!(world.launches.commands.lock().unwrap().is_empty());
    world.rows.set_down(false);
    pass(&world, 60);
    assert_eq!(world.round().await.started, 1);
    assert!(held(&world).await.can_wait);
}

#[tokio::test]
async fn work_goes_back_when_the_agent_may_take_none_any_more() {
    let world = waiting().await;
    world.launches.change(|outcome| outcome.grant_ended = true);
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed(ending::GRANT_ENDED)]);

    // The record of the launch went with the share.
    let world = waiting().await;
    world.launches.records.lock().unwrap().clear();
    pass(&world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [resumed(ending::GRANT_ENDED)]);

    // It ended before the workspace was told to wait.
    let world = asked(Open, false).await;
    world.launches.change(|outcome| outcome.grant_ended = true);
    world.round().await;
    assert_eq!(world.desk.heard(), [given_back(ending::GRANT_ENDED, false)]);
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn an_answer_the_turn_was_told_leaves_its_last_words_the_result() {
    let world = asked(Granted, true).await;
    world.round().await;
    assert_eq!(world.desk.heard(), [done(ASKED, "5/7")]);
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn an_answer_that_came_after_the_turn_is_still_owed_to_the_agent() {
    for answer in [Granted, Denied, Failed] {
        let world = asked(answer, false).await;
        world.round().await;
        let told = [paused(REQUEST), resumed("access_answered")];
        assert_eq!(world.desk.heard(), told, "{answer:?}");
        assert!(world.waits.waiting().is_empty());
    }
}

#[tokio::test]
async fn a_turn_that_did_not_finish_by_itself_ends_the_work_as_before() {
    let world = World::started().await;
    world.access.asks(REQUEST, Open, false);
    world.turns.leave(GuildTurnAnswer::Broken, Some((5, 7)));
    let code = CommandFailureCode::ExecutionFailed;
    world
        .launches
        .ends(GuildLaunchFinish::Failed(Some(code)), t0());
    pass(&world, 5);
    world.round().await;
    let heard = world.desk.heard();
    assert!(heard[0].starts_with("end failed"), "{heard:?}");
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn an_answer_that_comes_before_the_pause_is_told_ends_the_wait_too() {
    let world = asked(Open, false).await;
    world.desk.ends(GuildEndAnswer::Later(None));
    world.round().await;
    assert_eq!(world.desk.heard(), [paused(REQUEST)]);
    world.access.asks(REQUEST, Denied, false);
    pass(&world, 60);
    world.round().await;
    let mut heard = world.desk.heard();
    heard.sort();
    assert_eq!(heard, [paused(REQUEST), resumed("access_answered")]);
    assert!(world.rows.is_empty() && world.waits.waiting().is_empty());
}

#[tokio::test]
async fn a_pause_the_workspace_refuses_gives_the_work_back() {
    let world = asked(Open, false).await;
    world.desk.ends(GuildEndAnswer::Refused);
    world.round().await;
    world.round().await;
    let told = [paused(REQUEST), given_back("access_failed", true)];
    assert_eq!(world.desk.heard(), told);
    // The wait that nobody has any more goes with the answer.
    let over = GuildResumeAnswer::Over;
    world.desk.resumes.lock().unwrap().push_back(over);
    world.access.asks(REQUEST, Granted, false);
    pass(&world, 10);
    world.round().await;
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn the_same_telling_keeps_its_key_and_one_turned_away_gets_another() {
    let world = waiting().await;
    world.access.asks(REQUEST, Denied, false);
    let answers = [
        GuildResumeAnswer::Later(None),
        GuildResumeAnswer::Later(Some(Duration::from_secs(20))),
        GuildResumeAnswer::Stopped,
        GuildResumeAnswer::Refused,
    ];
    world.desk.resumes.lock().unwrap().extend(answers);
    for seconds in [10, 10, 20, 300, 3_600] {
        pass(&world, seconds - 1);
        world.round().await;
        assert_eq!(world.desk.heard(), [""; 0], "{seconds}");
        pass(&world, 1);
        world.round().await;
        assert_eq!(world.desk.heard().len(), 1, "{seconds}");
    }
    let keys = world.desk.keys();
    assert!(keys[1..4].iter().all(|key| *key == keys[0]));
    assert_ne!(keys[3], keys[4]);
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn nothing_is_told_before_the_decision_and_the_wait_are_written_down() {
    let world = asked(Open, false).await;
    world.desk.keys();
    *world.access.down.lock().unwrap() = true;
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert!(held(&world).await.ending.is_none());
    *world.access.down.lock().unwrap() = false;

    // Decided, and the process ends before the wait is written.
    world.waits.set_down(true);
    pass(&world, 5);
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    let decided = held(&world).await.ending.unwrap();
    let requests = vec![REQUEST.to_owned()];
    assert_eq!(decided.end, GuildRunEnd::WaitingForAccess { requests });
    world.waits.set_down(false);

    // Whoever takes it up needs nothing but the decision, even when the
    // owner has answered by then.
    world.access.asks(REQUEST, Denied, false);
    pass(&world, 60);
    world.round().await;
    let told = [paused(REQUEST), resumed("access_answered")];
    assert_eq!(world.desk.heard(), told);
    assert_eq!(world.desk.keys()[0], decided.key);
    assert!(world.rows.is_empty() && world.waits.waiting().is_empty());
}

#[tokio::test]
async fn a_pause_told_again_writes_a_wait_that_was_over_and_ends_it_once_more() {
    let world = asked(Open, false).await;
    world.desk.ends(GuildEndAnswer::Later(None));
    world.round().await;
    world.access.asks(REQUEST, Granted, false);
    // The answer ends the wait while the pause has no answer yet.
    pass(&world, 10);
    let wait = world.waits.claim().await.unwrap().unwrap();
    world.waits.close(&wait).await.unwrap();
    assert!(world.waits.waiting().is_empty());
    world.desk.heard();
    world
        .desk
        .resumes
        .lock()
        .unwrap()
        .push_back(GuildResumeAnswer::Over);
    pass(&world, 60);
    world.round().await;
    pass(&world, 10);
    world.round().await;
    let told = [paused(REQUEST), resumed("access_answered")];
    assert_eq!(world.desk.heard(), told);
    assert!(world.rows.is_empty() && world.waits.waiting().is_empty());
}

#[tokio::test]
async fn a_stopped_workspace_is_not_handed_the_words_of_a_turn_that_asked() {
    let world = asked(Open, false).await;
    world.rows.halt(WORKSPACE).await.unwrap();
    world.round().await;
    let back = given_back(ending::WORKSPACE_STOPPED, false);
    assert_eq!(world.desk.heard(), [back]);

    // The workspace took the work back before the turn ended.
    let world = asked(Open, false).await;
    *world.desk.stopped.lock().unwrap() = Some(true);
    let run = world.rows.claim().await.unwrap().unwrap();
    world
        .rows
        .change(&run, &GuildRunChange::Lost)
        .await
        .unwrap();
    world.rows.release_claims();
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert!(world.rows.is_empty() && world.waits.waiting().is_empty());
}

#[tokio::test]
async fn the_agent_is_told_what_became_of_its_requests_apart_from_the_task() {
    let said = [
        (Granted, "was approved and is ready"),
        (Denied, "was denied by its owner"),
        (Failed, "could not be set up"),
        (Open, "has no answer from its owner"),
        (Expired, "has no answer from its owner"),
    ];
    for (standing, words) in said {
        let world = World::new();
        world.access.asks(REQUEST, standing, false);
        let mut task = task();
        task.waited_for = vec![REQUEST.into()];
        let task = Box::new(task);
        world
            .desk
            .takes(GuildTakeAnswer::Taken { hold: hold(), task });
        world.offer().await.unwrap();
        assert_eq!(world.round().await.started, 1);
        let text = world.launches.commands.lock().unwrap()[0].1.clone();
        let (ours, theirs) = text.split_once("\n\n---").unwrap();
        assert!(
            ours.contains("(api-github)") && ours.contains(words),
            "{ours}"
        );
        assert!(!theirs.contains(words) && theirs.contains("Please be brief."));
    }
}

#[tokio::test]
async fn work_is_not_started_before_it_is_known_what_became_of_the_access() {
    let world = World::new();
    *world.access.down.lock().unwrap() = true;
    for _ in 0..2 {
        let mut task = task();
        task.waited_for = vec![REQUEST.into()];
        let task = Box::new(task);
        world
            .desk
            .takes(GuildTakeAnswer::Taken { hold: hold(), task });
    }
    world.offer().await.unwrap();
    let round = world.round().await;
    assert_eq!((round.taken, round.started), (1, 0));
    *world.access.down.lock().unwrap() = false;
    pass(&world, 10);
    assert_eq!(world.round().await.started, 1);
}

#[tokio::test]
async fn the_requests_without_an_answer_are_the_ones_waited_for_by_name() {
    let world = asked(Denied, false).await;
    for at in 0..MAX_WAITED_REQUESTS {
        world.access.asks(&format!("aar_open_{at}"), Open, false);
    }
    world.round().await;
    let waits = world.waits.waiting();
    assert_eq!(waits[0].requests.len(), MAX_WAITED_REQUESTS);
    assert!(waits[0]
        .requests
        .iter()
        .all(|id| id.starts_with("aar_open_")));
}
