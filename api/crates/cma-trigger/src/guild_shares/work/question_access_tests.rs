//! One turn that asks its owner for access and the ticket originator a
//! question. Its work waits for both, in either order, shows what it still
//! waits for, and is put to the Agent once with both answers.
use super::*;
use crate::guild_shares::work::{
    GuildQuestionError as Error, GuildQuestionReply as Reply, GuildReplied, GuildTaskReply,
    ACCESS_WAIT_SECONDS,
};
use GuildAccessStanding::{Denied, Failed, Granted, Open};

const REQUEST: &str = "aar_1";
const QUESTION: &str = "Which build?";
const REPLY: &str = "Question: Which build?\nAnswer: Build nine.";

fn waits_for_access() -> String {
    format!("pause {REQUEST} 7/9 {}", ending::said("access_asked"))
}

fn goes_on() -> String {
    let said = ending::said("access_answered");
    format!("resume {ITEM} {RUN} {said}")
}

fn pass(world: &World, seconds: u64) {
    world.rows.advance(seconds);
    world.waits.advance(seconds);
}

/// The turn asked its question first, then for access, and ended.
async fn question_then_request() -> World {
    let world = World::working().await;
    assert_eq!(world.question(QUESTION).await, Ok(()));
    world.access.asks(REQUEST, Open, false);
    world.finished();
    pass(&world, 5);
    world.round().await;
    let asked = format!("ask {QUESTION}");
    assert_eq!(world.desk.heard(), [asked, waits_for_access()]);
    assert!(world.rows.is_empty());
    assert_eq!(world.waits.waiting().len(), 1);
    world
}

/// The owner decides, and the workspace hears once that the work goes on.
async fn decided(world: &World, standing: GuildAccessStanding) {
    world.access.asks(REQUEST, standing, false);
    pass(world, 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [goes_on()], "{standing:?}");
    assert!(world.waits.waiting().is_empty());
    pass(world, 600);
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0], "it is told once");
}

/// The workspace gives the work again, with the question answered or not.
async fn given_again(world: &World, run: &str, answered: bool) -> usize {
    let mut next = task();
    next.waited_for = vec![REQUEST.into()];
    given_task(world, run, next, answered).await
}

async fn given_task(world: &World, run: &str, mut next: GuildTask, answered: bool) -> usize {
    next.earlier = vec!["run_0".into(), RUN.into()];
    if answered {
        next.replies.push(GuildTaskReply {
            replied: GuildReplied::Answered,
            asked: Some(QUESTION.into()),
            said: "Build nine.".into(),
        });
    } else {
        next.open_question = Some("ask_one".into());
    }
    world.desk.takes(GuildTakeAnswer::Taken {
        hold: GuildRunHold {
            run_id: run.into(),
            fence: 8,
        },
        task: Box::new(next),
    });
    assert_eq!(world.offer().await, Ok(GuildOffered::Asking));
    world.round().await.started
}

/// The Agent has one more turn than before, with each answer in it once.
fn told_once(world: &World, access: &str) {
    let commands = world.launches.commands.lock().unwrap();
    assert_eq!(commands.len(), 2);
    let text = &commands[1].1;
    assert_eq!(text.matches(REPLY).count(), 1);
    assert_eq!(text.matches("The access this Agent asked for").count(), 1);
    assert!(text.contains(access), "{text}");
}

const DECISIONS: [(GuildAccessStanding, &str); 3] = [
    (Granted, "was approved and is ready"),
    (Denied, "was denied by its owner"),
    (Failed, "could not be set up"),
];

#[tokio::test]
async fn an_answer_before_the_decision_starts_nothing_and_comes_with_it() {
    for (standing, said) in DECISIONS {
        let world = question_then_request().await;
        // The workspace has the answer. Nothing starts for ten rounds.
        for _ in 0..10 {
            pass(&world, 10);
            world.round().await;
        }
        assert_eq!(world.desk.heard(), [""; 0]);
        assert_eq!(world.launches.commands.lock().unwrap().len(), 1);
        decided(&world, standing).await;
        assert_eq!(given_again(&world, "run_two", true).await, 1);
        assert_eq!(world.desk.heard(), ["take"]);
        told_once(&world, said);
    }
}

#[tokio::test]
async fn a_decision_before_the_answer_leaves_the_work_waiting_for_the_answer() {
    for (standing, said) in DECISIONS {
        let world = question_then_request().await;
        decided(&world, standing).await;
        assert_eq!(given_again(&world, "run_two", false).await, 0);
        assert_eq!(world.desk.heard(), ["take", "pause ask_one -"]);
        assert!(world.rows.is_empty() && world.waits.waiting().is_empty());
        assert_eq!(world.launches.commands.lock().unwrap().len(), 1);
        assert_eq!(given_again(&world, "run_three", true).await, 1);
        assert_eq!(world.desk.heard(), ["take"]);
        told_once(&world, said);
    }
}

#[tokio::test]
async fn after_the_longest_wait_for_access_only_the_answer_is_waited_for() {
    let world = question_then_request().await;
    pass(&world, ACCESS_WAIT_SECONDS - 10);
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    pass(&world, 20);
    world.round().await;
    let said = ending::said("access_unanswered");
    assert_eq!(world.desk.heard(), [format!("resume {ITEM} {RUN} {said}")]);
    assert_eq!(given_again(&world, "run_two", false).await, 0);
    assert_eq!(world.desk.heard(), ["take", "pause ask_one -"]);
    assert_eq!(given_again(&world, "run_three", true).await, 1);
    told_once(&world, "has no answer from its owner");
}

#[tokio::test]
async fn a_question_is_not_sent_while_the_turns_own_request_is_open() {
    let world = World::working().await;
    world.access.asks(REQUEST, Open, false);
    assert_eq!(world.question(QUESTION).await, Err(Error::AccessOpen));
    assert_eq!(world.question(QUESTION).await, Err(Error::AccessOpen));
    assert_eq!(world.desk.heard(), [""; 0]);
    assert_eq!(*world.screen.seen.lock().unwrap(), 0);
    // It is not known whether a request is open: nothing is sent either.
    *world.access.down.lock().unwrap() = true;
    assert_eq!(world.question(QUESTION).await, Err(Error::Unavailable));
    *world.access.down.lock().unwrap() = false;
    assert_eq!(world.desk.heard(), [""; 0]);

    world.finished();
    pass(&world, 5);
    world.round().await;
    assert_eq!(world.desk.heard(), [waits_for_access()]);
    decided(&world, Denied).await;

    // With an answer to the request, the same turn can ask.
    let world = World::working().await;
    world.access.asks(REQUEST, Denied, true);
    assert_eq!(world.question(QUESTION).await, Ok(()));
    assert_eq!(world.desk.heard(), [format!("ask {QUESTION}")]);
}

#[tokio::test]
async fn a_question_sent_before_the_request_is_repeated_and_not_refused() {
    let world = World::working().await;
    assert_eq!(world.question(QUESTION).await, Ok(()));
    world.access.asks(REQUEST, Open, false);
    assert_eq!(world.question(QUESTION).await, Ok(()));
    assert_eq!(world.question("Another?").await, Err(Error::Conflict));
    assert_eq!(world.desk.heard(), [format!("ask {QUESTION}")]);
}

#[tokio::test]
async fn work_that_was_not_told_to_wait_asks_as_before() {
    let world = World::new();
    world.begin.store(false, Ordering::Relaxed);
    world.offer().await.unwrap();
    world.round().await;
    world.launches.begins();
    world.access.asks(REQUEST, Open, false);
    assert_eq!(world.question(QUESTION).await, Ok(()));
    world.finished();
    pass(&world, 5);
    world.round().await;
    let asked = format!("ask {QUESTION}");
    assert_eq!(world.desk.heard(), ["take", &asked, "pause ask_one 7/9"]);
    assert!(world.waits.waiting().is_empty());
}

#[tokio::test]
async fn a_question_that_could_not_be_put_does_not_give_back_work_that_waits() {
    for refused in [Reply::Limit, Reply::Refused] {
        let world = World::working().await;
        world.desk.questions.lock().unwrap().push_back(refused);
        assert!(world.question(QUESTION).await.is_err());
        world.access.asks(REQUEST, Open, false);
        world.finished();
        pass(&world, 5);
        world.round().await;
        let asked = format!("ask {QUESTION}");
        assert_eq!(world.desk.heard(), [asked, waits_for_access()]);
    }
}

#[tokio::test]
async fn an_unconfirmed_question_is_settled_before_the_work_waits() {
    let world = World::working().await;
    world
        .desk
        .questions
        .lock()
        .unwrap()
        .push_back(Reply::Later(None));
    assert_eq!(world.question(QUESTION).await, Err(Error::Pending));
    world.access.asks(REQUEST, Open, false);
    world.finished();
    for _ in 0..3 {
        pass(&world, 5);
        world.round().await;
    }
    let asked = format!("ask {QUESTION}");
    let heard = [asked.clone(), asked, waits_for_access()];
    assert_eq!(world.desk.heard(), heard);
    assert_eq!(world.waits.waiting().len(), 1);
}

/// Request first: the question is asked in the turn after the decision,
/// and the turn after that has both answers.
#[tokio::test]
async fn a_request_then_a_question_come_back_together_in_one_turn() {
    for (standing, said) in DECISIONS {
        let world = World::working().await;
        world.access.asks(REQUEST, Open, false);
        assert_eq!(world.question(QUESTION).await, Err(Error::AccessOpen));
        world.finished();
        pass(&world, 5);
        world.round().await;
        assert_eq!(world.desk.heard(), [waits_for_access()]);
        decided(&world, standing).await;

        let mut next = task();
        next.waited_for = vec![REQUEST.into()];
        next.earlier = vec![RUN.into()];
        world.desk.takes(GuildTakeAnswer::Taken {
            hold: GuildRunHold {
                run_id: "run_two".into(),
                fence: 8,
            },
            task: Box::new(next),
        });
        world.offer().await.unwrap();
        assert_eq!(world.round().await.started, 1);
        world.access.asked.lock().unwrap().clear();
        world.launches.change_run("run_two", |outcome| {
            outcome.record.state = GuildLaunchUseState::Started;
            outcome.record.turn_sequence = Some(3);
            outcome.record.started_at = Some(NOW.into());
        });
        assert_eq!(world.question(QUESTION).await, Ok(()));
        let now = world.now();
        world.launches.change_run("run_two", |outcome| {
            outcome.record.state = GuildLaunchUseState::Ended;
            outcome.record.settled_at = Some(stamp(now));
            outcome.finish = Some(GuildLaunchFinish::Completed);
        });
        pass(&world, 5);
        world.round().await;
        let asked = format!("ask {QUESTION}");
        assert_eq!(world.desk.heard(), ["take", &asked, "pause ask_one 7/9"]);

        world.access.asks(REQUEST, standing, false);
        assert_eq!(given_again(&world, "run_three", true).await, 1);
        let commands = world.launches.commands.lock().unwrap();
        assert_eq!(commands.len(), 3);
        assert_eq!(commands[2].1.matches(REPLY).count(), 1);
        assert_eq!(commands[2].1.matches(said).count(), 1);
    }
}

/// The workspace never heard of the wait, and gives the work again before
/// there is a decision.
async fn lost_the_wait(asks: bool) -> World {
    let world = World::working().await;
    if asks {
        assert_eq!(world.question(QUESTION).await, Ok(()));
    }
    world.access.asks(REQUEST, Open, false);
    world.finished();
    world.desk.ends(GuildEndAnswer::Later(None));
    pass(&world, 5);
    world.round().await;
    pass(&world, HOLD_SECONDS);
    world.round().await;
    assert!(world.rows.is_empty());
    assert_eq!(world.waits.waiting().len(), 1);
    world.desk.heard();
    world
}

#[tokio::test]
async fn work_given_again_before_the_decision_is_not_started() {
    for asks in [false, true] {
        let world = lost_the_wait(asks).await;
        let mut next = task();
        next.earlier = vec![RUN.into()];
        if asks {
            next.open_question = Some("ask_one".into());
        }
        world.desk.takes(GuildTakeAnswer::Taken {
            hold: GuildRunHold {
                run_id: "run_two".into(),
                fence: 8,
            },
            task: Box::new(next),
        });
        world.offer().await.unwrap();
        assert_eq!(world.round().await.started, 0);
        let why = ending::said("access_asked");
        let paused = format!("pause {REQUEST} - {why}");
        assert_eq!(world.desk.heard(), ["take", &paused]);
        assert_eq!(world.launches.commands.lock().unwrap().len(), 1);
        let ends = t0() + ACCESS_WAIT_SECONDS;
        assert_eq!(world.waits.ends(), [ends; 2]);
        // It keeps waiting, for as long as nobody decides.
        for _ in 0..10 {
            pass(&world, 60);
            world.round().await;
        }
        assert_eq!(world.desk.heard(), [""; 0]);
        assert_eq!(world.waits.waiting().len(), 2);
        // It goes on after the decision, and is started once.
        world.access.asks(REQUEST, Granted, false);
        pass(&world, 10);
        world.round().await;
        assert!(world.waits.waiting().is_empty());
        world.desk.heard();
        assert_eq!(given_again(&world, "run_three", true).await, 1);
        told_once(&world, "was approved and is ready");
    }
}

#[tokio::test]
async fn a_person_in_the_workspace_can_let_the_work_go_on_without_a_decision() {
    let world = question_then_request().await;
    assert_eq!(given_again(&world, "run_two", false).await, 0);
    assert_eq!(world.desk.heard(), ["take", "pause ask_one -"]);
    assert_eq!(given_again(&world, "run_three", true).await, 1);
    told_once(&world, "has no answer from its owner");
}

#[tokio::test]
async fn work_is_not_started_while_its_wait_cannot_be_read() {
    let world = question_then_request().await;
    decided(&world, Granted).await;
    world.waits.set_down(true);
    assert_eq!(given_again(&world, "run_two", true).await, 0);
    assert_eq!(world.launches.commands.lock().unwrap().len(), 1);
    world.waits.set_down(false);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));
}

/// Work that was given back before its Agent had it stops waiting, too,
/// when the Agent may take no more work.
#[tokio::test]
async fn work_that_was_not_started_stops_waiting_when_its_permission_ends() {
    let world = lost_the_wait(false).await;
    let mut next = task();
    next.earlier = vec![RUN.into()];
    world.desk.takes(GuildTakeAnswer::Taken {
        hold: GuildRunHold {
            run_id: "run_two".into(),
            fence: 8,
        },
        task: Box::new(next),
    });
    world.offer().await.unwrap();
    world.round().await;
    world.desk.heard();
    let wait = world.waits.waiting();
    assert_eq!(wait.len(), 2);
    *world.launches.ready.lock().unwrap() = Err(GuildLaunchStartError::Busy);
    pass(&world, 600);
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    *world.launches.ready.lock().unwrap() = Ok(GuildLaunchReadiness::Refused("not_granted"));
    pass(&world, 600);
    world.round().await;
    let why = ending::said("grant_ended");
    assert_eq!(world.desk.heard(), [format!("resume {ITEM} run_two {why}")]);
    assert_eq!(world.waits.waiting().len(), 1);
}

/// Gives the work again as `run`, with `kept` on record in the workspace.
async fn given_with(world: &World, run: &str, kept: &[&str]) -> usize {
    let mut next = task();
    next.earlier = vec![RUN.into()];
    next.waited_for = kept.iter().map(|id| (*id).to_owned()).collect();
    world.desk.takes(GuildTakeAnswer::Taken {
        hold: GuildRunHold {
            run_id: run.into(),
            fence: 8,
        },
        task: Box::new(next),
    });
    world.offer().await.unwrap();
    world.round().await.started
}

/// The longest wait counts from the first request, however often the work
/// is given back before a decision.
#[tokio::test]
async fn waiting_again_adds_no_time_to_the_longest_wait() {
    let world = lost_the_wait(false).await;
    for run in ["run_two", "run_three", "run_four"] {
        world.desk.ends(GuildEndAnswer::Later(None));
        assert_eq!(given_with(&world, run, &[]).await, 0);
        pass(&world, HOLD_SECONDS);
        world.round().await;
        pass(&world, 86_400);
    }
    let ends = t0() + ACCESS_WAIT_SECONDS;
    assert_eq!(world.waits.ends(), [ends; 4]);
    world.desk.heard();
    pass(&world, ends - 1 - world.now());
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    pass(&world, 11);
    world.round().await;
    let heard = world.desk.heard();
    assert_eq!(heard.len(), 4, "{heard:?}");
    let said = ending::said("access_unanswered");
    assert!(heard.iter().all(|one| one.ends_with(&said)), "{heard:?}");
    assert!(world.waits.waiting().is_empty());
    assert_eq!(given_with(&world, "run_five", &[REQUEST]).await, 1);
    let commands = world.launches.commands.lock().unwrap();
    assert_eq!(commands.len(), 2);
    assert!(commands[1].1.contains("has no answer from its owner"));
}

/// With a question open too, the first decision what to wait for uses the
/// time that the wait for access really ends, and not a new one.
#[tokio::test]
async fn an_old_request_is_waited_for_until_its_own_time_and_then_only_the_answer() {
    for (left, waits) in [(1, true), (0, false)] {
        let world = World::working().await;
        assert_eq!(world.question(QUESTION).await, Ok(()));
        world.access.asks(REQUEST, Open, false);
        world.finished();
        pass(&world, 5);
        let made = world.now() - (ACCESS_WAIT_SECONDS - left);
        world.access.asked.lock().unwrap()[0].asked_at = made;
        world.round().await;
        let asked = format!("ask {QUESTION}");
        let next = match waits {
            true => waits_for_access(),
            false => "pause ask_one 7/9".to_owned(),
        };
        assert_eq!(world.desk.heard(), [asked, next], "{left}");
        let ends = vec![made + ACCESS_WAIT_SECONDS; usize::from(waits)];
        assert_eq!(world.waits.ends(), ends);
        assert_eq!(world.launches.commands.lock().unwrap().len(), 1);
    }
}

/// A wait that was written and not confirmed is written again. It ends when
/// it would have, and the workspace hears of it once.
#[tokio::test]
async fn an_unconfirmed_wait_keeps_its_end_and_its_work_starts_once() {
    let world = World::working().await;
    world.access.asks(REQUEST, Open, false);
    world.finished();
    world.waits.lose_writes(2);
    for _ in 0..6 {
        pass(&world, 60);
        world.round().await;
    }
    let ends = t0() + ACCESS_WAIT_SECONDS;
    assert_eq!(world.waits.ends(), [ends]);
    let heard = world.desk.heard();
    let pauses = heard.iter().filter(|one| one.starts_with("pause")).count();
    assert_eq!(pauses, 1, "{heard:?}");
    pass(&world, ends - 1 - world.now());
    world.round().await;
    assert_eq!(world.desk.heard(), [""; 0]);
    pass(&world, 11);
    world.round().await;
    let said = ending::said("access_unanswered");
    assert_eq!(world.desk.heard(), [format!("resume {ITEM} {RUN} {said}")]);
    assert_eq!(given_with(&world, "run_two", &[REQUEST]).await, 1);
    // Given again as it is, the work is not started again.
    for _ in 0..3 {
        pass(&world, 10);
        world.round().await;
    }
    assert_eq!(world.launches.commands.lock().unwrap().len(), 2);
}

/// The Agent has the work a second time, and that turn asks for something
/// else. Its wait counts from that request, not from the first one.
#[tokio::test]
async fn a_new_request_of_a_later_turn_has_its_own_time() {
    let world = question_then_request().await;
    assert_eq!(world.waits.ends(), [t0() + ACCESS_WAIT_SECONDS]);
    decided(&world, Granted).await;
    pass(&world, 86_400);
    assert_eq!(given_again(&world, "run_two", true).await, 1);
    let made = world.now();
    world.launches.change_run("run_two", |outcome| {
        outcome.record.state = GuildLaunchUseState::Ended;
        outcome.record.turn_sequence = Some(3);
        outcome.record.started_at = Some(stamp(made));
        outcome.record.settled_at = Some(stamp(made));
        outcome.finish = Some(GuildLaunchFinish::Completed);
    });
    {
        let mut asked = world.access.asked.lock().unwrap();
        asked[0].id = "aar_2".into();
        asked[0].standing = Open;
        asked[0].asked_at = made;
    }
    pass(&world, 5);
    world.round().await;
    let paused = format!("pause aar_2 7/9 {}", ending::said("access_asked"));
    assert_eq!(world.desk.heard(), ["take", &paused]);
    assert_eq!(world.waits.ends(), [made + ACCESS_WAIT_SECONDS]);
}

/// Where waiting is off, work that never waited needs no record of waits,
/// also when it was tried before.
#[tokio::test]
async fn work_that_never_waited_starts_without_the_record_of_waits_when_it_is_off() {
    for (begin, kept, starts) in [(false, &[][..], 1), (false, &[REQUEST], 0), (true, &[], 0)] {
        let world = World::new();
        world.begin.store(begin, Ordering::Relaxed);
        world.waits.set_down(true);
        *world.access.down.lock().unwrap() = kept.is_empty();
        assert_eq!(given_with(&world, "run_two", kept).await, starts);
        let commands = world.launches.commands.lock().unwrap().len();
        assert_eq!(commands, starts, "{begin} {kept:?}");
    }
}

/// Of two requests one is decided. The work waits for the other, unless a
/// person let it go on with both on record.
#[tokio::test]
async fn work_waits_until_the_last_of_its_requests_is_decided() {
    const OTHER: &str = "aar_2";
    for (first, second) in [(REQUEST, OTHER), (OTHER, REQUEST)] {
        for (kept, starts) in [
            (&[][..], 0),
            (&[REQUEST][..], 0),
            (&[OTHER][..], 0),
            (&[REQUEST, REQUEST][..], 0),
            (&["aar_9"][..], 0),
            (&[OTHER, REQUEST][..], 1),
        ] {
            let world = World::working().await;
            world.access.asks(REQUEST, Open, false);
            world.access.asks(OTHER, Open, false);
            world.finished();
            world.desk.ends(GuildEndAnswer::Later(None));
            pass(&world, 5);
            world.round().await;
            world.access.asks(first, Granted, false);
            pass(&world, HOLD_SECONDS);
            world.round().await;
            assert_eq!(world.waits.waiting()[0].requests.len(), 2);
            world.desk.heard();
            let started = given_with(&world, "run_two", kept).await;
            assert_eq!(started, starts, "{first} {kept:?}");
            // One launch for the work that goes on, also some rounds later.
            for _ in 0..3 {
                pass(&world, 10);
                world.round().await;
            }
            let launches = world.launches.commands.lock().unwrap().len();
            assert_eq!(launches, 1 + starts, "{first} {kept:?}");
            if starts == 1 {
                continue;
            }
            // The last decision lets it go on.
            world.access.asks(second, Denied, false);
            pass(&world, 10);
            world.round().await;
            assert!(world.waits.waiting().is_empty());
            let both = [REQUEST, OTHER];
            assert_eq!(given_with(&world, "run_three", &both).await, 1);
        }
    }
}
