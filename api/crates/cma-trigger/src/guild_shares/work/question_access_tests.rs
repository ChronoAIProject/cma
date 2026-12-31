//! One turn that asks its owner for access and the ticket originator a
//! question. Its work waits for both, in either order, shows what it still
//! waits for, and is put to the Agent once with both answers.
use super::*;
use crate::guild_shares::work::{
    GuildQuestionError as Error, GuildQuestionReply as Reply, GuildReplied, GuildTaskReply,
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
